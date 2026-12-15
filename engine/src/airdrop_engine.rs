//! Native Rust Apple AirDrop engine (AWDL lease + concurrent Receiver, Radar Discovery & Sender).

use std::collections::{HashMap, HashSet};
use std::io;
use std::net::{Ipv6Addr, SocketAddrV6};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use owly_airdrop::driver::mdns::Mdns;
use owly_airdrop::driver::receiver::{Options, Receiver, ReceiverEvent};
use owly_airdrop::driver::sender::{Event as SendEvent, Payload, Sender};
use owly_airdrop::driver::tls::Identity;
use owly_airdrop::proto::mdns::{
    self, BrowseEvent, RECEIVER_FLAGS, SUPPORTS_DVZIP, SUPPORTS_URL, Service,
};
use owly_airdrop::proto::messages::Offer;
use owly_airdrop::proto::receiver::Config as RxConfig;
use owly_airdrop::proto::sender::{self as tx_proto, Outcome};
use owly_awdl::MacAddr;
use owly_radio::radio::Announce;
use owlyd::api::{self, LinkInfo, RadioProxy};
use tokio::sync::Mutex as AsyncMutex;

use crate::bluez;
use crate::state::{
    AutoAcceptMode, DiscoverMode, FileOfferItem, HistoryEntry, IncomingPromptView, PeerEndpoint,
    PendingIncoming, SharedState, TransferView, classify_device, human_model, now_ms, random_hex,
    summarize_files,
};
use crate::thumb;

const AIRDROP_PORT: u16 = 8770;
const RECEIVE_PORT: u16 = 8771;
const ANNOUNCE_FLAGS: u32 = 0x089 | SUPPORTS_URL;

#[derive(Clone)]
struct Interface {
    name: String,
    index: u32,
    addr: Ipv6Addr,
}

impl Interface {
    fn lookup(name: &str) -> io::Result<Self> {
        let index = nix::net::if_::if_nametoindex(name)
            .map_err(|e| io::Error::other(format!("{name}: {e}")))?;
        let addr = nix::ifaddrs::getifaddrs()?
            .filter(|a| a.interface_name == name)
            .filter_map(|a| a.address?.as_sockaddr_in6().map(|s| s.ip()))
            .find(|ip| ip.segments()[0] & 0xffc0 == 0xfe80)
            .ok_or_else(|| io::Error::other(format!("{name} has no IPv6 link-local address")))?;
        Ok(Interface {
            name: name.into(),
            index,
            addr,
        })
    }
}

fn burst(announce: Option<Announce>) -> Option<mdns::Burst> {
    let a = announce?;
    Some(mdns::Burst {
        count: a.count,
        interval: a.interval,
        pause: a.pause,
    })
}

fn random_service_id() -> io::Result<String> {
    let mut bytes = [0u8; 6];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(mdns::service_id(bytes))
}

fn detect_wifi_info() -> (String, String) {
    let out = std::process::Command::new("iw")
        .arg("dev")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    let mut ssid = String::new();
    let mut channel = String::new();
    for line in out.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("ssid ") {
            ssid = rest.trim().to_string();
        } else if let Some(rest) = t.strip_prefix("channel ") {
            channel = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
        }
    }
    (ssid, channel)
}

#[derive(Clone)]
pub struct AirDropHandle {
    state: SharedState,
    active_iface: Arc<AsyncMutex<Option<Interface>>>,
}

impl AirDropHandle {
    pub fn mock(state: SharedState) -> Self {
        Self {
            state,
            active_iface: Arc::new(AsyncMutex::new(None)),
        }
    }

    pub fn start(state: SharedState, shutdown: tokio::sync::watch::Receiver<bool>) -> Self {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let active_iface = Arc::new(AsyncMutex::new(None));
        let handle = Self {
            state: state.clone(),
            active_iface: active_iface.clone(),
        };
        let h_clone = handle.clone();
        tokio::spawn(async move {
            h_clone.supervisor_loop(shutdown).await;
        });
        handle
    }

    async fn supervisor_loop(&self, mut shutdown: tokio::sync::watch::Receiver<bool>) {
        loop {
            if *shutdown.borrow() {
                return;
            }
            let (ssid, channel) = detect_wifi_info();
            {
                let mut s = self.state.inner.lock().unwrap();
                s.radio.wifi_ssid = ssid.clone();
                s.radio.wifi_channel = channel.clone();
                if !channel.is_empty() && !matches!(channel.as_str(), "6" | "44" | "149") {
                    s.radio.state = "channel_warning".into();
                    s.radio.detail = format!(
                        "ה־Wi-Fi על ערוץ {channel} (AirDrop ללא ניתוק דורש ערוץ 6, 44 או 149)"
                    );
                } else {
                    s.radio.state = "starting".into();
                    s.radio.detail = "מחבר רדיו AWDL ל־AirDrop…".into();
                }
            }
            self.state.broadcast_state();

            match self.run_session(&mut shutdown).await {
                Ok(()) => return,
                Err(err) => {
                    *self.active_iface.lock().await = None;
                    let (ssid, channel) = detect_wifi_info();
                    {
                        let mut s = self.state.inner.lock().unwrap();
                        s.radio.wifi_ssid = ssid;
                        s.radio.wifi_channel = channel.clone();
                        if !channel.is_empty() && !matches!(channel.as_str(), "6" | "44" | "149") {
                            s.radio.state = "channel_warning".into();
                            s.radio.detail = format!(
                                "ערוץ Wi-Fi נוכחי: {channel}. העבר ל־44/149 או השתמש ב־Turbo Wi-Fi"
                            );
                        } else {
                            s.radio.state = "offline".into();
                            s.radio.detail = format!("AirDrop ממתין לרדיו ({err})");
                        }
                    }
                    self.state.broadcast_state();
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(4)) => {}
                        _ = shutdown.changed() => return,
                    }
                }
            }
        }
    }

    async fn run_session(
        &self,
        shutdown: &mut tokio::sync::watch::Receiver<bool>,
    ) -> Result<(), String> {
        let conn = api::connect(None)
            .await
            .map_err(|e| format!("owlyd לא זמין: {e}"))?;
        let radio = RadioProxy::new(&conn)
            .await
            .map_err(|e| format!("שגיאת D-Bus מול owlyd: {e}"))?;
        let mut radio_states = radio
            .receive_radio_state()
            .await
            .map_err(|e| e.to_string())?;

        // Acquire lease (or reuse if owlyd already holds awdl0 up from another client)
        let mut owned_lease: Option<u64> = None;
        let link_info = match radio.acquire(0).await {
            Ok((lease_id, dict)) => {
                owned_lease = Some(lease_id);
                LinkInfo::from_dict(&dict).ok_or_else(|| "מידע קישור חסר מ־owlyd".to_string())?
            }
            Err(e) => {
                // Check if already up
                let dict = radio.link().await.map_err(|_| e.to_string())?;
                LinkInfo::from_dict(&dict).ok_or_else(|| e.to_string())?
            }
        };

        // Wait up to 8s for IPv6 link-local on awdl0 to finish DAD
        let mut iface_opt = None;
        for _ in 0..32 {
            if let Ok(iface) = Interface::lookup(&link_info.interface) {
                iface_opt = Some(iface);
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let iface = iface_opt.ok_or_else(|| "ממשק awdl0 לא קיבל כתובת IPv6".to_string())?;
        *self.active_iface.lock().await = Some(iface.clone());

        let (ssid, channel) = detect_wifi_info();
        {
            let mut s = self.state.inner.lock().unwrap();
            s.radio.state = "ready".into();
            s.radio.interface = iface.name.clone();
            s.radio.wifi_ssid = ssid;
            s.radio.wifi_channel = channel;
            s.radio.detail = "AirDrop פעיל · גלוי לאייפון ולמק ללא ניתוק Wi-Fi".into();
        }
        self.state.broadcast_state();

        // Spawn continuous receiver + continuous discovery radar on this awdl0 session
        let (session_stop_tx, session_stop_rx) = tokio::sync::watch::channel(false);
        let rx_task = tokio::spawn(run_receiver_manager(
            self.state.clone(),
            iface.clone(),
            burst(link_info.announce),
            session_stop_rx.clone(),
        ));
        let radar_task = tokio::spawn(run_radar_discovery(
            self.state.clone(),
            iface.clone(),
            radio.clone(),
            session_stop_rx,
        ));

        // Trigger an initial discovery sweep on startup
        self.state.scan_trigger.notify_one();

        let exit_reason: Result<(), String> = loop {
            tokio::select! {
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break Ok(());
                    }
                }
                Some(sig) = radio_states.next() => {
                    if let Ok(args) = sig.args()
                        && args.state == "idle"
                        && owned_lease.is_none_or(|l| args.lease == l)
                    {
                        break Err(format!("הרדיו נסגר: {}", args.reason));
                    }
                }
            }
        };

        let _ = session_stop_tx.send(true);
        rx_task.abort();
        radar_task.abort();
        *self.active_iface.lock().await = None;

        if let Some(lease) = owned_lease {
            let _ = radio.release(lease).await;
        }
        exit_reason
    }

    pub async fn send_to_peer(
        &self,
        peer: PeerEndpoint,
        paths: Vec<PathBuf>,
        urls: Vec<String>,
    ) -> Result<(), String> {
        let iface = self
            .active_iface
            .lock()
            .await
            .clone()
            .ok_or_else(|| "רדיו AirDrop עדיין לא מוכן — נסה שוב בעוד רגע או השתמש ב־Turbo Wi-Fi".to_string())?;

        let my_name = { self.state.inner.lock().unwrap().device_name.clone() };
        let payload = if !urls.is_empty() {
            Payload::Urls(urls.clone())
        } else if !paths.is_empty() {
            let abs: Vec<PathBuf> = paths
                .iter()
                .map(std::path::absolute)
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?;
            Payload::Files(abs)
        } else {
            return Err("לא נבחרו קבצים לשליחה".into());
        };

        let file_items: Vec<FileOfferItem> = paths
            .iter()
            .map(|p| {
                let meta = std::fs::metadata(p).ok();
                let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "קובץ".into());
                FileOfferItem {
                    file_type: tx_proto::uti(&name, is_dir).into(),
                    name,
                    size: meta.map(|m| m.len()),
                    is_dir,
                }
            })
            .collect();
        let total_bytes: u64 = file_items.iter().filter_map(|f| f.size).sum();
        let summary = summarize_files(&file_items, &urls);

        // Generate preview thumbnail for outbound FileIcon & UI card
        let icon_bytes = if let Some(first) = paths.first() {
            thumb::make_jpeg_thumbnail(first).await
        } else {
            None
        };
        let thumb_uri = icon_bytes
            .as_deref()
            .and_then(thumb::bytes_to_data_uri);

        let transfer_id = format!("tx-{}", random_hex(6));
        {
            let mut s = self.state.inner.lock().unwrap();
            s.transfers.retain(|t| t.peer_id.as_deref() != Some(&peer.id) || t.status == "transferring");
            s.transfers.insert(
                0,
                TransferView {
                    id: transfer_id.clone(),
                    peer_id: Some(peer.id.clone()),
                    direction: "send".into(),
                    peer_name: peer.name.clone(),
                    peer_model: peer.model.clone(),
                    device_kind: peer.device_kind.clone(),
                    transport: "airdrop".into(),
                    status: "asking".into(),
                    bytes_done: 0,
                    bytes_total: total_bytes,
                    speed_bps: 0,
                    current_file: summary.clone(),
                    summary: summary.clone(),
                    thumbnail: thumb_uri.clone(),
                    saved_paths: paths.iter().map(|p| p.display().to_string()).collect(),
                    urls: urls.clone(),
                    error: None,
                    started_ms: now_ms(),
                    updated_ms: now_ms(),
                    started_at: Instant::now(),
                    last_sample_at: Instant::now(),
                    last_sample_bytes: 0,
                },
            );
        }
        self.state.broadcast_state();

        let state = self.state.clone();
        tokio::spawn(async move {
            let _ble = bluez::wake_apple_peers().await;
            let service_id = match random_service_id() {
                Ok(id) => id,
                Err(e) => {
                    mark_send_end(&state, &transfer_id, "failed", Some(e.to_string()));
                    return;
                }
            };
            let mut tx_cfg = tx_proto::Config::new(my_name, service_id);
            tx_cfg.file_icon = icon_bytes;
            let sender = match Sender::new(tx_cfg) {
                Ok(s) => s,
                Err(e) => {
                    mark_send_end(&state, &transfer_id, "failed", Some(e.to_string()));
                    return;
                }
            };

            let addr = peer.airdrop_addr.unwrap_or_else(|| {
                let mac: MacAddr = peer
                    .airdrop_mac
                    .as_deref()
                    .and_then(|m| m.parse().ok())
                    .unwrap_or(MacAddr([0, 0, 0, 0, 0, 0]));
                SocketAddrV6::new(mac.link_local(), AIRDROP_PORT, 0, iface.index)
            });
            let flags = if peer.airdrop_flags != 0 {
                peer.airdrop_flags
            } else {
                RECEIVER_FLAGS | SUPPORTS_DVZIP
            };

            // Quick /Discover warm-up in case receiver just woke via BLE
            let _ = tokio::time::timeout(Duration::from_secs(6), async {
                loop {
                    if let Ok(Some(_)) = sender.discover(addr).await {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(350)).await;
                }
            })
            .await;

            let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
            let st_prog = state.clone();
            let tid_prog = transfer_id.clone();
            let prog_handle = tokio::spawn(async move {
                let mut last_emit = Instant::now();
                while let Some(ev) = ev_rx.recv().await {
                    match ev {
                        SendEvent::Accepted => {
                            st_prog.update_transfer_progress(&tid_prog, 0, None, None);
                        }
                        SendEvent::Progress(p) => {
                            if last_emit.elapsed() >= Duration::from_millis(75) || p.sent == p.total {
                                last_emit = Instant::now();
                                st_prog.update_transfer_progress(
                                    &tid_prog,
                                    p.sent,
                                    Some(p.total),
                                    None,
                                );
                            }
                        }
                    }
                }
            });

            let result = sender.send(addr, &payload, flags, Some(ev_tx)).await;
            let _ = prog_handle.await;

            match result {
                Ok(Outcome::Delivered) => {
                    mark_send_end(&state, &transfer_id, "completed", None);
                    state.record_history(HistoryEntry {
                        id: transfer_id,
                        direction: "send".into(),
                        peer_name: peer.name,
                        peer_model: peer.model,
                        device_kind: peer.device_kind,
                        transport: "airdrop".into(),
                        summary,
                        total_bytes,
                        thumbnail: thumb_uri,
                        paths: paths.iter().map(|p| p.display().to_string()).collect(),
                        urls,
                        timestamp_ms: now_ms(),
                    });
                }
                Ok(Outcome::Declined) => {
                    mark_send_end(&state, &transfer_id, "declined", Some("נדחה על ידי המקבל".into()));
                }
                Ok(Outcome::Failed(reason)) => {
                    mark_send_end(&state, &transfer_id, "failed", Some(reason));
                }
                Err(err) => {
                    mark_send_end(&state, &transfer_id, "failed", Some(err.to_string()));
                }
            }
        });

        Ok(())
    }
}

fn mark_send_end(state: &SharedState, id: &str, status: &str, err: Option<String>) {
    {
        let mut s = state.inner.lock().unwrap();
        if let Some(t) = s.transfers.iter_mut().find(|t| t.id == id) {
            t.status = status.into();
            if status == "completed" && t.bytes_total > 0 {
                t.bytes_done = t.bytes_total;
            }
            t.error = err;
            t.updated_ms = now_ms();
        }
    }
    state.broadcast_state();
}

async fn run_receiver_manager(
    state: SharedState,
    iface: Interface,
    burst: Option<mdns::Burst>,
    mut stop: tokio::sync::watch::Receiver<bool>,
) {
    let state_dir = dirs::state_dir()
        .or_else(dirs::cache_dir)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("owly");
    let identity = match Identity::load_or_generate(&state_dir) {
        Ok(id) => id,
        Err(e) => {
            tracing::error!("Failed to load TLS identity: {e}");
            return;
        }
    };

    loop {
        if *stop.borrow() {
            return;
        }
        let (mode, my_name, download_dir) = {
            let s = state.inner.lock().unwrap();
            (s.mode, s.device_name.clone(), s.download_dir.clone())
        };

        if mode == DiscoverMode::Off {
            tokio::select! {
                _ = state.reload_receiver.notified() => continue,
                _ = stop.changed() => return,
            }
        }

        let mut rx_cfg = RxConfig::new(my_name.clone());
        // Tell iOS/macOS AirDrop CoreTypes to render a real Desktop Computer hardware icon for Beam
        rx_cfg.model_name = "iMac21,1".into();
        let addr = SocketAddrV6::new(iface.addr, RECEIVE_PORT, 0, iface.index);
        let bound = Receiver::bind(addr, &identity, Options::new(rx_cfg, download_dir)).await;
        let (receiver, mut events) = match bound {
            Ok(pair) => pair,
            Err(e) => {
                tracing::warn!("Port {RECEIVE_PORT} busy ({e}), retrying in 2s...");
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(2)) => continue,
                    _ = stop.changed() => return,
                }
            }
        };
        let server_task = tokio::spawn(receiver.run());

        let service_id = random_service_id().unwrap_or_else(|_| "beam01".into());
        let mdns_reg = Mdns::new(iface.index)
            .with_burst(burst)
            .register(Service {
                instance: service_id.clone(),
                host: format!("beam-{service_id}"),
                port: RECEIVE_PORT,
                addr: iface.addr,
                flags: ANNOUNCE_FLAGS,
            })
            .await
            .ok();

        let mut transfer_map: HashMap<u64, String> = HashMap::new();

        loop {
            tokio::select! {
                _ = stop.changed() => {
                    drop(mdns_reg);
                    server_task.abort();
                    return;
                }
                _ = state.reload_receiver.notified() => {
                    drop(mdns_reg);
                    server_task.abort();
                    // Give socket a brief moment to release
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    break;
                }
                ev = events.recv() => {
                    let Some(ev) = ev else { break; };
                    handle_receiver_event(&state, &iface, ev, &mut transfer_map).await;
                }
            }
        }
    }
}

async fn handle_receiver_event(
    state: &SharedState,
    iface: &Interface,
    event: ReceiverEvent,
    transfer_map: &mut HashMap<u64, String>,
) {
    match event {
        ReceiverEvent::Discovered { peer, request } => {
            if let Some(name) = request.sender_computer_name.filter(|n| !n.trim().is_empty()) {
                let model_raw = request.sender_model_name.unwrap_or_default();
                upsert_airdrop_peer(
                    state,
                    SocketAddrV6::new(*peer.ip(), AIRDROP_PORT, 0, iface.index),
                    None,
                    name,
                    model_raw,
                    RECEIVER_FLAGS | SUPPORTS_DVZIP,
                );
            }
        }
        ReceiverEvent::Request(req) => {
            let sender_name = if req.ask.sender_computer_name.trim().is_empty() {
                "מכשיר Apple קרוב".to_string()
            } else {
                req.ask.sender_computer_name.clone()
            };
            let raw_model = req.ask.sender_model_name.clone();
            let device_kind = classify_device(&sender_name, &raw_model).to_string();
            let model_label = human_model(&sender_name, &raw_model);
            let sender_key = if !req.ask.sender_id.is_empty() {
                format!("airdrop-id:{}", req.ask.sender_id)
            } else {
                format!("name:{}", sender_name.to_lowercase())
            };

            // Also keep sender visible on the radar!
            upsert_airdrop_peer(
                state,
                SocketAddrV6::new(*req.peer.ip(), AIRDROP_PORT, 0, iface.index),
                None,
                sender_name.clone(),
                raw_model.clone(),
                RECEIVER_FLAGS | SUPPORTS_DVZIP,
            );

            let (mode, auto_accept, trusted) = {
                let s = state.inner.lock().unwrap();
                let tr = crate::state::is_trusted(&s.contacts, &sender_key, &sender_name);
                (s.mode, s.auto_accept, tr)
            };

            if mode == DiscoverMode::Off || (mode == DiscoverMode::Contacts && !trusted) {
                req.decline();
                return;
            }

            let (files, urls): (Vec<FileOfferItem>, Vec<String>) = match &req.ask.offer {
                Offer::Files(list) => (
                    list.iter()
                        .map(|f| FileOfferItem {
                            name: f.name.clone(),
                            file_type: f.file_type.clone(),
                            size: f.size,
                            is_dir: f.is_directory,
                        })
                        .collect(),
                    Vec::new(),
                ),
                Offer::Urls(u) => (Vec::new(), u.clone()),
            };

            let total_bytes: u64 = files.iter().filter_map(|f| f.size).sum();
            let summary = summarize_files(&files, &urls);
            let thumbnail = req
                .ask
                .file_icon
                .as_deref()
                .and_then(thumb::bytes_to_data_uri);

            let tid = format!("rx-{}-{}", req.id, random_hex(3));
            transfer_map.insert(req.id, tid.clone());

            let should_auto = auto_accept == AutoAcceptMode::Always
                || (auto_accept == AutoAcceptMode::Trusted && trusted);

            {
                let mut s = state.inner.lock().unwrap();
                s.transfers.insert(
                    0,
                    TransferView {
                        id: tid.clone(),
                        peer_id: Some(format!("ip:{}", req.peer.ip())),
                        direction: "receive".into(),
                        peer_name: sender_name.clone(),
                        peer_model: model_label.clone(),
                        device_kind: device_kind.clone(),
                        transport: "airdrop".into(),
                        status: if should_auto {
                            "transferring".into()
                        } else {
                            "asking".into()
                        },
                        bytes_done: 0,
                        bytes_total: total_bytes,
                        speed_bps: 0,
                        current_file: summary.clone(),
                        summary: summary.clone(),
                        thumbnail: thumbnail.clone(),
                        saved_paths: Vec::new(),
                        urls: urls.clone(),
                        error: None,
                        started_ms: now_ms(),
                        updated_ms: now_ms(),
                        started_at: Instant::now(),
                        last_sample_at: Instant::now(),
                        last_sample_bytes: 0,
                    },
                );
            }

            if should_auto {
                req.accept();
                state.broadcast_event(
                    "incoming_auto_accepted",
                    serde_json::json!({
                        "id": tid,
                        "sender_name": sender_name,
                        "summary": summary,
                    }),
                );
                return;
            }

            let prompt_view = IncomingPromptView {
                id: tid.clone(),
                sender_name: sender_name.clone(),
                sender_model: model_label,
                sender_key,
                device_kind,
                transport: "airdrop".into(),
                thumbnail,
                summary,
                files,
                urls,
                total_bytes,
                created_ms: now_ms(),
                timeout_secs: 45,
                trusted,
            };

            let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
            {
                let mut s = state.inner.lock().unwrap();
                s.incoming.insert(
                    tid.clone(),
                    PendingIncoming {
                        view: prompt_view.clone(),
                        reply: Some(tx),
                    },
                );
            }
            state.broadcast_event(
                "incoming_prompt",
                serde_json::to_value(&prompt_view).unwrap_or(serde_json::Value::Null),
            );

            let st_wait = state.clone();
            let tid_wait = tid.clone();
            tokio::spawn(async move {
                match rx.await {
                    Ok(true) => {
                        st_wait.update_transfer_progress(&tid_wait, 0, None, None);
                        req.accept();
                    }
                    _ => {
                        {
                            let mut s = st_wait.inner.lock().unwrap();
                            s.incoming.remove(&tid_wait);
                            if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid_wait) {
                                t.status = "declined".into();
                                t.updated_ms = now_ms();
                            }
                        }
                        st_wait.broadcast_state();
                        req.decline();
                    }
                }
            });
        }
        ReceiverEvent::Withdrawn { id } => {
            if let Some(tid) = transfer_map.remove(&id) {
                {
                    let mut s = state.inner.lock().unwrap();
                    s.incoming.remove(&tid);
                    if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid) {
                        t.status = "failed".into();
                        t.error = Some("הבקשה בוטלה או פג הזמן".into());
                        t.updated_ms = now_ms();
                    }
                }
                state.broadcast_event("incoming_withdrawn", serde_json::json!({ "id": tid }));
            }
        }
        ReceiverEvent::Progress {
            id,
            received_bytes,
            total_bytes,
            current_file,
        } => {
            if let Some(tid) = transfer_map.get(&id) {
                state.update_transfer_progress(tid, received_bytes, total_bytes, Some(&current_file));
            }
        }
        ReceiverEvent::Urls { id, urls } => {
            if let Some(tid) = transfer_map.remove(&id) {
                finish_received(state, &tid, Vec::new(), urls).await;
            }
        }
        ReceiverEvent::Received { id, paths } => {
            if let Some(tid) = transfer_map.remove(&id) {
                finish_received(state, &tid, paths, Vec::new()).await;
            }
        }
        ReceiverEvent::Failed { id, reason } => {
            if let Some(tid) = transfer_map.remove(&id) {
                {
                    let mut s = state.inner.lock().unwrap();
                    s.incoming.remove(&tid);
                    if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid) {
                        t.status = "failed".into();
                        t.error = Some(reason);
                        t.updated_ms = now_ms();
                    }
                }
                state.broadcast_state();
            }
        }
    }
}

async fn finish_received(
    state: &SharedState,
    tid: &str,
    paths: Vec<PathBuf>,
    urls: Vec<String>,
) {
    let generated_thumb = if let Some(first) = paths.first() {
        thumb::make_data_uri(first).await
    } else {
        None
    };

    let path_strings: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    let disk_bytes: u64 = paths
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok().map(|m| m.len()))
        .sum();

    let hist_opt = {
        let mut s = state.inner.lock().unwrap();
        s.incoming.remove(tid);
        if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid) {
            t.status = "completed".into();
            if disk_bytes > 0 {
                t.bytes_total = disk_bytes;
                t.bytes_done = disk_bytes;
            } else if t.bytes_total > 0 {
                t.bytes_done = t.bytes_total;
            }
            if generated_thumb.is_some() {
                t.thumbnail = generated_thumb.clone();
            }
            if !path_strings.is_empty() {
                t.saved_paths = path_strings.clone();
            }
            if !urls.is_empty() {
                t.urls = urls.clone();
                t.summary = summarize_files(&[], &urls);
            }
            t.updated_ms = now_ms();

            Some(HistoryEntry {
                id: tid.to_string(),
                direction: "receive".into(),
                peer_name: t.peer_name.clone(),
                peer_model: t.peer_model.clone(),
                device_kind: t.device_kind.clone(),
                transport: t.transport.clone(),
                summary: t.summary.clone(),
                total_bytes: t.bytes_total,
                thumbnail: t.thumbnail.clone(),
                paths: t.saved_paths.clone(),
                urls: t.urls.clone(),
                timestamp_ms: now_ms(),
            })
        } else {
            None
        }
    };

    if let Some(entry) = hist_opt {
        state.record_history(entry);
    } else {
        state.broadcast_state();
    }
}

fn upsert_airdrop_peer(
    state: &SharedState,
    addr: SocketAddrV6,
    mac: Option<String>,
    name: String,
    raw_model: String,
    flags: u32,
) {
    let my_name = { state.inner.lock().unwrap().device_name.clone() };
    if name.eq_ignore_ascii_case(&my_name) || name == "Ubuntu Owly" {
        return;
    }
    let key = format!("ip:{}", addr.ip());
    let device_kind = classify_device(&name, &raw_model).to_string();
    let model = human_model(&name, &raw_model);
    let changed = {
        let mut s = state.inner.lock().unwrap();
        let trusted = crate::state::is_trusted(&s.contacts, &key, &name);
        let is_new = !s.peers.contains_key(&key);
        s.peers.insert(
            key.clone(),
            PeerEndpoint {
                id: key,
                name,
                model,
                device_kind,
                transport: "airdrop".into(),
                trusted,
                last_seen_ms: now_ms(),
                last_seen: Instant::now(),
                airdrop_addr: Some(addr),
                airdrop_mac: mac,
                airdrop_flags: flags,
                lan_addr: None,
            },
        );
        is_new
    };
    if changed {
        state.broadcast_state();
    }
}

async fn run_radar_discovery(
    state: SharedState,
    iface: Interface,
    radio: RadioProxy<'static>,
    mut stop: tokio::sync::watch::Receiver<bool>,
) {
    let my_name = { state.inner.lock().unwrap().device_name.clone() };
    let sid = random_service_id().unwrap_or_else(|_| "beam02".into());
    let Ok(sender) = Sender::new(tx_proto::Config::new(my_name, sid)) else {
        return;
    };
    let sender = Arc::new(sender);

    // 1. Continuous mDNS browse task
    let st_mdns = state.clone();
    let iface_mdns = iface.clone();
    let sender_mdns = sender.clone();
    let mut stop_mdns = stop.clone();
    let mdns_task = tokio::spawn(async move {
        loop {
            if *stop_mdns.borrow() {
                return;
            }
            let Ok(mut browser) = Mdns::new(iface_mdns.index).browse().await else {
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            };
            loop {
                tokio::select! {
                    _ = stop_mdns.changed() => return,
                    ev = browser.events.recv() => {
                        let Some(ev) = ev else { break; };
                        if let BrowseEvent::Found(found) = ev {
                            if found.addr == iface_mdns.addr {
                                continue;
                            }
                            let addr = SocketAddrV6::new(found.addr, found.port, 0, iface_mdns.index);
                            let s_clone = sender_mdns.clone();
                            let st_c = st_mdns.clone();
                            let if_c = iface_mdns.clone();
                            tokio::spawn(async move {
                                if let Ok(Ok(Some(rx))) = tokio::time::timeout(
                                    Duration::from_secs(3),
                                    s_clone.discover(addr),
                                ).await {
                                    upsert_airdrop_peer(
                                        &st_c,
                                        SocketAddrV6::new(found.addr, found.port, 0, if_c.index),
                                        None,
                                        rx.computer_name,
                                        rx.model_name.unwrap_or_default(),
                                        found.flags,
                                    );
                                }
                            });
                        }
                    }
                }
            }
        }
    });

    // 2. AWDL peer polling + on-demand BLE wake scan
    let mut ble_guard: Option<(bluez::Registration, Instant)> = None;
    let mut known_probed: HashMap<MacAddr, Instant> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(3));

    loop {
        let manual_scan = tokio::select! {
            _ = stop.changed() => {
                mdns_task.abort();
                return;
            }
            _ = state.scan_trigger.notified() => true,
            _ = tick.tick() => false,
        };

        if manual_scan {
            known_probed.clear();
            if let Some(reg) = bluez::wake_apple_peers().await {
                ble_guard = Some((reg, Instant::now() + Duration::from_secs(18)));
                {
                    state.inner.lock().unwrap().radio.scanning_ble = true;
                }
                state.broadcast_state();
            }
        }

        if let Some((_, until)) = &ble_guard
            && Instant::now() >= *until
        {
            ble_guard = None;
            {
                state.inner.lock().unwrap().radio.scanning_ble = false;
            }
            state.broadcast_state();
        }

        let peers_raw = radio.peers().await.unwrap_or_default();
        let active_macs: HashSet<MacAddr> = peers_raw
            .iter()
            .filter_map(|p| p.get("mac")?.downcast_ref::<String>().ok()?.parse().ok())
            .collect();

        // Refresh last_seen for already-identified peers whose AWDL MAC is still heard!
        {
            let mut s = state.inner.lock().unwrap();
            for p in s.peers.values_mut() {
                if p.transport == "airdrop"
                    && let Some(mac_str) = &p.airdrop_mac
                    && let Ok(mac) = mac_str.parse::<MacAddr>()
                    && active_macs.contains(&mac)
                {
                    p.last_seen = Instant::now();
                    p.last_seen_ms = now_ms();
                }
            }
        }

        let re_probe_interval = if ble_guard.is_some() {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(8)
        };

        for mac in active_macs {
            if let Some(last) = known_probed.get(&mac)
                && last.elapsed() < re_probe_interval
            {
                continue;
            }
            known_probed.insert(mac, Instant::now());
            let addr = SocketAddrV6::new(mac.link_local(), AIRDROP_PORT, 0, iface.index);
            let s_clone = sender.clone();
            let st_c = state.clone();
            let mac_str = mac.to_string();
            tokio::spawn(async move {
                if let Ok(Ok(Some(rx))) =
                    tokio::time::timeout(Duration::from_millis(2400), s_clone.discover(addr)).await
                {
                    upsert_airdrop_peer(
                        &st_c,
                        addr,
                        Some(mac_str),
                        rx.computer_name,
                        rx.model_name.unwrap_or_default(),
                        RECEIVER_FLAGS | SUPPORTS_DVZIP,
                    );
                }
            });
        }

        state.broadcast_state();
    }
}

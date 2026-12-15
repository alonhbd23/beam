//! Beam-to-Beam high-speed LAN discovery (UDP 47820) and direct TCP transfer.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

use crate::state::{
    AutoAcceptMode, DiscoverMode, FileOfferItem, HistoryEntry, IncomingPromptView, PeerEndpoint,
    PendingIncoming, SharedState, TransferView, classify_device, now_ms, random_hex,
    summarize_files,
};
use crate::thumb;

const DISCOVERY_PORT: u16 = 47820;
const APP_TAG: &str = "beam/1";

#[derive(Serialize, Deserialize)]
struct Hello {
    app: String,
    id: String,
    name: String,
    port: u16,
}

#[derive(Serialize, Deserialize, Clone)]
struct FileInfo {
    name: String,
    size: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "t")]
enum Msg {
    #[serde(rename = "offer")]
    Offer {
        id: String,
        name: String,
        files: Vec<FileInfo>,
    },
    #[serde(rename = "accept")]
    Accept,
    #[serde(rename = "decline")]
    Decline,
    #[serde(rename = "done")]
    Done,
}

pub fn start(state: SharedState, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    tokio::spawn(async move {
        let Ok(listener) = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await else {
            return;
        };
        let Ok(local_addr) = listener.local_addr() else {
            return;
        };
        let tcp_port = local_addr.port();
        {
            state.inner.lock().unwrap().lan_tcp_port = tcp_port;
        }

        // Spawn UDP announcer & listener
        let st_udp = state.clone();
        let stop_udp = shutdown.clone();
        tokio::spawn(async move {
            run_udp_discovery(st_udp, tcp_port, stop_udp).await;
        });

        loop {
            tokio::select! {
                _ = shutdown.changed() => return,
                accepted = listener.accept() => {
                    if let Ok((stream, peer_addr)) = accepted {
                        let st = state.clone();
                        tokio::spawn(async move {
                            let _ = handle_incoming_lan(st, stream, peer_addr).await;
                        });
                    }
                }
            }
        }
    });
}

async fn run_udp_discovery(
    state: SharedState,
    tcp_port: u16,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
) {
    let Ok(std_sock) = make_broadcast_udp() else {
        return;
    };
    let Ok(sock) = UdpSocket::from_std(std_sock) else {
        return;
    };

    let mut tick = tokio::time::interval(Duration::from_millis(1800));
    let mut buf = [0u8; 2048];

    loop {
        tokio::select! {
            _ = shutdown.changed() => return,
            _ = tick.tick() => {
                let (my_id, name, mode) = {
                    let s = state.inner.lock().unwrap();
                    (s.my_id.clone(), s.device_name.clone(), s.mode)
                };
                let port = if mode == DiscoverMode::Off { 0 } else { tcp_port };
                if let Ok(bytes) = serde_json::to_vec(&Hello {
                    app: APP_TAG.into(),
                    id: my_id,
                    name,
                    port,
                }) {
                    let target = SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), DISCOVERY_PORT);
                    let _ = sock.send_to(&bytes, target).await;
                }
            }
            recv = sock.recv_from(&mut buf) => {
                let Ok((n, from)) = recv else { continue; };
                let Ok(h) = serde_json::from_slice::<Hello>(&buf[..n]) else { continue; };
                if h.app != APP_TAG {
                    continue;
                }
                let changed;
                {
                    let mut s = state.inner.lock().unwrap();
                    if h.id == s.my_id && h.port == s.lan_tcp_port {
                        continue;
                    }
                    let key = format!("lan:{}", h.id);
                    if h.port == 0 {
                        changed = s.peers.remove(&key).is_some();
                    } else {
                        let is_new = !s.peers.contains_key(&key);
                        let trusted = crate::state::is_trusted(&s.contacts, &key, &h.name);
                        let kind = classify_device(&h.name, "Beam").to_string();
                        s.peers.insert(
                            key.clone(),
                            PeerEndpoint {
                                id: key,
                                name: h.name,
                                model: "Beam · רשת מקומית מהירה".into(),
                                device_kind: kind,
                                transport: "lan".into(),
                                trusted,
                                last_seen_ms: now_ms(),
                                last_seen: Instant::now(),
                                airdrop_addr: None,
                                airdrop_mac: None,
                                airdrop_flags: 0,
                                lan_addr: Some(SocketAddr::new(from.ip(), h.port)),
                            },
                        );
                        changed = is_new;
                    }
                }
                if changed {
                    state.broadcast_state();
                }
            }
        }
    }
}

fn make_broadcast_udp() -> io::Result<std::net::UdpSocket> {
    let sock = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    sock.set_reuse_address(true)?;
    #[cfg(unix)]
    sock.set_reuse_port(true)?;
    sock.set_broadcast(true)?;
    sock.set_nonblocking(true)?;
    sock.bind(&SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DISCOVERY_PORT).into())?;
    Ok(sock.into())
}

async fn write_msg<W: AsyncWriteExt + Unpin>(w: &mut W, msg: &Msg) -> io::Result<()> {
    let mut line = serde_json::to_vec(msg).map_err(io::Error::other)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await
}

async fn read_msg<R: AsyncBufReadExt + Unpin>(r: &mut R) -> io::Result<Msg> {
    let mut line = String::new();
    let n = r.read_line(&mut line).await?;
    if n == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed"));
    }
    serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn unique_path(dir: &Path, raw_name: &str) -> PathBuf {
    let base = Path::new(raw_name)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty() && s != "." && s != "..")
        .unwrap_or_else(|| "received-file".into());
    let candidate = dir.join(&base);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (base, String::new()),
    };
    for i in 2..10_000 {
        let p = dir.join(format!("{stem} ({i}){ext}"));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem}-{}", random_hex(3)))
}

async fn handle_incoming_lan(
    state: SharedState,
    stream: TcpStream,
    _peer_addr: SocketAddr,
) -> io::Result<()> {
    let _ = stream.set_nodelay(true);
    let mut reader = BufReader::with_capacity(256 << 10, stream);
    let Msg::Offer { id: sender_id, name: sender_name, files } = read_msg(&mut reader).await? else {
        return Ok(());
    };

    let sender_key = format!("lan:{sender_id}");
    let (mode, auto_accept, trusted, download_dir) = {
        let s = state.inner.lock().unwrap();
        let tr = crate::state::is_trusted(&s.contacts, &sender_key, &sender_name);
        (s.mode, s.auto_accept, tr, s.download_dir.clone())
    };

    if mode == DiscoverMode::Off || (mode == DiscoverMode::Contacts && !trusted) {
        let _ = write_msg(reader.get_mut(), &Msg::Decline).await;
        return Ok(());
    }

    let offer_items: Vec<FileOfferItem> = files
        .iter()
        .map(|f| FileOfferItem {
            name: f.name.clone(),
            file_type: "public.data".into(),
            size: Some(f.size),
            is_dir: false,
        })
        .collect();
    let total_bytes: u64 = files.iter().map(|f| f.size).sum();
    let summary = summarize_files(&offer_items, &[]);
    let device_kind = classify_device(&sender_name, "Beam").to_string();
    let tid = format!("lan-rx-{}", random_hex(5));

    let should_auto = auto_accept == AutoAcceptMode::Always
        || (auto_accept == AutoAcceptMode::Trusted && trusted);

    {
        let mut s = state.inner.lock().unwrap();
        s.transfers.insert(
            0,
            TransferView {
                id: tid.clone(),
                peer_id: Some(sender_key.clone()),
                direction: "receive".into(),
                peer_name: sender_name.clone(),
                peer_model: "Beam · רשת מקומית".into(),
                device_kind: device_kind.clone(),
                transport: "lan".into(),
                status: if should_auto { "transferring".into() } else { "asking".into() },
                bytes_done: 0,
                bytes_total: total_bytes,
                speed_bps: 0,
                current_file: summary.clone(),
                summary: summary.clone(),
                thumbnail: None,
                saved_paths: Vec::new(),
                urls: Vec::new(),
                error: None,
                started_ms: now_ms(),
                updated_ms: now_ms(),
                started_at: Instant::now(),
                last_sample_at: Instant::now(),
                last_sample_bytes: 0,
            },
        );
    }

    if !should_auto {
        let prompt = IncomingPromptView {
            id: tid.clone(),
            sender_name: sender_name.clone(),
            sender_model: "Beam · רשת מקומית".into(),
            sender_key,
            device_kind: device_kind.clone(),
            transport: "lan".into(),
            thumbnail: None,
            summary: summary.clone(),
            files: offer_items,
            urls: Vec::new(),
            total_bytes,
            created_ms: now_ms(),
            timeout_secs: 45,
            trusted,
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        {
            state.inner.lock().unwrap().incoming.insert(
                tid.clone(),
                PendingIncoming {
                    view: prompt.clone(),
                    reply: Some(tx),
                },
            );
        }
        state.broadcast_event(
            "incoming_prompt",
            serde_json::to_value(&prompt).unwrap_or(serde_json::Value::Null),
        );

        let accepted = tokio::time::timeout(Duration::from_secs(45), rx)
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or(false);
        state.inner.lock().unwrap().incoming.remove(&tid);
        if !accepted {
            let _ = write_msg(reader.get_mut(), &Msg::Decline).await;
            {
                let mut s = state.inner.lock().unwrap();
                if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid) {
                    t.status = "declined".into();
                    t.updated_ms = now_ms();
                }
            }
            state.broadcast_state();
            return Ok(());
        }
    }

    write_msg(reader.get_mut(), &Msg::Accept).await?;
    let mut got = 0u64;
    let mut saved = Vec::new();
    let mut buf = vec![0u8; 256 << 10];
    let mut last_emit = Instant::now();

    for f in &files {
        let dest = unique_path(&download_dir, &f.name);
        let mut out = tokio::fs::File::create(&dest).await?;
        let mut left = f.size;
        while left > 0 {
            let want = (left as usize).min(buf.len());
            let n = reader.read(&mut buf[..want]).await?;
            if n == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "truncated"));
            }
            out.write_all(&buf[..n]).await?;
            left -= n as u64;
            got += n as u64;
            if last_emit.elapsed() >= Duration::from_millis(75) {
                last_emit = Instant::now();
                state.update_transfer_progress(&tid, got, Some(total_bytes), Some(&f.name));
            }
        }
        out.flush().await?;
        saved.push(dest);
    }
    let _ = write_msg(reader.get_mut(), &Msg::Done).await;

    let thumb_uri = if let Some(first) = saved.first() {
        thumb::make_data_uri(first).await
    } else {
        None
    };
    let path_strs: Vec<String> = saved.iter().map(|p| p.display().to_string()).collect();

    {
        let mut s = state.inner.lock().unwrap();
        if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid) {
            t.status = "completed".into();
            t.bytes_done = total_bytes;
            t.thumbnail = thumb_uri.clone();
            t.saved_paths = path_strs.clone();
            t.updated_ms = now_ms();
        }
    }
    state.record_history(HistoryEntry {
        id: tid,
        direction: "receive".into(),
        peer_name: sender_name,
        peer_model: "Beam · רשת מקומית".into(),
        device_kind,
        transport: "lan".into(),
        summary,
        total_bytes,
        thumbnail: thumb_uri,
        paths: path_strs,
        urls: Vec::new(),
        timestamp_ms: now_ms(),
    });
    Ok(())
}

pub async fn send_lan_files(
    state: SharedState,
    peer: PeerEndpoint,
    paths: Vec<PathBuf>,
) -> Result<(), String> {
    let addr = peer.lan_addr.ok_or("כתובת LAN חסרה")?;
    let mut infos = Vec::new();
    for p in &paths {
        let meta = std::fs::metadata(p).map_err(|e| e.to_string())?;
        if meta.is_dir() {
            return Err("בחיבור Beam LAN יש לבחור קבצים בודדים".into());
        }
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "file".into());
        infos.push(FileInfo {
            name,
            size: meta.len(),
        });
    }
    let total_bytes: u64 = infos.iter().map(|i| i.size).sum();
    let offer_items: Vec<FileOfferItem> = infos
        .iter()
        .map(|i| FileOfferItem {
            name: i.name.clone(),
            file_type: "public.data".into(),
            size: Some(i.size),
            is_dir: false,
        })
        .collect();
    let summary = summarize_files(&offer_items, &[]);
    let thumb_uri = if let Some(first) = paths.first() {
        thumb::make_data_uri(first).await
    } else {
        None
    };

    let tid = format!("lan-tx-{}", random_hex(5));
    {
        let mut s = state.inner.lock().unwrap();
        s.transfers.insert(
            0,
            TransferView {
                id: tid.clone(),
                peer_id: Some(peer.id.clone()),
                direction: "send".into(),
                peer_name: peer.name.clone(),
                peer_model: peer.model.clone(),
                device_kind: peer.device_kind.clone(),
                transport: "lan".into(),
                status: "asking".into(),
                bytes_done: 0,
                bytes_total: total_bytes,
                speed_bps: 0,
                current_file: summary.clone(),
                summary: summary.clone(),
                thumbnail: thumb_uri.clone(),
                saved_paths: paths.iter().map(|p| p.display().to_string()).collect(),
                urls: Vec::new(),
                error: None,
                started_ms: now_ms(),
                updated_ms: now_ms(),
                started_at: Instant::now(),
                last_sample_at: Instant::now(),
                last_sample_bytes: 0,
            },
        );
    }
    state.broadcast_state();

    tokio::spawn(async move {
        let res: io::Result<()> = async {
            let stream = TcpStream::connect(addr).await?;
            let _ = stream.set_nodelay(true);
            let mut reader = BufReader::new(stream);
            let (my_id, my_name) = {
                let s = state.inner.lock().unwrap();
                (s.my_id.clone(), s.device_name.clone())
            };
            write_msg(
                reader.get_mut(),
                &Msg::Offer {
                    id: my_id,
                    name: my_name,
                    files: infos.clone(),
                },
            )
            .await?;
            match read_msg(&mut reader).await? {
                Msg::Accept => {}
                Msg::Decline => {
                    return Err(io::Error::new(io::ErrorKind::PermissionDenied, "declined"));
                }
                _ => return Err(io::Error::other("unexpected reply")),
            }

            let mut sent = 0u64;
            let mut buf = vec![0u8; 256 << 10];
            let mut last_emit = Instant::now();
            for (p, info) in paths.iter().zip(infos.iter()) {
                let mut f = tokio::fs::File::open(p).await?;
                loop {
                    let n = f.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }
                    reader.get_mut().write_all(&buf[..n]).await?;
                    sent += n as u64;
                    if last_emit.elapsed() >= Duration::from_millis(75) || sent == total_bytes {
                        last_emit = Instant::now();
                        state.update_transfer_progress(
                            &tid,
                            sent,
                            Some(total_bytes),
                            Some(&info.name),
                        );
                    }
                }
            }
            reader.get_mut().flush().await?;
            let _ = read_msg(&mut reader).await;
            Ok(())
        }
        .await;

        match res {
            Ok(()) => {
                {
                    let mut s = state.inner.lock().unwrap();
                    if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid) {
                        t.status = "completed".into();
                        t.bytes_done = total_bytes;
                        t.updated_ms = now_ms();
                    }
                }
                state.record_history(HistoryEntry {
                    id: tid,
                    direction: "send".into(),
                    peer_name: peer.name,
                    peer_model: peer.model,
                    device_kind: peer.device_kind,
                    transport: "lan".into(),
                    summary,
                    total_bytes,
                    thumbnail: thumb_uri,
                    paths: paths.iter().map(|p| p.display().to_string()).collect(),
                    urls: Vec::new(),
                    timestamp_ms: now_ms(),
                });
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                let mut s = state.inner.lock().unwrap();
                if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid) {
                    t.status = "declined".into();
                    t.error = Some("נדחה על ידי המקבל".into());
                    t.updated_ms = now_ms();
                }
                drop(s);
                state.broadcast_state();
            }
            Err(e) => {
                let mut s = state.inner.lock().unwrap();
                if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid) {
                    t.status = "failed".into();
                    t.error = Some(e.to_string());
                    t.updated_ms = now_ms();
                }
                drop(s);
                state.broadcast_state();
            }
        }
    });

    Ok(())
}

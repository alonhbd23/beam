//! Central reactive state, config persistence, and SSE event broadcasting for Beam.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, SocketAddrV6};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::{Notify, broadcast, oneshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DiscoverMode {
    Off,
    Contacts,
    #[default]
    Everyone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AutoAcceptMode {
    Ask,
    #[default]
    Trusted,
    Always,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SavedConfig {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default)]
    pub contacts: HashMap<String, String>,
    #[serde(default)]
    pub mode: Option<DiscoverMode>,
    #[serde(default)]
    pub auto_accept: Option<AutoAcceptMode>,
    #[serde(default)]
    pub theme: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileOfferItem {
    pub name: String,
    pub file_type: String,
    pub size: Option<u64>,
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct IncomingPromptView {
    pub id: String,
    pub sender_name: String,
    pub sender_model: String,
    pub sender_key: String,
    pub device_kind: String,
    pub transport: String,
    pub thumbnail: Option<String>,
    pub summary: String,
    pub files: Vec<FileOfferItem>,
    pub urls: Vec<String>,
    pub total_bytes: u64,
    pub created_ms: u64,
    pub timeout_secs: u64,
    pub trusted: bool,
}

pub struct PendingIncoming {
    pub view: IncomingPromptView,
    pub reply: Option<oneshot::Sender<bool>>,
}

#[derive(Debug, Clone, Serialize)]
#[allow(dead_code)]
pub struct PeerEndpoint {
    pub id: String,
    pub name: String,
    pub model: String,
    pub device_kind: String,
    pub transport: String, // "airdrop" | "lan"
    pub trusted: bool,
    pub last_seen_ms: u64,
    #[serde(skip)]
    pub last_seen: Instant,
    #[serde(skip)]
    pub airdrop_addr: Option<SocketAddrV6>,
    #[serde(skip)]
    pub airdrop_mac: Option<String>,
    #[serde(skip)]
    pub airdrop_flags: u32,
    #[serde(skip)]
    pub lan_addr: Option<SocketAddr>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferView {
    pub id: String,
    pub peer_id: Option<String>,
    pub direction: String, // "receive" | "send"
    pub peer_name: String,
    pub peer_model: String,
    pub device_kind: String,
    pub transport: String,
    pub status: String, // "asking" | "transferring" | "completed" | "declined" | "failed"
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub speed_bps: u64,
    pub current_file: String,
    pub summary: String,
    pub thumbnail: Option<String>,
    pub saved_paths: Vec<String>,
    pub urls: Vec<String>,
    pub error: Option<String>,
    pub started_ms: u64,
    pub updated_ms: u64,
    #[serde(skip)]
    pub started_at: Instant,
    #[serde(skip)]
    pub last_sample_at: Instant,
    #[serde(skip)]
    pub last_sample_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub direction: String,
    pub peer_name: String,
    pub peer_model: String,
    pub device_kind: String,
    pub transport: String,
    pub summary: String,
    pub total_bytes: u64,
    pub thumbnail: Option<String>,
    pub paths: Vec<String>,
    pub urls: Vec<String>,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct StagedFile {
    pub id: String,
    pub name: String,
    pub size: u64,
    #[serde(skip)]
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct RadioStatus {
    pub state: String, // "ready" | "starting" | "channel_warning" | "offline"
    pub detail: String,
    pub interface: String,
    pub wifi_ssid: String,
    pub wifi_channel: String,
    pub scanning_ble: bool,
}

impl Default for RadioStatus {
    fn default() -> Self {
        Self {
            state: "starting".into(),
            detail: "Starting AirDrop radio…".into(),
            interface: "awdl0".into(),
            wifi_ssid: String::new(),
            wifi_channel: String::new(),
            scanning_ble: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StateSnapshot {
    pub me: MeView,
    pub radio: RadioStatus,
    pub peers: Vec<PeerEndpoint>,
    pub incoming: Vec<IncomingPromptView>,
    pub transfers: Vec<TransferView>,
    pub history: Vec<HistoryEntry>,
    pub staged: Vec<StagedFile>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MeView {
    pub id: String,
    pub name: String,
    pub mode: DiscoverMode,
    pub auto_accept: AutoAcceptMode,
    pub theme: String,
    pub language: String,
    pub platform: String,
    pub download_dir: String,
    pub lan_ip: String,
    pub turbo_url: String,
    pub turbo_port: u16,
}

pub struct InnerState {
    pub my_id: String,
    pub device_name: String,
    pub mode: DiscoverMode,
    pub auto_accept: AutoAcceptMode,
    pub theme: String,
    pub language: String,
    pub contacts: HashMap<String, String>,
    pub download_dir: PathBuf,
    pub lan_ip: String,
    pub turbo_port: u16,
    pub turbo_token: String,
    pub lan_tcp_port: u16,
    pub radio: RadioStatus,
    pub peers: HashMap<String, PeerEndpoint>,
    pub incoming: HashMap<String, PendingIncoming>,
    pub transfers: Vec<TransferView>,
    pub history: Vec<HistoryEntry>,
    pub staged: Vec<StagedFile>,
}

#[derive(Clone)]
pub struct SharedState {
    pub inner: Arc<Mutex<InnerState>>,
    pub events_tx: broadcast::Sender<String>,
    pub reload_receiver: Arc<Notify>,
    pub scan_trigger: Arc<Notify>,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn classify_device(name: &str, model: &str) -> &'static str {
    let hay = format!("{} {}", name.to_ascii_lowercase(), model.to_ascii_lowercase());
    if hay.contains("iphone") {
        "iphone"
    } else if hay.contains("ipad") {
        "ipad"
    } else if hay.contains("macbook") || hay.contains("laptop") {
        "macbook"
    } else if hay.contains("imac") || hay.contains("mac") {
        "mac"
    } else {
        "desktop"
    }
}

#[allow(dead_code)]
pub fn human_model(name: &str, raw_model: &str) -> String {
    let m = raw_model.trim();
    if !m.is_empty() && m != "Linux" {
        if m.starts_with("iPhone") {
            return "iPhone · AirDrop".into();
        }
        if m.starts_with("iPad") {
            return "iPad · AirDrop".into();
        }
        if m.starts_with("MacBookPro") {
            return "MacBook Pro · AirDrop".into();
        }
        if m.starts_with("MacBookAir") {
            return "MacBook Air · AirDrop".into();
        }
        if m.starts_with("Mac") {
            return "Mac · AirDrop".into();
        }
        return m.to_string();
    }
    match classify_device(name, raw_model) {
        "iphone" => "iPhone · AirDrop".into(),
        "ipad" => "iPad · AirDrop".into(),
        "macbook" => "MacBook · AirDrop".into(),
        "mac" => "Mac · AirDrop".into(),
        _ => "Beam · Local Network".into(),
    }
}

pub fn summarize_files_localized(files: &[FileOfferItem], urls: &[String], lang: &str) -> String {
    let he = lang == "he";
    if !urls.is_empty() {
        if urls.len() == 1 {
            return urls[0].clone();
        }
        return if he {
            format!("{} קישורים", urls.len())
        } else {
            format!("{} links", urls.len())
        };
    }
    if files.is_empty() {
        return if he { "קובץ".into() } else { "File".into() };
    }
    if files.len() == 1 {
        return files[0].name.clone();
    }
    let mut photos = 0usize;
    let mut videos = 0usize;
    for f in files {
        let lower = f.name.to_ascii_lowercase();
        let ft = f.file_type.to_ascii_lowercase();
        if ft.contains("movie")
            || ft.contains("mpeg-4")
            || ft.contains("video")
            || lower.ends_with(".mov")
            || lower.ends_with(".mp4")
        {
            videos += 1;
        } else if ft.contains("jpeg")
            || ft.contains("png")
            || ft.contains("heic")
            || ft.contains("image")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".png")
            || lower.ends_with(".heic")
        {
            photos += 1;
        }
    }
    if photos + videos == files.len() {
        if he {
            match (photos, videos) {
                (p, 0) => return format!("{p} תמונות"),
                (0, v) => return format!("{v} סרטונים"),
                (p, 1) => return format!("{p} תמונות וסרטון אחד"),
                (p, v) => return format!("{p} תמונות ו־{v} סרטונים"),
            }
        } else {
            let p_word = if photos == 1 { "1 photo" } else { &format!("{photos} photos") };
            let v_word = if videos == 1 { "1 video" } else { &format!("{videos} videos") };
            match (photos, videos) {
                (_, 0) => return p_word.to_string(),
                (0, _) => return v_word.to_string(),
                (_, _) => return format!("{p_word} & {v_word}"),
            }
        }
    }
    if he {
        format!("{} קבצים", files.len())
    } else {
        format!("{} files", files.len())
    }
}

pub fn summarize_files(files: &[FileOfferItem], urls: &[String]) -> String {
    summarize_files_localized(files, urls, "en")
}

fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("Beam/config.json")
}

fn history_path() -> PathBuf {
    dirs::state_dir()
        .or_else(dirs::cache_dir)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("beam/history.json")
}

pub fn random_hex(bytes_len: usize) -> String {
    let mut b = vec![0u8; bytes_len];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn detect_lan_ip() -> String {
    if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0")
        && sock.connect("1.1.1.1:80").is_ok()
        && let Ok(local) = sock.local_addr()
        && let IpAddr::V4(v4) = local.ip()
        && !v4.is_loopback()
    {
        return v4.to_string();
    }
    "127.0.0.1".into()
}

impl SharedState {
    pub fn load(turbo_port: u16) -> Self {
        let cfg_file = config_path();
        let mut cfg: SavedConfig = std::fs::read_to_string(&cfg_file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if cfg.id.is_empty() {
            cfg.id = random_hex(8);
        }
        let device_name = cfg
            .device_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Beam".into());
        let mode = cfg.mode.unwrap_or(DiscoverMode::Everyone);
        let auto_accept = cfg.auto_accept.unwrap_or(AutoAcceptMode::Trusted);
        let theme = cfg.theme.unwrap_or_else(|| "light".into());
        // Default language is English ("en") for open-source users; local config overrides (e.g. "he")
        let language = cfg
            .language
            .filter(|l| matches!(l.as_str(), "en" | "he"))
            .unwrap_or_else(|| "en".into());

        let download_dir = std::env::var_os("BEAM_DOWNLOADS")
            .map(PathBuf::from)
            .or_else(dirs::download_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let _ = std::fs::create_dir_all(&download_dir);

        let history: Vec<HistoryEntry> = std::fs::read_to_string(history_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        let lan_ip = detect_lan_ip();
        let turbo_token = random_hex(5);
        let (events_tx, _) = broadcast::channel(128);

        let state = Self {
            inner: Arc::new(Mutex::new(InnerState {
                my_id: cfg.id,
                device_name,
                mode,
                auto_accept,
                theme,
                language,
                contacts: cfg.contacts,
                download_dir,
                lan_ip,
                turbo_port,
                turbo_token,
                lan_tcp_port: 0,
                radio: RadioStatus::default(),
                peers: HashMap::new(),
                incoming: HashMap::new(),
                transfers: Vec::new(),
                history,
                staged: Vec::new(),
            })),
            events_tx,
            reload_receiver: Arc::new(Notify::new()),
            scan_trigger: Arc::new(Notify::new()),
        };
        state.save_config();
        state
    }

    pub fn seed_demo(&self, lang: &str) {
        let mut s = self.inner.lock().unwrap();
        s.language = lang.to_string();
        s.device_name = "Beam Studio".into();
        s.lan_ip = "192.168.1.42".into();
        s.turbo_token = "beam2026qr".into();
        s.radio.state = "ready".into();
        s.radio.wifi_channel = "44".into();
        s.radio.wifi_ssid = "Studio 5GHz".into();
        s.radio.scanning_ble = false;

        let demo_peers = [
            ("demo-iphone", "Maya’s iPhone", "iPhone · AirDrop", "iphone", "airdrop", true),
            ("demo-mbp", "MacBook Pro", "MacBook Pro · AirDrop", "macbook", "airdrop", true),
            ("demo-ipad", "Studio iPad Pro", "iPad · AirDrop", "ipad", "airdrop", false),
            ("demo-pc", "Windows Studio PC", "Beam · Local Network", "desktop", "lan", false),
        ];
        s.peers.clear();
        for (id, name, model, kind, transport, trusted) in demo_peers {
            if trusted {
                s.contacts.insert(id.into(), name.into());
            }
            s.peers.insert(
                id.into(),
                PeerEndpoint {
                    id: id.into(),
                    name: name.into(),
                    model: model.into(),
                    device_kind: kind.into(),
                    transport: transport.into(),
                    trusted,
                    last_seen_ms: now_ms(),
                    last_seen: Instant::now() + std::time::Duration::from_secs(3600),
                    airdrop_addr: None,
                    airdrop_mac: None,
                    airdrop_flags: 0,
                    lan_addr: None,
                },
            );
        }
        s.transfers = vec![TransferView {
            id: "demo-tx-1".into(),
            peer_id: Some("demo-iphone".into()),
            direction: "receive".into(),
            peer_name: "Maya’s iPhone".into(),
            peer_model: "iPhone · AirDrop".into(),
            device_kind: "iphone".into(),
            transport: "turbo".into(),
            status: "transferring".into(),
            bytes_done: 184_549_376,
            bytes_total: 268_435_456,
            speed_bps: 71_303_168,
            current_file: "Studio_Reel_4K.MOV".into(),
            summary: "Studio_Reel_4K.MOV".into(),
            thumbnail: None,
            saved_paths: Vec::new(),
            urls: Vec::new(),
            error: None,
            started_ms: now_ms(),
            updated_ms: now_ms(),
            started_at: Instant::now(),
            last_sample_at: Instant::now(),
            last_sample_bytes: 184_549_376,
        }];
    }

    pub fn save_config(&self) {
        let cfg = {
            let s = self.inner.lock().unwrap();
            SavedConfig {
                id: s.my_id.clone(),
                device_name: Some(s.device_name.clone()),
                contacts: s.contacts.clone(),
                mode: Some(s.mode),
                auto_accept: Some(s.auto_accept),
                theme: Some(s.theme.clone()),
                language: Some(s.language.clone()),
            }
        };
        let path = config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&cfg) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn save_history(&self) {
        let hist = {
            let s = self.inner.lock().unwrap();
            s.history.clone()
        };
        let path = history_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(&hist) {
            let _ = std::fs::write(path, json);
        }
    }

    pub fn snapshot(&self) -> StateSnapshot {
        let mut s = self.inner.lock().unwrap();
        let now = Instant::now();
        // Expire LAN peers after 10s, AirDrop peers after 45s of silence
        s.peers.retain(|_, p| {
            let ttl = if p.transport == "airdrop" { 45.0 } else { 10.0 };
            now.saturating_duration_since(p.last_seen).as_secs_f32() < ttl
        });
        // Keep active transfers + transfers finished within last 18s on stage
        s.transfers.retain(|t| {
            t.status == "asking"
                || t.status == "transferring"
                || now.saturating_duration_since(t.started_at).as_secs() < 18
                || (now_ms().saturating_sub(t.updated_ms) < 15_000)
        });

        let mut peers: Vec<PeerEndpoint> = s.peers.values().cloned().collect();
        for p in &mut peers {
            p.trusted = is_trusted(&s.contacts, &p.id, &p.name);
        }
        peers.sort_by(|a, b| {
            b.trusted
                .cmp(&a.trusted)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let mut incoming: Vec<IncomingPromptView> =
            s.incoming.values().map(|p| p.view.clone()).collect();
        incoming.sort_by_key(|i| i.created_ms);

        let turbo_url = format!(
            "http://{}:{}/drop/{}",
            s.lan_ip, s.turbo_port, s.turbo_token
        );

        StateSnapshot {
            me: MeView {
                id: s.my_id.clone(),
                name: s.device_name.clone(),
                mode: s.mode,
                auto_accept: s.auto_accept,
                theme: s.theme.clone(),
                language: s.language.clone(),
                platform: std::env::consts::OS.to_string(),
                download_dir: s.download_dir.display().to_string(),
                lan_ip: s.lan_ip.clone(),
                turbo_url,
                turbo_port: s.turbo_port,
            },
            radio: s.radio.clone(),
            peers,
            incoming,
            transfers: s.transfers.clone(),
            history: s.history.clone(),
            staged: s.staged.clone(),
        }
    }

    pub fn broadcast_state(&self) {
        let snap = self.snapshot();
        if let Ok(payload) = serde_json::to_string(&serde_json::json!({
            "type": "state",
            "data": snap,
        })) {
            let _ = self.events_tx.send(payload);
        }
    }

    pub fn broadcast_event(&self, event_type: &str, data: serde_json::Value) {
        if let Ok(payload) = serde_json::to_string(&serde_json::json!({
            "type": event_type,
            "data": data,
        })) {
            let _ = self.events_tx.send(payload);
        }
        self.broadcast_state();
    }

    #[allow(dead_code)]
    pub fn is_sender_trusted(&self, sender_key: &str, sender_name: &str) -> bool {
        let s = self.inner.lock().unwrap();
        is_trusted(&s.contacts, sender_key, sender_name)
    }

    pub fn trust_device(&self, key: &str, name: &str, trusted: bool) {
        {
            let mut s = self.inner.lock().unwrap();
            let norm_name = format!("name:{}", name.trim().to_lowercase());
            if trusted {
                if !key.is_empty() {
                    s.contacts.insert(key.to_string(), name.to_string());
                }
                if !name.trim().is_empty() {
                    s.contacts.insert(norm_name, name.to_string());
                }
            } else {
                s.contacts.remove(key);
                s.contacts.remove(&norm_name);
            }
        }
        self.save_config();
        self.broadcast_state();
    }

    pub fn record_history(&self, entry: HistoryEntry) {
        {
            let mut s = self.inner.lock().unwrap();
            s.history.insert(0, entry.clone());
            if s.history.len() > 30 {
                s.history.truncate(30);
            }
        }
        self.save_history();
        self.broadcast_event(
            "transfer_completed",
            serde_json::to_value(&entry).unwrap_or(serde_json::Value::Null),
        );
    }

    pub fn update_transfer_progress(
        &self,
        id: &str,
        bytes_done: u64,
        bytes_total: Option<u64>,
        current_file: Option<&str>,
    ) {
        {
            let mut s = self.inner.lock().unwrap();
            if let Some(t) = s.transfers.iter_mut().find(|t| t.id == id) {
                t.status = "transferring".into();
                t.bytes_done = bytes_done;
                if let Some(tot) = bytes_total.filter(|&v| v > 0) {
                    t.bytes_total = tot;
                }
                if let Some(cf) = current_file.filter(|s| !s.is_empty()) {
                    let clean = Path::new(cf)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| cf.to_string());
                    t.current_file = clean;
                }
                let dt = t.last_sample_at.elapsed().as_secs_f64();
                if dt >= 0.25 && bytes_done >= t.last_sample_bytes {
                    let inst_bps = ((bytes_done - t.last_sample_bytes) as f64 / dt) as u64;
                    t.speed_bps = if t.speed_bps == 0 {
                        inst_bps
                    } else {
                        (t.speed_bps * 6 + inst_bps * 4) / 10
                    };
                    t.last_sample_at = Instant::now();
                    t.last_sample_bytes = bytes_done;
                }
                t.updated_ms = now_ms();
            }
        }
        self.broadcast_state();
    }
}

pub fn is_trusted(contacts: &HashMap<String, String>, key: &str, name: &str) -> bool {
    if !key.is_empty() && contacts.contains_key(key) {
        return true;
    }
    let norm = format!("name:{}", name.trim().to_lowercase());
    if contacts.contains_key(&norm) {
        return true;
    }
    contacts
        .values()
        .any(|v| !v.is_empty() && v.eq_ignore_ascii_case(name.trim()))
}

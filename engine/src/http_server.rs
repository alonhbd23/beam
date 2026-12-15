//! Embedded async HTTP + SSE server for Desktop UI (127.0.0.1) and Wi-Fi 6 Turbo Drop (0.0.0.0).

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::airdrop_engine::AirDropHandle;
use crate::embedded_assets;
use crate::lan_engine::{self, unique_path};
use crate::state::{
    AutoAcceptMode, DiscoverMode, HistoryEntry, SharedState, StagedFile, TransferView, now_ms,
    random_hex,
};
use crate::thumb;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum UiAction {
    AnswerIncoming {
        id: String,
        accept: bool,
        #[serde(default)]
        trust_sender: bool,
    },
    Send {
        peer_id: String,
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default)]
        urls: Vec<String>,
    },
    Scan,
    SetSettings {
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        mode: Option<DiscoverMode>,
        #[serde(default)]
        auto_accept: Option<AutoAcceptMode>,
        #[serde(default)]
        theme: Option<String>,
        #[serde(default)]
        language: Option<String>,
    },
    ToggleTrust {
        key: String,
        name: String,
        trusted: bool,
    },
    StageFiles {
        paths: Vec<String>,
    },
    RemoveStaged {
        id: String,
    },
    ClearHistory,
    OpenPath {
        path: String,
    },
    RevealPath {
        path: String,
    },
    OpenDownloads,
}

pub async fn start_servers(
    state: SharedState,
    airdrop: AirDropHandle,
    ui_dir: PathBuf,
    assets_dir: PathBuf,
    ui_port: u16,
    turbo_port: u16,
    shutdown: tokio::sync::watch::Receiver<bool>,
) -> io::Result<(u16, u16)> {
    let ui_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, ui_port)).await?;
    let actual_ui_port = ui_listener.local_addr()?.port();

    let turbo_listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, turbo_port)).await {
        Ok(l) => l,
        Err(_) => TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await?,
    };
    let actual_turbo_port = turbo_listener.local_addr()?.port();
    {
        state.inner.lock().unwrap().turbo_port = actual_turbo_port;
    }

    let st1 = state.clone();
    let ad1 = airdrop.clone();
    let ui_dir1 = ui_dir.clone();
    let assets1 = assets_dir.clone();
    let mut stop1 = shutdown.clone();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = stop1.changed() => return,
                res = ui_listener.accept() => {
                    if let Ok((stream, _)) = res {
                        let st = st1.clone();
                        let ad = ad1.clone();
                        let ud = ui_dir1.clone();
                        let asd = assets1.clone();
                        tokio::spawn(async move {
                            let _ = serve_desktop_conn(stream, st, ad, ud, asd).await;
                        });
                    }
                }
            }
        }
    });

    let st2 = state.clone();
    let ui_dir2 = ui_dir;
    let assets2 = assets_dir;
    let mut stop2 = shutdown;
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = stop2.changed() => return,
                res = turbo_listener.accept() => {
                    if let Ok((stream, peer_addr)) = res {
                        let st = st2.clone();
                        let ud = ui_dir2.clone();
                        let asd = assets2.clone();
                        tokio::spawn(async move {
                            let _ = serve_turbo_conn(stream, peer_addr, st, ud, asd).await;
                        });
                    }
                }
            }
        }
    });

    Ok((actual_ui_port, actual_turbo_port))
}

struct ParsedHead {
    method: String,
    path: String,
    query: HashMap<String, String>,
    content_length: usize,
    leftover: Vec<u8>,
}

async fn read_http_head(stream: &mut TcpStream) -> io::Result<ParsedHead> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_double_crlf(&buf) {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "header too large"));
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "closed"));
        }
        buf.extend_from_slice(&chunk[..n]);
    };

    let head_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = head_str.lines();
    let req_line = lines
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "empty request"))?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_uppercase();
    let raw_target = parts.next().unwrap_or("/");
    let (raw_path, raw_query) = raw_target.split_once('?').unwrap_or((raw_target, ""));

    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = v.trim().parse().unwrap_or(0);
        }
    }

    Ok(ParsedHead {
        method,
        path: percent_decode(raw_path),
        query: parse_query(raw_query),
        content_length,
        leftover: buf[header_end + 4..].to_vec(),
    })
}

fn find_double_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

async fn read_small_body(stream: &mut TcpStream, head: &ParsedHead) -> io::Result<Vec<u8>> {
    if head.content_length > 8 * 1024 * 1024 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "body too large"));
    }
    let mut body = head.leftover.clone();
    while body.len() < head.content_length {
        let mut tmp = vec![0u8; (head.content_length - body.len()).min(16384)];
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(head.content_length);
    Ok(body)
}

async fn send_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

async fn send_json(stream: &mut TcpStream, status: &str, val: &serde_json::Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(val).unwrap_or_else(|_| b"{}".to_vec());
    send_response(stream, status, "application/json; charset=utf-8", &bytes).await
}

async fn serve_desktop_conn(
    mut stream: TcpStream,
    state: SharedState,
    airdrop: AirDropHandle,
    ui_dir: PathBuf,
    assets_dir: PathBuf,
) -> io::Result<()> {
    let _ = stream.set_nodelay(true);
    let head = read_http_head(&mut stream).await?;

    match (head.method.as_str(), head.path.as_str()) {
        ("GET", "/") | ("GET", "/index.html") => {
            let html = tokio::fs::read(ui_dir.join("desktop.html"))
                .await
                .unwrap_or_else(|_| embedded_assets::DESKTOP_HTML.to_vec());
            send_response(&mut stream, "200 OK", "text/html; charset=utf-8", &html).await
        }
        ("GET", "/assets/beam.svg") => {
            let svg = tokio::fs::read(assets_dir.join("beam.svg"))
                .await
                .unwrap_or_else(|_| embedded_assets::BEAM_SVG.to_vec());
            send_response(&mut stream, "200 OK", "image/svg+xml", &svg).await
        }
        ("GET", "/assets/qrcode.min.js") => {
            let js = tokio::fs::read(assets_dir.join("qrcode.min.js"))
                .await
                .unwrap_or_else(|_| embedded_assets::QRCODE_JS.to_vec());
            send_response(&mut stream, "200 OK", "application/javascript; charset=utf-8", &js).await
        }
        ("GET", p) if p.starts_with("/assets/devices/") => {
            let fname = Path::new(&p["/assets/devices/".len()..])
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("");
            let full = assets_dir.join("devices").join(fname);
            if let Ok(bytes) = tokio::fs::read(&full).await {
                let ct = if fname.ends_with(".svg") {
                    "image/svg+xml"
                } else {
                    "image/png"
                };
                send_response(&mut stream, "200 OK", ct, &bytes).await
            } else if let Some((ct, bytes)) = embedded_assets::get_device_asset(fname) {
                send_response(&mut stream, "200 OK", ct, bytes).await
            } else {
                send_response(&mut stream, "404 Not Found", "text/plain", b"Not Found").await
            }
        }
        ("GET", "/api/state") => {
            let snap = state.snapshot();
            let val = serde_json::to_value(snap).unwrap_or(serde_json::Value::Null);
            send_json(&mut stream, "200 OK", &val).await
        }
        ("GET", "/api/events") => {
            let sse_head = concat!(
                "HTTP/1.1 200 OK\r\n",
                "Content-Type: text/event-stream; charset=utf-8\r\n",
                "Cache-Control: no-cache\r\n",
                "Connection: keep-alive\r\n\r\n"
            );
            stream.write_all(sse_head.as_bytes()).await?;
            let mut rx = state.events_tx.subscribe();
            // Immediate initial snapshot
            let init = serde_json::to_string(&serde_json::json!({
                "type": "state",
                "data": state.snapshot(),
            }))
            .unwrap_or_default();
            stream
                .write_all(format!("data: {init}\n\n").as_bytes())
                .await?;
            stream.flush().await?;

            let mut keepalive = tokio::time::interval(Duration::from_secs(12));
            loop {
                tokio::select! {
                    _ = keepalive.tick() => {
                        if stream.write_all(b": keepalive\n\n").await.is_err() {
                            return Ok(());
                        }
                        let _ = stream.flush().await;
                    }
                    msg = rx.recv() => {
                        match msg {
                            Ok(json_line) => {
                                if stream.write_all(format!("data: {json_line}\n\n").as_bytes()).await.is_err() {
                                    return Ok(());
                                }
                                let _ = stream.flush().await;
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                                let snap = serde_json::to_string(&serde_json::json!({
                                    "type": "state",
                                    "data": state.snapshot(),
                                })).unwrap_or_default();
                                if stream.write_all(format!("data: {snap}\n\n").as_bytes()).await.is_err() {
                                    return Ok(());
                                }
                                let _ = stream.flush().await;
                            }
                            Err(_) => return Ok(()),
                        }
                    }
                }
            }
        }
        ("POST", "/api/browser-upload") => {
            let file_name = head
                .query
                .get("name")
                .cloned()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "upload.bin".into());
            let mode = head
                .query
                .get("mode")
                .cloned()
                .unwrap_or_else(|| "stage".into());
            let peer_id = head.query.get("peer_id").cloned().unwrap_or_default();

            let spool_dir = std::env::temp_dir().join("beam-outbound");
            let _ = tokio::fs::create_dir_all(&spool_dir).await;
            let dest = unique_path(&spool_dir, &file_name);
            let mut out = tokio::fs::File::create(&dest).await?;
            let total = head.content_length;
            let mut received = 0usize;
            if !head.leftover.is_empty() {
                let take = head.leftover.len().min(total);
                out.write_all(&head.leftover[..take]).await?;
                received += take;
            }
            let mut buf = vec![0u8; 256 << 10];
            while received < total {
                let want = (total - received).min(buf.len());
                let n = stream.read(&mut buf[..want]).await?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n]).await?;
                received += n;
            }
            out.flush().await?;
            let saved_str = dest.display().to_string();

            let act = if mode == "send" && !peer_id.is_empty() {
                UiAction::Send {
                    peer_id,
                    paths: vec![saved_str.clone()],
                    urls: Vec::new(),
                }
            } else {
                UiAction::StageFiles {
                    paths: vec![saved_str.clone()],
                }
            };
            match handle_action(&state, &airdrop, act).await {
                Ok(msg) => {
                    send_json(
                        &mut stream,
                        "200 OK",
                        &serde_json::json!({ "ok": true, "path": saved_str, "message": msg }),
                    )
                    .await
                }
                Err(err) => {
                    send_json(
                        &mut stream,
                        "400 Bad Request",
                        &serde_json::json!({ "ok": false, "error": err }),
                    )
                    .await
                }
            }
        }
        ("POST", "/api/action") => {
            let body = read_small_body(&mut stream, &head).await?;
            let parsed: Result<UiAction, _> = serde_json::from_slice(&body);
            match parsed {
                Ok(act) => match handle_action(&state, &airdrop, act).await {
                    Ok(msg) => {
                        send_json(
                            &mut stream,
                            "200 OK",
                            &serde_json::json!({ "ok": true, "message": msg }),
                        )
                        .await
                    }
                    Err(err) => {
                        send_json(
                            &mut stream,
                            "400 Bad Request",
                            &serde_json::json!({ "ok": false, "error": err }),
                        )
                        .await
                    }
                },
                Err(e) => {
                    send_json(
                        &mut stream,
                        "400 Bad Request",
                        &serde_json::json!({ "ok": false, "error": e.to_string() }),
                    )
                    .await
                }
            }
        }
        _ => send_response(&mut stream, "404 Not Found", "text/plain", b"Not Found").await,
    }
}

async fn handle_action(
    state: &SharedState,
    airdrop: &AirDropHandle,
    action: UiAction,
) -> Result<String, String> {
    match action {
        UiAction::AnswerIncoming {
            id,
            accept,
            trust_sender,
        } => {
            let pending = { state.inner.lock().unwrap().incoming.remove(&id) };
            if let Some(mut p) = pending {
                if accept && trust_sender {
                    state.trust_device(&p.view.sender_key, &p.view.sender_name, true);
                }
                if let Some(reply) = p.reply.take() {
                    let _ = reply.send(accept);
                }
                state.broadcast_state();
                Ok(if accept { "אושר" } else { "נדחה" }.into())
            } else {
                Err("הבקשה כבר נענתה או פג זמנה".into())
            }
        }
        UiAction::Send {
            peer_id,
            paths,
            urls,
        } => {
            let peer = {
                state
                    .inner
                    .lock()
                    .unwrap()
                    .peers
                    .get(&peer_id)
                    .cloned()
                    .ok_or_else(|| "המכשיר שנבחר כבר אינו בטווח".to_string())?
            };
            let path_bufs: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
            if peer.transport == "airdrop" {
                airdrop.send_to_peer(peer, path_bufs, urls).await?;
            } else {
                lan_engine::send_lan_files(state.clone(), peer, path_bufs).await?;
            }
            Ok("השליחה התחילה".into())
        }
        UiAction::Scan => {
            state.scan_trigger.notify_one();
            Ok("סורק מכשירי AirDrop קרובים…".into())
        }
        UiAction::SetSettings {
            name,
            mode,
            auto_accept,
            theme,
            language,
        } => {
            let mut need_reload = false;
            {
                let mut s = state.inner.lock().unwrap();
                if let Some(n) = name.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
                    && s.device_name != n
                {
                    s.device_name = n;
                    need_reload = true;
                }
                if let Some(m) = mode
                    && s.mode != m
                {
                    s.mode = m;
                    need_reload = true;
                }
                if let Some(aa) = auto_accept {
                    s.auto_accept = aa;
                }
                if let Some(th) = theme {
                    s.theme = th;
                }
                if let Some(lang) = language.filter(|l| matches!(l.as_str(), "en" | "he")) {
                    s.language = lang;
                }
            }
            state.save_config();
            if need_reload {
                state.reload_receiver.notify_one();
            }
            state.broadcast_state();
            Ok("Saved".into())
        }
        UiAction::ToggleTrust { key, name, trusted } => {
            state.trust_device(&key, &name, trusted);
            Ok("עודכן".into())
        }
        UiAction::StageFiles { paths } => {
            {
                let mut s = state.inner.lock().unwrap();
                for p_str in paths {
                    let p = PathBuf::from(&p_str);
                    if let Ok(meta) = std::fs::metadata(&p)
                        && meta.is_file()
                    {
                        let name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| "file".into());
                        s.staged.push(StagedFile {
                            id: random_hex(5),
                            name,
                            size: meta.len(),
                            path: p,
                        });
                    }
                }
            }
            state.broadcast_state();
            Ok("הקבצים מוכנים להורדה מהירה בטלפון".into())
        }
        UiAction::RemoveStaged { id } => {
            {
                let mut s = state.inner.lock().unwrap();
                if id == "*" {
                    s.staged.clear();
                } else {
                    s.staged.retain(|f| f.id != id);
                }
            }
            state.broadcast_state();
            Ok("הוסר".into())
        }
        UiAction::ClearHistory => {
            {
                state.inner.lock().unwrap().history.clear();
            }
            state.save_history();
            state.broadcast_state();
            Ok("ההיסטוריה נוקתה".into())
        }
        UiAction::OpenPath { path } => {
            open_system_target(&path);
            Ok("Opened".into())
        }
        UiAction::RevealPath { path } => {
            reveal_in_file_manager(Path::new(&path));
            Ok("Revealed".into())
        }
        UiAction::OpenDownloads => {
            let dir = { state.inner.lock().unwrap().download_dir.clone() };
            open_system_target(&dir.display().to_string());
            Ok("Downloads opened".into())
        }
    }
}

fn open_system_target(target: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", target])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(target).spawn();
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
}

fn reveal_in_file_manager(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn();
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn();
        return;
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        if let Ok(abs) = std::path::absolute(path)
            && let Ok(uri) = url::Url::from_file_path(&abs)
        {
            let arg = format!("[\"{}\"]", uri.as_str());
            let ok = std::process::Command::new("gdbus")
                .args([
                    "call",
                    "--session",
                    "--dest",
                    "org.freedesktop.FileManager1",
                    "--object-path",
                    "/org/freedesktop/FileManager1",
                    "--method",
                    "org.freedesktop.FileManager1.ShowItems",
                    &arg,
                    "",
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if ok {
                return;
            }
        }
        let dir = path.parent().unwrap_or(path);
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

async fn serve_turbo_conn(
    mut stream: TcpStream,
    peer_addr: SocketAddr,
    state: SharedState,
    ui_dir: PathBuf,
    assets_dir: PathBuf,
) -> io::Result<()> {
    let _ = stream.set_nodelay(true);
    let head = read_http_head(&mut stream).await?;

    if head.path == "/assets/beam.svg" {
        let svg = tokio::fs::read(assets_dir.join("beam.svg"))
            .await
            .unwrap_or_else(|_| embedded_assets::BEAM_SVG.to_vec());
        return send_response(&mut stream, "200 OK", "image/svg+xml", &svg).await;
    }

    let expected_token = { state.inner.lock().unwrap().turbo_token.clone() };
    let prefix = format!("/drop/{expected_token}");
    if !head.path.starts_with(&prefix) {
        return send_response(
            &mut stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            b"Invalid or expired Beam QR session. Scan the active QR code in Beam.",
        )
        .await;
    }

    let sub = &head.path[prefix.len()..];
    match (head.method.as_str(), sub) {
        ("GET", "") | ("GET", "/") => {
            let html = tokio::fs::read(ui_dir.join("mobile.html"))
                .await
                .unwrap_or_else(|_| embedded_assets::MOBILE_HTML.to_vec());
            send_response(&mut stream, "200 OK", "text/html; charset=utf-8", &html).await
        }
        ("GET", "/staged") => {
            let (dev_name, staged) = {
                let s = state.inner.lock().unwrap();
                (s.device_name.clone(), s.staged.clone())
            };
            send_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({
                    "device_name": dev_name,
                    "staged": staged,
                }),
            )
            .await
        }
        ("GET", s) if s.starts_with("/download/") => {
            let fid = &s["/download/".len()..];
            let found = {
                state
                    .inner
                    .lock()
                    .unwrap()
                    .staged
                    .iter()
                    .find(|f| f.id == fid)
                    .map(|f| (f.name.clone(), f.size, f.path.clone()))
            };
            let Some((name, size, path)) = found else {
                return send_response(&mut stream, "404 Not Found", "text/plain", b"File not found")
                    .await;
            };
            let mut file = tokio::fs::File::open(&path).await?;
            let safe_name = name.replace('"', "_");
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {size}\r\nContent-Disposition: attachment; filename=\"{safe_name}\"\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(hdr.as_bytes()).await?;
            let mut buf = vec![0u8; 256 << 10];
            loop {
                let n = file.read(&mut buf).await?;
                if n == 0 {
                    break;
                }
                stream.write_all(&buf[..n]).await?;
            }
            stream.flush().await
        }
        ("POST", "/upload") => {
            let file_name = head
                .query
                .get("name")
                .cloned()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "turbo-upload.bin".into());
            let sender_label = head
                .query
                .get("sender")
                .cloned()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("iPhone · {}", peer_addr.ip()));
            let total = head.content_length as u64;
            let download_dir = { state.inner.lock().unwrap().download_dir.clone() };
            let dest = unique_path(&download_dir, &file_name);

            let tid = format!("turbo-{}", random_hex(5));
            {
                let mut s = state.inner.lock().unwrap();
                s.transfers.insert(
                    0,
                    TransferView {
                        id: tid.clone(),
                        peer_id: None,
                        direction: "receive".into(),
                        peer_name: sender_label.clone(),
                        peer_model: "Turbo Wi-Fi 6".into(),
                        device_kind: "iphone".into(),
                        transport: "turbo".into(),
                        status: "transferring".into(),
                        bytes_done: 0,
                        bytes_total: total,
                        speed_bps: 0,
                        current_file: file_name.clone(),
                        summary: file_name.clone(),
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
            state.broadcast_state();

            let mut out = tokio::fs::File::create(&dest).await?;
            let mut received = 0u64;
            if !head.leftover.is_empty() {
                let take = head.leftover.len().min(head.content_length);
                out.write_all(&head.leftover[..take]).await?;
                received += take as u64;
            }
            let mut buf = vec![0u8; 256 << 10];
            let mut last_emit = Instant::now();
            while received < total {
                let want = ((total - received) as usize).min(buf.len());
                let n = stream.read(&mut buf[..want]).await?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n]).await?;
                received += n as u64;
                if last_emit.elapsed() >= Duration::from_millis(70) || received == total {
                    last_emit = Instant::now();
                    state.update_transfer_progress(&tid, received, Some(total), Some(&file_name));
                }
            }
            out.flush().await?;

            let thumb_uri = thumb::make_data_uri(&dest).await;
            let saved_str = dest.display().to_string();
            {
                let mut s = state.inner.lock().unwrap();
                if let Some(t) = s.transfers.iter_mut().find(|t| t.id == tid) {
                    t.status = "completed".into();
                    t.bytes_done = received;
                    t.bytes_total = received;
                    t.thumbnail = thumb_uri.clone();
                    t.saved_paths = vec![saved_str.clone()];
                    t.updated_ms = now_ms();
                }
            }
            state.record_history(HistoryEntry {
                id: tid,
                direction: "receive".into(),
                peer_name: sender_label,
                peer_model: "Turbo Wi-Fi 6".into(),
                device_kind: "iphone".into(),
                transport: "turbo".into(),
                summary: file_name,
                total_bytes: received,
                thumbnail: thumb_uri,
                paths: vec![saved_str.clone()],
                urls: Vec::new(),
                timestamp_ms: now_ms(),
            });

            send_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({ "ok": true, "saved": saved_str, "bytes": received }),
            )
            .await
        }
        _ => send_response(&mut stream, "404 Not Found", "text/plain", b"Not Found").await,
    }
}

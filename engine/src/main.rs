#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod airdrop_engine;
#[cfg(not(target_os = "linux"))]
#[path = "airdrop_stub.rs"]
mod airdrop_engine;

mod base64_util;
#[cfg(target_os = "linux")]
mod bluez;
mod embedded_assets;
mod http_server;
mod lan_engine;
mod state;
mod thumb;

use std::path::PathBuf;

use crate::airdrop_engine::AirDropHandle;
use crate::state::SharedState;

fn resolve_project_root() -> PathBuf {
    if let Ok(root) = std::env::var("BEAM_ROOT") {
        let p = PathBuf::from(root);
        if p.join("ui/desktop.html").exists() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent();
        while let Some(dir) = cur {
            if dir.join("ui/desktop.html").exists() {
                return dir.to_path_buf();
            }
            let share = dir.join("../share/beam");
            if share.join("ui/desktop.html").exists() {
                return share;
            }
            cur = dir.parent();
        }
    }
    if let Some(data) = dirs::data_local_dir() {
        let installed = data.join("beam");
        if installed.join("ui/desktop.html").exists() {
            return installed;
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn launch_app_window(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let candidates = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        ];
        for bin in candidates {
            if std::path::Path::new(bin).exists() {
                let _ = std::process::Command::new(bin)
                    .arg(format!("--app={url}"))
                    .arg("--window-size=960,650")
                    .spawn();
                return;
            }
        }
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let args: Vec<String> = std::env::args().collect();
    let demo_lang = args
        .iter()
        .position(|a| a == "--demo")
        .map(|i| args.get(i + 1).cloned().unwrap_or_else(|| "en".into()));
    let open_window = args.iter().any(|a| a == "--open-window")
        || (cfg!(target_os = "windows") && !args.iter().any(|a| a == "--headless"));

    let project_root = resolve_project_root();
    let ui_dir = project_root.join("ui");
    let assets_dir = project_root.join("assets");

    let desired_ui_port: u16 = args
        .iter()
        .position(|a| a == "--ui-port")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .or_else(|| std::env::var("BEAM_UI_PORT").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(47821);
    let desired_turbo_port: u16 = args
        .iter()
        .position(|a| a == "--turbo-port")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .or_else(|| std::env::var("BEAM_TURBO_PORT").ok().and_then(|s| s.parse().ok()))
        .unwrap_or(28005);

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let state = SharedState::load(desired_turbo_port);

    let airdrop = if let Some(lang) = &demo_lang {
        state.seed_demo(lang);
        AirDropHandle::mock(state.clone())
    } else {
        lan_engine::start(state.clone(), shutdown_rx.clone());
        AirDropHandle::start(state.clone(), shutdown_rx.clone())
    };

    let (ui_port, turbo_port) = http_server::start_servers(
        state.clone(),
        airdrop,
        ui_dir,
        assets_dir,
        desired_ui_port,
        desired_turbo_port,
        shutdown_rx,
    )
    .await?;

    let ui_url = format!("http://127.0.0.1:{ui_port}");

    if demo_lang.is_none()
        && let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR")
    {
        let info = serde_json::json!({
            "pid": std::process::id(),
            "ui_url": ui_url,
            "ui_port": ui_port,
            "turbo_port": turbo_port,
        });
        let _ = std::fs::write(
            PathBuf::from(runtime_dir).join("beam-engine.json"),
            serde_json::to_string_pretty(&info).unwrap_or_default(),
        );
    }

    println!("BEAM_READY {ui_url} turbo={turbo_port}");

    if open_window {
        launch_app_window(&ui_url);
    }

    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate())?;
        let mut sigint = signal(SignalKind::interrupt())?;
        tokio::select! {
            _ = sigterm.recv() => {}
            _ = sigint.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await?;
    }

    let _ = shutdown_tx.send(true);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    Ok(())
}

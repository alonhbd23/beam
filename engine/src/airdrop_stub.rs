//! Cross-platform AirDrop handle stub for Windows & non-Linux OSes (where LAN & Turbo Wi-Fi 6 run natively).

use std::path::PathBuf;

use crate::state::{PeerEndpoint, SharedState};

#[derive(Clone)]
pub struct AirDropHandle;

impl AirDropHandle {
    pub fn mock(_state: SharedState) -> Self {
        Self
    }

    pub fn start(state: SharedState, _shutdown: tokio::sync::watch::Receiver<bool>) -> Self {
        {
            let mut s = state.inner.lock().unwrap();
            s.radio.state = "lan_ready".into();
            s.radio.interface = "lan".into();
            s.radio.detail = "Beam LAN & Turbo Wi-Fi 6 Active".into();
        }
        state.broadcast_state();
        Self
    }

    pub async fn send_to_peer(
        &self,
        _peer: PeerEndpoint,
        _paths: Vec<PathBuf>,
        _urls: Vec<String>,
    ) -> Result<(), String> {
        Err("Direct AWDL AirDrop requires Linux with Owly; use Beam LAN or Turbo QR on Windows.".into())
    }
}

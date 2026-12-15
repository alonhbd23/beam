#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
SHARE_DIR="${HOME}/.local/share/beam"
APP_DIR="${HOME}/.local/share/applications"
ICON_ROOT="${HOME}/.local/share/icons/hicolor"
SYSTEMD_DIR="${HOME}/.config/systemd/user"

echo "==> Building Beam Engine (release)..."
if [[ -f "${REPO_DIR}/Cargo.toml" ]]; then
  (cd "${REPO_DIR}" && cargo build --release -p beam-engine)
  ENGINE_SRC="${REPO_DIR}/target/release/beam-engine"
elif [[ -f "${REPO_DIR}/beam-engine" ]]; then
  ENGINE_SRC="${REPO_DIR}/beam-engine"
else
  echo "Error: Could not find Cargo.toml or prebuilt beam-engine binary." >&2
  exit 1
fi

echo "==> Installing binaries and UI assets..."
mkdir -p "${BIN_DIR}" "${SHARE_DIR}" "${APP_DIR}" "${SYSTEMD_DIR}"
install -m 755 "${ENGINE_SRC}" "${BIN_DIR}/beam-engine"
install -m 755 "${REPO_DIR}/beam-app.py" "${SHARE_DIR}/beam-app.py"
ln -sf "${SHARE_DIR}/beam-app.py" "${BIN_DIR}/beam"

rm -rf "${SHARE_DIR}/ui" "${SHARE_DIR}/assets"
cp -r "${REPO_DIR}/ui" "${SHARE_DIR}/ui"
cp -r "${REPO_DIR}/assets" "${SHARE_DIR}/assets"

echo "==> Installing desktop icons and launcher..."
mkdir -p "${ICON_ROOT}/scalable/apps" \
         "${ICON_ROOT}/128x128/apps" \
         "${ICON_ROOT}/256x256/apps" \
         "${ICON_ROOT}/512x512/apps"

cp "${REPO_DIR}/assets/beam.svg" "${ICON_ROOT}/scalable/apps/beam.svg"
cp "${REPO_DIR}/assets/beam-128.png" "${ICON_ROOT}/128x128/apps/beam.png"
cp "${REPO_DIR}/assets/beam-256.png" "${ICON_ROOT}/256x256/apps/beam.png"
cp "${REPO_DIR}/assets/beam-512.png" "${ICON_ROOT}/512x512/apps/beam.png"
gtk-update-icon-cache -f -t "${ICON_ROOT}" >/dev/null 2>&1 || true

cat > "${APP_DIR}/beam.desktop" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=Beam
GenericName=AirDrop & Local File Sharing
Comment=Share files instantly with iPhone, iPad, Mac, Linux, and Windows
Exec=${BIN_DIR}/beam %F
Icon=beam
Terminal=false
Categories=Network;FileTransfer;Utility;
Keywords=AirDrop;Share;Transfer;WiFi;iPhone;Mac;Beam;
StartupNotify=true
StartupWMClass=io.beam.App
EOF
cp "${APP_DIR}/beam.desktop" "${APP_DIR}/io.beam.App.desktop"
update-desktop-database "${APP_DIR}" >/dev/null 2>&1 || true

cat > "${SYSTEMD_DIR}/beam-engine.service" <<EOF
[Unit]
Description=Beam AirDrop & Wi-Fi 6 Turbo Engine
After=network.target

[Service]
Type=simple
Environment=BEAM_ROOT=${SHARE_DIR}
Environment=BEAM_TURBO_PORT=28005
ExecStart=${BIN_DIR}/beam-engine
Restart=always
RestartSec=2

[Install]
WantedBy=default.target
EOF

systemctl --user daemon-reload || true
systemctl --user enable --now beam-engine.service || true

echo ""
echo "Beam installed successfully!"
echo "  • Launch desktop UI:  ${BIN_DIR}/beam"
echo "  • Optional (for native Apple AWDL AirDrop radio, ensure owlyd D-Bus service is installed; see README.md)"
echo "  • Optional (if UFW firewall is enabled, allow Turbo Wi-Fi 6 QR + LAN port):"
echo "      sudo ufw allow 28005/tcp && sudo ufw allow 47820/udp"

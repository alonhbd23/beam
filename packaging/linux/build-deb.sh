#!/usr/bin/env bash
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
VERSION="${1:-2.1.0}"
ARCH="amd64"
PKG_NAME="beam_${VERSION}_${ARCH}"
STAGE="${REPO_DIR}/dist/${PKG_NAME}"

rm -rf "${STAGE}"
mkdir -p "${STAGE}/DEBIAN" \
         "${STAGE}/usr/bin" \
         "${STAGE}/usr/share/beam" \
         "${STAGE}/usr/share/applications" \
         "${STAGE}/usr/share/icons/hicolor/scalable/apps" \
         "${STAGE}/usr/share/icons/hicolor/128x128/apps" \
         "${STAGE}/usr/share/icons/hicolor/256x256/apps" \
         "${STAGE}/usr/share/icons/hicolor/512x512/apps" \
         "${STAGE}/usr/lib/systemd/user"

install -m 755 "${REPO_DIR}/target/release/beam-engine" "${STAGE}/usr/bin/beam-engine"
install -m 755 "${REPO_DIR}/beam-app.py" "${STAGE}/usr/bin/beam"
cp -r "${REPO_DIR}/ui" "${STAGE}/usr/share/beam/ui"
cp -r "${REPO_DIR}/assets" "${STAGE}/usr/share/beam/assets"

cp "${REPO_DIR}/assets/beam.svg" "${STAGE}/usr/share/icons/hicolor/scalable/apps/beam.svg"
cp "${REPO_DIR}/assets/beam-128.png" "${STAGE}/usr/share/icons/hicolor/128x128/apps/beam.png"
cp "${REPO_DIR}/assets/beam-256.png" "${STAGE}/usr/share/icons/hicolor/256x256/apps/beam.png"
cp "${REPO_DIR}/assets/beam-512.png" "${STAGE}/usr/share/icons/hicolor/512x512/apps/beam.png"

cat > "${STAGE}/usr/share/applications/beam.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Version=1.0
Name=Beam
GenericName=AirDrop & Local File Sharing
Comment=Share files instantly with iPhone, iPad, Mac, Linux, and Windows
Exec=/usr/bin/beam %F
Icon=beam
Terminal=false
Categories=Network;FileTransfer;Utility;
Keywords=AirDrop;Share;Transfer;WiFi;iPhone;Mac;Beam;
StartupNotify=true
StartupWMClass=io.beam.App
EOF

cat > "${STAGE}/usr/lib/systemd/user/beam-engine.service" <<'EOF'
[Unit]
Description=Beam AirDrop & Wi-Fi 6 Turbo Engine
After=network.target

[Service]
Type=simple
Environment=BEAM_ROOT=/usr/share/beam
Environment=BEAM_TURBO_PORT=28005
ExecStart=/usr/bin/beam-engine
Restart=always
RestartSec=2

[Install]
WantedBy=default.target
EOF

cat > "${STAGE}/DEBIAN/control" <<EOF
Package: beam
Version: ${VERSION}
Section: net
Priority: optional
Architecture: ${ARCH}
Depends: python3
Recommends: python3-gi, gir1.2-gtk-3.0, gir1.2-webkit2-4.1, iw
Maintainer: Alon Bendavid <alonhbd23@gmail.com>
Homepage: https://alonhbd23.github.io/beam/
Description: Apple-grade AirDrop & 100 MB/s Wi-Fi 6 file sharing for Linux
 Beam brings native Apple AirDrop (AWDL + BLE) and 100 MB/s Wi-Fi 6 QR file
 sharing to Linux desktops inside a Spatial Glass radar interface built in Rust.
EOF

cat > "${STAGE}/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database /usr/share/applications >/dev/null 2>&1 || true
fi
exit 0
EOF
chmod 755 "${STAGE}/DEBIAN/postinst"

mkdir -p "${REPO_DIR}/dist"
dpkg-deb --build --root-owner-group "${STAGE}" "${REPO_DIR}/dist/${PKG_NAME}.deb"
echo "Built ${REPO_DIR}/dist/${PKG_NAME}.deb"

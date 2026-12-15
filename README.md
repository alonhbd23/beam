<div align="center">
  <img src="assets/beam.svg" width="96" height="96" alt="Beam Logo" />
  <h1>Beam</h1>
  <p><strong>Apple-grade AirDrop &amp; 100 MB/s Wi-Fi 6 file sharing for Linux and Windows</strong></p>
  <p>
    <a href="https://github.com/alonhbd23/beam/releases/latest"><img src="https://img.shields.io/github/v/release/alonhbd23/beam?color=007AFF&label=Release" alt="Latest Release" /></a>
    <a href="https://github.com/alonhbd23/beam/actions/workflows/ci.yml"><img src="https://github.com/alonhbd23/beam/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-007AFF.svg" alt="MIT License" /></a>
    <img src="https://img.shields.io/badge/Platform-Linux%20%7C%20Windows-10B981.svg" alt="Linux and Windows" />
    <img src="https://img.shields.io/badge/Engine-Rust-0F172A.svg?logo=rust" alt="Built with Rust" />
  </p>
  <p>
    <a href="https://github.com/alonhbd23/beam/releases/latest/download/Beam-Setup-x86_64.exe"><strong>⬇ Windows Installer (.exe)</strong></a>
    &nbsp;·&nbsp;
    <a href="https://github.com/alonhbd23/beam/releases/latest/download/beam_2.1.0_amd64.deb"><strong>⬇ Linux Ubuntu/Debian (.deb)</strong></a>
    &nbsp;·&nbsp;
    <a href="https://alonhbd23.github.io/beam/">Official Website</a>
  </p>
</div>

---

**Beam** brings a true Apple AirDrop experience to **Linux** and **Windows** desktops. Powered by a lightweight native **Rust** engine and a macOS Sequoia-inspired **Spatial Glass** interface, Beam lets you beam photos, 4K videos, folders, and links between iPhones, iPads, Macs, Linux workstations, and Windows PCs — completely offline on your local network, with zero cloud uploads and zero file-size limits.

<p align="center">
  <img src="docs/screenshots/beam-demo.gif" width="880" alt="Beam Live Demo — 4K Transfer, Turbo Wi-Fi 6 QR, and Dark Mode" />
</p>

<table>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/beam-radar-light.png" alt="Beam Radar Light Mode" />
      <br /><sub><strong>Spatial Glass Radar (Light)</strong></sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/beam-radar-dark.png" alt="Beam Midnight Dark Mode" />
      <br /><sub><strong>Midnight Spatial Glass (Dark)</strong></sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="docs/screenshots/beam-turbo-qr.png" alt="Beam Turbo Wi-Fi 6 QR Sheet" />
      <br /><sub><strong>100 MB/s Wi-Fi 6 Turbo QR (Zero Phone App)</strong></sub>
    </td>
    <td align="center" width="50%">
      <img src="docs/screenshots/beam-rtl-hebrew.png" alt="Beam Native RTL Localization" />
      <br /><sub><strong>English + Native RTL (Hebrew)</strong></sub>
    </td>
  </tr>
</table>

---

## Three Transports, One Radar

| Transport | Platforms | Speed | Phone App Needed? | Best For |
| :--- | :--- | :--- | :---: | :--- |
| **Native Apple AirDrop (AWDL + BLE)** | Linux ↔ iPhone / iPad / Mac | ~15–30 MB/s | **No** (Native iOS/macOS Share Sheet) | Instant 1-tap AirDrop straight from iOS Photos, Files, or Safari without dropping home Wi-Fi |
| **Turbo Wi-Fi 6 QR Drop** | Linux & Windows ↔ iPhone / Android / Tablet | **60–120 MB/s** | **No** (Point phone camera at QR) | Multi-gigabyte 4K ProRes `.MOV` videos & batch camera rolls at full Wi-Fi 6 router speed |
| **Beam LAN Mesh** | Linux ↔ Windows ↔ Linux | **80–120+ MB/s** | Desktop Beam app | Zero-config peer discovery & direct TCP streaming across workstations |

---

## Highlights

- **Real iOS & macOS Share Sheet Integration (Linux):** Advertises over Apple Wireless Direct Link (`awdl0`) and Bluetooth Low Energy (`BlueZ`) so your PC appears directly inside your iPhone's native AirDrop tray with a desktop workstation icon — **without disconnecting your home Wi-Fi**.
- **Zero-App Turbo QR for Windows & Linux:** Open **Turbo QR** and point your iPhone or Android camera at the screen. A mobile Spatial Glass drop sheet opens directly in Safari/Chrome over your local 5 GHz / 6 GHz Wi-Fi router for full-bandwidth streaming.
- **Smart Trusted Devices & Auto-Accept:** Star your own iPhone or MacBook once to bypass repetitive confirmation prompts (`Auto-Accept All`, `Trusted Devices`, or `Ask Every Time`).
- **Apple Hardware Archetypes & Live Progress HUD:** Automatically identifies nearby `iPhone`, `MacBook Pro`, `iPad`, `Mac`, and `Workstation PC` models with custom vector hardware art, circular progress rings, live `MB/s` throughput, and media thumbnails.
- **Bilingual Out of the Box (`EN` / `עב`):** Ships with **English** as the default language plus complete native RTL **Hebrew** localization toggleable in one click.

---

## Quick Start — Linux

### Option A: 1-Click `.deb` Package (Ubuntu, Debian, Mint, Pop!_OS)

Download **[`beam_2.1.0_amd64.deb`](https://github.com/alonhbd23/beam/releases/latest/download/beam_2.1.0_amd64.deb)** and double-click it to install (or run `sudo apt install ./beam_2.1.0_amd64.deb`).

### Option B: 1-Line Prebuilt Install (Any Linux Distro — No Rust Required)

```bash
curl -fsSL https://alonhbd23.github.io/beam/install.sh | bash
```

### Option C: Build from Source

- **Prerequisites:** Rust (`rustup`) + GTK 3 / WebKit2GTK 4.1:
  - **Ubuntu / Debian:**
    ```bash
    sudo apt update
    sudo apt install -y build-essential python3-gi gir1.2-gtk-3.0 gir1.2-webkit2-4.1 iw
    ```
  - **Fedora:**
    ```bash
    sudo dnf install -y gcc python3-gobject gtk3 webkit2gtk4.1 iw
    ```
  - **Arch Linux:**
    ```bash
    sudo pacman -S --needed base-devel python-gobject gtk3 webkit2gtk-4.1 iw
    ```

### 2. Build & Install

```bash
git clone https://github.com/alonhbd23/beam.git
cd beam
./scripts/install-linux.sh
```

This builds `beam-engine` in release mode, installs the **Beam** desktop application launcher and icons, and starts the background user service (`beam-engine.service`).

### 3. Enable Native Apple AirDrop Radio (`owlyd`, Optional on Linux)

Beam's LAN Mesh and 100 MB/s Turbo Wi-Fi 6 QR work out of the box with zero root permissions. To also enable direct Apple AirDrop (`awdl0` raw 802.11 action frames alongside your normal Wi-Fi connection on Intel `iwlwifi`, MediaTek `mt76`, or Atheros chipsets), install or start the **Owly** radio lease D-Bus service (`vendor/owlyd` / [t4t5/owly](https://github.com/t4t5/owly)):

```bash
cargo build --release -p owlyd
sudo install -Dm755 target/release/owlyd /usr/lib/owly/owlyd
```

If you run `ufw` or another host firewall, allow the local Turbo QR (`28005/tcp`) and Beam LAN discovery (`47820/udp`) ports on your home network:

```bash
sudo ufw allow 28005/tcp
sudo ufw allow 47820/udp
```

Launch Beam from your desktop app grid or run:

```bash
~/.local/bin/beam
```

---

## Quick Start — Windows (10 / 11)

On Windows, Beam runs **Beam LAN Mesh** (PC-to-PC) and **Turbo Wi-Fi 6 QR Drop** (instant iPhone, iPad, and Android sharing at full Wi-Fi 6 router speeds) in a frameless native app window using Edge/Chrome WebView, with one-click `Explorer` file reveal.

### Option A: 1-Click Graphical Setup `.exe` (Recommended)

1. Download **[`Beam-Setup-x86_64.exe`](https://github.com/alonhbd23/beam/releases/latest/download/Beam-Setup-x86_64.exe)** (or standalone single-file **[`Beam-Portable-x86_64.exe`](https://github.com/alonhbd23/beam/releases/latest/download/Beam-Portable-x86_64.exe)**).
2. Double-click **`Beam-Setup-x86_64.exe`** — installs Beam with Start Menu & Desktop shortcuts and opens Beam immediately (no Rust or admin permissions required).

### Option B: Build from Source with PowerShell

1. Install [Rust for Windows (`rustup-init.exe`)](https://rustup.rs/).
2. Run in **PowerShell**:

```powershell
git clone https://github.com/alonhbd23/beam.git
cd beam
powershell -ExecutionPolicy Bypass -File .\scripts\install-windows.ps1
```

This compiles `beam-engine.exe`, installs Beam into `%LOCALAPPDATA%\Beam`, and creates **Beam** shortcuts on your Desktop and Start Menu. When Windows Defender Firewall prompts on first launch, allow Beam on **Private networks**.

---

## Project Architecture

```text
beam/
├── engine/                  # Cross-platform Rust daemon (Linux & Windows)
│   └── src/
│       ├── airdrop_engine.rs  # Linux AWDL + BLE + Apple AirDrop HTTPS/TLS receiver & sender
│       ├── airdrop_stub.rs    # Non-Linux cross-platform fallback stub
│       ├── bluez.rs           # BlueZ BLE AirDrop proximity discovery trigger
│       ├── lan_engine.rs      # Cross-platform Beam-to-Beam UDP discovery + TCP streaming
│       ├── http_server.rs     # Local UI API, SSE event stream & streaming Wi-Fi 6 Turbo QR server
│       ├── thumb.rs           # Zero-copy JPEG/video preview generator
│       └── state.rs           # Persistent settings, trusted contacts & transfer state machine
├── vendor/                  # Vendored & enhanced Owly crates (AWDL 802.11 + AirDrop CPIO/TLS)
├── ui/
│   ├── desktop.html         # Spatial Glass Radar UI (English + Hebrew RTL, Light & Dark)
│   └── mobile.html          # Zero-install mobile drop UI served via Turbo QR
├── assets/                  # App icons (.svg, .png, .ico), device hardware renders & QR encoder
├── beam-app.py              # Native Linux GTK3 + WebKit2 Wayland shell & desktop notifications
└── scripts/                 # One-step installers for Linux (bash) and Windows (PowerShell)
```

### Configuration

Settings and trusted devices are stored locally at:
- **Linux:** `~/.config/Beam/config.json`
- **Windows:** `%APPDATA%\Beam\config.json`

Received files are saved directly to your system `Downloads` folder (`~/Downloads` or `%USERPROFILE%\Downloads`) with automatic collision-safe naming.

---

## Credits & License

- Licensed under the **[MIT License](LICENSE)**.
- Linux Apple Wireless Direct Link (`AWDL`) and AirDrop protocol crates in `vendor/` are adapted from **[Owly](https://github.com/t4t5/owly)** by T4T5 (MIT License), enhanced in Beam with live CPIO byte-level progress events, desktop workstation model identification, uncompressed fast-path streaming for media, and extended user-prompt windows. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for full notices.

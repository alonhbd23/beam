# Contributing to Beam

Thank you for helping improve **Beam**! Contributions across Linux Wi-Fi/AWDL compatibility, Windows shell integration, UI polish, and new localizations are warmly welcome.

## Development Setup

### Linux
```bash
cargo check -p beam-engine
cargo build --release -p beam-engine
python3 ./beam-app.py
```

### Cross-Checking Windows Compilation from Linux
```bash
rustup target add x86_64-pc-windows-gnu
cargo check -p beam-engine --target x86_64-pc-windows-gnu
```

### Windows (10 / 11)
```powershell
cargo build --release -p beam-engine
.\target\release\beam-engine.exe --open-window
```

## Pull Request Guidelines
1. Keep `cargo check -p beam-engine` warning-free on both Linux and Windows targets.
2. When adding UI strings in `ui/desktop.html` or `ui/mobile.html`, add keys to the `I18N` dictionary (`en` + any additional locales) and verify both LTR and RTL layouts.
3. Never commit personal LAN IP addresses, Wi-Fi SSIDs, or machine-specific paths.

By submitting a contribution, you agree that your contribution is licensed under the project's [MIT License](LICENSE).

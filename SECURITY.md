# Security Policy

## Architecture & Threat Model

Beam operates strictly on local networks without external cloud relays:
- **Local Desktop UI API (`127.0.0.1:47821`):** Bound exclusively to localhost (`127.0.0.1`) so peers on the LAN cannot invoke local UI control endpoints.
- **Turbo Wi-Fi 6 QR Server (`0.0.0.0:28005`):** Uses an ephemeral per-session random cryptographic token (`/drop/<token>`) and validates/sanitizes all incoming filenames to prevent path traversal outside the user's `Downloads` directory.
- **Native AirDrop & LAN Transfers:** Respects user-configured visibility (`Everyone`, `Trusted Only`, `Off`) and incoming consent policy (`Ask Every Time`, `Trusted Devices`, `Auto-Accept All`).

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `2.1.x` | Yes |

## Reporting a Vulnerability

Please report security issues privately via [GitHub Private Vulnerability Reporting](https://github.com/alonhbd23/beam/security/advisories/new) rather than opening a public issue. We aim to acknowledge reports within 48 hours.

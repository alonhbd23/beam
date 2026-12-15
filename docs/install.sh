#!/usr/bin/env bash
set -euo pipefail

echo "==> Installing Beam (Prebuilt Linux x86_64 Release)..."
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${TMP_DIR}"' EXIT

URL="https://github.com/alonhbd23/beam/releases/latest/download/beam-linux-x86_64.tar.gz"
curl -fsSL "${URL}" -o "${TMP_DIR}/beam.tar.gz"
tar -xzf "${TMP_DIR}/beam.tar.gz" -C "${TMP_DIR}"

bash "${TMP_DIR}/beam-linux-x86_64/scripts/install-linux.sh"

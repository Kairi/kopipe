#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PLUGIN_DIR="${HOME}/.config/omarchy/plugins/kairi.kopipe"
SYSTEMD_DIR="${HOME}/.config/systemd/user"
BIN_DIR="${HOME}/.local/bin"

echo "==> Building kopipe (release)..."
cargo build --release --bin kopipe --manifest-path "${ROOT_DIR}/Cargo.toml"

echo "==> Installing binary to ${BIN_DIR}/kopipe"
mkdir -p "${BIN_DIR}"
install -m755 "${ROOT_DIR}/target/release/kopipe" "${BIN_DIR}/kopipe"

echo "==> Installing systemd user service to ${SYSTEMD_DIR}/kopipe.service"
mkdir -p "${SYSTEMD_DIR}"
install -m644 "${ROOT_DIR}/omarchy/kopipe.service" "${SYSTEMD_DIR}/kopipe.service"
systemctl --user daemon-reload
systemctl --user enable --now kopipe.service

echo "==> Installing Omarchy QML bar plugin to ${PLUGIN_DIR}"
mkdir -p "${PLUGIN_DIR}"
install -m644 "${ROOT_DIR}/omarchy/plugin/manifest.json" "${PLUGIN_DIR}/manifest.json"
install -m644 "${ROOT_DIR}/omarchy/plugin/BarWidget.qml" "${PLUGIN_DIR}/BarWidget.qml"

if command -v omarchy >/dev/null 2>&1; then
  omarchy plugin validate "${PLUGIN_DIR}"
  echo "==> Plugin validated! Enable it on the Omarchy bar with:"
  echo "    omarchy plugin enable kairi.kopipe --section right"
fi

echo "==> Done! Check daemon status with: kopipe status"

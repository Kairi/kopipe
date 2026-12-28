#!/usr/bin/env bash
set -euo pipefail

REPO="${KOPIPE_REPO:-Kairi/kopipe}"
BIN_DIR="${KOPIPE_BIN_DIR:-${HOME}/.local/bin}"
VERSION="${KOPIPE_VERSION:-latest}"

OS="$(uname -s)"
ARCH="$(uname -m)"

case "${OS}" in
  Linux)  OS_TAG="linux" ;;
  Darwin) OS_TAG="macos" ;;
  *)
    echo "Unsupported OS: ${OS}" >&2
    exit 1
    ;;
esac

case "${ARCH}" in
  x86_64|amd64) ARCH_TAG="x86_64" ;;
  arm64|aarch64) ARCH_TAG="aarch64" ;;
  *)
    echo "Unsupported architecture: ${ARCH}" >&2
    exit 1
    ;;
esac

ASSET="kopipe-${OS_TAG}-${ARCH_TAG}.tar.gz"
if [ "${VERSION}" = "latest" ]; then
  URL="https://github.com/${REPO}/releases/latest/download/${ASSET}"
else
  URL="https://github.com/${REPO}/releases/download/${VERSION}/${ASSET}"
fi

mkdir -p "${BIN_DIR}"
# Stage beside the destination so the tested executable can replace it atomically.
TMP_DIR="$(mktemp -d "${BIN_DIR}/.kopipe-install.XXXXXXXX")"
trap 'rm -rf "${TMP_DIR}"' EXIT

echo "==> Installing kopipe (${OS_TAG}/${ARCH_TAG}) to ${BIN_DIR}/kopipe"
if command -v curl >/dev/null 2>&1 && curl -fsSL "${URL}" -o "${TMP_DIR}/${ASSET}" 2>/dev/null; then
  if ! curl -fsSL "${URL}.sha256" -o "${TMP_DIR}/${ASSET}.sha256"; then
    echo "Could not download the checksum for ${ASSET}. Nothing was installed. Try again later." >&2
    exit 1
  fi
  EXPECTED_SHA="$(awk '{print $1}' "${TMP_DIR}/${ASSET}.sha256" | tr 'A-F' 'a-f')"
  if command -v sha256sum >/dev/null 2>&1; then
    ACTUAL_SHA="$(sha256sum "${TMP_DIR}/${ASSET}" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    ACTUAL_SHA="$(shasum -a 256 "${TMP_DIR}/${ASSET}" | awk '{print $1}')"
  else
    echo "Install sha256sum or shasum so the download can be checked. Nothing was installed." >&2
    exit 1
  fi
  if [ -z "${EXPECTED_SHA}" ] || [ "${EXPECTED_SHA}" != "${ACTUAL_SHA}" ]; then
    echo "Checksum verification failed for ${ASSET}!" >&2
    echo "  expected: ${EXPECTED_SHA}" >&2
    echo "  actual:   ${ACTUAL_SHA}" >&2
    exit 1
  fi
  echo "==> Verified SHA-256 checksum"
  tar -xzf "${TMP_DIR}/${ASSET}" -C "${TMP_DIR}"
  chmod 755 "${TMP_DIR}/kopipe"
else
  SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" 2>/dev/null && pwd)" || SCRIPT_DIR=""
  if [ -n "${SCRIPT_DIR}" ] && [ -f "${SCRIPT_DIR}/Cargo.toml" ] && command -v cargo >/dev/null 2>&1; then
    echo "==> Release archive not available yet; building locally with cargo..."
    cargo build --locked --release --bin kopipe --manifest-path "${SCRIPT_DIR}/Cargo.toml"
    install -m755 "${SCRIPT_DIR}/target/release/kopipe" "${TMP_DIR}/kopipe"
  else
    echo "Failed to download ${URL} and no local Cargo.toml found." >&2
    echo "Ensure a release exists or clone https://github.com/${REPO} and run ./install.sh." >&2
    exit 1
  fi
fi

if ! "${TMP_DIR}/kopipe" --help </dev/null >/dev/null; then
  echo "This build cannot start on your system. No installation was changed." >&2
  echo "Check the library error above or build from source: https://github.com/${REPO}#build-from-source" >&2
  exit 1
fi
if [ -d "${BIN_DIR}/kopipe" ]; then
  echo "Cannot replace a directory at ${BIN_DIR}/kopipe." >&2
  exit 1
fi
mv -f "${TMP_DIR}/kopipe" "${BIN_DIR}/kopipe"

echo "==> Running kopipe setup..."
"${BIN_DIR}/kopipe" setup "$@"
echo "Clipboard history works without AI setup. You can skip MCP registration."
echo "Registering unrestricted MCP gives connected tools access to your history."

case ":${PATH}:" in
  *":${BIN_DIR}:"*) ;;
  *)
    echo ""
    echo "Note: Add ${BIN_DIR} to your PATH:"
    echo "  export PATH=\"${BIN_DIR}:\$PATH\""
    ;;
esac

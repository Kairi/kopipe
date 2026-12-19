#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PLUGIN_DIR="${HOME}/.config/omarchy/plugins/kairi.kopipe"
SYSTEMD_DIR="${HOME}/.config/systemd/user"
HYPR_DIR="${HOME}/.config/hypr"
BIN_DIR="${HOME}/.local/bin"

upsert_marked_block() {
  local target_file="$1"
  local start_marker="$2"
  local end_marker="$3"
  local block_content="$4"

  mkdir -p "$(dirname "${target_file}")"
  touch "${target_file}"

  local tmp_file
  tmp_file="$(mktemp "${target_file}.tmp.XXXXXX")"

  awk -v start="${start_marker}" -v end="${end_marker}" '
    $0 == start { skip = 1; next }
    $0 == end { skip = 0; next }
    !skip {
      lines[++n] = $0
    }
    END {
      while (n > 0 && lines[n] ~ /^[[:space:]]*$/) {
        n--
      }
      for (i = 1; i <= n; i++) {
        print lines[i]
      }
    }
  ' "${target_file}" > "${tmp_file}"

  if [ -s "${tmp_file}" ]; then
    printf '\n' >> "${tmp_file}"
  fi
  printf '%s\n%s\n%s\n' "${start_marker}" "${block_content}" "${end_marker}" >> "${tmp_file}"

  mv "${tmp_file}" "${target_file}"
}

install_hyprland_bindings() {
  local lua_bindings="${HYPR_DIR}/bindings.lua"
  local conf_bindings="${HYPR_DIR}/bindings.conf"

  if [ -f "${lua_bindings}" ]; then
    echo "==> Updating Omarchy Hyprland Lua bindings in ${lua_bindings}"
    local lua_block
    lua_block=$(cat <<'EOF'
o.rebind("SUPER + CTRL + V", "Clipboard manager (kopipe)", "kopipe toggle")
o.bind("SUPER + ALT + C", "Color picker (kopipe)", "kopipe pick-color --reopen-ui")
hl.layer_rule({ match = { namespace = "^kopipe$" }, blur = true, ignore_alpha = 0.3, no_anim = true, animation = "none" })
EOF
)
    upsert_marked_block "${lua_bindings}" "-- >>> kopipe >>>" "-- <<< kopipe <<<" "${lua_block}"
  else
    echo "==> Updating Hyprland bindings in ${conf_bindings}"
    local conf_block
    conf_block=$(cat <<'EOF'
layerrule = blur on, match:namespace ^kopipe$
layerrule = ignore_alpha 0.3, match:namespace ^kopipe$
layerrule = no_anim on, match:namespace ^kopipe$
layerrule = animation none, match:namespace ^kopipe$
unbind = SUPER CTRL, V
bindd = SUPER CTRL, V, Clipboard manager (kopipe), exec, kopipe toggle
bindd = SUPER ALT, C, Color picker (kopipe), exec, kopipe pick-color --reopen-ui
EOF
)
    upsert_marked_block "${conf_bindings}" "# >>> kopipe >>>" "# <<< kopipe <<<" "${conf_block}"
  fi

  if command -v hyprctl >/dev/null 2>&1; then
    hyprctl reload >/dev/null 2>&1 || true
  fi
}

echo "==> Building kopipe (release)..."
cargo build --release --bin kopipe --manifest-path "${ROOT_DIR}/Cargo.toml"

echo "==> Installing binary to ${BIN_DIR}/kopipe"
mkdir -p "${BIN_DIR}"
install -m755 "${ROOT_DIR}/target/release/kopipe" "${BIN_DIR}/kopipe"

echo "==> Installing bash & zsh shell completions"
DATA_DIR="${XDG_DATA_HOME:-${HOME}/.local/share}"
mkdir -p "${DATA_DIR}/bash-completion/completions" "${DATA_DIR}/zsh/site-functions"
"${BIN_DIR}/kopipe" completion bash > "${DATA_DIR}/bash-completion/completions/kopipe"
"${BIN_DIR}/kopipe" completion zsh > "${DATA_DIR}/zsh/site-functions/_kopipe"

echo "==> Installing systemd user service to ${SYSTEMD_DIR}/kopipe.service"
mkdir -p "${SYSTEMD_DIR}"
install -m644 "${ROOT_DIR}/omarchy/kopipe.service" "${SYSTEMD_DIR}/kopipe.service"
systemctl --user daemon-reload
systemctl --user enable kopipe.service
systemctl --user restart kopipe.service

echo "==> Installing Omarchy QML bar plugin to ${PLUGIN_DIR}"
mkdir -p "${PLUGIN_DIR}"
install -m644 "${ROOT_DIR}/omarchy/plugin/manifest.json" "${PLUGIN_DIR}/manifest.json"
install -m644 "${ROOT_DIR}/omarchy/plugin/BarWidget.qml" "${PLUGIN_DIR}/BarWidget.qml"

install_hyprland_bindings

if command -v omarchy >/dev/null 2>&1; then
  omarchy plugin validate "${PLUGIN_DIR}"
  echo "==> Plugin validated! Enable it on the Omarchy bar with:"
  echo "    omarchy plugin enable kairi.kopipe --section right"
fi

echo "==> Done! Open kopipe with Super+Ctrl+V (or check status with: kopipe status)"

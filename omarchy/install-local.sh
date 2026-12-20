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
  local backup_file="$5"

  mkdir -p "$(dirname "${target_file}")"

  local tmp_file
  tmp_file="$(mktemp "${target_file}.tmp.XXXXXX")"

  if [ -f "${target_file}" ]; then
    if ! awk -v start="${start_marker}" -v end="${end_marker}" -v path="${target_file}" '
      $0 == start {
        if (skip) {
          printf "Error: malformed marker block in %s: nested or duplicate start marker (%s)\n", path, start > "/dev/stderr"
          exit 2
        }
        skip = 1
        next
      }
      $0 == end {
        if (!skip) {
          printf "Error: malformed marker block in %s: closing marker (%s) without matching start marker\n", path, end > "/dev/stderr"
          exit 3
        }
        skip = 0
        next
      }
      !skip {
        lines[++n] = $0
      }
      END {
        if (skip) {
          printf "Error: malformed marker block in %s: missing closing marker (%s); refusing to overwrite\n", path, end > "/dev/stderr"
          exit 4
        }
        while (n > 0 && lines[n] ~ /^[[:space:]]*$/) {
          n--
        }
        for (i = 1; i <= n; i++) {
          print lines[i]
        }
      }
    ' "${target_file}" > "${tmp_file}"; then
      rm -f "${tmp_file}"
      return 1
    fi
    cp -p "${target_file}" "${backup_file}"
  fi

  if [ -s "${tmp_file}" ]; then
    printf '\n' >> "${tmp_file}"
  fi
  printf '%s\n%s\n%s\n' "${start_marker}" "${block_content}" "${end_marker}" >> "${tmp_file}"

  mv "${tmp_file}" "${target_file}"
}

restore_hyprland_backup() {
  local target_file="$1"
  local backup_file="$2"
  local existed_before="$3"

  if [ "${existed_before}" -eq 1 ] && [ -f "${backup_file}" ]; then
    cp -p "${backup_file}" "${target_file}"
    rm -f "${backup_file}"
  elif [ "${existed_before}" -eq 0 ]; then
    rm -f "${target_file}" "${backup_file}"
  fi
}

install_hyprland_bindings() {
  local lua_bindings="${HYPR_DIR}/bindings.lua"
  local conf_bindings="${HYPR_DIR}/bindings.conf"
  local target_file backup_file existed_before

  if [ -f "${lua_bindings}" ]; then
    echo "==> Updating Omarchy Hyprland Lua bindings in ${lua_bindings}"
    target_file="${lua_bindings}"
    backup_file="${target_file}.kopipe.bak"
    existed_before=1
    local lua_block
    lua_block=$(cat <<'EOF'
o.rebind("SUPER + CTRL + V", "Clipboard manager (kopipe)", "kopipe toggle")
o.bind("SUPER + ALT + C", "Color picker (kopipe)", "kopipe pick-color --reopen-ui")
hl.layer_rule({ match = { namespace = "^kopipe$" }, blur = true, ignore_alpha = 0.3, no_anim = true, animation = "none" })
EOF
)
    upsert_marked_block "${lua_bindings}" "-- >>> kopipe >>>" "-- <<< kopipe <<<" "${lua_block}" "${backup_file}"
  else
    echo "==> Updating Hyprland bindings in ${conf_bindings}"
    target_file="${conf_bindings}"
    backup_file="${target_file}.kopipe.bak"
    if [ -f "${conf_bindings}" ]; then
      existed_before=1
    else
      existed_before=0
    fi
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
    upsert_marked_block "${conf_bindings}" "# >>> kopipe >>>" "# <<< kopipe <<<" "${conf_block}" "${backup_file}"
  fi

  if command -v hyprctl >/dev/null 2>&1 && [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ]; then
    local reload_err=""
    if ! reload_err="$(hyprctl reload 2>&1)"; then
      echo "Error: hyprctl reload failed: ${reload_err}" >&2
      restore_hyprland_backup "${target_file}" "${backup_file}" "${existed_before}"
      hyprctl reload >/dev/null 2>&1 || true
      echo "Restored ${target_file} to previous state." >&2
      return 1
    fi

    local config_errors=""
    if ! config_errors="$(hyprctl configerrors 2>&1)"; then
      echo "Error: hyprctl configerrors failed: ${config_errors}" >&2
      restore_hyprland_backup "${target_file}" "${backup_file}" "${existed_before}"
      hyprctl reload >/dev/null 2>&1 || true
      echo "Restored ${target_file} to previous state." >&2
      return 1
    fi

    if [ -n "$(printf '%s' "${config_errors}" | tr -d '[:space:]')" ]; then
      echo "Error: hyprctl configerrors reported errors after updating ${target_file}:" >&2
      printf '%s\n' "${config_errors}" >&2
      restore_hyprland_backup "${target_file}" "${backup_file}" "${existed_before}"
      hyprctl reload >/dev/null 2>&1 || true
      echo "Restored ${target_file} to previous state." >&2
      return 1
    fi
  fi

  rm -f "${backup_file}"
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

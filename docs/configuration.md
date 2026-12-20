# Configuration Guide

`kopipe` uses a single configuration file at `~/.config/kopipe/config.toml` (or `$XDG_CONFIG_HOME/kopipe/config.toml`).

You can edit settings from **three unified paths** — all of them atomically update `config.toml` and hot-reload both `kopipe daemon` and the resident GPUI overlay:

1. **GPUI Settings View**: Press `Ctrl+,` (or click `⚙`) inside the `kopipe` overlay.
2. **CLI**: `kopipe config show | path | get <key> | set <key> <value> | edit | reset | reload`
3. **Direct file edit**: Edit `~/.config/kopipe/config.toml` in your editor (the daemon watches file mtime and reloads automatically).

---

## CLI Examples

```bash
# Show current effective configuration
kopipe config show

# Show config file path
kopipe config path

# Reorder and hide tabs (comma-separated or TOML array)
kopipe config set ui.tabs "all,pinned,snippets,shell,secrets"

# Disable smart auto-paste (copy-only on Enter)
kopipe config set features.auto_paste false

# Change MCP secret access policy (ask | allow_session | deny)
kopipe config set mcp.secret_access_policy ask

# Set secret auto-expiration TTL in hours (0 = never expire)
kopipe config set privacy.secret_ttl_hours 12

# Open config.toml in $VISUAL / $EDITOR with validation on exit
kopipe config edit

# Reset back to defaults
kopipe config reset
```

---

## Full `config.toml` Reference

```toml
[ui]
# Visible tabs and their exact order.
# Available: all, pinned, snippets, prompts, text, images, links, files, shell, colors, secrets, trash
tabs = ["all", "pinned", "snippets", "prompts", "text", "images", "links", "files", "shell", "colors", "secrets", "trash"]
default_tab = "all"
width = 1060.0
height = 680.0
# Initial Atuin-style search scope: "global" | "app" | "host"
default_scope = "global"
compact_mode = false

[theme]
# "auto" (Omarchy/OS) | "tokyo-night" | "catppuccin-mocha" | "gruvbox-dark" | "nord" | "light"
preset = "auto"
# Window background opacity (0.55 ..= 1.0; pairs with Hyprland blur)
opacity = 0.92

[features]
romaji_search = true
auto_paste = true
shell_history = true
recent_files = true
color_picker = true
image_editor = true

[history]
max_history_items = 1000
retention_days = 30
max_blob_bytes = 26214400 # 25 MiB

[privacy]
# Apps excluded from normal clipboard recording
excluded_apps = ["1password", "bitwarden", "keepassxc", "org.keepassxc.KeePassXC", "gnome-keyring", "seahorse"]
# "skip" (never read bytes) | "quarantine" (store in isolated Secrets table)
password_manager_policy = "skip"
# Automatically quarantine API keys, tokens, JWTs, PEM keys, and env secrets
secret_detection = true
# Extra custom substrings/prefixes to treat as secrets
secret_patterns = []
# Auto-expire non-pinned secrets after N hours (0 = never expire)
secret_ttl_hours = 24

[paste]
# "paste" (copy + auto-paste) | "copy_only"
default_action = "paste"
auto_paste_delay_ms = 45
terminal_apps = ["Alacritty", "com.mitchellh.ghostty", "ghostty", "kitty", "foot", "wezterm", "konsole", "gnome-terminal", "com.apple.Terminal", "com.googlecode.iterm2"]
# Per-app overrides: { "firefox" = "ctrl_v" }
app_paste_overrides = {}

[mcp]
default_read_only = false
# "ask" (Just-in-Time approval prompt) | "allow_session" | "deny"
secret_access_policy = "ask"
# Optional pre-approved requester/label/detector substrings (e.g. ["claude-code"])
secret_allow_rules = []
max_image_bytes = 4194304

[sources]
recent_file_dirs = ["~/Downloads", "~/Desktop", "~/Pictures/Screenshots", "~/Pictures"]
shell_history_limit = 500
```

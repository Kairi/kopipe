# Configuration Guide

Run `kopipe config path` to locate the active file and `kopipe config show` to see the effective settings. An explicit `XDG_CONFIG_HOME` takes priority. Linux and macOS normally use `~/.config/kopipe/config.toml`. Windows also checks that path before using `%APPDATA%\kopipe\config.toml`.

Use <!--key:OpenSettings-->`Ctrl+,` in the popup (`Ctrl+1` through `Ctrl+8` switch sections, including **AI & MCP**, **Sync**, which connects your computers and shows how each one syncs, and **Keybindings**), `kopipe config set` or a text editor. The daemon watches `config.toml` and applies changes live, including starting, restarting or stopping the Tailscale Sync Hub and Tailscale HTTP MCP workers without restarting `kopipe daemon`. On Hyprland and Sway, Settings and `kopipe config set` also apply new launch keys at once. After you change `[shortcuts]` in a text editor, run `kopipe setup`. Changes to services and stdio agent connections require separate setup.

History starts with the most recently used clips. The **Favorites** tab shows pins separately. Turn on **Tabs & Layout → Show pinned clips first** to group pins above the other clips when the search is empty. This does not affect search ranking or retention.

With `default_tab = "all"`, kopipe opens the simple window, which shows a search field and the newest copies. `width` and `height` set the size of the detailed window that <!--key:ToggleDetail-->`Space` opens. The simple window follows the font size and measures 560 × 480 at the default size. With another `default_tab`, kopipe starts in the detailed window.

If the file is invalid when the daemon starts, recording stays paused, because the defaults would ignore your exclusions. `kopipe doctor` shows the error. Recording resumes once the file is fixed.

For reviewed shares use `kopipe mcp --bundle-only`. This is a server option. Setting `mcp.default_read_only` alone still allows history searches and secret requests. See the [access guide](mcp.md).

## CLI Examples

```bash
# Show current effective configuration
kopipe config show

# Show config file path
kopipe config path

# Reorder and hide tabs (comma-separated or TOML array)
kopipe config set ui.tabs "all,pinned,snippets,later,shell,secrets"

# Group pins first in the popup. Set false to return to last-used order.
kopipe config set ui.pins_first true

# Change the keys that open the simple and the detailed window (Hyprland and Sway, "" for none)
kopipe config set shortcuts.toggle "Super+Shift+Space"
kopipe config set shortcuts.toggle_details "Super+Shift+D"

# Change a key inside kopipe
kopipe config set keybindings.edit_selected "Ctrl+G"

# Disable smart auto-paste (copy-only on Enter)
kopipe config set features.auto_paste false

# Do not look up the pages behind copied links
kopipe config set features.link_prefetch false

# Preserve rich HTML alongside plain text (opt-in; default false)
kopipe config set features.rich_text true

# Control exposing text snippets as MCP prompts (never applies to --bundle-only)
kopipe config set mcp.expose_prompts true
kopipe config set mcp.prompt_folders "Work,Templates"

# Change MCP secret access policy (ask | allow_session | deny)
kopipe config set mcp.secret_access_policy ask

# Set secret auto-expiration TTL in hours (0 = never expire)
kopipe config set privacy.secret_ttl_hours 12

# Choose Vault encryption key storage ("auto" | "keyring" | "file")
kopipe config set privacy.vault_key_storage auto
kopipe secret key-status

# Enable relay-only Hub mode (cannot read contents or images; machine names, types, times and sizes stay visible)
kopipe config set sync.relay_only true

# Cap retained Tailscale sync events and retention window
kopipe config set sync.max_sync_events 10000
kopipe config set sync.event_retention_days 30

# Open config.toml in $VISUAL / $EDITOR with validation on exit
kopipe config edit

# Reset back to defaults
kopipe config reset
```

---

## First run

On a new computer, where neither `config.toml` nor `kopipe.db` exists yet, `kopipe setup` prepares an interactive tutorial and opens it if a desktop session is available. If not, it appears the next time you open kopipe. An upgrade never starts it. The tutorial uses practice items, so your history and clipboard stay as they are.

```bash
# Set up without opening the tutorial now
kopipe setup --no-ui

# Open the tutorial at any time
kopipe ui --welcome
```

## Keys

Open **Settings → Keybindings** (<!--key:OpenSettings-->`Ctrl+,`, then `Ctrl+8`) to change keys by pressing them.

### Keys that open kopipe

`[shortcuts]` holds the keys that work in every app. `toggle` opens the simple window and `toggle_details` the detailed one. Use `""` for no key.

| Desktop | What kopipe does |
| --- | --- |
| Hyprland, Sway | Adds the keys to your Hyprland config or `~/.config/sway/config`, in a block that it manages. It refuses a key that something else uses and restores the file if the reload fails. It does not edit a config file that is a symlink. |
| GNOME, KDE, other Linux desktops, macOS, Windows | Shows the steps for your desktop and the exact commands to copy. |

### Keys inside kopipe

`[keybindings]` holds 12 keys that you can change.

| Name | Default | Action |
| --- | --- | --- |
| `toggle_detail` | `Space` | Switch between the simple and the detailed window |
| `select_row` | `Ctrl+X` | Select several rows |
| `toggle_pin` | `Ctrl+S` | Pin or unpin |
| `delete_selected` | `Ctrl+D` | Delete |
| `edit_selected` | `Ctrl+E` | Edit a text or an image |
| `open_reader` | `Ctrl+R` | Open Reader View |
| `open_settings` | `Ctrl+,` | Open Settings |
| `open_command_palette` | `Ctrl+Shift+P` | Open the Command Palette |
| `cycle_scope` | `Ctrl+F` | Search all apps or only the current one |
| `new_item` | `Ctrl+Shift+A` | Create a note, snippet or secret |
| `toggle_compact` | `Ctrl+/` | Hide or show the preview |
| `toggle_expand_preview` | `Ctrl+L` | Expand the preview |

Use Ctrl, Alt or Super with another key. `F1` to `F24` also work alone, and plain `Space` is reserved for `toggle_detail`. kopipe rejects keys that two of these actions would share, as well as keys reserved for typing, navigation, pasting, tab switching, or fixed popup actions. The hints at the bottom, the Keyboard Guide and the Command Palette show your keys.

## Tab order and shortcuts

The detailed window shows all enabled tabs in two rows of up to seven. In the list, press `Ctrl` plus the column number for the top row or `Ctrl+Shift` plus the number for the bottom row. Moving or hiding tabs changes the numbers. The `Alt` keys below stay the same in every language.

| Column | Top row | ID | Bottom row | ID |
| --- | --- | --- | --- | --- |
| 1 | History (`Alt+H`) | `all` | Text (`Alt+T`) | `text` |
| 2 | Favorites (`Alt+F`) | `pinned` | Images (`Alt+I`) | `images` |
| 3 | Snippets (`Alt+S`) | `snippets` | URLs (`Alt+U`) | `links` |
| 4 | AI (`Alt+A`) | `prompts` | Recent Files (`Alt+R`) | `files` |
| 5 | Later (`Alt+L`) | `later` | Commands (`Alt+C`) | `shell` |
| 6 | Events (`Alt+E`) | `timeline` | Palette (`Alt+P`) | `colors` |
| 7 | Bin (`Alt+B`) | `trash` | Keyring (`Alt+K`) | `secrets` |

Use these IDs in `ui.tabs`, `ui.default_tab` and the CLI. For example, `kopipe ui --tab timeline` opens Events. Exact matches for previous default lists upgrade automatically. Custom lists keep their order. Include `later` to keep Later and its <!--key:jump.later-->`Ctrl+Shift+L` shortcut available. Disabling recent files, shell history or color picking also hides the corresponding tab.

In `cursor` and `mouse` modes, kopipe tries to fit the popup around the target. If it would cross an edge in every direction, it uses the center of the available area. Select `center` to always center it.

## Example `config.toml`

```toml
[ui]
language = "auto" # auto, en, ja, zh, ko
position = "cursor"
font_size = 16.0
# Visible tabs and their exact order.
tabs = ["all", "pinned", "snippets", "prompts", "later", "timeline", "trash", "text", "images", "links", "files", "shell", "colors", "secrets"]
default_tab = "all"
width = 1060.0
height = 680.0
# Initial search scope, "global" or "app"
default_scope = "global"
compact_mode = false
pins_first = false

[shortcuts]
# Keys that open kopipe from any app (Hyprland and Sway). "" = none
toggle = "Super+Ctrl+V"
toggle_details = "Super+Ctrl+Shift+V"

[keybindings]
# Keys inside kopipe
toggle_detail = "Space"
select_row = "Ctrl+X"
toggle_pin = "Ctrl+S"
delete_selected = "Ctrl+D"
edit_selected = "Ctrl+E"
open_reader = "Ctrl+R"
open_settings = "Ctrl+,"
open_command_palette = "Ctrl+Shift+P"
cycle_scope = "Ctrl+F"
new_item = "Ctrl+Shift+A"
toggle_compact = "Ctrl+/"
toggle_expand_preview = "Ctrl+L"

[theme]
# "auto" (Omarchy/OS) | "tokyo-night" | "catppuccin-mocha" | "gruvbox-dark" | "nord" | "light"
preset = "auto"
# Window background opacity (0.55 ..= 1.0; pairs with Hyprland blur)
opacity = 0.92

[features]
# Search by romaji, yomigana, pinyin, Zhuyin and Korean romanization
romaji_search = true
auto_paste = true
shell_history = true
recent_files = true
color_picker = true
image_editor = true
# Read the title, description and picture of copied links
link_prefetch = true
# Preserve text/html alongside plain text for Paste Rich and Paste Markdown (opt-in)
rich_text = false

[history]
# Default 10,000 items (Settings presets: 5k / 10k / 25k / 50k; custom values supported)
max_history_items = 10000
retention_days = 30
max_blob_bytes = 26214400 # 25 MiB

[privacy]
# Apps excluded from normal clipboard recording
excluded_apps = ["1password", "bitwarden", "keepassxc", "org.keepassxc.KeePassXC", "gnome-keyring", "seahorse"]
# "skip" or "quarantine" (separate Vault table with encrypted values)
password_manager_policy = "skip"
# Automatically quarantine API keys, tokens, JWTs, PEM keys, and env secrets
secret_detection = true
# Extra custom substrings/prefixes to treat as secrets
secret_patterns = []
# Auto-expire non-pinned secrets after N hours (0 = never expire)
secret_ttl_hours = 24
# Vault encryption key storage: "auto" (OS Keyring + legacy auto-migration + 0600 file fallback),
# "keyring" (OS Keyring only, fail-closed), or "file" (0600 file only)
# An existing key in a locked keyring is an error. No replacement key is created.
vault_key_storage = "auto"

[paste]
# "paste" (copy + auto-paste) | "copy_only"
default_action = "paste"
auto_paste_delay_ms = 45
# Window classes of apps that paste with Ctrl+Shift+V. On Linux kopipe
# also finds installed apps with the TerminalEmulator category in their desktop file.
terminal_apps = ["Alacritty", "com.mitchellh.ghostty", "ghostty", "kitty", "foot", "wezterm", "konsole", "gnome-terminal", "com.apple.Terminal", "com.googlecode.iterm2"]
# Per-app overrides: { "firefox" = "ctrl_v" }
app_paste_overrides = {}

[mcp]
default_read_only = false
# "ask" (Just-in-Time approval prompt) | "allow_session" | "deny"
secret_access_policy = "ask"
# Secrets that need no approval: parts of a label or type (e.g. ["staging"]). "*" allows all.
# The name an agent gives is never matched, because any agent can give any name
secret_allow_rules = []
max_image_bytes = 4194304
# Expose text snippets as MCP prompts (never applies to --bundle-only)
expose_prompts = true
# Limit exposed MCP prompts to these snippet folders (empty = all text snippets)
prompt_folders = []
# Expose Streamable HTTP MCP on the machine's Tailscale IP (Secret Vault tools are always disabled)
tailscale_enabled = false
tailscale_port = 7385
tailscale_bind = "tailscale"
tailscale_auth_token = ""
tailscale_read_only = false
tailscale_bundle_only = false

[sync]
# Offline-first Tailscale Sync Protocol v2 (E2EE: AES-256-GCM + HKDF-SHA256; Secrets are never synced)
# The shared Sync Key (`kopipe-sk1:...`) lives in OS Keyring or 0600 sync.key, never in config.toml.
enabled = false
# "hub" (central server, e.g. Omarchy) | "client" (e.g. omatop)
role = "client"
# Relay-only Hub mode: relays encrypted events & images without the Sync Key. Metadata stays visible to it
relay_only = false
# Hub Tailscale hostname, MagicDNS name, or host:port (when role = "client")
hub = ""
port = 7384
bind = "tailscale"
# Bearer token shared by the hub and its clients. Connecting from Settings creates one
auth_token = ""
interval_secs = 5
# A type that is off is neither sent nor kept here. A Hub still relays it for other machines
sync_history = true
sync_snippets = true
sync_bundles = true
sync_shell_history = true
# Automatically copy newest remote clipboard item into the local OS clipboard
auto_copy_remote = false
max_blob_bytes = 10485760 # 10 MiB
# Total size of the encrypted images a relay-only Hub keeps (0 = unlimited). When full, it deletes the oldest
max_relay_bytes = 5368709120 # 5 GiB
# Compact synced event log entries above this count or older than N days (0 = unlimited)
max_sync_events = 10000
event_retention_days = 30

[sources]
recent_file_dirs = ["~/Downloads", "~/Desktop", "~/Pictures/Screenshots", "~/Pictures"]
shell_history_limit = 500

[agent_capture]
enabled = true
capture_prompts = true
capture_responses = true
copy_response_to_clipboard = true
copy_prompt_to_clipboard = false
```

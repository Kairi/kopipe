# Configuration Guide

Run `kopipe config path` to locate the active file and `kopipe config show` to see the effective settings. An explicit `XDG_CONFIG_HOME` takes priority. Linux and macOS normally use `~/.config/kopipe/config.toml`. Windows also checks that path before using `%APPDATA%\kopipe\config.toml`.

Use `Ctrl+,` in the popup, `kopipe config set` or a text editor. The daemon watches the configuration file. Changes to installed shortcuts, services and agent connections require separate setup.

In the source preview, history starts with the most recently used clips. The **Favorites** tab shows pins separately. Turn on **Tabs & Layout → Show pinned clips first** to group pins above the other clips when the search is empty. This does not affect search ranking or retention.

With `default_tab = "all"`, the source preview opens the simple window, which shows a search field and the newest copies. `width` and `height` set the size of the detailed window that `Space` opens. The simple window follows the font size and measures 560 × 480 at the default size. With another `default_tab`, kopipe starts in the detailed window.

If the file is invalid when the daemon starts, recording stays paused, because the defaults would ignore your exclusions. `kopipe doctor` shows the error. Recording resumes once the file is fixed. This applies to the source preview.

For reviewed shares use `kopipe mcp --bundle-only` with the source preview. This is a server option. Setting `mcp.default_read_only` alone still allows history searches and secret requests. See the [access guide](mcp.md).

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

# Disable smart auto-paste (copy-only on Enter)
kopipe config set features.auto_paste false

# Do not look up the pages behind copied links
kopipe config set features.link_prefetch false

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

## Tab order and shortcuts

The source preview shows all enabled tabs in two rows of up to seven. In the list, press `Ctrl` plus the column number for the top row or `Ctrl+Shift` plus the number for the bottom row. Moving or hiding tabs changes the numbers. The `Alt` keys below stay the same in every language.

| Column | Top row | ID | Bottom row | ID |
| --- | --- | --- | --- | --- |
| 1 | History (`Alt+H`) | `all` | Text (`Alt+T`) | `text` |
| 2 | Favorites (`Alt+F`) | `pinned` | Images (`Alt+I`) | `images` |
| 3 | Snippets (`Alt+S`) | `snippets` | URLs (`Alt+U`) | `links` |
| 4 | AI (`Alt+A`) | `prompts` | Recent Files (`Alt+R`) | `files` |
| 5 | Later (`Alt+L`) | `later` | Commands (`Alt+C`) | `shell` |
| 6 | Events (`Alt+E`) | `timeline` | Palette (`Alt+P`) | `colors` |
| 7 | Bin (`Alt+B`) | `trash` | Keyring (`Alt+K`) | `secrets` |

Use these IDs in `ui.tabs`, `ui.default_tab` and the CLI. For example, `kopipe ui --tab timeline` opens Events. Exact matches for previous default lists upgrade automatically. Custom lists keep their order. Include `later` to keep Later and its `Ctrl+Shift+L` shortcut available. Disabling recent files, shell history or color picking also hides the corresponding tab.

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
# Read the title, description and picture of copied links (source preview)
link_prefetch = true

[history]
max_history_items = 1000
retention_days = 30
max_blob_bytes = 26214400 # 25 MiB

[privacy]
# Apps excluded from normal clipboard recording
excluded_apps = ["1password", "bitwarden", "keepassxc", "org.keepassxc.KeePassXC", "gnome-keyring", "seahorse"]
# "skip" or "quarantine" (separate Vault table with encrypted values in the source preview)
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
# Window classes of apps that paste with Ctrl+Shift+V. On Linux the source preview
# also finds installed apps with the TerminalEmulator category in their desktop file.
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

[agent_capture]
enabled = true
capture_prompts = true
capture_responses = true
copy_response_to_clipboard = true
copy_prompt_to_clipboard = false
```

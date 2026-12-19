pub mod caret;
pub mod clipboard;
pub mod color_picker;
pub mod files;
pub mod hyprland;
pub mod omarchy_theme;
pub mod shell_history;

pub use caret::{PopupAnchorPosition, resolve_popup_position};
pub use clipboard::{WaylandClipboardBackend, run_wayland_clipboard_watcher};
pub use color_picker::HyprpickerBackend;
pub use files::{RecentFile, scan_recent_files};
pub use hyprland::HyprlandBackend;
pub use omarchy_theme::{load_omarchy_theme, parse_omarchy_colors_toml};
pub use shell_history::{ShellHistoryEntry, scan_shell_history};

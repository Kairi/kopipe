#![cfg(target_os = "linux")]

pub mod caret;
pub mod clipboard;
pub mod color_picker;
pub mod hyprland;
pub mod omarchy_theme;
mod config_block;
pub mod shortcuts;
mod sway;
pub mod sway_shortcuts;

pub use caret::{PopupPlacement, resolve_popup_position};
pub use clipboard::{WaylandClipboardBackend, run_wayland_clipboard_watcher};
pub use color_picker::HyprpickerBackend;
pub use hyprland::HyprlandBackend;
pub use omarchy_theme::{load_omarchy_theme, parse_omarchy_colors_toml};

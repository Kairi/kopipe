pub mod clipboard;
pub mod hyprland;
pub mod omarchy_theme;

pub use clipboard::{WaylandClipboardBackend, run_wayland_clipboard_watcher};
pub use hyprland::HyprlandBackend;
pub use omarchy_theme::{load_omarchy_theme, parse_omarchy_colors_toml};

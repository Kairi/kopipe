pub mod files;
pub mod shell_history;

pub use files::{RecentFile, scan_recent_files};
pub use shell_history::{ShellHistoryEntry, scan_shell_history};

use anyhow::Result;
use kopipe_core::{KopipeConfig, NewHistoryEntry, ThemePalette};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};

#[cfg(target_os = "linux")]
pub use kopipe_platform_linux::{
    HyprlandBackend as PlatformWindowBackend, HyprpickerBackend as PlatformColorPickerBackend,
    WaylandClipboardBackend as PlatformClipboardBackend,
};

#[cfg(target_os = "macos")]
pub use kopipe_platform_macos::{
    MacosClipboardBackend as PlatformClipboardBackend,
    MacosColorPickerBackend as PlatformColorPickerBackend,
    MacosWindowBackend as PlatformWindowBackend,
};

#[cfg(target_os = "windows")]
pub use kopipe_platform_windows::{
    WindowsClipboardBackend as PlatformClipboardBackend,
    WindowsColorPickerBackend as PlatformColorPickerBackend,
    WindowsWindowBackend as PlatformWindowBackend,
};

pub fn run_clipboard_watcher(
    config: Arc<RwLock<KopipeConfig>>,
    paused: Arc<AtomicBool>,
    tx: Sender<NewHistoryEntry>,
) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        kopipe_platform_linux::run_wayland_clipboard_watcher(config, paused, tx)
    }
    #[cfg(target_os = "macos")]
    {
        kopipe_platform_macos::run_macos_clipboard_watcher(config, paused, tx)
    }
    #[cfg(target_os = "windows")]
    {
        kopipe_platform_windows::run_windows_clipboard_watcher(config, paused, tx)
    }
}

pub fn load_platform_theme() -> ThemePalette {
    #[cfg(target_os = "linux")]
    {
        kopipe_platform_linux::load_omarchy_theme()
    }
    #[cfg(target_os = "macos")]
    {
        kopipe_platform_macos::load_macos_theme()
    }
    #[cfg(target_os = "windows")]
    {
        kopipe_platform_windows::load_windows_theme()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupAnchorPosition {
    pub left: f32,
    pub top: f32,
}

pub fn resolve_popup_position(mode: &str, win_w: f32, win_h: f32) -> Option<PopupAnchorPosition> {
    #[cfg(target_os = "linux")]
    {
        kopipe_platform_linux::resolve_popup_position(mode, win_w, win_h).map(|p| {
            PopupAnchorPosition {
                left: p.left,
                top: p.top,
            }
        })
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (mode, win_w, win_h);
        None
    }
    #[cfg(target_os = "windows")]
    {
        kopipe_platform_windows::resolve_popup_position(mode, win_w, win_h).map(|p| {
            PopupAnchorPosition {
                left: p.left,
                top: p.top,
            }
        })
    }
}

pub fn is_gui_session_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        true
    }
}

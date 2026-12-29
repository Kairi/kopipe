pub mod files;
mod ocr;
mod page;
mod paste;
pub mod shell_history;
pub mod tailscale;

pub use files::{RecentFile, scan_recent_files};
pub use ocr::{ocr_language_data, ocr_languages, read_image_text};
pub use page::{LinkAccess, PageError, WebPage, read_page};
pub use paste::paste_in_order;
pub use shell_history::{
    ShellHistoryEntry, record_remote_shell_command, record_shell_command, scan_shell_history,
    shell_init_script, shorten_display_dir,
};
pub use tailscale::{
    find_tailscale_cli, parse_tailscale_status_json, query_tailscale_status, resolve_bind_addr,
    resolve_hub_endpoint,
};

use anyhow::Result;
use kopipe_core::{KopipeConfig, NewHistoryEntry, ShortcutsConfig, ThemePalette};
pub use kopipe_core::{PopupAnchorCorner, PopupPlacement, WorkAreaRect};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};

#[cfg(target_os = "linux")]
pub use kopipe_platform_linux::{
    HyprlandBackend as PlatformWindowBackend, HyprpickerBackend as PlatformColorPickerBackend,
    WaylandClipboardBackend as PlatformClipboardBackend, clipboard::MissingDataControl,
    hyprland::prepare_hyprland_popup, shortcuts,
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

/// Whether kopipe can bind the keys that open it. Elsewhere, the desktop's own settings do.
pub fn manages_shortcuts() -> bool {
    #[cfg(target_os = "linux")]
    return shortcuts::is_hyprland();
    #[cfg(not(target_os = "linux"))]
    false
}

/// Binds changed keys, or fails without a change. Returns false when the desktop has to do it.
pub fn change_shortcuts(before: &ShortcutsConfig, keys: &ShortcutsConfig) -> Result<bool> {
    if before == keys {
        return Ok(true);
    }
    #[cfg(target_os = "linux")]
    {
        let exe = std::env::current_exe()?;
        // An update replaces the file while the popup keeps running.
        let exe = exe.to_str().and_then(|path| path.strip_suffix(" (deleted)")).map_or(exe.clone(), Into::into);
        let home = kopipe_core::user_home_dir().unwrap_or_else(std::env::temp_dir);
        shortcuts::change(&home, &exe, before, keys)
    }
    #[cfg(not(target_os = "linux"))]
    Ok(false)
}

#[cfg(target_os = "linux")]
type WatcherState = AtomicBool;
#[cfg(target_os = "macos")]
type WatcherState = kopipe_core::ClipboardPoller<isize>;
#[cfg(target_os = "windows")]
type WatcherState = kopipe_core::ClipboardPoller<u32>;

#[derive(Clone)]
pub struct ClipboardRecording(Arc<WatcherState>);

impl Default for ClipboardRecording {
    fn default() -> Self {
        let state = WatcherState::default();
        // Windows ignores the startup clipboard. Sample before the daemon
        // accepts commands so a delayed watcher cannot overwrite a resume.
        #[cfg(target_os = "windows")]
        let _ = state.begin(kopipe_platform_windows::clipboard_sequence);
        Self(Arc::new(state))
    }
}

impl ClipboardRecording {
    pub fn is_paused(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.0.load(Ordering::Relaxed);
        #[cfg(not(target_os = "linux"))]
        self.0.is_paused()
    }

    pub fn pause(&self) {
        #[cfg(target_os = "linux")]
        self.0.store(true, Ordering::Relaxed);
        #[cfg(not(target_os = "linux"))]
        self.0.pause();
    }

    pub fn resume(&self) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.0.store(false, Ordering::Relaxed);
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            self.0.resume(kopipe_platform_macos::clipboard_sequence)
        }
        #[cfg(target_os = "windows")]
        self.0.resume(kopipe_platform_windows::clipboard_sequence)
    }
}

pub fn run_clipboard_watcher(
    config: Arc<RwLock<KopipeConfig>>,
    recording: ClipboardRecording,
    tx: Sender<NewHistoryEntry>,
) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        kopipe_platform_linux::run_wayland_clipboard_watcher(config, recording.0, tx)
    }
    #[cfg(target_os = "macos")]
    {
        kopipe_platform_macos::run_macos_clipboard_watcher(config, recording.0, tx)
    }
    #[cfg(target_os = "windows")]
    {
        kopipe_platform_windows::run_windows_clipboard_watcher(config, recording.0, tx)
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

pub fn resolve_popup_position(mode: &str, win_w: f32, win_h: f32) -> Option<PopupPlacement> {
    #[cfg(target_os = "linux")]
    {
        kopipe_platform_linux::resolve_popup_position(mode, win_w, win_h)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (mode, win_w, win_h);
        None
    }
    #[cfg(target_os = "windows")]
    {
        kopipe_platform_windows::resolve_popup_position(mode, win_w, win_h)
    }
}

/// Moves and resizes this process's open popup. Only Hyprland can.
pub fn move_popup(pos: PopupPlacement) -> bool {
    #[cfg(target_os = "linux")]
    {
        kopipe_platform_linux::hyprland::move_hyprland_popup(pos)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pos;
        false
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

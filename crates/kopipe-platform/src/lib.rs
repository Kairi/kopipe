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
use kopipe_core::{
    DesktopKind, GlobalShortcutsInspection, KopipeConfig, NewHistoryEntry, ShortcutSlotStatus,
    ShortcutsConfig, ThemePalette,
};
pub use kopipe_core::{PopupAnchorCorner, PopupPlacement, WorkAreaRect};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};

#[cfg(target_os = "linux")]
pub use kopipe_platform_linux::{
    HyprlandBackend as PlatformWindowBackend, HyprpickerBackend as PlatformColorPickerBackend,
    WaylandClipboardBackend as PlatformClipboardBackend, clipboard::MissingDataControl,
    hyprland::{prepare_hyprland_popup, release_hyprland_popup}, shortcuts, sway_shortcuts,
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

#[cfg(not(target_os = "linux"))]
pub fn release_hyprland_popup() {}

/// Fast session check. Inspection also checks the actual config file and bindings.
pub fn manages_shortcuts() -> bool {
    #[cfg(target_os = "linux")]
    return shortcuts::is_hyprland() || sway_shortcuts::is_sway();
    #[cfg(not(target_os = "linux"))]
    false
}

#[cfg(target_os = "linux")]
pub fn desktop() -> DesktopKind {
    let current = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let hyprland = shortcuts::is_hyprland();
    // A nested Sway may inherit the outer Hyprland socket, as in the window backend.
    if sway_shortcuts::is_sway()
        && (!hyprland || current.split(':').any(|d| d.eq_ignore_ascii_case("sway")))
    {
        return DesktopKind::Sway;
    }
    if hyprland {
        return DesktopKind::Hyprland;
    }
    let current = current.to_ascii_uppercase();
    if current.contains("GNOME") {
        DesktopKind::Gnome
    } else if current.contains("KDE") || current.contains("PLASMA") {
        DesktopKind::Kde
    } else {
        DesktopKind::LinuxOther
    }
}

fn shortcut_exe() -> std::io::Result<std::path::PathBuf> {
    let exe = std::env::current_exe()?;
    // An update can replace the file while the popup keeps running.
    #[cfg(target_os = "linux")]
    if let Some(path) = exe.to_str().and_then(|p| p.strip_suffix(" (deleted)")) {
        return Ok(path.into());
    }
    Ok(exe)
}

/// Returns actual registration and conflict status, or commands for the desktop's settings.
pub fn inspect_global_shortcuts(keys: &ShortcutsConfig) -> GlobalShortcutsInspection {
    let exe = shortcut_exe().unwrap_or_else(|_| "kopipe".into());
    #[cfg(target_os = "linux")]
    let desktop = {
        let home = kopipe_core::user_home_dir().unwrap_or_else(std::env::temp_dir);
        match desktop() {
            DesktopKind::Hyprland => return shortcuts::inspect(&home, &exe, keys),
            DesktopKind::Sway => return sway_shortcuts::inspect(&home, &exe, keys),
            other => other,
        }
    };
    #[cfg(not(target_os = "linux"))]
    let _ = keys;
    #[cfg(target_os = "macos")]
    let desktop = DesktopKind::MacOs;
    #[cfg(target_os = "windows")]
    let desktop = DesktopKind::Windows;
    manual_shortcuts(desktop, exe.to_str().unwrap_or("kopipe"))
}

fn manual_shortcuts(desktop: DesktopKind, exe: &str) -> GlobalShortcutsInspection {
    let command = if desktop == DesktopKind::Windows {
        if exe.contains([' ', '&', '(', ')', '^']) {
            format!("\"{exe}\"")
        } else {
            exe.to_owned()
        }
    } else if exe.bytes().all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b)) {
        exe.to_owned()
    } else {
        format!("'{}'", exe.replace('\'', "'\\''"))
    };
    GlobalShortcutsInspection {
        desktop,
        manages_shortcuts: false,
        toggle: ShortcutSlotStatus::default(),
        toggle_details: ShortcutSlotStatus::default(),
        toggle_command: format!("{command} toggle"),
        details_command: format!("{command} toggle --details"),
        note: None,
    }
}

#[cfg(target_os = "linux")]
fn shortcut_target(home: &std::path::Path) -> DesktopKind {
    match desktop() {
        active @ (DesktopKind::Hyprland | DesktopKind::Sway) => active,
        _ if shortcuts::has_config(home) => DesktopKind::Hyprland,
        _ if sway_shortcuts::has_config(home) => DesktopKind::Sway,
        other => other,
    }
}

#[cfg(target_os = "linux")]
pub fn install_shortcuts(
    home: &std::path::Path,
    exe: &std::path::Path,
    keys: &ShortcutsConfig,
) -> Result<()> {
    match shortcut_target(home) {
        DesktopKind::Hyprland => shortcuts::install(home, exe, keys),
        DesktopKind::Sway => sway_shortcuts::install(home, exe, keys),
        _ => Ok(()),
    }
}

/// Binds changed keys and keeps the exact compositor backup until `save_toml` succeeds.
/// Returns `Ok(false)` when shortcuts must be configured in the desktop's own settings.
pub fn change_shortcuts_and_save<F>(
    before: &ShortcutsConfig,
    keys: &ShortcutsConfig,
    force_install: bool,
    save_toml: F,
) -> Result<bool>
where
    F: FnOnce() -> Result<()>,
{
    if before == keys && !force_install {
        save_toml()?;
        return Ok(true);
    }
    #[cfg(target_os = "linux")]
    {
        let exe = shortcut_exe()?;
        let home = kopipe_core::user_home_dir().unwrap_or_else(std::env::temp_dir);
        let empty = ShortcutsConfig {
            toggle: kopipe_core::Shortcut::default(),
            toggle_details: kopipe_core::Shortcut::default(),
        };
        let effective_before = if force_install { &empty } else { before };
        match shortcut_target(&home) {
            DesktopKind::Hyprland => {
                shortcuts::change_with_commit(&home, &exe, effective_before, keys, save_toml)
            }
            DesktopKind::Sway => {
                sway_shortcuts::change_with_commit(&home, &exe, effective_before, keys, save_toml)
            }
            _ => {
                save_toml()?;
                Ok(false)
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        save_toml()?;
        Ok(false)
    }
}

/// Binds changed keys, or fails without a change. Returns false when the desktop has to do it.
pub fn change_shortcuts(before: &ShortcutsConfig, keys: &ShortcutsConfig) -> Result<bool> {
    change_shortcuts_and_save(before, keys, false, || Ok(()))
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
    let is_ssh = ["SSH_CONNECTION", "SSH_TTY", "SSH_CLIENT"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
    #[cfg(target_os = "linux")]
    {
        let _ = is_ssh;
        std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
    }
    #[cfg(target_os = "macos")]
    {
        !is_ssh
    }
    #[cfg(target_os = "windows")]
    {
        let noninteractive = std::env::var("SESSIONNAME")
            .ok()
            .is_some_and(|s| s.eq_ignore_ascii_case("Services"));
        !is_ssh && !noninteractive
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::*;

    #[test]
    fn unmanaged_desktops_offer_commands_without_assuming_a_binding() {
        for desktop in
            [DesktopKind::Gnome, DesktopKind::Kde, DesktopKind::LinuxOther, DesktopKind::MacOs]
        {
            let status = manual_shortcuts(desktop, "/opt/My Kopipe/kopipe");
            assert_eq!(status.desktop, desktop);
            assert!(!status.manages_shortcuts && !status.toggle.bound && !status.toggle_details.bound);
            assert_eq!(status.toggle_command, "'/opt/My Kopipe/kopipe' toggle");
            assert_eq!(status.details_command, "'/opt/My Kopipe/kopipe' toggle --details");
            assert_eq!(manual_shortcuts(desktop, "/bin/kopipe").toggle_command, "/bin/kopipe toggle");
        }
        let status = manual_shortcuts(DesktopKind::Windows, r"C:\Program Files\kopipe.exe");
        assert_eq!(status.toggle_command, r#""C:\Program Files\kopipe.exe" toggle"#);
        assert_eq!(status.details_command, r#""C:\Program Files\kopipe.exe" toggle --details"#);
    }
}

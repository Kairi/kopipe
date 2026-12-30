use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ClipboardPoller, ColorPickerBackend, ColorValue, KopipeConfig,
    NewHistoryEntry, PasteBackend, PasteStrategy, ThemePalette,
    WindowContext, WindowContextBackend,
};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::Duration;

#[derive(Debug, Default, Clone)]
pub struct MacosClipboardBackend;

impl ClipboardBackend for MacosClipboardBackend {
    fn set_content(&self, payload: &ClipboardPayload) -> Result<()> {
        // Prefer PNG image if present
        if let Some((_mime, bytes)) = payload
            .entries
            .iter()
            .find(|(m, _)| m.starts_with("image/"))
        {
            let tmp = std::env::temp_dir().join(format!("kopipe-clip-{}.png", std::process::id()));
            std::fs::write(&tmp, bytes)?;
            let status = Command::new("osascript")
                .args([
                    "-e",
                    "on run argv",
                    "-e",
                    "set the clipboard to (read (POSIX file (item 1 of argv)) as «class PNGf»)",
                    "-e",
                    "end run",
                    "--",
                ])
                .arg(&tmp)
                .status()
                .context("invoke osascript to set PNG clipboard")?;
            let _ = std::fs::remove_file(&tmp);
            if !status.success() {
                anyhow::bail!("osascript failed to write image to macOS clipboard");
            }
            return Ok(());
        }

        #[cfg(target_os = "macos")]
        if let Some(html) = payload.entries.get("text/html") {
            let text = payload.entries.get("text/plain;charset=utf-8").map_or(&[][..], Vec::as_slice);
            return watcher::write_rich_text(&String::from_utf8_lossy(text), html);
        }

        // Fallback to plain text via pbcopy
        let text = payload
            .entries
            .get("text/plain;charset=utf-8")
            .or_else(|| payload.entries.get("text/plain"))
            .or_else(|| payload.entries.get("text/uri-list"))
            .or_else(|| payload.entries.values().next())
            .cloned()
            .unwrap_or_default();

        // pbcopy reads its input in the locale's encoding, and a LaunchAgent has no locale.
        let mut child = Command::new("pbcopy")
            .env("LC_ALL", "en_US.UTF-8")
            .stdin(Stdio::piped())
            .spawn()
            .context("spawn pbcopy")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&text)?;
        }
        let status = child.wait()?;
        if !status.success() {
            anyhow::bail!("pbcopy exited with {status}");
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct MacosWindowBackend {
    config: KopipeConfig,
}

impl MacosWindowBackend {
    pub fn new(config: KopipeConfig) -> Self {
        Self { config }
    }
}

impl WindowContextBackend for MacosWindowBackend {
    fn active_window(&self) -> Result<Option<WindowContext>> {
        let script = r#"
tell application "System Events"
    set frontApp to first application process whose frontmost is true
    set appName to name of frontApp
    set bundleId to ""
    try
        set bundleId to bundle identifier of frontApp
    end try
    set winTitle to ""
    try
        set winTitle to name of front window of frontApp
    end try
    set processId to unix id of frontApp
    return (processId as text) & linefeed & bundleId & "|||" & appName & "|||" & winTitle
end tell
"#;
        let output = Command::new("osascript")
            .args(["-e", script])
            .output()
            .context("query frontmost macOS window via osascript")?;
        if !output.status.success() {
            return Ok(None);
        }
        let raw = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(parse_macos_window_output(&raw))
    }
}

fn paste_pid(target: Option<&WindowContext>) -> Result<u32> {
    target
        .and_then(|win| win.address.as_deref())
        .and_then(|pid| pid.parse().ok())
        .filter(|&pid| pid > 0)
        .context("original paste process is unknown")
}

impl PasteBackend for MacosWindowBackend {
    fn paste_into(&self, target: Option<&WindowContext>, strategy: PasteStrategy) -> Result<()> {
        let resolved = match strategy {
            PasteStrategy::CopyOnly => return Ok(()),
            PasteStrategy::Auto => self
                .config
                .effective_paste_strategy(target.map(|t| t.app_class.as_str())),
            other => other,
        };
        if resolved == PasteStrategy::CopyOnly {
            return Ok(());
        }

        if self.config.paste.auto_paste_delay_ms > 0 {
            thread::sleep(Duration::from_millis(self.config.paste.auto_paste_delay_ms));
        }

        // Target the running process, never relaunch an app by bundle ID.
        // Check focus again immediately before the global keystroke.
        let pid = paste_pid(target)?;
        let script = r#"
on run argv
    set targetPid to (item 1 of argv) as integer
    tell application "System Events"
        set destination to first application process whose unix id is targetPid
        set frontmost of destination to true
        delay 0.05
        set focusedApp to first application process whose frontmost is true
        if (unix id of focusedApp) is not targetPid then error "Original app is not focused"
        keystroke "v" using command down
    end tell
end run
"#;
        let status = Command::new("osascript")
            .args(["-e", script, "--"])
            .arg(pid.to_string())
            .status()
            .context("send Cmd+V via osascript")?;
        if !status.success() {
            anyhow::bail!("macOS auto-paste failed (grant Accessibility permission to kopipe)");
        }
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct MacosColorPickerBackend;

impl ColorPickerBackend for MacosColorPickerBackend {
    fn pick_color(&self) -> Result<Option<ColorValue>> {
        let output = Command::new("osascript")
            .args(["-e", "choose color"])
            .output()
            .context("launch macOS color picker")?;
        if !output.status.success() {
            return Ok(None);
        }
        let raw = String::from_utf8_lossy(&output.stdout);
        Ok(parse_macos_choose_color(&raw))
    }
}

#[cfg(any(target_os = "macos", test))]
mod watcher;

#[cfg(target_os = "macos")]
pub use watcher::{clipboard_sequence, run_macos_clipboard_watcher};

#[cfg(not(target_os = "macos"))]
pub fn run_macos_clipboard_watcher(
    _config: Arc<RwLock<KopipeConfig>>,
    _poller: Arc<ClipboardPoller<isize>>,
    _tx: Sender<NewHistoryEntry>,
) -> Result<()> {
    anyhow::bail!("The macOS pasteboard is only available on macOS")
}

pub fn load_macos_theme() -> ThemePalette {
    let is_dark = Command::new("defaults")
        .args(["read", "-g", "AppleInterfaceStyle"])
        .output()
        .ok()
        .is_some_and(|o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout)
                    .to_ascii_lowercase()
                    .contains("dark")
        });
    if is_dark {
        ThemePalette::default_dark()
    } else {
        ThemePalette {
            name: "macOS Light".to_string(),
            background: 0xf5f5f7,
            surface: 0xffffff,
            foreground: 0x1d1d1f,
            muted: 0x6e6e73,
            accent: 0x0071e3,
            border: 0xd2d2d7,
            selection_bg: 0xe8f0fe,
            selection_fg: 0x1d1d1f,
        }
    }
}

pub fn parse_macos_window_output(raw: &str) -> Option<WindowContext> {
    let (address, raw) = match raw.split_once('\n') {
        Some((pid, rest)) if pid.parse::<u32>().is_ok() => (Some(pid.to_string()), rest),
        _ => (None, raw),
    };
    let mut parts = raw.splitn(3, "|||");
    let bundle_id = parts.next()?.trim();
    let app_name = parts.next().unwrap_or("").trim();
    let title = parts.next().unwrap_or("").trim();
    let app_class = if !bundle_id.is_empty() {
        bundle_id
    } else {
        app_name
    };
    if app_class.is_empty() {
        return None;
    }
    Some(WindowContext {
        address,
        app_class: app_class.to_string(),
        title: title.to_string(),
    })
}

pub fn parse_macos_choose_color(raw: &str) -> Option<ColorValue> {
    let nums: Vec<u16> = raw
        .trim()
        .split(',')
        .filter_map(|s| s.trim().parse::<u16>().ok())
        .collect();
    if nums.len() != 3 {
        return None;
    }
    Some(ColorValue {
        r: (nums[0] / 257) as u8,
        g: (nums[1] / 257) as u8,
        b: (nums[2] / 257) as u8,
        a: 255,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_the_original_macos_process_for_paste() {
        let target = parse_macos_window_output("4312\ncom.editor|||Editor|||Untitled").unwrap();
        assert_eq!(target.app_class, "com.editor");
        assert_eq!(target.address.as_deref(), Some("4312"));
        assert_eq!(paste_pid(Some(&target)).unwrap(), 4312);
        assert!(paste_pid(None).is_err());
        for bad in ["0", "-1", "com.editor", "99999999999999"] {
            let mut stale = target.clone();
            stale.address = Some(bad.into());
            assert!(paste_pid(Some(&stale)).is_err());
        }
    }

    #[test]
    fn parses_macos_window_output() {
        let ctx = parse_macos_window_output("com.mitchellh.ghostty|||Ghostty|||kopipe")
            .expect("parsed");
        assert_eq!(ctx.app_class, "com.mitchellh.ghostty");
        assert_eq!(ctx.title, "kopipe");

        let fallback = parse_macos_window_output("|||Finder|||Downloads").expect("fallback");
        assert_eq!(fallback.app_class, "Finder");
        assert!(parse_macos_window_output("||||||").is_none());
    }

    #[test]
    fn parses_macos_16bit_color_picker_output() {
        let c = parse_macos_choose_color("65535, 32768, 0").expect("color");
        assert_eq!(c.r, 255);
        assert_eq!(c.g, 127);
        assert_eq!(c.b, 0);
        assert!(parse_macos_choose_color("invalid").is_none());
    }
}

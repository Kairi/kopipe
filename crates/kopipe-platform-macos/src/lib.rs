use anyhow::{Context, Result};
use kopipe_core::{
    ClipboardBackend, ClipboardPayload, ColorPickerBackend, ColorValue, KopipeConfig,
    NewHistoryEntry, PasswordManagerPolicy, PasteBackend, PasteStrategy, ThemePalette,
    WindowContext, WindowContextBackend, classify_text,
};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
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

        // Fallback to plain text via pbcopy
        let text = payload
            .entries
            .get("text/plain;charset=utf-8")
            .or_else(|| payload.entries.get("text/plain"))
            .or_else(|| payload.entries.get("text/uri-list"))
            .or_else(|| payload.entries.values().next())
            .cloned()
            .unwrap_or_default();

        let mut child = Command::new("pbcopy")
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
    return bundleId & "|||" & appName & "|||" & winTitle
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

        // On macOS, Cmd+V works universally across both terminals and GUI apps.
        let mut cmd = Command::new("osascript");
        if let Some(win) = target
            && !win.app_class.is_empty()
        {
            cmd.args([
                "-e",
                "on run argv",
                "-e",
                "tell application id (item 1 of argv) to activate",
                "-e",
                "delay 0.05",
                "-e",
                "tell application \"System Events\" to keystroke \"v\" using command down",
                "-e",
                "end run",
                "--",
                &win.app_class,
            ]);
        } else {
            cmd.args([
                "-e",
                "tell application \"System Events\" to keystroke \"v\" using command down",
            ]);
        }

        let status = cmd.status().context("send Cmd+V via osascript")?;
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

/// Polls the macOS pasteboard every 250ms and emits new clipboard entries.
pub fn run_macos_clipboard_watcher(
    config: Arc<RwLock<KopipeConfig>>,
    paused: Arc<AtomicBool>,
    tx: Sender<NewHistoryEntry>,
) -> Result<()> {
    let mut last_hash: Option<String> = None;

    loop {
        thread::sleep(Duration::from_millis(250));
        if paused.load(Ordering::Relaxed) {
            continue;
        }

        let output = match Command::new("pbpaste").output() {
            Ok(out) if out.status.success() => out.stdout,
            _ => continue,
        };
        if output.is_empty() {
            continue;
        }

        let current_cfg = config.read().map(|g| g.clone()).unwrap_or_default();
        if output.len() > current_cfg.history.max_blob_bytes {
            continue;
        }

        let hash = blake3::hash(&output).to_hex().to_string();
        if last_hash.as_deref() == Some(hash.as_str()) {
            continue;
        }
        last_hash = Some(hash.clone());

        let win_backend = MacosWindowBackend::new(current_cfg.clone());
        let source = win_backend.active_window().ok().flatten();

        if let Some(src) = &source
            && current_cfg.is_app_excluded(&src.app_class)
            && current_cfg.privacy.password_manager_policy == PasswordManagerPolicy::Skip
        {
            continue;
        }

        let text = String::from_utf8_lossy(&output).to_string();
        if text.trim().is_empty() {
            continue;
        }

        let kind = classify_text(&text);
        let entry = NewHistoryEntry {
            source,
            kind,
            mime_types: vec!["text/plain;charset=utf-8".to_string()],
            byte_size: output.len() as u64,
            content_hash: hash,
            text_content: Some(text),
            blob_bytes: None,
            image_width: None,
            image_height: None,
        };
        let _ = tx.send(entry);
    }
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
        address: None,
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

use anyhow::{Context, Result};
use kopipe_core::{KopipeConfig, PasteBackend, PasteStrategy, WindowContext, WindowContextBackend};
use serde::Deserialize;
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct HyprlandBackend {
    config: KopipeConfig,
}

impl HyprlandBackend {
    pub fn new(config: KopipeConfig) -> Self {
        Self { config }
    }
}

fn hyprland_command_socket_path() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    if sig.is_empty() {
        return None;
    }
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR")
        && !runtime_dir.is_empty()
    {
        let xdg_path = PathBuf::from(&runtime_dir)
            .join("hypr")
            .join(&sig)
            .join(".socket.sock");
        if xdg_path.exists() {
            return Some(xdg_path);
        }
    }
    let tmp_path = PathBuf::from("/tmp/hypr").join(&sig).join(".socket.sock");
    tmp_path.exists().then_some(tmp_path)
}

pub(crate) fn hyprland_ipc_request(command: &str) -> Result<String> {
    let sock_path = hyprland_command_socket_path().context("Hyprland IPC socket unavailable")?;
    let mut stream = UnixStream::connect(&sock_path)
        .with_context(|| format!("connect to Hyprland socket {}", sock_path.display()))?;
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    stream.write_all(command.as_bytes())?;
    stream.flush()?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

#[derive(Debug, Deserialize)]
struct HyprActiveWindow {
    #[serde(default)]
    address: String,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
}

pub fn parse_hyprctl_activewindow_json(raw: &str) -> Result<Option<WindowContext>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return Ok(None);
    }
    let parsed: HyprActiveWindow =
        serde_json::from_str(trimmed).context("parse hyprctl activewindow JSON")?;
    if parsed.class.is_empty() && parsed.title.is_empty() && parsed.address.is_empty() {
        return Ok(None);
    }
    Ok(Some(WindowContext {
        address: (!parsed.address.is_empty()).then_some(parsed.address),
        app_class: parsed.class,
        title: parsed.title,
    }))
}

impl WindowContextBackend for HyprlandBackend {
    fn active_window(&self) -> Result<Option<WindowContext>> {
        if let Ok(raw) = hyprland_ipc_request("j/activewindow") {
            return parse_hyprctl_activewindow_json(&raw);
        }
        let output = match Command::new("hyprctl").args(["-j", "activewindow"]).output() {
            Ok(out) => out,
            Err(err) => {
                tracing::debug!("hyprctl unavailable: {err}");
                return Ok(None);
            }
        };
        if !output.status.success() {
            return Ok(None);
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_hyprctl_activewindow_json(&stdout)
    }
}

fn can_use_wtype(
    target: Option<&WindowContext>,
    active: Option<&WindowContext>,
    hyprland: bool,
) -> bool {
    match target {
        Some(original) => original.address.as_deref().is_some_and(|addr| {
            !addr.is_empty() && Some(addr) == active.and_then(|win| win.address.as_deref())
        }),
        // Other Wayland compositors do not provide Hyprland window addresses.
        None => !hyprland,
    }
}

impl PasteBackend for HyprlandBackend {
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

        let shortcut_mods = match resolved {
            PasteStrategy::CtrlShiftV => "CTRL SHIFT",
            PasteStrategy::CtrlV | PasteStrategy::Auto => "CTRL",
            PasteStrategy::CopyOnly => return Ok(()),
        };

        let hyprland = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
            .is_some_and(|sig| !sig.is_empty());
        if let Some(address) = target.and_then(|t| t.address.as_deref()).filter(|s| !s.is_empty()) {
            let dispatch_arg = format!("{shortcut_mods}, V, address:{address}");
            if let Ok(resp) = hyprland_ipc_request(&format!("dispatch sendshortcut {dispatch_arg}"))
                && resp.trim() == "ok"
            {
                return Ok(());
            }

            let hypr_res = Command::new("hyprctl")
                .args(["dispatch", "sendshortcut", &dispatch_arg])
                .status();
            if matches!(hypr_res, Ok(status) if status.success()) {
                return Ok(());
            }
        }

        // wtype sends keys globally. Never redirect a failed targeted paste to
        // another app, even one with the same class and title.
        let active = if target.is_some() { self.active_window()? } else { None };
        anyhow::ensure!(
            can_use_wtype(target, active.as_ref(), hyprland),
            "original paste window is not focused"
        );
        let mut cmd = Command::new("wtype");
        match resolved {
            PasteStrategy::CtrlShiftV => {
                cmd.args(["-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl"]);
            }
            _ => {
                cmd.args(["-M", "ctrl", "-k", "v", "-m", "ctrl"]);
            }
        }
        let status = cmd.status().context("run wtype fallback for auto-paste")?;
        if !status.success() {
            anyhow::bail!("auto-paste command exited with status {status}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_shortcut_requires_the_original_hyprland_window() {
        let window = |addr: &str| WindowContext {
            address: Some(addr.into()),
            app_class: "editor".into(),
            title: "Untitled".into(),
        };
        let target = window("0x123");
        let other = window("0x456");
        assert!(can_use_wtype(Some(&target), Some(&target), true));
        assert!(!can_use_wtype(Some(&target), Some(&other), true));
        assert!(!can_use_wtype(Some(&target), None, true));
        assert!(!can_use_wtype(None, None, true));
        assert!(can_use_wtype(None, None, false));
    }

    #[test]
    fn parses_hyprctl_activewindow_output() {
        let json = r#"{
            "address": "0x55a1bc",
            "class": "com.mitchellh.ghostty",
            "title": "kairi@omarchy:~/kopipe"
        }"#;
        let ctx = parse_hyprctl_activewindow_json(json)
            .expect("parse json")
            .expect("window present");
        assert_eq!(ctx.address.as_deref(), Some("0x55a1bc"));
        assert_eq!(ctx.app_class, "com.mitchellh.ghostty");
        assert_eq!(ctx.title, "kairi@omarchy:~/kopipe");
    }

    #[test]
    fn handles_empty_hyprctl_window() {
        assert_eq!(parse_hyprctl_activewindow_json("{}").unwrap(), None);
        assert_eq!(parse_hyprctl_activewindow_json("").unwrap(), None);
    }
}

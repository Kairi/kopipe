use crate::sway;
use anyhow::{Context, Result};
use kopipe_core::{
    KopipeConfig, PasteBackend, PasteStrategy, PopupPlacement, WindowContext, WindowContextBackend,
};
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

/// Float the popup before it maps, so opening it never retiles the paste target.
/// Hyprland updates the same named, session-only rule on each open.
pub fn prepare_hyprland_popup(pos: PopupPlacement) -> bool {
    if Compositor::current() != Compositor::Hyprland {
        return false;
    }
    let x = pos.left.round() as i32;
    let y = pos.top.round() as i32;
    // Omit the titlebar rule (nil in Lua) when Hyprbars isn't loaded.
    let rule = format!(
        "eval hl.window_rule({{ name = 'kopipe-popup', match = {{ class = '^kopipe$' }}, \
            float = true, no_anim = true, border_size = 0, move = '{x} {y}', \
            ['hyprbars:no_bar'] = hl.plugin and hl.plugin.hyprbars and true }})"
    );
    hyprland_ipc_request(&rule).is_ok_and(|reply| reply.trim() == "ok")
}

/// Hyprland keeps the frame of a window that resizes itself, so ask it to do both.
/// `pos` is relative to the monitor, like the rule above. Moves take global coordinates.
pub fn move_hyprland_popup(pos: PopupPlacement) -> bool {
    if Compositor::current() != Compositor::Hyprland {
        return false;
    }
    let [x, y, w, h] = [pos.left, pos.top, pos.width, pos.height].map(|v| v.round() as i32);
    let pid = std::process::id();
    hyprland_ipc_request(&format!(
        "eval local w = hl.get_window('pid:{pid}'); local m = w.monitor.position; \
            hl.dispatch(hl.dsp.window.resize({{ x = {w}, y = {h}, window = w }})); \
            hl.dispatch(hl.dsp.window.move({{ x = m.x + {x}, y = m.y + {y}, window = w }}))"
    ))
    .is_ok_and(|reply| reply.trim() == "ok")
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

#[derive(Debug, PartialEq, Eq)]
enum Compositor {
    Hyprland,
    Sway(PathBuf),
    Other,
}

impl Compositor {
    fn current() -> Self {
        let hyprland = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
            .is_some_and(|sig| !sig.is_empty());
        let socket = std::env::var_os("SWAYSOCK").filter(|s| !s.is_empty()).map(PathBuf::from);
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        Self::select(hyprland, socket, &desktop)
    }

    fn select(hyprland: bool, socket: Option<PathBuf>, desktop: &str) -> Self {
        // A nested compositor can inherit the outer session's socket.
        if let Some(path) = socket
            && (!hyprland || desktop.split(':').any(|d| d.eq_ignore_ascii_case("sway")))
        {
            Self::Sway(path)
        } else if hyprland {
            Self::Hyprland
        } else {
            Self::Other
        }
    }

    fn hyprland_address(&self, target: Option<&WindowContext>) -> Option<u64> {
        if matches!(self, Self::Sway(_)) {
            return None;
        }
        // Only interpolate a parsed address into the compositor command.
        let hex = target?.address.as_deref()?.strip_prefix("0x")?;
        u64::from_str_radix(hex, 16).ok().filter(|addr| *addr != 0)
    }
}

impl WindowContextBackend for HyprlandBackend {
    fn active_window(&self) -> Result<Option<WindowContext>> {
        if let Compositor::Sway(socket) = Compositor::current() {
            return sway::active_window(&socket);
        }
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
    compositor: &Compositor,
) -> bool {
    match target {
        Some(original) => original.address.as_deref().is_some_and(|addr| {
            !addr.is_empty() && Some(addr) == active.and_then(|win| win.address.as_deref())
        }),
        // If focus lookup failed on Sway or Hyprland, leave the item copied.
        None => matches!(compositor, Compositor::Other),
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

        let compositor = Compositor::current();
        if let Some(address) = compositor.hyprland_address(target) {
            let dispatch = format!(
                "dispatch hl.dsp.send_shortcut({{ mods = '{shortcut_mods}', key = 'v', window = 'address:{address:#x}' }})"
            );
            if hyprland_ipc_request(&dispatch).is_ok_and(|reply| reply.trim() == "ok") {
                return Ok(());
            }

            // Older Hyprland sessions use the original dispatcher syntax.
            let dispatch_arg = format!("{shortcut_mods}, V, address:{address:#x}");
            if hyprland_ipc_request(&format!("dispatch sendshortcut {dispatch_arg}"))
                .is_ok_and(|reply| reply.trim() == "ok")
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
            can_use_wtype(target, active.as_ref(), &compositor),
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
        assert!(can_use_wtype(Some(&target), Some(&target), &Compositor::Hyprland));
        assert!(!can_use_wtype(Some(&target), Some(&other), &Compositor::Hyprland));
        assert!(!can_use_wtype(Some(&target), None, &Compositor::Hyprland));
        assert!(!can_use_wtype(None, None, &Compositor::Hyprland));
        assert!(can_use_wtype(None, None, &Compositor::Other));
    }

    #[test]
    fn hyprland_shortcuts_only_target_hexadecimal_window_addresses() {
        let address = |addr: &str| {
            let target = WindowContext {
                address: Some(addr.into()),
                app_class: "editor".into(),
                title: String::new(),
            };
            Compositor::Hyprland.hyprland_address(Some(&target))
        };
        assert_eq!(address("0x55a1Bc"), Some(0x55a1bc));
        for value in ["", "0x", "0x0", "sway:123:4", "unknown", "0x12,other", "0x12'"] {
            assert_eq!(address(value), None, "{value:?} is not a window address");
        }
    }

    #[test]
    fn nested_sessions_choose_one_compositor() {
        let socket = Some(PathBuf::from("/sway.sock"));
        let sway = Compositor::Sway("/sway.sock".into());
        assert_eq!(Compositor::select(false, socket.clone(), ""), sway);
        assert_eq!(Compositor::select(true, socket.clone(), "Sway:wlroots"), sway);
        assert_eq!(Compositor::select(true, socket, "Hyprland"), Compositor::Hyprland);
        assert_eq!(Compositor::select(false, None, ""), Compositor::Other);
    }

    #[test]
    fn sway_never_dispatches_through_hyprland_or_pastes_to_a_different_window() {
        let sway = Compositor::Sway("/sway.sock".into());
        let window = |addr: &str| WindowContext {
            address: Some(addr.into()),
            app_class: "foot".into(),
            title: "Terminal".into(),
        };
        let target = window("sway:a:7");
        assert!(can_use_wtype(Some(&target), Some(&target), &sway));
        for addr in ["sway:b:7", "sway:a:8", "0x123"] {
            let other = window(addr);
            assert!(!can_use_wtype(Some(&target), Some(&other), &sway));
            assert_eq!(sway.hyprland_address(Some(&other)), None);
        }
        assert!(!can_use_wtype(Some(&target), None, &sway));
        assert!(!can_use_wtype(None, None, &sway));
        assert_eq!(Compositor::Hyprland.hyprland_address(Some(&target)), None);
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

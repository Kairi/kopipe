use crate::hyprland::hyprland_ipc_request;
use serde::Deserialize;
use std::collections::VecDeque;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use zbus::zvariant::OwnedObjectPath;

/// Monitor-local top-left margin (logical pixels) for positioning a Wayland layer-shell popup.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupAnchorPosition {
    pub left: f32,
    pub top: f32,
}

#[derive(Debug, Deserialize)]
struct HyprMonitor {
    id: i64,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    #[serde(default = "default_scale")]
    scale: f32,
    #[serde(default)]
    transform: u8,
    #[serde(default)]
    focused: bool,
}

fn default_scale() -> f32 {
    1.0
}

impl HyprMonitor {
    fn logical_size(&self) -> (f32, f32) {
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        let (w, h) = if matches!(self.transform, 1 | 3 | 5 | 7) {
            (self.height as f32, self.width as f32)
        } else {
            (self.width as f32, self.height as f32)
        };
        (w / scale, h / scale)
    }

    fn contains(&self, gx: f32, gy: f32) -> bool {
        let (lw, lh) = self.logical_size();
        gx >= self.x as f32
            && gx < self.x as f32 + lw
            && gy >= self.y as f32
            && gy < self.y as f32 + lh
    }
}

#[derive(Debug, Deserialize)]
struct HyprActiveWindowGeom {
    #[serde(default)]
    at: [i32; 2],
    #[serde(default)]
    size: [i32; 2],
    #[serde(default)]
    pid: u32,
    #[serde(default)]
    monitor: i64,
}

#[derive(Debug, Deserialize)]
struct HyprCursorPos {
    x: i32,
    y: i32,
}

/// Resolve the popup's monitor-local `(left, top)` position for `mode`:
/// - `"center"`: returns `None` (caller uses centered layer-shell anchor)
/// - `"mouse"`: anchors near the current mouse pointer
/// - `"cursor"` (default): anchors at the active text caret via AT-SPI2, falling back to mouse pointer
pub fn resolve_popup_position(mode: &str, win_w: f32, win_h: f32) -> Option<PopupAnchorPosition> {
    if mode.eq_ignore_ascii_case("center") {
        return None;
    }

    let monitors: Vec<HyprMonitor> = hyprland_ipc_request("j/monitors")
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())?;
    if monitors.is_empty() {
        return None;
    }

    let active_win: Option<HyprActiveWindowGeom> = hyprland_ipc_request("j/activewindow")
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .filter(|w: &HyprActiveWindowGeom| w.size[0] > 0 && w.size[1] > 0);

    let cursor_pos: Option<HyprCursorPos> = hyprland_ipc_request("j/cursorpos")
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok());

    let monitor = active_win
        .as_ref()
        .and_then(|w| monitors.iter().find(|m| m.id == w.monitor))
        .or_else(|| {
            cursor_pos
                .as_ref()
                .and_then(|c| monitors.iter().find(|m| m.contains(c.x as f32, c.y as f32)))
        })
        .or_else(|| monitors.iter().find(|m| m.focused))
        .or_else(|| monitors.first())?;

    let (mon_w, mon_h) = monitor.logical_size();

    // 1. Try AT-SPI2 text caret when mode is "cursor" (or "caret").
    if !mode.eq_ignore_ascii_case("mouse")
        && let Some(ref aw) = active_win
        && aw.pid > 0
        && let Some((cx, cy, ch)) = query_atspi_caret_with_timeout(
            aw.pid,
            aw.at,
            aw.size,
            monitor.scale,
            Duration::from_millis(80),
        )
    {
        let local_x = cx - monitor.x as f32;
        let local_y = cy - monitor.y as f32;
        return Some(compute_clamped_anchor(
            local_x,
            local_y,
            ch.max(20.0),
            win_w,
            win_h,
            mon_w,
            mon_h,
        ));
    }

    // 2. Fallback to mouse pointer position (or active window center).
    if let Some(c) = cursor_pos {
        let local_x = c.x as f32 - monitor.x as f32;
        let local_y = c.y as f32 - monitor.y as f32;
        return Some(compute_clamped_anchor(
            local_x, local_y, 14.0, win_w, win_h, mon_w, mon_h,
        ));
    }

    None
}

/// Compute a clamped `(left, top)` monitor-local position near `(anchor_x, anchor_y)`.
/// Prefers placing the popup just below the caret/cursor; flips above if there is more room above,
/// and always clamps inside the monitor with a 16px safety margin.
pub fn compute_clamped_anchor(
    anchor_x: f32,
    anchor_y: f32,
    caret_height: f32,
    win_w: f32,
    win_h: f32,
    mon_w: f32,
    mon_h: f32,
) -> PopupAnchorPosition {
    const EDGE_PAD: f32 = 16.0;
    const GAP: f32 = 8.0;

    let max_left = (mon_w - win_w - EDGE_PAD).max(EDGE_PAD);
    let max_top = (mon_h - win_h - EDGE_PAD).max(EDGE_PAD);

    // Horizontally align popup left edge slightly before the caret so the search bar sits near it.
    let desired_left = anchor_x - 32.0;
    let left = desired_left.clamp(EDGE_PAD, max_left);

    // Vertically prefer below the caret; flip above if it doesn't fit below and fits better above.
    let below_top = anchor_y + caret_height + GAP;
    let above_top = anchor_y - win_h - GAP;
    let top = if below_top + win_h + EDGE_PAD <= mon_h {
        below_top
    } else if above_top >= EDGE_PAD {
        above_top
    } else {
        // Neither fully fits without overlap: pick whichever side has more space and clamp.
        let space_below = mon_h - (anchor_y + caret_height);
        let space_above = anchor_y;
        if space_above > space_below {
            above_top.clamp(EDGE_PAD, max_top)
        } else {
            below_top.clamp(EDGE_PAD, max_top)
        }
    };

    PopupAnchorPosition { left, top }
}

const STATE_EDITABLE_BIT: u32 = 1 << 7;
const STATE_FOCUSED_BIT: u32 = 1 << 12;

fn query_atspi_caret_with_timeout(
    target_pid: u32,
    win_at: [i32; 2],
    win_size: [i32; 2],
    mon_scale: f32,
    timeout: Duration,
) -> Option<(f32, f32, f32)> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let res = query_atspi_caret(target_pid, win_at, win_size, mon_scale, timeout);
        let _ = tx.send(res);
    });
    rx.recv_timeout(timeout).ok().flatten()
}

fn query_atspi_caret(
    target_pid: u32,
    win_at: [i32; 2],
    win_size: [i32; 2],
    mon_scale: f32,
    budget: Duration,
) -> Option<(f32, f32, f32)> {
    let deadline = Instant::now() + budget;

    let session = zbus::blocking::Connection::session().ok()?;
    let addr_msg = session
        .call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.a11y.Bus"),
            "GetAddress",
            &(),
        )
        .ok()?;
    let a11y_addr: String = addr_msg.body().deserialize().ok()?;
    if a11y_addr.is_empty() {
        return None;
    }

    let a11y = zbus::blocking::connection::Builder::address(a11y_addr.as_str())
        .ok()?
        .build()
        .ok()?;

    let root_msg = a11y
        .call_method(
            Some("org.a11y.atspi.Registry"),
            "/org/a11y/atspi/accessible/root",
            Some("org.a11y.atspi.Accessible"),
            "GetChildren",
            &(),
        )
        .ok()?;
    let apps: Vec<(String, OwnedObjectPath)> = root_msg.body().deserialize().ok()?;

    // Locate the AT-SPI2 application matching the active Hyprland window PID.
    let mut matched_app: Option<(String, OwnedObjectPath)> = None;
    for (bus_name, path) in apps {
        if Instant::now() >= deadline {
            return None;
        }
        if let Ok(pid_msg) = a11y.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &(&bus_name,),
        ) && let Ok(pid) = pid_msg.body().deserialize::<u32>()
            && pid == target_pid
        {
            matched_app = Some((bus_name, path));
            break;
        }
    }

    let (app_bus, app_path) = matched_app?;

    // Breadth-first search within the single active app for the FOCUSED node.
    let mut queue: VecDeque<(OwnedObjectPath, usize)> = VecDeque::new();
    queue.push_back((app_path, 0));
    let mut visited = 0usize;
    let mut focused_node: Option<(OwnedObjectPath, bool)> = None;

    while let Some((path, depth)) = queue.pop_front() {
        if Instant::now() >= deadline || visited >= 220 {
            break;
        }
        visited += 1;

        if depth > 0
            && let Ok(state_msg) = a11y.call_method(
                Some(app_bus.as_str()),
                path.as_str(),
                Some("org.a11y.atspi.Accessible"),
                "GetState",
                &(),
            )
            && let Ok(states) = state_msg.body().deserialize::<Vec<u32>>()
        {
            let bits0 = states.first().copied().unwrap_or(0);
            let is_focused = (bits0 & STATE_FOCUSED_BIT) != 0;
            let is_editable = (bits0 & STATE_EDITABLE_BIT) != 0;
            if is_focused {
                focused_node = Some((path.clone(), is_editable));
                if is_editable {
                    break;
                }
            }
        }

        if depth < 9
            && let Ok(children_msg) = a11y.call_method(
                Some(app_bus.as_str()),
                path.as_str(),
                Some("org.a11y.atspi.Accessible"),
                "GetChildren",
                &(),
            )
            && let Ok(children) = children_msg.body().deserialize::<Vec<(String, OwnedObjectPath)>>()
        {
            for (child_bus, child_path) in children.into_iter().take(48) {
                if child_bus == app_bus {
                    queue.push_back((child_path, depth + 1));
                }
            }
        }
    }

    let (node_path, is_editable) = focused_node?;

    // 1. Try org.a11y.atspi.Text::CaretOffset + GetCharacterExtents.
    if let Ok(caret_msg) = a11y.call_method(
        Some(app_bus.as_str()),
        node_path.as_str(),
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &("org.a11y.atspi.Text", "CaretOffset"),
    ) && let Ok(val) = caret_msg.body().deserialize::<zbus::zvariant::OwnedValue>()
        && let Ok(offset) = i32::try_from(val)
    {
        for try_off in [offset, offset.saturating_sub(1)] {
            if let Ok(ext_msg) = a11y.call_method(
                Some(app_bus.as_str()),
                node_path.as_str(),
                Some("org.a11y.atspi.Text"),
                "GetCharacterExtents",
                &(try_off, 1u32), // COORD_TYPE_WINDOW = 1
            ) && let Ok((x, y, _w, h)) = ext_msg.body().deserialize::<(i32, i32, i32, i32)>()
                && (x > 0 || y > 0)
                && h > 0
            {
                return Some(normalize_window_coords(
                    x, y, h, win_at, win_size, mon_scale,
                ));
            }
        }
    }

    // 2. If it's an editable input (e.g. empty text box), use Component::GetExtents.
    if is_editable
        && let Ok(ext_msg) = a11y.call_method(
            Some(app_bus.as_str()),
            node_path.as_str(),
            Some("org.a11y.atspi.Component"),
            "GetExtents",
            &(1u32,), // COORD_TYPE_WINDOW = 1
        )
        && let Ok((x, y, w, h)) = ext_msg.body().deserialize::<(i32, i32, i32, i32)>()
        && w > 0
        && h > 0
        && (w < win_size[0] || h < win_size[1])
    {
        return Some(normalize_window_coords(
            x, y, h, win_at, win_size, mon_scale,
        ));
    }

    None
}

fn normalize_window_coords(
    x: i32,
    y: i32,
    h: i32,
    win_at: [i32; 2],
    win_size: [i32; 2],
    mon_scale: f32,
) -> (f32, f32, f32) {
    let scale = if mon_scale > 0.0 { mon_scale } else { 1.0 };
    // Some toolkits (GTK4/Chromium on Wayland) report physical pixels (> logical window size).
    let (lx, ly, lh) = if scale > 1.05
        && (x as f32 > win_size[0] as f32 * 1.05 || y as f32 > win_size[1] as f32 * 1.05)
    {
        (x as f32 / scale, y as f32 / scale, h as f32 / scale)
    } else {
        (x as f32, y as f32, h as f32)
    };
    (win_at[0] as f32 + lx, win_at[1] as f32 + ly, lh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_mode_returns_none() {
        assert_eq!(resolve_popup_position("center", 1060.0, 680.0), None);
    }

    #[test]
    fn anchor_places_below_caret_when_room_exists() {
        let pos = compute_clamped_anchor(400.0, 200.0, 22.0, 800.0, 500.0, 1920.0, 1200.0);
        assert_eq!(pos.left, 368.0);
        assert_eq!(pos.top, 230.0);
    }

    #[test]
    fn anchor_flips_above_caret_near_bottom_edge() {
        let pos = compute_clamped_anchor(400.0, 1050.0, 22.0, 800.0, 500.0, 1920.0, 1200.0);
        assert_eq!(pos.left, 368.0);
        assert_eq!(pos.top, 1050.0 - 500.0 - 8.0);
    }

    #[test]
    fn anchor_clamps_inside_right_edge() {
        let pos = compute_clamped_anchor(1850.0, 200.0, 20.0, 1060.0, 680.0, 1920.0, 1200.0);
        assert_eq!(pos.left, 1920.0 - 1060.0 - 16.0);
        assert_eq!(pos.top, 228.0);
    }
}

use crate::hyprland::hyprland_ipc_request;
pub use kopipe_core::PopupPlacement;
use kopipe_core::{WorkAreaRect, compute_popup_placement};
use serde::Deserialize;
use std::collections::VecDeque;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use zbus::zvariant::OwnedObjectPath;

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
    #[serde(default)]
    reserved: [i32; 4],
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

    fn work_area(&self) -> WorkAreaRect {
        let (lw, lh) = self.logical_size();
        let left = (self.reserved[0].max(0) as f32).min(lw);
        let top = (self.reserved[1].max(0) as f32).min(lh);
        let right = (lw - self.reserved[2].max(0) as f32).max(left);
        let bottom = (lh - self.reserved[3].max(0) as f32).max(top);
        WorkAreaRect {
            left,
            top,
            right,
            bottom,
        }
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
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
}

#[derive(Debug, Deserialize)]
struct HyprCursorPos {
    x: i32,
    y: i32,
}

/// Resolve the popup's monitor-local placement and anchor corner for `mode`:
/// - `"center"`: returns `None` (caller uses centered layer-shell anchor)
/// - `"mouse"`: anchors near the current mouse pointer
/// - `"cursor"` (default): anchors at the active text caret via AT-SPI2, falling back to mouse pointer
pub fn resolve_popup_position(mode: &str, win_w: f32, win_h: f32) -> Option<PopupPlacement> {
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

    let area = monitor.work_area();

    // 1a. Try Rex terminal cursor position when the active window is Rex (`dev.shuv.rex-rune`).
    if !mode.eq_ignore_ascii_case("mouse")
        && let Some(ref aw) = active_win
        && is_rex_window_class(&aw.class)
        && let Some((cx, cy, ch)) = query_rex_caret_with_timeout(
            &aw.title,
            aw.pid,
            aw.at,
            aw.size,
            monitor.scale,
            Duration::from_millis(200),
        )
    {
        let local_x = cx - monitor.x as f32;
        let local_y = cy - monitor.y as f32;
        return Some(compute_popup_placement(
            local_x,
            local_y,
            ch.clamp(12.0, 36.0),
            win_w,
            win_h,
            area,
        ));
    }

    // 1b. Try AT-SPI2 text caret when mode is "cursor" (or "caret").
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
        return Some(compute_popup_placement(
            local_x,
            local_y,
            ch.clamp(12.0, 32.0),
            win_w,
            win_h,
            area,
        ));
    }

    // 2. Fallback to mouse pointer position: reserve a 20px text-line band centered on the pointer
    // so clicking a line of text (e.g. in Electron/Notion) keeps that line unobstructed.
    if let Some(c) = cursor_pos {
        let local_x = c.x as f32 - monitor.x as f32;
        let local_y = c.y as f32 - monitor.y as f32 - 10.0;
        return Some(compute_popup_placement(
            local_x, local_y, 20.0, win_w, win_h, area,
        ));
    }

    None
}

/// Compute a clamped monitor-local placement near `(anchor_x, anchor_y)` inside `(0, 0, mon_w, mon_h)`.
pub fn compute_clamped_anchor(
    anchor_x: f32,
    anchor_y: f32,
    caret_height: f32,
    win_w: f32,
    win_h: f32,
    mon_w: f32,
    mon_h: f32,
) -> PopupPlacement {
    compute_popup_placement(
        anchor_x,
        anchor_y,
        caret_height,
        win_w,
        win_h,
        WorkAreaRect {
            left: 0.0,
            top: 0.0,
            right: mon_w,
            bottom: mon_h,
        },
    )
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
    // Track each node's depth-1 window frame so HiDPI physical-pixel toolkits can be detected
    // even when the caret sits near the top-left of the window.
    let mut queue: VecDeque<(OwnedObjectPath, usize, Option<OwnedObjectPath>)> = VecDeque::new();
    queue.push_back((app_path, 0, None));
    let mut visited = 0usize;
    let mut focused_node: Option<(OwnedObjectPath, bool, Option<OwnedObjectPath>)> = None;

    while let Some((path, depth, frame_path)) = queue.pop_front() {
        if Instant::now() >= deadline || visited >= 220 {
            break;
        }
        visited += 1;

        let current_frame = if depth == 1 {
            Some(path.clone())
        } else {
            frame_path
        };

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
                focused_node = Some((path.clone(), is_editable, current_frame.clone()));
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
                    queue.push_back((child_path, depth + 1, current_frame.clone()));
                }
            }
        }
    }

    let (node_path, is_editable, frame_path) = focused_node?;

    let frame_is_physical = (mon_scale - 1.0).abs() > 0.05
        && frame_path
            .as_ref()
            .and_then(|fp| {
                a11y.call_method(
                    Some(app_bus.as_str()),
                    fp.as_str(),
                    Some("org.a11y.atspi.Component"),
                    "GetExtents",
                    &(1u32,), // COORD_TYPE_WINDOW = 1
                )
                .ok()
            })
            .and_then(|msg| msg.body().deserialize::<(i32, i32, i32, i32)>().ok())
            .is_some_and(|(_, _, fw, fh)| {
                is_frame_in_physical_pixels(fw, fh, win_size, mon_scale)
            });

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
            ) && let Ok((x, y, w, h)) = ext_msg.body().deserialize::<(i32, i32, i32, i32)>()
                && (x > 0 || y > 0)
                && h > 0
            {
                let caret_x = if try_off < offset { x + w.max(0) } else { x };
                return Some(normalize_window_coords(
                    caret_x,
                    y,
                    h,
                    win_at,
                    win_size,
                    mon_scale,
                    frame_is_physical,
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
            x,
            y,
            h,
            win_at,
            win_size,
            mon_scale,
            frame_is_physical,
        ));
    }

    None
}

fn is_frame_in_physical_pixels(fw: i32, fh: i32, win_size: [i32; 2], mon_scale: f32) -> bool {
    if fw <= 0 || fh <= 0 || win_size[0] <= 0 || win_size[1] <= 0 {
        return false;
    }
    let scale = if mon_scale > 0.0 { mon_scale } else { 1.0 };
    if (scale - 1.0).abs() <= 0.05 {
        return false;
    }
    let phys_err = (fw as f32 - win_size[0] as f32 * scale).abs()
        + (fh as f32 - win_size[1] as f32 * scale).abs();
    let log_err =
        (fw as f32 - win_size[0] as f32).abs() + (fh as f32 - win_size[1] as f32).abs();
    phys_err < log_err
}

fn normalize_window_coords(
    x: i32,
    y: i32,
    h: i32,
    win_at: [i32; 2],
    win_size: [i32; 2],
    mon_scale: f32,
    frame_is_physical: bool,
) -> (f32, f32, f32) {
    let scale = if mon_scale > 0.0 { mon_scale } else { 1.0 };
    // Some toolkits (GTK4/Chromium/AccessKit on Wayland) report physical pixels (both >1x and <1x scales).
    let is_physical = (scale - 1.0).abs() > 0.05
        && (frame_is_physical
            || (scale > 1.05
                && (x as f32 > win_size[0] as f32 * 1.05
                    || y as f32 > win_size[1] as f32 * 1.05)));
    let (lx, ly, lh) = if is_physical {
        (x as f32 / scale, y as f32 / scale, h as f32 / scale)
    } else {
        (x as f32, y as f32, h as f32)
    };
    (win_at[0] as f32 + lx, win_at[1] as f32 + ly, lh)
}

fn is_rex_window_class(class: &str) -> bool {
    let lower = class.trim().to_ascii_lowercase();
    lower == "dev.shuv.rex-rune" || lower == "rex-rune" || lower.ends_with(".rex-rune")
}

#[derive(Debug, Deserialize)]
struct RexSessionList {
    #[serde(default)]
    sessions: Vec<RexSessionSummary>,
}

#[derive(Debug, Deserialize)]
struct RexSessionSummary {
    session_id: String,
    #[serde(default)]
    label: String,
}

#[derive(Debug, Deserialize)]
struct RexSessionInspect {
    #[serde(default)]
    active_window_id: String,
    #[serde(default)]
    windows: Vec<RexWindowInspect>,
    #[serde(default)]
    clients: Vec<RexClientInspect>,
}

#[derive(Debug, Deserialize)]
struct RexClientInspect {
    client_id: String,
    #[serde(default)]
    principal: RexClientPrincipal,
}

#[derive(Debug, Default, Deserialize)]
struct RexClientPrincipal {
    #[serde(default)]
    pid: u32,
}

#[derive(Debug, Deserialize)]
struct RexWindowInspect {
    window_id: String,
    #[serde(default)]
    focused_block_id: String,
    #[serde(default)]
    layers: Vec<RexLayerInspect>,
}

#[derive(Debug, Deserialize)]
struct RexLayerInspect {
    layout: Option<RexLayoutNode>,
}

#[derive(Debug, Deserialize)]
struct RexLayoutNode {
    #[serde(default)]
    rect: [f32; 4],
    block_id: Option<String>,
    split: Option<Box<RexLayoutSplit>>,
}

#[derive(Debug, Deserialize)]
struct RexLayoutSplit {
    before: Option<RexLayoutNode>,
    after: Option<RexLayoutNode>,
}

#[derive(Debug, Deserialize)]
struct RexBlockSize {
    columns: u32,
    rows: u32,
    cell_width_px: f32,
    cell_height_px: f32,
    #[serde(default)]
    desired: Vec<RexDesiredSize>,
}

#[derive(Debug, Deserialize)]
struct RexDesiredSize {
    client_id: String,
    columns: u32,
    rows: u32,
}

#[derive(Debug, Deserialize)]
struct RexBlockFormat {
    #[serde(default)]
    content: String,
}

fn find_rex_block_rect(node: &RexLayoutNode, block_id: &str) -> Option<[f32; 4]> {
    if node.block_id.as_deref() == Some(block_id) {
        return Some(node.rect);
    }
    if let Some(split) = &node.split {
        if let Some(before) = &split.before
            && let Some(rect) = find_rex_block_rect(before, block_id)
        {
            return Some(rect);
        }
        if let Some(after) = &split.after
            && let Some(rect) = find_rex_block_rect(after, block_id)
        {
            return Some(rect);
        }
    }
    None
}

fn match_rex_session_id<'a>(sessions: &'a [RexSessionSummary], title: &str) -> Option<&'a str> {
    if sessions.is_empty() {
        return None;
    }
    // Rex window titles follow "<pane/tab> - <session_label> · <host>".
    let best = sessions
        .iter()
        .filter(|s| !s.label.is_empty())
        .filter(|s| {
            let mid = format!(" - {} · ", s.label);
            let tail = format!(" - {}", s.label);
            title.contains(&mid) || title.ends_with(&tail)
        })
        .max_by_key(|s| s.label.len());
    if let Some(found) = best {
        return Some(found.session_id.as_str());
    }
    if sessions.len() == 1 {
        return Some(sessions[0].session_id.as_str());
    }
    None
}

/// Parse the final CSI CUP cursor position (`ESC [ <row> ; <col> H`, 1-based) from Rex VT output.
fn parse_vt_cursor_position(vt: &str) -> Option<(u32, u32)> {
    let bytes = vt.as_bytes();
    let mut last: Option<(u32, u32)> = None;
    let mut i = 0;
    while i + 3 < bytes.len() {
        if bytes[i] == 0x1b && bytes[i + 1] == b'[' {
            let start = i + 2;
            let mut j = start;
            while j < bytes.len() && (bytes[j].is_ascii_digit() || bytes[j] == b';') {
                j += 1;
            }
            if j < bytes.len()
                && (bytes[j] == b'H' || bytes[j] == b'f')
                && let Ok(params) = std::str::from_utf8(&bytes[start..j])
            {
                let mut parts = params.split(';');
                let row = parts
                    .next()
                    .and_then(|s| if s.is_empty() { Some(1) } else { s.parse::<u32>().ok() });
                let col = parts
                    .next()
                    .and_then(|s| if s.is_empty() { Some(1) } else { s.parse::<u32>().ok() })
                    .or(Some(1));
                if let (Some(r), Some(c)) = (row, col)
                    && r >= 1
                    && c >= 1
                {
                    last = Some((r, c));
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    last
}

fn compute_rex_cursor_screen_pos(
    win_at: [i32; 2],
    win_size: [i32; 2],
    mon_scale: f32,
    pane_rect: [f32; 4],
    size: &RexBlockSize,
    local_client_id: Option<&str>,
    row_1based: u32,
    col_1based: u32,
) -> Option<(f32, f32, f32)> {
    let [rx, ry, rw, rh] = pane_rect;
    if rw <= 0.0 || rh <= 0.0 || size.columns == 0 || size.rows == 0 {
        return None;
    }
    let scale = if mon_scale > 0.0 { mon_scale } else { 1.0 };
    let mut cell_w = size.cell_width_px;
    let mut cell_h = size.cell_height_px;
    if cell_w <= 0.0 || cell_h <= 0.0 {
        return None;
    }

    // Prefer the local Rex desktop client's desired grid size when multiple clients share a session.
    let (local_cols, local_rows) = local_client_id
        .and_then(|cid| size.desired.iter().find(|d| d.client_id == cid))
        .filter(|d| d.columns > 0 && d.rows > 0)
        .map(|d| (d.columns, d.rows))
        .unwrap_or((size.columns, size.rows));

    let win_w = win_size[0] as f32;
    let win_h = win_size[1] as f32;
    // Normalize if cell sizes are reported in physical pixels larger than logical window bounds.
    if scale > 1.05
        && ((local_cols as f32 * cell_w / rw) > win_w * 1.05
            || (local_rows as f32 * cell_h / rh) > win_h * 1.05)
    {
        cell_w /= scale;
        cell_h /= scale;
    }

    let pane_grid_w = local_cols as f32 * cell_w;
    let pane_grid_h = local_rows as f32 * cell_h;
    let canvas_w = (pane_grid_w / rw).min(win_w);
    let canvas_h = (pane_grid_h / rh).min(win_h);
    // Rex places its session sidebar on the left and tab bar on top, with small outer pane padding.
    let canvas_left = (win_w - canvas_w - 8.0).max(0.0);
    let canvas_top = (win_h - canvas_h - 8.0).max(0.0);

    let pane_left = canvas_left + rx * canvas_w;
    let pane_top = canvas_top + ry * canvas_h;
    let col0 = col_1based
        .saturating_sub(1)
        .min(local_cols.saturating_sub(1)) as f32;
    let row0 = if local_rows == size.rows || size.rows <= 1 {
        row_1based
            .saturating_sub(1)
            .min(local_rows.saturating_sub(1)) as f32
    } else {
        // Map cursor row proportionally into the local client's viewport when another client owns PTY size.
        let src_row = row_1based.saturating_sub(1).min(size.rows - 1) as f32;
        (src_row * (local_rows.saturating_sub(1) as f32) / ((size.rows - 1) as f32)).round()
    };

    let cx = win_at[0] as f32 + pane_left + col0 * cell_w;
    let cy = win_at[1] as f32 + pane_top + row0 * cell_h;
    Some((cx, cy, cell_h))
}

fn run_rex_command(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("rex")
        .env_remove("REX_BLOCK")
        .args(args)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn query_rex_caret_with_timeout(
    win_title: &str,
    win_pid: u32,
    win_at: [i32; 2],
    win_size: [i32; 2],
    mon_scale: f32,
    timeout: Duration,
) -> Option<(f32, f32, f32)> {
    let title = win_title.to_string();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let res = query_rex_caret(&title, win_pid, win_at, win_size, mon_scale);
        let _ = tx.send(res);
    });
    rx.recv_timeout(timeout).ok().flatten()
}

fn query_rex_caret(
    win_title: &str,
    win_pid: u32,
    win_at: [i32; 2],
    win_size: [i32; 2],
    mon_scale: f32,
) -> Option<(f32, f32, f32)> {
    let ls_raw = run_rex_command(&["ls", "--json"])?;
    let list: RexSessionList = serde_json::from_str(&ls_raw).ok()?;
    let session_id = match_rex_session_id(&list.sessions, win_title)?;

    let inspect_raw = run_rex_command(&["session", "inspect", session_id, "--json"])?;
    let inspect: RexSessionInspect = serde_json::from_str(&inspect_raw).ok()?;
    let local_client_id = inspect
        .clients
        .iter()
        .find(|c| win_pid > 0 && c.principal.pid == win_pid)
        .map(|c| c.client_id.clone());
    let active_win = inspect
        .windows
        .iter()
        .find(|w| w.window_id == inspect.active_window_id)
        .or_else(|| inspect.windows.first())?;
    let block_id = active_win.focused_block_id.clone();
    if block_id.is_empty() {
        return None;
    }

    let pane_rect = active_win
        .layers
        .iter()
        .find_map(|layer| layer.layout.as_ref().and_then(|n| find_rex_block_rect(n, &block_id)))
        .unwrap_or([0.0, 0.0, 1.0, 1.0]);

    let session_for_size = session_id.to_string();
    let block_for_size = block_id.clone();
    let size_handle = thread::spawn(move || {
        let raw = run_rex_command(&[
            "block",
            "call",
            "-s",
            &session_for_size,
            "-b",
            &block_for_size,
            "size",
            "{}",
        ])?;
        serde_json::from_str::<RexBlockSize>(&raw).ok()
    });
    let fmt_raw = run_rex_command(&[
        "block",
        "call",
        "-s",
        session_id,
        "-b",
        &block_id,
        "format",
        r#"{"format":"vt","extra_cursor":true}"#,
    ])?;
    let fmt: RexBlockFormat = serde_json::from_str(&fmt_raw).ok()?;
    let (row, col) = parse_vt_cursor_position(&fmt.content)?;
    let size = size_handle.join().ok().flatten()?;

    compute_rex_cursor_screen_pos(
        win_at,
        win_size,
        mon_scale,
        pane_rect,
        &size,
        local_client_id.as_deref(),
        row,
        col,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kopipe_core::{PopupAnchorCorner, PopupLayoutDirection};

    #[test]
    fn center_mode_returns_none() {
        assert_eq!(resolve_popup_position("center", 1060.0, 680.0), None);
    }

    #[test]
    fn anchor_places_all_four_corners_near_caret() {
        // Top-left: cleanly below caret, left edge at cursor.
        let tl = compute_clamped_anchor(400.0, 200.0, 22.0, 800.0, 500.0, 1920.0, 1200.0);
        assert_eq!(tl.left, 400.0);
        assert_eq!(tl.top, 232.0);
        assert_eq!(tl.corner, PopupAnchorCorner::TopLeft);
        assert_eq!(tl.layout_direction(), PopupLayoutDirection::TopToBottom);

        // Top-right: cleanly below caret, right edge at cursor.
        let tr = compute_clamped_anchor(1850.0, 200.0, 20.0, 1060.0, 680.0, 1920.0, 1200.0);
        assert_eq!(tr.left, 1850.0 - 1060.0);
        assert_eq!(tr.top, 230.0);
        assert_eq!(tr.corner, PopupAnchorCorner::TopRight);
        assert_eq!(tr.layout_direction(), PopupLayoutDirection::TopToBottom);

        // Bottom-left: cleanly above caret, bottom-to-top layout.
        let bl = compute_clamped_anchor(400.0, 1050.0, 22.0, 800.0, 500.0, 1920.0, 1200.0);
        assert_eq!(bl.left, 400.0);
        assert_eq!(bl.top, 1050.0 - 500.0 - 10.0);
        assert_eq!(bl.corner, PopupAnchorCorner::BottomLeft);
        assert_eq!(bl.layout_direction(), PopupLayoutDirection::BottomToTop);

        // Bottom-right: cleanly above and left of caret, bottom-to-top layout.
        let br = compute_clamped_anchor(1850.0, 1050.0, 22.0, 800.0, 500.0, 1920.0, 1200.0);
        assert_eq!(br.left, 1850.0 - 800.0);
        assert_eq!(br.top, 1050.0 - 500.0 - 10.0);
        assert_eq!(br.corner, PopupAnchorCorner::BottomRight);
        assert_eq!(br.layout_direction(), PopupLayoutDirection::BottomToTop);
    }

    #[test]
    fn normalizes_hidpi_and_fractional_scale_physical_coords_using_frame_hint() {
        // 2.0x HiDPI top-left
        assert!(is_frame_in_physical_pixels(2400, 1600, [1200, 800], 2.0));
        let (x, y, h) = normalize_window_coords(400, 300, 36, [100, 50], [1200, 800], 2.0, true);
        assert_eq!((x, y, h), (300.0, 200.0, 18.0));

        // 0.8x fractional scale (physical smaller than logical)
        assert!(is_frame_in_physical_pixels(945, 1037, [1181, 1296], 0.8));
        let (x2, y2, h2) =
            normalize_window_coords(195, 48, 16, [6232, 42], [1181, 1296], 0.8, true);
        assert!((x2 - (6232.0 + 195.0 / 0.8)).abs() < 0.01);
        assert!((y2 - (42.0 + 48.0 / 0.8)).abs() < 0.01);
        assert!((h2 - 20.0).abs() < 0.01);
    }

    #[test]
    fn parses_rex_vt_cursor_and_computes_split_pane_positions() {
        assert_eq!(
            parse_vt_cursor_position("hello\x1b[1;1Hprompt\x1b[56;3H"),
            Some((56, 3))
        );
        assert_eq!(
            parse_vt_cursor_position("kopipe main ❯ \x1b[58;17H"),
            Some((58, 17))
        );

        let sessions = vec![
            RexSessionSummary {
                session_id: "s1".to_string(),
                label: "second-brain".to_string(),
            },
            RexSessionSummary {
                session_id: "s2".to_string(),
                label: "kopipe".to_string(),
            },
        ];
        assert_eq!(
            match_rex_session_id(&sessions, "kairi@omarchy:~/kopipe - kopipe · omarchy"),
            Some("s2")
        );

        let size = RexBlockSize {
            columns: 201,
            rows: 97,
            cell_width_px: 9.0,
            cell_height_px: 21.0,
            desired: vec![RexDesiredSize {
                client_id: "client:local".to_string(),
                columns: 51,
                rows: 58,
            }],
        };
        let (p1x, p1y, p1h) = compute_rex_cursor_screen_pos(
            [6232, 42],
            [1181, 1296],
            0.8,
            [0.0, 0.0, 0.5, 1.0],
            &size,
            Some("client:local"),
            95,
            3,
        )
        .expect("pane 1 cursor");
        let (p2x, p2y, _p2h) = compute_rex_cursor_screen_pos(
            [6232, 42],
            [1181, 1296],
            0.8,
            [0.5, 0.0, 0.5, 1.0],
            &size,
            Some("client:local"),
            97,
            17,
        )
        .expect("pane 2 cursor");
        assert_eq!(p1h, 21.0);
        assert!(p2x > p1x + 450.0, "pane 2 ({p2x}) must sit right of pane 1 ({p1x})");
        assert!(p2y > p1y, "row 97 ({p2y}) must sit below row 95 ({p1y})");
    }

    #[test]
    fn hypr_monitor_work_area_subtracts_reserved_bar_zones() {
        let monitor: HyprMonitor = serde_json::from_str(
            r#"{
                "id": 0,
                "x": 0,
                "y": 0,
                "width": 3840,
                "height": 2160,
                "scale": 2.0,
                "transform": 0,
                "focused": true,
                "reserved": [0, 32, 0, 48]
            }"#,
        )
        .expect("parse monitor");

        let area = monitor.work_area();
        assert_eq!(
            area,
            WorkAreaRect {
                left: 0.0,
                top: 32.0,
                right: 1920.0,
                bottom: 1032.0,
            }
        );

        let clamped_top = compute_popup_placement(100.0, 10.0, 16.0, 800.0, 500.0, area);
        assert_eq!(clamped_top.top, 32.0 + 8.0);
        assert_eq!(clamped_top.corner, PopupAnchorCorner::TopLeft);
    }
}

use crate::model::{ClipboardPayload, ColorValue, PasteStrategy, WindowContext};
use anyhow::Result;

pub trait ClipboardBackend: Send + Sync {
    fn set_content(&self, payload: &ClipboardPayload) -> Result<()>;
}

pub trait WindowContextBackend: Send + Sync {
    fn active_window(&self) -> Result<Option<WindowContext>>;
}

pub trait PasteBackend: Send + Sync {
    fn paste_into(&self, target: Option<&WindowContext>, strategy: PasteStrategy) -> Result<()>;
}

pub trait ColorPickerBackend: Send + Sync {
    fn pick_color(&self) -> Result<Option<ColorValue>>;
}

/// Which corner of the popup window anchors closest to the user's active caret/cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PopupAnchorCorner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl PopupAnchorCorner {
    pub fn is_bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::BottomRight)
    }

    pub fn is_right(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }
}

/// Vertical layout direction for the popup UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PopupLayoutDirection {
    #[default]
    TopToBottom,
    BottomToTop,
}

impl PopupLayoutDirection {
    pub fn from_corner(corner: PopupAnchorCorner) -> Self {
        if corner.is_bottom() {
            Self::BottomToTop
        } else {
            Self::TopToBottom
        }
    }

    pub fn is_reversed(self) -> bool {
        matches!(self, Self::BottomToTop)
    }
}

/// Usable monitor work area in logical pixels (excluding bars, docks, and taskbars).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorkAreaRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Resolved popup window top-left position, fitted size, and corner attached near the cursor/caret.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupPlacement {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub corner: PopupAnchorCorner,
}

impl PopupPlacement {
    pub fn layout_direction(self) -> PopupLayoutDirection {
        PopupLayoutDirection::from_corner(self.corner)
    }
}

/// Compute a clamped, non-overlapping popup placement near `(anchor_x, anchor_y)` inside `area`.
///
/// Chooses the corner and (when vertical space is tight near the middle of the monitor) adapts
/// popup height down to `MIN_ADAPTIVE_H` so the popup stays tightly attached without covering
/// the active text line `[anchor_y, anchor_y + caret_height]`:
/// - Horizontally prefers left-edge alignment (`anchor_x`), flipping to right-edge alignment
///   (`anchor_x - win_w`) when it overflows the right edge.
/// - Vertically prefers opening below the caret (`anchor_y + caret_height + GAP_Y`), flipping
///   above (`anchor_y - placed_h - GAP_Y`) when it overflows the bottom edge so the UI reverses
///   bottom-to-top with the search bar and newest items closest to the cursor.
/// - On ultra-short screens where neither vertical side fits `MIN_ADAPTIVE_H`, shifts horizontally
///   beside the cursor so the caret remains uncovered.
pub fn compute_popup_placement(
    anchor_x: f32,
    anchor_y: f32,
    caret_height: f32,
    win_w: f32,
    win_h: f32,
    area: WorkAreaRect,
) -> PopupPlacement {
    const EDGE_PAD: f32 = 8.0;
    const GAP_Y: f32 = 10.0;
    const GAP_X: f32 = 12.0;
    const MIN_ADAPTIVE_H: f32 = 380.0;

    let caret_h = caret_height.max(0.0);
    let usable_w = (area.right - area.left - EDGE_PAD * 2.0).max(1.0);
    let usable_h = (area.bottom - area.top - EDGE_PAD * 2.0).max(1.0);
    let placed_w = win_w.min(usable_w);

    let min_top = area.top + EDGE_PAD;
    let below_start = anchor_y + caret_h + GAP_Y;
    let above_end = anchor_y - GAP_Y;
    let avail_below = (area.bottom - EDGE_PAD) - below_start;
    let avail_above = above_end - min_top;
    let min_adaptive_h = MIN_ADAPTIVE_H.min(win_h).min(usable_h);

    let (is_bottom, placed_h, top, side_avoid) = if avail_below >= win_h {
        let max_top = (area.bottom - win_h - EDGE_PAD).max(min_top);
        (false, win_h, below_start.clamp(min_top, max_top), false)
    } else if avail_above >= win_h {
        let max_top = (area.bottom - win_h - EDGE_PAD).max(min_top);
        (
            true,
            win_h,
            (above_end - win_h).clamp(min_top, max_top),
            false,
        )
    } else if avail_below.max(avail_above) >= min_adaptive_h {
        if avail_above > avail_below {
            let h = avail_above.min(win_h).floor().max(min_adaptive_h);
            let max_top = (area.bottom - h - EDGE_PAD).max(min_top);
            (true, h, (above_end - h).clamp(min_top, max_top), false)
        } else {
            let h = avail_below.min(win_h).floor().max(min_adaptive_h);
            let max_top = (area.bottom - h - EDGE_PAD).max(min_top);
            (false, h, below_start.clamp(min_top, max_top), false)
        }
    } else {
        let h = win_h.min(usable_h);
        let max_top = (area.bottom - h - EDGE_PAD).max(min_top);
        let is_bottom = avail_above > avail_below;
        let desired_top = if is_bottom {
            above_end - h
        } else {
            below_start
        };
        (is_bottom, h, desired_top.clamp(min_top, max_top), true)
    };

    let min_left = area.left + EDGE_PAD;
    let max_left = (area.right - placed_w - EDGE_PAD).max(min_left);
    let left_aligned = if side_avoid {
        anchor_x + GAP_X
    } else {
        anchor_x
    };
    let right_aligned = if side_avoid {
        anchor_x - placed_w - GAP_X
    } else {
        anchor_x - placed_w
    };
    let (is_right, left) = if left_aligned + placed_w + EDGE_PAD <= area.right {
        (false, left_aligned.clamp(min_left, max_left))
    } else if right_aligned >= min_left {
        (true, right_aligned.clamp(min_left, max_left))
    } else {
        let space_left = anchor_x - area.left;
        let space_right = area.right - anchor_x;
        if space_left > space_right {
            (true, right_aligned.clamp(min_left, max_left))
        } else {
            (false, left_aligned.clamp(min_left, max_left))
        }
    };

    let corner = match (is_right, is_bottom) {
        (false, false) => PopupAnchorCorner::TopLeft,
        (true, false) => PopupAnchorCorner::TopRight,
        (false, true) => PopupAnchorCorner::BottomLeft,
        (true, true) => PopupAnchorCorner::BottomRight,
    };

    PopupPlacement {
        left,
        top,
        width: placed_w,
        height: placed_h,
        corner,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD_WORK_AREA: WorkAreaRect = WorkAreaRect {
        left: 0.0,
        top: 0.0,
        right: 1920.0,
        bottom: 1080.0,
    };

    #[test]
    fn places_all_four_anchor_corners_near_cursor() {
        let win_w = 800.0;
        let win_h = 500.0;

        // Top-left cursor: top-left corner sits cleanly below caret without overlapping it.
        let tl = compute_popup_placement(200.0, 150.0, 22.0, win_w, win_h, HD_WORK_AREA);
        assert_eq!(tl.corner, PopupAnchorCorner::TopLeft);
        assert_eq!(tl.layout_direction(), PopupLayoutDirection::TopToBottom);
        assert!(!tl.corner.is_right());
        assert!(!tl.corner.is_bottom());
        assert!(!tl.layout_direction().is_reversed());
        assert_eq!(tl.left, 200.0);
        assert_eq!(tl.top, 182.0);
        assert_eq!((tl.width, tl.height), (win_w, win_h));

        // Top-right cursor: top-right corner attaches to cursor X, top-to-bottom layout.
        let tr = compute_popup_placement(1700.0, 150.0, 22.0, win_w, win_h, HD_WORK_AREA);
        assert_eq!(tr.corner, PopupAnchorCorner::TopRight);
        assert_eq!(tr.layout_direction(), PopupLayoutDirection::TopToBottom);
        assert!(tr.corner.is_right());
        assert!(!tr.corner.is_bottom());
        assert_eq!(tr.left, 1700.0 - win_w);
        assert_eq!(tr.top, 182.0);
        assert_eq!((tr.width, tr.height), (win_w, win_h));

        // Bottom-left cursor: bottom-left corner sits cleanly above caret, bottom-to-top layout.
        let bl = compute_popup_placement(200.0, 920.0, 22.0, win_w, win_h, HD_WORK_AREA);
        assert_eq!(bl.corner, PopupAnchorCorner::BottomLeft);
        assert_eq!(bl.layout_direction(), PopupLayoutDirection::BottomToTop);
        assert!(!bl.corner.is_right());
        assert!(bl.corner.is_bottom());
        assert!(bl.layout_direction().is_reversed());
        assert_eq!(bl.left, 200.0);
        assert_eq!(bl.top, 920.0 - win_h - 10.0);
        assert_eq!((bl.width, bl.height), (win_w, win_h));

        // Bottom-right cursor: bottom-right corner attaches cleanly above cursor, bottom-to-top layout.
        let br = compute_popup_placement(1700.0, 920.0, 22.0, win_w, win_h, HD_WORK_AREA);
        assert_eq!(br.corner, PopupAnchorCorner::BottomRight);
        assert_eq!(br.layout_direction(), PopupLayoutDirection::BottomToTop);
        assert!(br.corner.is_right());
        assert!(br.corner.is_bottom());
        assert_eq!(br.left, 1700.0 - win_w);
        assert_eq!(br.top, 920.0 - win_h - 10.0);
        assert_eq!((br.width, br.height), (win_w, win_h));
    }

    #[test]
    fn adapts_height_in_middle_of_screen_so_caret_line_is_never_overlapped() {
        // On a 2400x1350 monitor (work_area top=30), a 680px popup at y=680 cannot fit full height
        // above or below without overlapping y=680. Adaptive height shrinks slightly so the caret
        // line [670, 690] stays completely unobstructed.
        let area = WorkAreaRect {
            left: 0.0,
            top: 30.0,
            right: 2400.0,
            bottom: 1350.0,
        };
        let p = compute_popup_placement(1680.0, 670.0, 20.0, 1060.0, 680.0, area);
        assert_eq!(p.corner, PopupAnchorCorner::TopRight);
        assert_eq!(p.left + p.width, 1680.0);
        assert!(
            p.top >= 670.0 + 20.0 + 10.0,
            "popup top {} must sit below caret line",
            p.top
        );
        assert!(
            p.top + p.height <= area.bottom - 8.0,
            "popup bottom {} must stay inside work area",
            p.top + p.height
        );

        // Slightly lower (y=720) has more room above than below -> flips BottomRight with zero overlap.
        let p_above = compute_popup_placement(1680.0, 720.0, 20.0, 1060.0, 680.0, area);
        assert_eq!(p_above.corner, PopupAnchorCorner::BottomRight);
        assert_eq!(p_above.layout_direction(), PopupLayoutDirection::BottomToTop);
        assert!(
            p_above.top + p_above.height <= 720.0 - 10.0,
            "popup bottom {} must sit above caret line",
            p_above.top + p_above.height
        );
        assert!(p_above.top >= area.top + 8.0);
    }

    #[test]
    fn breaks_ties_by_larger_available_side_on_narrow_or_mid_screen() {
        let narrow = WorkAreaRect {
            left: 0.0,
            top: 0.0,
            right: 1024.0,
            bottom: 768.0,
        };
        // Window (800x500) cannot fit purely left or right of x=560; vertically avail_above=432 >= 380,
        // so it adapts height to 432px above the caret instead of overlapping y=450.
        let p_more_left_and_above = compute_popup_placement(560.0, 450.0, 20.0, 800.0, 500.0, narrow);
        assert_eq!(p_more_left_and_above.corner, PopupAnchorCorner::BottomRight);
        assert_eq!(p_more_left_and_above.left, 8.0);
        assert_eq!(p_more_left_and_above.top, 8.0);
        assert_eq!(p_more_left_and_above.height, 432.0);
        assert!(p_more_left_and_above.top + p_more_left_and_above.height <= 450.0 - 10.0);

        // space_left (400) < space_right (624), avail_below=430 >= 380 -> adapts height below caret.
        let p_more_right_and_below = compute_popup_placement(400.0, 300.0, 20.0, 800.0, 500.0, narrow);
        assert_eq!(p_more_right_and_below.corner, PopupAnchorCorner::TopLeft);
        assert_eq!(p_more_right_and_below.left, 1024.0 - 800.0 - 8.0);
        assert_eq!(p_more_right_and_below.top, 330.0);
        assert_eq!(p_more_right_and_below.height, 430.0);
    }

    #[test]
    fn respects_non_zero_work_area_offsets_for_bars_and_docks() {
        let area = WorkAreaRect {
            left: 64.0,
            top: 36.0,
            right: 1920.0,
            bottom: 1032.0,
        };

        // Cursor inside left dock / near top bar clamps cleanly inside work area margins.
        let tl = compute_popup_placement(40.0, 20.0, 18.0, 800.0, 500.0, area);
        assert_eq!(tl.corner, PopupAnchorCorner::TopLeft);
        assert_eq!(tl.left, 64.0 + 8.0);
        assert_eq!(tl.top, 20.0 + 18.0 + 10.0);

        // Cursor near bottom taskbar flips cleanly above cursor and clamps inside right edge.
        let br = compute_popup_placement(1918.0, 1020.0, 20.0, 800.0, 500.0, area);
        assert_eq!(br.corner, PopupAnchorCorner::BottomRight);
        assert_eq!(br.left, 1920.0 - 800.0 - 8.0);
        assert_eq!(br.top, 1020.0 - 500.0 - 10.0);
    }
}

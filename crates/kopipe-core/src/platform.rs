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
/// `Center` is a popup that follows neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PopupAnchorCorner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Center,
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
    pub work_area: WorkAreaRect,
}

impl PopupPlacement {
    pub fn fit_resize(self, width: f32, height: f32) -> (f32, f32) {
        (
            width.min((self.work_area.right - self.left - EDGE_PAD).max(1.)),
            height.min((self.work_area.bottom - self.top - EDGE_PAD).max(1.)),
        )
    }

    pub fn layout_direction(self) -> PopupLayoutDirection {
        PopupLayoutDirection::from_corner(self.corner)
    }

    /// The same popup at another size. The corner beside the caret stays where it is
    /// as long as the popup fits in the work area.
    pub fn resized(self, width: f32, height: f32) -> Self {
        let area = self.work_area;
        let centered = area.centered_popup(width, height);
        if self.corner == PopupAnchorCorner::Center {
            return centered;
        }
        let PopupPlacement { width, height, .. } = centered;
        let left = if self.corner.is_right() { self.left + self.width - width } else { self.left };
        let top = if self.corner.is_bottom() { self.top + self.height - height } else { self.top };
        Self {
            left: left.min(area.right - EDGE_PAD - width).max(area.left + EDGE_PAD),
            top: top.min(area.bottom - EDGE_PAD - height).max(area.top + EDGE_PAD),
            width,
            height,
            ..self
        }
    }
}

const EDGE_PAD: f32 = 8.0;

impl WorkAreaRect {
    pub fn centered_popup(self, width: f32, height: f32) -> PopupPlacement {
        let width = width.min((self.right - self.left - 2. * EDGE_PAD).max(1.));
        let height = height.min((self.bottom - self.top - 2. * EDGE_PAD).max(1.));
        PopupPlacement {
            left: (self.left + self.right - width) / 2.,
            top: (self.top + self.bottom - height) / 2.,
            width,
            height,
            corner: PopupAnchorCorner::Center,
            work_area: self,
        }
    }
}

/// Follow the caret only when one of its four corners leaves room for the entire popup.
pub fn compute_popup_placement(
    anchor_x: f32,
    anchor_y: f32,
    caret_height: f32,
    width: f32,
    height: f32,
    area: WorkAreaRect,
) -> PopupPlacement {
    const GAP: f32 = 10.;
    let min_left = area.left + EDGE_PAD;
    let min_top = area.top + EDGE_PAD;
    let max_left = area.right - EDGE_PAD - width;
    let max_top = area.bottom - EDGE_PAD - height;
    let centered = || area.centered_popup(width, height);
    if min_left > max_left || min_top > max_top {
        return centered();
    }

    let (left, right_edge) = if anchor_x <= max_left {
        (anchor_x.max(min_left), false)
    } else if anchor_x - width >= min_left {
        ((anchor_x - width).min(max_left), true)
    } else {
        return centered();
    };
    let below = anchor_y + caret_height.max(0.) + GAP;
    let above = anchor_y - GAP - height;
    let (top, bottom_edge) = if below <= max_top {
        (below.max(min_top), false)
    } else if above >= min_top {
        (above.min(max_top), true)
    } else {
        return centered();
    };

    let corner = match (right_edge, bottom_edge) {
        (false, false) => PopupAnchorCorner::TopLeft,
        (true, false) => PopupAnchorCorner::TopRight,
        (false, true) => PopupAnchorCorner::BottomLeft,
        (true, true) => PopupAnchorCorner::BottomRight,
    };
    PopupPlacement { left, top, width, height, corner, work_area: area }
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
    fn centers_in_the_work_area_if_any_edge_would_be_clipped() {
        let area = WorkAreaRect {
            left: 64.0,
            top: 36.0,
            right: 1088.0,
            bottom: 804.0,
        };
        for (x, y) in [(560., 110.), (95., 450.), (560., 450.), (600., 760.)] {
            let p = compute_popup_placement(x, y, 20., 800., 500., area);
            assert_eq!((p.width, p.height), (800., 500.));
            assert_eq!((p.left, p.top), (176., 170.), "anchor {x}, {y}");
            assert_eq!(p.layout_direction(), PopupLayoutDirection::TopToBottom);
        }
    }

    #[test]
    fn fits_oversize_popups_on_small_or_fractional_secondary_displays() {
        let area = WorkAreaRect {
            left: -1170.5,
            top: -315.25,
            right: -180.25,
            bottom: 319.75,
        };
        for x in [-1400., -1168., -500., -183., 0.] {
            for y in [-700., -315., 0., 315., 1200.] {
                let p = compute_popup_placement(x, y, 20., 1600., 1200., area);
                assert_eq!(p.layout_direction(), PopupLayoutDirection::TopToBottom);
                assert!(p.left >= area.left + 8. && p.left + p.width <= area.right - 8.);
                assert!(p.top >= area.top + 8. && p.top + p.height <= area.bottom - 8.);
            }
        }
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
        assert_eq!(br.fit_resize(1600., 1200.), (800., 514.));
        assert_eq!(br.fit_resize(640., 420.), (640., 420.));
    }

    #[test]
    fn a_popup_grows_away_from_the_caret_and_shrinks_back_to_it() {
        for (x, y) in [(200., 150.), (1700., 150.), (200., 920.), (1700., 920.)] {
            let small = compute_popup_placement(x, y, 20., 560., 480., HD_WORK_AREA);
            let large = small.resized(1060., 600.);
            assert_eq!((large.width, large.height), (1060., 600.));
            assert_eq!(large.corner, small.corner);
            if small.corner.is_right() {
                assert_eq!(large.left + large.width, x);
            } else {
                assert_eq!(large.left, x);
            }
            if small.corner.is_bottom() {
                assert_eq!(large.top + large.height, y - 10.);
            } else {
                assert_eq!(large.top, y + 30.);
            }
            assert_eq!(large.resized(560., 480.), small);
        }
        let centered = HD_WORK_AREA.centered_popup(560., 480.);
        assert_eq!(centered.resized(1060., 680.), HD_WORK_AREA.centered_popup(1060., 680.));
    }

    #[test]
    fn a_popup_without_room_to_grow_moves_instead_of_leaving_the_work_area() {
        let small = compute_popup_placement(1300., 500., 20., 560., 480., HD_WORK_AREA);
        assert_eq!((small.left, small.top), (1300., 530.));
        let large = small.resized(1060., 680.);
        assert_eq!((large.left, large.top), (1920. - 8. - 1060., 1080. - 8. - 680.));
        let huge = small.resized(4000., 3000.);
        assert_eq!((huge.left, huge.top, huge.width, huge.height), (8., 8., 1904., 1064.));
    }
}

use super::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

const SLIDE: Duration = Duration::from_millis(110);
const FADE: Duration = Duration::from_millis(110);
/// Maximum wait for an asynchronous compositor resize (Wayland/Hyprland/X11)
/// before revealing content anyway (e.g. tiling WM locking window size).
pub(super) const RESIZE_SETTLE_TIMEOUT: Duration = Duration::from_millis(120);
/// Tolerance in logical pixels for considering a compositor resize settled.
pub(super) const RESIZE_SETTLE_TOLERANCE: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PendingResize {
    pub(crate) target: (f32, f32),
    pub(crate) requested_at: Instant,
}

impl PendingResize {
    pub(crate) fn is_settled(self, viewport: (f32, f32)) -> bool {
        (viewport.0 - self.target.0).abs() <= RESIZE_SETTLE_TOLERANCE
            && (viewport.1 - self.target.1).abs() <= RESIZE_SETTLE_TOLERANCE
    }

    pub(crate) fn is_timed_out(self, now: Instant) -> bool {
        now.saturating_duration_since(self.requested_at) >= RESIZE_SETTLE_TIMEOUT
    }
}

/// 0 at the start and 1 once `length` has passed. Fast first, then settling.
fn progress(started: Instant, now: Instant, length: Duration) -> f32 {
    let left = 1. - now.saturating_duration_since(started).as_secs_f32() / length.as_secs_f32();
    1. - left.clamp(0., 1.).powi(3)
}

/// The selected row's shape. The list paints it behind the rows, so that it can slide.
#[derive(Clone, Copy)]
struct Bar {
    bounds: Bounds<Pixels>,
    borders: Edges<Pixels>,
    radius: Pixels,
}

/// Rows keep their places while this stays the same. Otherwise the bar jumps.
#[derive(Clone, PartialEq)]
pub(super) struct ListKey {
    pub category: CategoryTab,
    pub simple: bool,
    pub len: usize,
    pub query: String,
}

struct Shown {
    list: ListKey,
    idx: usize,
    bounds: Bounds<Pixels>,
    slide: Option<(Bounds<Pixels>, Instant)>,
}

#[derive(Default)]
pub(super) struct SelectionBar {
    /// Where the selected row is in this frame. None while it is scrolled out of sight.
    row: Cell<Option<Bar>>,
    shown: RefCell<Option<Shown>>,
}

impl SelectionBar {
    /// Goes inside the selected row and reports its place.
    pub(super) fn mark(self: &Rc<Self>, borders: Edges<Pixels>, radius: Rems) -> impl IntoElement + use<> {
        let bar = self.clone();
        canvas(
            move |inner, window, _| {
                bar.row.set(Some(Bar {
                    bounds: inner.extend(borders),
                    borders,
                    radius: radius.to_pixels(window.rem_size()),
                }));
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    /// Goes before the rows. Every row is laid out before anything is painted.
    pub(super) fn paint(self: &Rc<Self>, list: ListKey, idx: usize, fill: Rgba, border: Rgba) -> impl IntoElement + use<> {
        let (clear, bar) = (self.clone(), self.clone());
        canvas(
            move |_, _, _| clear.row.set(None),
            move |_, _, window, cx| {
                let Some(row) = bar.row.get() else {
                    bar.shown.take();
                    return;
                };
                let now = cx.background_executor().now();
                let bounds = bar.place(list, idx, row.bounds, now, cx.reduce_motion());
                if bounds != row.bounds {
                    window.request_animation_frame();
                }
                window.paint_quad(quad(bounds, row.radius, fill, row.borders, border, BorderStyle::Solid));
            },
        )
        .absolute()
        .inset_0()
    }

    fn place(&self, list: ListKey, idx: usize, row: Bounds<Pixels>, now: Instant, still: bool) -> Bounds<Pixels> {
        let mut shown = self.shown.borrow_mut();
        let slide = match shown.take() {
            Some(old) if !still && old.list == list => {
                if old.idx == idx { old.slide } else { Some((old.bounds, now)) }
            }
            _ => None,
        };
        let slide = slide.filter(|(_, started)| now.saturating_duration_since(*started) < SLIDE);
        let bounds = slide.map_or(row, |(from, started)| {
            let t = progress(started, now, SLIDE);
            let mix = |a: Pixels, b: Pixels| a + (b - a) * t;
            Bounds {
                origin: point(row.origin.x, mix(from.origin.y, row.origin.y)),
                size: size(row.size.width, mix(from.size.height, row.size.height)),
            }
        });
        *shown = Some(Shown { list, idx, bounds, slide });
        bounds
    }
}

pub(super) fn fade_opacity(started: Option<Instant>, window: &Window, cx: &App) -> f32 {
    let Some(started) = started.filter(|_| !cx.reduce_motion()) else { return 1. };
    let shown = progress(started, cx.background_executor().now(), FADE);
    if shown < 1. {
        window.request_animation_frame();
    }
    shown
}

impl KopipeWindow {
    /// Settles any pending compositor resize once the viewport arrives (or times out),
    /// starting the fade-in on the settled geometry rather than on a crushed interim frame.
    pub(super) fn settle_pending_resize(&mut self, window: &Window, cx: &App) -> bool {
        let Some(pending) = self.pending_resize else {
            return false;
        };
        let bounds = window.bounds().size;
        let current = (f32::from(bounds.width), f32::from(bounds.height));
        let now = cx.background_executor().now();
        if pending.is_settled(current) || pending.is_timed_out(now) {
            self.pending_resize = None;
            self.virtual_list.reset(0);
            self.scroll_list_to_selected();
            self.view_switched_at = (!cx.reduce_motion()).then_some(now);
            false
        } else {
            window.request_animation_frame();
            true
        }
    }

    /// How visible the contents are during and just after switching between views.
    pub(super) fn view_opacity(&self, window: &Window, cx: &App) -> f32 {
        if self.pending_resize.is_some() {
            return 0.0;
        }
        fade_opacity(self.view_switched_at, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_bar_slides_between_rows_and_jumps_when_the_list_changes() {
        let bar = SelectionBar::default();
        let row = |y: f32| Bounds::new(point(px(0.), px(y)), size(px(100.), px(20.)));
        let list = |query: &str| ListKey { category: CategoryTab::All, simple: true, len: 9, query: query.into() };
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let y = |bounds: Bounds<Pixels>| f32::from(bounds.origin.y);

        assert_eq!(y(bar.place(list(""), 0, row(0.), at(0), false)), 0., "no motion when the list opens");
        assert_eq!(y(bar.place(list(""), 1, row(20.), at(10), false)), 0.);
        let halfway = y(bar.place(list(""), 1, row(20.), at(60), false));
        assert!(halfway > 0. && halfway < 20., "{halfway}");
        let turned = y(bar.place(list(""), 2, row(40.), at(60), false));
        assert_eq!(turned, halfway, "a new press goes on from where the bar is");
        assert_eq!(y(bar.place(list(""), 2, row(40.), at(170), false)), 40.);
        assert_eq!(y(bar.place(list(""), 2, row(15.), at(180), false)), 15., "scrolling moves it with its row");
        assert_eq!(y(bar.place(list("a"), 0, row(0.), at(190), false)), 0., "another list");
        assert_eq!(y(bar.place(list("a"), 3, row(60.), at(200), true)), 60., "reduced motion");
    }

    #[test]
    fn pending_resize_settles_within_tolerance_or_after_timeout() {
        let start = Instant::now();
        let pending = PendingResize {
            target: (1060., 680.),
            requested_at: start,
        };
        assert!(!pending.is_settled((640., 512.)));
        assert!(pending.is_settled((1060., 680.)));
        assert!(pending.is_settled((1056., 684.)));
        assert!(!pending.is_timed_out(start + Duration::from_millis(50)));
        assert!(pending.is_timed_out(start + RESIZE_SETTLE_TIMEOUT));
    }
}

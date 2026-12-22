//! Window geometry: where the toolbar, pages and overlays go. Pure functions.
use crate::settings::Settings;
use winit::dpi::{LogicalPosition, LogicalSize};
use wry::Rect;

pub const TOOLBAR_HEIGHT: f64 = 70.0;
pub const BOOKMARKS_BAR_HEIGHT: f64 = 28.0;
pub const SIDEBAR_WIDTH: f64 = 240.0;
pub const SPLIT_DIVIDER_WIDTH: f64 = 10.0;
pub const SPLIT_MIN_PANE_WIDTH: f64 = 180.0;
pub const POPUP_TOOLBAR_HEIGHT: f64 = 54.0;
/// Space around a page with rounded corners.
pub const FRAME: f64 = 6.0;

/// The few settings that affect geometry, copied out so resizing never clones `Settings`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub vertical: bool,
    pub bottom: bool,
    /// Toolbar is hidden right now (minimal mode, not revealed).
    pub hidden: bool,
    pub scale: f64,
    pub bookmarks_bar: bool,
    /// Pages have rounded corners and some space around them.
    pub framed: bool,
}

/// Rounded page corners, unless they are turned off. Only macOS can cut the corners off a page.
pub fn has_frame(settings: &Settings) -> bool { cfg!(target_os = "macos") && settings.home.extra["chrome"]["frame"] != false }

/// Radius of the page corners, in step with everything else that is round.
pub fn frame_radius(settings: &Settings) -> f64 {
    if !has_frame(settings) { return 0.0; }
    if settings.home.ui_style == "sharp" { 4.0 } else { settings.home.extra["chrome"]["radius"].as_f64().unwrap_or(11.0).clamp(0.0, 22.0) }
}

pub fn toolbar_scale(settings: &Settings) -> f64 {
    let scale = settings.home.toolbar_scale;
    if (scale - 0.8).abs() < 0.001 { 0.8 } else if (scale - 1.2).abs() < 0.001 { 1.2 } else { 1.0 }
}

pub fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect { position: LogicalPosition::new(x, y).into(), size: LogicalSize::new(width.max(0.0), height.max(0.0)).into() }
}

/// (x, y, width, height) of a rectangle in logical points.
pub fn parts(r: &Rect) -> (f64, f64, f64, f64) {
    let p: LogicalPosition<f64> = r.position.to_logical(1.0);
    let s: LogicalSize<f64> = r.size.to_logical(1.0);
    (p.x, p.y, s.width, s.height)
}

impl Layout {
    pub fn new(settings: &Settings, revealed: bool) -> Self {
        Self {
            vertical: settings.home.tab_layout == "vertical",
            bottom: settings.home.chrome_bottom,
            hidden: settings.minimal_chrome && !revealed,
            scale: toolbar_scale(settings),
            bookmarks_bar: settings.bookmarks_bar,
            framed: has_frame(settings),
        }
    }

    pub fn toolbar_height(&self) -> f64 {
        if self.hidden { return 0.0; }
        (TOOLBAR_HEIGHT + if self.bookmarks_bar { BOOKMARKS_BAR_HEIGHT } else { 0.0 }) * self.scale
    }

    pub fn toolbar(&self, size: LogicalSize<f64>) -> Rect {
        if self.vertical { return rect(0.0, 0.0, if self.hidden { 0.0 } else { SIDEBAR_WIDTH.min(size.width) }, size.height); }
        let height = self.toolbar_height().min(size.height);
        rect(0.0, if self.bottom { size.height - height } else { 0.0 }, size.width, height)
    }

    /// Where pages go. The side at the toolbar needs no extra space.
    pub fn page(&self, size: LogicalSize<f64>) -> Rect {
        let (x, y, w, h) = parts(&self.beside_toolbar(size));
        if !self.framed || self.hidden { return rect(x, y, w, h); }
        let (top, bottom, left) = if self.vertical { (FRAME, FRAME, 0.0) } else if self.bottom { (FRAME, 0.0, FRAME) } else { (0.0, FRAME, FRAME) };
        rect(x + left, y + top, w - left - FRAME, h - top - bottom)
    }

    fn beside_toolbar(&self, size: LogicalSize<f64>) -> Rect {
        if self.vertical {
            let x = if self.hidden { 0.0 } else { SIDEBAR_WIDTH.min(size.width) };
            return rect(x, 0.0, size.width - x, size.height);
        }
        let height = self.toolbar_height();
        rect(0.0, if self.bottom { 0.0 } else { height }, size.width, size.height - height)
    }
}

pub fn clamp_split(ratio: f64, width: f64) -> f64 {
    if !width.is_finite() || width <= 0.0 || !ratio.is_finite() { return 0.5; }
    let minimum = (SPLIT_MIN_PANE_WIDTH / width).min(0.5);
    ratio.clamp(minimum, 1.0 - minimum)
}

/// Left pane, divider and right pane inside `page`.
pub fn split(page: &Rect, ratio: f64) -> (Rect, Rect, Rect) {
    let (x, y, w, h) = parts(page);
    let left = (w * clamp_split(ratio, w)).round();
    let half = SPLIT_DIVIDER_WIDTH / 2.0;
    (rect(x, y, left - half, h), rect(x + left - half, y, SPLIT_DIVIDER_WIDTH, h), rect(x + left + half, y, w - left - half, h))
}

pub fn popup_toolbar(size: LogicalSize<f64>) -> Rect { rect(0.0, 0.0, size.width, POPUP_TOOLBAR_HEIGHT.min(size.height)) }
pub fn popup_page(size: LogicalSize<f64>, framed: bool) -> Rect {
    let (top, gap) = (POPUP_TOOLBAR_HEIGHT.min(size.height), if framed { FRAME } else { 0.0 });
    rect(gap, top, size.width - 2.0 * gap, size.height - top - gap)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SIZE: LogicalSize<f64> = LogicalSize { width: 1000.0, height: 600.0 };
    fn layout() -> Layout { Layout { vertical: false, bottom: false, hidden: false, scale: 1.0, bookmarks_bar: false, framed: false } }

    #[test]
    fn toolbar_and_page_tile_the_window() {
        for bottom in [false, true] { for bar in [false, true] { for vertical in [false, true] { for scale in [0.8, 1.0, 1.2] {
            let l = Layout { vertical, bottom, scale, bookmarks_bar: bar, ..layout() };
            let (t, p) = (parts(&l.toolbar(SIZE)), parts(&l.page(SIZE)));
            assert!((t.2 * t.3 + p.2 * p.3 - SIZE.width * SIZE.height).abs() < 0.01);
        }}}}
        assert_eq!(parts(&Layout { hidden: true, ..layout() }.page(SIZE)), (0.0, 0.0, 1000.0, 600.0));
    }

    #[test]
    fn framed_pages_keep_a_distance_from_the_window_edges() {
        let page = |vertical, bottom| parts(&Layout { vertical, bottom, framed: true, ..layout() }.page(SIZE));
        assert_eq!(page(false, false), (6.0, 70.0, 988.0, 524.0));
        assert_eq!(page(false, true), (6.0, 6.0, 988.0, 524.0));
        assert_eq!(page(true, false), (240.0, 6.0, 754.0, 588.0));
        assert_eq!(parts(&Layout { hidden: true, framed: true, ..layout() }.page(SIZE)), (0.0, 0.0, 1000.0, 600.0));
    }

    #[test]
    fn split_panes_cover_the_page_and_keep_a_minimum() {
        let page = rect(0.0, 70.0, 1000.0, 500.0);
        for ratio in [-1.0, 0.0, 0.3, 0.5, 1.0, f64::NAN] {
            let (a, d, b) = split(&page, ratio);
            assert_eq!(parts(&a).2 + parts(&d).2 + parts(&b).2, 1000.0);
            assert!(parts(&a).2 >= SPLIT_MIN_PANE_WIDTH - SPLIT_DIVIDER_WIDTH && parts(&b).2 >= SPLIT_MIN_PANE_WIDTH - SPLIT_DIVIDER_WIDTH);
        }
        assert_eq!(clamp_split(0.9, 0.0), 0.5);
    }
}

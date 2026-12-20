//! Where the panels go: a panel per variable shown, laid out by their number and the width of
//! the area (voxstrata-viewer's rule): one fills it; two side by side, stacked below 700 px;
//! three or four a 2 x 2 grid; more in `ceil(sqrt(n))` columns.

use egui::{Rect, pos2};

/// The width below which two panels are stacked, points.
pub const STACK_BELOW: f32 = 700.0;

/// The rects of `n` panels in an area `width` points wide, in 0..1 of the area, row by row.
pub fn layout(n: usize, width: f32) -> Vec<Rect> {
    let (columns, rows) = match n {
        0 => return Vec::new(),
        1 => (1, 1),
        2 if width < STACK_BELOW => (1, 2),
        2 => (2, 1),
        3 | 4 => (2, 2),
        _ => {
            let columns = (n as f64).sqrt().ceil() as usize;
            (columns, n.div_ceil(columns))
        }
    };
    (0..n)
        .map(|i| {
            let (c, r) = (i % columns, i / columns);
            let (w, h) = (1.0 / columns as f32, 1.0 / rows as f32);
            Rect::from_min_max(
                pos2(c as f32 * w, r as f32 * h),
                pos2((c + 1) as f32 * w, (r + 1) as f32 * h),
            )
        })
        .collect()
}

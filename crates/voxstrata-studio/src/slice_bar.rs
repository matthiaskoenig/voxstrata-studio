//! The slice bar above the time bar: the slice's axis (x, y or z; each keeps its position) and
//! its position, by the slider or typed, um to 0.1 um.

use egui::{Response, RichText, Ui};
use voxstrata_doc::{Axis, SliceState};
use voxstrata_ui::theme;
use voxstrata_ui::widgets::{ValueSlider, segmented};

/// A position as the slice bar keeps it: to 0.1 um.
fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Show the slice bar for `slice`, whose positions lie within `bounds` per axis (um): an axis
/// without a position shows its middle. Returns the response of the position slider, changed
/// when the axis or the position changed.
pub fn show(ui: &mut Ui, slice: &mut SliceState, bounds: [[f64; 2]; 3]) -> Response {
    let t = theme(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(RichText::new("Slice").color(t.palette.muted));
        let mut axis = slice.axis.index();
        let axes =
            segmented(ui, &mut axis, &["x", "y", "z"], Some(96.0)).on_hover_text("Slice axis");
        slice.axis = [Axis::X, Axis::Y, Axis::Z][axis];
        let a = slice.axis.index();
        let [lo, hi] = bounds[a];
        let middle = 0.5 * (lo + hi);
        let shown = slice.position_um[a].unwrap_or(middle).clamp(lo, hi);
        let mut value = shown as f32;
        let mut response = ValueSlider::new("Slice position", &mut value, lo as f32..=hi as f32)
            .unit("\u{00b5}m")
            .decimals(1)
            .fine_step(0.1)
            .box_width(92.0)
            .show(ui);
        if response.changed() {
            slice.position_um[a] = Some(tenth(f64::from(value)).clamp(lo, hi));
        }
        if axes.changed() {
            response.mark_changed();
        }
        response
    })
    .inner
}

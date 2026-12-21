//! The slice bar above the time bar: the slice's axis (x, y or z; each keeps its position) and
//! its position, by the slider or typed, um to 0.1 um; beside them, while a panel shows the 3D
//! view, its mode, the clip by the slice's plane and the flip of the side it keeps.

use egui::{Response, RichText, Ui};
use voxstrata_doc::present::{Presenter, Setting};
use voxstrata_doc::{Axis, Document, Mode3d, Side, SliceState, ViewKind};
use voxstrata_ui::widgets::{ValueSlider, icon_button, segmented, segmented_with, switch};
use voxstrata_ui::{icons, theme_in};

/// The 3D view's controls in the slice bar: the mode of the 3D panels, the clip and its side.
pub struct ThreeD<'a> {
    /// The mode.
    pub mode: &'a mut Mode3d,
    /// Whether the slice's plane cuts the 3D view.
    pub clip: &'a mut bool,
    /// The side the cut keeps.
    pub side: &'a mut Side,
    /// Why a mode cannot be drawn (cutaway, iso, volume), by mode; none where it can.
    pub off: [Option<&'static str>; 3],
    /// Whether the panels draw values, which the modes draw: a geometry alone has none (the
    /// modes are not shown, and the slice only cuts it, with the clip on).
    pub values: bool,
    /// Set to where the modes' tabs were drawn.
    pub tabs: &'a mut egui::Rect,
}

/// Why each 3D mode (cutaway, iso, volume) cannot be drawn in `doc`'s 3D panels (the first's
/// say for all: they share a store); none where it can.
pub fn modes_off(presenter: &Presenter, doc: &Document) -> [Option<&'static str>; 3] {
    let caps = doc
        .panels
        .iter()
        .position(|p| p.settings.view == ViewKind::ThreeD)
        .map(|i| presenter.caps(doc, i));
    [None, Some(Setting::Iso), Some(Setting::Volume)]
        .map(|s| s.and_then(|s| caps.as_ref().and_then(|c| c.reason(s))))
}

/// A position as the slice bar keeps it: to 0.1 um.
fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Show the slice bar for `slice`, whose positions lie within `bounds` per axis (um): an axis
/// without a position shows its middle; with `three_d`, the 3D view's controls beside the axis.
/// Returns the response of the position slider, changed when the axis or the position changed.
pub fn show(
    ui: &mut Ui,
    slice: &mut SliceState,
    bounds: [[f64; 2]; 3],
    three_d: Option<ThreeD<'_>>,
) -> Response {
    let t = theme_in(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(RichText::new("Slice").color(t.palette.muted));
        let mut axis = slice.axis.index();
        let axes =
            segmented(ui, &mut axis, &["x", "y", "z"], Some(96.0)).on_hover_text("Slice axis");
        slice.axis = [Axis::X, Axis::Y, Axis::Z][axis];
        // the position does nothing to a geometry alone while the clip is off
        let mut position_off = None;
        if let Some(three_d) = three_d {
            if three_d.values {
                let mut mode = match three_d.mode {
                    Mode3d::Cutaway => 0,
                    Mode3d::Iso => 1,
                    Mode3d::Volume => 2,
                };
                let tabs = segmented_with(
                    ui,
                    &mut mode,
                    &["Cutaway", "Iso", "Volume"],
                    Some(204.0),
                    &three_d.off,
                )
                .on_hover_text("The 3D view's mode");
                *three_d.tabs = tabs.rect;
                if tabs.changed() {
                    *three_d.mode = [Mode3d::Cutaway, Mode3d::Iso, Mode3d::Volume][mode];
                }
            }
            ui.add_space(4.0);
            switch(ui, three_d.clip, "Clip").on_hover_text("Cut the 3D view by the slice's plane");
            ui.label("Clip");
            let flip = ui.add_enabled_ui(*three_d.clip, |ui| {
                icon_button(
                    ui,
                    icons::ARROWS_DOWN_UP,
                    match three_d.side {
                        Side::Low => "Keep the part above the plane",
                        Side::High => "Keep the part below the plane",
                    },
                    None,
                )
            });
            if flip.inner.clicked() {
                *three_d.side = match three_d.side {
                    Side::Low => Side::High,
                    Side::High => Side::Low,
                };
            }
            ui.add_space(4.0);
            if !three_d.values && !*three_d.clip {
                position_off = Some("Turn the clip on: the slice cuts the geometry with it");
            }
        }
        let a = slice.axis.index();
        let [lo, hi] = bounds[a];
        let middle = 0.5 * (lo + hi);
        let shown = slice.position_um[a].unwrap_or(middle).clamp(lo, hi);
        let mut value = shown as f32;
        let slider = ui.add_enabled_ui(position_off.is_none(), |ui| {
            ValueSlider::new("Slice position", &mut value, lo as f32..=hi as f32)
                .unit("\u{00b5}m")
                .decimals(1)
                .fine_step(0.1)
                .box_width(92.0)
                .show(ui)
        });
        let mut response = slider.inner;
        if let Some(why) = position_off {
            response = response.on_disabled_hover_text(why);
        }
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

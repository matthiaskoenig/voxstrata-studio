//! The slice bar above the time bar: the slice's axis (x, y or z; each keeps its position) and
//! its position, by the slider or typed, um to 0.1 um; beside them, while a panel shows the 3D
//! view, its mode, the clip by the slice's plane and the flip of the side it keeps.

use egui::{Response, RichText, Ui};
use voxstrata_doc::present::{Presenter, Setting};
use voxstrata_doc::{Axis, Document, Mode3d, Side, SliceState, ViewKind};
use voxstrata_ui::widgets::{ValueSlider, icon_button, segmented, segmented_mixed, switch};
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
    /// Set to where the modes' tabs were drawn.
    pub tabs: &'a mut egui::Rect,
    /// Why no mode is shown chosen: the 3D panels' modes differ (none: they share `mode`).
    pub mixed: Option<&'static str>,
    /// Set where a mode was chosen (for all the panels, the one shown too where they differ).
    pub chosen: &'a mut bool,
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

/// Why the slice's position moves nothing: the panels draw no `values` (a geometry alone), and
/// none cuts it in 3D with the clip on (`three_d_clip`: none where no panel is in 3D).
pub fn position_off(values: bool, three_d_clip: Option<bool>) -> Option<&'static str> {
    match (values, three_d_clip) {
        (true, _) | (false, Some(true)) => None,
        (false, Some(false)) => Some("Turn the clip on: the slice cuts the geometry with it"),
        (false, None) => Some(
            "The geometry is drawn whole in 2D: show it in 3D with the clip on for the slice \
             to cut it",
        ),
    }
}

/// The 3D view's modes' tabs, their width.
const MODES: f32 = 204.0;
/// The position slider's box (um, typed in).
const BOX: f32 = 92.0;
/// The position slider's track at its narrowest beside the axes.
const TRACK: f32 = 96.0;

/// Show the slice bar for `slice`, whose positions lie within `bounds` per axis (um): an axis
/// without a position shows its middle; with `three_d`, the 3D view's controls beside the axis.
/// Where the panels draw no `values` (a geometry alone) the modes are not shown, and the
/// position only moves the cut of a 3D view with the clip on ([`position_off`]). The modes
/// share the axes' row where it is wide enough for them, else they take a row of their own;
/// the clip and the position share the axes' row (with the modes on it) where it is wide
/// enough for them at their narrowest, else they take one more. Returns the response of the
/// position slider, changed when the axis or the position changed.
pub fn show(
    ui: &mut Ui,
    slice: &mut SliceState,
    bounds: [[f64; 2]; 3],
    values: bool,
    three_d: Option<ThreeD<'_>>,
) -> Response {
    let t = theme_in(ui);
    // the position does nothing to a geometry alone while the clip is off
    let position_off = position_off(values, three_d.as_ref().map(|d| *d.clip));
    let (modes, mut cut) = match three_d {
        Some(ThreeD {
            mode,
            clip,
            side,
            off,
            tabs,
            mixed,
            chosen,
        }) => (Some((mode, off, tabs, mixed, chosen)), Some((clip, side))),
        None => (None, None),
    };
    let mut axes_changed = false;
    let mut position = None;
    let mut modes = modes.filter(|_| values);
    row(ui, |ui| {
        ui.label(RichText::new("Slice").color(t.palette.muted));
        let mut axis = slice.axis.index();
        let axes =
            segmented(ui, &mut axis, &["x", "y", "z"], Some(96.0)).on_hover_text("Slice axis");
        slice.axis = [Axis::X, Axis::Y, Axis::Z][axis];
        axes_changed = axes.changed();
        // the modes beside the axes where they fit, else on a row of their own
        if ui.available_width() >= MODES
            && let Some(modes) = modes.take()
        {
            show_modes(ui, modes);
        }
        if modes.is_none() && ui.available_width() >= rest_width(ui, cut.is_some()) {
            position = Some(rest(ui, cut.take(), slice, bounds, position_off, true));
        }
    });
    if let Some(modes) = modes.take() {
        ui.add_space(4.0);
        row(ui, |ui| show_modes(ui, modes));
    }
    let mut response = position.unwrap_or_else(|| {
        ui.add_space(4.0);
        row(ui, |ui| {
            rest(ui, cut.take(), slice, bounds, position_off, false)
        })
    });
    if axes_changed {
        response.mark_changed();
    }
    response
}

/// The 3D view's modes: its tabs, each mode which cannot be drawn off, none chosen where the
/// panels' modes differ (`mixed`: why); `chosen` set where one is chosen.
#[allow(clippy::type_complexity)]
fn show_modes(
    ui: &mut Ui,
    (mode, off, tabs, mixed, chosen): (
        &mut Mode3d,
        [Option<&'static str>; 3],
        &mut egui::Rect,
        Option<&'static str>,
        &mut bool,
    ),
) {
    let mut index = match mode {
        Mode3d::Cutaway => 0,
        Mode3d::Iso => 1,
        Mode3d::Volume => 2,
    };
    let shown = segmented_mixed(
        ui,
        &mut index,
        &["Cutaway", "Iso", "Volume"],
        Some(MODES),
        &off,
        mixed,
    );
    let shown = if mixed.is_none() {
        shown.on_hover_text("The 3D view's mode")
    } else {
        shown
    };
    *tabs = shown.rect;
    if shown.changed() {
        *mode = [Mode3d::Cutaway, Mode3d::Iso, Mode3d::Volume][index];
        *chosen = true;
    }
}

/// A row of the controls' height, everything on it centred on its middle; what `add` returns.
fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let t = theme_in(ui);
    let size = egui::vec2(ui.available_width(), t.sizes.control);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.set_height(t.sizes.control);
        ui.spacing_mut().item_spacing.x = 8.0;
        add(ui)
    })
    .inner
}

/// The width of the clip (with `cut`) and the position at their narrowest, beside the axes.
fn rest_width(ui: &Ui, cut: bool) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    let position = TRACK + 8.0 + BOX;
    if !cut {
        return gap + position;
    }
    let clip = egui::WidgetText::from("Clip")
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x;
    let t = theme_in(ui);
    // the spaces before and after, the switch, its label and the flip, and the gaps between
    4.0 + 30.0 + clip + t.sizes.control + 4.0 + 4.0 * gap + position
}

/// The clip by the slice's plane and its side (with `cut`), then the position slider; after a
/// space where `beside` the axes. The slider's response, changed when the position changed.
fn rest(
    ui: &mut Ui,
    cut: Option<(&mut bool, &mut Side)>,
    slice: &mut SliceState,
    bounds: [[f64; 2]; 3],
    position_off: Option<&'static str>,
    beside: bool,
) -> Response {
    if let Some((clip, side)) = cut {
        if beside {
            ui.add_space(4.0);
        }
        switch(ui, clip, "Clip").on_hover_text("Cut the 3D view by the slice's plane");
        ui.label("Clip");
        let flip = ui.add_enabled_ui(*clip, |ui| {
            icon_button(
                ui,
                icons::ARROWS_DOWN_UP,
                match side {
                    Side::Low => "Keep the part above the plane",
                    Side::High => "Keep the part below the plane",
                },
                None,
            )
        });
        if flip.inner.clicked() {
            *side = match side {
                Side::Low => Side::High,
                Side::High => Side::Low,
            };
        }
        ui.add_space(4.0);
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
            .box_width(BOX)
            .show(ui)
    });
    let mut response = slider.inner;
    if let Some(why) = position_off {
        response = response.on_disabled_hover_text(why);
    }
    if response.changed() {
        slice.position_um[a] = Some(tenth(f64::from(value)).clamp(lo, hi));
    }
    response
}

//! A 2D panel's input: a drag pans, the wheel zooms about the pointer, a click focuses the
//! canvas (and later pins a point), a double click fits; on the focused canvas the arrows pan a
//! tenth of the smaller side, + and - zoom about the centre, Home or 0 fits. The framing goes
//! into the document's shared [`View2d`], so every 2D panel shows the same.

use egui::{Key, Modifiers, Rect, Response, Sense, Ui};
use voxstrata_doc::{Axis, Shared, View2d};

/// The factor + and - zoom by.
const ZOOM_STEP: f64 = 1.25;

/// Where the pointer is on a panel's picture and where it clicked, in device px from the top
/// left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PanelResponse {
    /// The pixel under the pointer.
    pub hovered_px: Option<[u32; 2]>,
    /// The pixel clicked (without a drag).
    pub clicked_px: Option<[u32; 2]>,
}

/// Allocate the panel's canvas over the available rect, named `label` for assistive technology
/// and agents.
pub fn allocate(ui: &mut Ui, label: &str) -> (Rect, Response) {
    let rect = ui.available_rect_before_wrap();
    // an id of its own: the focus stays on the canvas whatever else the panel shows
    let id = ui.scope_id().with(("canvas", label));
    ui.advance_cursor_after_rect(rect);
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let label = label.to_owned();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, &label));
    (rect, response)
}

/// The pixel of `pos` on `rect`, device px.
fn pixel(ui: &Ui, rect: Rect, pos: egui::Pos2) -> Option<[u32; 2]> {
    rect.contains(pos).then(|| {
        let d = (pos - rect.min) * ui.pixels_per_point();
        [d.x.max(0.0) as u32, d.y.max(0.0) as u32]
    })
}

/// Apply the input on the canvas `response` to the framing of `shared` (`fitted`: the framing
/// of a panel that has none of its own).
pub fn interact(
    ui: &Ui,
    response: &Response,
    shared: &mut Shared,
    fitted: View2d,
) -> PanelResponse {
    let rect = response.rect;
    let mut view = shared
        .view2d
        .filter(|v| v.axis == fitted.axis)
        .unwrap_or(fitted);
    // the picture's second axis points down on a slice across z (y), up across x or y (z)
    let down = if view.axis == Axis::Z { 1.0 } else { -1.0 };
    let mut changed = false;
    let mut fit = false;
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    if response.dragged() {
        let d = response.drag_delta();
        if d != egui::Vec2::ZERO {
            view.centre_um[0] -= f64::from(d.x) * view.um_per_point;
            view.centre_um[1] -= down * f64::from(d.y) * view.um_per_point;
            changed = true;
        }
    }
    if response.hovered() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let factor = (-f64::from(scroll) * 0.002).exp() / f64::from(pinch);
        if factor != 1.0
            && let Some(pos) = response.hover_pos()
        {
            // the point under the pointer stays there
            let o = pos - rect.center();
            let under = [
                view.centre_um[0] + f64::from(o.x) * view.um_per_point,
                view.centre_um[1] + down * f64::from(o.y) * view.um_per_point,
            ];
            view.um_per_point *= factor;
            view.centre_um = [
                under[0] - f64::from(o.x) * view.um_per_point,
                under[1] - down * f64::from(o.y) * view.um_per_point,
            ];
            changed = true;
        }
    }
    if response.double_clicked() {
        fit = true;
    }
    if response.gained_focus() {
        // egui keeps the arrows for the canvas from its second frame with the focus: draw that
        // frame now, before the next key
        ui.ctx().request_repaint();
    }
    if response.has_focus() {
        // the arrows are the canvas's, not the focus's
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
        let step = 0.1 * f64::from(rect.width().min(rect.height())) * view.um_per_point;
        let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
        let mut pan = [0.0, 0.0];
        if key(Key::ArrowRight) {
            pan[0] += step;
        }
        if key(Key::ArrowLeft) {
            pan[0] -= step;
        }
        if key(Key::ArrowDown) {
            pan[1] += down * step;
        }
        if key(Key::ArrowUp) {
            pan[1] -= down * step;
        }
        if pan != [0.0, 0.0] {
            view.centre_um[0] += pan[0];
            view.centre_um[1] += pan[1];
            changed = true;
        }
        let shifted = |k| ui.input_mut(|i| i.consume_key(Modifiers::SHIFT, k));
        if key(Key::Plus) || key(Key::Equals) || shifted(Key::Equals) {
            view.um_per_point /= ZOOM_STEP;
            changed = true;
        }
        if key(Key::Minus) {
            view.um_per_point *= ZOOM_STEP;
            changed = true;
        }
        if key(Key::Home) || key(Key::Num0) {
            fit = true;
        }
    }
    if fit {
        shared.view2d = None;
    } else if changed {
        shared.view2d = Some(view);
    }
    let clicked = response.clicked() && !response.dragged();
    PanelResponse {
        hovered_px: response.hover_pos().and_then(|p| pixel(ui, rect, p)),
        clicked_px: clicked
            .then(|| response.interact_pointer_pos())
            .flatten()
            .and_then(|p| pixel(ui, rect, p)),
    }
}

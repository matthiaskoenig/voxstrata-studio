//! A 2D panel's input: a drag (of any button, or of one finger) pans, the wheel and a pinch zoom
//! about the pointer, two fingers pan, a click focuses the canvas (and later pins a point), a
//! double click fits; the view's keys ([`crate::input::view_keys`]): the arrows pan a tenth of
//! the smaller side, + and - zoom about the centre, Home or 0 fits. The framing goes into the
//! document's shared [`View2d`], so every 2D panel shows the same.

use egui::{Rect, Response, Sense, Ui};
use voxstrata_doc::{Axis, Shared, View2d};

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
    let keys = crate::input::view_keys(ui, response);
    let mut fit = keys.fit;
    // two fingers pinch and pan (the first one's drag is theirs then)
    let two = crate::input::two_fingers(ui, response);
    let pan = match two {
        Some((_, by)) => by,
        None if response.dragged() => response.drag_delta(),
        None => egui::Vec2::ZERO,
    };
    if pan != egui::Vec2::ZERO {
        view.centre_um[0] -= f64::from(pan.x) * view.um_per_point;
        view.centre_um[1] -= down * f64::from(pan.y) * view.um_per_point;
        changed = true;
    }
    if response.hovered() || two.is_some() {
        // the wheel, and a pinch (or the wheel with Ctrl or Cmd held, which egui reads as one)
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
        let factor = (-f64::from(scroll) * 0.002).exp() / f64::from(pinch);
        let about = match two {
            Some(_) => ui.input(|i| i.multi_touch().map(|g| g.center_pos)),
            None => response.hover_pos(),
        };
        if factor != 1.0
            && let Some(pos) = about
        {
            // the point under the pointer (or between the fingers) stays there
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
    // the arrows pan a tenth of the smaller side, + and - zoom about the middle
    if keys.arrows != egui::Vec2::ZERO {
        let step = 0.1 * f64::from(rect.width().min(rect.height())) * view.um_per_point;
        view.centre_um[0] += f64::from(keys.arrows.x) * step;
        view.centre_um[1] += down * f64::from(keys.arrows.y) * step;
        changed = true;
    }
    if keys.zoom != 0 {
        view.um_per_point /= f64::from(crate::input::ZOOM_STEP).powi(keys.zoom);
        changed = true;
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

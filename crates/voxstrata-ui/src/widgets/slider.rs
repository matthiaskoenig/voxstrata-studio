//! A slider with its value, editable, and the unit.

use egui::{
    CornerRadius, DragValue, FontId, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};
use std::ops::RangeInclusive;

use crate::theme_in;
use crate::tokens::with_alpha;

/// A slider over `range` followed by the value as an editable number with its unit.
pub struct ValueSlider<'a> {
    name: &'a str,
    value: &'a mut f32,
    range: RangeInclusive<f32>,
    unit: &'a str,
    decimals: usize,
    logarithmic: bool,
    fine_step: Option<f32>,
    box_width: f32,
}

impl<'a> ValueSlider<'a> {
    /// A slider named `name` (for assistive technology and agents) for `value` in `range`.
    pub fn new(name: &'a str, value: &'a mut f32, range: RangeInclusive<f32>) -> Self {
        ValueSlider {
            name,
            value,
            range,
            unit: "",
            decimals: 2,
            logarithmic: false,
            fine_step: None,
            box_width: 64.0,
        }
    }
    /// The unit shown after the value.
    pub fn unit(mut self, unit: &'a str) -> Self {
        self.unit = unit;
        self
    }
    /// Decimals shown.
    pub fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals;
        self
    }
    /// The step of Shift and an arrow key, in the value's units (without: a hundredth of the
    /// track, as an arrow alone).
    pub fn fine_step(mut self, step: f32) -> Self {
        self.fine_step = Some(step);
        self
    }
    /// The width of the value's box, points.
    pub fn box_width(mut self, width: f32) -> Self {
        self.box_width = width;
        self
    }
    /// A logarithmic track (the range must be positive).
    pub fn logarithmic(mut self, logarithmic: bool) -> Self {
        self.logarithmic = logarithmic;
        self
    }

    fn to_t(&self, v: f32) -> f32 {
        let (lo, hi) = (*self.range.start(), *self.range.end());
        if self.logarithmic {
            (v.max(lo).ln() - lo.ln()) / (hi.ln() - lo.ln())
        } else {
            (v - lo) / (hi - lo)
        }
        .clamp(0.0, 1.0)
    }

    /// The value at the share `t` of the track: of a linear slider the one its box shows there
    /// (to its decimals), so that what is shown is what is held and a link written from it
    /// reads back the same value.
    fn value_at(&self, t: f32) -> f32 {
        let (lo, hi) = (*self.range.start(), *self.range.end());
        if self.logarithmic {
            (lo.ln() + t * (hi.ln() - lo.ln())).exp()
        } else {
            let unit = 10f64.powi(self.decimals as i32);
            let shown = (f64::from(lo + t * (hi - lo)) * unit).round() / unit;
            (shown as f32).clamp(lo, hi)
        }
    }

    /// Draw the slider across the available width.
    pub fn show(self, ui: &mut Ui) -> Response {
        let th = theme_in(ui);
        let p = th.palette;
        let box_width = self.box_width;
        // a row of the track's height, so that the slider sits on the middle of a row it is
        // put in (a row of egui's begins lower, by half the room a control has over a button)
        let row = vec2(ui.available_width(), th.sizes.control);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(row, layout, |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let track_width = (ui.available_width() - box_width - 8.0).max(40.0);
            let (rect, mut response) = ui
                .allocate_exact_size(vec2(track_width, th.sizes.control), Sense::click_and_drag());
            if let Some(pos) = response.interact_pointer_pos()
                && (response.dragged() || response.clicked())
            {
                let t = ((pos.x - rect.left() - 7.0) / (rect.width() - 14.0)).clamp(0.0, 1.0);
                let v = self.value_at(t);
                if v != *self.value {
                    *self.value = v;
                    response.mark_changed();
                }
            }
            if response.gained_focus() {
                // egui keeps the arrows for the slider from its second frame with the focus
                ui.ctx().request_repaint();
            }
            if response.has_focus() {
                // the arrows are the slider's, not the focus's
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
                // an arrow moves a hundredth of the track (Shift: the fine step), Page Up and
                // Down a tenth, Home and End to the ends
                let (step, page, shift, home, end) = ui.input(|i| {
                    let pressed = |k| i.key_pressed(k) as i32;
                    (
                        pressed(egui::Key::ArrowRight) + pressed(egui::Key::ArrowUp)
                            - pressed(egui::Key::ArrowLeft)
                            - pressed(egui::Key::ArrowDown),
                        pressed(egui::Key::PageUp) - pressed(egui::Key::PageDown),
                        i.modifiers.shift,
                        i.key_pressed(egui::Key::Home),
                        i.key_pressed(egui::Key::End),
                    )
                });
                let (lo, hi) = (*self.range.start(), *self.range.end());
                let old = *self.value;
                if let (true, Some(fine)) = (shift && step != 0, self.fine_step) {
                    // rounded to the step, so that 64 + 0.1 is 64.1
                    let v = ((old + step as f32 * fine) / fine).round() * fine;
                    *self.value = v.clamp(lo, hi);
                } else if step != 0 || page != 0 {
                    let t = self.to_t(old) + step as f32 * 0.01 + page as f32 * 0.1;
                    *self.value = self.value_at(t.clamp(0.0, 1.0));
                }
                if home {
                    *self.value = lo;
                }
                if end {
                    *self.value = hi;
                }
                if *self.value != old {
                    response.mark_changed();
                }
            }
            let value = f64::from(*self.value);
            let name = self.name;
            let enabled = ui.is_enabled();
            response.widget_info(|| {
                let mut info = WidgetInfo::labeled(Role::Slider, enabled, name);
                info.value = Some(value);
                info
            });
            let t = self.to_t(*self.value);
            let cy = rect.center().y;
            let track = Rect::from_min_max(
                pos2(rect.left() + 7.0, cy - 2.0),
                pos2(rect.right() - 7.0, cy + 2.0),
            );
            let painter = ui.painter();
            painter.rect(
                track,
                CornerRadius::same(2),
                p.raised,
                Stroke::new(1.0, p.line),
                StrokeKind::Inside,
            );
            let x = egui::lerp(track.left()..=track.right(), t);
            painter.rect_filled(
                Rect::from_min_max(track.min, pos2(x, track.bottom())),
                CornerRadius::same(2),
                p.accent,
            );
            let hover = ui.ctx().animate_bool_with_time(
                response.id,
                response.hovered() || response.dragged(),
                th.motion.fast,
            );
            if hover > 0.0 {
                painter.circle_filled(
                    pos2(x, cy),
                    7.0 + 4.0 * hover,
                    with_alpha(p.accent, 0.18 * hover),
                );
            }
            painter.circle(
                pos2(x, cy + 1.0),
                7.0,
                with_alpha(p.shadow, 0.6),
                Stroke::NONE,
            );
            // white, edged where the panel is light (else it is lost on it)
            let edge = if th.is_dark() {
                Stroke::NONE
            } else {
                Stroke::new(1.0, p.muted)
            };
            painter.circle(pos2(x, cy), 7.0, egui::Color32::WHITE, edge);
            if response.has_focus() {
                painter.circle_stroke(pos2(x, cy), 9.0, Stroke::new(1.5, p.accent));
            }

            // the value, editable: drag or type
            let (lo, hi) = (*self.range.start(), *self.range.end());
            let (box_rect, _) =
                ui.allocate_exact_size(vec2(box_width, th.sizes.control - 2.0), Sense::hover());
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(box_rect));
            child.style_mut().override_font_id = Some(FontId::monospace(th.text.small));
            let speed = f64::from(hi - lo) / 400.0;
            let unit = self.unit;
            let decimals = self.decimals;
            let drag = child.add_sized(
                box_rect.size(),
                DragValue::new(self.value)
                    .range(lo..=hi)
                    .speed(speed)
                    .custom_formatter(move |v, _| {
                        if unit.is_empty() {
                            format!("{v:.decimals$}")
                        } else {
                            format!("{v:.decimals$} {unit}")
                        }
                    })
                    .custom_parser(move |s| s.trim().trim_end_matches(unit).trim().parse().ok()),
            );
            ui.ctx()
                .accesskit_node_builder(drag.id, |node| node.set_label(format!("{name} value")));
            if drag.changed() {
                response.mark_changed();
            }
            response
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    /// The value of a slider from 0 to 1 at 0.6 after `keys` (its box shows two decimals).
    fn after(keys: &[egui::Key]) -> f32 {
        let mut h = egui_kittest::Harness::builder()
            .with_size([300.0, 60.0])
            .with_context_setup(|ctx| crate::install(ctx, crate::ThemeKind::GraphiteDark))
            .build_ui_state(
                |ui, value: &mut f32| {
                    ValueSlider::new("Opacity", value, 0.0..=1.0)
                        .decimals(2)
                        .show(ui);
                },
                0.6_f32,
            );
        h.run();
        h.get_by_label("Opacity").focus();
        h.run();
        for key in keys {
            h.key_press(*key);
            h.run();
        }
        *h.state()
    }

    #[test]
    fn a_slider_holds_the_value_its_box_shows() {
        use egui::Key::{ArrowLeft, ArrowRight, PageDown};
        // two hundredths down is 0.58 as it is written, not a value beside it: what the
        // window shows is what a link of it says
        assert_eq!(after(&[ArrowLeft, ArrowLeft]), 0.58);
        assert_eq!(after(&[ArrowRight; 7]), 0.67);
        assert_eq!(after(&[PageDown, ArrowLeft]), 0.49);
    }
}

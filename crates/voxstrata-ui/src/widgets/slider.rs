//! A slider with its value, editable, and the unit.

use egui::{
    CornerRadius, DragValue, FontId, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui,
    WidgetInfo, pos2, vec2,
};
use std::ops::RangeInclusive;

use crate::theme;
use crate::tokens::with_alpha;

/// A slider over `range` followed by the value as an editable number with its unit.
pub struct ValueSlider<'a> {
    name: &'a str,
    value: &'a mut f32,
    range: RangeInclusive<f32>,
    unit: &'a str,
    decimals: usize,
    logarithmic: bool,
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

    fn value_at(&self, t: f32) -> f32 {
        let (lo, hi) = (*self.range.start(), *self.range.end());
        if self.logarithmic {
            (lo.ln() + t * (hi.ln() - lo.ln())).exp()
        } else {
            lo + t * (hi - lo)
        }
    }

    /// Draw the slider across the available width.
    pub fn show(self, ui: &mut Ui) -> Response {
        let th = theme(ui.ctx());
        let p = th.palette;
        let box_width = 64.0;
        ui.horizontal(|ui| {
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
            if response.has_focus() {
                let step = ui.input(|i| {
                    i.key_pressed(egui::Key::ArrowRight) as i32
                        - i.key_pressed(egui::Key::ArrowLeft) as i32
                });
                if step != 0 {
                    let t = (self.to_t(*self.value) + step as f32 * 0.01).clamp(0.0, 1.0);
                    *self.value = self.value_at(t);
                    response.mark_changed();
                }
            }
            let value = f64::from(*self.value);
            let name = self.name;
            response.widget_info(|| {
                let mut info = WidgetInfo::labeled(Role::Slider, true, name);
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
            painter.circle_filled(pos2(x, cy), 7.0, egui::Color32::WHITE);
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

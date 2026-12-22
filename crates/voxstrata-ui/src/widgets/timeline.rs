//! The timeline: transport buttons, a scrubber that shows which times are resident, the time.

use std::ops::Range;

use egui::{
    Align2, CornerRadius, FontId, Rect, Response, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    pos2, vec2,
};

use super::colorbar::format_value;
use super::galley;
use crate::tokens::with_alpha;
use crate::{icons, theme_in, weight};

/// What the user did with the timeline this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineAction {
    /// Nothing.
    None,
    /// Moved to another time (drag, click, step buttons, arrow keys).
    Seek,
    /// Started or stopped playback.
    PlayToggled,
    /// Changed the playback speed.
    Speed,
}

/// The timeline of a document over its output times.
pub struct Timeline<'a> {
    /// The output times (in `unit`), ascending.
    pub times: &'a [f64],
    /// The time shown (index into `times`).
    pub current: &'a mut usize,
    /// Whether it plays.
    pub playing: &'a mut bool,
    /// Set while the time is being dragged (playback holds).
    pub held: &'a mut bool,
    /// Playback speed, output times per second (one of [`SPEEDS`]).
    pub speed: &'a mut f32,
    /// Times whose bricks are resident at full resolution (index ranges).
    pub resident: &'a [Range<usize>],
    /// Times resident only at coarse levels.
    pub coarse: &'a [Range<usize>],
    /// The time unit ("s").
    pub unit: &'a str,
}

/// The unit the times `times` of `unit` read best in, and what each is divided by for it: times
/// in seconds past two days in days ("d"), past two hours in hours ("h"); any other as given.
pub fn readable_unit(times: &[f64], unit: &str) -> (f64, String) {
    let last = times.iter().copied().fold(0.0_f64, f64::max);
    match unit {
        "s" if last > 2.0 * 86_400.0 => (86_400.0, "d".to_owned()),
        "s" if last > 2.0 * 3_600.0 => (3_600.0, "h".to_owned()),
        _ => (1.0, unit.to_owned()),
    }
}

/// Playback's speeds, output times per second (voxstrata-viewer's).
pub const SPEEDS: [f32; 5] = [0.5, 1.0, 2.0, 5.0, 10.0];

/// The least width of the rail, in points.
const MIN_RAIL: f32 = 60.0;
/// The width the time keeps while the rail beside it is at least [`STEADY_RAIL`] long, points.
const STEADY_TIME: f32 = 150.0;
/// The least rail beside which the time keeps its steady width, points.
const STEADY_RAIL: f32 = 240.0;

impl Timeline<'_> {
    /// Draw it across the available width.
    pub fn show(self, ui: &mut Ui) -> (Response, TimelineAction) {
        let (row, action, _) = self.show_with_rail(ui);
        (row, action)
    }

    /// [`Timeline::show`], and where the play button and the rail (its first time at the left
    /// end, its last at the right) are: where a page's tests click.
    pub fn show_with_rail(self, ui: &mut Ui) -> (Response, TimelineAction, [Rect; 2]) {
        let t = theme_in(ui);
        let mut places = [Rect::NOTHING; 2];
        let p = t.palette;
        let n = self.times.len();
        let mut action = TimelineAction::None;
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if super::icon_button(ui, icons::SKIP_BACK, "Previous time", None).clicked()
                && *self.current > 0
            {
                *self.current -= 1;
                action = TimelineAction::Seek;
            }
            // play: the round accent button
            let (rect, r) = ui.allocate_exact_size(
                vec2(t.sizes.control_large, t.sizes.control_large),
                Sense::click(),
            );
            r.widget_info(|| {
                WidgetInfo::selected(Role::Button, ui.is_enabled(), *self.playing, "Play")
            });
            places[0] = rect;
            let hover = ui
                .ctx()
                .animate_bool_with_time(r.id, r.hovered(), t.motion.fast);
            let fill = p.accent.lerp_to_gamma(egui::Color32::WHITE, 0.08 * hover);
            ui.painter()
                .circle_filled(rect.center(), rect.width() / 2.0 - 1.0, fill);
            let icon = if *self.playing {
                icons::PAUSE
            } else {
                icons::PLAY
            };
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                icon,
                FontId::proportional(13.0),
                p.on_accent,
            );
            if r.on_hover_text("Play or pause  (Space)").clicked() {
                *self.playing = !*self.playing;
                action = TimelineAction::PlayToggled;
            }
            if super::icon_button(ui, icons::SKIP_FORWARD, "Next time", None).clicked()
                && *self.current + 1 < n
            {
                *self.current += 1;
                action = TimelineAction::Seek;
            }
            // speed: click cycles
            let label = format!("{}/s", format_value(*self.speed));
            let g = galley(
                ui,
                &label,
                FontId::monospace(t.text.small),
                p.muted,
                weight::REGULAR,
            );
            let (rect, r) = ui.allocate_exact_size(vec2(44.0, t.sizes.control), Sense::click());
            if r.hovered() {
                ui.painter().rect_filled(rect, t.radii.control, p.raised);
            }
            ui.painter().galley(
                rect.center() - g.size() / 2.0,
                g,
                if r.hovered() { p.text } else { p.muted },
            );
            if r.on_hover_text("Playback speed").clicked() {
                let i = SPEEDS.iter().position(|s| *s >= *self.speed).unwrap_or(2);
                *self.speed = SPEEDS[(i + 1) % SPEEDS.len()];
                action = TimelineAction::Speed;
            }
            ui.add_space(10.0);

            // the time, right aligned: reserve its width first
            let last = self.times.last().copied().unwrap_or(0.0);
            let now = self.times.get(*self.current).copied().unwrap_or(0.0);
            let value = galley(
                ui,
                &format!("{now:.1} {}", self.unit),
                FontId::monospace(t.text.body),
                p.text,
                weight::SEMIBOLD,
            );
            let total = galley(
                ui,
                &format!(" / {} {}", format_value(last as f32), self.unit),
                FontId::monospace(t.text.body),
                p.muted,
                weight::REGULAR,
            );
            // the time keeps a steady width while the rail beside it stays long; in a narrow
            // window it takes only its text's width (the rail the rest), then leaves the last
            // time out, so that the rail keeps its least width within the window
            let room = ui.available_width() - 12.0 - MIN_RAIL;
            let whole = value.size().x + total.size().x + 8.0;
            let show_total = whole <= room;
            let steady = STEADY_TIME.max(whole);
            let label_width = if !show_total {
                value.size().x + 8.0
            } else if ui.available_width() - 12.0 - steady >= STEADY_RAIL {
                steady
            } else {
                whole
            };
            let track_width = (ui.available_width() - label_width - 12.0).max(MIN_RAIL);

            let (rect, mut track) =
                ui.allocate_exact_size(vec2(track_width, 30.0), Sense::click_and_drag());
            let rail =
                Rect::from_min_size(pos2(rect.left(), rect.top() + 8.0), vec2(rect.width(), 4.0));
            places[1] = rail;
            let x_of = |i: f64| rail.left() + rail.width() * (i / (n.max(2) - 1) as f64) as f32;
            *self.held = track.dragged();
            if let Some(pos) = track.interact_pointer_pos()
                && (track.dragged() || track.clicked())
                && n > 0
            {
                let i = (((pos.x - rail.left()) / rail.width()) * (n - 1) as f32)
                    .round()
                    .clamp(0.0, (n - 1) as f32) as usize;
                if i != *self.current {
                    *self.current = i;
                    action = TimelineAction::Seek;
                    track.mark_changed();
                }
            }
            if track.gained_focus() {
                // egui keeps the arrows for the rail from its second frame with the focus: draw
                // that frame now, before the next key
                ui.ctx().request_repaint();
            }
            if track.has_focus() {
                // the arrows step the time and never move the focus; Home is the first time,
                // End the last (the keys are the rail's alone, not a view's beside it)
                ui.memory_mut(|m| {
                    m.set_focus_lock_filter(
                        track.id,
                        egui::EventFilter {
                            horizontal_arrows: true,
                            ..Default::default()
                        },
                    )
                });
                let last = n.saturating_sub(1) as i64;
                let target = ui.input_mut(|i| {
                    // a key with Alt, Ctrl or Cmd is the browser's or the system's (egui's own
                    // matching ignores Alt)
                    let key = |i: &mut egui::InputState, k| {
                        let mut n = 0;
                        i.events.retain(|e| {
                            let taken = matches!(
                                e,
                                egui::Event::Key { key, pressed: true, modifiers: m, .. }
                                    if *key == k && !(m.alt || m.ctrl || m.command || m.mac_cmd)
                            );
                            n += i64::from(taken);
                            !taken
                        });
                        n
                    };
                    let step = key(i, egui::Key::ArrowRight) - key(i, egui::Key::ArrowLeft);
                    let mut target = *self.current as i64 + step;
                    if key(i, egui::Key::Home) > 0 {
                        target = 0;
                    }
                    if key(i, egui::Key::End) > 0 {
                        target = last;
                    }
                    target.clamp(0, last) as usize
                });
                if target != *self.current {
                    *self.current = target;
                    action = TimelineAction::Seek;
                }
            }
            let current = *self.current;
            track.widget_info(|| {
                let mut info = WidgetInfo::labeled(Role::Slider, true, "Time");
                info.value = Some(now);
                info
            });
            let painter = ui.painter();
            painter.rect(
                rail,
                CornerRadius::same(2),
                p.raised,
                Stroke::new(1.0, p.line),
                StrokeKind::Inside,
            );
            // each time owns the cell around it on the rail
            let cell = |r: &Range<usize>| {
                let a = x_of(r.start as f64 - 0.5).max(rail.left());
                let b = x_of(r.end as f64 - 0.5).min(rail.right());
                (a, b.max(a + 2.0))
            };
            for r in self.resident {
                let (a, b) = cell(r);
                let seg = Rect::from_min_max(pos2(a, rail.top()), pos2(b, rail.bottom()));
                painter.rect_filled(seg, CornerRadius::same(2), with_alpha(p.muted, 0.55));
            }
            for r in self.coarse {
                let (a, b) = cell(r);
                let mut x = a;
                while x < b {
                    painter.rect_filled(
                        Rect::from_min_max(
                            pos2(x, rail.top()),
                            pos2((x + 3.0).min(b), rail.bottom()),
                        ),
                        CornerRadius::ZERO,
                        with_alpha(p.muted, 0.45),
                    );
                    x += 6.0;
                }
            }
            // ticks: about one per 80 px, at round values
            let font = FontId::proportional(t.text.caption);
            let count = (rail.width() / 80.0).floor().max(2.0) as usize;
            let step = nice_step(last / count as f64);
            if step > 0.0 {
                let mut v = 0.0;
                // labels that would touch the one before are left out
                let mut free = f32::NEG_INFINITY;
                while v <= last + 1e-9 {
                    let x = x_of(fractional_index(self.times, v));
                    let text = if (v - last).abs() < step * 0.5 && v != 0.0 {
                        format!("{} {}", format_value(v as f32), self.unit)
                    } else {
                        format_value(v as f32)
                    };
                    let g = galley(ui, &text, font.clone(), p.muted, weight::REGULAR);
                    let gx = (x - g.size().x / 2.0).clamp(rail.left(), rail.right() - g.size().x);
                    if gx >= free {
                        free = gx + g.size().x + 12.0;
                        painter.galley(pos2(gx, rail.bottom() + 5.0), g, p.muted);
                    }
                    v += step;
                }
            }
            // the play head
            let hx = x_of(current as f64);
            let head = Rect::from_center_size(pos2(hx, rail.center().y), vec2(3.0, 16.0));
            painter.rect_filled(head.expand(3.0), CornerRadius::same(4), p.accent_soft);
            painter.rect_filled(head, CornerRadius::same(2), p.accent);
            if track.has_focus() {
                painter.rect_stroke(
                    rect.expand(2.0),
                    t.radii.control,
                    Stroke::new(1.0, p.accent),
                    StrokeKind::Outside,
                );
            }

            ui.add_space(12.0);
            let (rect, _) =
                ui.allocate_exact_size(vec2(label_width, t.sizes.control), Sense::hover());
            let y = rect.center().y - value.size().y / 2.0;
            let total_width = if show_total { total.size().x } else { 0.0 };
            let x = rect.right() - value.size().x - total_width;
            ui.painter().galley(pos2(x, y), value.clone(), p.text);
            if show_total {
                ui.painter()
                    .galley(pos2(x + value.size().x, y), total, p.muted);
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Space)) && ui.memory(|m| m.focused().is_none()) {
            *self.playing = !*self.playing;
            action = TimelineAction::PlayToggled;
        }
        (row.response, action, places)
    }
}

/// Where `value` falls among `times` (ascending) as a fractional index: the scrubber spaces the
/// output times evenly, so a tick between two of them sits between them in proportion.
pub fn fractional_index(times: &[f64], value: f64) -> f64 {
    let n = times.len();
    if n < 2 {
        return 0.0;
    }
    let j = times.partition_point(|t| *t < value).clamp(1, n - 1);
    let (a, b) = (times[j - 1], times[j]);
    let f = if b > a {
        ((value - a) / (b - a)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (j - 1) as f64 + f
}

/// 1, 2 or 5 times a power of ten, at least `raw`.
fn nice_step(raw: f64) -> f64 {
    if raw <= 0.0 || !raw.is_finite() {
        return 0.0;
    }
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * p)
        .find(|s| *s >= raw)
        .unwrap_or(10.0 * p)
}

#[cfg(test)]
mod readable_tests {
    use super::readable_unit;

    #[test]
    fn long_runs_read_in_hours_or_days() {
        assert_eq!(
            readable_unit(&[0.0, 60.0, 1800.0], "s"),
            (1.0, "s".to_owned())
        );
        assert_eq!(
            readable_unit(&[0.0, 21_600.0], "s"),
            (3_600.0, "h".to_owned())
        );
        assert_eq!(
            readable_unit(&[0.0, 2_419_200.0], "s"),
            (86_400.0, "d".to_owned())
        );
        assert_eq!(readable_unit(&[0.0, 2_419_200.0], ""), (1.0, String::new()));
    }
}

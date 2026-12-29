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
    /// What a second of playback shows where the speed is not output times per second alone (a
    /// movie played in the time it simulates): said with the speed's name.
    pub pace: Option<&'a str>,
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
/// The least rail beside the buttons and the time: shorter, it takes a row of its own.
const STACK_RAIL: f32 = 160.0;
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
        let mut this = self;
        this.show_rows(ui)
    }

    /// [`Timeline::show_with_rail`]: the buttons and the time on a row, the rail beside them
    /// where the row has room for it, else on a row of its own under them.
    fn show_rows(&mut self, ui: &mut Ui) -> (Response, TimelineAction, [Rect; 2]) {
        let t = theme_in(ui);
        let mut places = [Rect::NOTHING; 2];
        let p = t.palette;
        let n = self.times.len();
        let mut action = TimelineAction::None;
        let mut stacked = false;
        let row = ui.vertical(|ui| {
            ui.horizontal(|ui| {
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
                let icon = if *self.playing {
                    icons::PAUSE
                } else {
                    icons::PLAY
                };
                // disabled: a plain control, its icon muted, unfaded (a faded accent reads on
                // neither theme's panel)
                let mut painter = ui.painter().clone();
                let (fill, line, ink) = if ui.is_enabled() {
                    let fill = p.accent.lerp_to_gamma(egui::Color32::WHITE, 0.08 * hover);
                    (fill, egui::Stroke::NONE, p.on_accent)
                } else {
                    painter.set_opacity(1.0);
                    (p.control, egui::Stroke::new(1.0, p.line), p.muted)
                };
                let radius = rect.width() / 2.0 - 1.0;
                painter.circle(rect.center(), radius, fill, line);
                painter.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    icon,
                    FontId::proportional(13.0),
                    ink,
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
                let speed = match self.pace {
                    Some(pace) => format!("Playback speed: {pace}"),
                    None => "Playback speed".to_owned(),
                };
                if r.on_hover_text(speed).clicked() {
                    let i = SPEEDS.iter().position(|s| *s >= *self.speed).unwrap_or(2);
                    *self.speed = SPEEDS[(i + 1) % SPEEDS.len()];
                    action = TimelineAction::Speed;
                }
                ui.add_space(10.0);

                // the time, right aligned: reserve its width first
                let last = self.times.last().copied().unwrap_or(0.0);
                let now = self.times.get(*self.current).copied().unwrap_or(0.0);
                let with_unit = |v: String| {
                    if self.unit.is_empty() {
                        v
                    } else {
                        format!("{v} {}", self.unit)
                    }
                };
                let value = with_unit(format!("{now:.1}"));
                let total = format!(" / {}", with_unit(format_value(last as f32)));
                let font = FontId::monospace(t.text.body);
                let value_width = galley(ui, &value, font.clone(), p.text, weight::SEMIBOLD)
                    .size()
                    .x;
                let total_width = galley(ui, &total, font, p.muted, weight::REGULAR).size().x;
                let whole = value_width + total_width + 8.0;
                // a phone's row: the time whole beside the buttons, the rail on a row of its own
                // under them, so that neither is cut short
                stacked = ui.available_width() - 12.0 - whole < STACK_RAIL;
                if stacked {
                    let show_total = whole <= ui.available_width();
                    let width = ui.available_width();
                    self.time_label(ui, width, &value, &total, show_total);
                    return;
                }
                // the time keeps a steady width while the rail beside it stays long
                let steady = STEADY_TIME.max(whole);
                let label_width = if ui.available_width() - 12.0 - steady >= STEADY_RAIL {
                    steady
                } else {
                    whole
                };
                // (the rail, the row's spacing after it, the gap and the time fill the row)
                let between = 12.0 + ui.spacing().item_spacing.x;
                let track_width = (ui.available_width() - label_width - between).max(MIN_RAIL);
                places[1] = self.rail(ui, track_width, &mut action);
                ui.add_space(12.0);
                self.time_label(ui, label_width, &value, &total, true);
            });
            if stacked {
                ui.horizontal(|ui| {
                    let width = ui.available_width();
                    places[1] = self.rail(ui, width, &mut action);
                });
            }
        });
        if ui.input(|i| i.key_pressed(egui::Key::Space)) && ui.memory(|m| m.focused().is_none()) {
            *self.playing = !*self.playing;
            action = TimelineAction::PlayToggled;
        }
        (row.response, action, places)
    }
}

impl Timeline<'_> {
    /// The rail, `width` wide: the times resident, the labelled times, the play head; scrubbed
    /// by dragging or clicking (to the nearest output time), stepped by the arrows; where it is.
    fn rail(&mut self, ui: &mut Ui, width: f32, action: &mut TimelineAction) -> Rect {
        let t = theme_in(ui);
        let p = t.palette;
        let n = self.times.len();
        let now = self.times.get(*self.current).copied().unwrap_or(0.0);
        let (rect, mut track) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click_and_drag());
        let rail =
            Rect::from_min_size(pos2(rect.left(), rect.top() + 8.0), vec2(rect.width(), 4.0));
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
                *action = TimelineAction::Seek;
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
                *action = TimelineAction::Seek;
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
                    Rect::from_min_max(pos2(x, rail.top()), pos2((x + 3.0).min(b), rail.bottom())),
                    CornerRadius::ZERO,
                    with_alpha(p.muted, 0.45),
                );
                x += 6.0;
            }
        }
        let font = FontId::proportional(t.text.caption);
        let width_of = |text: &str| {
            galley(ui, text, font.clone(), p.muted, weight::REGULAR)
                .size()
                .x
        };
        for label in time_labels(self.times, self.unit, rail.width(), &width_of) {
            let g = galley(ui, &label.text, font.clone(), p.muted, weight::REGULAR);
            painter.galley(
                pos2(rail.left() + label.left, rail.bottom() + 5.0),
                g,
                p.muted,
            );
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
        rail
    }

    /// The time shown, `value`, and after it the last time, `total` (where `show_total`), at
    /// the right of a place `width` wide; named for assistive technology as it reads.
    fn time_label(&self, ui: &mut Ui, width: f32, value: &str, total: &str, show_total: bool) {
        let t = theme_in(ui);
        let p = t.palette;
        let font = FontId::monospace(t.text.body);
        let value_g = galley(ui, value, font.clone(), p.text, weight::SEMIBOLD);
        let total_g = galley(ui, total, font, p.muted, weight::REGULAR);
        let (rect, response) = ui.allocate_exact_size(vec2(width, t.sizes.control), Sense::hover());
        let said = if show_total {
            format!("{value}{total}")
        } else {
            value.to_owned()
        };
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &said));
        let y = rect.center().y - value_g.size().y / 2.0;
        let total_width = if show_total { total_g.size().x } else { 0.0 };
        let x = rect.right() - value_g.size().x - total_width;
        let value_width = value_g.size().x;
        ui.painter().galley(pos2(x, y), value_g, p.text);
        if show_total {
            ui.painter()
                .galley(pos2(x + value_width, y), total_g, p.muted);
        }
    }
}

/// A time labelled under the timeline's rail: its text and where it lies from the rail's left
/// end.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeLabel {
    /// Its text: the time, and the unit after the last.
    pub text: String,
    /// Its left edge from the rail's left end, points.
    pub left: f32,
    /// Its width, points.
    pub width: f32,
}

/// The times labelled under a rail `rail` points long over the output times `times` (in
/// `unit`), each label `width_of` its text wide. The rail spaces the output times evenly (it is
/// scrubbed by them), so the labels are output times too: every `stride`-th, the stride the
/// least of 1, 2 or 5 times a power of ten whose labels keep [`LABEL_GAP`] apart, and the last
/// time with its unit, any which would crowd the one before it or the last left out. At uneven
/// steps they never pile up (as round values placed among the times would, where the times are
/// sparse).
pub fn time_labels(
    times: &[f64],
    unit: &str,
    rail: f32,
    width_of: &dyn Fn(&str) -> f32,
) -> Vec<TimeLabel> {
    let n = times.len();
    if n == 0 {
        return Vec::new();
    }
    let text = |k: usize| {
        let v = format_value(times[k] as f32);
        if k + 1 == n && !unit.is_empty() {
            format!("{v} {unit}")
        } else {
            v
        }
    };
    let pitch = if n > 1 { rail / (n - 1) as f32 } else { 0.0 };
    let label = |k: usize| {
        let text = text(k);
        let width = width_of(&text);
        let centre = k as f32 * pitch;
        TimeLabel {
            left: (centre - width / 2.0).clamp(0.0, (rail - width).max(0.0)),
            width,
            text,
        }
    };
    let last = label(n - 1);
    if n == 1 {
        return vec![last];
    }
    // the least stride whose labels keep apart
    let widest = (0..n - 1)
        .map(|k| width_of(&text(k)))
        .fold(0.0f32, f32::max);
    let need = (widest + LABEL_GAP) / pitch.max(1e-3);
    let stride = [1usize, 2, 5]
        .into_iter()
        .flat_map(|m| (0..6).map(move |e| m * 10usize.pow(e)))
        .filter(|&s| s as f32 >= need)
        .min()
        .unwrap_or(n);
    // each apart from the one before it (the first, held at the rail's left end, may stand
    // closer to the second than their centres are) and from the last
    let mut out: Vec<TimeLabel> = Vec::new();
    for l in (0..n - 1).step_by(stride).map(label) {
        let after = out
            .last()
            .is_none_or(|p| p.left + p.width + LABEL_GAP <= l.left);
        if after && l.left + l.width + LABEL_GAP <= last.left {
            out.push(l);
        }
    }
    out.push(last);
    out
}

/// The least gap between two labels of the timeline, points.
const LABEL_GAP: f32 = 16.0;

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

//! The time of a study: numbers in s, read in minutes or hours too, and its outputs, filled in at
//! equal steps or typed.

use std::sync::LazyLock;

use egui::{Button, Ui};
use serde_json::{Value, json};
use voxstrata_doc::builder::units::matches;
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::form::{Field, FormEdit, control_width};
use voxstrata_ui::widgets::{off_because, segmented};

use super::{BuilderEditors, notes_inside, plain_number};
use crate::run_panel::grouped;

/// The times of a study.
const TIMES: [&str; 3] = ["/time/end", "/time/dt", OUTPUT];

/// One of its outputs.
const OUTPUT: &str = "/time/outputs/*";

/// The outputs.
pub(super) const OUTPUTS: &str = "/time/outputs";

/// The most outputs that are filled in at once.
const MAX_FILLED: u64 = 10_000;

/// The schema of the step between two outputs, which is no value of the study.
static STEP: LazyLock<Value> = LazyLock::new(|| {
    json!({
        "type": "number",
        "description": "The time between two outputs. It fills the list, and is not kept in the \
                        study.",
    })
});

/// The unit the times are read in beside s, which they are typed and written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TimeUnit {
    /// No other.
    #[default]
    S,
    Min,
    H,
}

impl TimeUnit {
    const ALL: [TimeUnit; 3] = [TimeUnit::S, TimeUnit::Min, TimeUnit::H];

    /// The one that suits a study of `end` s.
    pub(crate) fn of(end: Option<f64>) -> TimeUnit {
        match end {
            Some(end) if end >= 3600.0 => TimeUnit::H,
            Some(end) if end >= 60.0 => TimeUnit::Min,
            _ => TimeUnit::S,
        }
    }

    fn name(self) -> &'static str {
        match self {
            TimeUnit::S => "s",
            TimeUnit::Min => "min",
            TimeUnit::H => "h",
        }
    }

    /// `seconds` in this unit, to four digits.
    fn read(self, seconds: f64) -> String {
        four_digits(match self {
            TimeUnit::S => seconds,
            TimeUnit::Min => seconds / 60.0,
            TimeUnit::H => seconds / 3600.0,
        })
    }
}

/// `value` rounded to four digits, all of a longer whole part; a small one to three, with a
/// power of ten.
fn four_digits(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return plain_number(value).to_string();
    }
    if value.abs() < 1e-3 {
        let text = format!("{value:.2e}");
        let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
        let digits = digits.trim_end_matches('0').trim_end_matches('.');
        return format!("{digits}e{power}");
    }
    let whole = value.abs().log10().floor() as i32 + 1;
    let decimals = (4 - whole).max(0) as usize;
    let rounded: f64 = format!("{value:.decimals$}").parse().unwrap_or(value);
    plain_number(rounded).to_string()
}

/// Draws the choice of the unit the times are read in, which ends `side` before the right edge, as
/// the controls under it; the one chosen just now.
pub(crate) fn unit_switch(ui: &mut Ui, shown: TimeUnit, side: f32) -> Option<TimeUnit> {
    let t = theme_in(ui);
    let mut chosen = TimeUnit::ALL
        .iter()
        .position(|unit| *unit == shown)
        .unwrap_or(0);
    let names = TimeUnit::ALL.map(TimeUnit::name);
    let room = ui.available_width();
    let label = |ui: &mut Ui| {
        ui.label(egui::RichText::new("read in").color(t.palette.muted));
    };
    let width = control_width(room);
    let response = match width {
        Some(width) => ui.horizontal(|ui| {
            ui.set_min_height(t.sizes.control);
            let left = ui.cursor().left();
            label(ui);
            ui.add_space(left + room - side - width - ui.cursor().left());
            segmented(ui, &mut chosen, &names, Some(width))
        }),
        None => ui.vertical(|ui| {
            label(ui);
            segmented(ui, &mut chosen, &names, Some(room - side))
        }),
    }
    .inner;
    let response = response.on_hover_text("Times are typed and written in s.");
    ui.add_space(4.0);
    response.changed().then(|| TimeUnit::ALL[chosen])
}

/// Outputs at equal steps from 0, and at the end.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fill {
    every: f64,
    /// How many whole steps there are before the end, with the one at 0.
    before_end: u64,
    /// The time from the last of these to the end, where that is no whole step.
    rest: Option<f64>,
}

/// The outputs every `every` s to the `end`, or why there are none. No list is made for it.
fn fill(end: Option<f64>, every: f64) -> Result<Fill, String> {
    let Some(end) = end.filter(|end| *end > 0.0) else {
        return Err("Give an end of more than 0 s first.".into());
    };
    if every <= 0.0 {
        return Err("The step has to be more than 0.".into());
    }
    let steps = end / every;
    let nearest = steps.round();
    // (0.1 goes into 0.3 three times, whatever is left of it in a computer's numbers)
    let whole = nearest >= 1.0 && (steps - nearest).abs() <= 1e-9 * nearest;
    let before_end = if whole { nearest } else { steps.floor() + 1.0 };
    let count = before_end + 1.0;
    let most = grouped(MAX_FILLED);
    if count > MAX_FILLED as f64 {
        let count = match count < 1e15 {
            true => grouped(count as u64),
            false => format!("more than {}", grouped(1_000_000_000_000_000)),
        };
        return Err(format!(
            "These would be {count} outputs, and at most {most} are filled in."
        ));
    }
    let before_end = before_end as u64;
    let last = rounded_like(every, (before_end - 1) as f64 * every);
    Ok(Fill {
        every,
        before_end,
        rest: (!whole).then(|| {
            let decimals = decimals(end).max(decimals(every));
            rounded(end - last, decimals)
        }),
    })
}

/// `value`, a multiple of `step`, with the decimals of `step`.
fn rounded_like(step: f64, value: f64) -> f64 {
    rounded(value, decimals(step))
}

/// The decimals of `number` as it is written.
fn decimals(number: f64) -> usize {
    let text = number.to_string();
    let decimals = text.split_once('.');
    decimals.map_or(0, |(_, decimals)| decimals.len())
}

/// `value` with `decimals` decimals.
fn rounded(value: f64, decimals: usize) -> f64 {
    format!("{value:.decimals$}").parse().unwrap_or(value)
}

impl Fill {
    fn words(&self, end: f64) -> String {
        let count = grouped(self.before_end + 1);
        let end = plain_number(end);
        match self.rest {
            None => format!("{count} outputs from 0 s, the last at {end} s."),
            Some(rest) => {
                let rest = plain_number(rest);
                format!(
                    "{count} outputs from 0 s, the last at {end} s, {rest} s after the one before."
                )
            }
        }
    }

    /// The outputs, the last of them the `end` as it is written. Each is a multiple of the step: a
    /// sum would drift.
    fn outputs(&self, end: Value) -> Value {
        let before = (0..self.before_end).map(|k| {
            let time = rounded_like(self.every, k as f64 * self.every);
            plain_number(time)
        });
        before.chain([end]).collect()
    }
}

impl BuilderEditors<'_> {
    /// The time in `field` read in the unit chosen; the empty text for one that is not given.
    /// `None` for what is no time, and where the unit is s.
    pub(super) fn time_read(&self, field: &Field<'_>) -> Option<String> {
        let is_time = TIMES.iter().any(|place| matches(place, &field.pointer));
        if !is_time || self.time_unit == TimeUnit::S {
            return None;
        }
        let Some(seconds) = field.value.and_then(Value::as_f64) else {
            return Some(String::new());
        };
        let read = self.time_unit.read(seconds);
        // (the names of the columns say the unit of the outputs)
        Some(match matches(OUTPUT, &field.pointer) {
            true => read,
            false => format!("{read} {}", self.time_unit.name()),
        })
    }

    /// Draws the outputs, under the form's heading of them: what fills them at equal steps, and the
    /// list. (When they are sorted is the builder's: `builder/order.rs`.)
    pub(super) fn outputs(&mut self, ui: &mut Ui, field: &Field<'_>) -> Vec<FormEdit> {
        let mut edits = Vec::new();
        if !field.read_only {
            edits.extend(self.fill_row(ui, field));
        }
        let mut place = field.at();
        if self.time_unit != TimeUnit::S {
            place = place.table(["time, s".into(), format!("time, {}", self.time_unit.name())]);
        }
        let notes = notes_inside(field);
        let out = field.fresh(ui, |ui| self.form(ui, field, place, &notes));
        self.focused = out.focused.or(self.focused.take());
        edits.extend(out.edits);
        edits
    }

    /// The outputs where the study has none: the list is begun, or filled at once. `None` where they
    /// are there, and where nothing is edited.
    pub(super) fn no_outputs(&self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        if field.read_only || field.value.is_some_and(|value| !value.is_null()) {
            return None;
        }
        let muted = theme_in(ui).palette.muted;
        // (a null is not removed but replaced)
        let mut row = field.clone();
        row.required = true;
        let (add, _) = row.row(ui, |ui| {
            let add = ui.button("Add");
            add.ctx.accesskit_node_builder(add.id, |node| {
                node.set_label(format!("Add {}", field.title));
            });
            field.shown_at(ui, &add);
            ui.add_space(4.0);
            ui.label(egui::RichText::new("missing").color(muted));
            add.clicked()
        });
        let begun = add.then(|| field.give(json!([])));
        let filled = field.indented(ui, |ui| self.fill_row(ui, field));
        Some(begun.or(filled).into_iter().collect())
    }

    /// The row that fills the outputs, with what it would do said under it.
    fn fill_row(&self, ui: &mut Ui, field: &Field<'_>) -> Option<FormEdit> {
        let id = ui.make_persistent_id(("every", &field.pointer));
        let every: Option<Value> = ui.data(|d| d.get_temp(id));
        let time = self.doc.value(self.part).get("time")?;
        let end = time.get("end").filter(|end| end.is_number());
        let mut row = field.clone();
        row.schema = &STEP;
        row.value = every.as_ref();
        row.pointer = format!("{}/every", field.pointer);
        row.name = "every".into();
        row.title = format!("{} every", field.title);
        row.unit = Some("s");
        row.required = every.is_some();
        row.notes.clear();
        row.reveal = None;
        let end_s = end.and_then(Value::as_f64);
        let ((number, plan, pressed), _) = row.row(ui, |ui| {
            let button = 52.0;
            let room = ui.available_width() - button - ui.spacing().item_spacing.x;
            let height = ui.available_height();
            let number = ui
                .allocate_ui(egui::vec2(room, height), |ui| {
                    ui.set_width(room);
                    row.number(ui)
                })
                .inner;
            // (of the text in the box as it is, and not of the last number it was)
            let step = number.now.as_ref().and_then(serde_json::Number::as_f64);
            let plan = step.map(|every| fill(end_s, every));
            let on = matches!(plan, Some(Ok(_)));
            let fill = Button::new("Fill").min_size(egui::vec2(button, height));
            let response = ui.add_enabled(on, fill);
            response.ctx.accesskit_node_builder(response.id, |node| {
                node.set_label("Fill the outputs");
            });
            let response = match on {
                true => response.on_hover_text("Put these outputs in place of those there are"),
                false => off_because(response, "Give a step that fills them first."),
            };
            (number, plan, response.clicked())
        });
        if let Some(half) = &number.half {
            row.say(ui, half);
        }
        if let Some(FormEdit::Set(_, step) | FormEdit::Insert(_, _, step)) = number.edit {
            ui.data_mut(|d| d.insert_temp(id, step));
            ui.ctx().request_repaint();
        }
        match (plan, end) {
            (Some(Ok(plan)), Some(end)) => {
                row.tell(ui, &plan.words(end_s.unwrap_or_default()));
                if pressed {
                    field.forget(ui);
                    return Some(field.give(plan.outputs(end.clone())));
                }
            }
            (Some(Err(why)), _) => row.say(ui, &why),
            _ if number.half.is_some() => {}
            _ => row.tell(ui, "Fills the list at equal steps, from 0 to the end."),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(end: f64, every: f64) -> Vec<f64> {
        let outputs = fill(Some(end), every).unwrap().outputs(json!(end));
        let outputs = outputs.as_array().unwrap().iter();
        outputs.map(|time| time.as_f64().unwrap()).collect()
    }

    #[test]
    fn outputs_go_up_in_multiples_and_end_at_the_end() {
        assert_eq!(filled(20.0, 5.0), [0.0, 5.0, 10.0, 15.0, 20.0]);
        assert_eq!(filled(22.0, 5.0), [0.0, 5.0, 10.0, 15.0, 20.0, 22.0]);
        assert_eq!(filled(3.0, 5.0), [0.0, 3.0]);
        assert_eq!(filled(0.3, 0.1), [0.0, 0.1, 0.2, 0.3]);
        assert_eq!(filled(1e-3, 2.5e-4), [0.0, 2.5e-4, 5e-4, 7.5e-4, 1e-3]);
        for (end, every) in [(999.9, 0.1), (1.0, 1.0 / 3.0), (7.0, 0.7), (1e6, 333.3)] {
            let times = filled(end, every);
            assert!(times.is_sorted_by(|a, b| a < b), "{end} by {every}");
            assert_eq!(times.last(), Some(&end));
        }
    }

    #[test]
    fn as_many_as_are_filled_in_at_most_are_counted_before_there_is_a_list() {
        assert!(fill(Some(9_999.0), 1.0).is_ok());
        let count = |end, every| fill(Some(end), every).unwrap_err();
        assert!(count(10_000.0, 1.0).contains(" 10,001 outputs"));
        assert!(count(9_999.5, 1.0).contains(" 10,001 outputs"));
        assert!(count(1e300, 1e-300).contains("more than 1,000,000,000,000,000 "));
        assert!(fill(None, 1.0).is_err());
        assert!(fill(Some(0.0), 1.0).is_err());
    }

    #[test]
    fn a_time_is_read_to_four_digits() {
        assert_eq!(TimeUnit::H.read(5400.0), "1.5");
        assert_eq!(TimeUnit::H.read(30.0), "0.008333");
        assert_eq!(TimeUnit::H.read(0.25), "6.94e-5");
        assert_eq!(TimeUnit::Min.read(0.0006), "1e-5");
        assert_eq!(TimeUnit::Min.read(0.0), "0");
        assert_eq!(TimeUnit::Min.read(1e7), "166667");
        let units = [59.0, 60.0, 3599.0, 3600.0].map(|end| TimeUnit::of(Some(end)));
        let [s, min, h] = TimeUnit::ALL;
        assert_eq!(units, [s, min, min, h]);
    }
}

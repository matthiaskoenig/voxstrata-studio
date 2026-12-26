//! A coefficient: a constant, or a function of a map of the scene, given by a table of points.

use std::sync::Arc;

use egui::{RichText, Ui};
use serde_json::{Value, json};
use voxstrata_doc::builder::facts::MapFact;
use voxstrata_doc::builder::units::unit;
use voxstrata_doc::command::Part;
use voxstrata_ui::widgets::form::{
    Choice, ChoiceBox, Field, FormEdit, FormNote, NumberEdit, one_line, unit_text,
};

use super::tag::maps;
use super::{BuilderEditors, notes_inside, plain_number};

const CONSTANT: &str = "Constant";
const FROM_MAP: &str = "From a map";

/// The width of the box that switches, beside a number, points.
const SWITCH: f32 = 28.0;

/// The most points of equal first values, and of those outside the map, that are marked: each is a
/// message of the table.
const MAX_MARKED: usize = 200;

/// What the row of a coefficient says is to be done.
#[derive(Default)]
struct Said {
    number: NumberEdit,
    /// Whether it is to be a table (else a constant).
    table: Option<bool>,
}

impl BuilderEditors<'_> {
    /// Draws a coefficient: its row, with the number of a constant and the box that switches, and
    /// under it the table of one from a map.
    pub(super) fn coefficient(&mut self, ui: &mut Ui, field: &Field<'_>) -> Vec<FormEdit> {
        let table = field.value.filter(|value| value.is_object());
        let maps = maps(self.doc.value(Part::Scene));
        // (what is said of places in the table, or is to be shown there, is the form's of it)
        let mut own = field.clone();
        if table.is_some() {
            own.notes.retain(|note| note.pointer == field.pointer);
            own.reveal = own.reveal.filter(|place| *place == field.pointer);
        }
        let (said, remove) = own.row(ui, |ui| own_row(ui, &own, table.is_some(), &maps));
        if let Some(half) = &said.number.half {
            own.say(ui, half);
        }
        let mut edits: Vec<FormEdit> = said.number.edit.into_iter().chain(remove).collect();
        if said.table.is_some() {
            field.forget(ui);
        }
        match said.table {
            Some(true) => {
                if let Some(map) = maps.first() {
                    let table = same_everywhere(
                        field,
                        map,
                        // (a table begins with two finite numbers)
                        self.facts
                            .maps
                            .get(*map)
                            .and_then(MapFact::values)
                            .filter(|ends| ends.iter().all(|end| end.is_finite())),
                    );
                    edits.push(field.give(table));
                }
            }
            Some(false) => edits.push(match table.and_then(|table| first_output(table)) {
                Some(number) => field.give(number.clone()),
                // there is no number to keep: it is missing until one is typed
                None => FormEdit::Remove(field.pointer.clone()),
            }),
            None => {}
        }
        if let Some(said) = table.and_then(|table| self.said_of_map(table["map"].as_str()?)) {
            field.tell(ui, &said);
        }
        if table.is_some()
            && let Some(schema) = table_schema(field.schema)
        {
            let mut of_table = field.clone();
            of_table.schema = schema;
            let notes = notes_inside(field);
            let out = field.indented(ui, |ui| self.form(ui, &of_table, field.at(), &notes));
            edits.extend(out.edits);
        }
        edits
    }

    /// What there is to say of the values of the map `id`; none of one whose values nobody reads, as
    /// the zonation that the lobules give.
    fn said_of_map(&self, id: &str) -> Option<String> {
        let name = one_line(id);
        Some(match self.facts.maps.get(id)? {
            MapFact::Reading => format!("The map {name} is being read."),
            MapFact::Empty => format!("No pixel of the map {name} has a value."),
            MapFact::Failed => {
                format!("The map {name} cannot be read, so its range is not known.")
            }
            MapFact::Range(range) => {
                let [least, most] = Ends::of(*range).words();
                format!("The map {name} goes from {least} to {most}.")
            }
        })
    }

    /// The range of the map of the points at `pointer`, where it is known.
    fn range_of(&self, pointer: &str) -> Option<[f64; 2]> {
        let (coefficient, _) = pointer.rsplit_once('/')?;
        let table = self.doc.value(self.part).pointer(coefficient)?;
        self.facts.maps.get(table["map"].as_str()?)?.values()
    }

    /// Draws the points of a table, under the form's heading of them. Those of the same first value
    /// are marked, and those outside the range of the map. (When they are sorted is the builder's:
    /// `builder/order.rs`.)
    pub(super) fn points(&mut self, ui: &mut Ui, field: &Field<'_>) -> Vec<FormEdit> {
        let points = field.value.and_then(Value::as_array).map_or(&[][..], |v| v);
        let range = self.range_of(&field.pointer);
        // the points that are marked, of a revision and a range
        let id = ui.make_persistent_id(("marked", &field.pointer));
        let of = (self.doc.revision(), range);
        let kept: Option<(Of, Marked)> = ui.data(|d| d.get_temp(id));
        let marked = match kept {
            Some((kept, marked)) if kept == of => marked,
            _ => {
                let marked = Marked {
                    equal: equal_firsts(points).into(),
                    outside: range.map_or([].into(), |range| outside(points, range).into()),
                };
                ui.data_mut(|d| d.insert_temp(id, (of, marked.clone())));
                marked
            }
        };
        let mut notes = notes_inside(field);
        notes.extend(marked.equal.iter().map(|(i, other)| FormNote {
            pointer: format!("{}/{i}/0", field.pointer),
            error: true,
            text: format!("The same first value as point {}.", other + 1),
        }));
        if let Some(range) = range {
            let [least, most] = Ends::of(range).words();
            // (the number of its last pixel is taken there: no error, but seldom meant)
            let text = format!("Outside the map, which goes from {least} to {most}.");
            notes.extend(marked.outside.iter().map(|i| FormNote {
                pointer: format!("{}/{i}/0", field.pointer),
                error: false,
                text: text.clone(),
            }));
        }
        let place = field.at().table(self.columns(&field.pointer));
        let out = self.form(ui, field, place, &notes);
        self.focused = out.focused.or(self.focused.take());
        out.edits
    }

    /// What the two numbers of a point are, for the points at `pointer`.
    fn columns(&self, pointer: &str) -> [String; 2] {
        let coefficient = pointer.rsplit_once('/').map_or("", |(outer, _)| outer);
        let name = coefficient.rsplit('/').next().unwrap_or_default();
        let table = self.doc.value(self.part).pointer(coefficient);
        let map = table.and_then(|table| table["map"].as_str());
        let map = map.filter(|map| !map.is_empty()).unwrap_or("map value");
        let output = match unit(self.part, coefficient) {
            Some(unit) if !unit.is_empty() => format!("{name}, {}", unit_text(unit)),
            _ => name.into(),
        };
        [map.into(), output]
    }
}

/// The controls of the row of a coefficient.
fn own_row(ui: &mut Ui, field: &Field<'_>, table: bool, maps: &[&str]) -> Said {
    let mut said = Said::default();
    let width = ui.available_width();
    if field.read_only {
        if table {
            ui.add_space(6.0);
            ui.label(FROM_MAP);
        } else {
            said.number = field.number(ui);
        }
        return said;
    }
    if !table {
        let gap = ui.spacing().item_spacing.x;
        ui.scope(|ui| {
            ui.set_max_width(width - SWITCH - gap);
            said.number = field.number(ui);
        });
    }
    let no_map = "The scene has no map. Add one to the scene first.";
    let options = [
        Choice {
            name: CONSTANT.into(),
            description: Some("One number everywhere.".into()),
            ..Choice::default()
        },
        Choice {
            name: FROM_MAP.into(),
            description: Some("A table of the values of a map, and the number at each.".into()),
            off: (!table && maps.is_empty()).then(|| no_map.into()),
            ..Choice::default()
        },
    ];
    let (response, chosen) = ChoiceBox {
        salt: ui.make_persistent_id(("how", &field.pointer)),
        name: &format!("How {} is given", field.title),
        shown: RichText::new(if table { FROM_MAP } else { "" }),
        wrong: false,
        width: if table { width } else { SWITCH },
        chosen: Some(usize::from(table)),
    }
    .show(ui, options.len(), |i| options[i].clone());
    if table {
        field.shown_at(ui, &response);
    }
    let response = response.on_hover_text("Constant, or from a map");
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_value(if table { FROM_MAP } else { CONSTANT });
    });
    said.table = chosen.map(|i| i == 1).filter(|chosen| *chosen != table);
    said
}

/// The schema of the table among those of a coefficient.
fn table_schema(schema: &Value) -> Option<&Value> {
    let schemas = schema["anyOf"].as_array()?;
    schemas.iter().find(|schema| schema["type"] == "object")
}

/// A table over `map` that gives the constant there is, or the one that is taken without a value,
/// or one that is allowed, at both ends of the map's `range`.
fn same_everywhere(field: &Field<'_>, map: &str, range: Option<[f64; 2]>) -> Value {
    let given = field.value.filter(|value| value.is_number()).cloned();
    let default = || field.schema["default"].as_f64().map(plain_number);
    // (0 is refused where a number has to be more than it)
    let positive = || {
        let mut schemas = field.schema["anyOf"].as_array().into_iter().flatten();
        schemas.any(|schema| schema["exclusiveMinimum"] == 0)
    };
    let constant = given.or_else(default);
    let constant = constant.unwrap_or_else(|| json!(i32::from(positive())));
    let [least, most] = range
        .filter(|[a, b]| a < b)
        .map_or([0.0, 1.0], |range| Ends::of(range).numbers());
    let point = |at| json!([plain_number(at), constant]);
    json!({"map": map, "points": [point(least), point(most)]})
}

/// What the first point of `table` gives.
fn first_output(table: &Value) -> Option<&Value> {
    table.pointer("/points/0/1").filter(|v| v.is_number())
}

/// The points that have the first value of another: each with one of these.
fn equal_firsts(points: &[Value]) -> Vec<(usize, usize)> {
    let firsts = points.iter().enumerate();
    let mut firsts: Vec<(f64, usize)> = firsts
        .filter_map(|(i, point)| Some((point[0].as_f64()?, i)))
        .collect();
    firsts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut equal = Vec::new();
    for (at, (first, i)) in firsts.iter().enumerate() {
        let same = |other: Option<&(f64, usize)>| other.filter(|o| o.0 == *first).map(|o| o.1);
        let next = same(firsts.get(at + 1));
        let before = at.checked_sub(1).and_then(|at| same(firsts.get(at)));
        equal.extend(next.or(before).map(|other| (*i, other)));
    }
    equal.sort_unstable();
    equal.truncate(MAX_MARKED);
    equal
}

/// The ends of the range of a map as they are said and compared: to a thousandth of it at least, so
/// that a point is outside of what is read there, and 0.1 is the 0.1 of a map of 32 bit numbers.
#[derive(Clone, Copy)]
struct Ends {
    range: [f64; 2],
    /// The place of the last digit, as a power of ten.
    last: i32,
}

impl Ends {
    fn of(range: [f64; 2]) -> Ends {
        let [least, most] = range;
        // (one value everywhere: to a thousandth of that; an infinite end: of the other one)
        let size = [most - least, most.abs(), least.abs(), 1.0];
        let size = size
            .into_iter()
            .find(|size| *size > 0.0 && size.is_finite());
        let last = size.map_or(0, |size| size.log10().floor() as i32 - 3);
        Ends { range, last }
    }

    /// `v` in units of the last digit.
    fn rounded(self, v: f64) -> f64 {
        // (both ways exact as far as a power of ten is)
        match self.last {
            last if last < 0 => (v * 10f64.powi(-last)).round(),
            last => (v / 10f64.powi(last)).round(),
        }
    }

    fn is_outside(self, v: f64) -> bool {
        let [least, most] = self.range.map(|v| self.rounded(v));
        self.rounded(v) < least || self.rounded(v) > most
    }

    /// The two numbers to that digit.
    fn numbers(self) -> [f64; 2] {
        let words = self.words();
        // (a word is a number)
        std::array::from_fn(|i| words[i].parse().unwrap_or(self.range[i]))
    }

    fn words(self) -> [String; 2] {
        self.range.map(|v| {
            if v.is_infinite() {
                return if v > 0.0 { "infinity" } else { "-infinity" }.into();
            }
            if self.rounded(v) == 0.0 {
                return "0".into();
            }
            let first = v.abs().log10().floor() as i32;
            if first >= 6 || self.last < -8 {
                let digits = (first - self.last).max(0) as usize;
                let text = format!("{v:.digits$e}");
                // (1.50e7 is 1.5e7)
                return text
                    .split_once('e')
                    .map_or(text.clone(), |(number, power)| {
                        format!("{}e{power}", without_zeros(number))
                    });
            }
            let digits = (-self.last).max(0) as usize;
            without_zeros(&format!("{v:.digits$}")).to_owned()
        })
    }
}

/// `number` without the zeros at the end of its decimals.
fn without_zeros(number: &str) -> &str {
    match number.contains('.') {
        true => number.trim_end_matches('0').trim_end_matches('.'),
        false => number,
    }
}

/// The points whose first value is not within `range`.
fn outside(points: &[Value], range: [f64; 2]) -> Vec<usize> {
    let ends = Ends::of(range);
    let firsts = points.iter().map(|point| point[0].as_f64());
    let is_outside = |first: Option<f64>| first.is_some_and(|first| ends.is_outside(first));
    let outside = firsts.enumerate().filter(|(_, first)| is_outside(*first));
    outside.map(|(i, _)| i).take(MAX_MARKED).collect()
}

/// What the points marked are of: the revision, and the range of the map.
type Of = (u64, Option<[f64; 2]>);

/// The points that are marked.
#[derive(Clone)]
struct Marked {
    /// Those of equal first values, each with one it is equal to.
    equal: Arc<[(usize, usize)]>,
    /// Those outside the map.
    outside: Arc<[usize]>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(firsts: &[f64]) -> Vec<Value> {
        firsts.iter().map(|first| json!([first, 1])).collect()
    }

    #[test]
    fn a_point_outside_the_map_is_found() {
        let of = |firsts: &[f64], range| outside(&points(firsts), range);
        assert_eq!(of(&[-1.0, 0.0, 0.5, 1.0, 1.5], [0.0, 1.0]), [0, 4]);
        // the numbers of a map of float32 are not quite those that are typed
        let map = [0.1f32, 0.7].map(f64::from);
        assert!(of(&[0.1, 0.7], map).is_empty());
        assert_eq!(of(&[0.098, 0.702], map), [0, 1]);
        assert!(outside(&[json!("x"), json!([null, 1])], map).is_empty());
        assert_eq!(of(&[9.0; 1000], map).len(), MAX_MARKED);
    }

    fn is_outside_of(v: f64, range: [f64; 2]) -> bool {
        Ends::of(range).is_outside(v)
    }

    /// What is said of a range tells why a point is outside it.
    #[test]
    fn the_ends_of_a_range_are_said_to_the_digits_that_matter() {
        let said = |least: f64, most: f64| Ends::of([least, most]).words().join(" to ");
        assert_eq!(said(0.0, 23.0), "0 to 23");
        assert_eq!(said(0.1f32.into(), 0.699_98), "0.1 to 0.7");
        assert_eq!(said(1000.2, 1000.9), "1000.2 to 1000.9");
        assert_eq!(said(-1.5e7, 2e7), "-1.5e7 to 2e7");
        assert_eq!(said(1e-12, 2.5e-12), "1e-12 to 2.5e-12");
        assert_eq!(said(5.0, 5.0), "5 to 5");
        assert_eq!(said(0.0, 0.0), "0 to 0");
        assert_eq!(said(0.0, 4998.0), "0 to 4998");
        assert_eq!(said(f64::NEG_INFINITY, 2.5), "-infinity to 2.5");
        assert_eq!(said(1.0, f64::INFINITY), "1 to infinity");
        // (where one end is infinite the other gives the digits: a small one is not 0)
        assert_eq!(said(0.00001, f64::INFINITY), "0.00001 to infinity");
        assert_eq!(said(f64::NEG_INFINITY, -2.5e-7), "-infinity to -2.5e-7");
        assert!(is_outside_of(0.000_001, [0.00001, f64::INFINITY]));
        let _ = said(-f64::MAX, f64::MAX);
        let is_outside = is_outside_of;
        assert!(!is_outside(0.7, [0.1, 0.699_98]));
        assert!(is_outside(1000.1, [1000.2, 1000.9]));
        // (a run samples infinite values, which are beyond every point)
        assert!(!is_outside(1e300, [1.0, f64::INFINITY]) && is_outside(0.9, [1.0, f64::INFINITY]));
        assert!(!is_outside(5.0, [5.0; 2]) && is_outside(5.1, [5.0; 2]));
    }

    /// A table begins with the ends as they are said, not with all digits of a 32 bit number.
    #[test]
    fn a_table_begins_with_short_numbers() {
        let numbers = |least, most| Ends::of([least, most]).numbers();
        assert_eq!(numbers(0.100_000_13, 0.899_999_86), [0.1, 0.9]);
        assert_eq!(numbers(0.0, 23.0), [0.0, 23.0]);
        assert_eq!(numbers(-1.5e7, 2e-3), [-1.5e7, 0.0]);
    }

    #[test]
    fn equal_first_values_are_found_wherever_they_are() {
        assert_eq!(equal_firsts(&points(&[0.0, 1.0, 2.0])), []);
        let found = equal_firsts(&points(&[1.0, 0.0, 1.0, 2.0, 1.0]));
        assert_eq!(found, [(0, 2), (2, 4), (4, 2)]);
        assert_eq!(
            equal_firsts(&[json!([0, 1]), json!("x"), json!([0.0])]).len(),
            2
        );
        assert_eq!(equal_firsts(&points(&[3.0; 1000])).len(), MAX_MARKED);
    }
}

//! A coefficient: a constant, or a function of a map of the scene, given by a table of points.

use std::sync::Arc;

use egui::{RichText, Ui};
use serde_json::{Value, json};
use voxstrata_doc::builder::units::unit;
use voxstrata_doc::command::Part;
use voxstrata_ui::widgets::form::{
    Choice, ChoiceBox, Field, FormEdit, FormNote, NumberEdit, unit_text,
};

use super::tag::maps;
use super::{BuilderEditors, notes_inside};

const CONSTANT: &str = "Constant";
const FROM_MAP: &str = "From a map";

/// The width of the box that switches, beside a number, points.
const SWITCH: f32 = 28.0;

/// The most points of equal first values that are marked: each is a message of the table.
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
                    let table = same_everywhere(field, map, self.facts.maps.get(*map));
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

    /// Draws the points of a table, under the form's heading of them. Those of the same first value
    /// are marked. (When they are sorted is the builder's: `builder/order.rs`.)
    pub(super) fn points(&mut self, ui: &mut Ui, field: &Field<'_>) -> Vec<FormEdit> {
        let points = field.value.and_then(Value::as_array).map_or(&[][..], |v| v);
        // the points of equal first values, of a revision
        let id = ui.make_persistent_id(("equal", &field.pointer));
        let revision = self.doc.revision();
        let kept: Option<(u64, Equal)> = ui.data(|d| d.get_temp(id));
        let equal = match kept {
            Some((of, equal)) if of == revision => equal,
            _ => {
                let equal: Equal = equal_firsts(points).into();
                ui.data_mut(|d| d.insert_temp(id, (revision, equal.clone())));
                equal
            }
        };
        let mut notes = notes_inside(field);
        notes.extend(equal.iter().map(|(i, other)| FormNote {
            pointer: format!("{}/{i}/0", field.pointer),
            error: true,
            text: format!("The same first value as point {}.", other + 1),
        }));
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
            off: None,
        },
        Choice {
            name: FROM_MAP.into(),
            description: Some("A table of the values of a map, and the number at each.".into()),
            off: (!table && maps.is_empty()).then(|| no_map.into()),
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
fn same_everywhere(field: &Field<'_>, map: &str, range: Option<&[f64; 2]>) -> Value {
    let given = field.value.filter(|value| value.is_number()).cloned();
    let default = || field.schema["default"].as_f64().map(plain_number);
    // (0 is refused where a number has to be more than it)
    let positive = || {
        let mut schemas = field.schema["anyOf"].as_array().into_iter().flatten();
        schemas.any(|schema| schema["exclusiveMinimum"] == 0)
    };
    let constant = given.or_else(default);
    let constant = constant.unwrap_or_else(|| json!(i32::from(positive())));
    let [least, most] = range.filter(|[a, b]| a < b).copied().unwrap_or([0.0, 1.0]);
    let point = |at| json!([plain_number(at), constant]);
    json!({"map": map, "points": [point(least), point(most)]})
}

/// `number` as it is written by hand: a whole one without a fraction.
fn plain_number(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        json!(number as i64)
    } else {
        json!(number)
    }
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

/// Points of equal first values, each with one it is equal to.
type Equal = Arc<[(usize, usize)]>;

#[cfg(test)]
mod tests {
    use super::*;

    fn points(firsts: &[f64]) -> Vec<Value> {
        firsts.iter().map(|first| json!([first, 1])).collect()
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

//! Where a state of the cells starts with another value: inside a sphere or an ellipsoid.

use egui::Ui;
use serde_json::{Value, json};
use voxstrata_doc::builder::check::Named;
use voxstrata_ui::widgets::form::{Field, FormEdit};
use voxstrata_ui::widgets::segmented_mixed;

use super::{BuilderEditors, notes_of};

/// The keys of each shape, of which a start has one.
const SHAPES: [&[&str]; 2] = [&["radius_um"], &["semiaxes_um", "rotation_deg"]];

/// What each is called.
const NAMES: [&str; 2] = ["Sphere", "Ellipsoid"];

/// The other keys, those over the shape and those under it.
const OTHERS: [&[&str]; 2] = [&["id", "center_um"], &["inside", "outside"]];

impl BuilderEditors<'_> {
    /// Draws what is in the start of a state, under the form's heading of it. One with keys that
    /// the contract does not know is the form's to show.
    pub(super) fn initial_state(
        &mut self,
        ui: &mut Ui,
        field: &Field<'_>,
    ) -> Option<Vec<FormEdit>> {
        let object = field.value?.as_object()?;
        let known = || SHAPES.iter().chain(&OTHERS).copied().flatten();
        if !object.keys().all(|key| known().any(|known| known == key)) {
            return None;
        }
        let there = |key: &&str| object.get(*key).is_some_and(|value| !value.is_null());
        let given = SHAPES.map(|keys| keys.iter().any(there));
        // one that is chosen before it has a number is written with it
        let id = ui.make_persistent_id(("shape", &field.pointer));
        let shown = match given {
            [true, true] => None,
            [false, false] => Some(ui.data(|d| d.get_temp(id)).unwrap_or(0)),
            [sphere, _] => Some(usize::from(!sphere)),
        };

        let mut edits = Vec::new();
        for key in OTHERS[0] {
            edits.extend(self.part_of(ui, field, key));
        }
        let mut chosen = shown.unwrap_or(0);
        let off = [0, 1].map(|i| {
            let other = field.read_only && shown != Some(i);
            other.then_some("This study is read only.")
        });
        let what = match SHAPES[1].iter().map(there).collect::<Vec<_>>()[..] {
            [true, false] => "A radius and semi-axes",
            [false, _] => "A radius and a rotation",
            _ => "A radius, semi-axes and a rotation",
        };
        let both =
            format!("{what} are given, and a start has only one shape. Choose the one to keep.");
        let mixed = shown.is_none().then_some(&*both);
        let width = field.room(ui);
        let switch = segmented_mixed(ui, &mut chosen, &NAMES, Some(width), &off, mixed);
        for (i, keys) in SHAPES.iter().enumerate() {
            for key in *keys {
                if shown.is_none_or(|shown| shown == i) {
                    edits.extend(self.part_of(ui, field, key));
                } else if let Some(hidden) = field.child(key) {
                    hidden.show_notes(ui);
                    if hidden.reveal.is_some() {
                        // it is not there: what gives it is shown
                        ui.memory_mut(|m| m.request_focus(switch.id.with(i)));
                    }
                }
            }
        }
        for key in OTHERS[1] {
            edits.extend(self.part_of(ui, field, key));
        }
        if switch.changed() {
            field.forget(ui);
            if given == [false, false] {
                ui.data_mut(|d| d.insert_temp(id, chosen));
            } else {
                ui.data_mut(|d| d.remove_temp::<usize>(id));
                edits.extend(switched(field, chosen));
            }
        }
        Some(edits)
    }

    /// The field `key` of the start `field`.
    fn part_of(&mut self, ui: &mut Ui, field: &Field<'_>, key: &str) -> Vec<FormEdit> {
        let Some(part) = field.child(key) else {
            return Vec::new();
        };
        if key == "id"
            && let Some(edits) = self.named(ui, &part, Named::Start)
        {
            return edits;
        }
        let mut place = part.at();
        if !part.required && key == "rotation_deg" {
            place = place.optional();
        }
        let notes = notes_of(&part);
        field.fresh(ui, |ui| self.form(ui, &part, place, &notes).edits)
    }
}

/// The edits that make the shape `chosen` the one of the start `field`: a sphere has the first
/// semi-axis of an ellipsoid, and that three of the radius. One that is given already stays.
fn switched(field: &Field<'_>, chosen: usize) -> Vec<FormEdit> {
    let Some(object) = field.value.and_then(Value::as_object) else {
        return Vec::new();
    };
    let place = |key: &str| object.keys().position(|known| known == key);
    let pointer = |key: &str| format!("{}/{key}", field.pointer);
    let was = SHAPES[1 - chosen];
    let to = SHAPES[chosen][0];
    let gone = was.iter().filter(|key| object.contains_key(**key));
    let mut edits: Vec<_> = gone.map(|key| FormEdit::Remove(pointer(key))).collect();
    let size = object.get(was[0]);
    let size = match chosen {
        0 => size.and_then(|axes| axes.get(0)).cloned(),
        _ => size.map(|radius| json!([radius, radius, radius])),
    };
    let missing = object.get(to).is_none_or(Value::is_null);
    let number = |value: &Value| value.is_number() || value[0].is_number();
    if missing && let Some(size) = size.filter(number) {
        edits.push(match object.contains_key(to) {
            true => FormEdit::Set(pointer(to), size),
            false => {
                // (where the first of what goes was)
                let first = was.iter().filter_map(|key| place(key)).min();
                FormEdit::Insert(pointer(to), first.unwrap_or_default(), size)
            }
        });
    }
    edits
}

//! The boundary of a field: a tag, and there a fixed concentration or a flux.

use egui::Ui;
use serde_json::Value;
use voxstrata_doc::builder::units::unit;
use voxstrata_ui::widgets::form::{Field, FormEdit};
use voxstrata_ui::widgets::segmented_mixed;

use super::{BuilderEditors, notes_of};

/// The key of each condition, of which a boundary has one.
const KEYS: [&str; 2] = ["dirichlet", "flux"];

/// What each is called.
const NAMES: [&str; 2] = ["Fixed concentration", "Flux"];

/// What the row of its number is called, short for its column, and in full.
const ROWS: [(&str, &str); 2] = [("concentration", "fixed concentration"), ("flux", "flux")];

impl BuilderEditors<'_> {
    /// Draws what is in a boundary, under the form's heading of it. One with keys that the
    /// contract does not know is the form's to show.
    pub(super) fn boundary(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        let object = field.value?.as_object()?;
        if object
            .keys()
            .any(|key| key != "tag" && !KEYS.contains(&&**key))
        {
            return None;
        }
        let tag = field.child("tag")?;
        let mut conditions = [field.child(KEYS[0])?, field.child(KEYS[1])?];
        for (condition, (name, title)) in conditions.iter_mut().zip(ROWS) {
            condition.name = name.into();
            condition.title = format!("{} {title}", field.title);
            condition.unit = unit(self.part, &condition.pointer);
            // (the switch takes it away)
            condition.required = condition.value.is_some();
        }
        let given = conditions
            .each_ref()
            .map(|condition| condition.value.is_some_and(|value| !value.is_null()));

        let mut edits = match self.tag(ui, &tag) {
            Some(edits) => edits,
            None => self.form(ui, &tag, tag.at(), &notes_of(&tag)).edits,
        };

        // one that is chosen before it has a number is written with it
        let id = ui.make_persistent_id(("condition", &field.pointer));
        let shown = match given {
            [true, true] => None,
            [false, false] => Some(ui.data(|d| d.get_temp(id)).unwrap_or(0)),
            [first, _] => Some(usize::from(!first)),
        };
        let mut chosen = shown.unwrap_or(0);
        let off = [0, 1].map(|i| {
            let other = field.read_only && shown != Some(i);
            other.then_some("This study is read only.")
        });
        let both = "Both are given, and a boundary has only one. Choose the one to keep.";
        let mixed = shown.is_none().then_some(both);
        let width = field.room(ui);
        let switch = segmented_mixed(ui, &mut chosen, &NAMES, Some(width), &off, mixed);
        for (i, condition) in conditions.iter().enumerate() {
            if shown.is_none_or(|shown| shown == i) {
                let (number, _) = condition.row(ui, |ui| condition.number(ui));
                if let Some(half) = &number.half {
                    condition.say(ui, half);
                }
                if number.edit.is_some() && shown.is_some() {
                    // (a null counts as none, but the contract takes no other key beside this one)
                    edits.extend(gone(&conditions[1 - i]));
                }
                edits.extend(number.edit);
            } else {
                condition.show_notes(ui);
                if condition.reveal.is_some() {
                    // it is not there: what gives it is shown
                    ui.memory_mut(|m| m.request_focus(switch.id.with(i)));
                }
            }
        }
        if switch.changed() {
            for condition in &conditions {
                condition.forget(ui);
            }
            if given == [false, false] {
                ui.data_mut(|d| d.insert_temp(id, chosen));
            } else {
                ui.data_mut(|d| d.remove_temp::<usize>(id));
                edits.extend(switched(&conditions, chosen, field));
            }
        }
        Some(edits)
    }
}

/// The edit that takes `condition` away, where it has a value.
fn gone(condition: &Field<'_>) -> Option<FormEdit> {
    let there = condition.value.is_some();
    there.then(|| FormEdit::Remove(condition.pointer.clone()))
}

/// The edits that make the one `chosen` of the `conditions` of `boundary` the one there is: it
/// takes the number and the place of the other, unless it has a number of its own.
fn switched(conditions: &[Field<'_>; 2], chosen: usize, boundary: &Field<'_>) -> Vec<FormEdit> {
    let [from, to] = [1 - chosen, chosen].map(|i| &conditions[i]);
    let number = from.value.cloned().unwrap_or_default();
    let keys = boundary.value.and_then(Value::as_object);
    let place = keys.and_then(|keys| keys.keys().position(|key| key == KEYS[1 - chosen]));
    let give = match to.value {
        Some(Value::Null) => Some(FormEdit::Set(to.pointer.clone(), number)),
        Some(_) => None,
        None => {
            let place = place.unwrap_or_default();
            Some(FormEdit::Insert(to.pointer.clone(), place, number))
        }
    };
    gone(from).into_iter().chain(give).collect()
}

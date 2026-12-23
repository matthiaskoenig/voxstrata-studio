//! The hand-made editors of Build mode, for what a generated form cannot express or says badly.
//!
//! [`BuilderEditors`] is what a form asks at each field: [`editor`] says by the place of the
//! field which editor it has. An editor draws rows ([`Field::row`]) and forms of the field or of
//! a part of it, and returns the edits of all of it: they are one command, and so one step of
//! undo. One that returns `None` leaves the field to the form.

mod boundary;
mod coefficient;
mod tag;

use egui::Ui;
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::Tags;
use voxstrata_doc::builder::facts::Facts;
use voxstrata_doc::builder::units::{matches, unit};
use voxstrata_doc::command::{At, Part};
use voxstrata_ui::widgets::form::{Editors, Field, Form, FormEdit, FormNote, FormOut, FormPlace};

/// The coefficients of a study: a number, or a table over a map.
const COEFFICIENTS: [&str; 8] = [
    "/fields/*/diffusion",
    "/fields/*/decay",
    "/fields/*/source",
    "/fields/*/porosity",
    "/perfusion/k_along",
    "/perfusion/k_across",
    "/cells/parameters/*/value",
    "/cells/parameters/*/replace/value",
];

/// The boundaries of the fields.
const BOUNDARIES: &str = "/fields/*/boundaries/*";

/// The tags of the scene's boundary, but those of [`BOUNDARIES`], whose editor draws them.
const TAGS: [&str; 2] = ["/perfusion/boundaries/*/tag", "/voxel/inflow/*/tag"];

/// The ids of maps, but those of [`COEFFICIENTS`].
const MAPS: [&str; 2] = [
    "/perfusion/direction/map",
    "/cells/parameters/*/replace/map",
];

/// The editors there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Editor {
    Boundary,
    Coefficient,
    /// The table of a coefficient.
    Points,
    Tag,
    Map,
}

/// The editor of the field at `pointer` of `part`.
fn editor(part: Part, pointer: &str) -> Option<Editor> {
    if part != Part::Study {
        return None;
    }
    let is = |places: &[&str], pointer: &str| places.iter().any(|place| matches(place, pointer));
    let (outer, key) = pointer.rsplit_once('/')?;
    match key {
        "map" if is(&COEFFICIENTS, outer) || is(&MAPS, pointer) => Some(Editor::Map),
        "points" if is(&COEFFICIENTS, outer) => Some(Editor::Points),
        "tag" if is(&TAGS, pointer) => Some(Editor::Tag),
        _ if is(&COEFFICIENTS, pointer) => Some(Editor::Coefficient),
        _ if is(&[BOUNDARIES], pointer) => Some(Editor::Boundary),
        _ => None,
    }
}

/// Whether `at` is the points of a coefficient's table.
pub(super) fn is_points(at: &At) -> bool {
    editor(at.part, &at.pointer) == Some(Editor::Points)
}

/// What Studio calls the value at `at`: its key, but for the one whose editor has another word for
/// it.
pub(super) fn word(at: &At) -> String {
    let (outer, key) = at.pointer.rsplit_once('/').unwrap_or_default();
    match key {
        "dirichlet" if editor(at.part, outer) == Some(Editor::Boundary) => {
            "fixed concentration".into()
        }
        _ => key.replace("~1", "/").replace("~0", "~"),
    }
}

/// The editors of the forms of one file of a study.
pub struct BuilderEditors<'a> {
    /// The study with its scene.
    pub doc: &'a StudyDoc,
    /// What is known of its files.
    pub facts: &'a Facts,
    /// The tags of the scene.
    pub tags: &'a Tags,
    /// The file the form is of.
    pub part: Part,
    /// The place in a table of points that has the focus, once the form is drawn.
    pub focused: Option<String>,
}

impl Editors for BuilderEditors<'_> {
    fn edit(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        match editor(self.part, &field.pointer)? {
            Editor::Coefficient => Some(self.coefficient(ui, field)),
            Editor::Tag => self.tag(ui, field),
            Editor::Map => self.map(ui, field),
            Editor::Boundary | Editor::Points => None,
        }
    }

    fn inside(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        match editor(self.part, &field.pointer)? {
            Editor::Boundary => self.boundary(ui, field),
            Editor::Points => Some(self.points(ui, field)),
            _ => None,
        }
    }
}

impl BuilderEditors<'_> {
    /// Draws the form of `field` at `at`, its place, with the messages `notes`.
    fn form(
        &mut self,
        ui: &mut Ui,
        field: &Field<'_>,
        at: FormPlace<'_>,
        notes: &[FormNote],
    ) -> FormOut {
        let part = self.part;
        Form {
            root: field.root,
            schema: field.schema,
            at,
            notes,
            units: &|pointer| unit(part, pointer),
            editors: self,
            read_only: field.read_only,
            reveal: field.reveal.as_deref(),
        }
        .show(ui)
    }
}

/// The messages of `field`, for a form of it.
fn notes_of(field: &Field<'_>) -> Vec<FormNote> {
    field.notes.iter().map(|note| (*note).clone()).collect()
}

/// The messages inside `field`, for a form of it whose own are shown already.
fn notes_inside(field: &Field<'_>) -> Vec<FormNote> {
    let mut notes = notes_of(field);
    notes.retain(|note| note.pointer != field.pointer);
    notes
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// The places in `schema` that `is` true of, `*` for any item or key.
    fn places(
        root: &Value,
        schema: &Value,
        at: &str,
        is: &dyn Fn(&Value, &str) -> bool,
    ) -> Vec<String> {
        if let Some(target) = schema["$ref"].as_str() {
            let target = root.pointer(&target[1..]).expect("a schema");
            return places(root, target, at, is);
        }
        if is(schema, at) {
            return vec![at.to_owned()];
        }
        let mut inner: Vec<(String, &Value)> = Vec::new();
        for key in ["anyOf", "oneOf", "allOf"] {
            let schemas = schema[key].as_array().into_iter().flatten();
            inner.extend(schemas.map(|schema| (at.to_owned(), schema)));
        }
        let keys = schema["properties"].as_object().into_iter().flatten();
        inner.extend(keys.map(|(key, schema)| (format!("{at}/{key}"), schema)));
        for key in ["items", "additionalProperties"] {
            if schema[key].is_object() {
                inner.push((format!("{at}/*"), &schema[key]));
            }
        }
        let mut found: Vec<String> = Vec::new();
        for (at, schema) in inner {
            found.extend(places(root, schema, &at, is));
        }
        found.sort();
        found.dedup();
        found
    }

    fn sorted<'a>(places: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
        let mut places: Vec<_> = places.into_iter().collect();
        places.sort_unstable();
        places
    }

    #[test]
    fn every_coefficient_and_boundary_of_the_contract_has_its_editor() {
        let study = contracts::schema_study();
        let coefficients = places(&study, &study, "", &|schema, _| {
            let mut any = schema["anyOf"].as_array().into_iter().flatten();
            any.any(|schema| schema["properties"]["points"].is_object())
        });
        assert_eq!(coefficients, sorted(COEFFICIENTS));
        let boundaries = places(&study, &study, "", &|schema, _| {
            schema["properties"]["dirichlet"].is_object()
        });
        assert_eq!(boundaries, [BOUNDARIES]);
    }

    #[test]
    fn every_tag_and_map_of_the_contract_has_its_editor() {
        let study = contracts::schema_study();
        let named = |key: &str| {
            let key = format!("/{key}");
            places(&study, &study, "", &|_, at: &str| at.ends_with(&key))
        };
        for (key, editor_of) in [("tag", Editor::Tag), ("map", Editor::Map)] {
            for at in named(key) {
                let drawn = at.strip_suffix("/tag").is_some_and(|at| at == BOUNDARIES);
                let found = editor(Part::Study, &at.replace('*', "0"));
                assert_eq!(found, (!drawn).then_some(editor_of), "{at}");
            }
        }
        assert_eq!(editor(Part::Scene, "/fields/0/decay"), None);
    }
}

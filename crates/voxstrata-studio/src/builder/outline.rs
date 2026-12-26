//! The outline: the sections of a study, each with the number of its errors, and what adds one
//! that the study lacks.

use std::sync::LazyLock;

use egui::{RichText, Ui, vec2};
use serde_json::Value;
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_ui::widgets::form::start;
use voxstrata_ui::widgets::{ListRow, RowState};
use voxstrata_ui::{icons, theme_in};

use super::list::{self, Heights, Row};
use super::{Builder, absent};

/// The schemas of the two contracts, which `contracts` makes anew each time it is asked.
pub(super) static STUDY: LazyLock<Value> = LazyLock::new(contracts::schema_study);
pub(super) static SCENE: LazyLock<Value> = LazyLock::new(contracts::schema_scene);

/// The sections of a study after its scene and its fields: their keys and their names.
const SECTIONS: [(&str, &str); 8] = [
    ("time", "Time"),
    ("cells", "Cells"),
    ("perfusion", "Perfusion"),
    ("bile", "Bile"),
    ("voxel", "Voxel"),
    ("mesh", "Mesh"),
    ("solver", "Solver"),
    ("result", "Result"),
];

/// The place of the fields.
const FIELDS: &str = "/fields";

/// The section that shows `at`: the scene, a field, another section of the study, or the study
/// itself for what is in none of them.
pub(super) fn section_of(at: &At) -> At {
    let mut keys = at.pointer.split('/').skip(1);
    let (key, next) = (keys.next().unwrap_or_default(), keys.next());
    let pointer = match (at.part, key, next) {
        (Part::Scene, ..) | (Part::Study, "scene", _) => return At::new(Part::Scene, ""),
        (_, "fields", Some(i)) if i.parse::<usize>().is_ok() => format!("{FIELDS}/{i}"),
        (_, "fields", _) => FIELDS.into(),
        (_, key, _) if SECTIONS.iter().any(|(known, _)| *known == key) => format!("/{key}"),
        _ => String::new(),
    };
    At::new(Part::Study, pointer)
}

/// The name of the section `at`: a field's is its id, or its number while it has none.
pub(super) fn section_name(doc: &StudyDoc, at: &At) -> String {
    match field_index(at).and_then(|_| field_id(doc, at)) {
        Some(id) => format!("Field {id}"),
        None => section_name_elsewhere(at),
    }
}

/// [`section_name`] in a study that is not here: a field's is its number.
pub(super) fn section_name_elsewhere(at: &At) -> String {
    if at.part == Part::Scene {
        return "Scene".into();
    }
    if let Some(i) = field_index(at) {
        return format!("Field {}", i + 1);
    }
    let key = at.pointer.trim_start_matches('/');
    let section = SECTIONS.iter().find(|(known, _)| *known == key);
    match section {
        Some((_, name)) => (*name).into(),
        None if key == "fields" => "Fields".into(),
        None => "Study".into(),
    }
}

/// The number of the field that the section `at` is, from 0.
pub(super) fn field_index(at: &At) -> Option<usize> {
    let index = at.pointer.strip_prefix(FIELDS)?.strip_prefix('/')?;
    index.parse().ok()
}

fn field_id(doc: &StudyDoc, field: &At) -> Option<String> {
    let id = doc.get(field)?.get("id")?.as_str()?;
    (!id.is_empty()).then(|| id.to_owned())
}

/// Whether the section may be taken away: a field, or what the contract does not require.
pub(super) fn removable(at: &At) -> bool {
    let key = at.pointer.trim_start_matches('/');
    let optional = SECTIONS.iter().any(|(known, _)| *known == key)
        && STUDY["required"]
            .as_array()
            .is_none_or(|required| !required.iter().any(|name| name == key));
    at.part == Part::Study && (optional || field_index(at).is_some())
}

/// The command that adds the section `at` of the study, or a field for [`FIELDS`]; and where
/// it is then.
fn add(doc: &StudyDoc, at: &At) -> (Command, At) {
    let study = doc.value(Part::Study);
    let keys = study.as_object().map_or(0, serde_json::Map::len);
    let key = at.pointer.trim_start_matches('/');
    let schema = &STUDY["properties"][key];
    let new = |schema| start(&STUDY, schema).unwrap_or_else(|| Value::Object(Default::default()));
    let list = doc.get(at).and_then(Value::as_array).map(Vec::len);
    let is_list = at.pointer == FIELDS;
    let value = if is_list {
        new(&schema["items"])
    } else {
        new(schema)
    };
    let (edit, placed) = match list {
        Some(len) if is_list => {
            let edit = Edit::Insert {
                at: at.clone(),
                index: len,
                value,
            };
            (edit, at.child(len))
        }
        _ => {
            let (value, placed) = if is_list {
                (Value::Array(vec![value]), at.child(0))
            } else {
                (value, at.clone())
            };
            let at = at.clone();
            // (a null in the file, or a list that is none, is replaced)
            let edit = match doc.get(&at) {
                Some(_) => Edit::Set { at, value },
                None => Edit::Insert {
                    at,
                    index: keys,
                    value,
                },
            };
            (edit, placed)
        }
    };
    let label = if is_list {
        "Add a field".into()
    } else {
        format!("Add {key}")
    };
    let command = Command {
        label,
        edits: vec![edit],
        merge: None,
    };
    (command, placed)
}

/// The width of what adds a section, points.
const ADD: f32 = 44.0;

impl Builder {
    /// Draws the outline.
    pub(crate) fn outline(&mut self, ui: &mut Ui) {
        let show = std::mem::take(&mut self.follow_selected);
        let study = |pointer: &str| At::new(Part::Study, pointer);
        let fields = study(FIELDS);
        let count = self.doc.get(&fields).and_then(Value::as_array);
        let count = count.map_or(0, Vec::len);
        // the rows by their number: the study, its scene, the fields with one each, the sections
        let row = |i: usize| match i {
            0 => (study(""), 0, self.name()),
            1 => (At::new(Part::Scene, ""), 1, "Scene".into()),
            2 => (fields.clone(), 1, "Fields".into()),
            _ if i - 3 < count => {
                let at = fields.child(i - 3);
                let name = field_id(&self.doc, &at);
                let name = name.unwrap_or_else(|| format!("Field {}", i - 2));
                (at, 2, name)
            }
            _ => {
                let (key, name) = SECTIONS[i - 3 - count];
                (study(&format!("/{key}")), 1, name.into())
            }
        };
        let (mut chosen, mut added) = (None, None);
        let height = theme_in(ui).sizes.control;
        let rows = 3 + count + SECTIONS.len();
        let show = show.then(|| (0..rows).find(|i| row(*i).0 == self.selected));
        let (id, show) = (("outline", self.document()), show.flatten());
        let heights = Heights::Even(height);
        list::list(
            ui,
            id,
            rows,
            heights,
            show,
            |i| row(i).0,
            |ui, i| {
                let (at, depth, name) = row(i);
                let lacks = depth == 1 && at.part == Part::Study && absent(&self.doc, &at);
                let list = at == fields;
                let state = if at == self.selected {
                    RowState::Active
                } else if lacks {
                    RowState::Off
                } else {
                    RowState::Normal
                };
                let counts = self.shown.sections.get(&at).copied();
                let [errors, warnings] = counts.unwrap_or_default();
                let mut row = ListRow::new(&name)
                    .indent(depth)
                    .state(state)
                    .messages(errors, warnings);
                if depth == 0 {
                    row = row.icon(icons::TREE_STRUCTURE);
                }
                let adds = (lacks || list) && !self.doc.read_only();
                let drawn = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let width = ui.available_width() - if adds { ADD + 4.0 } else { 0.0 };
                    let row = ui.scope(|ui| {
                        ui.set_max_width(width);
                        row.show(ui)
                    });
                    if row.inner.clicked() {
                        chosen = Some(at.clone());
                    }
                    let beside = adds.then(|| add_button(ui, &at, list));
                    if beside.as_ref().is_some_and(egui::Response::clicked) {
                        added = Some(at.clone());
                    }
                    Row {
                        row: row.inner,
                        beside,
                    }
                });
                drawn.inner
            },
        );
        if let Some(at) = chosen {
            self.select(at);
        }
        if let Some(at) = added {
            let (command, placed) = add(&self.doc, &at);
            self.edit(command);
            self.go_to(placed);
        }
    }
}

fn add_button(ui: &mut Ui, at: &At, list: bool) -> egui::Response {
    let t = theme_in(ui);
    let name = if list {
        "Add a field".to_owned()
    } else {
        format!("Add {}", at.pointer.trim_start_matches('/'))
    };
    let label = RichText::new("Add").size(t.text.small);
    let button = egui::Button::new(label).min_size(vec2(ADD, t.sizes.control - 4.0));
    let button = ui.add_sized(vec2(ADD, t.sizes.control - 4.0), button);
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name.as_str())
    });
    button.on_hover_text(name)
}

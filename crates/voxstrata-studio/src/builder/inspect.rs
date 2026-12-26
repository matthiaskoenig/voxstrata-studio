//! The form of the section selected, and the edits made in it.

use egui::{RichText, Ui};
use serde_json::Value;
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::Level;
use voxstrata_doc::builder::units::unit;
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_ui::widgets::form::{FORM_SIDE, Form, FormEdit, FormNote, FormOut, FormPlace};
use voxstrata_ui::widgets::{MessageKind, icon_button, message_row};
use voxstrata_ui::{icons, text, theme_in, weight};

use super::editors::{BuilderEditors, TimeUnit, unit_switch, word};
use super::outline::{SCENE, STUDY, field_index, removable, section_name};
use super::{Builder, Place, absent, clear_of_bar, files, scrolled};

/// The section of the time.
const TIME: &str = "/time";

/// The schema of the value at `pointer` of a study: a section, or a field.
fn schema_at(pointer: &str) -> &'static Value {
    let mut keys = pointer.split('/').skip(1);
    let schema = &STUDY["properties"][keys.next().unwrap_or_default()];
    match keys.next() {
        Some(_) => &schema["items"],
        None => schema,
    }
}

/// The form's `edits` of `part` as the document's.
fn edits_of(part: Part, edits: Vec<FormEdit>) -> Vec<Edit> {
    let at = |pointer| At::new(part, pointer);
    let edits = edits.into_iter().map(|edit| match edit {
        FormEdit::Set(pointer, value) => Edit::Set {
            at: at(pointer),
            value,
        },
        FormEdit::Insert(pointer, index, value) => Edit::Insert {
            at: at(pointer),
            index,
            value,
        },
        FormEdit::Remove(pointer) => Edit::Remove { at: at(pointer) },
    });
    edits.collect()
}

/// `edits` as one command, with its name; none where there are none.
pub(super) fn command(doc: &StudyDoc, edits: Vec<Edit>) -> Option<Command> {
    let (verb, at) = match edits.first()? {
        Edit::Set { at, .. } => ("Change", at.clone()),
        // where the value is: an item is inserted at its list
        Edit::Insert { at, index, .. } if doc.get(at).is_some_and(Value::is_array) => {
            ("Add", at.child(index))
        }
        Edit::Insert { at, .. } => ("Add", at.clone()),
        Edit::Remove { at } => ("Remove", at.clone()),
    };
    // a switch takes one key and gives another: it changes what holds them
    let (verb, at) = match at.pointer.rsplit_once('/') {
        // (of one that changes a key of the whole file too, the first is what it is called by)
        Some(("", _)) if edits.len() > 1 => ("Change", at),
        Some((outer, _)) if edits.len() > 1 => ("Change", At::new(at.part, outer)),
        _ => (verb, at),
    };
    // what is typed is one step; a switch or a choice is one each
    let merge = match edits.as_slice() {
        [Edit::Set { value, .. } | Edit::Insert { value, .. }]
            if value.is_number() || value.is_string() =>
        {
            Some(format!("{}{}", at.part, at.pointer))
        }
        _ => None,
    };
    Some(Command {
        label: format!("{verb} {}", called(doc, &at)),
        edits,
        merge,
    })
}

/// What a step calls the value at `at`: its key, an item or what is in one by the key of the list
/// and the number of the item, and the field it is in.
fn called(doc: &StudyDoc, at: &At) -> String {
    let mut at_key = at.clone();
    let mut number = None;
    while let Some((outer, key)) = at_key.pointer.rsplit_once('/') {
        let list = At::new(at.part, outer);
        let index = key.parse::<usize>().ok();
        // (a number may be a key too)
        let Some(index) = index.filter(|_| doc.get(&list).is_some_and(Value::is_array)) else {
            break;
        };
        number = Some(index + 1);
        at_key = list;
    }
    let mut name = word(&at_key);
    if let Some(number) = number {
        name.push_str(&format!(" {number}"));
    }
    let section = super::outline::section_of(at);
    if field_index(&section).is_some() && section != *at {
        let field = section_name(doc, &section);
        name.push_str(&format!(" of {}", field.replacen("Field", "field", 1)));
    }
    name
}

impl Builder {
    /// Draws the form of the section selected under its name.
    pub(crate) fn inspector(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let at = self.selected.clone();
        let whole = at.part == Part::Study && at.pointer.is_empty();
        let name = if whole {
            self.name()
        } else {
            section_name(&self.doc, &at)
        };
        let removable = removable(&at) && !absent(&self.doc, &at) && !self.doc.read_only();
        let mut remove = false;
        clear_of_bar(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(t.sizes.control);
                let room = ui.available_width()
                    - if removable {
                        t.sizes.control + 8.0
                    } else {
                        0.0
                    };
                ui.scope(|ui| {
                    ui.set_max_width(room);
                    let title = text(&name, weight::SEMIBOLD).size(t.text.title);
                    ui.add(egui::Label::new(title).truncate());
                });
                if removable {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let what = name.replacen(|c: char| c.is_uppercase(), &lower(&name), 1);
                        remove = icon_button(ui, icons::TRASH, &format!("Remove {what}"), None)
                            .clicked();
                    });
                }
            })
        });
        ui.add_space(6.0);
        if remove {
            self.edit(Command {
                label: format!("Remove {}", called(&self.doc, &at)),
                edits: vec![Edit::Remove { at }],
                merge: None,
            });
            return;
        }
        let reveal = self.reveal.take();
        // each study and each section scrolls by itself
        let id = ("form", self.document(), &at);
        scrolled(ui, id, |ui| {
            ui.push_id(self.document(), |ui| {
                if whole {
                    self.whole(ui);
                } else if at.part == Part::Scene {
                    self.form(ui, &At::new(Part::Study, "/scene"), reveal.as_ref());
                    if !self.doc.read_only() {
                        let muted = theme_in(ui).palette.muted;
                        let what = "Another name saves this scene there. It does not load that \
                                    file.";
                        let what = RichText::new(what).color(muted).size(t.text.small);
                        ui.add(egui::Label::new(what).wrap());
                    }
                    ui.add_space(4.0);
                    self.form(ui, &at, reveal.as_ref());
                } else {
                    if at.pointer == TIME && self.doc.get(&at).is_some_and(Value::is_object) {
                        self.time_unit_row(ui);
                    }
                    self.form(ui, &at, reveal.as_ref());
                }
            });
        });
    }

    /// Draws the form of the value at `at` and does what is changed in it.
    fn form(&mut self, ui: &mut Ui, at: &At, reveal: Option<&At>) {
        let part = at.part;
        let (root, schema) = match part {
            Part::Study => (&*STUDY, schema_at(&at.pointer)),
            Part::Scene => (&*SCENE, &*SCENE),
        };
        let messages = self.shown.messages.iter();
        let notes: Vec<FormNote> = messages
            .filter(|m| m.at.part == part && m.level != Level::Note)
            .map(|m| FormNote {
                pointer: m.at.pointer.clone(),
                error: m.level == Level::Error,
                text: m.text.clone(),
            })
            .collect();
        let tags = self.tags();
        let whole = self.doc.value(part);
        let mut editors = BuilderEditors::new(&self.doc, &self.facts, &tags, part);
        editors.time_unit = self.time_unit;
        let out = ui.push_id(part, |ui| {
            Form {
                root,
                schema,
                at: FormPlace::of(whole, &at.pointer),
                notes: &notes,
                units: &|pointer| unit(part, pointer),
                editors: &mut editors,
                read_only: self.doc.read_only(),
                reveal: reveal
                    .filter(|at| at.part == part)
                    .map(|at| at.pointer.as_str()),
            }
            .show(ui)
        });
        if let Some(focused) = editors.focused {
            self.focused = Some(At::new(part, focused));
        }
        let wanted = editors.wanted.take();
        let FormOut { edits, focused } = out.inner;
        if let Some(focused) = &focused {
            self.note_picked(&At::new(part, focused.clone()));
        }
        if at.part == Part::Study && at.pointer == TIME {
            self.time_edited = focused.is_some();
        }
        if let Some((role, at)) = wanted {
            self.wanted = Some(self.wants(role, at));
        }
        if !edits.is_empty() {
            self.edit_by_form(edits_of(part, edits));
        }
    }

    /// Draws the choice of the unit the times are read in. Until the user chose one it is the one
    /// that suits the end, but for the while in which a time is edited.
    fn time_unit_row(&mut self, ui: &mut Ui) {
        if !self.time_unit_chosen && !self.time_edited {
            let end = self.doc.get(&At::new(Part::Study, "/time/end"));
            self.time_unit = TimeUnit::of(end.and_then(Value::as_f64));
        }
        // (the buttons beside the rows of the form)
        let side = if self.doc.read_only() { 0.0 } else { FORM_SIDE };
        if let Some(unit) = unit_switch(ui, self.time_unit, side) {
            self.time_unit = unit;
            self.time_unit_chosen = true;
        }
    }

    /// Draws what is to be said of the study as a whole: its files, and the messages that are on
    /// none of its sections.
    fn whole(&mut self, ui: &mut Ui) {
        let is_demo = self.demo.is_some();
        if is_demo {
            self.demo_form(ui);
            ui.add_space(8.0);
        }
        let muted = theme_in(ui).palette.muted;
        let line = |ui: &mut Ui, name: &str, value: String| {
            ui.label(RichText::new(name).color(muted));
            ui.add(egui::Label::new(value).wrap());
            ui.add_space(8.0);
        };
        match &self.place {
            Place::Disk(path) => {
                let folder = path.parent().unwrap_or(path).display().to_string();
                line(ui, "Study", files::file_name(path));
                line(ui, "Folder", folder);
            }
            Place::New => line(ui, "Study", "Not saved yet: it asks for its folder.".into()),
            Place::Memory { .. } if is_demo => {}
            Place::Memory { name, address, .. } => {
                line(ui, "Study", name.clone());
                if let Some(address) = address {
                    line(ui, "From", address.clone());
                }
                let saved = "In this page alone: Save downloads it as a ZIP archive.";
                line(ui, "Kept", saved.into());
            }
        }
        for message in &self.shown.messages {
            let section = super::outline::section_of(&message.at);
            if section != self.selected {
                continue;
            }
            let kind = match message.level {
                Level::Error => MessageKind::Error,
                Level::Warning => MessageKind::Warning,
                Level::Note => MessageKind::Note,
            };
            message_row(ui, kind, "", &message.text);
        }
        let more = match is_demo {
            true => "Select a part in the outline to see all of the study.",
            false => "Select a part in the outline to see its form.",
        };
        ui.add(egui::Label::new(RichText::new(more).color(muted)).wrap());
    }
}

/// The first letter of `name`, small.
fn lower(name: &str) -> String {
    let first = name.chars().next();
    first.map_or_else(String::new, |c| c.to_lowercase().collect())
}

//! The form of the section selected, and the edits made in it.

use egui::{RichText, Ui};
use serde_json::Value;
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::Level;
use voxstrata_doc::builder::units::unit;
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_ui::widgets::form::{Form, FormEdit, FormNote, FormOut, FormPlace};
use voxstrata_ui::widgets::{MessageKind, icon_button, message_row};
use voxstrata_ui::{icons, text, theme_in, weight};

use super::editors::{BuilderEditors, word};
use super::outline::{SCENE, STUDY, field_index, removable, section_name};
use super::{Builder, Place, absent, clear_of_bar, files, scrolled};

/// The schema of the value at `pointer` of a study: a section, or a field.
fn schema_at(pointer: &str) -> &'static Value {
    let mut keys = pointer.split('/').skip(1);
    let schema = &STUDY["properties"][keys.next().unwrap_or_default()];
    match keys.next() {
        Some(_) => &schema["items"],
        None => schema,
    }
}

/// The form's edits of `part` as one command.
pub(super) fn command(doc: &StudyDoc, part: Part, edits: Vec<FormEdit>) -> Option<Command> {
    let whole = doc.value(part);
    // where the value is: an item is inserted at its list
    let place = |edit: &FormEdit| match edit {
        FormEdit::Insert(list, i, _) if whole.pointer(list).is_some_and(Value::is_array) => {
            format!("{list}/{i}")
        }
        FormEdit::Set(at, _) | FormEdit::Insert(at, ..) | FormEdit::Remove(at) => at.clone(),
    };
    let first = edits.first()?;
    // a switch takes one key and gives another: it changes what holds them
    let whole_of = |place: String| match place.rsplit_once('/') {
        Some((outer, _)) if edits.len() > 1 => outer.to_owned(),
        _ => place,
    };
    let at = At::new(part, whole_of(place(first)));
    let verb = match first {
        _ if edits.len() > 1 => "Change",
        FormEdit::Set(..) => "Change",
        FormEdit::Insert(..) => "Add",
        FormEdit::Remove(..) => "Remove",
    };
    // what is typed is one step; a switch or a choice is one each
    let merge = match edits.as_slice() {
        [FormEdit::Set(_, value) | FormEdit::Insert(_, _, value)]
            if value.is_number() || value.is_string() =>
        {
            Some(format!("{part}{}", at.pointer))
        }
        _ => None,
    };
    let at_of = |pointer| At::new(part, pointer);
    let edits = edits.into_iter().map(|edit| match edit {
        FormEdit::Set(at, value) => Edit::Set {
            at: at_of(at),
            value,
        },
        FormEdit::Insert(at, index, value) => Edit::Insert {
            at: at_of(at),
            index,
            value,
        },
        FormEdit::Remove(at) => Edit::Remove { at: at_of(at) },
    });
    Some(Command {
        label: format!("{verb} {}", called(doc, &at)),
        edits: edits.collect(),
        merge,
    })
}

/// What a step calls the value at `at`: its key, an item by its number, and the field it is in.
fn called(doc: &StudyDoc, at: &At) -> String {
    let mut keys = at.pointer.rsplit('/');
    let key = keys.next().unwrap_or_default();
    let mut name = match key.parse::<usize>() {
        Ok(i) => format!("{} {}", keys.next().unwrap_or("item"), i + 1),
        Err(_) => word(key),
    };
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
        let mut editors = BuilderEditors {
            doc: &self.doc,
            facts: &self.facts,
            tags: &tags,
            part,
            focused: None,
        };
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
        let FormOut { edits, .. } = out.inner;
        if let Some(command) = command(&self.doc, part, edits.clone()) {
            self.edit_by_form(command, part, &edits);
        }
    }

    /// Draws what is to be said of the study as a whole: its files, and the messages that are on
    /// none of its sections.
    fn whole(&mut self, ui: &mut Ui) {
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
            Place::Memory { name } => line(ui, "Study", name.clone()),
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
        ui.label(RichText::new("Select a part in the outline to see its form.").color(muted));
    }
}

/// The first letter of `name`, small.
fn lower(name: &str) -> String {
    let first = name.chars().next();
    first.map_or_else(String::new, |c| c.to_lowercase().collect())
}

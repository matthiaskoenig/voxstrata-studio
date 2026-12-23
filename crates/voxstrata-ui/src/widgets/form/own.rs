//! What a hand-made editor makes its rows of: the controls of the form, for content of
//! [`Field::row`], and forms of the field or of a part of it.

use egui::{Align, Response, RichText, Ui};
use serde_json::Value;

use super::leaf::not_yet;
use super::number::{Draft, NumberBox, name};
use super::schema::{Kind, plain, shape};
use super::{
    Field, FormEdit, FormPlace, Holder, Place, child, describe, focus_ring, indented, popup_left,
    small_line, tip,
};
use crate::widgets::off_because;
use crate::{icons, theme_in};

/// What was typed in the control of [`Field::number`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NumberEdit {
    /// The edit that gives the number typed just now.
    pub edit: Option<FormEdit>,
    /// What to say under the row ([`Field::say`]) of a text that is no number and was left.
    pub half: Option<String>,
}

/// One of the values a [`ChoiceBox`] offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// What it is called.
    pub name: String,
    /// Whether it is the one there is.
    pub chosen: bool,
    /// What it means, on hover.
    pub description: Option<String>,
    /// Why it cannot be chosen now.
    pub off: Option<String>,
}

/// A box that opens a list of values to choose from.
pub struct ChoiceBox<'a> {
    /// Tells it from others in the same `Ui`.
    pub salt: egui::Id,
    /// What it is called, for assistive technology.
    pub name: &'a str,
    /// What is chosen, as it is shown.
    pub shown: RichText,
    /// Whether a message says that this is wrong.
    pub wrong: bool,
    /// How wide it is, points.
    pub width: f32,
}

impl ChoiceBox<'_> {
    /// Draws the box over `options`; its response, and the number of the one chosen just now. The
    /// box then has the focus again.
    pub fn show(self, ui: &mut Ui, options: &[Choice]) -> (Response, Option<usize>) {
        let error = theme_in(ui).palette.error;
        let mut chosen = None;
        let drawn = ui.scope(|ui| {
            // its text starts where that of a field of text does
            ui.spacing_mut().button_padding.x = 6.0;
            if self.shown.is_empty() {
                // the arrow alone, in a box that is hardly wider
                ui.spacing_mut().icon_spacing = 0.0;
            }
            if self.wrong {
                let v = &mut ui.visuals_mut().widgets;
                v.inactive.bg_stroke.color = error;
                v.hovered.bg_stroke.color = error;
            }
            egui::ComboBox::from_id_salt(self.salt)
                .selected_text(self.shown)
                .width(self.width)
                .truncate()
                .show_ui(ui, |ui| {
                    for (i, option) in options.iter().enumerate() {
                        let row = egui::Button::selectable(option.chosen, &*option.name);
                        let row = ui.add_enabled(option.off.is_none(), row);
                        let row = match (&option.off, &option.description) {
                            (Some(why), _) => off_because(row, why),
                            (None, Some(d)) => row.on_hover_ui(|ui| tip(ui, None, Some(d))),
                            (None, None) => row,
                        };
                        if row.clicked() {
                            chosen = Some(i);
                            // (a key's click closes no popup by itself)
                            ui.close();
                        }
                    }
                })
        });
        let left = popup_left(ui, drawn.inner.inner.is_some());
        let response = drawn.inner.response;
        name(&response, self.name);
        focus_ring(ui, &response);
        if chosen.is_some() || left {
            response.request_focus();
        }
        (response, chosen)
    }
}

impl<'a> Field<'a> {
    /// The place of the field, for a [`super::Form`] of it: what that gives is put where
    /// [`Field::give`] puts it, and its controls stand in the column of those around it.
    pub fn at(&self) -> FormPlace<'a> {
        let null = self.value.is_some_and(Value::is_null);
        FormPlace {
            value: self.value.filter(|value| !value.is_null()),
            pointer: self.pointer.clone(),
            name: self.name.clone(),
            nowhere: false,
            title: self.title.clone(),
            place: if null {
                Place {
                    at: self.pointer.clone(),
                    index: 0,
                    into: Holder::Given,
                    null,
                }
            } else {
                self.place.clone()
            },
            look: Some(self.look),
            columns: None,
        }
    }

    /// The field `key` of this one, given or not; none where this is no object, or its schema
    /// has no such key. Its unit is not known to it.
    pub fn child(&self, key: &str) -> Option<Field<'a>> {
        let object = self.value?.as_object()?;
        let Kind::Group(group) = shape(self.root, self.schema).kind else {
            return None;
        };
        let (_, schema) = *group.fields.iter().find(|(known, _)| *known == key)?;
        let pointer = child(&self.pointer, key);
        let inside = |place: &str| super::is_in(place, &pointer);
        let notes = self.notes.iter().filter(|note| inside(&note.pointer));
        Some(Field {
            schema,
            value: object.get(key),
            name: key.into(),
            title: format!("{} {key}", self.title),
            required: group.required.contains(&key),
            unit: None,
            notes: notes.copied().collect(),
            reveal: self.reveal.clone().filter(|place| inside(place)),
            place: Place {
                at: pointer.clone(),
                index: object.len(),
                into: Holder::Given,
                null: false,
            },
            draft: false,
            item_of: None,
            last: false,
            bare: false,
            beside: None,
            caption: None,
            depth: self.depth + 1,
            pointer,
            ..self.clone()
        })
    }

    /// Draws the number of the field in the width there is, for content of [`Field::row`]. What
    /// is typed stays as it is typed, and is an edit once it is a number.
    pub fn number(&self, ui: &mut Ui) -> NumberEdit {
        let shape = shape(self.root, self.schema);
        let whole = matches!(shape.kind, Kind::Number { whole: true });
        let id = ui.make_persistent_id(("form-number", &self.pointer));
        let mut draft: Option<Draft> = ui.data_mut(|d| d.remove_temp(id));
        let out = NumberBox {
            id,
            name: &self.title,
            value: self.value.filter(|value| !value.is_null()),
            hint: self.absent(shape.default),
            unit: self.unit,
            whole,
            wrong: self.wrong(),
            read_only: self.read_only,
            width: ui.available_width(),
        }
        .show(ui, &mut draft);
        if let Some(draft) = draft {
            ui.data_mut(|d| d.insert_temp(id, draft));
        }
        let response = describe(out.response, self.said(&shape), self.unit);
        self.shown_at(ui, &response);
        let edit = out.number.filter(|_| out.edited);
        NumberEdit {
            edit: edit.map(|number| self.give(Value::Number(number))),
            half: (out.half && !response.has_focus()).then(|| not_yet(whole)),
        }
    }

    /// Draws a box to choose the text of the field from `names` in, for content of [`Field::row`];
    /// the one chosen just now. A text there is that is none of them is shown and marked as wrong.
    /// Where there are no names the list says `none`.
    pub fn pick(&self, ui: &mut Ui, names: &[&str], none: &str) -> Option<String> {
        let shape = shape(self.root, self.schema);
        let text = self.value.and_then(Value::as_str);
        let mut options: Vec<Choice> = names
            .iter()
            .map(|name| Choice {
                name: (*name).into(),
                chosen: text == Some(name),
                ..Choice::default()
            })
            .collect();
        if options.is_empty() {
            options.push(Choice {
                name: none.into(),
                off: Some(none.into()),
                ..Choice::default()
            });
        }
        let strange = self.value.is_some() && !options.iter().any(|option| option.chosen);
        let (response, chosen) = ChoiceBox {
            salt: ui.make_persistent_id(("form-pick", &self.pointer)),
            name: &self.title,
            shown: self.shown(ui, shape.default),
            wrong: self.wrong() || strange,
            width: ui.available_width(),
        }
        .show(ui, &options);
        let response = describe(response, self.said(&shape), None);
        self.shown_at(ui, &response);
        let name = &options[chosen?];
        (!name.chosen).then(|| name.name.clone())
    }

    /// Gives the control `response` of the field the focus where it is to be shown.
    pub fn shown_at(&self, ui: &Ui, response: &Response) {
        if self.reveal.is_some() {
            response.request_focus();
            response.scroll_to_me(Some(Align::Center));
        } else if response.gained_focus() {
            // the keyboard may go to a control out of view
            ui.scroll_to_rect(response.rect, None);
        }
    }

    /// The width from here to the end of the controls, for one that has a line of its own.
    pub fn room(&self, ui: &Ui) -> f32 {
        (self.look.right - self.look.side - ui.cursor().left()).max(0.0)
    }

    /// Says under the row of the field what is wrong with what is typed in it.
    pub fn say(&self, ui: &mut Ui, text: &str) {
        let error = theme_in(ui).palette.error;
        small_line(ui, self.look, Some(icons::WARNING_CIRCLE), text, error);
    }

    /// Draws `content` moved to the right, beside a line that says that it belongs to what is
    /// over it.
    pub fn indented<R>(&self, ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
        indented(ui, content)
    }

    /// The value on one line, or what stands where there is none.
    pub(super) fn shown(&self, ui: &Ui, default: Option<&Value>) -> RichText {
        let p = theme_in(ui).palette;
        match self.value.filter(|value| !value.is_null()) {
            Some(value) if value == "" => RichText::new("empty").color(p.muted),
            Some(value) => RichText::new(plain(value)).color(p.text),
            None => RichText::new(self.absent(default)).color(p.muted),
        }
    }
}

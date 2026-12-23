//! The controls of single values: a number or a few, a text, a switch, a choice, and a value shown
//! as its JSON.

use egui::{Response, RichText, Ui, vec2};
use serde_json::Value;

use super::number::{self, Draft, NumberBox, TextBox, name, text_box};
use super::schema::{self, Kind, Shape, plain, prose};
use super::{Drawer, Field, FormEdit, Side, focus_ring, is_in, popup_left, small_line, tip};
use crate::widgets::switch;
use crate::{icons, theme_in};

/// The most characters of a value shown as JSON.
const MAX_JSON: usize = 4000;

impl<'a> Drawer<'a> {
    /// A field of one value: a number or a few, a text, a switch or a choice.
    pub(super) fn leaf(&mut self, ui: &mut Ui, field: &Field<'a>, shape: &Shape<'a>) {
        let asked = self.shown_now(field);
        let reveal = asked.is_some();
        let description = shape.description.map(prose);
        let mut side = field.side();
        if let Kind::Constant(_) = shape.kind
            && field.value.is_none()
            && !field.read_only
        {
            side = Side::Add;
        }
        let wide = match shape.kind {
            Kind::Numbers { rows, columns, .. } => rows.is_some() || columns > 2,
            _ => false,
        };
        let mut field = field.clone();
        if let Kind::Numbers { rows, columns, .. } = shape.kind
            && wide
        {
            let first = if rows.is_some() { "/0/0" } else { "/0" };
            let width = (ui.available_width() - self.look.side) / columns as f32 - 4.0;
            field.beside = (self.units)(&format!("{}{first}", field.pointer))
                .filter(|unit| !number::has_room(ui, unit, width));
        }
        let field = &field;
        let mut half = None;
        let (response, button) = field.line(ui, description.as_deref(), wide, side, |ui| {
            match &shape.kind {
                Kind::Numbers {
                    rows,
                    columns,
                    whole,
                } => {
                    half = self.numbers(ui, field, shape, (*rows, *columns, *whole), asked);
                    None
                }
                Kind::Number { whole } => {
                    let (response, note) = self.number(ui, field, shape, *whole);
                    half = note;
                    Some(response)
                }
                Kind::Switch if !field.read_only => Some(self.switch(ui, field, shape)),
                Kind::Choice(choices) if !field.read_only => {
                    Some(self.choice(ui, field, shape, choices))
                }
                _ => Some(self.text(ui, field, shape)),
            }
        });
        if let Some(response) = response {
            let response = self.describe(response, shape, field.unit);
            self.control(ui, &response, &field.pointer, reveal);
            self.keys(ui, field, &response);
        }
        if let Some(half) = half {
            let error = theme_in(ui).palette.error;
            small_line(ui, self.look, Some(icons::WARNING_CIRCLE), &half, error);
        }
        self.under(ui, field);
        self.side(ui, field, side, button.as_ref());
        if side == Side::Add
            && button.is_some_and(|b| b.clicked())
            && let Kind::Constant(constant) = shape.kind
        {
            self.give(field, constant.clone());
        }
    }

    /// The keys of the field of an item: Enter in the last one adds another, Escape takes one
    /// without a value away again.
    fn keys(&mut self, ui: &Ui, field: &Field<'_>, response: &Response) {
        let pressed = |key| ui.input(|i| i.key_pressed(key));
        if response.has_focus()
            && field.value.is_some()
            && !field.read_only
            && !response.changed()
            && pressed(egui::Key::Enter)
            && let Some(list) = field.item_of.as_ref().filter(|_| field.last)
        {
            let next = field.pointer[list.len() + 1..].parse::<usize>();
            self.memory.adding.insert(list.clone());
            self.memory
                .go_to(format!("{list}/{}", next.unwrap_or_default() + 1));
            ui.ctx().request_repaint();
        }
        if field.draft && response.lost_focus() && pressed(egui::Key::Escape) {
            self.cancel(field);
        }
    }

    fn number(
        &mut self,
        ui: &mut Ui,
        field: &Field<'a>,
        shape: &Shape<'a>,
        whole: bool,
    ) -> (Response, Option<String>) {
        let mut draft = self.memory.drafts.remove(&field.pointer);
        let out = NumberBox {
            id: self.control_id(&field.pointer),
            name: &field.title,
            value: field.value,
            hint: field.absent(shape.default),
            unit: field.unit,
            whole,
            wrong: field.wrong(),
            read_only: field.read_only,
            width: ui.available_width(),
        }
        .show(ui, &mut draft);
        self.keep(&field.pointer, draft);
        if out.edited
            && let Some(number) = out.number
        {
            self.give(field, Value::Number(number));
        }
        let half = (out.half && !out.response.has_focus()).then(|| not_yet(whole));
        (out.response, half)
    }

    fn keep(&mut self, pointer: &str, draft: Option<Draft>) {
        if let Some(draft) = draft {
            self.memory.drafts.insert(pointer.into(), draft);
        }
    }

    /// A fixed count of numbers, in rows. Where some are missing, none is written before all are
    /// given. Returns what is still to do.
    fn numbers(
        &mut self,
        ui: &mut Ui,
        field: &Field<'a>,
        shape: &Shape<'a>,
        (rows, columns, whole): (Option<usize>, usize, bool),
        asked: Option<String>,
    ) -> Option<String> {
        let gap = ui.spacing().item_spacing.x;
        let width = (ui.available_width() - gap * (columns - 1) as f32) / columns as f32;
        let at = |value: Option<&'a Value>, row: usize, column: usize| -> Option<&'a Value> {
            match rows {
                Some(_) => value?.get(row)?.get(column),
                None => value?.get(column),
            }
        };
        let count = rows.unwrap_or(1);
        let all_there = (0..count).all(|r| (0..columns).all(|c| at(field.value, r, c).is_some()));
        let box_at = |row: usize, column: usize| match rows {
            Some(_) => format!("{}/{row}/{column}", field.pointer),
            None => format!("{}/{column}", field.pointer),
        };
        // the box asked for, the first one for a place that is none
        let asked = asked.map(|asked| {
            (0..count)
                .flat_map(|row| (0..columns).map(move |column| (row, column)))
                .map(|(row, column)| box_at(row, column))
                .find(|pointer| is_in(&asked, pointer))
                .unwrap_or_else(|| box_at(0, 0))
        });
        let mut numbers = vec![Vec::with_capacity(columns); count];
        let (mut edited, mut half, mut typed, mut focused) = (false, false, false, false);
        ui.vertical(|ui| {
            for (row, numbers) in numbers.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    for column in 0..columns {
                        let pointer = box_at(row, column);
                        let title = match rows {
                            Some(_) => format!("{} {} {}", field.title, row + 1, column + 1),
                            None => format!("{} {}", field.title, column + 1),
                        };
                        let value = at(field.value, row, column);
                        let default = at(shape.default, row, column);
                        let mut draft = self.memory.drafts.remove(&pointer);
                        let unit = (self.units)(&pointer).or(field.unit);
                        let out = NumberBox {
                            id: self.control_id(&pointer),
                            name: &title,
                            value,
                            hint: default.map_or_else(|| "-".into(), plain),
                            unit,
                            whole,
                            wrong: field.notes.iter().any(|note| {
                                note.error
                                    && (is_in(&pointer, &note.pointer)
                                        || is_in(&note.pointer, &pointer))
                            }),
                            read_only: field.read_only,
                            width,
                        }
                        .show(ui, &mut draft);
                        self.keep(&pointer, draft);
                        let response = self.describe(out.response, shape, unit);
                        let here = asked.as_ref() == Some(&pointer);
                        self.control(ui, &response, &pointer, here);
                        self.keys(ui, field, &response);
                        focused |= response.has_focus();
                        half |= out.half && !response.has_focus();
                        typed |= value.is_none() && !out.empty;
                        edited |= out.edited;
                        if let (true, true, Some(number)) = (all_there, out.edited, &out.number) {
                            let number = Value::Number(number.clone());
                            self.out.edits.push(FormEdit::Set(pointer, number));
                        }
                        numbers.push(match out.number {
                            Some(number) => Some(Value::Number(number)),
                            None if out.empty => default.filter(|_| value.is_none()).cloned(),
                            None => None,
                        });
                    }
                });
            }
        });
        if !all_there && edited {
            let given: Option<Vec<Value>> = numbers
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .collect::<Option<Vec<_>>>()
                        .map(Value::Array)
                })
                .collect();
            if let Some(mut given) = given {
                let value = match rows {
                    Some(_) => Value::Array(given),
                    None => given.remove(0),
                };
                self.give(field, value);
                return None;
            }
        }
        if half {
            Some(not_yet(whole))
        } else if typed && !all_there && !focused {
            let all = count * columns;
            Some(format!("Give all {all} numbers: none is written yet."))
        } else {
            None
        }
    }

    fn switch(&mut self, ui: &mut Ui, field: &Field<'a>, shape: &Shape<'a>) -> Response {
        let given = field.value.and_then(Value::as_bool);
        let before = given.or(shape.default.and_then(Value::as_bool));
        let mut on = before.unwrap_or(false);
        let response = ui
            .scope(|ui| {
                if given.is_none() {
                    ui.multiply_opacity(0.55);
                }
                switch(ui, &mut on, &field.title)
            })
            .inner;
        if response.clicked() {
            self.give(field, Value::Bool(on));
        }
        if given.is_none() {
            let t = theme_in(ui);
            let said = field.absent(shape.default);
            ui.add_space(2.0);
            ui.add(egui::Label::new(RichText::new(said).color(t.palette.muted)).truncate());
        }
        response
    }

    fn choice(
        &mut self,
        ui: &mut Ui,
        field: &Field<'a>,
        shape: &Shape<'a>,
        choices: &[schema::Choice<'a>],
    ) -> Response {
        let p = theme_in(ui).palette;
        let id = self.control_id(&field.pointer);
        let shown = match field.value {
            Some(value) => RichText::new(plain(value)).color(p.text),
            None => RichText::new(field.absent(shape.default)).color(p.muted),
        };
        let width = ui.available_width();
        let mut chosen = None;
        let response = ui
            .scope(|ui| {
                let wrong = field.wrong();
                // its text starts where that of a field of text does
                ui.spacing_mut().button_padding.x = 6.0;
                let v = &mut ui.visuals_mut().widgets;
                if wrong {
                    v.inactive.bg_stroke.color = p.error;
                    v.hovered.bg_stroke.color = p.error;
                }
                egui::ComboBox::from_id_salt(id)
                    .selected_text(shown)
                    .width(width)
                    .truncate()
                    .show_ui(ui, |ui| {
                        for choice in choices {
                            let on = field.value == Some(choice.value);
                            let row = ui.selectable_label(on, plain(choice.value));
                            let row = match choice.description {
                                Some(d) => row.on_hover_ui(|ui| tip(ui, None, Some(&prose(d)))),
                                None => row,
                            };
                            if row.clicked() {
                                chosen = Some(choice.value);
                                // (a key's click closes no popup by itself)
                                ui.close();
                            }
                        }
                    })
            })
            .inner;
        let left = popup_left(ui, response.inner.is_some());
        let response = response.response;
        name(&response, &field.title);
        focus_ring(ui, &response);
        if chosen.is_some() || left {
            response.request_focus();
        }
        if let Some(value) = chosen.filter(|value| field.value != Some(value)) {
            self.give(field, value.clone());
        }
        response
    }

    /// A text, and any value of one line that is not edited.
    fn text(&mut self, ui: &mut Ui, field: &Field<'a>, shape: &Shape<'a>) -> Response {
        let constant = matches!(shape.kind, Kind::Constant(_));
        let mut text = match field.value {
            Some(Value::Bool(on)) => if *on { "on" } else { "off" }.to_owned(),
            Some(value) => plain(value),
            None => String::new(),
        };
        let hint = match field.value {
            Some(_) => "empty".into(),
            None => field.absent(shape.default),
        };
        let response = text_box(
            ui,
            &mut text,
            TextBox {
                id: self.control_id(&field.pointer),
                name: &field.title,
                hint,
                unit: None,
                wrong: field.wrong(),
                read_only: field.read_only || constant,
                width: ui.available_width(),
                mono: false,
            },
        );
        // (egui says of a fixed text too that it changed)
        if response.changed() && !field.read_only && !constant {
            self.give(field, Value::String(text));
        }
        response
    }

    /// A value the form does not edit, as its JSON, and why.
    pub(super) fn json(&mut self, ui: &mut Ui, field: &Field<'a>, shape: &Shape<'a>, why: &str) {
        let reveal = self.shown_now(field).is_some();
        let t = theme_in(ui);
        let description = shape.description.map(prose);
        let mut text = match field.value {
            Some(value @ (Value::Array(_) | Value::Object(_))) => {
                serde_json::to_string_pretty(value).unwrap_or_default()
            }
            // (as JSON: a text with its quotes, that it is told from a number)
            Some(value) => value.to_string(),
            None => field.absent(shape.default),
        };
        if let Some((end, _)) = text.char_indices().nth(MAX_JSON) {
            text.truncate(end);
            text.push_str(" ...");
        }
        let lines = text.lines().count();
        let wide = lines > 1 || text.chars().count() > 20;
        let side = field.side();
        let id = self.control_id(&field.pointer);
        let color = if field.value.is_some() {
            t.palette.text
        } else {
            t.palette.muted
        };
        let (response, button) = field.line(ui, description.as_deref(), wide, side, |ui| {
            let width = ui.available_width();
            let show = |ui: &mut Ui| {
                let mut fixed = text.as_str();
                let edit = if wide {
                    egui::TextEdit::multiline(&mut fixed)
                } else {
                    egui::TextEdit::singleline(&mut fixed).return_key(None)
                };
                edit.id(id)
                    .font(egui::TextStyle::Monospace)
                    .text_color(color)
                    .margin(egui::Margin::symmetric(6, 3))
                    .desired_width(width)
                    .desired_rows(1)
                    .min_size(vec2(width, t.sizes.control))
                    .show(ui)
                    .response
                    .response
            };
            let response = if lines > 8 {
                egui::ScrollArea::vertical()
                    .id_salt(id)
                    .max_height(140.0)
                    .show(ui, show)
                    .inner
            } else {
                show(ui)
            };
            name(&response, &field.title);
            focus_ring(ui, &response);
            response
        });
        let response = self.describe(response, shape, field.unit);
        self.control(ui, &response, &field.pointer, reveal);
        small_line(ui, self.look, None, why, t.palette.muted);
        field.show_notes(ui);
        self.side(ui, field, side, button.as_ref());
    }
}

/// What is said of a half-made number.
fn not_yet(whole: bool) -> String {
    let number = if whole { "a whole number" } else { "a number" };
    format!("This is not {number} yet: it is not written.")
}

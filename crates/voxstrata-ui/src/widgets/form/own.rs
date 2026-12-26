//! What a hand-made editor makes its rows of: the controls of the form, for content of
//! [`Field::row`], and forms of the field or of a part of it.

use std::borrow::Cow;
use std::sync::Arc;

use egui::{Align, Color32, Id, Response, RichText, Ui};
use serde_json::Value;

use super::leaf::not_yet;
use super::number::{Draft, NumberBox, TextBox, edges, name, text_box};
use super::schema::{Kind, plain, shape};
use super::{
    Field, FormEdit, FormPlace, Holder, Place, child, describe, focus_ring, indented, popup_left,
    small_line, small_line_to, tip,
};
use crate::widgets::{galley_within, off_because};
use crate::{icons, theme_in, weight};

/// What was typed in the control of [`Field::number`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NumberEdit {
    /// The edit that gives the number typed just now.
    pub edit: Option<FormEdit>,
    /// What to say under the row ([`Field::say`]) of a text that is no number and was left.
    pub half: Option<String>,
    /// The number the text in the control is as it is now; none where it is none, also while it is
    /// typed.
    pub now: Option<serde_json::Number>,
}

/// One of the values a [`ChoiceBox`] offers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// What it is called.
    pub name: String,
    /// What is said after its name in the list, muted.
    pub beside: Option<String>,
    /// What it means, on hover.
    pub description: Option<String>,
    /// Why it cannot be chosen now.
    pub off: Option<String>,
}

/// A box that opens a list of values to choose from. Over a list of many values there is a field
/// that filters it, which takes what is typed as the list opens.
pub struct ChoiceBox<'a> {
    /// Tells it from others in the same `Ui`.
    pub salt: Id,
    /// What it is called, for assistive technology.
    pub name: &'a str,
    /// What is chosen, as it is shown.
    pub shown: RichText,
    /// Whether a message says that this is wrong.
    pub wrong: bool,
    /// How wide it is, points.
    pub width: f32,
    /// The number of the value there is among those offered.
    pub chosen: Option<usize>,
}

/// A field of text that is of no schema, in the look of the form's.
pub struct TextField<'a> {
    /// Its own.
    pub id: Id,
    /// What it is called, for assistive technology.
    pub name: &'a str,
    /// What it shows while it is empty.
    pub hint: &'a str,
    /// Whether a message says that this is wrong.
    pub wrong: bool,
    /// How many lines it has: one, or as many as are typed and at least these.
    pub lines: usize,
}

impl TextField<'_> {
    /// Draws it in the width there is. A line that does not fit ends in an ellipsis while the
    /// field has not the focus.
    pub fn show(self, ui: &mut Ui, text: &mut String) -> Response {
        let width = ui.available_width();
        if self.lines <= 1 {
            let look = TextBox {
                id: self.id,
                name: self.name,
                hint: self.hint.into(),
                unit: None,
                wrong: self.wrong,
                read_only: false,
                width,
                mono: false,
                elide: true,
            };
            return text_box(ui, text, look);
        }
        let muted = theme_in(ui).palette.muted;
        let drawn = ui.scope(|ui| {
            edges(ui, self.wrong);
            let edit = egui::TextEdit::multiline(text)
                .id(self.id)
                .hint_text(RichText::new(self.hint).color(muted))
                .margin(egui::Margin::symmetric(6, 3))
                .desired_width(width)
                .desired_rows(self.lines);
            ui.add(edit)
        });
        name(&drawn.inner, self.name);
        drawn.inner
    }
}

/// Says `text` in small under a control, in `color`, after an `icon` in a colour of its own, on as
/// many lines as it takes in the width there is.
pub fn line_under(ui: &mut Ui, icon: (&str, Color32), text: &str, color: Color32) {
    let right = ui.max_rect().right();
    small_line_to(ui, right, Some(icon), text, color);
}

/// What an open list keeps from pass to pass.
#[derive(Clone, Copy, Default)]
struct Opened {
    /// The width of its widest name so far, points: the list does not jump as it is scrolled.
    width: f32,
    /// The pass it was drawn in last, and how many it was drawn in.
    pass: u64,
    passes: u32,
}

/// The greatest width of a name in a list, points: the rest is in its hover text.
const MAX_NAME: f32 = 360.0;

/// The most characters of a name that are laid out in its row, more than [`MAX_NAME`] shows, and
/// in its hover text.
const MAX_LAID: usize = 200;
const MAX_SAID: usize = 1000;

/// The most characters laid out of what is said after a name.
const MAX_BESIDE: usize = 80;

/// The fewest values that are filtered by typing: a list of fewer is in sight, nearly all of it.
const FILTERED_FROM: usize = 13;

/// The room between a name and what is said after it, points.
const BESIDE_GAP: f32 = 12.0;

/// What the filter of an open list keeps from pass to pass.
#[derive(Clone, Default)]
struct Filter {
    text: String,
    /// The numbers of the values that have the text in their name or in what they mean, and how
    /// many values these are of; none where there is no text.
    found: Option<(Arc<[usize]>, usize)>,
    /// The pass it was drawn in last.
    pass: u64,
    /// The width of the widest list so far, points.
    width: f32,
}

/// The rows drawn on each side of those in sight, which the keyboard goes on to.
const ROWS_AROUND: usize = 2;

/// Whether `c` is not seen as itself in a line: it breaks it, takes no room, turns its direction,
/// or looks like a space. These are the control characters, the spaces but the common one, and what
/// Unicode calls default ignorable or a format character of any text (the marks of zero width and
/// of direction, the selectors of variants, the tags).
pub fn unseen(c: char) -> bool {
    c.is_control()
        || (c.is_whitespace() && c != ' ')
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
            | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// `name` on one line, that no two names look alike for what is not seen: that is written as an
/// escape. A backslash is written as it is, but where it would read as the beginning of an escape
/// (before `n`, `r`, `t`, `u`, another backslash, or what is itself written as an escape): there
/// it is doubled.
pub fn one_line(name: &str) -> Cow<'_, str> {
    let breaks = |c: char| c == '\\' || unseen(c);
    if !name.contains(breaks) {
        return name.into();
    }
    let begins_an_escape = |next: Option<&char>| {
        next.is_some_and(|next| matches!(next, 'n' | 'r' | 't' | 'u' | '\\') || unseen(*next))
    };
    let mut line = String::new();
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if begins_an_escape(chars.peek()) => line.push_str("\\\\"),
            '\\' => line.push(c),
            '\n' | '\r' | '\t' => line.extend(c.escape_default()),
            c if unseen(c) => line.extend(c.escape_unicode()),
            c => line.push(c),
        }
    }
    line.into()
}

/// The first `most` characters of `text`; whether there are more.
fn first(text: &str, most: usize) -> (&str, bool) {
    match text.char_indices().nth(most) {
        Some((end, _)) => (&text[..end], true),
        None => (text, false),
    }
}

impl ChoiceBox<'_> {
    /// Draws the box over `count` values; its response, and the number of the one chosen just now.
    /// The box then has the focus again. `option` gives the values of the rows that are drawn:
    /// none while the list is closed.
    pub fn show(
        self,
        ui: &mut Ui,
        count: usize,
        option: impl Fn(usize) -> Choice,
    ) -> (Response, Option<usize>) {
        let error = theme_in(ui).palette.error;
        let mut picked = None;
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
            let list = egui::ComboBox::from_id_salt(self.salt)
                .selected_text(self.shown)
                .width(self.width)
                .truncate();
            if count < FILTERED_FROM {
                return list.show_ui(ui, |ui| {
                    picked = rows(ui, self.chosen, count, &option, false)
                });
            }
            // (its rows scroll under the filter, which stays: the list itself does not scroll)
            let height = ui.spacing().combo_height;
            list.height(f32::INFINITY)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    picked = filtered(ui, self.name, self.chosen, count, &option, height);
                })
        });
        let open = drawn.inner.inner.is_some();
        let left = popup_left(ui, open);
        let response = drawn.inner.response;
        name(&response, self.name);
        if self.wrong {
            response.ctx.accesskit_node_builder(response.id, |node| {
                node.set_invalid(egui::accesskit::Invalid::True);
            });
        }
        focus_ring(ui, &response);
        if picked.is_some() || left {
            response.request_focus();
        } else if open && !ui.clip_rect().intersects(response.rect) {
            // its box is scrolled out of sight: it would lie over what it does not belong to
            egui::Popup::close_all(ui.ctx());
        }
        (response, picked)
    }
}

/// Draws the filter of an open list and the rows in sight of the values it leaves; the number of
/// the one chosen just now. Enter in the filter chooses the first.
fn filtered(
    ui: &mut Ui,
    of: &str,
    chosen: Option<usize>,
    count: usize,
    option: &dyn Fn(usize) -> Choice,
    height: f32,
) -> Option<usize> {
    let id = ui.scope_id().with("filter");
    let pass = ui.ctx().cumulative_pass_nr();
    let mut filter: Filter = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let opens = filter.pass + 1 < pass;
    if opens {
        filter = Filter::default();
    }
    filter.pass = pass;
    let width = ui.available_width().max(filter.width);
    ui.set_min_width(width);
    let field = TextField {
        id: id.with("text"),
        name: &format!("Filter {of}"),
        hint: "Type to filter",
        wrong: false,
        lines: 1,
    };
    let response = ui
        .scope(|ui| {
            ui.set_max_width(width);
            field.show(ui, &mut filter.text)
        })
        .inner;
    if opens {
        response.request_focus();
    }
    let text = filter.text.trim().to_lowercase();
    if text.is_empty() {
        filter.found = None;
    } else if response.changed() || filter.found.as_ref().is_none_or(|(_, of)| *of != count) {
        let has = |i: &usize| {
            let option = option(*i);
            let has = |said: &str| said.to_lowercase().contains(&text);
            has(&option.name) || option.description.as_deref().is_some_and(has)
        };
        filter.found = Some(((0..count).filter(has).collect(), count));
    }
    let found = filter.found.as_ref().map(|(found, _)| found.clone());
    let of_row = |row: usize| found.as_ref().map_or(row, |found| found[row]);
    let left = found.as_ref().map_or(count, |found| found.len());
    let (enter, down) = ui.input(|i| {
        let pressed = |key| i.key_pressed(key);
        (pressed(egui::Key::Enter), pressed(egui::Key::ArrowDown))
    });
    let mut picked = None;
    let into_rows = response.has_focus() && down;
    if response.has_focus() && enter && !text.is_empty() {
        picked = (0..left).find(|row| option(of_row(*row)).off.is_none());
        if picked.is_some() {
            ui.close();
        }
    }
    let chosen = match &found {
        Some(found) => chosen.and_then(|chosen| found.binary_search(&chosen).ok()),
        None => chosen,
    };
    // (another text is another list, which begins at its top)
    let scroll = egui::ScrollArea::vertical()
        .id_salt(("rows", &text))
        .max_height(height);
    let drawn = scroll.show(ui, |ui| {
        if left == 0 {
            let muted = theme_in(ui).palette.muted;
            ui.label(RichText::new("No name has this in it.").color(muted));
        }
        rows(ui, chosen, left, &|row| option(of_row(row)), into_rows)
    });
    filter.width = width.max(drawn.content_size.x);
    ui.data_mut(|d| d.insert_temp(id, filter));
    picked.or(drawn.inner).map(of_row)
}

/// Draws the rows in sight of an open list; the number of the one chosen just now. `focus`: the
/// one there is takes the focus, or the first in sight.
fn rows(
    ui: &mut Ui,
    chosen: Option<usize>,
    count: usize,
    option: &dyn Fn(usize) -> Choice,
    focus: bool,
) -> Option<usize> {
    let id = ui.scope_id().with("opened");
    let pass = ui.ctx().cumulative_pass_nr();
    let mut opened: Opened = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    if opened.pass + 1 < pass {
        opened = Opened::default();
    }
    opened.pass = pass;
    opened.passes += 1;

    let height = ui.spacing().interact_size.y;
    let pitch = height + ui.spacing().item_spacing.y;
    let top = ui.cursor().top();
    if let Some(chosen) = chosen.filter(|_| opened.passes <= 2) {
        // (the list is not in its place in the first pass)
        let at = egui::pos2(ui.cursor().left(), top + chosen as f32 * pitch);
        let row = egui::Rect::from_min_size(at, egui::vec2(1.0, height));
        ui.scroll_to_rect_animation(
            row,
            Some(Align::Center),
            egui::style::ScrollAnimation::none(),
        );
        ui.ctx().request_repaint();
    }
    let sight = ui.clip_rect();
    let row_at = |y: f32| ((y - top) / pitch).max(0.0) as usize;
    let begin = row_at(sight.top()).saturating_sub(ROWS_AROUND).min(count);
    let end = (row_at(sight.bottom()) + 1 + ROWS_AROUND).min(count);

    let options: Vec<Choice> = (begin..end).map(option).collect();
    let font = egui::TextStyle::Button.resolve(ui.style());
    let padding = 2.0 * ui.spacing().button_padding.x;
    let names: Vec<_> = options
        .iter()
        .map(|option| {
            let line = one_line(&option.name);
            let (name, more) = first(&line, MAX_LAID);
            let color = ui.visuals().text_color();
            let laid = galley_within(ui, name, font.clone(), color, weight::REGULAR, MAX_NAME);
            let mut width = laid.size().x;
            let mut row = egui::text::LayoutJob::default();
            let format = |color| egui::TextFormat::simple(font.clone(), color);
            // (the row gives the name its colour, which is another where it is chosen)
            row.append(name, 0.0, format(Color32::PLACEHOLDER));
            if let Some(beside) = &option.beside {
                let line = one_line(beside);
                let beside = first(&line, MAX_BESIDE).0;
                let muted = theme_in(ui).palette.muted;
                let laid =
                    galley_within(ui, beside, font.clone(), muted, weight::REGULAR, MAX_NAME);
                width += laid.size().x + BESIDE_GAP;
                row.append(beside, BESIDE_GAP, format(muted));
            }
            opened.width = opened.width.max(width + padding + 1.0);
            let cut = more || laid.elided;
            (row, cut.then(|| said_in_full(&line)))
        })
        .collect();
    ui.data_mut(|d| d.insert_temp(id, opened));
    ui.set_min_width(opened.width);

    let mut picked = None;
    // (each row has the same id whichever are drawn: the focus stays at it)
    ui.skip_ahead_auto_ids(begin);
    if begin > 0 {
        ui.add_space(begin as f32 * pitch);
    }
    for (i, (option, (name, full))) in (begin..end).zip(options.iter().zip(names)) {
        let row = egui::Button::selectable(chosen == Some(i), name).truncate();
        let row = ui.add_enabled(option.off.is_none(), row);
        if full.is_some() || option.beside.is_some() {
            super::number::name(&row, &one_line(&option.name));
        }
        if let Some(beside) = &option.beside {
            row.ctx
                .accesskit_node_builder(row.id, |node| node.set_description(&**beside));
        }
        let first = chosen.filter(|i| (begin..end).contains(i)).unwrap_or(begin);
        if focus && i == first {
            row.request_focus();
        }
        if row.gained_focus() {
            row.scroll_to_me(None);
        }
        let row = match &option.off {
            Some(why) => off_because(row, why),
            None => row,
        };
        let row = if full.is_some() || option.description.is_some() {
            row.on_hover_ui(|ui| tip(ui, full.as_deref(), option.description.as_deref()))
        } else {
            row
        };
        if row.clicked() {
            picked = Some(i);
            // (a key's click closes no popup by itself)
            ui.close();
        }
    }
    if end < count {
        ui.add_space((count - end) as f32 * pitch);
    }
    picked
}

/// `name` for the hover text of a row that cuts it: a text longer than anyone reads is cut there
/// too, and says how long it is.
fn said_in_full(name: &str) -> String {
    match first(name, MAX_SAID) {
        (name, false) => name.into(),
        (start, true) => format!("{start}\u{2026} ({} characters)", name.chars().count()),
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
            removable: false,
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

    /// Where what is typed in the field is kept; another place once it was forgotten.
    fn drafts(&self, ui: &Ui) -> (Id, u32) {
        let id = self.form.with(("form-drafts", &self.pointer));
        (id, ui.data(|d| d.get_temp(id)).unwrap_or(0))
    }

    /// Lets go what is half typed in [`Field::number`], and in what is [`Field::fresh`] or
    /// [`Field::indented`]: the value is given in another way now, and it is not to come back with
    /// this one.
    pub fn forget(&self, ui: &Ui) {
        let (id, times) = self.drafts(ui);
        ui.data_mut(|d| d.insert_temp(id, times.wrapping_add(1)));
    }

    /// Draws the number of the field in the width there is, for content of [`Field::row`]. What
    /// is typed stays as it is typed, and is an edit once it is a number.
    pub fn number(&self, ui: &mut Ui) -> NumberEdit {
        let shape = shape(self.root, self.schema);
        let whole = matches!(shape.kind, Kind::Number { whole: true });
        let (drafts, times) = self.drafts(ui);
        let id = drafts.with(("form-number", times));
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
        let now = out.number.clone();
        let edit = out.number.filter(|_| out.edited);
        NumberEdit {
            edit: edit.map(|number| self.give(Value::Number(number))),
            half: (out.half && !response.has_focus()).then(|| not_yet(whole)),
            now,
        }
    }

    /// Draws a box to choose the text of the field from `names` in, for content of [`Field::row`];
    /// the one chosen just now. A text there is that is none of them is shown and marked as wrong.
    /// Where there are no names the list says `none`.
    pub fn pick(&self, ui: &mut Ui, names: &[impl AsRef<str>], none: &str) -> Option<String> {
        let of_them = |text: &str| names.iter().any(|name| name.as_ref() == text);
        let text = self.value.and_then(Value::as_str);
        let wrong = self.value.is_some() && !text.is_some_and(of_them);
        self.choose_in(ui, names, wrong, none, |_| Choice::default())
    }

    /// [`Field::pick`] where more is said of each name: `more` gives the rest of its [`Choice`]. A
    /// text that is none of the names is shown, and marked only where a message says that it is
    /// wrong.
    pub fn choose(
        &self,
        ui: &mut Ui,
        names: &[impl AsRef<str>],
        none: &str,
        more: impl Fn(usize) -> Choice,
    ) -> Option<String> {
        self.choose_in(ui, names, false, none, more)
    }

    fn choose_in(
        &self,
        ui: &mut Ui,
        names: &[impl AsRef<str>],
        wrong: bool,
        none: &str,
        more: impl Fn(usize) -> Choice,
    ) -> Option<String> {
        let shape = shape(self.root, self.schema);
        let text = self.value.and_then(Value::as_str);
        let there = names.iter().position(|name| text == Some(name.as_ref()));
        let (response, chosen) = ChoiceBox {
            salt: ui.make_persistent_id(("form-pick", &self.pointer)),
            name: &self.title,
            shown: self.shown(ui, shape.default),
            wrong: wrong || self.wrong(),
            width: ui.available_width(),
            chosen: there,
        }
        .show(ui, names.len().max(1), |i| match names.get(i) {
            Some(name) => Choice {
                name: name.as_ref().into(),
                ..more(i)
            },
            None => Choice {
                name: none.into(),
                off: Some(none.into()),
                ..Choice::default()
            },
        });
        let response = describe(response, self.said(&shape), None);
        self.shown_at(ui, &response);
        let name = names.get(chosen.filter(|chosen| there != Some(*chosen))?)?;
        Some(name.as_ref().into())
    }

    /// Draws the text of the field in the width there is, for content of [`Field::row`]; what was
    /// typed just now.
    pub fn text(&self, ui: &mut Ui) -> Option<String> {
        let shape = shape(self.root, self.schema);
        let mut text = self
            .value
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into();
        let look = TextBox {
            id: self.form.with(("form-text", &self.pointer)),
            name: &self.title,
            hint: match self.value.filter(|value| !value.is_null()) {
                Some(_) => "empty".into(),
                None => self.absent(shape.default),
            },
            unit: None,
            wrong: self.wrong(),
            read_only: self.read_only,
            width: ui.available_width(),
            mono: false,
            elide: true,
        };
        let response = text_box(ui, &mut text, look);
        let response = describe(response, self.said(&shape), None);
        self.shown_at(ui, &response);
        (response.changed() && !self.read_only).then_some(text)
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

    /// Says `text` under the row of the field, small and muted.
    pub fn tell(&self, ui: &mut Ui, text: &str) {
        let muted = theme_in(ui).palette.muted;
        small_line(ui, self.look, None, text, muted);
    }

    /// Draws `content` moved to the right, beside a line that says that it belongs to what is
    /// over it.
    pub fn indented<R>(&self, ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
        indented(ui, |ui| self.fresh(ui, content))
    }

    /// Draws `content`, forms of parts of the field, of which nothing half typed is left once it
    /// is forgotten ([`Field::forget`]).
    pub fn fresh<R>(&self, ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
        let (_, times) = self.drafts(ui);
        ui.push_id(times, content).inner
    }

    /// The value on one line, or what stands where there is none.
    pub(super) fn shown(&self, ui: &Ui, default: Option<&Value>) -> RichText {
        let p = theme_in(ui).palette;
        match self.value.filter(|value| !value.is_null()) {
            Some(value) if value == "" => RichText::new("empty").color(p.muted),
            Some(value) => {
                let text = plain(value);
                RichText::new(first(&one_line(&text), MAX_LAID).0).color(p.text)
            }
            None => RichText::new(self.absent(default)).color(p.muted),
        }
    }
}

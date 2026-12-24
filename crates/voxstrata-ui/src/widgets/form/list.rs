//! Lists and maps: any count of values of one schema.

use std::collections::HashMap;
use std::ops::Range;

use egui::{Align, Button, Layout, Rect, RichText, Ui, UiBuilder, vec2};
use serde_json::{Map, Value};

use super::number::{TextBox, name, text_box};
use super::schema::{Kind, Shape, plain, shape};
use super::{Drawer, Field, Holder, Place, child, step};
use crate::widgets::{icon_button, off_because};
use crate::{icons, theme_in, weight};

/// The most items or keys drawn at once: more are drawn in pages.
const PAGE: usize = 50;

/// The value a new item of `schema` starts with: of an object the constants it has to have. None
/// for one that the user gives as a whole, as a number. `root` is the schema that `$ref` points
/// into.
pub fn start(root: &Value, schema: &Value) -> Option<Value> {
    match shape(root, schema).kind {
        Kind::Group(group) => {
            let constants =
                group
                    .fields
                    .iter()
                    .filter_map(|(key, schema)| match shape(root, schema).kind {
                        Kind::Constant(constant) if group.required.contains(key) => {
                            Some(((*key).to_owned(), constant.clone()))
                        }
                        _ => None,
                    });
            Some(Value::Object(constants.collect::<Map<_, _>>()))
        }
        Kind::List { .. } => Some(Value::Array(Vec::new())),
        Kind::Map { .. } => Some(Value::Object(Map::new())),
        Kind::Constant(constant) => Some(constant.clone()),
        _ => None,
    }
}

/// Whether the form can make a value of `schema`.
fn can_make(root: &Value, schema: &Value) -> bool {
    match shape(root, schema).kind {
        Kind::Unknown => false,
        // it starts with the first
        Kind::Alternatives(schemas) => schemas.first().is_some_and(|first| {
            !matches!(
                shape(root, first).kind,
                Kind::Group(_) | Kind::Alternatives(_) | Kind::Unknown
            )
        }),
        _ => true,
    }
}

/// How many of `what` there are.
fn count(n: usize, what: &str) -> String {
    match n {
        0 => "none".into(),
        1 => format!("1 {what}"),
        n if what == "entry" => format!("{n} entries"),
        n => format!("{n} {what}s"),
    }
}

/// What the heading of an absent list or map says.
fn none_there(field: &Field<'_>, default: Option<&Value>) -> String {
    match default {
        Some(Value::Array(items)) if items.is_empty() => "none".into(),
        Some(Value::Object(keys)) if keys.is_empty() => "none".into(),
        Some(default) => plain(default),
        None => field.absent(None),
    }
}

impl<'a> Drawer<'a> {
    pub(super) fn list(
        &mut self,
        ui: &mut Ui,
        field: Field<'a>,
        shape: &Shape<'a>,
        item: &'a Value,
        most: Option<usize>,
    ) {
        let items = field.value.and_then(Value::as_array);
        let len = items.map_or(0, Vec::len);
        let summary = match items {
            Some(_) => count(len, "item"),
            None => none_there(&field, shape.default),
        };
        let adding = self.memory.adding.contains(&field.pointer) && !field.read_only;
        let known = |key: &str| {
            key.parse::<usize>()
                .is_ok_and(|i| i < len || (i == len && adding))
        };
        let openable = items.is_some() || adding;
        let mut heading = None;
        let mut add = false;
        if !field.bare || items.is_none() {
            let drawn = self.heading(ui, &field, shape, &summary, None, openable);
            add = drawn.add;
            if !drawn.open {
                if items.is_none() {
                    field.show_notes(ui);
                } else {
                    self.own_notes(ui, &field, |_| true);
                }
            } else {
                heading = Some(drawn.response);
            }
        }
        if heading.is_some() || (field.bare && items.is_some()) {
            self.stands_for(ui, &field, heading.as_ref(), known);
            self.indented(ui, field.bare, |form, ui| {
                form.own_notes(ui, &field, known);
                if items.is_some() && form.inside(ui, &field) {
                    return;
                }
                // the item being added counts: the page it starts is there before its value is
                let all = len + usize::from(adding);
                let page = form.pages(ui, &field, "items", all, |key| key.parse().ok());
                form.column_names(ui);
                for (i, value) in items
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .skip(page.start)
                    .take(page.len())
                {
                    let pointer = child(&field.pointer, &i.to_string());
                    let place = Place {
                        at: pointer.clone(),
                        index: i,
                        into: Holder::Given,
                        null: false,
                    };
                    let mut inner = form.item(&field, item, Some(value), pointer, i, place);
                    inner.last = i + 1 == len;
                    form.field(ui, inner);
                }
                if adding && page.contains(&len) {
                    let pointer = child(&field.pointer, &len.to_string());
                    let place = match items {
                        Some(_) => Place {
                            at: field.pointer.clone(),
                            index: len,
                            into: Holder::Given,
                            null: false,
                        },
                        None => Place {
                            into: Holder::List,
                            ..field.place.clone()
                        },
                    };
                    let mut inner = form.item(&field, item, None, pointer, len, place);
                    inner.draft = true;
                    inner.last = true;
                    form.field(ui, inner);
                } else if !field.read_only && items.is_some() {
                    let why = if most.is_some_and(|most| len >= most) {
                        Some(format!("There are {len}, and no more are allowed."))
                    } else if !can_make(form.root, item) {
                        Some("This form cannot make one.".into())
                    } else {
                        None
                    };
                    add |= form.add_button(ui, &field, why.as_deref());
                }
            });
        }
        if add {
            self.memory.open.insert(field.pointer.clone(), true);
            self.memory.page.insert(field.pointer.clone(), len / PAGE);
            self.memory.go_to(child(&field.pointer, &len.to_string()));
            match start(self.root, item) {
                Some(value) => {
                    let edit = match items {
                        Some(_) => super::FormEdit::Insert(field.pointer.clone(), len, value),
                        None => field.give(Value::Array(vec![value])),
                    };
                    self.out.edits.push(edit);
                }
                None if can_make(self.root, item) => {
                    self.memory.adding.insert(field.pointer.clone());
                }
                // an empty list is all the form can make
                None => self.out.edits.push(field.give(Value::Array(Vec::new()))),
            }
        }
    }

    /// Says over the rows of a table what their numbers are.
    fn column_names(&self, ui: &mut Ui) {
        let (Some(names), Some(width)) = (&self.columns, self.look.column) else {
            return;
        };
        let t = theme_in(ui);
        let end = self.look.right - self.look.side;
        let row = Rect::from_x_y_ranges(end - width..=end, ui.cursor().top()..=f32::INFINITY);
        let row = row.with_max_y(row.top() + 16.0);
        ui.allocate_rect(row, egui::Sense::hover());
        let (left, right) = row.split_left_right_at_fraction(0.5);
        // (as the boxes under them, with their gap of 4, and the text where theirs starts)
        for (name, room) in names
            .iter()
            .zip([left, right.with_min_x(right.left() + 2.0)])
        {
            let room = room
                .with_min_x(room.left() + 6.0)
                .with_max_x(room.right() - 2.0);
            let builder = UiBuilder::new()
                .max_rect(room)
                .layout(Layout::left_to_right(Align::Center));
            let name = RichText::new(name)
                .size(t.text.small)
                .color(t.palette.muted);
            let mut child = ui.new_child(builder);
            child.add(egui::Label::new(name).truncate());
        }
    }

    /// The field of item `i` of `list`.
    fn item(
        &self,
        list: &Field<'a>,
        schema: &'a Value,
        value: Option<&'a Value>,
        pointer: String,
        i: usize,
        place: Place,
    ) -> Field<'a> {
        let mut inner = self.make(schema, value, pointer, &(i + 1).to_string(), place);
        inner.title = format!("{} {}", list.title, i + 1);
        inner.depth = list.depth + 1;
        inner.item_of = Some(list.pointer.clone());
        inner
    }

    /// Draws which page of the `len` places in `field` is shown, where they have several, and
    /// returns the places on it. `what` they are is said in the names of its buttons, and `at`
    /// is the number of the place with a key. The page of a place to show is turned to.
    fn pages(
        &mut self,
        ui: &mut Ui,
        field: &Field<'a>,
        what: &str,
        len: usize,
        at: impl Fn(&str) -> Option<usize>,
    ) -> Range<usize> {
        let last = len.saturating_sub(1) / PAGE;
        let mut page = *self.memory.page.get(&field.pointer).unwrap_or(&0);
        let asked = self.reveal.as_deref().and_then(|r| step(r, &field.pointer));
        if let Some(i) = asked.and_then(|key| at(&key)) {
            page = i / PAGE;
        }
        page = page.min(last);
        let shown = page * PAGE..len.min((page + 1) * PAGE);
        if last > 0 {
            let t = theme_in(ui);
            let of = match &*field.title {
                "" => what.to_owned(),
                title => format!("{what} of {title}"),
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let turn = |ui: &mut Ui, on: bool, icon: &str, tooltip: String| {
                    ui.add_enabled_ui(on, |ui| icon_button(ui, icon, &tooltip, None).clicked())
                        .inner
                };
                if turn(ui, page > 0, icons::CARET_LEFT, format!("Earlier {of}")) {
                    page -= 1;
                }
                let text = format!("{} - {} of {len}", shown.start + 1, shown.end);
                ui.label(RichText::new(text).color(t.palette.muted));
                if turn(ui, page < last, icons::CARET_RIGHT, format!("Later {of}")) {
                    page += 1;
                }
                let elsewhere = |error: bool| {
                    field
                        .notes
                        .iter()
                        .filter(|note| note.error == error)
                        .filter_map(|note| at(&step(&note.pointer, &field.pointer)?))
                        .filter(|i| *i < len && !shown.contains(i))
                        .count()
                };
                for (error, icon, color) in [
                    (true, icons::WARNING_CIRCLE, t.palette.error),
                    (false, icons::WARNING, t.palette.warning),
                ] {
                    let n = elsewhere(error);
                    if n > 0 {
                        let text = crate::text(format!("{icon} {n}"), weight::MEDIUM).color(color);
                        ui.label(text)
                            .on_hover_text(format!("Messages of the {what} not on this page."));
                    }
                }
            });
        }
        self.memory.page.insert(field.pointer.clone(), page);
        shown
    }

    /// [`Drawer::pages`] of the places with the keys `keys`.
    pub(super) fn pages_of_keys<'k>(
        &mut self,
        ui: &mut Ui,
        field: &Field<'a>,
        what: &str,
        keys: impl ExactSizeIterator<Item = &'k str>,
    ) -> Range<usize> {
        let len = keys.len();
        // looked up only for the messages and a place to show
        let wanted = len > PAGE && (!field.notes.is_empty() || self.reveals(&field.pointer));
        let at: HashMap<&str, usize> = if wanted {
            keys.enumerate().map(|(i, key)| (key, i)).collect()
        } else {
            HashMap::new()
        };
        self.pages(ui, field, what, len, |key| at.get(key).copied())
    }

    /// The button under a list or a map that adds to it; off where there is a reason `why`.
    fn add_button(&mut self, ui: &mut Ui, field: &Field<'a>, why: Option<&str>) -> bool {
        let label = format!("{}  Add", icons::PLUS);
        let response = ui.add_enabled(why.is_none(), Button::new(label));
        name(&response, &format!("Add to {}", field.title));
        let response = match why {
            Some(why) => off_because(response, why),
            None => response,
        };
        super::focus_ring(ui, &response);
        self.control(ui, &response, &field.pointer, false);
        response.clicked()
    }

    pub(super) fn map(
        &mut self,
        ui: &mut Ui,
        field: Field<'a>,
        shape: &Shape<'a>,
        item: &'a Value,
        keys: Option<&[&'a str]>,
    ) {
        let object = field.value.and_then(Value::as_object);
        let len = object.map_or(0, Map::len);
        let summary = match object {
            Some(_) => count(len, "entry"),
            None => none_there(&field, shape.default),
        };
        let adding = self
            .memory
            .adding_key
            .get(&field.pointer)
            .filter(|_| !field.read_only)
            .cloned();
        let known = |key: &str| {
            object.is_some_and(|object| object.contains_key(key)) || adding.as_deref() == Some(key)
        };
        let mut heading = None;
        if !field.bare || object.is_none() {
            let drawn = self.heading(ui, &field, shape, &summary, None, object.is_some());
            if drawn.add {
                self.memory.open.insert(field.pointer.clone(), true);
                self.memory.go_to(field.pointer.clone());
                self.give(&field, Value::Object(Map::new()));
            }
            if !drawn.open {
                if object.is_none() {
                    field.show_notes(ui);
                } else {
                    self.own_notes(ui, &field, |_| true);
                }
                return;
            }
            heading = Some(drawn.response);
        }
        let Some(object) = object else { return };
        self.stands_for(ui, &field, heading.as_ref(), known);
        self.indented(ui, field.bare, |form, ui| {
            form.own_notes(ui, &field, known);
            let new = adding.as_deref().filter(|key| !object.contains_key(*key));
            let entries: Vec<_> = object
                .iter()
                .map(|(key, value)| (key.as_str(), Some(value)))
                .chain(new.map(|key| (key, None)))
                .collect();
            let keys_there = entries.iter().map(|(key, _)| *key);
            let page = form.pages_of_keys(ui, &field, "entries", keys_there);
            let new_here = new.is_some() && page.contains(&len);
            for &(key, value) in &entries[page] {
                let pointer = child(&field.pointer, key);
                let place = Place {
                    at: pointer.clone(),
                    index: len,
                    into: Holder::Given,
                    null: false,
                };
                let mut inner = form.make(item, value, pointer, key, place);
                inner.title = format!("{} {key}", field.title);
                inner.depth = field.depth + 1;
                inner.draft = value.is_none();
                form.field(ui, inner);
            }
            if new_here || field.read_only {
                return;
            }
            let key = match keys {
                Some(keys) => form.listed_key(ui, &field, keys, object),
                None => form.typed_key(ui, &field, object),
            };
            if let Some(key) = key {
                let pointer = child(&field.pointer, &key);
                form.memory.go_to(pointer.clone());
                match start(form.root, item) {
                    Some(value) => {
                        let edit = super::FormEdit::Insert(pointer, len, value);
                        form.out.edits.push(edit);
                    }
                    None => {
                        form.memory.adding_key.insert(field.pointer.clone(), key);
                    }
                }
            }
        });
    }

    /// The choice of a new key among `keys`.
    fn listed_key(
        &mut self,
        ui: &mut Ui,
        field: &Field<'a>,
        keys: &[&str],
        object: &Map<String, Value>,
    ) -> Option<String> {
        let left: Vec<_> = keys
            .iter()
            .filter(|key| !object.contains_key(**key))
            .collect();
        if left.is_empty() {
            self.add_button(ui, field, Some("Every name is there already."));
            return None;
        }
        let mut chosen = None;
        let label = format!("{}  Add", icons::PLUS);
        let menu = ui.menu_button(label, |ui| {
            for key in left {
                if ui.button(*key).clicked() {
                    chosen = Some((*key).to_owned());
                    ui.close();
                }
            }
        });
        let response = menu.response;
        if super::popup_left(ui, menu.inner.is_some()) {
            response.request_focus();
        }
        name(&response, &format!("Add to {}", field.title));
        super::focus_ring(ui, &response);
        self.control(ui, &response, &field.pointer, false);
        chosen
    }

    /// A field for the name of a new key, and the button that adds it.
    fn typed_key(
        &mut self,
        ui: &mut Ui,
        field: &Field<'a>,
        object: &Map<String, Value>,
    ) -> Option<String> {
        let mut text = self
            .memory
            .typed_key
            .remove(&field.pointer)
            .unwrap_or_default();
        let taken = object.contains_key(&text);
        let at = ui.cursor().min;
        let h = theme_in(ui).sizes.control;
        let right = self.look.right - self.look.side;
        let row = Rect::from_min_max(at, egui::pos2(right, at.y + h));
        let builder = UiBuilder::new()
            .max_rect(row)
            .layout(Layout::left_to_right(Align::Center));
        let title = format!("Name to add to {}", field.title);
        let add = ui
            .scope_builder(builder, |ui| {
                let response = text_box(
                    ui,
                    &mut text,
                    TextBox {
                        id: self.control_id(&child(&field.pointer, "")).with("key"),
                        name: &title,
                        hint: "new name".into(),
                        unit: None,
                        wrong: taken,
                        read_only: false,
                        width: ui.available_width() - h - 4.0,
                        mono: false,
                        elide: false,
                    },
                );
                self.control(ui, &response, &field.pointer, false);
                let enter = response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let on = !text.is_empty() && !taken;
                let button = ui
                    .add_enabled_ui(on, |ui| {
                        ui.spacing_mut().interact_size = vec2(h, h);
                        icon_button(ui, icons::PLUS, &format!("Add to {}", field.title), None)
                    })
                    .inner;
                on && (enter || button.clicked())
            })
            .inner;
        if taken {
            let error = theme_in(ui).palette.error;
            let said = format!("There is a {text} already.");
            super::small_line(ui, self.look, Some(icons::WARNING_CIRCLE), &said, error);
        }
        if add {
            return Some(text);
        }
        if !text.is_empty() {
            self.memory.typed_key.insert(field.pointer.clone(), text);
        }
        None
    }
}

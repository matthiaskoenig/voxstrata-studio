//! A form made from a JSON Schema: it shows a JSON value and says what the user changes in it.
//!
//! The form keeps no copy of the value: it draws the one it is given and returns the edits for
//! its owner to do ([`FormEdit`]). A field without a value shows what the schema says is taken
//! then and writes nothing until it is edited. What a schema says that the form cannot express
//! is shown as it is, with the reason, and is not edited.

mod list;
mod number;
mod schema;

use std::collections::{BTreeMap, BTreeSet};

use egui::{
    Align, Color32, FontId, Id, Layout, Rect, Response, RichText, Role, Sense, Stroke, Ui,
    UiBuilder, pos2, vec2,
};
use serde_json::Value;

use super::{galley, galley_within, icon_button, switch};
use crate::{icons, theme_in, weight};
use number::{Draft, NumberBox, TextBox, info, name, text_box};
use schema::{Group, Kind, Shape, alternative, called, fits, of_value, plain, prose, shape};

/// A change of the value a form shows, at a JSON pointer (RFC 6901) of the whole value.
#[derive(Clone, Debug, PartialEq)]
pub enum FormEdit {
    /// Replaces the value there.
    Set(String, Value),
    /// Adds an item to the list there, or the key named there to its object. The number is the
    /// place in the list, or among the keys.
    Insert(String, usize, Value),
    /// Removes the item or the key there.
    Remove(String),
}

/// A message about a place of the value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormNote {
    /// The place, a JSON pointer of the whole value. There need be no value there.
    pub pointer: String,
    /// Whether it is an error, else a warning.
    pub error: bool,
    /// What it says.
    pub text: String,
}

/// What a form says after it is drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormOut {
    /// What the user changed, in the order to do it.
    pub edits: Vec<FormEdit>,
    /// The pointer of the field with the keyboard's focus.
    pub focused: Option<String>,
}

/// Hand-made editors, which take the place of a form's own at the pointers they know.
pub trait Editors {
    /// Draws the editor of `field`, and returns what the user changed. `None`: there is no editor
    /// for it, and the form draws the field. An empty list: it is drawn, and nothing changed.
    ///
    /// It is asked for every field, also for one without a value, but not for the form's own
    /// pointer: an editor may so draw a [`Form`] of its field. An editor shows the messages of its
    /// field: [`Field::row`] and a [`Form`] do, else [`Field::show_notes`].
    fn edit(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>>;
}

/// No hand-made editors.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoEditors;

impl Editors for NoEditors {
    fn edit(&mut self, _ui: &mut Ui, _field: &Field<'_>) -> Option<Vec<FormEdit>> {
        None
    }
}

/// How the rows of a form are laid out.
#[derive(Clone, Copy, Debug)]
struct Look {
    /// The right edge, points.
    right: f32,
    /// The width of the controls, which stand in one column; none where they are under their
    /// labels.
    column: Option<f32>,
    /// The width of the column of the buttons that add and remove.
    side: f32,
}

/// How a value is put where there is none.
#[derive(Clone, Debug)]
struct Place {
    /// The pointer and the number of the [`FormEdit::Insert`].
    at: String,
    index: usize,
    /// What the value is put into, where that is not there either.
    into: Holder,
}

#[derive(Clone, Debug)]
enum Holder {
    /// Something that is there.
    Given,
    /// A new list.
    List,
}

/// The button at the end of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    None,
    Add,
    Remove,
    /// Takes an item that has no value yet away again.
    Cancel,
}

/// One field of a form, as an editor gets it.
#[derive(Clone, Debug)]
pub struct Field<'a> {
    /// The schema of the whole form, which `$ref` points into.
    pub root: &'a Value,
    /// The schema of the field, as its parent gives it.
    pub schema: &'a Value,
    /// Its value, if it has one.
    pub value: Option<&'a Value>,
    /// Its place.
    pub pointer: String,
    /// Its key, or the number of an item from 1.
    pub name: String,
    /// Its name for assistive technology: that of an item says of which list.
    pub title: String,
    /// Whether the schema requires it.
    pub required: bool,
    /// The unit of its value.
    pub unit: Option<&'static str>,
    /// The messages at its place and inside it.
    pub notes: Vec<&'a FormNote>,
    /// Whether it may not be edited.
    pub read_only: bool,
    /// Whether it is to be shown now: what takes the keyboard asks for the focus.
    pub reveal: bool,
    look: Look,
    place: Place,
    /// Whether it is an item being added, which can be taken away again.
    draft: bool,
    /// The list it is an item of.
    item_of: Option<String>,
    /// Whether it is the last item there.
    last: bool,
    /// Whether it is the form's own value, drawn without a heading.
    bare: bool,
    /// The unit of its numbers, said beside its name where they have no room for it.
    beside: Option<&'static str>,
    /// A line said under it.
    caption: Option<String>,
    depth: usize,
}

impl Field<'_> {
    /// The edit that gives the field `value`: it replaces the one there is, or adds one.
    pub fn give(&self, value: Value) -> FormEdit {
        if self.value.is_some() {
            return FormEdit::Set(self.pointer.clone(), value);
        }
        let value = match &self.place.into {
            Holder::Given => value,
            Holder::List => Value::Array(vec![value]),
        };
        FormEdit::Insert(self.place.at.clone(), self.place.index, value)
    }

    /// What the schema says the field means.
    pub fn description(&self) -> Option<String> {
        shape(self.root, self.schema).description.map(prose)
    }

    /// Draws the row of the field: its label, `content` in the column of the controls, the button
    /// that removes an optional value, and its messages under them. Returns what `content` does,
    /// and the edit of the button.
    pub fn row<R>(&self, ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> (R, Option<FormEdit>) {
        let description = self.description();
        let side = self.side();
        let (inner, pressed) = self.line(ui, description.as_deref(), false, side, content);
        self.show_notes(ui);
        let remove = pressed.is_some_and(|r| r.clicked());
        (
            inner,
            remove.then(|| FormEdit::Remove(self.pointer.clone())),
        )
    }

    /// Draws the messages of the field.
    pub fn show_notes(&self, ui: &mut Ui) {
        for note in &self.notes {
            note_line(ui, self.look, note);
        }
    }

    /// The button of a row whose value the form can edit.
    fn side(&self) -> Side {
        if self.read_only {
            Side::None
        } else if self.draft {
            Side::Cancel
        } else if self.value.is_some() && !self.required {
            Side::Remove
        } else {
            Side::None
        }
    }

    /// Whether a message says that the value itself is wrong.
    fn wrong(&self) -> bool {
        self.notes.iter().any(|note| note.error)
    }

    /// What stands where there is no value.
    fn absent(&self, default: Option<&Value>) -> String {
        match default {
            Some(Value::Bool(true)) => "on by default".into(),
            Some(Value::Bool(false)) => "off by default".into(),
            Some(default) if plain(default).is_empty() => "empty".into(),
            Some(default) => plain(default),
            None if self.required => "missing".into(),
            None => "not set".into(),
        }
    }

    /// The label, the control (under it where `wide`) and the button of a row. Returns the
    /// response of the button, where there is one.
    fn line<R>(
        &self,
        ui: &mut Ui,
        description: Option<&str>,
        wide: bool,
        side: Side,
        content: impl FnOnce(&mut Ui) -> R,
    ) -> (R, Option<Response>) {
        let t = theme_in(ui);
        let at = ui.cursor().min;
        let h = t.sizes.control;
        let end = self.look.right - self.look.side;
        let (label, control) = match self.look.column.filter(|_| !wide) {
            Some(width) => (
                Rect::from_min_max(at, pos2(end - width - 8.0, at.y + h)),
                Rect::from_min_max(pos2(end - width, at.y), pos2(end, at.y + h)),
            ),
            None => (
                Rect::from_min_max(at, pos2(end, at.y + 18.0)),
                Rect::from_min_max(pos2(at.x, at.y + 18.0), pos2(end, at.y + 18.0 + h)),
            ),
        };
        let g = galley_within(
            ui,
            &self.name,
            FontId::proportional(t.text.body),
            t.palette.muted,
            weight::REGULAR,
            label.width(),
        );
        let y = label.center().y - g.size().y / 2.0;
        let elided = g.elided;
        if let Some(unit) = self.beside {
            let font = FontId::proportional(t.text.small);
            let unit = unit_text(unit);
            let unit = galley(ui, &unit, font, t.palette.muted, weight::REGULAR);
            let x = (label.right() - unit.size().x).max(label.left() + g.size().x + 8.0);
            let y = label.center().y - unit.size().y / 2.0;
            ui.painter().galley(pos2(x, y), unit, t.palette.muted);
        }
        ui.painter()
            .galley(pos2(label.left(), y), g, t.palette.muted);
        let hover = ui.interact(
            label,
            ui.scope_id().with(("form-label", &self.pointer)),
            Sense::hover(),
        );
        if elided || description.is_some() {
            hover.on_hover_ui(|ui| tip(ui, elided.then_some(&*self.name), description));
        }
        let inner = ui.scope_builder(
            UiBuilder::new()
                .id_salt(("form-control", &self.pointer))
                .max_rect(control)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.spacing_mut().interact_size.y = h;
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                content(ui)
            },
        );
        let button = side_button(
            ui,
            self.look,
            side,
            &self.title,
            pos2(end, if wide { label.top() } else { control.top() }),
        );
        (inner.inner, button)
    }
}

/// The hover text of a field.
fn tip(ui: &mut Ui, name: Option<&str>, description: Option<&str>) {
    ui.set_max_width(ui.spacing().tooltip_width);
    if let Some(name) = name {
        ui.label(crate::text(name, weight::SEMIBOLD));
    }
    if let Some(description) = description {
        ui.label(description);
    }
}

/// The button at the end of a row whose controls end at `at`.
fn side_button(
    ui: &mut Ui,
    look: Look,
    side: Side,
    title: &str,
    at: egui::Pos2,
) -> Option<Response> {
    let (icon, tooltip) = match side {
        Side::None => return None,
        Side::Add => (icons::PLUS, format!("Add {title}")),
        Side::Remove => (icons::X, format!("Remove {title}")),
        Side::Cancel => (icons::X, format!("Do not add {title}")),
    };
    let size = theme_in(ui).sizes.control;
    let rect = Rect::from_min_size(pos2(at.x + look.side - size, at.y), vec2(size, size));
    let builder = UiBuilder::new()
        .id_salt(("form-side", title, side as u8))
        .max_rect(rect);
    // (over the room the row has taken)
    let mut child = ui.new_child(builder);
    Some(icon_button(&mut child, icon, &tooltip, None))
}

/// A message under a field.
fn note_line(ui: &mut Ui, look: Look, note: &FormNote) {
    let p = theme_in(ui).palette;
    let (icon, color) = if note.error {
        (icons::WARNING_CIRCLE, p.error)
    } else {
        (icons::WARNING, p.warning)
    };
    small_line(ui, look, Some(icon), &note.text, color);
}

/// A line of small text under a field, wrapped, after an icon.
fn small_line(ui: &mut Ui, look: Look, icon: Option<&str>, text: &str, color: Color32) {
    let size = theme_in(ui).text.small;
    let at = ui.cursor().min;
    let lead = if icon.is_some() { 16.0 } else { 0.0 };
    if let Some(icon) = icon {
        let g = galley(
            ui,
            icon,
            FontId::proportional(size + 2.0),
            color,
            weight::REGULAR,
        );
        ui.painter().galley(at, g, color);
    }
    let room = Rect::from_min_max(
        pos2(at.x + lead, at.y),
        pos2(look.right.max(at.x + lead + 40.0), f32::INFINITY),
    );
    ui.scope_builder(UiBuilder::new().max_rect(room), |ui| {
        ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).wrap());
    });
    ui.add_space(2.0);
}

/// The ring of a control that has the keyboard's focus and draws none itself.
fn focus_ring(ui: &Ui, response: &Response) {
    super::basic::focus_ring(ui, response, theme_in(ui).radii.control);
}

/// Whether the popup of a control, `open` in this frame, is left with Escape, which takes the
/// focus from its control too.
fn popup_left(ui: &Ui, open: bool) -> bool {
    open && ui.input(|i| i.key_pressed(egui::Key::Escape))
}

/// A unit as it is read: `um^2/s` with its sign for micro and its power.
fn unit_text(unit: &str) -> String {
    let mut text = String::new();
    for part in unit.split_inclusive(|c: char| !c.is_alphanumeric()) {
        match part.strip_prefix("um") {
            Some(rest) if !rest.starts_with(char::is_alphabetic) => {
                text.push_str("\u{b5}m");
                text.push_str(rest);
            }
            _ => text.push_str(part),
        }
    }
    text.replace("^2", "\u{b2}")
        .replace("^3", "\u{b3}")
        .replace('*', "\u{b7}")
}

/// `pointer` with `key` after it.
fn child(pointer: &str, key: &str) -> String {
    format!("{pointer}/{}", key.replace('~', "~0").replace('/', "~1"))
}

/// Whether `pointer` is `outer` or a place inside it.
fn is_in(pointer: &str, outer: &str) -> bool {
    pointer
        .strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The key or index of `pointer` right inside `outer`, unescaped.
fn step(pointer: &str, outer: &str) -> Option<String> {
    let rest = pointer.strip_prefix(outer)?.strip_prefix('/')?;
    let token = rest.split('/').next()?;
    Some(token.replace("~1", "/").replace("~0", "~"))
}

/// What a form keeps from frame to frame, by pointer.
#[derive(Clone, Debug, Default)]
struct Memory {
    /// The groups opened or closed by the user.
    open: BTreeMap<String, bool>,
    /// What is typed and is not the value.
    drafts: BTreeMap<String, Draft>,
    /// The lists that an item is being added to.
    adding: BTreeSet<String>,
    /// The maps that a key is being added to, and the key.
    adding_key: BTreeMap<String, String>,
    /// What is typed as the new key of a map.
    typed_key: BTreeMap<String, String>,
    /// The page of a long list.
    page: BTreeMap<String, usize>,
    /// A place to show once it is drawn, and for how many more frames.
    go_to: Option<(String, u8)>,
}

impl Memory {
    /// Renames the pointers kept, or drops them.
    fn rename(&mut self, name: impl Fn(String) -> Option<String>) {
        fn keys<V>(map: &mut BTreeMap<String, V>, name: &impl Fn(String) -> Option<String>) {
            *map = std::mem::take(map)
                .into_iter()
                .filter_map(|(key, value)| Some((name(key)?, value)))
                .collect();
        }
        keys(&mut self.open, &name);
        keys(&mut self.drafts, &name);
        keys(&mut self.adding_key, &name);
        keys(&mut self.typed_key, &name);
        keys(&mut self.page, &name);
        self.adding = std::mem::take(&mut self.adding)
            .into_iter()
            .filter_map(name)
            .collect();
    }

    /// Forgets what is kept of `pointer` and the places inside it.
    fn forget(&mut self, pointer: &str) {
        self.rename(|key| (!is_in(&key, pointer)).then_some(key));
    }

    /// Forgets item `index` of `list`; what is kept of the items after it moves with them.
    fn forget_item(&mut self, list: &str, index: usize) {
        self.rename(|key| {
            let Some(at) = step(&key, list).and_then(|token| token.parse::<usize>().ok()) else {
                return Some(key);
            };
            match at.cmp(&index) {
                std::cmp::Ordering::Less => Some(key),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => {
                    let old = format!("{list}/{at}");
                    Some(format!("{list}/{}{}", at - 1, &key[old.len()..]))
                }
            }
        });
    }

    /// Shows `pointer` once it is drawn: the value it stands for may be there a frame later.
    fn go_to(&mut self, pointer: String) {
        self.go_to = Some((pointer, 3));
    }
}

/// A form of one value.
///
/// Its state (what is open, what is half typed) is kept under the id of the `Ui` it is shown in
/// and its pointer: forms of two documents are told apart by `push_id`.
pub struct Form<'a> {
    /// The schema that `$ref` points into.
    pub root: &'a Value,
    /// The schema of the value.
    pub schema: &'a Value,
    /// The value. Null is a place without a value, where the form offers to add one (as the first
    /// key of its object).
    pub value: &'a Value,
    /// The place of the value in the whole one, which every pointer of the form starts with.
    pub pointer: &'a str,
    /// The messages. Those of other places are left out.
    pub notes: &'a [FormNote],
    /// The unit of the value at a pointer; an empty one is that of a number without a unit.
    pub units: &'a dyn Fn(&str) -> Option<&'static str>,
    /// Hand-made editors.
    pub editors: &'a mut dyn Editors,
    /// Whether the value is shown and not edited.
    pub read_only: bool,
    /// A place to open, scroll to and focus, given for one frame. One without a field of its own
    /// is shown by the nearest that has one.
    pub reveal: Option<&'a str>,
}

/// Narrower than this, the controls of a form stand under their labels, points.
const STACKED_BELOW: f32 = 250.0;

/// How deep groups are open at first.
const OPEN_DEPTH: usize = 2;

/// How far what is in a group is moved to the right, points.
const INDENT: f32 = 12.0;

/// The most characters of a value shown as JSON.
const MAX_JSON: usize = 4000;

impl Form<'_> {
    /// Draws the form in the width there is. It does not scroll itself: put it in a scroll area.
    pub fn show(self, ui: &mut Ui) -> FormOut {
        let id = ui.make_persistent_id(("voxstrata-form", self.pointer));
        let memory: Memory = ui.ctx().data_mut(|d| d.remove_temp(id)).unwrap_or_default();
        let width = ui.available_width();
        let side = if self.read_only { 0.0 } else { 26.0 };
        let look = Look {
            right: ui.cursor().left() + width,
            column: (width >= STACKED_BELOW).then(|| (width * 0.48).clamp(116.0, 260.0)),
            side,
        };
        let mut drawer = Drawer {
            root: self.root,
            own: self.pointer,
            notes: self.notes,
            units: self.units,
            editors: self.editors,
            read_only: self.read_only,
            reveal: self.reveal.map(Into::into),
            id,
            look,
            memory,
            out: FormOut::default(),
        };
        if drawer.reveal.is_none()
            && let Some((pointer, frames)) = drawer.memory.go_to.take()
        {
            drawer.reveal = Some(pointer.clone());
            drawer.memory.go_to = frames.checked_sub(1).map(|left| (pointer, left));
            ui.ctx().request_repaint();
        }
        let value = (!self.value.is_null()).then_some(self.value);
        let key = self.pointer.rsplit('/').next().unwrap_or_default();
        let place = Place {
            at: self.pointer.into(),
            index: 0,
            into: Holder::Given,
        };
        let name = key.replace("~1", "/").replace("~0", "~");
        let mut field = drawer.make(self.schema, value, self.pointer.into(), &name, place);
        field.required = value.is_some();
        field.bare = true;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            drawer.field(ui, field);
        });
        let Drawer { memory, out, .. } = drawer;
        ui.ctx().data_mut(|d| d.insert_temp(id, memory));
        out
    }
}

/// A form being drawn.
struct Drawer<'a> {
    root: &'a Value,
    /// The pointer of the form.
    own: &'a str,
    notes: &'a [FormNote],
    units: &'a dyn Fn(&str) -> Option<&'static str>,
    editors: &'a mut dyn Editors,
    read_only: bool,
    /// The place to show in this frame, until it is.
    reveal: Option<String>,
    id: Id,
    look: Look,
    memory: Memory,
    out: FormOut,
}

impl<'a> Drawer<'a> {
    /// The field at `pointer`.
    fn make(
        &self,
        schema: &'a Value,
        value: Option<&'a Value>,
        pointer: String,
        name: &str,
        place: Place,
    ) -> Field<'a> {
        Field {
            root: self.root,
            schema,
            value,
            name: name.into(),
            title: name.into(),
            required: false,
            unit: (self.units)(&pointer),
            notes: self
                .notes
                .iter()
                .filter(|note| is_in(&note.pointer, &pointer))
                .collect(),
            read_only: self.read_only,
            reveal: false,
            look: self.look,
            place,
            draft: false,
            item_of: None,
            last: false,
            bare: false,
            beside: None,
            caption: None,
            depth: 0,
            pointer,
        }
    }

    /// Whether the place to show is `pointer` or inside it.
    fn reveals(&self, pointer: &str) -> bool {
        self.reveal.as_deref().is_some_and(|r| is_in(r, pointer))
    }

    /// Draws a field, by its own editor where there is one.
    fn field(&mut self, ui: &mut Ui, mut field: Field<'a>) {
        field.reveal = self.reveals(&field.pointer);
        if field.pointer != self.own || !field.bare {
            let before = ui.cursor().min;
            if let Some(edits) = self.editors.edit(ui, &field) {
                let drawn =
                    Rect::from_min_max(before, pos2(self.look.right, ui.min_rect().bottom()));
                self.own_editor(ui, &field, drawn, edits);
                return;
            }
        }
        let shape = shape(self.root, field.schema);
        self.draw(ui, field, shape);
    }

    /// Takes in what a hand-made editor, drawn at `drawn`, did.
    fn own_editor(&mut self, ui: &Ui, field: &Field<'a>, drawn: Rect, edits: Vec<FormEdit>) {
        if field.reveal {
            self.reveal = None;
            self.memory.go_to = None;
            ui.scroll_to_rect(drawn, None);
        }
        let focused = ui.memory(|m| m.focused());
        if let Some(focused) = focused.and_then(|id| ui.ctx().read_response(id))
            && focused.layer_id == ui.layer_id()
            && drawn.contains(focused.rect.center())
        {
            self.out.focused = Some(field.pointer.clone());
        }
        for edit in edits {
            if field.draft && matches!(edit, FormEdit::Insert(..)) {
                self.added(field);
            }
            if edit == FormEdit::Remove(field.pointer.clone()) {
                if field.draft {
                    self.cancel(field);
                } else {
                    self.remove(field);
                }
            } else {
                self.out.edits.push(edit);
            }
        }
    }

    /// Notes that the item being added has its value.
    fn added(&mut self, field: &Field<'_>) {
        if let Some((parent, _)) = field.pointer.rsplit_once('/') {
            self.memory.adding.remove(parent);
            self.memory.adding_key.remove(parent);
        }
    }

    /// Gives `field` the value `value`.
    fn give(&mut self, field: &Field<'_>, value: Value) {
        if field.value.is_none() {
            self.added(field);
        }
        self.out.edits.push(field.give(value));
    }

    /// Removes the value of `field`.
    fn remove(&mut self, field: &Field<'_>) {
        let parent = field.pointer.rsplit_once('/').map(|(parent, _)| parent);
        match (parent, &field.item_of) {
            // an item of a list: those after it move up
            (Some(list), Some(_)) => {
                let index = field.pointer[list.len() + 1..].parse().unwrap_or_default();
                self.memory.forget_item(list, index);
                self.memory.go_to(list.into());
            }
            _ => {
                self.memory.forget(&field.pointer);
                self.memory.go_to(field.pointer.clone());
            }
        }
        self.out.edits.push(FormEdit::Remove(field.pointer.clone()));
    }

    /// Takes the item being added away again.
    fn cancel(&mut self, field: &Field<'_>) {
        self.memory.forget(&field.pointer);
        self.added(field);
        if let Some((parent, _)) = field.pointer.rsplit_once('/') {
            self.memory.go_to(parent.into());
        }
    }

    /// Draws a field whose schema is read as `shape`.
    fn draw(&mut self, ui: &mut Ui, mut field: Field<'a>, shape: Shape<'a>) {
        if let Kind::Alternatives(schemas) = &shape.kind {
            let chosen = match field.value {
                Some(value) => of_value(self.root, schemas, value),
                // of numbers and tables the number is the one to start with
                None => schemas.first().copied().filter(|schema| {
                    !matches!(
                        schema::shape(self.root, schema).kind,
                        Kind::Group(_) | Kind::Alternatives(_) | Kind::Unknown
                    )
                }),
            };
            let Some(chosen) = chosen else {
                let names: Vec<_> = schemas.iter().map(|s| alternative(self.root, s)).collect();
                let why = format!("This form cannot choose between {}.", names.join(", "));
                return self.json(ui, &field, &shape, &why);
            };
            let others: Vec<_> = schemas
                .iter()
                .filter(|schema| !std::ptr::eq(**schema, chosen))
                .map(|schema| alternative(self.root, schema))
                .collect();
            field.caption = Some(format!(
                "Can also be {}. This form does not switch between them.",
                others.join(", or ")
            ));
            let inner = schema::shape(self.root, chosen);
            let shape = Shape {
                description: shape.description.or(inner.description),
                default: shape.default.or(inner.default),
                nullable: shape.nullable || inner.nullable,
                kind: inner.kind,
            };
            return self.draw(ui, field, shape);
        }
        if let Kind::Unknown = shape.kind {
            return self.json(
                ui,
                &field,
                &shape,
                "This form does not know the schema of it.",
            );
        }
        if let Some(value) = field.value
            && !fits(&shape.kind, value)
        {
            let why = match (value, field.read_only) {
                (Value::Null, _) if shape.nullable => "Null counts as not set.".to_owned(),
                (_, true) => format!("This is not {}.", called(&shape.kind)),
                (_, false) => format!(
                    "This is not {}. Remove it to give another.",
                    called(&shape.kind)
                ),
            };
            // (also a required one: nothing else takes it away)
            field.required = false;
            return self.json(ui, &field, &shape, &why);
        }
        match &shape.kind {
            Kind::Group(group) => self.group(ui, field, &shape, group),
            Kind::List { item, most } => self.list(ui, field, &shape, item, *most),
            Kind::Map { item, keys } => self.map(ui, field, &shape, item, keys.as_deref()),
            _ => self.leaf(ui, &field, &shape),
        }
    }

    /// Whether `field`, drawn now with no field inside it, is the place to show.
    fn shown_now(&mut self, field: &Field<'_>) -> Option<String> {
        let now = self.reveal.take_if(|r| is_in(r, &field.pointer));
        if now.is_some() {
            self.memory.go_to = None;
        }
        now
    }

    /// Notes the focus of the control `response` at `pointer`, and gives it the focus where
    /// `reveal`.
    fn control(&mut self, ui: &Ui, response: &Response, pointer: &str, reveal: bool) {
        if reveal {
            response.request_focus();
            response.scroll_to_me(Some(Align::Center));
        }
        if response.has_focus() {
            self.out.focused = Some(pointer.into());
            if response.gained_focus() && !reveal {
                // the keyboard may go to a control out of view
                ui.scroll_to_rect(response.rect, None);
            }
        }
    }

    /// Gives the control `response` the description of its field as hover text and for assistive
    /// technology, with its unit: there may be no room for it in the control.
    fn describe(&self, response: Response, shape: &Shape<'_>, unit: Option<&str>) -> Response {
        let unit = unit.filter(|unit| !unit.is_empty());
        let unit = unit.map(|unit| format!("Unit: {}", unit_text(unit)));
        let said: Vec<String> = shape
            .description
            .map(prose)
            .into_iter()
            .chain(unit)
            .collect();
        if said.is_empty() {
            return response;
        }
        let said = said.join("\n\n");
        response
            .ctx
            .accesskit_node_builder(response.id, |node| node.set_description(&*said));
        response.on_hover_ui(|ui| tip(ui, None, Some(&said)))
    }

    /// The id of the control at `pointer`.
    fn control_id(&self, pointer: &str) -> Id {
        self.id.with(pointer)
    }

    /// Does what the button at the end of a row is for.
    fn side(&mut self, ui: &Ui, field: &Field<'_>, side: Side, button: Option<&Response>) {
        if let Some(button) = button {
            self.control(ui, button, &field.pointer, false);
        }
        if button.is_some_and(Response::clicked) {
            match side {
                Side::Remove => self.remove(field),
                Side::Cancel => self.cancel(field),
                Side::Add | Side::None => {}
            }
        }
    }

    /// The lines under a field: what is said of it, then its messages.
    fn under(&self, ui: &mut Ui, field: &Field<'_>) {
        if let Some(caption) = &field.caption {
            let muted = theme_in(ui).palette.muted;
            small_line(ui, self.look, None, caption, muted);
        }
        field.show_notes(ui);
    }

    /// A field of one value: a number or a few, a text, a switch or a choice.
    fn leaf(&mut self, ui: &mut Ui, field: &Field<'a>, shape: &Shape<'a>) {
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
    fn json(&mut self, ui: &mut Ui, field: &Field<'a>, shape: &Shape<'a>, why: &str) {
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

    /// The heading of a group, a list or a map: its name, `detail` after it, `summary` in the
    /// column of the controls, and its button. One that is not `openable` has nothing in it.
    fn heading(
        &mut self,
        ui: &mut Ui,
        field: &Field<'a>,
        shape: &Shape<'a>,
        summary: &str,
        detail: Option<&str>,
        openable: bool,
    ) -> Heading {
        let t = theme_in(ui);
        let p = t.palette;
        let inside = self
            .reveal
            .as_deref()
            .is_some_and(|r| r != field.pointer && is_in(r, &field.pointer));
        let mut open = openable
            && (inside
                || *self
                    .memory
                    .open
                    .get(&field.pointer)
                    .unwrap_or(&(field.depth < OPEN_DEPTH)));
        if inside && openable {
            self.memory.open.insert(field.pointer.clone(), true);
        }
        let at = ui.cursor().min;
        let end = self.look.right - self.look.side;
        let rect = Rect::from_min_max(at, pos2(end, at.y + t.sizes.control));
        let sense = if openable {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.allocate_rect(rect, Sense::hover());
        let response = if openable {
            ui.interact(rect, self.control_id(&field.pointer), sense)
        } else {
            response
        };
        if response.clicked() {
            open = !open;
            self.memory.open.insert(field.pointer.clone(), open);
        }
        if openable {
            info(ui, &response, Role::Button, &field.title);
            response
                .ctx
                .accesskit_node_builder(response.id, |node| node.set_expanded(open));
            if response.hovered() {
                ui.painter().rect_filled(rect, t.radii.control, p.raised);
            }
            focus_ring(ui, &response);
        }

        // the button's room, the messages inside a closed one, the summary, the name
        let font = FontId::proportional(t.text.body);
        let mut right = end - 6.0;
        if !open && openable {
            let inside = |error| {
                field
                    .notes
                    .iter()
                    .filter(|n| n.error == error && n.pointer != field.pointer)
                    .count()
            };
            for (count, icon, color) in [
                (inside(false), icons::WARNING, p.warning),
                (inside(true), icons::WARNING_CIRCLE, p.error),
            ] {
                if count > 0 {
                    let text = format!("{icon} {count}");
                    let g = galley(ui, &text, font.clone(), color, weight::MEDIUM);
                    right -= g.size().x;
                    let y = rect.center().y - g.size().y / 2.0;
                    ui.painter().galley(pos2(right, y), g, color);
                    right -= 8.0;
                }
            }
        }
        let caret = if open {
            icons::CARET_DOWN
        } else {
            icons::CARET_RIGHT
        };
        if openable {
            let g = galley(ui, caret, font.clone(), p.muted, weight::REGULAR);
            let y = rect.center().y - g.size().y / 2.0;
            ui.painter().galley(pos2(rect.left(), y), g, p.muted);
        }
        let left = rect.left() + if openable { 16.0 } else { 0.0 };
        // the summary stands in the column of the controls, else after the name
        let column = self.look.column.map(|width| end - width);
        let summary_width = galley(ui, summary, font.clone(), p.muted, weight::REGULAR)
            .size()
            .x;
        let name_end = match column {
            _ if summary.is_empty() => right,
            Some(column) => column - 8.0,
            None => right - summary_width - 8.0,
        };
        let (color, weight) = if openable {
            (p.text, weight::SEMIBOLD)
        } else {
            (p.muted, weight::REGULAR)
        };
        let g = galley_within(
            ui,
            &field.name,
            font.clone(),
            color,
            weight,
            name_end - left,
        );
        let elided = g.elided;
        let y = rect.center().y - g.size().y / 2.0;
        let after = left + g.size().x + 8.0;
        ui.painter().galley(pos2(left, y), g, color);
        if let Some(detail) = detail {
            let g = galley_within(
                ui,
                detail,
                font.clone(),
                p.text,
                weight::REGULAR,
                name_end - after,
            );
            ui.painter().galley(pos2(after, y), g, p.text);
        }
        if !summary.is_empty() {
            let x = column.map_or(after, |column| column + 6.0);
            let g = galley_within(
                ui,
                summary,
                font,
                p.muted,
                weight::REGULAR,
                (right - x).max(0.0),
            );
            ui.painter().galley(pos2(x, y), g, p.muted);
        }
        let description = shape.description.map(prose);
        if elided || description.is_some() {
            response
                .clone()
                .on_hover_ui(|ui| tip(ui, elided.then_some(&*field.name), description.as_deref()));
        }

        let side = if field.value.is_none() && !field.draft && !field.read_only {
            Side::Add
        } else {
            field.side()
        };
        let button = side_button(ui, self.look, side, &field.title, pos2(end, at.y));
        if openable {
            // one that is asked for itself, or for a place in it that has no field
            let reveal =
                self.reveal.as_deref() == Some(&*field.pointer) && self.shown_now(field).is_some();
            self.control(ui, &response, &field.pointer, reveal);
        } else if self.reveals(&field.pointer) {
            self.shown_now(field);
            match &button {
                Some(button) => self.control(ui, button, &field.pointer, true),
                None => response.scroll_to_me(Some(Align::Center)),
            }
        }
        let add = side == Side::Add && button.as_ref().is_some_and(Response::clicked);
        self.side(ui, field, side, button.as_ref());
        Heading {
            response,
            open,
            add,
        }
    }

    /// Draws `content` moved to the right, beside a line that says what it belongs to.
    fn indented(&mut self, ui: &mut Ui, bare: bool, content: impl FnOnce(&mut Self, &mut Ui)) {
        if bare {
            return content(self, ui);
        }
        let line = theme_in(ui).palette.line;
        let room = ui.available_rect_before_wrap();
        let room = room.with_min_x(room.left() + INDENT);
        let drawn = ui
            .scope_builder(UiBuilder::new().max_rect(room), |ui| content(self, ui))
            .response
            .rect;
        let x = (drawn.left() - INDENT + 6.0).round() + 0.5;
        ui.painter()
            .vline(x, drawn.y_range(), Stroke::new(1.0, line));
    }

    /// Shows the messages at `field` itself, and those inside it at a place that is none of
    /// `drawn`.
    fn own_notes(&mut self, ui: &mut Ui, field: &Field<'a>, drawn: impl Fn(&str) -> bool) {
        for note in &field.notes {
            if step(&note.pointer, &field.pointer).is_none_or(|key| !drawn(&key)) {
                note_line(ui, self.look, note);
            }
        }
    }

    /// Focuses `heading` where the place asked for is in `field` but none of `drawn`.
    fn stands_for(
        &mut self,
        ui: &Ui,
        field: &Field<'a>,
        heading: Option<&Response>,
        drawn: impl Fn(&str) -> bool,
    ) {
        let inside = self.reveal.as_deref().map(|r| step(r, &field.pointer));
        let undrawn = match inside {
            Some(Some(key)) => self.reveals(&field.pointer) && !drawn(&key),
            Some(None) => self.reveals(&field.pointer),
            None => false,
        };
        if undrawn {
            self.shown_now(field);
            match heading {
                Some(heading) => self.control(ui, heading, &field.pointer, true),
                None => ui.scroll_to_cursor(Some(Align::Center)),
            }
        }
    }

    fn group(&mut self, ui: &mut Ui, field: Field<'a>, shape: &Shape<'a>, group: &Group<'a>) {
        let Some(object) = field.value.and_then(Value::as_object) else {
            let summary = match (shape.default, field.required) {
                (Some(_), _) => "default",
                (None, true) => "missing",
                (None, false) => "not set",
            };
            let heading = self.heading(ui, &field, shape, summary, None, false);
            self.under(ui, &field);
            if heading.add {
                self.memory.open.insert(field.pointer.clone(), true);
                self.memory.go_to(field.pointer.clone());
                self.give(
                    &field,
                    list::start(self.root, field.schema).unwrap_or_default(),
                );
            }
            return;
        };
        let known = |key: &str| {
            group.fields.iter().any(|(known, _)| *known == key) || object.contains_key(key)
        };
        let mut heading = None;
        if !field.bare {
            // an item of a list is told by its first text
            let detail = field.item_of.as_ref().and_then(|_| {
                let texts = group
                    .fields
                    .iter()
                    .filter_map(|(key, _)| object.get(*key)?.as_str());
                texts.into_iter().next()
            });
            let drawn = self.heading(ui, &field, shape, "", detail, true);
            if !drawn.open {
                self.own_notes(ui, &field, |_| true);
                return;
            }
            heading = Some(drawn.response);
        }
        self.stands_for(ui, &field, heading.as_ref(), known);
        self.indented(ui, field.bare, |form, ui| {
            if let Some(caption) = &field.caption {
                let muted = theme_in(ui).palette.muted;
                small_line(ui, form.look, None, caption, muted);
            }
            form.own_notes(ui, &field, known);
            for (key, schema) in &group.fields {
                let place = Place {
                    at: child(&field.pointer, key),
                    index: object.len(),
                    into: Holder::Given,
                };
                let mut inner = form.make(schema, object.get(*key), place.at.clone(), key, place);
                inner.required = group.required.contains(key);
                inner.depth = field.depth + usize::from(!field.bare);
                match group.kept_out_by(key, object) {
                    Some(other) if inner.value.is_none() => form.kept_out(ui, &inner, other),
                    _ => form.field(ui, inner),
                }
            }
            if !group.apart.is_empty()
                && !group
                    .apart
                    .iter()
                    .flatten()
                    .any(|key| object.contains_key(*key))
            {
                let sets: Vec<_> = group.apart.iter().map(|set| set.join(" with ")).collect();
                let muted = theme_in(ui).palette.muted;
                let text = format!("Give one of these: {}.", sets.join(", or "));
                small_line(ui, form.look, None, &text, muted);
            }
            for (key, value) in object {
                if !group.fields.iter().any(|(known, _)| known == key) {
                    let pointer = child(&field.pointer, key);
                    let place = Place {
                        at: pointer.clone(),
                        index: object.len(),
                        into: Holder::Given,
                    };
                    let inner = form.make(&Value::Null, Some(value), pointer, key, place);
                    let shape = schema::shape(form.root, inner.schema);
                    form.json(ui, &inner, &shape, "The schema has no field of this name.");
                }
            }
        });
    }

    /// The row of a key that another one keeps out.
    fn kept_out(&mut self, ui: &mut Ui, field: &Field<'a>, other: &str) {
        let reveal = self.shown_now(field).is_some();
        let t = theme_in(ui);
        let said = format!("not with {other}");
        let why = format!("Only one of {} and {other} can be given.", field.name);
        let shape = schema::shape(self.root, field.schema);
        let description = shape.description.map(prose);
        let (response, _) = field.line(ui, description.as_deref(), false, Side::None, |ui| {
            ui.add_space(6.0);
            let text = RichText::new(said).color(t.palette.muted);
            ui.add(egui::Label::new(text).truncate())
        });
        let response = response.on_hover_text(why);
        if reveal {
            response.scroll_to_me(Some(Align::Center));
        }
        field.show_notes(ui);
    }
}

/// A heading that is drawn.
struct Heading {
    response: Response,
    /// Whether what is in it is to be drawn.
    open: bool,
    /// Whether its button to add was pressed.
    add: bool,
}

/// What is said of a half-made number.
fn not_yet(whole: bool) -> String {
    let number = if whole { "a whole number" } else { "a number" };
    format!("This is not {number} yet: it is not written.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_shown_with_their_signs() {
        assert_eq!(unit_text("um^2/s"), "\u{b5}m\u{b2}/s");
        assert_eq!(unit_text("mM*um/s"), "mM\u{b7}\u{b5}m/s");
        assert_eq!(unit_text("um^3/(s*Pa)"), "\u{b5}m\u{b3}/(s\u{b7}Pa)");
        assert_eq!(unit_text("lumen"), "lumen");
    }

    #[test]
    fn what_is_kept_of_the_items_moves_with_them() {
        let mut memory = Memory::default();
        for key in ["/a/0", "/a/1", "/a/1/b", "/a/2/b", "/a/10", "/ab/1"] {
            memory.open.insert(key.into(), true);
        }
        memory.forget_item("/a", 1);
        let keys: Vec<_> = memory.open.keys().map(String::as_str).collect();
        assert_eq!(keys, ["/a/0", "/a/1/b", "/a/9", "/ab/1"]);
        memory.forget("/a");
        assert_eq!(memory.open.len(), 1);
    }

    #[test]
    fn a_pointer_is_split_and_escaped() {
        assert_eq!(child("/a", "x/y~z"), "/a/x~1y~0z");
        assert_eq!(step("/a/x~1y~0z/0", "/a").as_deref(), Some("x/y~z"));
        assert_eq!(step("/ab", "/a"), None);
        assert!(is_in("/a/b", "/a") && is_in("/a", "") && !is_in("/ab", "/a"));
    }
}

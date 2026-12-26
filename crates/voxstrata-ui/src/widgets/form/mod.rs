//! A form made from a JSON Schema: it shows a JSON value and says what the user changes in it.
//!
//! The form keeps no copy of the value: it draws the one it is given and returns the edits for
//! its owner to do ([`FormEdit`]). A field without a value shows what the schema says is taken
//! then and writes nothing until it is edited. What a schema says that the form cannot express
//! is shown as it is, with the reason, and is not edited.

mod leaf;
mod list;
mod number;
mod own;
mod schema;

use std::collections::{BTreeMap, BTreeSet};

use egui::{
    Align, Color32, FontId, Id, Layout, Rect, Response, RichText, Role, Sense, Stroke, Ui,
    UiBuilder, pos2, vec2,
};
use serde_json::Value;

use super::{galley, galley_within, icon_button};
use crate::{icons, theme_in, weight};
pub use list::start;
use number::{Draft, info};
pub use own::{Choice, ChoiceBox, NumberEdit, TextField, line_under, one_line, unseen};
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
    /// pointer: an editor may so draw a [`Form`] of its field, at [`Field::at`]. An editor shows the messages of its
    /// field: [`Field::row`] and a [`Form`] do, else [`Field::show_notes`].
    fn edit(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>>;

    /// Draws what is in `field`, an object or a list that is there and open, under the heading the
    /// form draws of it. `None`: the form draws the fields in it. As [`Editors::edit`] it is not
    /// asked for the form's own pointer. The messages at the field itself are shown already, those
    /// inside it are the editor's to show.
    fn inside(&mut self, _ui: &mut Ui, _field: &Field<'_>) -> Option<Vec<FormEdit>> {
        None
    }

    /// Whether an editor switches the value at `pointer` between the shapes it may have, so that
    /// the form does not say of it that it cannot.
    fn switches(&self, _pointer: &str) -> bool {
        false
    }

    /// What is said beside the number of `field`, as its value in another unit; the empty text
    /// where there is none to say and the numbers around it have one: they keep one column. `None`:
    /// the number has the room.
    fn also(&self, _field: &Field<'_>) -> Option<String> {
        None
    }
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
    /// Whether there is a null, which the value replaces.
    null: bool,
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
    /// The place to be shown now, the field's own or one inside it: what takes the keyboard there
    /// asks for the focus. It is for [`Form::reveal`] of a form in the editor.
    pub reveal: Option<String>,
    look: Look,
    /// The id of the form it is in, which what is typed in it is kept under.
    form: Id,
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
    /// What is said of it after its description.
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
        if self.place.null {
            return FormEdit::Set(self.place.at.clone(), value);
        }
        FormEdit::Insert(self.place.at.clone(), self.place.index, value)
    }

    /// What the schema says the field means.
    pub fn description(&self) -> Option<String> {
        shape(self.root, self.schema).description.map(prose)
    }

    /// [`Field::description`] and what the form says of the field after it.
    fn said(&self, shape: &Shape<'_>) -> Option<String> {
        let said = shape.description.map(prose).into_iter();
        let said: Vec<_> = said.chain(self.caption.clone()).collect();
        (!said.is_empty()).then(|| said.join("\n\n"))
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

    /// Draws the row of a field that has no value as the form draws one of a list or a group: the
    /// word for that in the column of the controls, the button that adds the value at the end of
    /// the row, and its messages under them. Returns that button, where the field can be edited.
    pub fn absent_row(&self, ui: &mut Ui) -> Option<Response> {
        let description = self.description();
        let side = match self.read_only {
            true => Side::None,
            false => Side::Add,
        };
        let word = self.absent(None);
        let (_, button) = self.line(ui, description.as_deref(), false, side, |ui| {
            let t = theme_in(ui);
            let (muted, room) = (t.palette.muted, ui.max_rect());
            // (where a heading has its summary)
            let font = FontId::proportional(t.text.body);
            let width = (room.width() - 6.0).max(0.0);
            let g = galley_within(ui, &word, font, muted, weight::REGULAR, width);
            let at = pos2(room.left() + 6.0, room.center().y - g.size().y / 2.0);
            ui.painter().galley(at, g, muted);
            let said = ui.allocate_rect(room, Sense::hover());
            info(ui, &said, Role::Label, &word);
        });
        self.show_notes(ui);
        button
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
        let line = if wide { label } else { control };
        let at = pos2(end, line.center().y - h / 2.0);
        let button = side_button(ui, self.look, side, &self.title, at);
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
    let icon = icon.map(|icon| (icon, color));
    small_line_to(ui, look.right, icon, text, color);
}

/// [`small_line`], which ends at `right`, with a colour of its own for the icon.
fn small_line_to(
    ui: &mut Ui,
    right: f32,
    icon: Option<(&str, Color32)>,
    text: &str,
    color: Color32,
) {
    let size = theme_in(ui).text.small;
    let at = ui.cursor().min;
    let lead = if icon.is_some() { 16.0 } else { 0.0 };
    if let Some((icon, color)) = icon {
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
        pos2(right.max(at.x + lead + 40.0), f32::INFINITY),
    );
    ui.scope_builder(UiBuilder::new().max_rect(room), |ui| {
        ui.add(egui::Label::new(RichText::new(text).size(size).color(color)).wrap());
    });
    ui.add_space(2.0);
}

/// Draws `content` moved to the right, beside a line that says what it belongs to.
fn indented<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let line = theme_in(ui).palette.line;
    let room = ui.available_rect_before_wrap();
    let room = room.with_min_x(room.left() + INDENT);
    let drawn = ui.scope_builder(UiBuilder::new().max_rect(room), content);
    let rect = drawn.response.rect;
    let x = (rect.left() - INDENT + 6.0).round() + 0.5;
    ui.painter()
        .vline(x, rect.y_range(), Stroke::new(1.0, line));
    drawn.inner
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

/// Gives the control `response` what is `said` of its field as hover text and for assistive
/// technology, with its unit: there may be no room for it in the control.
fn describe(response: Response, said: Option<String>, unit: Option<&str>) -> Response {
    let unit = unit.filter(|unit| !unit.is_empty());
    let unit = unit.map(|unit| format!("Unit: {}", unit_text(unit)));
    let said: Vec<String> = said.into_iter().chain(unit).collect();
    if said.is_empty() {
        return response;
    }
    let said = said.join("\n\n");
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_description(&*said));
    response.on_hover_ui(|ui| tip(ui, None, Some(&said)))
}

/// A unit as it is read: `um^2/s` with its sign for micro and its power.
pub fn unit_text(unit: &str) -> String {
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
    /// The page of a long list or map, and of the many keys of a group that are not known.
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

    /// Forgets what is half typed inside `pointer`, whose value is given anew.
    fn forget_typed(&mut self, pointer: &str) {
        let kept = |key: &str| !is_in(key, pointer);
        self.drafts.retain(|key, _| kept(key));
        self.typed_key.retain(|key, _| kept(key));
        self.adding.retain(|key| kept(key));
        self.adding_key.retain(|key, _| kept(key));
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

/// Where the value of a [`Form`] is, or is put where it is not there. It is made from the whole value
/// or from a field, so that the edits of the form are ones that the whole value takes.
///
/// A place that is not there and one that holds null, as a file may, are both shown as one without
/// a value. What the user gives is inserted at the first, after the other keys of its object
/// ([`FormEdit::Insert`]), and replaces the null of the second ([`FormEdit::Set`]).
#[derive(Clone, Debug)]
pub struct FormPlace<'a> {
    /// The value, where there is one that is not null.
    value: Option<&'a Value>,
    pointer: String,
    name: String,
    title: String,
    place: Place,
    /// Whether there is no such place, neither with a value nor for one.
    nowhere: bool,
    /// How the rows around it are laid out, where it is a field of a form.
    look: Option<Look>,
    /// What the numbers of a row are, where its list is a table.
    columns: Option<[String; 2]>,
    /// Whether a value that is there may be removed by the form of it.
    removable: bool,
}

impl<'a> FormPlace<'a> {
    /// The place `pointer` (RFC 6901) of the value `whole`. These are places:
    ///
    /// - what is there, a null included;
    /// - a key that an object which is there does not have: the value is added under it;
    /// - in a list that is there, the number that is its length: the value is added as its last
    ///   item, and the pointer is that item's from then on.
    ///
    /// Any other pointer is none: one further past the end of a list, one that is no number there
    /// (`-` too, which would name a new item again after each edit), or one in something that is
    /// not there or holds nothing. A [`Form`] of it says so and makes no edit. A pointer may so
    /// outlive its item, which an undo took away.
    pub fn of(whole: &'a Value, pointer: &str) -> FormPlace<'a> {
        let there = whole.pointer(pointer);
        let (parent, key) = pointer.rsplit_once('/').unwrap_or_default();
        let new = match whole.pointer(parent) {
            _ if there.is_some() => None,
            // an item is added to its list, a key at its own place
            Some(Value::Array(items)) if key == items.len().to_string() => {
                Some((parent, items.len()))
            }
            Some(Value::Object(keys)) if pointer.starts_with('/') => Some((pointer, keys.len())),
            _ => None,
        };
        let nowhere = there.is_none() && new.is_none();
        let (at, index) = new.unwrap_or((pointer, 0));
        let name = key.replace("~1", "/").replace("~0", "~");
        FormPlace {
            value: there.filter(|value| !value.is_null()),
            pointer: pointer.into(),
            title: name.clone(),
            name,
            place: Place {
                at: at.into(),
                index,
                into: Holder::Given,
                null: there.is_some_and(Value::is_null),
            },
            nowhere,
            look: None,
            columns: None,
            removable: false,
        }
    }

    /// Shows the list there, of rows of two numbers, as a table: `columns` say over the numbers
    /// what each is, with its unit, and the numbers have the room.
    pub fn table(mut self, columns: [String; 2]) -> FormPlace<'a> {
        self.columns = Some(columns);
        self
    }

    /// Lets the form remove the value there, as one that its parent does not require.
    pub fn optional(mut self) -> FormPlace<'a> {
        self.removable = true;
        self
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
    /// The place of the value in the whole one, and the value: [`FormPlace::of`] the whole one, or
    /// [`Field::at`] in a hand-made editor.
    pub at: FormPlace<'a>,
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

/// The width of the column of the buttons beside the rows of a form that is edited, points.
pub const FORM_SIDE: f32 = 26.0;

/// Narrower than this, the controls of a form stand under their labels, points.
const STACKED_BELOW: f32 = 250.0;

/// The width of the controls of a form that is `width` wide, for a row beside it; none where they
/// stand under their labels. They end [`FORM_SIDE`] before its right edge where it is edited.
pub fn control_width(width: f32) -> Option<f32> {
    (width >= STACKED_BELOW).then(|| (width * 0.48).clamp(116.0, 260.0))
}

/// How deep groups are open at first.
const OPEN_DEPTH: usize = 2;

/// How far what is in a group is moved to the right, points.
const INDENT: f32 = 12.0;

/// The width of the numbers of the rows of a table, points.
const ROW_NUMBER: f32 = 40.0;

impl Form<'_> {
    /// Draws the form in the width there is. It does not scroll itself: put it in a scroll area.
    pub fn show(self, ui: &mut Ui) -> FormOut {
        let FormPlace {
            value,
            pointer,
            name,
            title,
            place,
            nowhere,
            look: around,
            columns,
            removable,
        } = self.at;
        let id = ui.make_persistent_id(("voxstrata-form", &pointer));
        let memory: Memory = ui.ctx().data_mut(|d| d.remove_temp(id)).unwrap_or_default();
        let width = ui.available_width();
        let side = if self.read_only { 0.0 } else { FORM_SIDE };
        let mut look = Look {
            right: ui.cursor().left() + width,
            column: control_width(width),
            side,
        };
        if columns.is_some() {
            look.column = Some((width - side - ROW_NUMBER - 8.0).max(0.0));
        } else if let Some(around) = around
            && around.column.is_none_or(|column| column + 60.0 < width)
        {
            // its controls stand in the column of those around it
            look.column = around.column;
        }
        if nowhere {
            // (what was half typed in it went with the place)
            ui.ctx().data_mut(|d| d.remove_temp::<Memory>(id));
            let text = format!("There is no place {pointer} in the value: nothing to edit.");
            let muted = theme_in(ui).palette.muted;
            small_line(ui, look, Some(icons::INFO), &text, muted);
            return FormOut::default();
        }
        let mut drawer = Drawer {
            root: self.root,
            own: &pointer,
            notes: self.notes,
            units: self.units,
            editors: self.editors,
            read_only: self.read_only,
            reveal: self.reveal.map(Into::into),
            id,
            look,
            nested: around.is_some(),
            columns,
            memory,
            out: FormOut::default(),
        };
        if drawer.reveal.is_none()
            && let Some((to, frames)) = drawer.memory.go_to.take()
        {
            drawer.reveal = Some(to.clone());
            drawer.memory.go_to = frames.checked_sub(1).map(|left| (to, left));
            ui.ctx().request_repaint();
        }
        let mut field = drawer.make(self.schema, value, pointer.clone(), &name, place);
        field.title = title;
        field.required = value.is_some() && !removable;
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
    /// Whether it is the form of a field of another one.
    nested: bool,
    /// [`FormPlace::table`].
    columns: Option<[String; 2]>,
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
            reveal: None,
            look: self.look,
            form: self.id,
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

    /// The place to show, where it is `pointer` or inside it.
    fn asked_in(&self, pointer: &str) -> Option<String> {
        self.reveal.clone().filter(|r| is_in(r, pointer))
    }

    /// Draws what is in `field` by its own editor; whether there is one.
    fn inside(&mut self, ui: &mut Ui, field: &Field<'a>) -> bool {
        if field.bare {
            return false;
        }
        let mut field = field.clone();
        field.reveal = self.asked_in(&field.pointer);
        let before = ui.cursor().min;
        let Some(edits) = self.editors.inside(ui, &field) else {
            return false;
        };
        let drawn = Rect::from_min_max(before, pos2(self.look.right, ui.min_rect().bottom()));
        self.own_editor(ui, &field, drawn, edits);
        true
    }

    /// Draws a field, by its own editor where there is one.
    fn field(&mut self, ui: &mut Ui, mut field: Field<'a>) {
        field.reveal = self.asked_in(&field.pointer);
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
        let focused = ui.memory(|m| m.focused());
        // (not by its response: egui takes the focus from a widget that is read in the pass of a
        // click elsewhere, as on the message that led here)
        let focused = focused.is_some_and(|id| {
            ui.ctx().viewport(|viewport| {
                let widget = viewport.this_pass.widgets.get(id);
                widget.is_some_and(|widget| {
                    widget.layer_id == ui.layer_id() && drawn.contains(widget.rect.center())
                })
            })
        });
        if focused {
            self.out.focused = Some(field.pointer.clone());
        }
        if field.reveal.is_some() {
            self.reveal = None;
            self.memory.go_to = None;
            // (what took the focus is scrolled to: the editor may be longer than what is in sight)
            if !focused {
                ui.scroll_to_rect(drawn, None);
            }
        }
        for edit in edits {
            // (of a list that is null, the first item replaces it)
            if field.draft && !matches!(edit, FormEdit::Remove(_)) {
                self.added(field);
            }
            if edit == FormEdit::Remove(field.pointer.clone()) {
                if field.draft {
                    self.cancel(field);
                } else {
                    self.remove(field);
                }
            } else {
                if let FormEdit::Set(at, Value::Object(_) | Value::Array(_)) = &edit {
                    self.memory.forget_typed(at);
                }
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
            let switched = self.editors.switches(&field.pointer);
            let Some(chosen) = chosen else {
                let names: Vec<_> = schemas.iter().map(|s| alternative(self.root, s)).collect();
                // (an editor that switches says itself what is wrong)
                let why = match switched {
                    true => String::new(),
                    false => format!("This form cannot choose between {}.", names.join(", ")),
                };
                return self.json(ui, &field, &shape, &why);
            };
            let others: Vec<_> = schemas
                .iter()
                .filter(|schema| !std::ptr::eq(**schema, chosen))
                .map(|schema| alternative(self.root, schema))
                .collect();
            field.caption = (!switched).then(|| {
                let others = others.join(", or ");
                format!("Can also be {others}. This form does not switch between them.")
            });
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
            Sense::focusable_noninteractive()
        };
        let response = ui.allocate_rect(rect, Sense::hover());
        // one that is not there and cannot be added takes the focus too, to be shown and read
        let fixed = !openable && field.read_only;
        let response = if openable || fixed {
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
        if fixed {
            info(ui, &response, Role::Label, &field.title);
            response
                .ctx
                .accesskit_node_builder(response.id, |node| node.set_description(summary));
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
        let description = field.said(shape);
        if let Some(description) = description.as_deref().filter(|_| openable) {
            response
                .ctx
                .accesskit_node_builder(response.id, |node| node.set_description(description));
        }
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
        if fixed {
            let reveal = self.shown_now(field).is_some();
            self.control(ui, &response, &field.pointer, reveal);
        } else if openable {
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

    /// Draws `content` moved to the right, but in the form's own place.
    fn indented(&mut self, ui: &mut Ui, bare: bool, content: impl FnOnce(&mut Self, &mut Ui)) {
        if bare {
            return content(self, ui);
        }
        indented(ui, |ui| content(self, ui));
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
            field.show_notes(ui);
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
            // (without a heading there is nothing to say it on hover)
            if let Some(caption) = field.caption.as_ref().filter(|_| field.bare) {
                let muted = theme_in(ui).palette.muted;
                small_line(ui, form.look, None, caption, muted);
            }
            form.own_notes(ui, &field, known);
            if form.inside(ui, &field) {
                return;
            }
            for (key, schema) in &group.fields {
                let place = Place {
                    at: child(&field.pointer, key),
                    index: object.len(),
                    into: Holder::Given,
                    null: false,
                };
                let mut inner = form.make(schema, object.get(*key), place.at.clone(), key, place);
                inner.required = group.required.contains(key);
                if form.nested && field.bare {
                    // (it is one of several forms in a form)
                    inner.title = format!("{} {key}", field.title);
                }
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
            let unknown: Vec<_> = object
                .iter()
                .filter(|(key, _)| !group.fields.iter().any(|(known, _)| known == key))
                .collect();
            let page = form.pages_of_keys(
                ui,
                &field,
                "unknown keys",
                unknown.iter().map(|(key, _)| key.as_str()),
            );
            for (key, value) in &unknown[page] {
                let pointer = child(&field.pointer, key);
                let place = Place {
                    at: pointer.clone(),
                    index: object.len(),
                    into: Holder::Given,
                    null: false,
                };
                let inner = form.make(&Value::Null, Some(value), pointer, key, place);
                let shape = schema::shape(form.root, inner.schema);
                form.json(ui, &inner, &shape, "The schema has no field of this name.");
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
        let id = self.control_id(&field.pointer);
        let (response, _) = field.line(ui, description.as_deref(), false, Side::None, |ui| {
            let room = ui.max_rect();
            ui.add_space(6.0);
            let text = RichText::new(said).color(t.palette.muted);
            ui.add(egui::Label::new(text).truncate());
            // (it takes the focus, to be shown and read)
            ui.interact(room, id, Sense::focusable_noninteractive())
        });
        info(ui, &response, Role::Label, &field.title);
        response
            .ctx
            .accesskit_node_builder(response.id, |node| node.set_description(&*why));
        focus_ring(ui, &response);
        self.control(ui, &response, &field.pointer, reveal);
        response.on_hover_text(why);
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
        for key in ["/a", "/a/b", "/ab"] {
            memory.open.insert(key.into(), true);
            memory.drafts.insert(key.into(), Draft::default());
        }
        memory.forget_typed("/a");
        let left: Vec<_> = memory.drafts.keys().map(String::as_str).collect();
        assert_eq!((left, memory.open.len()), (vec!["/ab"], 4));
    }

    #[test]
    fn a_pointer_is_split_and_escaped() {
        assert_eq!(child("/a", "x/y~z"), "/a/x~1y~0z");
        assert_eq!(step("/a/x~1y~0z/0", "/a").as_deref(), Some("x/y~z"));
        assert_eq!(step("/ab", "/a"), None);
        assert!(is_in("/a/b", "/a") && is_in("/a", "") && !is_in("/ab", "/a"));
    }
}

//! The form component, operated through the accessibility tree: its edits are done by the
//! document they are for, on schemas written here and on those of the contracts.

use egui::accesskit::{Role, Toggled};
use egui::{Key, Ui};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use voxstrata_doc::command::{At, Command, Edit, History, Part};
use voxstrata_ui::widgets::form::{
    Choice, ChoiceBox, Editors, Field, Form, FormEdit, FormNote, FormOut, FormPlace, NoEditors,
};
use voxstrata_ui::{ThemeKind, install};
use web_time::Instant;

/// A form over a value that its edits are done on, as the window does.
struct App {
    schema: Value,
    pointer: String,
    history: History,
    notes: Vec<FormNote>,
    units: fn(&str) -> Option<&'static str>,
    editors: Box<dyn Editors>,
    read_only: bool,
    /// Given to the form for one frame.
    reveal: Option<String>,
    /// Every edit made so far.
    edits: Vec<FormEdit>,
    focused: Option<String>,
}

impl App {
    fn new(schema: Value, value: Value) -> App {
        App {
            schema,
            pointer: String::new(),
            history: History::new(value, Value::Null),
            notes: Vec::new(),
            units: |_| None,
            editors: Box::new(NoEditors),
            read_only: false,
            reveal: None,
            edits: Vec::new(),
            focused: None,
        }
    }

    fn value(&self) -> &Value {
        self.history.value(Part::Study)
    }

    fn ui(&mut self, ui: &mut Ui) {
        let reveal = self.reveal.take();
        let schema = self.schema.clone();
        let whole = self.value().clone();
        let FormOut { edits, focused } = Form {
            root: &schema,
            schema: &schema,
            at: FormPlace::of(&whole, &self.pointer),
            notes: &self.notes,
            units: &self.units,
            editors: self.editors.as_mut(),
            read_only: self.read_only,
            reveal: reveal.as_deref(),
        }
        .show(ui);
        self.focused = focused;
        if edits.is_empty() {
            return;
        }
        self.edits.extend(edits.clone());
        let command = Command {
            label: "edit".into(),
            edits: edits.into_iter().map(doc_edit).collect(),
            merge: None,
        };
        self.history
            .apply(command, Instant::now())
            .expect("the document does every edit of the form");
    }
}

fn doc_edit(edit: FormEdit) -> Edit {
    let at = |pointer: String| At {
        part: Part::Study,
        pointer,
    };
    match edit {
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
    }
}

fn harness(app: App) -> Harness<'static, App> {
    sized(app, 340.0, 900.0)
}

fn sized(app: App, width: f32, height: f32) -> Harness<'static, App> {
    let mut h = Harness::builder()
        .with_size([width, height])
        .with_max_steps(64)
        .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
        .build_ui_state(
            |ui, app: &mut App| {
                egui::ScrollArea::vertical().show(ui, |ui| app.ui(ui));
            },
            app,
        );
    h.run();
    h
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": properties,
        "required": required,
    })
}

fn text_field(h: &Harness<'static, App>, name: &str) -> String {
    h.get_by_role_and_label(Role::TextInput, name)
        .value()
        .unwrap_or_default()
}

fn type_into(h: &mut Harness<'static, App>, name: &str, text: &str) {
    let field = h.get_by_role_and_label(Role::TextInput, name);
    field.focus();
    h.run();
    h.get_by_role_and_label(Role::TextInput, name)
        .type_text(text);
    h.run();
}

fn click(h: &mut Harness<'static, App>, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.run();
}

fn note(pointer: &str, text: &str) -> FormNote {
    FormNote {
        pointer: pointer.into(),
        error: true,
        text: text.into(),
    }
}

/// A schema with each kind the form draws.
fn every_kind() -> Value {
    let mut schema = object(
        json!({
            "version": {"const": "test/1", "type": "string"},
            "name": {"type": "string", "description": "What it is called."},
            "length": {"type": "number", "default": 600.0},
            "count": {"type": "integer"},
            "maybe": {"type": ["number", "null"]},
            "on": {"type": "boolean", "default": true},
            "axis": {"enum": ["x", "y"]},
            "phase": {"$ref": "#/$defs/Phase"},
            "centre": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
            "times": {"type": "array", "items": {"type": "number"}},
            "totals": {
                "type": "object",
                "additionalProperties": {"type": "number"},
                "propertyNames": {"$ref": "#/$defs/Tree"},
            },
            "size": {"anyOf": [{"$ref": "#/$defs/Size"}, {"type": "null"}]},
        }),
        &["version", "name"],
    );
    schema["$defs"] = json!({
        "Phase": {"oneOf": [
            {"const": "blood", "description": "In the blood."},
            {"const": "bile", "description": "In the bile."},
        ]},
        "Tree": {"oneOf": [{"const": "A"}, {"const": "P"}]},
        "Size": object(json!({"wall": {"type": "number"}}), &["wall"]),
    });
    schema
}

fn every_value() -> Value {
    json!({
        "version": "test/1", "name": "liver", "length": 300.0, "count": 4, "maybe": 1.5,
        "on": false, "axis": "y", "phase": "bile", "centre": [1, 2, 3], "times": [0, 10],
        "totals": {"A": 7}, "size": {"wall": 5},
    })
}

#[test]
fn a_form_draws_every_kind_of_the_schema() {
    let mut h = harness(App::new(every_kind(), every_value()));
    for (name, value) in [
        ("version", "test/1"),
        ("name", "liver"),
        ("length", "300"),
        ("count", "4"),
        ("maybe", "1.5"),
        ("centre 1", "1"),
        ("centre 3", "3"),
        ("times 2", "10"),
        ("totals A", "7"),
        ("wall", "5"),
    ] {
        assert_eq!(text_field(&h, name), value, "{name}");
    }
    for (name, value) in [("axis", "y"), ("phase", "bile")] {
        let combo = h.get_by_role_and_label(Role::ComboBox, name);
        assert_eq!(combo.value().as_deref(), Some(value), "{name}");
    }
    h.get_by_role_and_label(Role::Switch, "on").click();
    h.run();
    h.get_by_role_and_label(Role::ComboBox, "phase").click();
    h.run();
    h.get_by_label("blood").click();
    h.run();
    type_into(&mut h, "times 2", "5");
    type_into(&mut h, "centre 2", "0");
    click(&mut h, "Remove size");
    let expected = [
        FormEdit::Set("/on".into(), json!(true)),
        FormEdit::Set("/phase".into(), json!("blood")),
        FormEdit::Set("/times/1".into(), json!(105)),
        FormEdit::Set("/centre/1".into(), json!(20)),
        FormEdit::Remove("/size".into()),
    ];
    assert_eq!(h.state().edits, expected);
    // what is required is not offered to be removed
    assert!(h.query_by_label("Remove name").is_none());
}

#[test]
fn an_absent_optional_value_writes_nothing() {
    let value = json!({"version": "test/1", "name": "liver"});
    let mut h = harness(App::new(every_kind(), value.clone()));
    // every field is looked at and left again
    for _ in 0..60 {
        h.key_press(Key::Tab);
        h.run();
    }
    assert_eq!(h.state().edits, []);
    assert_eq!(h.state().value(), &value);
    // edited it is written, removed it is gone, and never null
    type_into(&mut h, "length", "5");
    click(&mut h, "Remove length");
    assert_eq!(
        h.state().edits,
        [
            FormEdit::Insert("/length".into(), 2, json!(5)),
            FormEdit::Remove("/length".into()),
        ]
    );
    assert_eq!(h.state().value(), &value);
    assert_eq!(text_field(&h, "length"), "");
}

#[test]
fn a_half_typed_number_makes_no_edit() {
    let mut h = harness(App::new(
        object(
            json!({"x": {"type": "number"}, "n": {"type": "integer"}}),
            &[],
        ),
        json!({}),
    ));
    type_into(&mut h, "x", "-");
    assert_eq!(h.state().edits, []);
    type_into(&mut h, "x", "1");
    assert_eq!(h.state().value(), &json!({"x": -1}));
    type_into(&mut h, "x", "e");
    assert_eq!(h.state().value(), &json!({"x": -1}));
    // left, it stays as it was typed, and says so
    h.get_by_role_and_label(Role::TextInput, "n").focus();
    h.run();
    assert_eq!(text_field(&h, "x"), "-1e");
    h.get_by_label("This is not a number yet: it is not written.");
    type_into(&mut h, "x", "-3");
    assert_eq!(h.state().value(), &json!({"x": -0.001}));
    assert!(h.query_by_label_contains("not written").is_none());
    // a fraction is no whole number
    type_into(&mut h, "n", "1.5");
    assert_eq!(h.state().value(), &json!({"x": -0.001}));
}

#[test]
fn a_half_typed_number_goes_when_the_value_changes_elsewhere_or_with_escape() {
    let mut h = harness(App::new(
        object(json!({"x": {"type": "number"}}), &[]),
        json!({"x": 5}),
    ));
    type_into(&mut h, "x", "e");
    assert_eq!(text_field(&h, "x"), "5e");
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(text_field(&h, "x"), "5");
    type_into(&mut h, "x", "0");
    assert_eq!(h.state().value(), &json!({"x": 50}));
    h.state_mut().history.undo();
    h.run();
    assert_eq!(
        text_field(&h, "x"),
        "5",
        "undo is seen while the field has the focus"
    );
}

#[test]
fn the_same_number_written_otherwise_is_no_edit() {
    let mut h = harness(App::new(
        object(json!({"x": {"type": "number"}}), &[]),
        json!({"x": 600.0}),
    ));
    type_into(&mut h, "x", ".0");
    assert_eq!(h.state().edits, []);
}

#[test]
fn a_message_stands_under_its_field() {
    let mut app = App::new(every_kind(), every_value());
    app.notes = vec![
        note("/length", "The length is too long."),
        note("/centre/1", "The middle is outside."),
        note("/size", "The size is odd."),
        note("/size/other", "It has no place."),
    ];
    let mut h = harness(app);
    let below = |h: &Harness<'static, App>, name: &str, text: &str| {
        let field = h.get_by_role_and_label(Role::TextInput, name).rect();
        let said = h.get_by_label(text).rect();
        let gap = said.top() - field.bottom();
        assert!((0.0..12.0).contains(&gap), "{text}: {gap}");
    };
    below(&h, "length", "The length is too long.");
    below(&h, "centre 1", "The middle is outside.");
    h.get_by_label("The size is odd.");
    h.get_by_label("It has no place.");
    // of a closed group its own message is said, and none is said twice
    click(&mut h, "size");
    assert_eq!(h.query_all_by_label("The size is odd.").count(), 1);
    assert!(h.query_by_label("It has no place.").is_none());
}

#[test]
fn a_message_is_said_where_there_is_no_value() {
    let mut app = App::new(every_kind(), json!({"version": "test/1"}));
    app.notes = vec![
        note("/name", "'name' is missing."),
        note("/size/wall", "'wall' is missing."),
        note("/times/3", "There is no such time."),
        note("/none/such", "It is not of the schema."),
    ];
    let h = harness(app);
    for note in &h.state().notes {
        assert_eq!(h.query_all_by_label(&note.text).count(), 1, "{}", note.text);
    }
}

/// Lists in lists, deep enough to be closed at first.
fn nested() -> App {
    let leaf = object(
        json!({"x": {"type": "number"}, "y": {"type": "number"}}),
        &[],
    );
    let list = |item: Value| json!({"type": "array", "items": item});
    let schema = object(
        json!({"a": list(object(json!({"b": list(leaf)}), &[]))}),
        &[],
    );
    let inner: Vec<Value> = (0..30).map(|i| json!({"x": i})).collect();
    let value = json!({"a": [{"b": inner.clone()}, {"b": inner}]});
    App::new(schema, value)
}

#[test]
fn a_field_is_opened_and_focused_by_its_pointer() {
    let mut h = sized(nested(), 340.0, 300.0);
    assert!(h.query_by_role_and_label(Role::TextInput, "x").is_none());
    let mut reveal = |pointer: &str| {
        h.state_mut().reveal = Some(pointer.into());
        h.run();
        let focused = h.state().focused.clone();
        let node = h.root().children_recursive().find(|n| n.is_focused());
        let rect = node.expect("a focus").rect();
        assert!(
            rect.top() >= 0.0 && rect.bottom() <= 300.0,
            "{pointer}: {rect:?}"
        );
        focused
    };
    assert_eq!(reveal("/a/1/b/29/x").as_deref(), Some("/a/1/b/29/x"));
    // a field without a value, a group, and places that have no field
    assert_eq!(reveal("/a/0/b/20/y").as_deref(), Some("/a/0/b/20/y"));
    assert_eq!(reveal("/a/1").as_deref(), Some("/a/1"));
    assert_eq!(reveal("/a/1/b/77").as_deref(), Some("/a/1/b"));
    assert_eq!(reveal("/a/1/b/29/z").as_deref(), Some("/a/1/b/29"));
}

#[test]
fn a_place_in_a_group_that_is_not_there_leads_to_the_button_that_adds_it() {
    let mut app = App::new(every_kind(), json!({"version": "test/1", "name": "a"}));
    app.reveal = Some("/size/wall".into());
    let mut h = harness(app);
    assert!(h.get_by_label("Add size").is_focused());
    assert_eq!(h.state().focused.as_deref(), Some("/size"));
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().value()["size"], json!({}));
    assert_eq!(h.state().focused.as_deref(), Some("/size"));
    // past the button that removes it
    for _ in 0..2 {
        h.key_press(Key::Tab);
        h.run();
    }
    assert_eq!(h.state().focused.as_deref(), Some("/size/wall"));
}

#[test]
fn an_unknown_schema_is_shown_not_dropped() {
    let schema = json!({
        "type": "object",
        "properties": {
            "either": {"type": ["number", "string"]},
            "open": {"type": "object"},
            "cond": {"type": "number", "if": {"minimum": 0}, "then": {"maximum": 1}},
            "wrong": {"type": "number"},
            "ref": {"$ref": "#/$defs/None"},
            "loop": {"$ref": "#/$defs/Loop"},
        },
        "$defs": {"Loop": {"$ref": "#/$defs/Loop"}},
    });
    let value = json!({
        "either": "a", "open": {"k": [1, 2]}, "cond": 2, "wrong": "text", "ref": 5,
        "loop": 6, "extra": 7,
    });
    let mut h = harness(App::new(schema, value.clone()));
    for (name, shown) in [
        ("either", "\"a\""),
        ("cond", "2"),
        ("wrong", "\"text\""),
        ("ref", "5"),
        ("loop", "6"),
        ("extra", "7"),
    ] {
        type_into(&mut h, name, "1");
        assert_eq!(text_field(&h, name), shown, "{name}");
    }
    let open = h.get_by_role_and_label(Role::MultilineTextInput, "open");
    assert!(open.value().is_some_and(|text| text.contains("\"k\"")));
    assert_eq!(h.state().value(), &value);
    assert_eq!(h.state().edits, []);
    // it can be taken away, as any optional value
    click(&mut h, "Remove wrong");
    type_into(&mut h, "wrong", "1");
    assert_eq!(h.state().value()["wrong"], 1);
}

/// An editor of `/size`.
struct Own;

impl Editors for Own {
    fn edit(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        match field.pointer.as_str() {
            "/size" => {
                let (pressed, remove) = field.row(ui, |ui| ui.button("Make it 7").clicked());
                let make = pressed.then(|| field.give(json!({"wall": 7})));
                Some(make.into_iter().chain(remove).collect())
            }
            _ => None,
        }
    }
}

#[test]
fn a_field_with_its_own_editor_is_not_drawn_twice() {
    let mut app = App::new(every_kind(), every_value());
    app.editors = Box::new(Own);
    app.notes = vec![note("/size/wall", "The wall is thin.")];
    let mut h = harness(app);
    assert!(h.query_by_role_and_label(Role::TextInput, "wall").is_none());
    assert_eq!(h.query_all_by_label("The wall is thin.").count(), 1);
    assert_eq!(h.query_all_by_label("Remove size").count(), 1);
    assert_eq!(text_field(&h, "length"), "300", "the others are the form's");
    click(&mut h, "Remove size");
    click(&mut h, "Make it 7");
    h.get_by_label("Make it 7").focus();
    h.run();
    assert_eq!(
        h.state().edits,
        [
            FormEdit::Remove("/size".into()),
            FormEdit::Insert("/size".into(), 11, json!({"wall": 7})),
        ]
    );
    assert_eq!(h.state().focused.as_deref(), Some("/size"));
}

/// An editor of `/size` that is a form itself, and one of the items of `/times`.
struct Nested;

impl Editors for Nested {
    fn edit(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        if field.pointer.starts_with("/times/") {
            let (ten, remove) = field.row(ui, |ui| ui.button("Ten").clicked());
            let give = ten.then(|| field.give(json!(10)));
            return Some(give.into_iter().chain(remove).collect());
        }
        field.value.filter(|_| field.pointer == "/size")?;
        let notes: Vec<FormNote> = field.notes.iter().map(|note| (*note).clone()).collect();
        let out = Form {
            root: field.root,
            schema: field.schema,
            at: field.at(),
            notes: &notes,
            units: &|_| None,
            editors: self,
            read_only: field.read_only,
            reveal: None,
        }
        .show(ui);
        Some(out.edits)
    }
}

/// An editor of every number that is a form itself, also of one that is not there.
struct FormOfEach;

impl Editors for FormOfEach {
    fn edit(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        let place = field.pointer.starts_with("/l/") || field.pointer == "/x";
        if !place {
            return None;
        }
        let out = Form {
            root: field.root,
            schema: field.schema,
            at: field.at(),
            notes: &[],
            units: &|_| None,
            editors: self,
            read_only: field.read_only,
            reveal: field.reveal.as_deref(),
        }
        .show(ui);
        Some(out.edits)
    }
}

/// Types 12 in the form that `FormOfEach` draws at the field `name`, after `Add to`/`Add` the
/// list where `add`, and returns the document's value.
fn typed_in_a_form_of_its_own(value: Value, add: Option<&str>, name: &str) -> String {
    let schema = object(
        json!({
            "l": {"type": ["array", "null"], "items": {"type": "number"}},
            "x": {"type": "number"},
        }),
        &[],
    );
    let mut app = App::new(schema, value);
    app.editors = Box::new(FormOfEach);
    let mut h = harness(app);
    if let Some(add) = add {
        click(&mut h, add);
    }
    h.get_by_role_and_label(Role::TextInput, name).focus();
    h.run();
    type_slowly(&mut h, "12");
    // the item is there: no other one is being added
    assert!(h.query_by_label("Do not add l 1").is_none());
    assert_eq!(h.query_all_by_role(Role::TextInput).count(), fields_of(&h));
    h.state().value().to_string()
}

/// How many numbers the value of [`typed_in_a_form_of_its_own`] has places for.
fn fields_of(h: &Harness<'static, App>) -> usize {
    1 + h.state().value()["l"].as_array().map_or(0, Vec::len)
}

#[test]
fn a_form_of_a_new_item_adds_it_to_its_list() {
    let value = typed_in_a_form_of_its_own(json!({"l": [5], "x": 1}), Some("Add to l"), "l 2");
    assert_eq!(value, json!({"l": [5, 12], "x": 1}).to_string());
}

#[test]
fn a_form_of_the_first_item_of_an_absent_list_makes_the_list() {
    let value = typed_in_a_form_of_its_own(json!({"x": 1}), Some("Add l"), "l 1");
    assert_eq!(value, json!({"x": 1, "l": [12]}).to_string());
}

#[test]
fn a_form_of_the_first_item_of_a_null_list_replaces_the_null() {
    let mut app = App::new(
        json!({"type": ["array", "null"], "items": {"type": "number"}}),
        json!({"l": null, "x": 1}),
    );
    app.pointer = "/l".into();
    app.editors = Box::new(FormOfEach);
    let mut h = harness(app);
    click(&mut h, "Add l");
    h.get_by_role_and_label(Role::TextInput, "l 1").focus();
    h.run();
    type_slowly(&mut h, "12");
    assert_eq!(h.state().value(), &json!({"l": [12], "x": 1}));
    assert_eq!(h.query_all_by_role(Role::TextInput).count(), 1);
}

#[test]
fn a_form_of_an_absent_key_a_null_key_or_a_null_item_gives_its_value() {
    let value = typed_in_a_form_of_its_own(json!({"l": [5]}), None, "x");
    assert_eq!(value, json!({"l": [5], "x": 12}).to_string());
    let value = typed_in_a_form_of_its_own(json!({"x": null, "l": [5]}), None, "x");
    assert_eq!(value, json!({"x": 12, "l": [5]}).to_string());
    let value = typed_in_a_form_of_its_own(json!({"l": [5, null], "x": 1}), None, "l 2");
    assert_eq!(value, json!({"l": [5, 12], "x": 1}).to_string());
}

#[test]
fn a_form_of_the_item_after_the_last_adds_it() {
    let mut app = App::new(json!({"type": "number"}), json!({"l": [5]}));
    app.pointer = "/l/1".into();
    let mut h = harness(app);
    h.get_by_role(Role::TextInput).focus();
    h.run();
    type_slowly(&mut h, "12");
    assert_eq!(h.state().value(), &json!({"l": [5, 12]}));
}

#[test]
fn a_form_of_no_place_says_so_and_edits_nothing() {
    // past the item after the last, no number, a number as no pointer writes it, the pointer's
    // own word for the end (which would stay it, and add an item with every key), in a value
    // that holds nothing, in one that is not there, and no pointer
    for pointer in [
        "/l/2", "/l/9", "/l/x", "/l/01", "/l/-", "/n/a", "/o/a/b", "l",
    ] {
        for schema in [
            json!({"type": "number"}),
            json!({"type": "string"}),
            json!({"type": "array", "items": {"type": "number"}}),
        ] {
            let whole = json!({"l": [5], "n": 1, "o": {}});
            let mut app = App::new(schema, whole.clone());
            app.pointer = pointer.into();
            let mut h = harness(app);
            let said = format!("There is no place {pointer} in the value");
            assert!(h.query_by_label_contains(&said).is_some(), "{pointer}");
            for role in [Role::TextInput, Role::Button, Role::ComboBox] {
                assert_eq!(h.query_all_by_role(role).count(), 0, "{pointer}: {role:?}");
            }
            h.key_press(Key::Tab);
            type_slowly(&mut h, "12");
            assert_eq!(h.state().edits, [], "{pointer}");
            assert_eq!(h.state().value(), &whole, "{pointer}");
        }
    }
}

#[test]
fn a_form_whose_item_an_undo_takes_away_edits_no_other() {
    let mut app = App::new(json!({"type": "number"}), json!({"l": [5]}));
    let add = |index: usize, value: Value| Command {
        label: "add".into(),
        edits: vec![doc_edit(FormEdit::Insert("/l".into(), index, value))],
        merge: None,
    };
    for (index, value) in [(1, json!(6)), (2, json!(7))] {
        app.history
            .apply(add(index, value), Instant::now())
            .expect("an item");
    }
    app.pointer = "/l/2".into();
    let mut h = harness(app);
    h.get_by_role(Role::TextInput).focus();
    h.run();
    // both items go: the pointer is past the place of a new one
    h.state_mut().history.undo();
    h.state_mut().history.undo();
    h.run();
    type_slowly(&mut h, "12");
    assert_eq!(h.state().value(), &json!({"l": [5]}));
    assert_eq!(h.state().edits, []);
    assert!(
        h.query_by_label_contains("There is no place /l/2")
            .is_some()
    );
    // it comes back with them, as it was
    h.state_mut().history.redo();
    h.state_mut().history.redo();
    h.run();
    h.get_by_role(Role::TextInput).focus();
    h.run();
    type_slowly(&mut h, "8");
    assert_eq!(h.state().value()["l"][1], json!(6));
    assert_eq!(h.state().value()["l"].as_array().map(Vec::len), Some(3));
}

#[test]
fn an_editor_may_be_a_form_of_its_field_or_of_an_item() {
    let mut app = App::new(every_kind(), every_value());
    app.editors = Box::new(Nested);
    app.notes = vec![note("/size/wall", "The wall is thin.")];
    let mut h = harness(app);
    assert_eq!(h.query_all_by_label("The wall is thin.").count(), 1);
    // (a form in a form says of which field its fields are)
    type_into(&mut h, "size wall", "0");
    assert_eq!(h.state().value()["size"], json!({"wall": 50}));
    // an item being added is taken away again, or given its value
    click(&mut h, "Add to times");
    click(&mut h, "Do not add times 3");
    assert!(h.query_by_label("Do not add times 3").is_none());
    click(&mut h, "Add to times");
    h.get_all_by_label("Ten").last().expect("a third").click();
    h.run();
    click(&mut h, "Remove times 1");
    assert_eq!(h.state().value()["times"], json!([10, 10]));
    assert!(h.query_by_label("Do not add times 3").is_none());
}

#[test]
fn items_are_added_and_removed_with_the_keyboard() {
    let list = json!({"type": "array", "items": {"type": "number"}});
    let mut h = harness(App::new(object(json!({"times": list}), &[]), json!({})));
    h.key_press(Key::Tab);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(
        h.state().edits,
        [],
        "a number that is not given is not made up"
    );
    for number in ["10", "25"] {
        assert!(h.state().focused.is_some());
        h.event(egui::Event::Text(number.into()));
        h.run();
        h.key_press(Key::Enter);
        h.run();
    }
    assert_eq!(h.state().value(), &json!({"times": [10, 25]}));
    // the third is left without a number
    assert_eq!(h.state().focused.as_deref(), Some("/times/2"));
    h.key_press(Key::Escape);
    h.run();
    assert!(
        h.query_by_role_and_label(Role::TextInput, "times 3")
            .is_none()
    );
    click(&mut h, "Remove times 1");
    assert_eq!(h.state().value(), &json!({"times": [25]}));
    assert_eq!(h.state().focused.as_deref(), Some("/times"));
}

#[test]
fn a_choice_is_made_with_the_keyboard() {
    let mut h = harness(App::new(
        object(json!({"axis": {"enum": ["x", "y", "z"]}}), &[]),
        json!({}),
    ));
    h.key_press(Key::Tab);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    for _ in 0..2 {
        h.key_press(Key::ArrowDown);
        h.run();
    }
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().value(), &json!({"axis": "y"}));
    assert_eq!(h.state().focused.as_deref(), Some("/axis"));
    h.key_press(Key::Enter);
    h.run();
    assert!(h.query_by_label("z").is_some());
    h.key_press(Key::Escape);
    h.run();
    assert!(h.query_by_label("z").is_none());
    assert_eq!(h.state().focused.as_deref(), Some("/axis"));
}

#[test]
fn an_absent_point_is_written_once_all_its_numbers_are_given() {
    let mut h = harness(App::new(
        every_kind(),
        json!({"version": "test/1", "name": "a"}),
    ));
    type_into(&mut h, "centre 1", "1");
    type_into(&mut h, "centre 3", "3");
    h.get_by_role_and_label(Role::TextInput, "name").focus();
    h.run();
    assert_eq!(h.state().edits, []);
    h.get_by_label("Give all 3 numbers: none is written yet.");
    type_into(&mut h, "centre 2", "2");
    assert_eq!(
        h.state().edits,
        [FormEdit::Insert("/centre".into(), 2, json!([1, 2, 3]))]
    );
}

#[test]
fn a_long_list_is_drawn_in_pages() {
    let list = json!({"type": "array", "items": {"type": "number"}});
    let times: Vec<u32> = (0..3000).collect();
    let mut app = App::new(object(json!({"times": list}), &[]), json!({"times": times}));
    app.notes = vec![note("/times/2999", "It is late.")];
    let mut h = harness(app);
    h.get_by_label("1 - 50 of 3000");
    assert!(
        h.query_by_role_and_label(Role::TextInput, "times 51")
            .is_none()
    );
    click(&mut h, "Later items of times");
    assert_eq!(text_field(&h, "times 51"), "50");
    h.state_mut().reveal = Some("/times/2999".into());
    h.run();
    assert_eq!(h.state().focused.as_deref(), Some("/times/2999"));
    h.get_by_label("It is late.");
}

#[test]
fn a_read_only_form_shows_every_value_and_edits_none() {
    let mut app = App::new(every_kind(), every_value());
    app.read_only = true;
    let mut h = harness(app);
    let names = [
        "name", "length", "centre 2", "times 1", "axis", "phase", "on",
    ];
    for name in names {
        type_into(&mut h, name, "9");
    }
    assert_eq!(text_field(&h, "on"), "off");
    assert_eq!(h.query_all_by_label_contains("Remove").count(), 0);
    assert_eq!(h.query_all_by_label_contains("Add").count(), 0);
    assert_eq!(h.state().edits, []);
}

#[test]
fn a_form_of_a_place_without_a_value_offers_to_add_it() {
    let mut app = App::new(every_kind(), json!({"version": "test/1", "name": "a"}));
    app.schema = {
        let mut size = app.schema["$defs"]["Size"].clone();
        size["$defs"] = app.schema["$defs"].clone();
        size
    };
    app.pointer = "/size".into();
    app.notes = vec![note("/size", "The size is needed.")];
    let mut h = harness(app);
    h.get_by_label("The size is needed.");
    click(&mut h, "Add size");
    assert_eq!(h.state().value()["size"], json!({}));
    type_into(&mut h, "wall", "5");
    assert_eq!(h.state().value()["size"], json!({"wall": 5}));
}

/// Text after text typed as a user does, with frames between.
fn type_slowly(h: &mut Harness<'static, App>, text: &str) {
    for c in text.chars() {
        h.event(egui::Event::Text(c.into()));
        h.run();
    }
}

#[test]
fn what_is_typed_as_the_first_item_of_a_new_page_is_kept_whole() {
    for (kind, typed) in [("number", json!(789)), ("string", json!("wall"))] {
        for len in [49, 50, 100] {
            let list = json!({"type": "array", "items": {"type": kind}});
            let mut items: Vec<Value> = (0..len)
                .map(|i| match kind {
                    "number" => json!(i),
                    _ => json!(format!("t{i}")),
                })
                .collect();
            let app = App::new(
                object(json!({"items": list}), &[]),
                json!({"items": items.clone()}),
            );
            let mut h = sized(app, 340.0, 2000.0);
            let text = typed.as_str().map_or(typed.to_string(), Into::into);
            click(&mut h, "Add to items");
            assert_eq!(h.state().focused, Some(format!("/items/{len}")));
            type_slowly(&mut h, &text);
            items.push(typed.clone());
            assert_eq!(h.state().value()["items"], json!(items), "{kind} {len}");
            assert_eq!(h.state().focused, Some(format!("/items/{len}")));
            // and Enter goes on to the next one
            h.key_press(Key::Enter);
            h.run();
            type_slowly(&mut h, &text);
            items.push(typed.clone());
            assert_eq!(h.state().value()["items"], json!(items), "{kind} {len}");
        }
    }
}

#[test]
fn an_item_being_added_waits_on_its_own_page() {
    let list = json!({"type": "array", "items": {"type": "number"}});
    let items: Vec<u32> = (0..50).collect();
    let app = App::new(object(json!({"items": list}), &[]), json!({"items": items}));
    let mut h = sized(app, 340.0, 2000.0);
    click(&mut h, "Add to items");
    click(&mut h, "Earlier items of items");
    assert_eq!(text_field(&h, "items 50"), "49");
    assert!(
        h.query_by_role_and_label(Role::TextInput, "items 51")
            .is_none()
    );
    click(&mut h, "Add to items");
    assert_eq!(h.state().focused.as_deref(), Some("/items/50"));
    click(&mut h, "Do not add items 51");
    assert_eq!(text_field(&h, "items 50"), "49");
}

/// How many fields of text are laid out.
fn fields(h: &Harness<'static, App>) -> usize {
    h.query_all_by_role(Role::TextInput).count()
}

/// `n` keys, each with its number.
fn many_keys(n: usize) -> Value {
    (0..n)
        .map(|i| (format!("k{i:04}"), json!(i)))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

#[test]
fn a_large_map_is_drawn_in_pages() {
    let map = json!({"type": "object", "additionalProperties": {"type": "number"}});
    let mut app = App::new(
        object(json!({"map": map}), &[]),
        json!({"map": many_keys(1000)}),
    );
    app.notes = vec![note("/map/k0777", "It is odd.")];
    let mut h = sized(app, 340.0, 2000.0);
    // (and the field of a new name)
    assert_eq!(fields(&h), 51);
    h.get_by_label("1 - 50 of 1000");
    click(&mut h, "Later entries of map");
    assert_eq!(text_field(&h, "map k0050"), "50");
    h.state_mut().reveal = Some("/map/k0777".into());
    h.run();
    assert_eq!(h.state().focused.as_deref(), Some("/map/k0777"));
    h.get_by_label("It is odd.");
    assert_eq!(fields(&h), 51);
    // a new key comes last, on a page of its own
    type_into(&mut h, "Name to add to map", "new");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().focused.as_deref(), Some("/map/new"));
    type_slowly(&mut h, "789");
    assert_eq!(h.state().value()["map"]["new"], 789);
    assert_eq!(h.state().focused.as_deref(), Some("/map/new"));
}

#[test]
fn many_unknown_keys_are_drawn_in_pages() {
    let mut value = many_keys(1000);
    value["x"] = json!(5);
    let mut app = App::new(object(json!({"x": {"type": "number"}}), &[]), value);
    app.notes = vec![note("/k0777", "It is not known.")];
    let mut h = sized(app, 340.0, 4000.0);
    assert_eq!(fields(&h), 51);
    h.get_by_label("1 - 50 of 1000");
    click(&mut h, "Later unknown keys");
    assert_eq!(text_field(&h, "k0050"), "50");
    h.state_mut().reveal = Some("/k0777".into());
    h.run();
    assert_eq!(h.state().focused.as_deref(), Some("/k0777"));
    h.get_by_label("It is not known.");
    assert_eq!(fields(&h), 51);
}

#[test]
fn a_value_that_is_null_in_the_file_is_replaced() {
    // the form's own value, a group: the document has its key already
    let whole = json!({"version": "test/1", "name": "a", "size": null, "count": 1});
    let mut app = App::new(every_kind(), whole);
    app.schema = {
        let mut size = app.schema["$defs"]["Size"].clone();
        size["$defs"] = app.schema["$defs"].clone();
        size
    };
    app.pointer = "/size".into();
    let mut h = harness(app);
    click(&mut h, "Add size");
    assert_eq!(h.state().edits, [FormEdit::Set("/size".into(), json!({}))]);

    // and one of each other kind, that is given at once or typed
    for (schema, typed, given) in [
        (json!({"type": ["number", "null"]}), "12", json!(12)),
        (json!({"type": "number"}), "12", json!(12)),
        (json!({"type": "string"}), "ab", json!("ab")),
        (
            json!({"type": ["array", "null"], "items": {"type": "number"}}),
            "12",
            json!([12]),
        ),
        (
            json!({"type": "object", "additionalProperties": {"type": "number"}}),
            "",
            json!({}),
        ),
    ] {
        let mut app = App::new(schema, json!({"a": 1, "x": null, "b": 2}));
        app.pointer = "/x".into();
        let mut h = harness(app);
        if h.query_by_label("Add x").is_some() {
            click(&mut h, "Add x");
        } else {
            h.get_by_role_and_label(Role::TextInput, "x").focus();
            h.run();
        }
        type_slowly(&mut h, typed);
        // (in its place among the keys)
        let whole = json!({"a": 1, "x": given, "b": 2});
        assert_eq!(h.state().value().to_string(), whole.to_string());
    }
}

#[test]
fn a_section_added_by_its_own_form_comes_after_the_others() {
    let mut app = App::new(every_kind(), json!({"version": "test/1", "name": "a"}));
    app.schema = {
        let mut size = app.schema["$defs"]["Size"].clone();
        size["$defs"] = app.schema["$defs"].clone();
        size
    };
    app.pointer = "/size".into();
    let mut h = harness(app);
    click(&mut h, "Add size");
    let keys: Vec<_> = h.state().value().as_object().unwrap().keys().collect();
    assert_eq!(keys, ["version", "name", "size"]);
}

#[test]
fn a_place_that_cannot_be_edited_takes_the_focus_when_it_is_shown() {
    // a key that another one keeps out
    let mut app = of_contract(
        contracts::schema_study(),
        study(),
        "/fields/0/boundaries/0/flux",
    );
    let place = "/fields/0/boundaries/0/flux";
    app.notes = vec![note(place, "It is odd.")];
    let h = sized(app, 340.0, 600.0);
    assert_eq!(h.state().focused.as_deref(), Some(place));
    let in_view = |rect: egui::Rect| rect.top() >= 0.0 && rect.bottom() <= 600.0;
    assert!(in_view(h.get_by_label("not with dirichlet").rect()));
    // a group that is not there, in a form that adds none
    let mut app = of_contract(contracts::schema_study(), study(), "/voxel/mri/level");
    app.read_only = true;
    let h = sized(app, 340.0, 600.0);
    assert_eq!(h.state().focused.as_deref(), Some("/voxel/mri"));
    let node = h.root().children_recursive().find(|n| n.is_focused());
    let node = node.expect("a focus");
    assert_eq!(node.accesskit_node().value().as_deref(), Some("mri"));
    assert_eq!(
        node.accesskit_node().description().as_deref(),
        Some("not set")
    );
    assert!(in_view(node.rect()));
}

// ---- how it looks ----

/// The texts drawn: what they say, how they are laid out, and where.
fn drawn(h: &Harness<'static, App>) -> Vec<(String, std::sync::Arc<egui::Galley>, egui::Rect)> {
    fn texts(
        shape: &egui::Shape,
        out: &mut Vec<(String, std::sync::Arc<egui::Galley>, egui::Rect)>,
    ) {
        match shape {
            egui::Shape::Text(t) => {
                let rect = egui::Rect::from_min_size(t.pos, t.galley.size());
                out.push((t.galley.text().into(), t.galley.clone(), rect));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.output().shapes {
        texts(&clipped.shape, &mut out);
    }
    out
}

#[test]
fn a_read_only_text_that_does_not_fit_ends_in_an_ellipsis_and_is_whole_on_hover() {
    let long = "central_vein_of_the_first_lobule_of_the_second_row";
    let schema = object(
        json!({"tag": {"type": "string"}, "b": {"type": "string"}}),
        &[],
    );
    let mut app = App::new(schema, json!({"tag": long, "b": "short"}));
    app.read_only = true;
    let mut h = harness(app);
    let elided = |h: &Harness<'static, App>, text: &str| {
        let all = drawn(h);
        let found = all.iter().find(|(said, ..)| said == text);
        found.expect("the text").1.elided
    };
    assert!(elided(&h, long));
    assert!(!elided(&h, "short"));
    assert_eq!(text_field(&h, "tag"), long, "it is read out whole");
    assert_eq!(h.query_all_by_label(long).count(), 0);
    h.get_by_role_and_label(Role::TextInput, "tag").hover();
    h.run();
    assert_eq!(h.query_all_by_label(long).count(), 1);
}

#[test]
fn the_texts_of_all_controls_start_in_one_column() {
    let h = harness(App::new(every_kind(), every_value()));
    let all = drawn(&h);
    let left = |text: &str| {
        let found = all.iter().find(|(said, ..)| said == text);
        found.expect(text).2.left()
    };
    for text in ["bile", "y", "300", "3 items", "2 items"] {
        if all.iter().any(|(said, ..)| said == text) {
            let off = left(text) - left("liver");
            assert!(off.abs() < 0.6, "{text}: {off}");
        }
    }
}

#[test]
fn the_button_of_a_wide_row_is_on_the_line_of_its_label() {
    let h = harness(App::new(every_kind(), every_value()));
    let all = drawn(&h);
    for name in ["centre", "length"] {
        let label = all.iter().find(|(said, ..)| said == name).expect(name).2;
        let button = h.get_by_label(&format!("Remove {name}")).rect();
        let off = button.center().y - label.center().y;
        assert!(off.abs() < 0.6, "{name}: {off}");
    }
}

#[test]
fn what_is_not_set_is_said_in_one_weight() {
    let mut app = App::new(every_kind(), json!({}));
    app.schema["properties"]["need"] = json!({"$ref": "#/$defs/Size"});
    app.schema["required"] = json!(["name", "need"]);
    let h = harness(app);
    for text in ["not set", "missing"] {
        let widths: Vec<f32> = drawn(&h)
            .iter()
            .filter(|(said, ..)| said == text)
            .map(|(_, galley, _)| galley.size().x)
            .collect();
        assert!(widths.len() > 1, "{text}: {widths:?}");
        let first = widths[0];
        assert!(
            widths.iter().all(|w| (w - first).abs() < 0.01),
            "{text}: {widths:?}"
        );
    }
}

// ---- the contracts' schemas ----

fn study() -> Value {
    json!({
        "version": "study/1", "scene": "scene.json",
        "fields": [{
            "id": "ged", "diffusion": 200.0, "decay": {"map": "zonation", "points": [[0, 0], [1, 0.1]]},
            "boundaries": [{"tag": "portal", "dirichlet": 1.0}, {"tag": "central"}],
        }],
        "time": {"end": 10.0, "dt": 0.1, "outputs": [0, 10]},
        "perfusion": {
            "viscosity": 0.0035, "k_across": 0.01, "boundaries": [{"tag": "portal", "pressure": 400}],
            "terminal_conductance_total_um3_per_s_pa": {"A": 7.0},
        },
        "voxel": {"initial_states": [
            {"id": "occ", "center_um": [1, 2, 3], "inside": 1, "outside": 0, "radius_um": 50},
            {"id": "bcc", "center_um": [1, 2, 3], "inside": 1, "outside": 0},
        ]},
    })
}

fn scene() -> Value {
    json!({
        "version": "scene/1", "dimension": 3, "units": {"length": "um"},
        "mesh": {
            "format": "voxels", "path": "vessels", "voxel_um": 100.0, "terminals": "trees",
            "bounds_um": [[0, 0, 0], [1000, 1000, 1000]],
        },
    })
}

/// A form of a part of the study or the scene.
fn of_contract(schema: Value, value: Value, pointer: &str) -> App {
    let mut app = App::new(schema, value);
    app.reveal = Some(pointer.into());
    app
}

#[test]
fn only_one_of_two_conditions_of_a_boundary_is_offered() {
    let app = of_contract(
        contracts::schema_study(),
        study(),
        "/fields/0/boundaries/0/tag",
    );
    let mut h = sized(app, 340.0, 3000.0);
    // the fixed concentration keeps the flux out until it is taken away
    h.get_by_label("not with dirichlet");
    click(&mut h, "Remove dirichlet");
    assert!(h.query_by_label("not with dirichlet").is_none());
    h.get_by_label("Give one of these: dirichlet, or flux.");
    type_into(&mut h, "flux", "2");
    assert_eq!(
        h.state().value()["fields"][0]["boundaries"][0],
        json!({"tag": "portal", "flux": 2})
    );
    h.get_by_label("not with flux");
}

#[test]
fn only_one_shape_of_an_initial_state_is_offered() {
    let app = of_contract(
        contracts::schema_study(),
        study(),
        "/voxel/initial_states/0/id",
    );
    let mut h = sized(app, 340.0, 6000.0);
    assert_eq!(text_field(&h, "radius_um"), "50");
    assert_eq!(h.query_all_by_label("not with radius_um").count(), 2);
    h.state_mut().reveal = Some("/voxel/initial_states/1/id".into());
    h.run();
    h.get_by_label("Give one of these: radius_um, or semiaxes_um with rotation_deg.");
}

#[test]
fn the_variants_of_a_coefficient_and_of_a_mesh_are_shown_and_not_switched() {
    let app = of_contract(contracts::schema_study(), study(), "/fields/0/decay/map");
    let mut h = sized(app, 340.0, 3000.0);
    assert_eq!(text_field(&h, "map"), "zonation");
    assert_eq!(text_field(&h, "diffusion"), "200");
    h.state_mut().reveal = Some("/fields/0/decay/points/1/1".into());
    h.run();
    assert_eq!(
        h.state().focused.as_deref(),
        Some("/fields/0/decay/points/1/1")
    );
    // it is said on hover and to who does not see it, and is not in the way
    let said = |h: &Harness<'static, App>, role, name: &str| {
        let node = h.get_by_role_and_label(role, name);
        node.accesskit_node().description().unwrap_or_default()
    };
    let number = "Can also be a number. This form does not switch between them.";
    let table = "Can also be an object with map, points. This form does not switch between them.";
    assert!(said(&h, Role::Button, "decay").ends_with(number));
    assert!(said(&h, Role::TextInput, "diffusion").contains(table));
    assert!(
        drawn(&h)
            .iter()
            .all(|(text, ..)| !text.contains("Can also be"))
    );
    h.get_by_role_and_label(Role::TextInput, "diffusion")
        .hover();
    h.run_steps(60);
    assert!(drawn(&h).iter().any(|(text, ..)| text.contains(table)));

    let h = sized(App::new(contracts::schema_scene(), scene()), 340.0, 1200.0);
    assert_eq!(text_field(&h, "format"), "voxels");
    assert_eq!(text_field(&h, "bounds_um 2 3"), "1000");
    assert_eq!(text_field(&h, "bead_um"), "");
    let mesh = said(&h, Role::Button, "mesh");
    assert!(
        mesh.contains("Can also be gmsh, or polygons, or lobules, or vessels"),
        "{mesh}"
    );
}

#[test]
fn a_total_is_added_for_a_tree_of_the_contract() {
    let app = of_contract(
        contracts::schema_study(),
        study(),
        "/perfusion/terminal_conductance_total_um3_per_s_pa/A",
    );
    let mut h = sized(app, 340.0, 3000.0);
    click(&mut h, "Add to terminal_conductance_total_um3_per_s_pa");
    assert!(h.query_by_role_and_label(Role::Button, "A").is_none());
    click(&mut h, "V");
    type_into(&mut h, "terminal_conductance_total_um3_per_s_pa V", "8");
    assert_eq!(
        h.state().value()["perfusion"]["terminal_conductance_total_um3_per_s_pa"],
        json!({"A": 7.0, "V": 8})
    );
}

#[test]
fn a_key_that_may_not_be_null_is_removed() {
    let app = of_contract(contracts::schema_study(), study(), "/perfusion/k_along");
    let mut h = sized(app, 340.0, 3000.0);
    assert_eq!(h.state().focused.as_deref(), Some("/perfusion/k_along"));
    type_into(&mut h, "k_along", "0.5");
    click(&mut h, "Remove k_along");
    assert!(h.state().value()["perfusion"].get("k_along").is_none());
    assert_eq!(h.state().value(), &study());
}

/// Every part of both contracts, added by the form's own buttons, can be drawn and is known to
/// the document: no value is one the form does not know, and no edit is refused.
#[test]
fn every_part_of_both_contracts_is_drawn() {
    use voxstrata_doc::builder::{Source, StudyDoc};
    let source = |name: &str, value: &Value| Source {
        name: name.into(),
        bytes: value.to_string().into_bytes(),
    };
    for (part, schema, value, least) in [
        (Part::Study, contracts::schema_study(), study(), 30),
        (Part::Scene, contracts::schema_scene(), scene(), 3),
    ] {
        let mut h = sized(App::new(schema, value), 340.0, 20_000.0);
        let mut pressed = std::collections::BTreeSet::new();
        for _ in 0..200 {
            // open what is closed, then add what is not there, each once
            let root = h.root();
            let next = root.children_recursive().find_map(|n| {
                let node = n.accesskit_node();
                let label = node.label()?;
                let rect = n.rect();
                let closed = node.data().is_expanded() == Some(false);
                let adds = label.starts_with("Add ") && !node.is_disabled();
                let place = format!("{label} {:?}", closed.then_some(rect.top() as i32));
                ((closed || adds) && !pressed.contains(&place)).then_some((n, place))
            });
            let Some((node, place)) = next else { break };
            node.click();
            pressed.insert(place);
            h.run();
            h.key_press(Key::Escape);
            h.run();
        }
        assert!(pressed.len() >= least, "{pressed:?}");
        assert_eq!(h.query_all_by_label_contains("does not know").count(), 0);
        assert_eq!(h.query_all_by_label_contains("no field of this").count(), 0);
        let after = h.state().value().clone();
        let (study, scene) = match part {
            Part::Study => (after, scene()),
            Part::Scene => (study(), after),
        };
        let doc = StudyDoc::read(source("study.json", &study), source("scene.json", &scene))
            .expect("a study");
        assert_eq!(doc.unknown(), []);
        assert!(!h.state().edits.is_empty());
    }
}

// --- the parts of hand-made editors -------------------------------------------------------------

/// The numbers of `x` with a button beside it, `y` as a form of its own, and what is in `size`
/// and in `rows`.
#[derive(Default)]
struct Parts {
    /// The place each part was asked to show.
    asked: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
}

impl Editors for Parts {
    fn edit(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        match field.pointer.as_str() {
            "/x" => {
                let ((mut edits, half, now), remove) = field.row(ui, |ui| {
                    let room = ui.available_width() - 60.0;
                    let typed = ui
                        .scope(|ui| {
                            ui.set_max_width(room);
                            field.number(ui)
                        })
                        .inner;
                    let nine = ui.button("Nine").clicked();
                    let nine = nine.then(|| field.give(json!(9)));
                    (
                        typed.edit.into_iter().chain(nine).collect::<Vec<_>>(),
                        typed.half,
                        typed.now,
                    )
                });
                if let Some(now) = now {
                    field.tell(ui, &format!("The box holds {now}."));
                }
                if let Some(half) = half {
                    field.say(ui, &half);
                }
                edits.extend(remove);
                Some(edits)
            }
            "/axis" => {
                let (chosen, remove) = field.row(ui, |ui| field.pick(ui, &["x", "y"], "No axis."));
                let edit = chosen.map(|axis| field.give(json!(axis)));
                Some(edit.into_iter().chain(remove).collect())
            }
            _ => None,
        }
    }

    fn inside(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        let at = match field.pointer.as_str() {
            "/size" => field.child("wall")?,
            "/rows" => field.clone(),
            _ => return None,
        };
        self.asked.borrow_mut().extend(field.reveal.clone());
        let place = match field.pointer.as_str() {
            "/rows" => at.at().table(["left".into(), "right".into()]),
            _ => at.at(),
        };
        let notes: Vec<FormNote> = at.notes.iter().map(|note| (*note).clone()).collect();
        let out = Form {
            root: at.root,
            schema: at.schema,
            at: place,
            notes: &notes,
            units: &|_| None,
            editors: self,
            read_only: at.read_only,
            reveal: field.reveal.as_deref(),
        }
        .show(ui);
        Some(out.edits)
    }
}

fn parts(value: Value) -> App {
    let point = json!({"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2});
    let schema = object(
        json!({
            "x": {"type": "number", "default": 5},
            "z": {"type": "number"},
            "axis": {"type": "string"},
            "size": object(json!({"wall": {"type": "number"}, "bead": {"type": "number"}}), &[]),
            "rows": {"type": "array", "items": point},
        }),
        &[],
    );
    let mut app = App::new(schema, value);
    app.editors = Box::<Parts>::default();
    app
}

#[test]
fn a_number_stands_in_a_row_beside_what_its_editor_adds() {
    let mut app = parts(json!({"z": 1}));
    app.notes = vec![note("/x", "The number is wrong.")];
    let mut h = harness(app);
    assert_eq!(text_field(&h, "x"), "");
    type_into(&mut h, "x", "1");
    assert_eq!(h.state().value(), &json!({"z": 1, "x": 1}));
    assert_eq!(h.state().focused.as_deref(), Some("/x"));
    h.get_by_label("The box holds 1.");
    // half typed it is no edit, and says so once it is left
    type_into(&mut h, "x", "e");
    assert_eq!(h.state().value()["x"], 1);
    assert!(h.query_by_label_contains("The box holds").is_none());
    h.get_by_role_and_label(Role::TextInput, "z").focus();
    h.run();
    assert_eq!(text_field(&h, "x"), "1e");
    h.get_by_label("This is not a number yet: it is not written.");
    h.get_by_label("The number is wrong.");
    // Tab goes along the row
    h.get_by_role_and_label(Role::TextInput, "x").focus();
    h.run();
    for name in ["Nine", "Remove x"] {
        h.key_press(Key::Tab);
        h.run();
        assert!(h.get_by_role_and_label(Role::Button, name).is_focused());
    }
    click(&mut h, "Nine");
    assert_eq!(text_field(&h, "x"), "9");
    click(&mut h, "Remove x");
    assert_eq!(h.state().value(), &json!({"z": 1}));
    // it is shown when it is asked for
    h.get_by_role_and_label(Role::TextInput, "z").focus();
    h.state_mut().reveal = Some("/x".into());
    h.run();
    assert!(h.get_by_role_and_label(Role::TextInput, "x").is_focused());
}

#[test]
fn a_name_is_picked_with_the_keyboard_and_one_not_offered_is_shown() {
    let mut h = harness(parts(json!({"axis": "w"})));
    let combo = |h: &Harness<'static, App>| {
        let combo = h.get_by_role_and_label(Role::ComboBox, "axis");
        (combo.value().unwrap_or_default(), combo.is_focused())
    };
    assert_eq!(combo(&h).0, "w");
    h.state_mut().reveal = Some("/axis".into());
    h.run();
    assert!(combo(&h).1);
    h.key_press(Key::Space);
    h.run();
    h.get_by_label("y").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().edits, [FormEdit::Set("/axis".into(), json!("y"))]);
    assert_eq!(combo(&h), ("y".into(), true));
}

/// A box to choose one of `count` names in, `name` giving each, in a panel that scrolls.
fn a_box(
    count: usize,
    chosen: Option<usize>,
    name: impl Fn(usize) -> String + 'static,
) -> (
    Harness<'static, Option<usize>>,
    std::rc::Rc<std::cell::Cell<usize>>,
) {
    let made = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = made.clone();
    let mut h = Harness::builder()
        .with_size([700.0, 500.0])
        .with_max_steps(64)
        .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
        .build_ui_state(
            move |ui, picked: &mut Option<usize>| {
                let scroll = egui::ScrollArea::vertical().auto_shrink(false);
                scroll.show(ui, |ui| {
                    ui.add_space(60.0);
                    let (_, now) = ChoiceBox {
                        salt: egui::Id::unique("box"),
                        name: "box",
                        shown: "shown".into(),
                        wrong: false,
                        width: 140.0,
                        chosen: picked.or(chosen),
                    }
                    .show(ui, count, |i| {
                        counted.set(counted.get() + 1);
                        Choice {
                            name: name(i),
                            ..Choice::default()
                        }
                    });
                    *picked = now.or(*picked);
                    ui.add_space(2000.0);
                });
            },
            None,
        );
    h.run();
    (h, made)
}

/// The names of the rows of an open list.
fn rows(h: &Harness<'static, Option<usize>>) -> Vec<String> {
    let rows = h.query_all_by_role(Role::Button);
    rows.filter_map(|n| n.accesskit_node().label()).collect()
}

fn open_the_box(h: &mut Harness<'static, Option<usize>>) {
    h.get_by_role(Role::ComboBox).click();
    h.run();
}

#[test]
fn a_list_makes_only_the_names_in_sight_and_none_while_it_is_closed() {
    let (mut h, made) = a_box(100_000, None, |i| format!("tag {i}"));
    assert_eq!(made.get(), 0);
    open_the_box(&mut h);
    assert!(rows(&h).len() < 30, "{}", rows(&h).len());
    assert_eq!(rows(&h)[0], "tag 0");
    made.set(0);
    h.step();
    assert!(made.get() > 0 && made.get() < 60, "{}", made.get());
    // the keyboard goes on past the rows in sight
    h.get_by_label("tag 0").focus();
    h.run();
    for _ in 0..40 {
        h.key_press(Key::ArrowDown);
        h.run();
    }
    assert!(h.get_by_label("tag 40").is_focused());
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(*h.state(), Some(40));
    made.set(0);
    h.step();
    assert_eq!(made.get(), 0);
    // the one there is, is in sight as the list opens
    let (mut h, _) = a_box(100_000, Some(70_000), |i| format!("tag {i}"));
    open_the_box(&mut h);
    let row = h.get_by_label("tag 70000");
    assert_eq!(row.accesskit_node().toggled(), Some(Toggled::True));
}

#[test]
fn a_long_list_is_filtered_by_what_is_typed() {
    let (mut h, made) = a_box(5000, Some(7), |i| format!("Tag {i}"));
    open_the_box(&mut h);
    let filter = |h: &Harness<'static, Option<usize>>| {
        let filter = h.get_by_role_and_label(Role::TextInput, "Filter box");
        (filter.value().unwrap_or_default(), filter.is_focused())
    };
    assert_eq!(filter(&h), (String::new(), true));
    h.event(egui::Event::Text("tag 499".into()));
    h.run();
    let found = ["Tag 499", "Tag 4990", "Tag 4991", "Tag 4992"];
    assert_eq!(rows(&h)[..4], found);
    assert_eq!(rows(&h).len(), 11);
    // (the names are gone through once for a text)
    made.set(0);
    h.step();
    assert!(made.get() < 60, "{}", made.get());
    // the keyboard goes from the filter into the rows, and a click chooses one of these
    h.key_press(Key::ArrowDown);
    h.run();
    assert!(h.get_by_label("Tag 499").is_focused());
    h.get_by_label("Tag 4991").click();
    h.run();
    assert_eq!(*h.state(), Some(4991));
    assert_eq!(rows(&h), Vec::<String>::new());
    // it opens with no filter again; Enter chooses the first, and nothing where there is none
    open_the_box(&mut h);
    assert_eq!(filter(&h), (String::new(), true));
    h.event(egui::Event::Text("nothing".into()));
    h.run();
    assert_eq!(rows(&h), Vec::<String>::new());
    h.get_by_label("No name has this in it.");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(*h.state(), Some(4991));
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.event(egui::Event::Text("tag 12".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(*h.state(), Some(12));
    // Escape leaves it with the choice there is, and its box has the focus again
    open_the_box(&mut h);
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(rows(&h), Vec::<String>::new());
    assert!(h.get_by_role(Role::ComboBox).is_focused());
    // a short list has none
    let (mut h, _) = a_box(12, None, |i| format!("tag {i}"));
    open_the_box(&mut h);
    assert!(h.query_by_role(Role::TextInput).is_none());
}

/// Says each number in thousandths, and switches between the shapes of `/kind`.
struct Thousandths;

impl Editors for Thousandths {
    fn edit(&mut self, _ui: &mut Ui, _field: &Field<'_>) -> Option<Vec<FormEdit>> {
        None
    }

    fn switches(&self, pointer: &str) -> bool {
        pointer == "/kind"
    }

    fn also(&self, field: &Field<'_>) -> Option<String> {
        let number = field.value.and_then(Value::as_f64);
        Some(number.map_or_else(String::new, |n| format!("{} k", n / 1000.0)))
    }
}

#[test]
fn an_editor_says_a_number_in_another_unit_and_that_it_switches_shapes() {
    let object = |key: &str| {
        json!({"type": "object", "properties": {
            "is": {"const": key, "type": "string"}, key: {"type": "number"}}, "required": ["is"]})
    };
    let schema = json!({"type": "object", "properties": {
        "end": {"type": "number"},
        "kind": {"oneOf": [object("a"), object("b")]},
        "other": {"oneOf": [object("a"), object("b")]},
    }});
    let value = json!({"end": 5400, "kind": {"is": "a", "a": 2000}, "other": {"is": "b"}});
    let mut h = Harness::builder()
        .with_size([400.0, 500.0])
        .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
        .build_ui(move |ui| {
            Form {
                root: &schema,
                schema: &schema,
                at: FormPlace::of(&value, ""),
                notes: &[],
                units: &|_| None,
                editors: &mut Thousandths,
                read_only: false,
                reveal: None,
            }
            .show(ui);
        });
    h.run();
    h.get_by_label("5.4 k");
    h.get_by_label("2 k");
    let number = h.get_by_role_and_label(Role::TextInput, "end").rect();
    assert!(number.right() < h.get_by_label("5.4 k").rect().left());
    let said = |name: &str| {
        let heading = h.get_by_role_and_label(Role::Button, name);
        heading.accesskit_node().description().unwrap_or_default()
    };
    assert!(!said("kind").contains("does not switch"));
    assert!(said("other").contains("does not switch"));
}

#[test]
fn a_list_closes_when_its_box_is_scrolled_out_of_sight() {
    let (mut h, _) = a_box(3, None, |i| format!("tag {i}"));
    open_the_box(&mut h);
    let wheel = |h: &mut Harness<'static, Option<usize>>, y| {
        h.event(egui::Event::PointerMoved(egui::pos2(600.0, 400.0)));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        });
        h.run();
    };
    wheel(&mut h, -30.0);
    assert_eq!(rows(&h).len(), 3, "its box is still there");
    wheel(&mut h, -400.0);
    assert_eq!(rows(&h), Vec::<String>::new());
    // it is not scrolled back, and stays closed when it is in sight again
    let hidden = h.get_by_role(Role::ComboBox).rect();
    assert!(hidden.bottom() < 0.0, "{hidden:?}");
    wheel(&mut h, 600.0);
    assert_eq!(rows(&h), Vec::<String>::new());
}

#[test]
fn a_name_in_a_list_is_one_line_cut_to_a_greatest_width() {
    let long = "x".repeat(20_000);
    let names = [long.clone(), "two\nlines\u{7}".into(), "short".into()];
    let (mut h, _) = a_box(3, None, move |i| names[i].clone());
    open_the_box(&mut h);
    let rect = |h: &Harness<'static, Option<usize>>, name: &str| h.get_by_label(name).rect();
    assert!(rect(&h, &long).width() <= 400.0, "{:?}", rect(&h, &long));
    let height = rect(&h, "short").height();
    let lines = "two\\nlines\\u{7}";
    assert_eq!(rect(&h, lines).height(), height);
    assert_eq!(rect(&h, &long).height(), height);
    // on hover the name is said, as much of it as can be read
    h.get_by_label(&long).hover();
    h.run();
    let tips = h.query_all_by_role(Role::Label);
    let tips: Vec<String> = tips.filter_map(|n| n.value()).collect();
    let tip = tips.iter().find(|t| t.starts_with("xxx"));
    let tip = tip.unwrap_or_else(|| panic!("{tips:?}"));
    assert!(tip.len() > 500 && tip.ends_with("(20000 characters)"));
}

/// A backslash is written as it is, as the heading and the messages of a form write a name, but
/// where it would read as the beginning of an escape: no two names are written alike.
#[test]
fn a_backslash_is_escaped_only_where_it_reads_as_an_escape() {
    use voxstrata_ui::widgets::form::one_line;
    for (name, line) in [
        ("a\\b", "a\\b"),
        ("C:\\data\\wall", "C:\\data\\wall"),
        ("end\\", "end\\"),
        // (what an escape begins with)
        ("in\\nlet", "in\\\\nlet"),
        ("a\\u{7}", "a\\\\u{7}"),
        ("a\\\\b", "a\\\\\\b"),
        ("a\\\nb", "a\\\\\\nb"),
        ("in\nlet", "in\\nlet"),
    ] {
        assert_eq!(one_line(name), line, "{name:?}");
    }
    // no two of these are written alike
    let names = [
        "a\\nb", "a\nb", "a\\\nb", "a\\\\nb", "a\\\\\nb", "a\\b", "a\\\\b",
    ];
    let mut lines: Vec<String> = names
        .iter()
        .map(|name| one_line(name).into_owned())
        .collect();
    lines.sort();
    lines.dedup();
    assert_eq!(lines.len(), names.len(), "{lines:?}");
}

#[test]
fn names_that_look_alike_are_told_apart_in_a_list() {
    let marks = [
        '\u{a0}',
        '\u{ad}',
        '\u{61c}',
        '\u{200b}',
        '\u{200d}',
        '\u{200f}',
        '\u{202a}',
        '\u{202e}',
        '\u{2060}',
        '\u{2066}',
        '\u{2069}',
        '\u{3000}',
        '\u{fe0f}',
        '\u{feff}',
        '\u{e0041}',
    ];
    let mut names = vec!["wall".to_owned(), "in\\nlet".into(), "in\nlet".into()];
    names.extend(marks.map(|mark| format!("wa{mark}ll")));
    let shown: Vec<String> = ["wall", "in\\\\nlet", "in\\nlet"]
        .map(String::from)
        .into_iter()
        .chain(marks.map(|mark| format!("wa\\u{{{:x}}}ll", mark as u32)))
        .collect();
    // (a few at a time: only those in sight are made)
    for (names, shown) in names.chunks(5).zip(shown.chunks(5)) {
        let names = names.to_vec();
        let (mut h, _) = a_box(names.len(), None, move |i| names[i].clone());
        open_the_box(&mut h);
        assert_eq!(rows(&h), shown);
    }
    // letters of any script, and a space, are as they are
    let (mut h, _) = a_box(1, None, |_| "L\u{e4}ppchen \u{3b2}".into());
    open_the_box(&mut h);
    assert_eq!(rows(&h), ["L\u{e4}ppchen \u{3b2}"]);
}

#[test]
fn a_number_that_is_cut_is_said_in_full_on_hover() {
    let number = 0.000_616_999_999_123_456;
    let mut app = parts(json!({"rows": [[number, 1]]}));
    app.schema["properties"]["rows"]["items"]["minItems"] = json!(2);
    let mut h = harness(app);
    let full = |h: &Harness<'static, App>| {
        let labels = h.query_all_by_role(Role::Label);
        labels
            .filter(|n| n.value().is_some_and(|v| v == number.to_string()))
            .count()
    };
    assert_eq!(full(&h), 0);
    let cell = "rows 1 1";
    h.get_by_role_and_label(Role::TextInput, cell).hover();
    h.run();
    assert_eq!(full(&h), 1);
    // edited it is all there
    type_into(&mut h, cell, "5");
    assert_eq!(
        h.state().value()["rows"][0][0],
        json!(0.000_616_999_999_123_456_5)
    );
}

#[test]
fn an_editor_draws_what_is_in_a_group_under_the_forms_own_heading() {
    let mut app = parts(json!({"size": {"wall": 5, "bead": 1}}));
    app.notes = vec![
        note("/size", "Of the size."),
        note("/size/wall", "Of the wall."),
    ];
    let parts = Parts::default();
    let asked = parts.asked.clone();
    app.editors = Box::new(parts);
    let mut h = harness(app);
    h.get_by_label("Of the size.");
    h.get_by_label("Of the wall.");
    assert!(h.query_by_role_and_label(Role::TextInput, "bead").is_none());
    type_into(&mut h, "size wall", "0");
    assert_eq!(h.state().value()["size"], json!({"wall": 50, "bead": 1}));
    // it stands where the fields of the form do
    let left = |name: &str| h.get_by_role_and_label(Role::TextInput, name).rect().left();
    assert_eq!(left("size wall"), left("z"));
    // closed it is not asked, and shown again when a place in it is
    click(&mut h, "size");
    assert!(
        h.query_by_role_and_label(Role::TextInput, "size wall")
            .is_none()
    );
    h.state_mut().reveal = Some("/size/wall".into());
    h.run();
    assert_eq!(*asked.borrow(), ["/size/wall"]);
    let wall = h.get_by_role_and_label(Role::TextInput, "size wall");
    assert!(wall.is_focused());
    click(&mut h, "Remove size");
    assert_eq!(h.state().value(), &json!({}));
}

#[test]
fn a_table_names_its_columns_and_gives_them_the_room() {
    let rows: Vec<Value> = (0..120).map(|i| json!([i, 0.5])).collect();
    let mut h = sized(parts(json!({"rows": rows})), 300.0, 900.0);
    let (left, right) = (
        h.get_by_label("left").rect(),
        h.get_by_label("right").rect(),
    );
    let boxes = ["rows 1 1", "rows 1 2"].map(|name| {
        let rect = h.get_by_role_and_label(Role::TextInput, name).rect();
        assert!(rect.width() > 80.0, "{name}: {rect:?}");
        rect
    });
    assert!(left.bottom() <= boxes[0].top());
    assert!((left.left() - boxes[0].left()).abs() < 8.0 && left.right() < right.left());
    assert!((right.left() - boxes[1].left()).abs() < 8.0);
    // it is drawn in pages, and one asked for is turned to
    assert_eq!(h.query_all_by_role(Role::TextInput).count(), 102);
    h.state_mut().reveal = Some("/rows/110/1".into());
    h.run();
    let there = h.get_by_role_and_label(Role::TextInput, "rows 111 2");
    assert!(there.is_focused());
    assert!(there.rect().top() > 0.0 && there.rect().bottom() < 900.0);
}

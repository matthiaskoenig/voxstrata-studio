//! The hand-made editors in the forms of Build mode: a boundary, a coefficient, the tags and the maps
//! they name, a mesh, a start in space, what is named of the cell model, the files and the time.

#[path = "common/build.rs"]
mod build;
mod common;

use std::path::{Path, PathBuf};

use build::*;
use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use voxstrata_doc::command::{At, Part};
use voxstrata_studio::StudioApp;

const FIXED: &str = "Fixed concentration";

/// The channel with `scene` for its scene and one field, `change` made in the study.
fn tissue(scene: Value, change: impl FnOnce(&mut Value)) -> (tempfile::TempDir, PathBuf) {
    let (root, path) = changed_channel(|study| {
        *study = json!({
            "version": "study/1",
            "scene": "scene.json",
            "fields": [{
                "id": "oxygen",
                "diffusion": 2000,
                "decay": 0.1,
                "boundaries": [{"tag": "portal_wall", "dirichlet": 0.1}],
            }],
            "time": {"end": 10, "dt": 0.5, "outputs": [0, 10]},
        });
        change(study);
    });
    std::fs::write(path.with_file_name("scene.json"), scene.to_string()).unwrap();
    (root, path)
}

/// A scene of lobules, whose zonation is a map and whose tags are its own.
fn lobules() -> Value {
    json!({
        "version": "scene/1",
        "dimension": 2,
        "units": {"length": "um"},
        "mesh": {
            "format": "lobules",
            "lobule_radius_um": 300,
            "rings": 1,
            "centre": {"radius_um": 30, "tag": "central_wall"},
            "corner": {"radius_um": 25, "tag": "portal_wall"},
            "outer_tag": "section_edge",
            "area_tag": "tissue",
            "size": {"wall_um": 5, "interior_um": 20},
            "zonation": {"map": "zonation"},
        },
    })
}

/// A scene whose tags are known once its mesh is built, with two maps.
fn meshed() -> Value {
    let map = |id: &str| {
        json!({"id": id, "path": format!("{id}.tif"), "units": "1", "um_per_px": 1,
               "origin_um": [0, 0]})
    };
    json!({
        "version": "scene/1",
        "dimension": 2,
        "units": {"length": "um"},
        "mesh": {"format": "gmsh", "path": "mesh.msh"},
        "maps": [map("fat"), map("oxygen")],
    })
}

fn show(path: &Path, section: &str) -> Window {
    let mut h = opened(path);
    select(&mut h, section);
    h
}

fn undo(h: &mut Window) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(h);
}

fn tab(h: &mut Window, name: &str) {
    h.get_by_role_and_label(Role::Tab, name).click();
    settle(h);
}

fn chosen(h: &Window, name: &str) -> bool {
    let tab = h.get_by_role_and_label(Role::Tab, name);
    let tab = tab.accesskit_node();
    tab.is_selected() == Some(true) || tab.toggled() == Some(Toggled::True)
}

fn combo(h: &Window, name: &str) -> String {
    let combo = h.get_by_role_and_label(Role::ComboBox, name);
    combo.value().unwrap_or_default()
}

/// Opens the box `name`; what it offers.
fn open_box(h: &mut Window, name: &str) -> Vec<String> {
    let buttons = |h: &Window| -> Vec<String> {
        let buttons = h.query_all_by_role(Role::Button);
        buttons.filter_map(|n| n.accesskit_node().label()).collect()
    };
    // (a message that comes or goes moves what is under it)
    settle(h);
    let before = buttons(h);
    h.get_by_role_and_label(Role::ComboBox, name).click();
    settle(h);
    let mut now = buttons(h);
    for name in before {
        if let Some(i) = now.iter().position(|n| *n == name) {
            now.remove(i);
        }
    }
    now
}

/// Chooses `value` in the box `name`.
fn choose(h: &mut Window, name: &str, value: &str) {
    let offered = open_box(h, name);
    assert!(offered.iter().any(|o| o == value), "{offered:?}");
    click(h, value);
    settle(h);
}

fn focused(h: &Window) -> String {
    let mut nodes = h.query_all_by(|n| n.is_focused());
    let node = nodes.next().map(|n| n.accesskit_node().label());
    node.flatten().unwrap_or_default()
}

/// The places of the text fields `points <row> <column>` of the table of `of` that are drawn.
fn points(h: &Window, of: &str) -> Vec<String> {
    let start = format!("{of} points ");
    let fields = h.query_all_by_role(Role::TextInput);
    let names = fields.filter_map(|n| n.accesskit_node().label());
    names.filter(|n| n.starts_with(&start)).collect()
}

const DECAY: &str = "/fields/0/decay";
const HOW: &str = "How decay is given";

// --- a boundary ---------------------------------------------------------------------------------

#[test]
fn a_boundary_switches_between_concentration_and_flux_in_one_step() {
    let (_root, path) = a_channel();
    let mut h = show(&path, "S");
    let at = "/fields/0/boundaries/0";
    let before = value(&h, "").to_string();
    assert!(chosen(&h, FIXED) && !chosen(&h, "Flux"));
    assert_eq!(field(&h, "boundaries 1 fixed concentration"), "1");
    tab(&mut h, "Flux");
    // the number is kept, the other key is gone
    assert_eq!(value(&h, at).to_string(), r#"{"tag":"x_min","flux":1}"#);
    assert!(chosen(&h, "Flux") && !chosen(&h, FIXED));
    assert_eq!(field(&h, "boundaries 1 flux"), "1");
    assert_says(&h, "Unit: mM\u{b7}\u{b5}m/s");
    assert!(!says(&h, "boundaries 1 fixed concentration"));
    let step = h.state().builder().unwrap().doc.can_undo();
    assert_eq!(step, Some("Change boundaries 1 of field S"));
    undo(&mut h);
    assert_eq!(value(&h, "").to_string(), before, "one step");
    assert!(!unsaved(&h));
    // by the keyboard, and back
    h.get_by_role_and_label(Role::Tab, FIXED).focus();
    h.step();
    h.key_press(Key::ArrowRight);
    settle(&mut h);
    assert_eq!(value(&h, at), json!({"tag": "x_min", "flux": 1}));
    tab(&mut h, FIXED);
    assert_eq!(value(&h, "").to_string(), before);
}

#[test]
fn a_boundary_keeps_the_order_of_its_keys_as_it_switches() {
    let (_root, path) = changed_channel(|study| {
        study["fields"][0]["boundaries"][0] = json!({"dirichlet": 2.5, "tag": "x_min"});
    });
    let mut h = show(&path, "S");
    tab(&mut h, "Flux");
    let boundary = value(&h, "/fields/0/boundaries/0").to_string();
    assert_eq!(boundary, r#"{"flux":2.5,"tag":"x_min"}"#);
}

#[test]
fn a_new_boundary_is_given_from_nothing() {
    let (_root, path) = changed_channel(|study| study["fields"][0]["boundaries"] = json!([]));
    let mut h = show(&path, "S");
    click(&mut h, "Add to boundaries");
    settle(&mut h);
    // what is chosen before there is a number is written with it
    assert!(chosen(&h, FIXED));
    let revision = h.state().builder().unwrap().doc.revision();
    tab(&mut h, "Flux");
    assert!(chosen(&h, "Flux"));
    assert_eq!(h.state().builder().unwrap().doc.revision(), revision);
    type_into(&mut h, "boundaries 1 flux", "3");
    choose(&mut h, "boundaries 1 tag", "x_max");
    let at = "/fields/0/boundaries/0";
    assert_eq!(value(&h, at), json!({"flux": 3, "tag": "x_max"}));
    click(&mut h, "Remove boundaries 1");
    settle(&mut h);
    assert_eq!(value(&h, "/fields/0/boundaries"), json!([]));
}

#[test]
fn a_boundary_with_both_conditions_keeps_the_one_chosen() {
    for (chosen_one, left) in [
        (FIXED, json!({"tag": "x_min", "dirichlet": 1})),
        ("Flux", json!({"tag": "x_min", "flux": 7})),
    ] {
        let (_root, path) = changed_channel(|study| {
            study["fields"][0]["boundaries"][0]["flux"] = json!(7);
        });
        let mut h = show(&path, "S");
        assert!(!chosen(&h, FIXED) && !chosen(&h, "Flux"));
        assert_eq!(field(&h, "boundaries 1 fixed concentration"), "1");
        assert_eq!(field(&h, "boundaries 1 flux"), "7");
        tab(&mut h, chosen_one);
        assert_eq!(value(&h, "/fields/0/boundaries/0"), left);
    }
}

#[test]
fn a_condition_that_is_null_in_the_file_counts_as_none() {
    let (_root, path) = changed_channel(|study| {
        study["fields"][0]["boundaries"][0]["flux"] = Value::Null;
    });
    let mut h = show(&path, "S");
    assert!(chosen(&h, FIXED));
    tab(&mut h, "Flux");
    let at = "/fields/0/boundaries/0";
    assert_eq!(value(&h, at), json!({"tag": "x_min", "flux": 1}));
}

#[test]
fn the_channels_inlet_is_edited_and_only_that_number_changes_in_the_file() {
    let (_root, path) = a_channel();
    let scene = std::fs::read(path.with_file_name("scene.json")).unwrap();
    let mut expected = json_of(&path);
    let mut h = show(&path, "S");
    type_into(&mut h, "boundaries 1 fixed concentration", "2.5");
    settle(&mut h);
    save(&mut h);
    until(&mut h, "the save", |h| !unsaved(h));
    expected["fields"][0]["boundaries"][0]["dirichlet"] = json!(2.5);
    // (as text: with the keys in their order)
    assert_eq!(json_of(&path).to_string(), expected.to_string());
    let now = std::fs::read(path.with_file_name("scene.json")).unwrap();
    assert_eq!(now, scene);
}

#[test]
fn the_same_tag_twice_is_offered_and_told_of_by_the_contract() {
    let (_root, path) = changed_channel(|study| {
        let boundaries = study["fields"][0]["boundaries"].as_array_mut().unwrap();
        boundaries.push(json!({"tag": "x_max", "dirichlet": 0}));
    });
    let mut h = show(&path, "S");
    choose(&mut h, "boundaries 2 tag", "x_min");
    assert_says(&h, "duplicate boundary tag 'x_min'");
}

#[test]
fn a_message_on_a_boundary_opens_it_and_leads_to_its_row() {
    let (_root, path) = changed_channel(|study| {
        study["fields"][0]["boundaries"] = json!([
            {"tag": "x_min", "dirichlet": 1},
            {"tag": "x_max", "dirichlet": "much"},
            {"tag": "inlet", "flux": 1},
        ]);
    });
    let mut h = show(&path, "S");
    click(&mut h, "boundaries 3");
    settle(&mut h);
    assert!(
        h.query_by_role_and_label(Role::ComboBox, "boundaries 3 tag")
            .is_none()
    );
    select(&mut h, "Time");
    open_messages(&mut h);
    let lead = |h: &mut Window, place: &str| {
        let mut messages = h.query_all_by_role(Role::Button);
        let message = messages.find_map(|n| {
            let label = n.accesskit_node().label()?;
            label.contains(place).then_some(label)
        });
        drop(messages);
        let message = message.expect(place);
        click(h, &message);
        settle(h);
        focused(h)
    };
    assert_eq!(
        lead(&mut h, "boundaries 3 \u{203a} tag"),
        "boundaries 3 tag"
    );
    assert_eq!(
        lead(&mut h, "boundaries 2 \u{203a} fixed concentration"),
        "boundaries 2 fixed concentration"
    );
}

#[test]
fn one_word_stands_for_the_fixed_concentration() {
    let (_root, path) = changed_channel(|study| {
        study["fields"][0]["boundaries"][0]["flux"] = json!(7);
    });
    let mut h = show(&path, "S");
    assert_says(&h, "keep the fixed concentration (dirichlet) or the flux.");
    tab(&mut h, FIXED);
    // (what the contract says of the key may name it)
    let shown = |h: &Window, role| {
        let all = h.query_all_by_role(role);
        let named = all.filter_map(|n| n.accesskit_node().label());
        named.filter(|n| n.contains("dirichlet")).count()
    };
    for role in [Role::TextInput, Role::Button, Role::Tab, Role::Label] {
        assert_eq!(shown(&h, role), 0, "{role:?}");
    }
    type_into(&mut h, "boundaries 1 fixed concentration", "3");
    let step = h.state().builder().unwrap().doc.can_undo();
    assert_eq!(step, Some("Change fixed concentration of field S"));
}

#[test]
fn a_half_typed_number_is_dropped_by_a_switch() {
    let (_root, path) = tissue(lobules(), |_| {});
    let mut h = show(&path, "oxygen");
    let not_yet = "This is not a number yet";
    type_into(&mut h, "decay", "-");
    choose(&mut h, HOW, "From a map");
    type_into(&mut h, "decay points 1 2", "-");
    choose(&mut h, HOW, "Constant");
    assert_eq!(value(&h, DECAY), json!(0.1));
    assert_eq!(field(&h, "decay"), "0.1");
    assert!(!says(&h, not_yet));
    choose(&mut h, HOW, "From a map");
    assert_eq!(field(&h, "decay points 1 2"), "0.1");
    assert!(!says(&h, not_yet));

    type_into(&mut h, "boundaries 1 fixed concentration", "-");
    tab(&mut h, "Flux");
    assert_eq!(field(&h, "boundaries 1 flux"), "0.1");
    type_into(&mut h, "boundaries 1 flux", "-");
    tab(&mut h, FIXED);
    assert_eq!(field(&h, "boundaries 1 fixed concentration"), "0.1");
    tab(&mut h, "Flux");
    assert_eq!(field(&h, "boundaries 1 flux"), "0.1");
    assert!(!says(&h, not_yet));
}

// --- the tags -----------------------------------------------------------------------------------

#[test]
fn the_tag_picker_offers_the_faces_of_the_channel() {
    let (_root, path) = a_channel();
    let mut h = show(&path, "S");
    assert_eq!(combo(&h, "boundaries 1 tag"), "x_min");
    let faces = ["x_min", "x_max", "y_min", "y_max", "z_min", "z_max"];
    assert_eq!(open_box(&mut h, "boundaries 1 tag"), faces);
    click(&mut h, "x_max");
    settle(&mut h);
    let at = "/fields/0/boundaries/0";
    assert_eq!(value(&h, at), json!({"tag": "x_max", "dirichlet": 1}));
    // the pressures are on the same faces
    select(&mut h, "Perfusion");
    let combos = h.query_all_by_role_and_label(Role::ComboBox, "tag");
    let tags: Vec<_> = combos.filter_map(|n| n.value()).collect();
    assert_eq!(tags, ["x_min", "x_max"]);
}

#[test]
fn a_tag_the_scene_has_not_is_shown_and_another_can_be_chosen() {
    let (_root, path) = tissue(lobules(), |study| {
        study["fields"][0]["boundaries"][0]["tag"] = json!("inlet");
    });
    let mut h = show(&path, "oxygen");
    assert_eq!(combo(&h, "boundaries 1 tag"), "inlet");
    assert_says(&h, "The scene has no tag 'inlet'.");
    let tags = ["central_wall", "portal_wall", "section_edge"];
    assert_eq!(open_box(&mut h, "boundaries 1 tag"), tags);
}

#[test]
fn a_tag_may_be_typed_where_the_mesh_is_not_built() {
    let (_root, path) = tissue(meshed(), |_| {});
    let mut h = show(&path, "oxygen");
    type_into(&mut h, "boundaries 1 tag", "wall");
    settle(&mut h);
    assert_eq!(value(&h, "/fields/0/boundaries/0/tag"), json!("wall"));
    assert_says(&h, "is known once its mesh is built");
    // what is typed is one step
    undo(&mut h);
    assert_eq!(
        value(&h, "/fields/0/boundaries/0/tag"),
        json!("portal_wall")
    );
}

// --- a coefficient ------------------------------------------------------------------------------

#[test]
fn a_coefficient_becomes_a_map_and_back_by_undo() {
    let (_root, path) = tissue(lobules(), |_| {});
    let mut h = show(&path, "oxygen");
    let before = value(&h, "").to_string();
    assert_eq!(field(&h, "decay"), "0.1");
    choose(&mut h, HOW, "From a map");
    // it is the same everywhere until the points are edited
    let table = json!({"map": "zonation", "points": [[0, 0.1], [1, 0.1]]});
    assert_eq!(value(&h, DECAY), table);
    assert_eq!(combo(&h, HOW), "From a map");
    assert_eq!(combo(&h, "decay map"), "zonation");
    assert_eq!(points(&h, "decay").len(), 4);
    assert_says(&h, "No errors");
    undo(&mut h);
    assert_eq!(value(&h, "").to_string(), before);
    assert_eq!(field(&h, "decay"), "0.1");
    // back by the box: what the first point gives
    choose(&mut h, HOW, "From a map");
    type_into(&mut h, "decay points 1 2", "0.7");
    choose(&mut h, HOW, "Constant");
    assert_eq!(value(&h, DECAY), json!(0.7));
    undo(&mut h);
    let edited = json!({"map": "zonation", "points": [[0, 0.7], [1, 0.1]]});
    assert_eq!(value(&h, DECAY), edited);
}

#[test]
fn a_coefficient_that_is_null_or_no_number_in_the_file_is_replaced() {
    for given in [Value::Null, json!("fast")] {
        let (_root, path) = tissue(lobules(), |study| study["fields"][0]["decay"] = given);
        let mut h = show(&path, "oxygen");
        type_into(&mut h, "decay", "2");
        assert_eq!(value(&h, DECAY), json!(2));
        assert_eq!(field(&h, "decay"), "2");
    }
}

#[test]
fn the_controls_of_a_coefficient_end_where_the_others_do() {
    let (_root, path) = tissue(lobules(), |_| {});
    let mut h = show(&path, "oxygen");
    let rect = |h: &Window, role, name: &str| h.get_by_role_and_label(role, name).rect();
    let (left, right) = {
        let id = rect(&h, Role::TextInput, "id");
        (id.left(), id.right())
    };
    let near = |a: f32, b: f32| assert!((a - b).abs() < 0.6, "{a} {b}");
    let number = rect(&h, Role::TextInput, "decay");
    let switch = rect(&h, Role::ComboBox, HOW);
    near(number.left(), left);
    near(switch.right(), right);
    assert!(number.right() < switch.left());
    near(number.height(), switch.height());
    choose(&mut h, HOW, "From a map");
    near(rect(&h, Role::ComboBox, HOW).right(), right);
    near(rect(&h, Role::ComboBox, "decay map").left(), left);
    near(rect(&h, Role::ComboBox, "decay map").right(), right);
    near(rect(&h, Role::TextInput, "decay points 1 2").right(), right);
}

#[test]
fn an_optional_coefficient_is_given_and_taken_away() {
    let (_root, path) = tissue(lobules(), |_| {});
    let mut h = show(&path, "oxygen");
    // (it has no default in the schema, and has to be more than 0)
    choose(&mut h, "How porosity is given", "From a map");
    let table = json!({"map": "zonation", "points": [[0, 1], [1, 1]]});
    let porosity = "/fields/0/porosity";
    assert_eq!(value(&h, porosity), table);
    click(&mut h, "Remove porosity");
    settle(&mut h);
    assert_eq!(value(&h, porosity), Value::Null);
    type_into(&mut h, "porosity", "0.3");
    assert_eq!(value(&h, porosity), json!(0.3));
    click(&mut h, "Remove porosity");
    settle(&mut h);
    assert_eq!(field(&h, "porosity"), "");
}

#[test]
fn a_coefficient_is_not_given_from_a_map_the_scene_has_not() {
    let (_root, path) = a_channel();
    let mut h = show(&path, "S");
    let revision = |h: &Window| h.state().builder().unwrap().doc.revision();
    let before = revision(&h);
    open_box(&mut h, "How diffusion is given");
    let map = h.get_by_role_and_label(Role::Button, "From a map");
    assert!(map.accesskit_node().is_disabled());
    assert_says(&h, "The scene has no map.");
    map.click();
    settle(&mut h);
    assert_eq!(revision(&h), before);
    assert!(!says(&h, "does not switch"), "the form says it no more");
}

#[test]
fn the_maps_of_the_scene_are_offered() {
    let (_root, path) = tissue(meshed(), |study| {
        study["fields"][0]["decay"] = json!({"map": "gone", "points": [[0, 1], [1, 2]]});
    });
    let mut h = show(&path, "oxygen");
    assert_eq!(combo(&h, "decay map"), "gone");
    assert_eq!(open_box(&mut h, "decay map"), ["fat", "oxygen"]);
    click(&mut h, "oxygen");
    settle(&mut h);
    let table = json!({"map": "oxygen", "points": [[0, 1], [1, 2]]});
    assert_eq!(value(&h, DECAY), table);
}

/// The lobules, their decay from the zonation at `points`.
fn table(points: Value) -> (tempfile::TempDir, PathBuf) {
    tissue(lobules(), |study| {
        study["fields"][0]["decay"] = json!({"map": "zonation", "points": points});
    })
}

const POINTS: &str = "/fields/0/decay/points";

#[test]
fn the_points_are_sorted_when_a_first_value_is_left() {
    let (_root, path) = table(json!([[0, 1], [0.5, 2], [1, 3]]));
    let mut h = show(&path, "oxygen");
    type_into(&mut h, "decay points 1 1", "0.75");
    settle(&mut h);
    let typed = json!([[0.75, 1], [0.5, 2], [1, 3]]);
    assert_eq!(value(&h, POINTS), typed, "not while it is typed");
    // the keyboard goes on in the point it was in
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(value(&h, POINTS), json!([[0.5, 2], [0.75, 1], [1, 3]]));
    assert_eq!(focused(&h), "decay points 2 2");
    // the order is of the step that made it: undo gives the table that was there
    assert_eq!(step(&h), Some("Change points 1 of field oxygen".into()));
    undo(&mut h);
    assert_eq!(value(&h, POINTS), json!([[0, 1], [0.5, 2], [1, 3]]));
    assert_eq!(focused(&h), "decay points 1 1");
    assert!(!unsaved(&h));
    assert_eq!(step(&h), None);
    redo(&mut h);
    assert_eq!(value(&h, POINTS), sorted_points());
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(value(&h, POINTS), sorted_points());
    assert_eq!(step(&h), Some("Change points 1 of field oxygen".into()));
}

/// What undo takes back.
fn step(h: &Window) -> Option<String> {
    let doc = &h.state().builder().expect("a study").doc;
    doc.can_undo().map(String::from)
}

fn redo(h: &mut Window) {
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    settle(h);
}

/// Longer than two edits of one step are apart.
fn pause() {
    std::thread::sleep(std::time::Duration::from_millis(1100));
}

/// [`half_way`], and after a pause 0.751 for the 0.75.
fn in_pieces() -> (tempfile::TempDir, PathBuf, Window) {
    let (root, path, mut h) = half_way();
    pause();
    type_into(&mut h, "decay points 1 1", "0.751");
    settle(&mut h);
    (root, path, h)
}

#[test]
fn a_value_typed_in_pieces_is_one_step_once_it_is_left() {
    let before = json!([[0, 1], [0.5, 2], [1, 3]]);
    let first = |h: &Window| value(h, &format!("{POINTS}/0/0"));
    let (_root, path, mut h) = in_pieces();
    // while it is typed, undo and redo go through the pieces
    undo(&mut h);
    assert_eq!(first(&h), json!(0.75));
    undo(&mut h);
    assert_eq!(value(&h, POINTS), before);
    redo(&mut h);
    assert_eq!(first(&h), json!(0.75));
    redo(&mut h);
    assert_eq!(first(&h), json!(0.751));
    // left, they are one with the order
    h.key_press(Key::Tab);
    settle(&mut h);
    let after = json!([[0.5, 2], [0.751, 1], [1, 3]]);
    assert_eq!(value(&h, POINTS), after);
    undo(&mut h);
    assert_eq!(value(&h, POINTS), before);
    assert_eq!(step(&h), None);
    redo(&mut h);
    assert_eq!(value(&h, POINTS), after);
    save(&mut h);
    assert_eq!(saved_points(&path), after);

    // a piece that is done again alone is saved in order too
    let (_root, path, mut h) = in_pieces();
    undo(&mut h);
    undo(&mut h);
    redo(&mut h);
    save(&mut h);
    assert_eq!(saved_points(&path), sorted_points());

    // where the last piece needs no order, none of those before it comes back
    let (_root, path, mut h) = half_way();
    pause();
    type_into(&mut h, "decay points 1 1", "0.25");
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(value(&h, POINTS), json!([[0.25, 1], [0.5, 2], [1, 3]]));
    undo(&mut h);
    assert_eq!(value(&h, POINTS), before);
    save(&mut h);
    assert!(!unsaved(&h));
    assert_eq!(saved_points(&path), before);
}

#[test]
fn an_undo_and_a_save_write_the_table_that_was_there() {
    let before = json!([[0, 1], [0.5, 2], [1, 3]]);
    let accepted = |path: &Path| {
        contracts::Scene::read(path.with_file_name("scene.json")).expect("a scene");
        contracts::Study::read(path).expect("a study the contract accepts");
    };
    for pieces in [false, true] {
        let (_root, path, mut h) = if pieces { in_pieces() } else { half_way() };
        click(&mut h, "Save");
        settle(&mut h);
        accepted(&path);
        assert_ne!(saved_points(&path), before);
        undo(&mut h);
        assert_says(&h, "No errors");
        save(&mut h);
        assert_eq!(saved_points(&path), before);
        accepted(&path);
        assert!(!unsaved(&h));
        redo(&mut h);
        save(&mut h);
        assert_ne!(saved_points(&path), before);
        accepted(&path);
    }
}

#[test]
fn a_new_point_typed_with_a_pause_is_one_step() {
    let before = json!([[0, 1], [1, 3]]);
    let (_root, path) = table(before.clone());
    let mut h = show(&path, "oxygen");
    click(&mut h, "Add to decay points");
    settle(&mut h);
    type_into(&mut h, "decay points 3 1", "0.25");
    pause();
    type_into(&mut h, "decay points 3 2", "12");
    pause();
    type_into(&mut h, "decay points 3 2", "13");
    pause();
    type_into(&mut h, "decay points 3 1", "0.5");
    h.get_by_role_and_label(Role::TextInput, "initial").focus();
    settle(&mut h);
    let after = json!([[0, 1], [0.5, 13], [1, 3]]);
    assert_eq!(value(&h, POINTS), after);
    assert_eq!(step(&h), Some("Add points 3 of field oxygen".into()));
    undo(&mut h);
    assert_eq!(value(&h, POINTS), before);
    assert_eq!(step(&h), None);
    redo(&mut h);
    assert_eq!(value(&h, POINTS), after);
    save(&mut h);
    assert_eq!(saved_points(&path), after);
}

#[test]
fn an_edit_that_ends_the_typing_is_a_step_of_its_own() {
    let before = json!([[0, 1], [0.5, 2], [1, 3]]);
    type Act = fn(&mut Window);
    let acts: [(Act, &str); 4] = [
        (|h| tab(h, "Flux"), "Change boundaries 1 of field oxygen"),
        // (the third point, which is the second once they are in order)
        (
            |h| {
                type_into(h, "decay points 1 1", "5");
                click(h, "Remove decay points 3");
                settle(h);
                assert_eq!(value(h, POINTS), json!([[0.5, 2], [5, 1]]));
            },
            "Remove points 2 of field oxygen",
        ),
        (
            |h| h.state_mut().edit_study(set("/time/end", json!(20))),
            "Change it",
        ),
        (
            |h| {
                h.state_mut()
                    .edit_study(set(&format!("{POINTS}/2/1"), json!(9)))
            },
            "Change it",
        ),
    ];
    for (act, name) in acts {
        let (_root, _path, mut h) = in_pieces();
        act(&mut h);
        settle(&mut h);
        if name == "Change it" {
            assert!(step(&h).is_some_and(|step| !step.contains("points 1")));
        } else {
            assert_eq!(step(&h).as_deref(), Some(name));
        }
        undo(&mut h);
        let points = value(&h, POINTS);
        let firsts: Vec<_> = points
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p[0].as_f64())
            .collect();
        assert!(firsts.len() == 3 && firsts.is_sorted(), "{points}");
        assert_ne!(points, before);
        assert_eq!(step(&h), Some("Change points 1 of field oxygen".into()));
        undo(&mut h);
        assert_eq!(value(&h, POINTS), before);
        assert_eq!(step(&h), None);
    }
}

#[test]
fn a_step_is_named_by_a_key_and_the_number_in_its_list() {
    let (_root, _path, mut h) = half_way();
    assert_eq!(step(&h), Some("Change points 1 of field oxygen".into()));
    select(&mut h, "Time");
    type_into(&mut h, "outputs 2", "5");
    assert_eq!(step(&h), Some("Change outputs 2".into()));
    let (_root, path) = a_channel();
    let mut h = show(&path, "Scene");
    type_into(&mut h, "bounds_um 2 1", "900");
    assert_eq!(step(&h), Some("Change bounds_um 2".into()));
}

/// The table in the study's file.
fn saved_points(path: &Path) -> Value {
    json_of(path).pointer(POINTS).expect("a table").clone()
}

/// The lobules with a table, 0.75 typed as its first value and the focus still there.
fn half_way() -> (tempfile::TempDir, PathBuf, Window) {
    let (root, path) = table(json!([[0, 1], [0.5, 2], [1, 3]]));
    let mut h = show(&path, "oxygen");
    type_into(&mut h, "decay points 1 1", "0.75");
    settle(&mut h);
    let typed = json!([[0.75, 1], [0.5, 2], [1, 3]]);
    assert_eq!(value(&h, POINTS), typed);
    assert_says(&h, "table values must be strictly increasing");
    (root, path, h)
}

fn sorted_points() -> Value {
    json!([[0.5, 2], [0.75, 1], [1, 3]])
}

/// Saves where something is not saved; the file has the points in order, and looking at them
/// again changes nothing.
fn stays_sorted(h: &mut Window, path: &Path, points: &Value) {
    if unsaved(h) {
        save(h);
    }
    assert_eq!(saved_points(path), *points);
    select(h, "Time");
    select(h, "oxygen");
    wait(h);
    assert_eq!(value(h, POINTS), *points);
    assert!(!unsaved(h));
}

#[test]
fn a_click_on_save_saves_the_points_in_order() {
    let (_root, path, mut h) = half_way();
    click(&mut h, "Save");
    settle(&mut h);
    assert_eq!(saved_points(&path), sorted_points());
    assert!(!unsaved(&h));
    stays_sorted(&mut h, &path, &sorted_points());
    // the order is of the step that made it
    undo(&mut h);
    wait(&mut h);
    assert_eq!(value(&h, POINTS), json!([[0, 1], [0.5, 2], [1, 3]]));
}

#[test]
fn the_keys_save_the_points_in_order_and_the_focus_stays_at_its_point() {
    let (_root, path, mut h) = half_way();
    save(&mut h);
    assert_eq!(saved_points(&path), sorted_points());
    assert!(!unsaved(&h));
    assert_eq!(focused(&h), "decay points 2 1");
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(focused(&h), "decay points 2 2");
    assert!(!unsaved(&h));
    stays_sorted(&mut h, &path, &sorted_points());
}

#[test]
fn another_section_or_mode_leaves_the_points_in_order() {
    let (_root, path, mut h) = half_way();
    select(&mut h, "Time");
    assert_eq!(value(&h, POINTS), sorted_points());
    assert_says(&h, "No errors");
    stays_sorted(&mut h, &path, &sorted_points());

    let (_root, path, mut h) = half_way();
    tab(&mut h, "View");
    assert_eq!(value(&h, POINTS), sorted_points());
    tab(&mut h, "Build");
    stays_sorted(&mut h, &path, &sorted_points());

    // the form hidden, and its table closed
    let (_root, _path, mut h) = half_way();
    h.key_press_modifiers(Modifiers::COMMAND, Key::I);
    settle(&mut h);
    assert_eq!(value(&h, POINTS), sorted_points());
    let (_root, _path, mut h) = half_way();
    click(&mut h, "decay points");
    settle(&mut h);
    assert_eq!(value(&h, POINTS), sorted_points());
}

#[test]
fn an_edit_elsewhere_leaves_the_points_in_order() {
    let (_root, path, mut h) = half_way();
    tab(&mut h, "Flux");
    assert_eq!(value(&h, POINTS), sorted_points());
    let flux = json!({"tag": "portal_wall", "flux": 0.1});
    assert_eq!(value(&h, "/fields/0/boundaries/0"), flux);
    stays_sorted(&mut h, &path, &sorted_points());

    let (_root, path, mut h) = half_way();
    click(&mut h, "Remove decay points 3");
    settle(&mut h);
    let left = json!([[0.5, 2], [0.75, 1]]);
    assert_eq!(value(&h, POINTS), left);
    stays_sorted(&mut h, &path, &left);

    // one that comes while the focus is still in the point
    let (_root, path, mut h) = half_way();
    h.state_mut().edit_study(remove(&format!("{POINTS}/2")));
    settle(&mut h);
    assert_eq!(value(&h, POINTS), left);
    stays_sorted(&mut h, &path, &left);
    let (_root, _path, mut h) = half_way();
    h.state_mut().edit_study(set("/time/end", json!(20)));
    settle(&mut h);
    assert_eq!(value(&h, POINTS), sorted_points());
    assert_eq!(focused(&h), "decay points 2 1");
}

#[test]
fn a_click_in_the_table_is_of_the_point_that_was_clicked() {
    // the point goes to the end: another one is in its row once it is sorted
    let (_root, _path, mut h) = half_way();
    type_into(&mut h, "decay points 1 1", "5");
    click(&mut h, "Remove decay points 3");
    settle(&mut h);
    assert_eq!(value(&h, POINTS), json!([[0.5, 2], [5, 1]]));

    let (_root, _path, mut h) = half_way();
    type_into(&mut h, "decay points 1 1", "5");
    let cell = h.get_by_role_and_label(Role::TextInput, "decay points 3 2");
    let at = cell.rect().center();
    h.event(egui::Event::PointerMoved(at));
    h.drag_at(at);
    h.step();
    // (nothing moves under the pointer while it is pressed)
    wait(&mut h);
    assert_eq!(value(&h, &format!("{POINTS}/0/0")), json!(5));
    h.drop_at(at);
    settle(&mut h);
    assert_eq!(value(&h, POINTS), json!([[0.5, 2], [1, 3], [5, 1]]));
    assert_eq!(focused(&h), "decay points 2 2");
}

#[test]
fn a_study_that_is_left_is_saved_with_its_points_in_order() {
    let (_root, path, mut h) = half_way();
    palette(&mut h, "New study");
    until_said(&mut h, "Save the changes to");
    settle(&mut h);
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(saved_points(&path), sorted_points());

    let (_root, path, mut h) = half_way();
    let viewport = h.input_mut().viewports.get_mut(&egui::ViewportId::ROOT);
    viewport.unwrap().events.push(egui::ViewportEvent::Close);
    h.step();
    until_said(&mut h, "Save the changes to");
    settle(&mut h);
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(saved_points(&path), sorted_points());
}

#[test]
fn an_undo_while_a_first_value_is_typed_moves_no_point() {
    let (_root, path, mut h) = half_way();
    undo(&mut h);
    let before = json!([[0, 1], [0.5, 2], [1, 3]]);
    assert_eq!(value(&h, POINTS), before);
    select(&mut h, "Time");
    assert_eq!(value(&h, POINTS), before);
    assert!(!unsaved(&h));
    // done again, it is as it was typed
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    settle(&mut h);
    assert_eq!(value(&h, &format!("{POINTS}/0/0")), json!(0.75));
    // and saved, it is in order
    save(&mut h);
    assert_eq!(saved_points(&path), sorted_points());
}

#[test]
fn a_new_point_goes_to_its_place_once_it_is_left() {
    let (_root, path) = table(json!([[0, 1], [1, 3]]));
    let mut h = show(&path, "oxygen");
    click(&mut h, "Add to decay points");
    settle(&mut h);
    type_into(&mut h, "decay points 3 1", "0.25");
    type_into(&mut h, "decay points 3 2", "12");
    settle(&mut h);
    assert_eq!(value(&h, POINTS), json!([[0, 1], [1, 3], [0.25, 12]]));
    h.get_by_role_and_label(Role::TextInput, "initial").focus();
    settle(&mut h);
    assert_eq!(value(&h, POINTS), json!([[0, 1], [0.25, 12], [1, 3]]));
    assert_eq!(focused(&h), "initial");
}

#[test]
fn points_that_are_only_looked_at_stay_as_they_are() {
    let given = json!([[1, 1], [0, 2]]);
    let (_root, path) = table(given.clone());
    let mut h = show(&path, "oxygen");
    for name in ["decay points 1 1", "decay points 2 1", "decay points 1 2"] {
        h.get_by_role_and_label(Role::TextInput, name).focus();
        settle(&mut h);
    }
    // another number than the first moves none either
    type_into(&mut h, "decay points 1 2", "5");
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(value(&h, POINTS), json!([[1, 5], [0, 2]]));
}

#[test]
fn two_equal_first_values_are_marked() {
    let (_root, path) = table(json!([[0, 1], [0.5, 2], [1, 3]]));
    let mut h = show(&path, "oxygen");
    assert!(!says(&h, "first value"));
    type_into(&mut h, "decay points 2 1", "1");
    settle(&mut h);
    assert_says(&h, "The same first value as point 3.");
    assert_says(&h, "The same first value as point 2.");
    type_into(&mut h, "decay points 2 1", "0.5");
    settle(&mut h);
    assert!(!says(&h, "first value"));
}

#[test]
fn a_long_table_is_drawn_in_pages_and_edited_by_the_keyboard() {
    const ROWS: usize = 40_321;
    let rows: Vec<Value> = (0..ROWS).map(|i| json!([i, 1])).collect();
    let (_root, path) = tissue(lobules(), |study| {
        for key in ["decay", "source"] {
            study["fields"][0][key] = json!({"map": "zonation", "points": rows});
        }
        study["fields"][0]["source"]["points"][30_000][1] = json!("much");
    });
    let mut h = show(&path, "oxygen");
    assert_eq!(points(&h, "decay").len(), 100);
    assert_eq!(points(&h, "source").len(), 100);
    let start = std::time::Instant::now();
    for _ in 0..20 {
        h.step();
    }
    assert!(
        start.elapsed().as_secs_f32() < 10.0,
        "{:?}",
        start.elapsed()
    );
    // a first value moved past the page it is on is followed there
    type_into(&mut h, "decay points 2 1", "20000.5");
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(value(&h, &format!("{POINTS}/20000/0")), json!(20000.5));
    assert_eq!(focused(&h), "decay points 20001 2");
    // a message far down leads to its page
    open_messages(&mut h);
    let mut messages = h.query_all_by_role(Role::Button);
    let message = messages.find_map(|n| {
        let label = n.accesskit_node().label()?;
        label
            .contains("source \u{203a} points 30001")
            .then_some(label)
    });
    drop(messages);
    click(&mut h, &message.expect("the message"));
    settle(&mut h);
    assert!(
        focused(&h).starts_with("source points 30001"),
        "{}",
        focused(&h)
    );
}

// --- a mesh -------------------------------------------------------------------------------------

/// The names of the formats, as they are offered.
const FORMATS: [&str; 6] = [
    "gmsh",
    "polygons",
    "lobules",
    "vessels",
    "voxels",
    "avascular",
];

fn scene(h: &Window, pointer: &str) -> Value {
    let builder = h.state().builder().expect("a study is open");
    let at = At::new(Part::Scene, pointer);
    builder.doc.get(&at).cloned().unwrap_or_default()
}

#[test]
fn a_mesh_keeps_what_both_formats_have_and_undo_brings_back_the_rest() {
    let (_root, path) = a_channel();
    let mut h = show(&path, "Scene");
    let before = scene(&h, "").to_string();
    assert_eq!(combo(&h, "format"), "avascular");
    choose(&mut h, "format", "voxels");
    assert_eq!(
        scene(&h, "/mesh"),
        json!({
            "format": "voxels",
            "voxel_um": 100,
            "bounds_um": [[0, 0, 0], [800, 100, 100]],
            "path": "",
            "terminals": "trees",
            "terminal_ball_um": 4000,
        })
    );
    assert_says(&h, "No file is given for the vessels: choose one.");
    assert_eq!(step(&h).as_deref(), Some("Change mesh"));
    undo(&mut h);
    assert_eq!(scene(&h, "").to_string(), before, "one step");
    assert!(!unsaved(&h));
    // a format of the plane makes the scene one, in the same step
    choose(&mut h, "format", "polygons");
    assert_eq!(scene(&h, "/dimension"), json!(2));
    assert!(scene(&h, "/mesh/bounds_um").is_null());
    assert_eq!(step(&h).as_deref(), Some("Change mesh"));
    undo(&mut h);
    assert_eq!(scene(&h, "").to_string(), before, "one step");
    redo(&mut h);
    assert_eq!(scene(&h, "/mesh/format"), json!("polygons"));
}

#[test]
fn every_format_starts_as_a_scene_the_contract_takes() {
    let (_root, path) = a_channel();
    let mut h = show(&path, "Scene");
    let schema = contracts::schema_scene();
    let formats = schema["$defs"]["MeshSource"]["oneOf"].as_array().unwrap();
    let formats: Vec<_> = formats
        .iter()
        .map(|format| format["properties"]["format"]["const"].as_str().unwrap())
        .collect();
    assert_eq!(formats, FORMATS);
    for format in FORMATS {
        let before = scene(&h, "").to_string();
        if format != "avascular" {
            assert!(open_box(&mut h, "format").iter().any(|name| name == format));
            click(&mut h, format);
            settle(&mut h);
        }
        assert_eq!(scene(&h, "/mesh/format"), json!(format));
        let taken = contracts::Scene::from_value(scene(&h, ""), &path);
        assert!(taken.is_ok(), "{format}: {taken:?}");
        if format != "avascular" {
            undo(&mut h);
        }
        assert_eq!(scene(&h, "").to_string(), before, "{format}");
    }
}

#[test]
fn a_mesh_of_no_format_is_shown_and_one_can_be_chosen() {
    for mesh in [
        json!({"format": "tetgen", "path": "a.node"}),
        json!({"path": "a.node"}),
        json!("a.node"),
        Value::Null,
    ] {
        let mut given = meshed();
        given["mesh"] = mesh.clone();
        let (_root, path) = tissue(given, |_| {});
        let mut h = show(&path, "Scene");
        assert_eq!(scene(&h, "/mesh"), mesh);
        if !mesh.is_null() {
            assert_says(&h, "a.node");
        }
        choose(&mut h, "mesh format", "gmsh");
        let kept = mesh["path"].as_str().unwrap_or_default();
        assert_eq!(scene(&h, "/mesh/path"), json!(kept));
        assert_eq!(combo(&h, "format"), "gmsh");
        undo(&mut h);
        assert_eq!(scene(&h, "/mesh"), mesh);
    }
}

#[test]
fn the_box_that_mends_an_unknown_format_is_marked_and_the_reason_said_once() {
    let mut given = meshed();
    given["mesh"] = json!({"format": "tetgen", "path": "a.node"});
    let (_root, path) = tissue(given, |_| {});
    let h = show(&path, "Scene");
    let format = h.get_by_role_and_label(Role::ComboBox, "mesh format");
    let format = format.accesskit_node();
    assert_eq!(
        format.data().invalid(),
        Some(egui::accesskit::Invalid::True)
    );
    assert_says(&h, "a.node");
    let labels = h.query_all_by_role(Role::Label);
    let said = labels.filter_map(|n| n.accesskit_node().value());
    let said: Vec<_> = said.filter(|text| text.contains("lobules")).collect();
    assert_eq!(said.len(), 1, "{said:?}");
}

#[test]
fn a_number_half_typed_in_a_mesh_is_dropped_by_a_switch() {
    let (_root, path) = a_channel();
    let mut h = show(&path, "Scene");
    type_into(&mut h, "voxel_um", "-");
    choose(&mut h, "format", "voxels");
    assert_eq!(field(&h, "voxel_um"), "100");
    assert!(!says(&h, "This is not a number yet"));
}

#[test]
fn the_map_of_new_lobules_is_none_the_scene_has() {
    let mut given = meshed();
    given["maps"][0]["id"] = json!("zonation");
    let (_root, path) = tissue(given, |_| {});
    let mut h = show(&path, "Scene");
    choose(&mut h, "format", "lobules");
    assert_eq!(scene(&h, "/mesh/zonation/map"), json!("zonation_2"));
    assert!(contracts::Scene::from_value(scene(&h, ""), &path).is_ok());
}

// --- a start in space ---------------------------------------------------------------------------

const START: &str = "/voxel/initial_states/0";

/// The channel whose dead fraction starts in a sphere.
fn started(change: impl FnOnce(&mut Value)) -> (tempfile::TempDir, PathBuf) {
    changed_channel(|study| {
        study["voxel"]["initial_states"] = json!([{
            "id": "dead", "center_um": [400, 50, 50], "radius_um": 40, "inside": 0.2, "outside": 0
        }]);
        change(&mut study["voxel"]["initial_states"][0]);
    })
}

#[test]
fn a_sphere_becomes_an_ellipsoid_and_back() {
    let (_root, path) = started(|_| {});
    let mut h = show(&path, "Voxel");
    let sphere = value(&h, START).to_string();
    assert!(chosen(&h, "Sphere") && !chosen(&h, "Ellipsoid"));
    assert_eq!(field(&h, "initial_states 1 radius_um"), "40");
    tab(&mut h, "Ellipsoid");
    let ellipsoid = value(&h, START);
    assert_eq!(ellipsoid["semiaxes_um"], json!([40, 40, 40]));
    assert!(ellipsoid["radius_um"].is_null());
    assert_eq!(step(&h).as_deref(), Some("Change initial_states 1"));
    tab(&mut h, "Sphere");
    assert_eq!(value(&h, START).to_string(), sphere);
    // axes that differ, and a rotation, are lost for the first one, and undo has them again
    tab(&mut h, "Ellipsoid");
    type_into(&mut h, "initial_states 1 semiaxes_um 2", "80");
    for (axis, angle) in ["10", "20", "30"].into_iter().enumerate() {
        let name = format!("initial_states 1 rotation_deg {}", axis + 1);
        type_into(&mut h, &name, angle);
    }
    settle(&mut h);
    let turned = value(&h, START);
    assert_eq!(turned["semiaxes_um"], json!([40, 80, 40]));
    assert_eq!(turned["rotation_deg"], json!([10, 20, 30]));
    tab(&mut h, "Sphere");
    assert_eq!(value(&h, START).to_string(), sphere);
    undo(&mut h);
    assert_eq!(value(&h, START).to_string(), turned.to_string(), "one step");
}

#[test]
fn a_start_of_two_shapes_says_what_is_there() {
    for (axes, rotation, said) in [
        (true, false, "A radius and semi-axes are given"),
        (false, true, "A radius and a rotation are given"),
        (true, true, "A radius, semi-axes and a rotation are given"),
    ] {
        let (_root, path) = started(|start| {
            if axes {
                start["semiaxes_um"] = json!([1, 2, 3]);
            }
            if rotation {
                start["rotation_deg"] = json!([0, 0, 30]);
            }
        });
        let h = show(&path, "Voxel");
        assert_says(&h, said);
    }
}

#[test]
fn a_radius_half_typed_is_dropped_by_a_switch() {
    let (_root, path) = started(|_| {});
    let mut h = show(&path, "Voxel");
    type_into(&mut h, "initial_states 1 radius_um", "-");
    tab(&mut h, "Ellipsoid");
    type_into(&mut h, "initial_states 1 semiaxes_um 2", "-");
    tab(&mut h, "Sphere");
    assert_eq!(field(&h, "initial_states 1 radius_um"), "40");
    tab(&mut h, "Ellipsoid");
    assert_eq!(field(&h, "initial_states 1 semiaxes_um 2"), "40");
    assert!(!says(&h, "This is not a number yet"));
}

#[test]
fn a_new_start_is_given_from_nothing_and_one_of_both_shapes_keeps_the_one_chosen() {
    let (_root, path) = changed_channel(|study| study["voxel"]["initial_states"] = json!([]));
    let mut h = show(&path, "Voxel");
    click(&mut h, "Add to initial_states");
    settle(&mut h);
    let revision = h.state().builder().unwrap().doc.revision();
    assert!(chosen(&h, "Sphere"));
    tab(&mut h, "Ellipsoid");
    assert!(chosen(&h, "Ellipsoid"));
    assert_eq!(h.state().builder().unwrap().doc.revision(), revision);
    for axis in 1..=3 {
        let name = format!("initial_states 1 semiaxes_um {axis}");
        type_into(&mut h, &name, "5");
    }
    assert_eq!(value(&h, START)["semiaxes_um"], json!([5, 5, 5]));
    let (_root, path) = started(|start| start["semiaxes_um"] = json!([1, 2, 3]));
    let mut h = show(&path, "Voxel");
    assert!(!chosen(&h, "Sphere") && !chosen(&h, "Ellipsoid"));
    tab(&mut h, "Ellipsoid");
    let left = value(&h, START);
    assert_eq!(left["semiaxes_um"], json!([1, 2, 3]));
    assert!(left["radius_um"].is_null());
}

// --- what is named of the cell model ------------------------------------------------------------

/// A model with rules: the parameter `state` has a rate rule, `output` an assignment rule.
const RULES: &str = include_str!("../../voxstrata-io/tests/sbml/rules.xml");

#[test]
fn a_species_is_picked_from_the_model() {
    let (_root, path) = a_channel();
    let mut h = show(&path, "Cells");
    let [species, field_of] = ["species 1 species", "species 1 field"];
    assert_eq!(combo(&h, species), "D_blood");
    assert_eq!(combo(&h, field_of), "S");
    // side by side
    let at = |name| h.get_by_role_and_label(Role::ComboBox, name).rect();
    assert_eq!(at(species).center().y, at(field_of).center().y);
    assert!(at(species).right() < at(field_of).left());
    // those reactions change, and no enzyme that a rule sets
    let offered = open_box(&mut h, species);
    assert_eq!(offered, ["D_blood", "M_blood", "D", "M"]);
    click(&mut h, "M_blood");
    settle(&mut h);
    assert_eq!(
        value(&h, "/cells/species/0"),
        json!({"field": "S", "species": "M_blood"})
    );
    undo(&mut h);
    assert_eq!(value(&h, "/cells/species/0/species"), json!("D_blood"));
    let offered = open_box(&mut h, field_of);
    assert_eq!(offered, ["S", "P"]);
}

#[test]
fn the_names_of_a_species_row_have_the_room_in_a_narrow_form() {
    let (_root, path) = a_channel();
    let mut h = show(&path, "Cells");
    narrow(&mut h);
    let at = |h: &Window, name: &str| h.get_by_role_and_label(Role::ComboBox, name).rect();
    let [species, field_of] = ["species 1 species", "species 1 field"].map(|name| at(&h, name));
    assert!(species.bottom() <= field_of.top(), "one over the other");
    assert!(species.width() > 150.0 && field_of.width() > 150.0);
    choose(&mut h, "species 1 species", "M_blood");
    assert_eq!(value(&h, "/cells/species/0/species"), json!("M_blood"));
    click(&mut h, "Remove species 1");
    settle(&mut h);
    assert_eq!(value(&h, "/cells/species").as_array().unwrap().len(), 1);
}

#[test]
fn a_name_the_model_lacks_is_shown_and_marked_until_another_is_chosen() {
    let (_root, path) = changed_channel(|study| {
        study["cells"]["species"][0]["species"] = json!("glucose");
        study["cells"]["volumes"]["cells"] = json!("V_liver");
    });
    let mut h = show(&path, "Cells");
    assert_eq!(combo(&h, "species 1 species"), "glucose");
    assert_says(&h, "The cell model has no species 'glucose'.");
    assert_eq!(combo(&h, "cells"), "V_liver");
    assert_says(&h, "The cell model has no compartment 'V_liver'.");
    let before = value(&h, "").to_string();
    choose(&mut h, "cells", "V_cells");
    assert!(!says(&h, "V_liver"));
    undo(&mut h);
    assert_eq!(value(&h, "").to_string(), before, "one step");
}

#[test]
fn a_parameter_is_shown_with_the_models_value_and_unit() {
    let (_root, path) = changed_channel(|study| {
        study["cells"]["parameters"] = json!([{"id": "k_uptake", "value": 1}]);
    });
    let mut h = show(&path, "Cells");
    assert_says(&h, "0.25 per_min in the model");
    let offered = open_box(&mut h, "id");
    // (V_max is set by an assignment rule, which would override it)
    let parameters = ["k_uptake", "Km_D", "position", "dead", "inflow"];
    assert_eq!(offered[..5], parameters);
    assert_eq!(offered[5..], ["V_blood", "V_cells", "V_voxel"]);
    assert_says(&h, "0.5 mM");
    click(&mut h, "Km_D");
    settle(&mut h);
    assert_says(&h, "0.5 mM in the model");
    assert!(!says(&h, "0.25 per_min in the model"));
}

#[test]
fn only_parameters_with_a_rate_rule_start_in_space() {
    let (_root, path) = started(|start| start["id"] = json!("position"));
    let mut h = show(&path, "Voxel");
    assert_eq!(combo(&h, "initial_states 1 id"), "position");
    assert_says(&h, "'position' is no dimensionless parameter");
    assert_eq!(open_box(&mut h, "initial_states 1 id"), ["dead"]);
    click(&mut h, "dead");
    settle(&mut h);
    assert_eq!(value(&h, START)["id"], json!("dead"));
}

#[test]
fn only_parameters_with_an_assignment_rule_are_written_as_images() {
    let (_root, path) = changed_channel(|study| {
        study["voxel"]["cell_outputs"] = json!(["state"]);
        study["cells"]["outputs"] = json!(["output"]);
    });
    std::fs::write(path.with_file_name("cell.xml"), RULES).unwrap();
    let mut h = show(&path, "Voxel");
    assert_eq!(open_box(&mut h, "cell_outputs 1"), ["output"]);
    click(&mut h, "output");
    settle(&mut h);
    assert_eq!(value(&h, "/voxel/cell_outputs"), json!(["output"]));
    // one more is added by its box
    click(&mut h, "Add to cell_outputs");
    settle(&mut h);
    choose(&mut h, "cell_outputs 2", "output");
    assert_eq!(
        value(&h, "/voxel/cell_outputs"),
        json!(["output", "output"])
    );
    select(&mut h, "Cells");
    let offered = open_box(&mut h, "outputs 1");
    assert!(offered.contains(&"state".into()) && offered.contains(&"output".into()));
    assert!(!offered.contains(&"given".into()), "{offered:?}");
}

#[test]
fn without_a_model_the_names_are_text_and_it_is_said_once() {
    for (cell, why) in [
        (Some("no model"), "cell.xml cannot be read"),
        (None, "cell.xml is not there"),
    ] {
        let (_root, path) = changed_channel(|study| {
            study["cells"]["parameters"] = json!([{"id": "k_uptake", "value": 1}]);
        });
        let file = path.with_file_name("cell.xml");
        match cell {
            Some(text) => std::fs::write(file, text).unwrap(),
            None => std::fs::remove_file(file).unwrap(),
        }
        let mut h = show(&path, "Cells");
        for name in ["species 1 species", "blood", "id"] {
            assert!(!field(&h, name).is_empty(), "{name}");
        }
        let said = h.query_all_by_role(Role::Label);
        let said = said.filter_map(|n| n.accesskit_node().value());
        assert_eq!(said.filter(|text| text.contains(why)).count(), 1);
        type_into(&mut h, "species 1 species", "glucose");
        assert_eq!(value(&h, "/cells/species/0/species"), json!("glucose"));
    }
}

#[test]
fn a_long_list_of_names_is_filtered_by_typing() {
    let (_root, path) = changed_channel(|study| {
        study["cells"]["parameters"] = json!([{"id": "k_uptake", "value": 1}]);
    });
    let file = path.with_file_name("cell.xml");
    let model = std::fs::read_to_string(&file).unwrap();
    let many: String = (0..5000)
        .map(|i| format!(r#"<parameter id="k_{i}" value="{i}" constant="true"/>"#))
        .collect();
    let model = model.replace("</listOfParameters>", &format!("{many}</listOfParameters>"));
    std::fs::write(file, model).unwrap();
    let mut h = show(&path, "Cells");
    assert!(open_box(&mut h, "id").len() < 30);
    h.event(egui::Event::Text("K_499".into()));
    settle(&mut h);
    let rows = h.query_all_by_role(Role::Button);
    let rows = rows.filter_map(|n| n.accesskit_node().label());
    let rows: Vec<_> = rows.filter(|name| name.starts_with("k_")).collect();
    assert_eq!(rows.len(), 11, "{rows:?}");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(value(&h, "/cells/parameters/0/id"), json!("k_499"));
}

// --- files --------------------------------------------------------------------------------------

/// The window of the study at `path`, whose dialogs choose `file`.
fn picking(path: &Path, file: &Path, section: &str) -> Window {
    let (study, file) = (path.display().to_string(), file.to_path_buf());
    let mut h = harness([1440.0, 900.0], move |cc| {
        let app = StudioApp::launch(cc, Some(&study), None).expect("the window opens");
        app.with_file_picker(Box::new(picks(&[file.as_path(); 3])))
            .with_folder_picker(Box::new(picks(&[file.as_path(); 3])))
    });
    settle(&mut h);
    select(&mut h, section);
    h
}

#[test]
fn a_file_beside_the_study_is_written_relative() {
    let (root, path) = a_channel();
    let folder = path.parent().unwrap();
    std::fs::create_dir(folder.join("models")).unwrap();
    std::fs::create_dir(root.path().join("shared")).unwrap();
    let below = folder.join("models").join("liver.xml");
    let elsewhere = root.path().join("shared").join("liver.xml");
    std::fs::copy(folder.join("cell.xml"), &below).unwrap();
    std::fs::copy(folder.join("cell.xml"), &elsewhere).unwrap();
    let around = folder.join("models").join("..").join("cell.xml");
    for (chosen, written) in [
        (&below, "models/liver.xml".to_owned()),
        (&elsewhere, whole(&elsewhere)),
        (&around, "cell.xml".to_owned()),
    ] {
        let mut h = picking(&path, chosen, "Cells");
        if written == "cell.xml" {
            type_into(&mut h, "model", "other.xml");
        }
        click(&mut h, "Choose the cell model");
        until(&mut h, "the file", |h| {
            value(h, "/cells/model") == json!(written)
        });
        settle(&mut h);
        assert!(!says(&h, "is not there"));
        undo(&mut h);
        assert_ne!(value(&h, "/cells/model"), json!(written), "one step");
    }
}

#[test]
fn a_path_of_the_scene_is_written_from_the_scenes_folder() {
    let (root, path) = tissue(meshed(), |study| {
        study["scene"] = json!("geometry/scene.json")
    });
    let folder = path.with_file_name("geometry");
    std::fs::create_dir(&folder).unwrap();
    std::fs::rename(path.with_file_name("scene.json"), folder.join("scene.json")).unwrap();
    std::fs::create_dir(folder.join("maps")).unwrap();
    for (button, file, at, written) in [
        (
            "Choose the mesh",
            folder.join("a.msh"),
            "/mesh/path",
            "a.msh".to_owned(),
        ),
        (
            "Choose the folder of map 2",
            folder.join("maps"),
            "/maps/1/path",
            "maps".to_owned(),
        ),
        (
            "Choose the mesh",
            path.with_file_name("b.msh"),
            "/mesh/path",
            whole(&path.with_file_name("b.msh")),
        ),
    ] {
        let mut h = picking(&path, &file, "Scene");
        click(&mut h, button);
        until(&mut h, "the file", |h| scene(h, at) == json!(written));
    }
    drop(root);
}

/// A path as it is written whole in a study: with `/` on every system, as a study goes from one to
/// another.
fn whole(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

#[test]
fn a_file_of_a_new_study_is_written_whole() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("cell.xml");
    std::fs::write(&file, "x").unwrap();
    let chosen = file.clone();
    let mut h = harness([1440.0, 900.0], move |cc| {
        let app = StudioApp::launch(cc, None, None).expect("the window opens");
        app.with_file_picker(Box::new(picks(&[&chosen])))
    });
    palette(&mut h, "New study");
    settle(&mut h);
    click(&mut h, "Add cells");
    settle(&mut h);
    click(&mut h, "Choose the cell model");
    let written = json!(whole(&file));
    until(&mut h, "the file", |h| value(h, "/cells/model") == written);
}

#[test]
fn a_file_chosen_for_a_path_that_changed_since_is_not_taken() {
    let (_root, path) = a_channel();
    let (send, answer) = std::sync::mpsc::channel::<PathBuf>();
    let answer = std::sync::Arc::new(std::sync::Mutex::new(answer));
    let study = path.display().to_string();
    let mut h = harness([1440.0, 900.0], move |cc| {
        let app = StudioApp::launch(cc, Some(&study), None).expect("the window opens");
        app.with_file_picker(Box::new(move |_| {
            let answer = answer.clone();
            Box::pin(async move { answer.lock().unwrap().recv().ok() })
        }))
    });
    settle(&mut h);
    select(&mut h, "Cells");
    click(&mut h, "Choose the cell model");
    type_into(&mut h, "model", "other.xml");
    send.send(path.with_file_name("late.xml")).unwrap();
    until_said(&mut h, "The study changed while the file was chosen");
    assert_eq!(value(&h, "/cells/model"), json!("other.xml"));
}

// --- the time -----------------------------------------------------------------------------------

/// The channel with the time `end`.
fn ending(end: f64) -> (tempfile::TempDir, PathBuf) {
    changed_channel(|study| {
        study["time"] = json!({"end": end, "dt": 0.25, "outputs": [0, end]});
    })
}

fn fill(h: &mut Window, every: &str) {
    type_into(h, "outputs every", every);
    settle(h);
    click(h, "Fill the outputs");
    settle(h);
}

fn outputs(h: &Window) -> Vec<f64> {
    let outputs = value(h, "/time/outputs");
    outputs
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_f64().unwrap())
        .collect()
}

#[test]
fn outputs_every_five_seconds_end_at_the_end() {
    let (_root, path) = ending(22.0);
    let mut h = show(&path, "Time");
    let before = value(&h, "").to_string();
    type_into(&mut h, "outputs every", "5");
    settle(&mut h);
    // it is said before it is done
    assert_says(
        &h,
        "6 outputs from 0 s, the last at 22 s, 2 s after the one before.",
    );
    assert_eq!(value(&h, "").to_string(), before);
    click(&mut h, "Fill the outputs");
    settle(&mut h);
    assert_eq!(outputs(&h), [0.0, 5.0, 10.0, 15.0, 20.0, 22.0]);
    assert_eq!(h.state().builder().unwrap().errors(), Some(0));
    assert_eq!(step(&h).as_deref(), Some("Change outputs"));
    undo(&mut h);
    assert_eq!(value(&h, "").to_string(), before, "one step");
    type_into(&mut h, "end", "20");
    fill(&mut h, "5");
    assert_eq!(outputs(&h), [0.0, 5.0, 10.0, 15.0, 20.0]);
    assert_says(&h, "5 outputs from 0 s, the last at 20 s.");
}

#[test]
fn nothing_is_filled_while_the_step_is_no_number() {
    let (_root, path) = ending(20.0);
    let mut h = show(&path, "Time");
    let before = value(&h, "").to_string();
    for no_number in ["1e", "-", "1e999", ""] {
        type_into(&mut h, "outputs every", "5");
        settle(&mut h);
        assert_says(&h, "5 outputs from 0 s");
        match no_number {
            // (typed nothing takes nothing away)
            "" => h.key_press(Key::Backspace),
            text => type_into(&mut h, "outputs every", text),
        }
        h.step();
        let off = |h: &Window| {
            let fill = h.get_by_role_and_label(Role::Button, "Fill the outputs");
            assert!(fill.accesskit_node().is_disabled(), "{no_number:?}");
            assert!(!says(h, "outputs from 0 s"), "{no_number:?}");
        };
        // in the pass it is typed in, later, and once the field is left
        off(&h);
        settle(&mut h);
        off(&h);
        click(&mut h, "Fill the outputs");
        settle(&mut h);
        assert_eq!(value(&h, "").to_string(), before, "{no_number:?}");
        if !no_number.is_empty() {
            h.get_by_role_and_label(Role::TextInput, "dt").focus();
            settle(&mut h);
            assert_says(&h, "This is not a number yet");
            off(&h);
        }
    }
}

#[test]
fn the_end_of_filled_outputs_is_said_as_it_is() {
    for (end, every, said) in [
        (
            5400.5,
            "600",
            "the last at 5400.5 s, 0.5 s after the one before.",
        ),
        (
            123456.75,
            "1000",
            "the last at 123456.75 s, 456.75 s after the one before.",
        ),
        (0.3, "0.2", "the last at 0.3 s, 0.1 s after the one before."),
    ] {
        let (_root, path) = ending(end);
        let mut h = show(&path, "Time");
        type_into(&mut h, "outputs every", every);
        settle(&mut h);
        assert_says(&h, said);
    }
}

#[test]
fn outputs_that_are_missing_are_filled_in_one_step() {
    for missing in [None, Some(Value::Null)] {
        let (_root, path) = changed_channel(|study| {
            study["time"] = json!({"end": 10, "dt": 1});
            if let Some(null) = &missing {
                study["time"]["outputs"] = null.clone();
            }
        });
        let mut h = show(&path, "Time");
        let before = value(&h, "").to_string();
        // it looks as every list that is missing: the word in the column of the controls, and
        // the plus at the end of the row, in line with the buttons that remove the values above
        let add = h.get_by_role_and_label(Role::Button, "Add outputs").rect();
        assert!((add.width() - add.height()).abs() < 0.5, "{add:?}");
        assert_says(&h, "missing");
        fill(&mut h, "5");
        assert_eq!(outputs(&h), [0.0, 5.0, 10.0]);
        assert_eq!(field(&h, "outputs 3"), "10");
        undo(&mut h);
        assert_eq!(value(&h, "").to_string(), before, "one step");
        // the list may be begun by hand as well
        click(&mut h, "Add outputs");
        settle(&mut h);
        assert_eq!(value(&h, "/time/outputs"), json!([]));
        click(&mut h, "Add to outputs");
        settle(&mut h);
        type_into(&mut h, "outputs 1", "10");
        settle(&mut h);
        assert_eq!(outputs(&h), [10.0]);
    }
}

#[test]
fn small_steps_do_not_drift() {
    let (_root, path) = ending(100.0);
    let mut h = show(&path, "Time");
    fill(&mut h, "0.1");
    let filled = value(&h, "/time/outputs");
    let filled = filled.as_array().unwrap();
    assert_eq!(filled.len(), 1001);
    assert_eq!(filled[3].to_string(), "0.3");
    assert_eq!(filled[999].to_string(), "99.9");
    assert_eq!(filled[1000], value(&h, "/time/end"));
}

#[test]
fn more_than_ten_thousand_outputs_are_refused_with_their_count() {
    let (_root, path) = ending(10_000.0);
    let mut h = show(&path, "Time");
    let before = value(&h, "").to_string();
    type_into(&mut h, "outputs every", "1");
    settle(&mut h);
    assert_says(
        &h,
        "These would be 10,001 outputs, and at most 10,000 are filled in.",
    );
    click(&mut h, "Fill the outputs");
    settle(&mut h);
    assert_eq!(value(&h, "").to_string(), before);
    // (no list is made of these)
    type_into(&mut h, "outputs every", "1e-300");
    settle(&mut h);
    assert_says(&h, "at most 10,000 are filled in.");
    for no_step in ["0", "-1"] {
        type_into(&mut h, "outputs every", no_step);
        settle(&mut h);
        assert_says(&h, "The step has to be more than 0.");
    }
}

#[test]
fn times_are_shown_in_another_unit_too_and_written_in_seconds() {
    let (_root, path) = ending(5400.0);
    let mut h = show(&path, "Time");
    let before = value(&h, "").to_string();
    // by the size of the end at first
    assert!(chosen(&h, "h"));
    assert_says(&h, "1.5 h");
    assert_eq!(field(&h, "end"), "5400");
    tab(&mut h, "min");
    assert_says(&h, "90 min");
    tab(&mut h, "s");
    assert!(!says(&h, "90 min") && !says(&h, "1.5 h"));
    assert_eq!(value(&h, "").to_string(), before);
    assert!(!unsaved(&h));
    // a short one is read with a power of ten, and the outputs say the unit once
    type_into(&mut h, "dt", "0.25");
    tab(&mut h, "h");
    assert_says(&h, "6.94e-5 h");
    assert_says(&h, "time, h");
    // and it does not change under a number that is typed
    let mut h = show(&path, "Time");
    type_into(&mut h, "end", "30");
    assert!(chosen(&h, "h"));
    assert_says(&h, "0.008333 h");
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(chosen(&h, "s"));
}

#[test]
fn an_output_typed_out_of_order_goes_to_its_place_once_it_is_left() {
    let (_root, path) = a_channel();
    let mut h = show(&path, "Time");
    let before = value(&h, "").to_string();
    click(&mut h, "Add to outputs");
    settle(&mut h);
    type_into(&mut h, "outputs 5", "1");
    assert_eq!(
        outputs(&h),
        [0.0, 5.0, 10.0, 20.0, 1.0],
        "not while it is typed"
    );
    type_into(&mut h, "outputs 5", "15");
    h.get_by_role_and_label(Role::TextInput, "dt").focus();
    settle(&mut h);
    assert_eq!(outputs(&h), [0.0, 5.0, 10.0, 15.0, 20.0]);
    undo(&mut h);
    assert_eq!(value(&h, "").to_string(), before, "one step");
    // a save while it is typed has them in order too
    type_into(&mut h, "outputs 2", "12");
    save(&mut h);
    until(&mut h, "the save", |h| !unsaved(h));
    assert_eq!(json_of(&path)["time"]["outputs"], json!([0, 10, 12, 20]));
}

// --- read only ----------------------------------------------------------------------------------

#[test]
fn a_read_only_study_shows_its_mesh_cells_and_time() {
    let (_root, path) = started(|_| {});
    let mut study = json_of(&path);
    study["time"]["pace"] = json!(1);
    std::fs::write(&path, study.to_string()).unwrap();
    let mut h = show(&path, "Scene");
    assert!(h.state().builder().unwrap().doc.read_only());
    assert_eq!(field(&h, "format"), "avascular");
    select(&mut h, "Cells");
    assert_eq!(field(&h, "species 1 species"), "D_blood");
    assert_eq!(field(&h, "model"), "cell.xml");
    assert!(!button(&h, "Choose the cell model"));
    select(&mut h, "Voxel");
    assert_eq!(field(&h, "initial_states 1 radius_um"), "40");
    tab(&mut h, "Ellipsoid");
    select(&mut h, "Time");
    assert_eq!(field(&h, "outputs 2"), "5");
    assert!(!button(&h, "Fill the outputs"));
    assert_eq!(h.state().builder().unwrap().doc.revision(), 0);
    assert!(!says(&h, "The edit was not made"));
}

#[test]
fn a_study_that_is_read_only_shows_its_editors_and_takes_no_edit() {
    let (_root, path) = tissue(lobules(), |study| {
        study["fields"][0]["decay"] = json!({"map": "zonation", "points": [[0, 1], [1, 3]]});
        study["fields"][0]["charge"] = json!(1);
    });
    let mut h = show(&path, "oxygen");
    assert!(h.state().builder().unwrap().doc.read_only());
    assert_eq!(field(&h, "diffusion"), "2000");
    assert_eq!(field(&h, "decay map"), "zonation");
    assert_eq!(field(&h, "decay points 2 2"), "3");
    assert_eq!(field(&h, "boundaries 1 tag"), "portal_wall");
    assert_eq!(field(&h, "boundaries 1 fixed concentration"), "0.1");
    assert!(chosen(&h, FIXED));
    tab(&mut h, "Flux");
    assert!(h.query_by_role_and_label(Role::ComboBox, HOW).is_none());
    assert!(!button(&h, "Add to decay points"));
    assert_eq!(h.state().builder().unwrap().doc.revision(), 0);
    assert!(!says(&h, "The edit was not made"));
}

// --- pictures -----------------------------------------------------------------------------------

/// Drags the edge of the form's panel until it is as narrow as it goes.
fn narrow(h: &mut Window) {
    h.set_size(egui::vec2(1440.0, 1200.0));
    settle(h);
    let edge = egui::pos2(1440.0 - 320.0, 700.0);
    h.event(egui::Event::PointerMoved(edge));
    h.step();
    h.drag_at(edge);
    h.step();
    let to = egui::pos2(1440.0 - 200.0, 700.0);
    h.event(egui::Event::PointerMoved(to));
    h.step();
    h.drop_at(to);
    settle(h);
}

/// The window in both themes and, light, with the form as narrow as it goes.
fn pictures(h: &mut Window, results: &mut SnapshotResults, name: &str) {
    snapshot(h, results, &format!("{name}_dark"));
    h.state_mut().set_light();
    snapshot(h, results, &format!("{name}_light"));
    narrow(h);
    snapshot(h, results, &format!("{name}_narrow"));
}

#[test]
fn a_mesh_and_a_start_in_space_in_pictures() {
    let mut results = SnapshotResults::new();
    let (_root, path) = a_channel();
    let mut h = show(&path, "Scene");
    pictures(&mut h, &mut results, "builder_mesh_source");
    let mut h = show(&path, "Scene");
    open_box(&mut h, "format");
    snapshot(&mut h, &mut results, "builder_mesh_formats_dark");
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "builder_mesh_formats_light");
    let (_root, path) = tissue(lobules(), |_| {});
    let mut h = show(&path, "Scene");
    snapshot(&mut h, &mut results, "builder_mesh_lobules");
    let mut unknown = meshed();
    unknown["mesh"] = json!({"format": "tetgen", "path": "tissue.node"});
    let (_root, path) = tissue(unknown, |_| {});
    let mut h = show(&path, "Scene");
    snapshot(&mut h, &mut results, "builder_mesh_unknown");
    choose(&mut h, "mesh format", "gmsh");
    snapshot(&mut h, &mut results, "builder_mesh_gmsh");
    let (_root, path) = started(|_| {});
    let mut h = show(&path, "Voxel");
    tab(&mut h, "Ellipsoid");
    snapshot(&mut h, &mut results, "builder_start_dark");
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "builder_start_light");
    compare(results);
}

/// The channel whose cells name one thing the model lacks, and a parameter.
fn named_cells(study: &mut Value) {
    study["cells"]["species"][1]["species"] = json!("glucose");
    study["cells"]["parameters"] = json!([{"id": "k_uptake", "value": 1}]);
}

#[test]
fn the_cells_in_pictures() {
    let mut results = SnapshotResults::new();
    let (_root, path) = changed_channel(named_cells);
    let mut h = show(&path, "Cells");
    pictures(&mut h, &mut results, "builder_cells");
    let mut h = show(&path, "Cells");
    open_box(&mut h, "id");
    snapshot(&mut h, &mut results, "builder_parameters_dark");
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "builder_parameters_light");
    std::fs::write(path.with_file_name("cell.xml"), "no model").unwrap();
    let mut h = show(&path, "Cells");
    snapshot(&mut h, &mut results, "builder_cells_no_model");
    compare(results);
}

#[test]
fn the_time_in_pictures() {
    let mut results = SnapshotResults::new();
    let (_root, path) = ending(5400.0);
    let mut h = show(&path, "Time");
    fill(&mut h, "600");
    pictures(&mut h, &mut results, "builder_time");
    let mut h = show(&path, "Time");
    fill(&mut h, "7");
    snapshot(&mut h, &mut results, "builder_time_pages");
    type_into(&mut h, "outputs every", "0.5");
    snapshot(&mut h, &mut results, "builder_time_too_many");
    let (_root, path) = ending(22.0);
    let mut h = show(&path, "Time");
    fill(&mut h, "5");
    snapshot(&mut h, &mut results, "builder_time_seconds");
    type_into(&mut h, "outputs every", "1e");
    h.get_by_role_and_label(Role::TextInput, "dt").focus();
    settle(&mut h);
    snapshot(&mut h, &mut results, "builder_time_no_step");
    let (_root, path) = changed_channel(|study| study["time"] = json!({"end": 10, "dt": 1}));
    let mut h = show(&path, "Time");
    type_into(&mut h, "outputs every", "5");
    settle(&mut h);
    snapshot(&mut h, &mut results, "builder_time_no_outputs");
    compare(results);
}

/// A field with a constant, a table whose two first values are equal, and both conditions.
fn every_state(study: &mut Value) {
    study["fields"][0]["decay"] =
        json!({"map": "zonation", "points": [[0, 0.1], [0.5, 0.25], [0.5, 0.75], [1, 0.8]]});
    study["fields"][0]["boundaries"] = json!([
        {"tag": "portal_wall", "dirichlet": 0.1},
        {"tag": "central_wall", "flux": -2},
    ]);
}

#[test]
fn a_boundary_and_a_coefficient_in_pictures() {
    let mut results = SnapshotResults::new();
    let (_root, path) = tissue(lobules(), every_state);
    let mut h = show(&path, "oxygen");
    pictures(&mut h, &mut results, "builder_boundary");
    let (_root, path) = tissue(lobules(), |study| {
        every_state(study);
        study["fields"][0]["charge"] = json!(1);
    });
    let mut h = show(&path, "oxygen");
    pictures(&mut h, &mut results, "builder_editors_read_only");
    compare(results);
}

#[test]
fn the_tags_and_the_ways_to_give_a_coefficient_in_pictures() {
    let mut results = SnapshotResults::new();
    let (_root, path) = tissue(lobules(), |_| {});
    let mut h = show(&path, "oxygen");
    open_box(&mut h, "boundaries 1 tag");
    snapshot(&mut h, &mut results, "builder_tags_dark");
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "builder_tags_light");
    let mut h = show(&path, "oxygen");
    narrow(&mut h);
    open_box(&mut h, "boundaries 1 tag");
    snapshot(&mut h, &mut results, "builder_tags_narrow");
    let mut h = show(&path, "oxygen");
    open_box(&mut h, HOW);
    snapshot(&mut h, &mut results, "builder_coefficient_box");
    let (_root, path) = tissue(meshed(), |_| {});
    let mut h = show(&path, "oxygen");
    h.get_by_role_and_label(Role::TextInput, "boundaries 1 tag")
        .focus();
    snapshot(&mut h, &mut results, "builder_tag_typed");
    compare(results);
}

#[test]
fn the_rarer_states_of_the_editors_in_pictures() {
    let mut results = SnapshotResults::new();
    // both conditions, and none
    let (_root, path) = tissue(lobules(), |study| {
        study["fields"][0]["boundaries"] = json!([
            {"tag": "portal_wall", "dirichlet": 0.1, "flux": 7},
            {"tag": "central_wall"},
        ]);
    });
    let mut h = show(&path, "oxygen");
    snapshot(&mut h, &mut results, "builder_conditions_dark");
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "builder_conditions_light");
    // no map to choose
    let (_root, path) = a_channel();
    let mut h = show(&path, "S");
    open_box(&mut h, "How diffusion is given");
    snapshot(&mut h, &mut results, "builder_no_map");
    // a table of several pages, its numbers longer than their boxes
    let rows = |n: usize| -> Vec<Value> {
        let row = |i| json!([f64::from(i) / 7.0, 0.000_616_999_999_123 * f64::from(i)]);
        (0..n as u32).map(row).collect()
    };
    let (_root, path) = table(json!(rows(250)));
    let mut h = show(&path, "oxygen");
    snapshot(&mut h, &mut results, "builder_pages_dark");
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "builder_pages_light");
    // names of any length, and of more than one line
    let mut scene = lobules();
    scene["mesh"]["centre"]["tag"] = json!("central ".repeat(2500));
    scene["mesh"]["outer_tag"] = json!("section\nedge\u{7}");
    let (_root, path) = tissue(scene, |_| {});
    let mut h = show(&path, "oxygen");
    open_box(&mut h, "boundaries 1 tag");
    snapshot(&mut h, &mut results, "builder_tags_long");
    compare(results);
}

/// A key typed into a field may bring a line above it (what is wrong, or a row more), which may not
/// take the focus: two keys, each drawn before the next, are both in every field of every form.
#[test]
fn every_field_of_the_forms_takes_every_key_that_is_typed() {
    let mut typed = std::collections::BTreeSet::new();
    let (_a, channel) = a_channel();
    let (_b, tissue) = tissue(lobules(), |_| {});
    let (_c, started) = started(|_| {});
    for path in [channel, tissue, started] {
        let h = opened(&path);
        let rows = h.query_all_by_role(Role::ListItem);
        let rows: Vec<String> = rows.filter_map(|n| n.accesskit_node().label()).collect();
        assert!(rows.len() > 5, "{rows:?}");
        for row in rows {
            let mut h = show(&path, &row);
            let fields = h.query_all_by_role(Role::TextInput);
            let fields = fields.filter(|n| !n.accesskit_node().is_read_only_or_disabled());
            let names: Vec<String> = fields.filter_map(|n| n.accesskit_node().label()).collect();
            for name in names {
                let is_one = h
                    .query_all_by_role_and_label(Role::TextInput, &name)
                    .count()
                    == 1;
                if !is_one || !typed.insert((row.clone(), name.clone())) {
                    continue;
                }
                type_into(&mut h, &name, "7");
                settle(&mut h);
                h.event(egui::Event::Text("5".into()));
                h.step();
                h.step();
                let there = h.query_by_role_and_label(Role::TextInput, &name);
                let there = there.unwrap_or_else(|| panic!("{row}: {name} is gone"));
                assert!(there.accesskit_node().is_focused(), "{row}: {name}");
                assert_eq!(field(&h, &name), "75", "{row}: {name}");
                // (as it was, for the next)
                while h.state().builder().unwrap().doc.can_undo().is_some() {
                    build::palette(&mut h, "Undo");
                    settle(&mut h);
                }
            }
        }
    }
    assert!(typed.len() > 60, "{} fields", typed.len());
}

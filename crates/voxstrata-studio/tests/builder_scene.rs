//! The scene of a study in the middle of Build mode: what is drawn of it before a run, and the way
//! from the picture to the form and back.

#[path = "common/build.rs"]
mod build;
mod common;

use build::*;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_render::LayerKind;
use voxstrata_studio::builder::scene_view::SceneSeen;
use voxstrata_studio::{Dataset, StudioApp};

const LAST_VALID: &str = "The scene has errors: this is its last valid state";

const LOBULES: &str =
    include_str!("../../voxstrata-doc/tests/studies/contracts/scene-lobules.json");

fn seen(h: &Window) -> &SceneSeen {
    h.state().scene_seen().expect("the scene is drawn")
}

/// Where the point `um` of the scene is on the screen.
fn on_screen(h: &Window, um: [f64; 3]) -> Pos2 {
    let at = seen(h).eye.project(um.map(|v| v as f32).into());
    at.expect("it is in front of the camera")
}

fn button_at(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn click_at(h: &mut Window, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.step();
    h.event(button_at(pos, true));
    h.step();
    h.event(button_at(pos, false));
    h.step();
    settle(h);
}

/// Presses at `from` and moves to `to`, the button held.
fn drag_to(h: &mut Window, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.step();
    h.event(button_at(from, true));
    h.step();
    for i in 1..=8 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 8.0)));
        h.step();
    }
}

fn let_go(h: &mut Window, at: Pos2) {
    h.event(button_at(at, false));
    h.step();
    settle(h);
}

fn selected(h: &Window) -> String {
    let builder = h.state().builder().expect("a study is open");
    let At { part, pointer } = &builder.selected;
    format!("{part}{pointer}")
}

fn picked(h: &Window) -> Option<String> {
    let builder = h.state().builder().expect("a study is open");
    builder.picked().map(|at| at.pointer.clone())
}

fn set_scene(pointer: &str, value: Value) -> Command {
    Command {
        label: "scene".into(),
        edits: vec![Edit::Set {
            at: At::new(Part::Scene, pointer),
            value,
        }],
        merge: None,
    }
}

/// The channel with one ellipsoid in which the exclusive cells start.
fn exclusive() -> (tempfile::TempDir, std::path::PathBuf) {
    changed_channel(|study| {
        study["voxel"]["exclusive"] = json!({
            "version": "exclusive/1", "seed": 1, "step_s": 1, "tumor_fraction": 0.5,
            "resistant_fraction": 0.5, "center_um": [400, 50, 50],
            "semiaxes_um": [160, 40, 30], "rotation_deg": [0, 0, 0], "coupling": "dynamic",
        });
    })
}

/// A study of one field in one lobule.
fn a_lobule(dimension: u8) -> (tempfile::TempDir, std::path::PathBuf) {
    let (root, path) = changed_channel(|study| {
        for key in ["voxel", "cells", "perfusion"] {
            study.as_object_mut().unwrap().remove(key);
        }
        study["fields"] = json!([{
            "id": "S", "diffusion": 100, "decay": 0, "source": 0, "porosity": 0.2, "initial": 0,
            "boundaries": [{"tag": "portal_wall", "dirichlet": 1}]
        }]);
    });
    let mut scene: Value = serde_json::from_str(LOBULES).unwrap();
    scene["dimension"] = json!(dimension);
    scene["mesh"]["rings"] = json!(0);
    std::fs::write(path.with_file_name("scene.json"), scene.to_string()).unwrap();
    (root, path)
}

/// Turns the box by about half a turn, so that its other sides are seen.
fn turn_round(h: &mut Window) {
    let rect = seen(h).rect;
    let from = pos2(rect.left() + 20.0, rect.bottom() - 60.0);
    // (3 radians are a drag as long as the view is high)
    let to = pos2(from.x + rect.height().min(rect.width() - 40.0), from.y);
    drag_to(h, from, to);
    for _ in 0..10 {
        h.step();
    }
    let_go(h, to);
}

// --- from the view to the form ------------------------------------------------------------------

#[test]
fn a_click_on_a_face_selects_its_boundary() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let before = value(&h, "");
    // x_max is seen at first; no field has a boundary there, and the perfusion has
    select(&mut h, "S");
    let at = on_screen(&h, [800.0, 50.0, 50.0]);
    click_at(&mut h, at);
    assert_eq!(picked(&h).as_deref(), Some("/perfusion/boundaries/1"));
    assert_eq!(selected(&h), "study/perfusion");
    // x_min, once it is turned to the front: the drag that turns it selects nothing
    select(&mut h, "S");
    turn_round(&mut h);
    assert_eq!(
        (picked(&h), selected(&h).as_str()),
        (None, "study/fields/0")
    );
    let at = on_screen(&h, [0.0, 50.0, 50.0]);
    click_at(&mut h, at);
    assert_eq!(picked(&h).as_deref(), Some("/fields/0/boundaries/0"));
    assert_eq!(selected(&h), "study/fields/0");
    // with another section selected it is the perfusion's
    select(&mut h, "Time");
    click_at(&mut h, at);
    assert_eq!(picked(&h).as_deref(), Some("/perfusion/boundaries/0"));
    assert_eq!(value(&h, ""), before);
}

#[test]
fn a_click_on_a_face_without_a_boundary_offers_one() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    select(&mut h, "P");
    let at = on_screen(&h, [400.0, 50.0, 100.0]);
    click_at(&mut h, at);
    assert_says(&h, "Field P has no boundary at z_max.");
    assert_eq!(picked(&h), None);
    // Escape and a click beside the box take the offer back
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(!button(&h, "Add a boundary"));
    click_at(&mut h, at);
    click(&mut h, "Add a boundary");
    settle(&mut h);
    assert_eq!(value(&h, "/fields/1/boundaries/1"), json!({"tag": "z_max"}));
    assert_eq!(picked(&h).as_deref(), Some("/fields/1/boundaries/1"));
    assert!(!button(&h, "Add a boundary"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert!(!unsaved(&h) && value(&h, "/fields/1/boundaries/1").is_null());
}

#[test]
fn a_click_on_the_wall_of_a_vein_selects_its_boundary() {
    let (_root, path) = a_lobule(2);
    let mut h = opened(&path);
    select(&mut h, "S");
    // the first point of the portal vein at the corner that jitter 0.1 and seed 7 put there
    let points = {
        let of = h.state().builder().unwrap().drawn_shape().unwrap();
        let voxstrata_doc::builder::shape::Shape::Lobules(shape) = of else {
            panic!("{of:?}");
        };
        let chain = shape.chains.iter().find(|(tag, _)| tag == "portal_wall");
        chain.unwrap().1.clone()
    };
    let middle = points[points.len() / 2];
    let at = on_screen(&h, [middle[0], middle[1], 0.0]);
    click_at(&mut h, at);
    assert_eq!(picked(&h).as_deref(), Some("/fields/0/boundaries/0"));
    assert_eq!(seen(&h).marked.as_deref(), Some("portal_wall"));
}

// --- from the form to the view ------------------------------------------------------------------

#[test]
fn the_selected_boundary_is_marked_in_the_view() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let heaviest = |h: &Window| {
        let widths = seen(h).layers.iter().filter_map(|l| match &l.kind {
            LayerKind::Lines(lines) => Some(lines.width_px),
            _ => None,
        });
        widths.fold(0.0, f32::max)
    };
    select(&mut h, "Perfusion");
    assert_eq!(seen(&h).marked, None);
    let plain = heaviest(&h);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/perfusion/boundaries/1/pressure"));
    settle(&mut h);
    assert_eq!(seen(&h).marked.as_deref(), Some("x_max"));
    // (not by its colour alone: its name stands there, and its lines are heavier)
    assert_says(&h, "x_max");
    assert!(heaviest(&h) > 1.5 * plain);
    // another section has none
    select(&mut h, "Time");
    assert_eq!(seen(&h).marked, None);
}

/// The straight lines drawn, on the screen.
fn lines_seen(h: &Window) -> Vec<[Pos2; 2]> {
    let seen = seen(h);
    let lines = seen.layers.iter().filter_map(|l| match &l.kind {
        LayerKind::Lines(lines) => Some(lines.segments.iter()),
        _ => None,
    });
    let ends =
        |s: &voxstrata_render::Segment| Some([seen.eye.project(s.a)?, seen.eye.project(s.b)?]);
    lines.flatten().filter_map(ends).collect()
}

/// The name of the part selected stands beside what is drawn, not on it.
#[test]
fn the_name_of_the_selected_part_covers_none_of_the_lines() {
    let assert_beside = |h: &Window| {
        let label = seen(h).label.expect("its name is drawn");
        assert!(seen(h).rect.contains_rect(label));
        for [a, b] in lines_seen(h) {
            let on = (0..=100).any(|i| label.contains(a + (b - a) * (i as f32 / 100.0)));
            assert!(!on, "{label:?} is on the line from {a:?} to {b:?}");
        }
    };
    let (_root, path) = exclusive();
    let mut h = opened(&path);
    for part in [
        "/perfusion/boundaries/0/pressure",
        "/perfusion/boundaries/1/pressure",
        "/voxel/exclusive/seed",
    ] {
        h.state_mut().show_in_study(At::new(Part::Study, part));
        settle(&mut h);
        assert_beside(&h);
    }
    // nor the middle of the side that it names
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/perfusion/boundaries/1/pressure"));
    settle(&mut h);
    let label = seen(&h).label.unwrap();
    assert!(!label.contains(on_screen(&h, [800.0, 50.0, 50.0])));
    drop(h);
    let (_root, path) = a_lobule(2);
    let mut h = opened(&path);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/fields/0/boundaries/0/dirichlet"));
    settle(&mut h);
    assert_beside(&h);
}

/// What the key says of a tag is the colour it is drawn in, selected or not.
#[test]
fn the_key_has_the_colours_of_the_drawing() {
    let (_root, path) = a_lobule(2);
    let mut h = opened(&path);
    // the colour each line is of: the last that is drawn over it
    let drawn = |h: &Window| -> Vec<[f32; 4]> {
        let layers = &seen(h).layers;
        let of = |l: &voxstrata_render::Layer| match &l.kind {
            LayerKind::Lines(lines) => lines.clone(),
            other => panic!("{other:?}"),
        };
        let lines: Vec<_> = layers.iter().map(of).collect();
        let over = |i: usize| {
            lines[i + 1..]
                .iter()
                .any(|l| std::sync::Arc::ptr_eq(&l.segments, &lines[i].segments))
        };
        let seen = (0..lines.len()).filter(|i| !over(*i));
        let colour = |i: usize| match lines[i].colour {
            voxstrata_render::LineColour::Fixed(colour) => colour,
            other => panic!("{other:?}"),
        };
        seen.map(colour).collect()
    };
    let assert_agree = |h: &Window| {
        let drawn = drawn(h);
        assert_eq!(seen(h).key.len(), 3);
        for (tag, colour) in &seen(h).key {
            let colour = egui::Rgba::from(*colour).to_array();
            assert!(drawn.contains(&colour), "{tag}: {colour:?} of {drawn:?}");
        }
    };
    assert_agree(&h);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/fields/0/boundaries/0/dirichlet"));
    settle(&mut h);
    assert_eq!(seen(&h).marked.as_deref(), Some("portal_wall"));
    assert_agree(&h);
}

// --- a scene with errors ------------------------------------------------------------------------

#[test]
fn an_invalid_scene_keeps_its_last_drawing_and_says_so() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let before = seen(&h).layers.clone();
    assert!(!says(&h, LAST_VALID));
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(33)));
    settle(&mut h);
    h.get_by_label(LAST_VALID);
    let dimmed = seen(&h).layers.clone();
    assert!(seen(&h).stale && dimmed.len() == before.len());
    for (layer, was) in dimmed.iter().zip(&before) {
        let (LayerKind::Lines(layer), LayerKind::Lines(was)) = (&layer.kind, &was.kind) else {
            panic!("{layer:?}");
        };
        assert_eq!(layer.segments, was.segments);
        assert!(layer.opacity < 0.6 * was.opacity);
    }
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(50)));
    settle(&mut h);
    assert!(!says(&h, LAST_VALID) && !seen(&h).stale);
    assert_says(&h, "16 \u{d7} 2 \u{d7} 2 voxels");
}

#[test]
fn a_scene_that_was_never_valid_says_what_to_do() {
    let (_root, path) = a_channel();
    let scene = path.with_file_name("scene.json");
    let text = std::fs::read_to_string(&scene).unwrap();
    std::fs::write(
        &scene,
        text.replace("\"voxel_um\": 100", "\"voxel_um\": 33"),
    )
    .unwrap();
    let mut h = opened(&path);
    assert!(h.state().scene_seen().is_none());
    assert_says(&h, "The scene has errors");
    assert!(!says(&h, LAST_VALID));
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(100)));
    settle(&mut h);
    assert!(h.state().scene_seen().is_some());
}

#[test]
fn lobules_in_3d_ask_for_their_mesh() {
    let (_root, path) = a_lobule(3);
    let h = opened(&path);
    assert!(h.state().scene_seen().is_none());
    assert_says(&h, "Build the mesh");
}

// --- the voxels ---------------------------------------------------------------------------------

#[test]
fn the_voxels_are_drawn_while_they_are_four_pixels_wide() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    assert!(seen(&h).grid);
    let lines = |h: &Window| seen(h).layers.len();
    let with = lines(&h);
    // 1 um is less than 4 pixels of a view that shows 800 of them
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(1)));
    settle(&mut h);
    assert!(!seen(&h).grid && lines(&h) < with);
    let rect = seen(&h).rect;
    h.event(Event::PointerMoved(rect.center()));
    h.step();
    for _ in 0..16 {
        h.key_press(Key::Plus);
        h.step();
    }
    settle(&mut h);
    assert!(seen(&h).grid);
    let kept = seen(&h).layers[0].clone();
    h.key_press(Key::Plus);
    settle(&mut h);
    // (the camera went on, and what is drawn is what was made once)
    let (LayerKind::Lines(a), LayerKind::Lines(b)) = (&kept.kind, &seen(&h).layers[0].kind) else {
        panic!("{kept:?}");
    };
    assert!(std::sync::Arc::ptr_eq(&a.segments, &b.segments));
}

/// A box may have more voxels than a picture could hold lines: those near are drawn once they are
/// wide enough, and where numbers do not tell two voxels apart the view says that none are.
#[test]
fn the_voxels_of_a_long_box_are_drawn_close_up() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let says_none = |h: &Window| says(h, "too small beside it to be drawn");
    let to = |h: &mut Window, long: f64| {
        let mut change = set_scene("/mesh/bounds_um", json!([[0, 0, 0], [long, 2, 2]]));
        change
            .edits
            .extend(set_scene("/mesh/voxel_um", json!(1)).edits);
        h.state_mut().edit_study(change);
        settle(h);
        let middle = seen(h).rect.center();
        h.event(Event::PointerMoved(middle));
        h.step();
        for _ in 0..90 {
            h.key_press(Key::Plus);
            h.step();
        }
        settle(h);
    };
    to(&mut h, 60_000.0);
    assert!(seen(&h).grid && !says_none(&h));
    h.key_press(Key::Home);
    settle(&mut h);
    to(&mut h, 5_000_000.0);
    assert!(!seen(&h).grid && says_none(&h));
}

// --- handles ------------------------------------------------------------------------------------

/// The exclusive ellipsoid selected, and where the handle at the end of its first axis is.
fn first_handle(h: &mut Window) -> Pos2 {
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/voxel/exclusive/seed"));
    settle(h);
    assert_eq!(picked(h).as_deref(), Some("/voxel/exclusive"));
    let end = on_screen(h, [560.0, 50.0, 50.0]);
    let handles = &seen(h).handles;
    let near = handles.iter().find(|(_, at)| at.distance(end) < 1.0);
    near.unwrap_or_else(|| panic!("{end:?} {handles:?}")).1
}

#[test]
fn a_dragged_ellipsoid_is_one_step_of_undo() {
    let (_root, path) = exclusive();
    let mut h = opened(&path);
    let from = first_handle(&mut h);
    let to = on_screen(&h, [640.0, 50.0, 50.0]);
    drag_to(&mut h, from, to);
    // seen while it is dragged, and not written yet
    let axes = "/voxel/exclusive/semiaxes_um";
    assert_eq!(value(&h, axes), json!([160, 40, 30]));
    let end = on_screen(&h, [640.0, 50.0, 50.0]);
    let there = |h: &Window| seen(h).handles.iter().any(|(_, at)| at.distance(end) < 2.0);
    assert!(there(&h), "{end:?} {:?}", seen(&h).handles);
    let_go(&mut h, to);
    let written = value(&h, axes);
    let length = written[0].as_f64().unwrap();
    assert!((length - 240.0).abs() < 2.0, "{written}");
    assert_eq!(json!([written[0], 40, 30]), written);
    assert_eq!(
        length,
        (length * 10.0).round() / 10.0,
        "no more digits than are seen"
    );
    assert!(there(&h));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert_eq!(value(&h, axes), json!([160, 40, 30]));
    assert!(!unsaved(&h), "it was one step");
}

#[test]
fn escape_gives_a_drag_up_and_no_axis_is_below_nothing() {
    let (_root, path) = exclusive();
    let mut h = opened(&path);
    let axes = "/voxel/exclusive/semiaxes_um";
    let from = first_handle(&mut h);
    let to = on_screen(&h, [640.0, 50.0, 50.0]);
    drag_to(&mut h, from, to);
    h.key_press(Key::Escape);
    h.step();
    let_go(&mut h, to);
    assert_eq!(value(&h, axes), json!([160, 40, 30]));
    assert!(!unsaved(&h));
    // past the middle and out at the other side
    let from = first_handle(&mut h);
    let to = on_screen(&h, [100.0, 50.0, 50.0]);
    drag_to(&mut h, from, to);
    let_go(&mut h, to);
    let length = value(&h, axes)[0].as_f64().unwrap();
    assert!(length > 0.0 && length < 5.0, "{length}");
}

/// What a drag that was given up leaves: the study as it was, without a step of undo.
fn assert_untouched(h: &Window, revision: u64) {
    assert_eq!(
        value(h, "/voxel/exclusive/semiaxes_um"),
        json!([160, 40, 30])
    );
    let doc = &h.state().builder().unwrap().doc;
    assert_eq!((doc.revision(), doc.can_undo()), (revision, None));
}

fn revision(h: &Window) -> u64 {
    h.state().builder().unwrap().doc.revision()
}

#[test]
fn a_drag_ends_where_its_view_goes_away() {
    let (_root, path) = exclusive();
    let mut h = opened(&path);
    let from = first_handle(&mut h);
    let to = on_screen(&h, [640.0, 50.0, 50.0]);
    let before = revision(&h);
    // let go while another mode is shown, or not at all
    for lets_go in [true, false] {
        drag_to(&mut h, from, to);
        h.get_by_role_and_label(Role::Tab, "View").click_accesskit();
        h.step();
        h.step();
        assert!(h.state().scene_seen().is_none());
        if lets_go {
            h.event(button_at(to, false));
            h.step();
        }
        let elsewhere = to + vec2(-160.0, 90.0);
        h.event(Event::PointerMoved(elsewhere));
        h.step();
        h.get_by_role_and_label(Role::Tab, "Build")
            .click_accesskit();
        h.step();
        h.step();
        assert_untouched(&h, before);
        let end = seen(&h)
            .handles
            .iter()
            .any(|(_, at)| at.distance(from) < 1.0);
        assert!(end, "it is drawn as it is: {:?}", seen(&h).handles);
        let_go(&mut h, elsewhere);
        assert_untouched(&h, before);
    }
}

#[test]
fn a_drag_ends_where_a_result_takes_its_view() {
    let (_root, path) = exclusive();
    let mut h = opened(&path);
    let from = first_handle(&mut h);
    let to = on_screen(&h, [640.0, 50.0, 50.0]);
    let before = revision(&h);
    drag_to(&mut h, from, to);
    h.state_mut().open_store(Dataset::synthetic(32, 1, 2), None);
    h.step();
    h.step();
    h.event(button_at(to, false));
    h.step();
    settle(&mut h);
    assert_untouched(&h, before);
}

#[test]
fn a_drag_ends_where_another_part_is_selected_or_the_study_changes() {
    let (_root, path) = exclusive();
    let mut h = opened(&path);
    let before = revision(&h);
    let from = first_handle(&mut h);
    let to = on_screen(&h, [640.0, 50.0, 50.0]);
    drag_to(&mut h, from, to);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/perfusion/boundaries/1/pressure"));
    h.step();
    h.step();
    let_go(&mut h, to);
    assert_untouched(&h, before);
    // another number of the study
    let from = first_handle(&mut h);
    drag_to(&mut h, from, to);
    h.state_mut().edit_study(Command {
        label: "end".into(),
        edits: vec![Edit::Set {
            at: At::new(Part::Study, "/time/end"),
            value: json!(10),
        }],
        merge: None,
    });
    h.step();
    let_go(&mut h, to);
    assert_eq!(
        value(&h, "/voxel/exclusive/semiaxes_um"),
        json!([160, 40, 30])
    );
}

#[test]
fn a_handle_that_is_held_in_its_place_writes_nothing() {
    let (_root, path) = exclusive();
    let mut study = json_of(&path);
    study["voxel"]["exclusive"]["semiaxes_um"] = json!([160.123, 40, 30]);
    std::fs::write(&path, study.to_string()).unwrap();
    let mut h = opened(&path);
    let from = first_handle(&mut h);
    let before = revision(&h);
    let assert_as_it_was = |h: &Window| {
        let axes = value(h, "/voxel/exclusive/semiaxes_um");
        assert_eq!(axes, json!([160.123, 40, 30]));
        let doc = &h.state().builder().unwrap().doc;
        assert_eq!((doc.revision(), doc.can_undo()), (before, None));
        assert!(!unsaved(h));
    };
    // (egui takes a long press for a drag)
    drag_to(&mut h, from, from);
    for _ in 0..120 {
        h.step();
    }
    let_go(&mut h, from);
    assert_as_it_was(&h);
    // there and back again
    let to = on_screen(&h, [640.0, 50.0, 50.0]);
    drag_to(&mut h, from, to);
    h.event(Event::PointerMoved(from));
    h.step();
    let_go(&mut h, from);
    assert_as_it_was(&h);
}

#[test]
fn a_mark_has_no_handles_while_a_boundary_is_offered() {
    let (_root, path) = exclusive();
    let mut h = opened(&path);
    let from = first_handle(&mut h);
    let to = on_screen(&h, [640.0, 50.0, 50.0]);
    let before = revision(&h);
    let face = on_screen(&h, [40.0, 30.0, 100.0]);
    click_at(&mut h, face);
    assert!(button(&h, "Add a boundary"));
    assert_eq!(seen(&h).handles, []);
    drag_to(&mut h, from, to);
    let_go(&mut h, to);
    assert_untouched(&h, before);
}

#[test]
fn a_region_is_dragged_by_its_sides() {
    let (_root, path) = changed_channel(|study| {
        study["voxel"]["regions"] =
            json!([{"id": "core", "min_um": [200, 0, 0], "max_um": [400, 100, 100]}]);
    });
    let mut h = opened(&path);
    // a click on its outline selects it: the edge that is nowhere on one of the box
    let edge = on_screen(&h, [400.0, 50.0, 100.0]);
    click_at(&mut h, edge);
    assert_eq!(picked(&h).as_deref(), Some("/voxel/regions/0"));
    let from = on_screen(&h, [400.0, 50.0, 50.0]);
    let to = on_screen(&h, [600.0, 50.0, 50.0]);
    drag_to(&mut h, from, to);
    let_go(&mut h, to);
    let max = value(&h, "/voxel/regions/0/max_um");
    assert!((max[0].as_f64().unwrap() - 600.0).abs() < 2.0, "{max}");
    assert_eq!(value(&h, "/voxel/regions/0/min_um"), json!([200, 0, 0]));
}

#[test]
fn a_study_that_is_read_only_has_no_handles_and_is_offered_nothing() {
    let (_root, path) = exclusive();
    let mut study = json_of(&path);
    study["time"]["speed"] = json!(2);
    std::fs::write(&path, study.to_string()).unwrap();
    let mut h = opened(&path);
    assert!(h.state().builder().unwrap().doc.read_only());
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/voxel/exclusive/seed"));
    settle(&mut h);
    assert_eq!(picked(&h).as_deref(), Some("/voxel/exclusive"));
    assert_eq!(seen(&h).handles, []);
    let at = on_screen(&h, [800.0, 50.0, 50.0]);
    click_at(&mut h, at);
    assert_eq!(picked(&h).as_deref(), Some("/perfusion/boundaries/1"));
    select(&mut h, "S");
    let at = on_screen(&h, [100.0, 50.0, 100.0]);
    click_at(&mut h, at);
    assert_says(&h, "has no boundary at z_max");
    assert!(!button(&h, "Add a boundary"));
}

// --- over a result ------------------------------------------------------------------------------

/// The study `path` over a result of a box of 32 um in 3D, which the study's scene is as well.
fn over_a_result(path: &std::path::Path, size: [f32; 2]) -> Window {
    let mut h = harness(size, |cc| {
        StudioApp::new(cc, Dataset::synthetic(32, 1, 2)).expect("the window")
    });
    settle(&mut h);
    h.state_mut().open_study(path.to_owned());
    settle(&mut h);
    h.state_mut().set_all_3d();
    let mut bounds = set_scene("/mesh/bounds_um", json!([[0, 0, 0], [32, 32, 32]]));
    bounds
        .edits
        .extend(set_scene("/mesh/voxel_um", json!(1)).edits);
    h.state_mut().edit_study(bounds);
    let name = "Show the scene over the result";
    h.get_by_role_and_label(Role::Switch, name).click();
    settle(&mut h);
    h
}

/// The same with a region and, selected, an ellipsoid within the faces of the result.
fn marks_over_a_result(size: [f32; 2]) -> Window {
    let (_root, path) = exclusive();
    let mut study = json_of(&path);
    study["voxel"]["exclusive"]["center_um"] = json!([16, 16, 12]);
    study["voxel"]["exclusive"]["semiaxes_um"] = json!([12, 8, 4]);
    study["voxel"]["regions"] =
        json!([{"id": "core", "min_um": [20, 2, 2], "max_um": [30, 12, 10]}]);
    std::fs::write(&path, study.to_string()).unwrap();
    let mut h = over_a_result(&path, size);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/voxel/exclusive/seed"));
    settle(&mut h);
    h
}

#[test]
fn over_a_result_the_scene_has_a_switch_which_is_off_at_first() {
    let (_root, path) = a_channel();
    let mut h = harness([1440.0, 900.0], |cc| {
        StudioApp::new(cc, Dataset::synthetic(32, 1, 2)).expect("the window")
    });
    settle(&mut h);
    h.state_mut().keep_drawn();
    settle(&mut h);
    let layers = |h: &Window| h.state().layers_drawn(0).len();
    let alone = layers(&h);
    h.state_mut().open_study(path);
    settle(&mut h);
    assert_eq!(layers(&h), alone);
    let name = "Show the scene over the result";
    h.get_by_role_and_label(Role::Switch, name).click();
    settle(&mut h);
    assert!(layers(&h) > alone);
    // it is of Build mode
    h.get_by_role_and_label(Role::Tab, "View").click();
    settle(&mut h);
    assert_eq!(layers(&h), alone);
    h.get_by_role_and_label(Role::Tab, "Build").click();
    settle(&mut h);
    assert!(layers(&h) > alone);
}

/// The faces of a result are opaque: what the study names within them is drawn over them.
#[test]
fn over_a_result_the_scene_is_on_top_of_it() {
    let mut h = marks_over_a_result([1440.0, 900.0]);
    h.state_mut().keep_drawn();
    settle(&mut h);
    let layers = h.state().layers_drawn(0);
    let scene = layers.iter().filter(|l| l.id >= (1 << 40) + 80);
    let on_top: Vec<bool> = scene
        .map(|l| matches!(&l.kind, LayerKind::Lines(lines) if lines.on_top))
        .collect();
    // the box, the marks and the one selected
    assert_eq!(on_top, [true; 3]);
}

// --- pictures -----------------------------------------------------------------------------------

/// The window in both themes as `scene_<name>`.
fn pictures(h: &mut Window, results: &mut SnapshotResults, name: &str) {
    snapshot(h, results, &format!("scene_{name}_dark"));
    h.state_mut().set_light();
    // (the theme's style blinks the cursor again, which the harness had stopped)
    h.step();
    h.ctx
        .all_styles_mut(|s| s.visuals.text_cursor.blink = false);
    snapshot(h, results, &format!("scene_{name}_light"));
}

/// A tag may hold what breaks a line: the view writes it as the lists of the form do.
#[test]
fn a_tag_with_a_line_break_stays_on_one_line() {
    let (_root, path) = a_lobule(2);
    let scene = path.with_file_name("scene.json");
    let text = std::fs::read_to_string(&scene).unwrap();
    let text = text.replace("portal_wall", "portal\\nwall");
    std::fs::write(&scene, text).unwrap();
    let study = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, study.replace("portal_wall", "portal\\nwall")).unwrap();
    let mut h = opened(&path);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/fields/0/boundaries/0/dirichlet"));
    settle(&mut h);
    assert_eq!(seen(&h).marked.as_deref(), Some("portal\nwall"));
    let written = h.query_all_by_label("portal\\nwall").count();
    assert!(written >= 2, "in the key and at the wall: {written}");
    assert_eq!(h.query_all_by_label("portal\nwall").count(), 0);
}

#[test]
fn the_scenes_in_pictures() {
    let size = [1100.0, 700.0];
    let mut results = SnapshotResults::new();
    let (_root, path) = a_channel();
    let mut h = opened_sized(&path, size);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/perfusion/boundaries/1/pressure"));
    settle(&mut h);
    pictures(&mut h, &mut results, "channel");
    drop(h);

    // (a window goes from dark to light only)
    let mut h = opened_sized(&path, size);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/perfusion/boundaries/1/pressure"));
    settle(&mut h);
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(33)));
    settle(&mut h);
    pictures(&mut h, &mut results, "invalid");
    drop(h);

    let (_root, path) = a_lobule(2);
    let mut h = opened_sized(&path, size);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/fields/0/boundaries/0/dirichlet"));
    settle(&mut h);
    pictures(&mut h, &mut results, "lobule");
    drop(h);

    let (_root, path) = exclusive();
    let mut h = opened_sized(&path, size);
    first_handle(&mut h);
    pictures(&mut h, &mut results, "exclusive");
    // on a phone, and what is offered at a face
    h.set_size(vec2(390.0, 760.0));
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "Views").click();
    settle(&mut h);
    snapshot(&mut h, &mut results, "scene_phone");
    drop(h);

    let (_root, path) = a_channel();
    let mut h = opened_sized(&path, size);
    select(&mut h, "P");
    let at = on_screen(&h, [400.0, 50.0, 100.0]);
    click_at(&mut h, at);
    pictures(&mut h, &mut results, "offer");
    drop(h);

    // over a result
    let mut h = over_a_result(&path, size);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/perfusion/boundaries/1/pressure"));
    settle(&mut h);
    pictures(&mut h, &mut results, "over_result");
    drop(h);
    let mut h = marks_over_a_result(size);
    pictures(&mut h, &mut results, "marks_over_result");
    compare(results);
}

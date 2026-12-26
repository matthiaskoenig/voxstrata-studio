//! The scene of a study in the middle of Build mode: what is drawn of it before a run, and the way
//! from the picture to the form and back.

#[path = "common/build.rs"]
mod build;
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use build::*;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_doc::builder::check::Level;
use voxstrata_doc::builder::facts::Facts;
use voxstrata_doc::builder::{SideFile, StudyDoc};
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_io::testing::MapBuilder;
use voxstrata_io::zarr3::{ByteRange, FsStore, Store};
use voxstrata_render::{Colormap, LayerKind};
use voxstrata_studio::builder::files::{Disk, Files, SaveError};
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

/// As long as something of the part selected is in the view its name is, also where the middle of
/// it is not any more.
#[test]
fn the_name_of_the_selected_part_stays_while_some_of_it_is_seen() {
    let follow = |h: &mut Window,
                  (zoom, held): (usize, Modifiers),
                  points: &[[f64; 3]],
                  anchor: [f64; 3]| {
        let within = |h: &Window, um: &[f64; 3]| {
            let at = seen(h).eye.project(um.map(|v| v as f32).into());
            at.is_some_and(|at| seen(h).rect.shrink(2.0).contains(at))
        };
        let mut without_its_middle = 0;
        // (a click beside all of it gives the view the keys)
        let beside = seen(h).rect.left_center() + vec2(8.0, 0.0);
        click_at(h, beside);
        for _ in 0..zoom {
            h.key_press(Key::Plus);
            settle(h);
        }
        for _ in 0..40 {
            h.key_press_modifiers(held, Key::ArrowDown);
            settle(h);
            if !points.iter().any(|um| within(h, um)) {
                continue;
            }
            let label = seen(h).label.expect("some of it is seen");
            assert!(seen(h).rect.contains_rect(label));
            without_its_middle += usize::from(!within(h, &anchor));
        }
        assert!(without_its_middle > 0, "it leaves the view at once");
    };
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/perfusion/boundaries/1/pressure"));
    settle(&mut h);
    let side = (0..=20)
        .flat_map(|i| (0..=20).map(move |k| [800.0, 5.0 * f64::from(i), 5.0 * f64::from(k)]));
    follow(
        &mut h,
        (0, Modifiers::SHIFT),
        &side.collect::<Vec<_>>(),
        [800.0, 50.0, 50.0],
    );
    drop(h);
    // the wall of the vein in the middle
    let (_root, path) = a_lobule(2);
    let mut study = json_of(&path);
    study["fields"][0]["boundaries"][0]["tag"] = json!("central_wall");
    std::fs::write(&path, study.to_string()).unwrap();
    let mut h = opened(&path);
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/fields/0/boundaries/0/dirichlet"));
    settle(&mut h);
    let voxstrata_doc::builder::shape::Shape::Lobules(shape) =
        h.state().builder().unwrap().drawn_shape().unwrap().clone()
    else {
        panic!("lobules");
    };
    let wall = shape.chains.iter().find(|(tag, _)| tag == "central_wall");
    let wall: Vec<_> = wall.unwrap().1.iter().map(|p| [p[0], p[1], 0.0]).collect();
    let top = wall.iter().copied().min_by(|a, b| a[1].total_cmp(&b[1]));
    follow(&mut h, (5, Modifiers::NONE), &wall, top.unwrap());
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

/// The voxels of a box of 800 are drawn, but not where it is so far away that the numbers of a
/// picture do not tell them apart: then that is what is said.
#[test]
fn the_voxels_of_a_box_far_away_are_not_drawn_for_its_distance() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let too_far = "The box is too far from the origin for its voxels to be drawn";
    for (from, far) in [(0.0, false), (600_000.0, true)] {
        let mut change = set_scene(
            "/mesh/bounds_um",
            json!([[from, 0, 0], [from + 800.0, 100, 100]]),
        );
        change
            .edits
            .extend(set_scene("/mesh/voxel_um", json!(1)).edits);
        h.state_mut().edit_study(change);
        settle(&mut h);
        assert_eq!(says(&h, too_far), far, "from {from}");
        assert!(!says(&h, "too small beside it"), "from {from}");
    }
}

// --- the box of voxels around vessels -----------------------------------------------------------

/// A study of a tissue block of voxels around vessels that are not grown yet.
fn trees() -> (tempfile::TempDir, std::path::PathBuf) {
    let (root, path) = changed_channel(|study| {
        for key in ["voxel", "cells"] {
            study.as_object_mut().unwrap().remove(key);
        }
        study["fields"] = json!([{
            "id": "S", "diffusion": 100, "decay": 0, "source": 0, "porosity": 0.2, "initial": 0,
            "boundaries": [{"tag": "P_root", "dirichlet": 1}]
        }]);
        study["perfusion"]["boundaries"] = json!([{"tag": "V_root", "pressure": 0}]);
    });
    let scene = json!({
        "version": "scene/1", "dimension": 3, "units": {"length": "um"},
        "mesh": {
            "format": "voxels", "path": "set", "voxel_um": 100,
            "bounds_um": [[0, 0, 0], [800, 800, 800]],
            "terminals": "trees", "terminal_ball_um": 200
        }
    });
    std::fs::create_dir_all(path.with_file_name("set")).unwrap();
    std::fs::write(path.with_file_name("scene.json"), scene.to_string()).unwrap();
    (root, path)
}

const TREES_COME: &str = "The vessel trees are drawn after the first run";

#[test]
fn a_voxel_scene_draws_its_box_and_says_when_its_trees_come() {
    let (_root, path) = trees();
    let mut h = opened(&path);
    assert!(seen(&h).grid);
    h.get_by_label(TREES_COME);
    assert_says(&h, "8 \u{d7} 8 \u{d7} 8 voxels of 100 \u{b5}m");
    // no boundary is of a side of the box: a click there selects and offers nothing
    let before = (selected(&h), picked(&h));
    let at = on_screen(&h, [400.0, 400.0, 800.0]);
    click_at(&mut h, at);
    assert_eq!((selected(&h), picked(&h)), before);
    assert!(!says(&h, "has no boundary at") && !button(&h, "Add a boundary"));
    // nor is one marked in it
    h.state_mut()
        .show_in_study(At::new(Part::Study, "/fields/0/boundaries/0/dirichlet"));
    settle(&mut h);
    assert_eq!(seen(&h).marked, None);
    // with an error in the scene both are said
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(33)));
    settle(&mut h);
    h.get_by_label(LAST_VALID);
    h.get_by_label(TREES_COME);
    drop(h);
    let (_root, path) = a_channel();
    assert!(!says(&opened(&path), TREES_COME));
}

// --- the maps -----------------------------------------------------------------------------------

/// The lobule with the maps `maps` in its scene, each its id and what else it says of itself. The
/// study uses none.
fn with_maps(maps: &[(&str, Value)]) -> (tempfile::TempDir, std::path::PathBuf) {
    let (root, path) = a_lobule(2);
    let at = path.with_file_name("scene.json");
    let mut scene = json_of(&at);
    let maps = maps.iter().map(|(id, more)| {
        let mut map = json!({
            "id": id, "path": format!("maps/{id}.zarr"), "units": "1", "um_per_px": 100,
            "origin_um": [-150, -100]
        });
        let more = more.as_object().unwrap().clone();
        map.as_object_mut().unwrap().extend(more);
        map
    });
    scene["maps"] = maps.collect();
    std::fs::write(&at, scene.to_string()).unwrap();
    (root, path)
}

/// Writes `map` where the study `path` has its map `id`.
fn write_map(path: &std::path::Path, id: &str, map: &MapBuilder) {
    map.write(&path.with_file_name("maps").join(format!("{id}.zarr")));
}

/// Three rows of four pixels: each is its row and its column, 0 to 23.
fn small() -> MapBuilder {
    MapBuilder::new([3, 4], |r, c| (10 * r + c) as f64)
}

/// The lobule with the map `fat`, which is written.
fn mapped(map: &MapBuilder) -> (tempfile::TempDir, std::path::PathBuf) {
    let (root, path) = with_maps(&[("fat", json!({}))]);
    write_map(&path, "fat", map);
    (root, path)
}

fn switch(h: &mut Window, map: &str) {
    let name = format!("Show the map {map}");
    h.get_by_role_and_label(Role::Switch, &name).click();
    settle(h);
}

/// How many maps are drawn.
fn maps_drawn(h: &Window) -> usize {
    let layers = seen(h).layers.iter();
    let is_map = |l: &&voxstrata_render::Layer| matches!(l.kind, LayerKind::Slide(_));
    layers.filter(is_map).count()
}

/// The colour drawn at `um`.
fn colour_at(h: &mut Window, um: [f64; 2]) -> [u8; 3] {
    let at = on_screen(h, [um[0], um[1], 0.0]);
    let picture = h.render().expect("the window is drawn");
    let [r, g, b, _] = picture.get_pixel(at.x as u32, at.y as u32).0;
    [r, g, b]
}

fn assert_colour(got: [u8; 3], t: f64, what: &str) {
    let want = Colormap::Viridis.table()[(t * 255.0).round() as usize];
    let near = got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3);
    assert!(near, "{what}: {got:?}, not {want:?}");
}

#[test]
fn a_map_lies_where_the_scene_places_it() {
    let (_root, path) = mapped(&small());
    let mut h = opened(&path);
    // it can be switched on, which is no edit
    assert_eq!(maps_drawn(&h), 0);
    let clear = colour_at(&mut h, [-150.0, -100.0]);
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 1);
    let builder = h.state().builder().unwrap();
    assert_eq!((builder.doc.revision(), builder.unsaved()), (0, false));
    // pixel (row, column) is centred at the origin and so many pixels along y and along x
    for (row, col) in [(0, 0), (0, 3), (2, 0), (2, 3), (1, 1)] {
        let um = [
            -150.0 + 100.0 * f64::from(col),
            -100.0 + 100.0 * f64::from(row),
        ];
        let value = f64::from(10 * row + col);
        let got = colour_at(&mut h, um);
        assert_colour(got, value / 23.0, &format!("({row}, {col})"));
    }
    // (y goes down, as in a view of a section)
    let [first, last] = [-100.0, 100.0].map(|y| on_screen(&h, [0.0, y, 0.0]).y);
    assert!(first < last);
    // it ends half a pixel beyond the centres of the outermost
    assert_ne!(colour_at(&mut h, [-150.0, 145.0]), clear);
    assert_eq!(colour_at(&mut h, [-150.0, 155.0]), clear);
    // the lines of the scene are over it, and its scale is said
    let slide = |l: &voxstrata_render::Layer| matches!(l.kind, LayerKind::Slide(_));
    assert!(slide(&seen(&h).layers[0]));
    assert_says(&h, "fat [1]: 0 to 23");
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 0);
}

#[test]
fn a_pixel_without_a_value_is_clear() {
    let map = MapBuilder::new([3, 4], |r, c| match (r, c) {
        (0, 0) => f64::NAN,
        (2, 3) => -9.0,
        _ => (10 * r + c) as f64,
    });
    let (_root, path) = with_maps(&[("fat", json!({"no_value": -9}))]);
    write_map(&path, "fat", &map);
    let mut h = opened(&path);
    let clear = colour_at(&mut h, [-150.0, -100.0]);
    switch(&mut h, "fat");
    assert_eq!(colour_at(&mut h, [-150.0, -100.0]), clear);
    assert_eq!(colour_at(&mut h, [150.0, 100.0]), clear);
    // the range is of the others
    assert_colour(colour_at(&mut h, [-50.0, -100.0]), 0.0, "the least");
    assert_colour(colour_at(&mut h, [50.0, 100.0]), 1.0, "the most");
    assert_says(&h, "fat [1]: 1 to 22");
}

/// What is said at the path of the first map.
fn at_the_path(h: &Window) -> Vec<String> {
    let builder = h.state().builder().unwrap();
    let messages = &builder.current().expect("it is checked").messages;
    let of =
        |m: &&voxstrata_doc::builder::check::Message| m.at == At::new(Part::Scene, "/maps/0/path");
    messages.iter().filter(of).map(|m| m.text.clone()).collect()
}

#[test]
fn a_map_of_three_dimensions_is_refused_at_its_path() {
    let (_root, path) = mapped(&small());
    let meta = path.with_file_name("maps/fat.zarr/zarr.json");
    let mut array = json_of(&meta);
    array["shape"] = json!([3, 4, 5]);
    std::fs::write(&meta, array.to_string()).unwrap();
    let h = opened(&path);
    let said = at_the_path(&h);
    assert!(
        said.len() == 1 && said[0].contains("it has 3 dimensions"),
        "{said:?}"
    );
    // the view says so as well, and its switch does nothing
    assert_says(&h, "It has 3 dimensions");
    let name = "Show the map fat";
    let switch = h.get_by_role_and_label(Role::Switch, name);
    assert!(switch.accesskit_node().is_disabled());
}

#[test]
fn a_map_that_is_not_there_is_said_until_it_is() {
    let (_root, path) = with_maps(&[("fat", json!({}))]);
    let mut h = opened(&path);
    let said = at_the_path(&h);
    assert!(
        said.len() == 1 && said[0].contains("is not there"),
        "{said:?}"
    );
    assert_says(&h, "Nothing is at its path.");
    // it is written while the user is in another window
    write_map(&path, "fat", &small());
    h.event(Event::WindowFocused(true));
    settle(&mut h);
    assert!(at_the_path(&h).is_empty() && !says(&h, "Nothing is at its path."));
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 1);
}

/// A map that Studio draws and the simulator does not take is said before a run fails of it.
#[test]
fn a_map_of_whole_numbers_is_drawn_and_said() {
    let map = MapBuilder::new([3, 4], |r, c| (r * 4 + c) as f64);
    let (_root, path) = mapped(&map.data_type("uint8").fill(json!(0)));
    let mut h = opened(&path);
    let said = at_the_path(&h);
    assert!(said.len() == 1 && said[0].contains("uint8"), "{said:?}");
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 1);
}

#[test]
fn a_map_without_a_value_says_so() {
    let (_root, path) = mapped(&MapBuilder::new([3, 4], |_, _| f64::NAN));
    let h = opened(&path);
    // (nothing uses it: a warning)
    assert_at_the_path(
        &h,
        Level::Warning,
        &["No pixel of", "has a value", NOT_USED],
    );
    assert_says(&h, "No pixel of it has a value.");
    assert_eq!(maps_drawn(&h), 0);
}

#[test]
fn a_large_map_is_drawn_from_every_nth_pixel_and_says_so() {
    let value = |r, c| if (r, c) == (1, 1) { 9000.0 } else { r as f64 };
    let map = MapBuilder::new([5000, 40], value).chunk([512, 40]);
    let (_root, path) = with_maps(&[("fat", json!({"um_per_px": 0.1, "origin_um": [0, -250]}))]);
    write_map(&path, "fat", &map);
    over_the_map(&path, json!([[8000, 1], [9001, 2]]));
    let mut h = opened(&path);
    switch(&mut h, "fat");
    assert_says(&h, "Every 2nd pixel is drawn. The range is of all.");
    assert_says(&h, "fat [1]: 0 to 9000");
    // what a pixel has that is passed over is not outside the map
    select(&mut h, "S");
    assert_says(&h, "The map fat goes from 0 to 9000.");
    let outside = "Outside the map, which goes from 0 to 9000.";
    assert_eq!(h.query_all_by_label(outside).count(), 1);
}

/// What would take too much to read is said, and nothing of it is.
#[test]
fn a_map_of_too_much_is_said_in_the_view() {
    let (_root, path) = mapped(&small());
    let meta = path.with_file_name("maps/fat.zarr/zarr.json");
    let mut array = json_of(&meta);
    array["shape"] = json!([1u64 << 31, 1u64 << 31]);
    array["chunk_grid"]["configuration"]["chunk_shape"] = json!([1 << 12, 1 << 12]);
    std::fs::write(&meta, array.to_string()).unwrap();
    let h = opened(&path);
    assert_says(&h, "more than Studio reads");
    assert_eq!(maps_drawn(&h), 0);
}

#[test]
fn a_map_is_read_anew_with_the_scene_and_not_before() {
    let (_root, path) = mapped(&small());
    let mut h = opened(&path);
    switch(&mut h, "fat");
    assert_says(&h, "fat [1]: 0 to 23");
    let map = MapBuilder::new([3, 4], |r, c| (100 * r + c) as f64);
    write_map(&path, "fat", &map);
    wait(&mut h);
    assert_says(&h, "fat [1]: 0 to 23");
    h.state_mut()
        .edit_study(set_scene("/maps/0/um_per_px", json!(50)));
    settle(&mut h);
    // (and it is still on)
    assert_says(&h, "fat [1]: 0 to 203");
    assert_colour(
        colour_at(&mut h, [0.0, 0.0]),
        203.0 / 203.0,
        "the last pixel",
    );
}

/// Of a scene with errors the maps are drawn as its lines are: faint, and as they were.
#[test]
fn the_maps_of_a_scene_with_errors_are_dimmed() {
    let (_root, path) = mapped(&small());
    let mut h = opened(&path);
    switch(&mut h, "fat");
    let opacity = |h: &Window| match &seen(h).layers[0].kind {
        LayerKind::Slide(map) => map.opacity,
        other => panic!("{other:?}"),
    };
    assert_eq!(opacity(&h), 1.0);
    h.state_mut()
        .edit_study(set_scene("/maps/0/um_per_px", json!(0)));
    settle(&mut h);
    assert!(seen(&h).stale && opacity(&h) < 0.6);
}

/// Before its mesh is built nothing is drawn of a scene but its maps.
#[test]
fn a_scene_without_a_drawing_shows_its_maps() {
    let (_root, path) = mapped(&small());
    let at = path.with_file_name("scene.json");
    let mut scene = json_of(&at);
    scene["mesh"] = json!({"format": "gmsh", "path": "tissue.msh"});
    std::fs::write(&at, scene.to_string()).unwrap();
    std::fs::write(path.with_file_name("tissue.msh"), "").unwrap();
    let mut h = opened(&path);
    assert_says(&h, "Build the mesh to see it.");
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 1);
    // all of it is in the view
    let rect = seen(&h).rect;
    for um in [[-200.0, -150.0, 0.0], [200.0, 150.0, 0.0]] {
        assert!(rect.contains(on_screen(&h, um)));
    }
    assert_colour(colour_at(&mut h, [150.0, 100.0]), 1.0, "the last pixel");
}

#[test]
fn a_map_beside_the_scene_says_so() {
    let (_root, path) = with_maps(&[("fat", json!({"origin_um": [5000, 0]}))]);
    write_map(&path, "fat", &small());
    let mut h = opened(&path);
    switch(&mut h, "fat");
    assert_says(&h, "It lies beside the scene.");
}

/// However many there are, their list stays within the view and each can be reached.
#[test]
fn a_long_list_of_maps_stays_in_the_view() {
    let ids: Vec<String> = (0..60).map(|i| format!("map{i}")).collect();
    let maps: Vec<_> = ids.iter().map(|id| (id.as_str(), json!({}))).collect();
    let (_root, path) = with_maps(&maps);
    for id in &ids {
        write_map(&path, id, &small());
    }
    let mut h = opened_sized(&path, [1100.0, 700.0]);
    let rect = seen(&h).rect;
    let panel = seen(&h).maps.expect("the maps are listed");
    assert!(rect.contains_rect(panel), "{panel:?} in {rect:?}");
    // the wheel over it scrolls it and does not zoom the view under it, and a click there is not
    // one in the view
    let before = seen(&h).eye.camera;
    let first = |h: &Window| {
        let name = "Show the map map0";
        h.get_by_role_and_label(Role::Switch, name).rect().top()
    };
    let top = first(&h);
    h.event(Event::PointerMoved(panel.center()));
    h.step();
    h.event(Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -120.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    });
    settle(&mut h);
    assert!(first(&h) < top - 50.0);
    assert_eq!(seen(&h).eye.camera, before);
    let last = "Show the map map59";
    h.get_by_role_and_label(Role::Switch, last).scroll_to_me();
    settle(&mut h);
    let there = h.get_by_role_and_label(Role::Switch, last).rect();
    assert!(panel.contains_rect(there), "{there:?} in {panel:?}");
    switch(&mut h, "map59");
    assert_eq!(maps_drawn(&h), 1);
}

/// The files of this machine, of which a map is read once the test lets it.
struct Gated(Arc<AtomicBool>);

struct GatedStore(FsStore, Arc<AtomicBool>);

impl Store for GatedStore {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        while !self.1.load(Ordering::Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        self.0.get(key, range)
    }
}

impl Files for Gated {
    fn open(&self, path: std::path::PathBuf) -> BoxFuture<'static, Result<StudyDoc, String>> {
        Disk.open(path)
    }

    fn save(
        &self,
        files: Vec<(std::path::PathBuf, Vec<u8>)>,
        read: Vec<Vec<u8>>,
    ) -> BoxFuture<'static, Result<(), SaveError>> {
        Disk.save(files, read)
    }

    fn facts(&self, files: Vec<(SideFile, std::path::PathBuf)>) -> BoxFuture<'static, Facts> {
        Disk.facts(files)
    }

    fn map(&self, path: std::path::PathBuf) -> Option<Arc<dyn Store>> {
        let store = GatedStore(FsStore::new(path), self.0.clone());
        Some(Arc::new(store))
    }
}

/// The study `path` in a window whose maps are read once `gate` is open.
fn gated(path: &std::path::Path, gate: &Arc<AtomicBool>) -> Window {
    let files = Gated(gate.clone());
    let shown = path.display().to_string();
    harness([1440.0, 900.0], move |cc| {
        let app = StudioApp::launch(cc, Some(&shown), None).expect("the window opens");
        app.with_files(Arc::new(files))
    })
}

/// The files of this machine, whose maps fail Studio as they are read.
struct Failing;

struct FailingStore;

impl Store for FailingStore {
    fn get<'a>(
        &'a self,
        _: &'a str,
        _: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        panic!("the disk is upside down");
    }
}

impl Files for Failing {
    fn open(&self, path: std::path::PathBuf) -> BoxFuture<'static, Result<StudyDoc, String>> {
        Disk.open(path)
    }

    fn save(
        &self,
        files: Vec<(std::path::PathBuf, Vec<u8>)>,
        read: Vec<Vec<u8>>,
    ) -> BoxFuture<'static, Result<(), SaveError>> {
        Disk.save(files, read)
    }

    fn facts(&self, files: Vec<(SideFile, std::path::PathBuf)>) -> BoxFuture<'static, Facts> {
        Disk.facts(files)
    }

    fn map(&self, _: std::path::PathBuf) -> Option<Arc<dyn Store>> {
        Some(Arc::new(FailingStore))
    }
}

/// A fault of Studio's own while a map is read is said as one, with what it was, and not as a
/// fault of the map with advice that would not help.
#[test]
fn a_read_of_a_map_that_fails_studio_is_said_as_studios_fault() {
    let (_root, path) = mapped(&small());
    let shown = path.display().to_string();
    let mut h = harness([1440.0, 900.0], move |cc| {
        let app = StudioApp::launch(cc, Some(&shown), None).expect("the window opens");
        app.with_files(Arc::new(Failing))
    });
    settle(&mut h);
    until(&mut h, "the fault", |h| !levels_at_the_path(h).is_empty());
    settle(&mut h);
    let said = "Studio cannot draw maps/fat.zarr: Studio failed while it read the map: the disk \
        is upside down.";
    let [(Level::Warning, text)] = &levels_at_the_path(&h)[..] else {
        panic!("{:?}", levels_at_the_path(&h));
    };
    assert!(text.starts_with(said), "{text}");
    assert!(!text.contains("Write the map again"), "{text}");
}

/// The files of this machine without its maps, as a page has none.
struct NoMaps;

impl Files for NoMaps {
    fn open(&self, path: std::path::PathBuf) -> BoxFuture<'static, Result<StudyDoc, String>> {
        Disk.open(path)
    }

    fn save(
        &self,
        files: Vec<(std::path::PathBuf, Vec<u8>)>,
        read: Vec<Vec<u8>>,
    ) -> BoxFuture<'static, Result<(), SaveError>> {
        Disk.save(files, read)
    }

    fn facts(&self, files: Vec<(SideFile, std::path::PathBuf)>) -> BoxFuture<'static, Facts> {
        Disk.facts(files)
    }

    fn map(&self, _: std::path::PathBuf) -> Option<Arc<dyn Store>> {
        None
    }
}

/// The table of the field's decay over the map.
fn over_the_map(path: &std::path::Path, points: Value) {
    let mut study = json_of(path);
    study["fields"][0]["decay"] = json!({"map": "fat", "points": points});
    std::fs::write(path, study.to_string()).unwrap();
}

const OUTSIDE: &str = "Outside the map, which goes from 0 to 23.";

#[test]
fn a_points_table_outside_the_maps_range_is_marked() {
    let (_root, path) = mapped(&small());
    over_the_map(&path, json!([[-1, 1], [0, 2], [23, 3], [23.5, 4]]));
    let mut h = opened(&path);
    select(&mut h, "S");
    assert_says(&h, "The map fat goes from 0 to 23.");
    // (the first and the last, and the ends of the range are in it)
    assert_eq!(h.query_all_by_label(OUTSIDE).count(), 2);
    // it is a word on the table and no error: the simulator takes such a point
    assert_eq!(h.state().builder().unwrap().errors(), Some(0));
    type_into(&mut h, "decay points 1 1", "-0");
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(h.query_all_by_label(OUTSIDE).count(), 1);
}

/// While the map is read nothing is marked, and a table that is begun then has the ends 0 and 1.
#[test]
fn while_a_map_is_read_its_table_has_no_marks() {
    let (_root, path) = mapped(&small());
    over_the_map(&path, json!([[-1, 1], [0, 2]]));
    let gate = Arc::new(AtomicBool::new(false));
    let mut h = gated(&path, &gate);
    until(&mut h, "the check", |h| {
        let builder = h.state().builder();
        builder.is_some_and(|b| b.current().is_some_and(|c| c.scene.is_some()))
            && says(h, "It is being read.")
    });
    h.get_by_role_and_label(Role::ListItem, "S").click();
    until(&mut h, "the form", |h| {
        says(h, "The map fat is being read.")
    });
    assert_eq!(h.query_all_by_label(OUTSIDE).count(), 0);
    assert!(!h.state().settled());
    // the window goes on, and once the map is read all of it is said
    gate.store(true, Ordering::Relaxed);
    settle(&mut h);
    assert_eq!(h.query_all_by_label(OUTSIDE).count(), 1);
    assert!(!says(&h, "is being read"));
}

/// A table that is begun over a map goes from its least to its greatest value.
#[test]
fn a_table_begins_with_the_range_of_its_map() {
    let (_root, path) = mapped(&small());
    let mut h = opened(&path);
    select(&mut h, "S");
    h.get_by_role_and_label(Role::ComboBox, "How decay is given")
        .click();
    settle(&mut h);
    click(&mut h, "From a map");
    settle(&mut h);
    let points = value(&h, "/fields/0/decay/points");
    assert_eq!(points, json!([[0, 0], [23, 0]]));
}

/// A study that is not saved yet has no folder from which the path of a map goes.
#[test]
fn a_study_without_a_folder_says_why_its_map_is_not_drawn() {
    let mut h = harness([1440.0, 900.0], |cc| {
        StudioApp::launch(cc, None, None).expect("the window opens")
    });
    settle(&mut h);
    click(&mut h, "New study");
    settle(&mut h);
    let (_root, path) = mapped(&small());
    let scene = json_of(&path.with_file_name("scene.json"));
    h.state_mut().edit_study(set_scene("", scene));
    settle(&mut h);
    assert_says(&h, "Save the study first");
    // one at an absolute path is read
    let map = path.with_file_name("maps/fat.zarr").display().to_string();
    h.state_mut()
        .edit_study(set_scene("/maps/0/path", json!(map)));
    settle(&mut h);
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 1);
}

// --- a map that is not drawn, and one that no run reads -----------------------------------------

/// The study `path` with a scene of which nothing is drawn before its mesh is built.
fn before_its_mesh(path: &std::path::Path) {
    let at = path.with_file_name("scene.json");
    let mut scene = json_of(&at);
    scene["mesh"] = json!({"format": "gmsh", "path": "tissue.msh"});
    std::fs::write(&at, scene.to_string()).unwrap();
    std::fs::write(path.with_file_name("tissue.msh"), "").unwrap();
}

/// Breaks the one chunk of the map `fat`.
fn break_chunk(path: &std::path::Path) {
    let chunk = path.with_file_name("maps/fat.zarr/c/0/0");
    assert!(chunk.exists());
    std::fs::write(chunk, "no zstd").unwrap();
}

/// The levels and the texts at the path of the first map.
fn levels_at_the_path(h: &Window) -> Vec<(Level, String)> {
    let builder = h.state().builder().unwrap();
    let messages = &builder.current().expect("it is checked").messages;
    let at = At::new(Part::Scene, "/maps/0/path");
    let of = messages.iter().filter(|m| m.at == at);
    of.map(|m| (m.level, m.text.clone())).collect()
}

/// That one thing is said at the path of the first map: an error or a warning with `parts` in it.
fn assert_at_the_path(h: &Window, level: Level, parts: &[&str]) {
    let said = levels_at_the_path(h);
    let is_so =
        |(is, text): &(Level, String)| *is == level && parts.iter().all(|p| text.contains(p));
    assert!(
        said.len() == 1 && is_so(&said[0]),
        "{level:?} {parts:?}: {said:?}"
    );
    let errors = usize::from(level == Level::Error);
    assert_eq!(h.state().builder().unwrap().errors(), Some(errors));
}

/// Of a scene without a drawing the maps are listed, each with why it is not drawn.
#[test]
fn where_nothing_is_drawn_each_map_says_why() {
    let empty = MapBuilder::new([3, 4], |_, _| f64::NAN);
    let (_root, path) = with_maps(&[
        ("fat", json!({})),
        ("empty", json!({})),
        ("gone", json!({})),
    ]);
    write_map(&path, "fat", &small());
    write_map(&path, "empty", &empty);
    break_chunk(&path);
    before_its_mesh(&path);
    let h = opened(&path);
    assert!(h.state().scene_seen().is_none());
    assert_says(&h, "Build the mesh to see it.");
    for name in ["fat", "empty", "gone"] {
        let name = format!("Show the map {name}");
        let switch = h.get_by_role_and_label(Role::Switch, &name);
        assert!(switch.accesskit_node().is_disabled());
    }
    assert_says(&h, "No pixel of it has a value.");
    assert_says(&h, "c/0/0");
    assert_says(&h, "Nothing is at its path.");
    assert_at_the_path(&h, Level::Warning, &["fat.zarr", "c/0/0", NOT_USED]);
}

/// The same for a study without a folder, and where there are no files, as in a page.
#[test]
fn where_nothing_is_drawn_a_map_without_a_file_says_why() {
    let (_root, path) = mapped(&small());
    before_its_mesh(&path);
    let scene = json_of(&path.with_file_name("scene.json"));
    let at = path.with_file_name("maps/fat.zarr").display().to_string();
    for files in [None, Some(Arc::new(NoMaps) as Arc<dyn Files>)] {
        let has_files = files.is_none();
        let mut h = harness([1440.0, 900.0], move |cc| {
            let app = StudioApp::launch(cc, None, None).expect("the window opens");
            match files {
                Some(files) => app.with_files(files),
                None => app,
            }
        });
        settle(&mut h);
        click(&mut h, "New study");
        settle(&mut h);
        h.state_mut().edit_study(set_scene("", scene.clone()));
        settle(&mut h);
        assert_says(&h, "Save the study first");
        if !has_files {
            h.state_mut()
                .edit_study(set_scene("/maps/0/path", json!(at)));
            settle(&mut h);
            assert_says(&h, "A page reads no files of this machine");
        }
    }
}

/// While the maps are read the list says so, also where nothing is drawn of the scene.
#[test]
fn where_nothing_is_drawn_a_map_that_is_read_says_so() {
    let (_root, path) = mapped(&small());
    before_its_mesh(&path);
    let gate = Arc::new(AtomicBool::new(false));
    let mut h = gated(&path, &gate);
    until(&mut h, "the list", |h| says(h, "It is being read."));
    gate.store(true, Ordering::Relaxed);
    settle(&mut h);
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 1);
}

const NOT_USED: &str = "Nothing in the study uses it, so a run does not read it.";

const ONE: [[i32; 2]; 2] = [[0, 1], [23, 1]];

/// The simulator is built without gzip and blosc: Studio draws such a map, and a run that uses it
/// would fail of it.
#[test]
fn a_map_of_a_codec_the_simulator_lacks_is_an_error_where_it_is_used() {
    for (codec, is_used) in [("gzip", true), ("gzip", false), ("blosc", true)] {
        // (none of its chunks is there: it is 7 everywhere)
        let map = MapBuilder::new([3, 4], |_, _| 7.0).fill(json!(7));
        let (_root, path) = mapped(&map);
        let meta = path.with_file_name("maps/fat.zarr/zarr.json");
        let mut array = json_of(&meta);
        array["codecs"][1] = json!({"name": codec, "configuration": {"level": 5}});
        std::fs::write(&meta, array.to_string()).unwrap();
        if is_used {
            over_the_map(&path, json!(ONE));
        }
        let mut h = opened(&path);
        match is_used {
            true => assert_at_the_path(&h, Level::Error, &[codec]),
            false => assert_at_the_path(&h, Level::Warning, &[codec, NOT_USED]),
        }
        switch(&mut h, "fat");
        assert_eq!(maps_drawn(&h), 1);
    }
}

/// The simulator reads the maps that a study names and no other.
#[test]
fn a_map_the_study_does_not_use_blocks_no_run() {
    let bytes = || {
        let map = MapBuilder::new([3, 4], |r, c| (r * 4 + c) as f64);
        map.data_type("uint8").fill(json!(0))
    };
    let (_root, path) = mapped(&bytes());
    let h = opened(&path);
    assert_at_the_path(&h, Level::Warning, &["uint8", NOT_USED]);
    drop(h);
    over_the_map(&path, json!(ONE));
    assert_at_the_path(&opened(&path), Level::Error, &["uint8"]);

    let (_root, path) = with_maps(&[("fat", json!({}))]);
    let h = opened(&path);
    assert_at_the_path(&h, Level::Warning, &["is not there", NOT_USED]);
    drop(h);
    over_the_map(&path, json!(ONE));
    assert_at_the_path(&opened(&path), Level::Error, &["is not there"]);
}

/// A map whose values cannot be read is said at its path, until it was written anew.
#[test]
fn a_map_with_a_broken_chunk_is_said_at_its_path() {
    let (_root, path) = mapped(&small());
    break_chunk(&path);
    let h = opened(&path);
    assert_at_the_path(&h, Level::Warning, &["c/0/0", NOT_USED]);
    drop(h);
    over_the_map(&path, json!(ONE));
    let mut h = opened(&path);
    // (with what the reader found of it behind the advice)
    let said = "maps/fat.zarr cannot be read: its chunk c/0/0 is damaged. Write the map again \
        (the reader says: ";
    let [(Level::Error, text)] = &levels_at_the_path(&h)[..] else {
        panic!("{:?}", levels_at_the_path(&h));
    };
    assert!(text.starts_with(said) && text.ends_with(")."), "{text}");
    assert_says(
        &h,
        &format!(
            "Its chunk c/0/0{}",
            &text[text.find(" is damaged").unwrap()..]
        ),
    );
    write_map(&path, "fat", &small());
    h.event(Event::WindowFocused(true));
    settle(&mut h);
    assert_eq!(levels_at_the_path(&h), []);
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 1);
}

/// The simulator fails at the first point where a map has no value: one without any stops every run
/// that uses it, until it was written anew.
#[test]
fn a_map_without_a_value_is_an_error_where_it_is_used() {
    let (_root, path) = with_maps(&[("fat", json!({"no_value": -9}))]);
    let empty = MapBuilder::new([3, 4], |r, _| if r == 0 { -9.0 } else { f64::NAN });
    write_map(&path, "fat", &empty);
    let h = opened(&path);
    assert_at_the_path(
        &h,
        Level::Warning,
        &["No pixel of maps/fat.zarr has a value", NOT_USED],
    );
    drop(h);
    over_the_map(&path, json!(ONE));
    let mut h = opened(&path);
    let parts = [
        "No pixel of maps/fat.zarr has a value",
        "a run that uses it fails",
    ];
    assert_at_the_path(&h, Level::Error, &parts);
    assert_says(&h, "No pixel of it has a value.");
    write_map(&path, "fat", &small());
    h.event(Event::WindowFocused(true));
    settle(&mut h);
    assert_eq!(levels_at_the_path(&h), []);
}

/// The simulator samples an infinite value as any other: it is beyond the ends of a table.
#[test]
fn a_map_of_infinite_values_is_no_error() {
    let map = MapBuilder::new([3, 4], |_, _| f64::INFINITY);
    let (_root, path) = mapped(&map);
    over_the_map(&path, json!(ONE));
    let mut h = opened(&path);
    let parts = ["Studio cannot draw", "infinite", "The simulator reads it."];
    assert_at_the_path(&h, Level::Warning, &parts);
    assert_says(&h, "infinite");
    select(&mut h, "S");
    assert_says(&h, "The map fat goes from infinity to infinity.");
    drop(h);
    // some of them: a point beyond the finite ones is not outside the map on that side
    let some = MapBuilder::new([3, 4], |r, c| {
        if r + c == 0 {
            f64::INFINITY
        } else {
            (10 * r + c) as f64
        }
    });
    let (_root, path) = mapped(&some);
    over_the_map(&path, json!([[-1, 1], [1, 2], [30, 3]]));
    let mut h = opened(&path);
    assert_eq!(levels_at_the_path(&h), []);
    select(&mut h, "S");
    assert_says(&h, "The map fat goes from 1 to infinity.");
    let outside = "Outside the map, which goes from 1 to infinity.";
    assert_eq!(h.query_all_by_label(outside).count(), 1);
}

/// What only Studio does not do is no error of the study.
#[test]
fn a_map_that_only_studio_does_not_draw_is_a_warning() {
    // (in one chunk of 8000 x 8000 pixels)
    let (_root, path) = mapped(&small());
    over_the_map(&path, json!(ONE));
    let meta = path.with_file_name("maps/fat.zarr/zarr.json");
    let mut array = json_of(&meta);
    array["shape"] = json!([8000, 8000]);
    array["chunk_grid"]["configuration"]["chunk_shape"] = json!([8000, 8000]);
    std::fs::write(&meta, array.to_string()).unwrap();
    let h = opened(&path);
    let parts = [
        "Studio cannot draw",
        "8000 x 8000 pixels",
        "The simulator reads it.",
    ];
    assert_at_the_path(&h, Level::Warning, &parts);
    assert_says(&h, "8000 x 8000 pixels");
}

/// An answer to what was asked before the scene changed is not taken.
#[test]
fn a_map_read_for_the_scene_as_it_was_is_let_go() {
    let (_root, path) = with_maps(&[("fat", json!({})), ("other", json!({}))]);
    write_map(&path, "fat", &small());
    write_map(
        &path,
        "other",
        &MapBuilder::new([3, 4], |r, c| (500 + r + c) as f64),
    );
    let gate = Arc::new(AtomicBool::new(false));
    let mut h = gated(&path, &gate);
    until(&mut h, "the maps being read", |h| {
        says(h, "It is being read.")
    });
    // the first map is gone: what is read of both was asked for by their places among two
    h.state_mut().edit_study(Command {
        label: "remove".into(),
        edits: vec![Edit::Remove {
            at: At::new(Part::Scene, "/maps/0"),
        }],
        merge: None,
    });
    until(&mut h, "the check", |h| {
        let builder = h.state().builder().unwrap();
        builder.current().is_some() && !says(h, "fat")
    });
    gate.store(true, Ordering::Relaxed);
    settle(&mut h);
    switch(&mut h, "other");
    assert_says(&h, "other [1]: 500 to 505");
}

/// Of a map that is not shown nothing is kept in memory.
#[test]
fn a_map_that_is_switched_off_is_let_go() {
    let (_root, path) = mapped(&small());
    let mut h = opened(&path);
    assert_eq!(seen(&h).map_pixels, 0);
    switch(&mut h, "fat");
    assert!(seen(&h).map_pixels >= 12);
    switch(&mut h, "fat");
    assert_eq!((maps_drawn(&h), seen(&h).map_pixels), (0, 0));
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 1);
}

/// The list covers what is under it: no line of the scene runs through its words.
#[test]
fn the_list_of_the_maps_is_opaque() {
    let (_root, path) = with_maps(&[(
        "fat",
        json!({"um_per_px": 1000, "origin_um": [-1500, -1000]}),
    )]);
    write_map(&path, "fat", &MapBuilder::new([3, 4], |_, _| 5.0));
    let mut h = opened(&path);
    let in_the_list = |h: &mut Window| {
        let at = seen(h).maps.expect("the list").right_top() + vec2(-4.0, 12.0);
        h.render()
            .expect("the window")
            .get_pixel(at.x as u32, at.y as u32)
            .0
    };
    let before = in_the_list(&mut h);
    switch(&mut h, "fat");
    assert_eq!(maps_drawn(&h), 1);
    assert_eq!(in_the_list(&mut h), before);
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

    // a map under the lines, clear where it has no value, and one that is not there
    let (_root, path) = with_maps(&[
        (
            "fat",
            json!({"um_per_px": 5, "origin_um": [-300, -300], "no_value": -1}),
        ),
        ("oxygen", json!({})),
    ]);
    let fat = MapBuilder::new([121, 121], |r, c| {
        let [x, y] = [c, r].map(|k| k as f64 * 5.0 - 300.0);
        match (x - 120.0).hypot(y + 90.0) < 45.0 {
            true => -1.0,
            false => 0.4 + 0.3 * (x / 90.0).sin() * (y / 70.0).cos(),
        }
    });
    write_map(&path, "fat", &fat);
    over_the_map(&path, json!([[0, 0.5], [0.4, 1], [0.7, 2]]));
    let mut h = opened_sized(&path, size);
    select(&mut h, "S");
    switch(&mut h, "fat");
    pictures(&mut h, &mut results, "map");
    // on a phone
    h.set_size(vec2(390.0, 760.0));
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "Views").click();
    settle(&mut h);
    snapshot(&mut h, &mut results, "scene_map_phone");
    drop(h);

    // nothing is drawn: a map without a value, a broken one and one that is not there
    let (_root, path) = with_maps(&[
        ("empty", json!({})),
        ("fat", json!({})),
        ("gone", json!({})),
    ]);
    write_map(&path, "empty", &MapBuilder::new([3, 4], |_, _| f64::NAN));
    write_map(&path, "fat", &small());
    break_chunk(&path);
    // (where it is, is of the machine: what is said of it is not)
    before_its_mesh(&path);
    let mut h = opened_sized(&path, size);
    pictures(&mut h, &mut results, "maps_undrawn");
    drop(h);

    let (_root, path) = trees();
    let mut h = opened_sized(&path, size);
    pictures(&mut h, &mut results, "voxels");
    drop(h);

    // over a result
    let (_root, path) = a_channel();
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

//! The mesh of a scene in Build mode: made by the simulator, kept, drawn, its tags checked, and out
//! of date once the scene is another one. The simulator is a fake but in one test, and each test
//! checks that nothing of what it started is left.
#![cfg(not(target_arch = "wasm32"))]

#[path = "common/bench.rs"]
mod bench;
#[path = "common/build.rs"]
mod build;
mod common;
#[path = "common/meshes.rs"]
mod meshes;
#[path = "../../voxstrata-compute/tests/supervised/mod.rs"]
mod supervised;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bench::{Bench, run_until};
use build::*;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, ViewportCommand, ViewportId};
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
#[cfg(unix)]
use supervised::nothing_is_left_of;
use voxstrata_doc::builder::check::Level;
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_io::testing::MapBuilder;
use voxstrata_render::{FemLayer, LayerKind};
use voxstrata_studio::StudioApp;
use voxstrata_studio::builder::mesh::{Mesher, key as key_by};
use voxstrata_studio::builder::run::Phase;
use voxstrata_studio::builder::scene_view::SceneSeen;

const BUILD: &str = "Build the mesh";
const CHANGED: &str = "The scene changed: build the mesh again";
const NOT_KNOWN: &str = "is known once its mesh is built";
const REMOVE: &str = "Remove the meshes kept";

// --- helpers ------------------------------------------------------------------------------------

/// A bench whose study has one field, with a boundary at `tag`, in the scene `mesh` of `dimension`,
/// and whose simulator writes the mesh `made` as `script` says.
fn bench_of(mut script: Value, dimension: u8, mesh: Value, tag: &str, made: &Value) -> Bench {
    script["frames"] = "frames".into();
    let bench = Bench::new(script);
    let mut study = json_of(&bench.study);
    for key in ["voxel", "cells", "perfusion"] {
        study.as_object_mut().unwrap().remove(key);
    }
    study["fields"] = json!([{
        "id": "S", "diffusion": 100, "decay": 0, "source": 0, "porosity": 0.2, "initial": 0,
        "boundaries": [{"tag": tag, "dirichlet": 1}]
    }]);
    std::fs::write(&bench.study, study.to_string()).unwrap();
    let scene = json!({
        "version": "scene/1", "dimension": dimension, "units": {"length": "um"}, "mesh": mesh,
    });
    std::fs::write(bench.study.with_file_name("scene.json"), scene.to_string()).unwrap();
    std::fs::write(bench.study.with_file_name("tissue.msh"), "a mesh of gmsh").unwrap();
    makes(&bench, &made.to_string());
    bench
}

/// What the simulator of `bench` writes from now on.
fn makes(bench: &Bench, made: &str) {
    let frame = bench.simulator.with_file_name("frames").join("0");
    std::fs::create_dir_all(&frame).unwrap();
    std::fs::write(frame.join("mesh.json"), made).unwrap();
}

/// A scene that names a mesh of gmsh, whose walls are called `vein` and `edge`.
fn gmsh(script: Value, tag: &str) -> Bench {
    let made = meshes::lobule(4, 4, None, "vein", "edge");
    let mesh = json!({"format": "gmsh", "path": "tissue.msh"});
    bench_of(script, 2, mesh, tag, &made)
}

fn window(bench: &Bench) -> Window {
    bench.window(Some(&bench.study.clone()), bench.app())
}

/// Whether the button is on; else why not.
fn is_on(h: &Window) -> Result<(), String> {
    let Some(node) = h.query_by_role_and_label(Role::Button, BUILD) else {
        return Err("it is not there".into());
    };
    let node = node.accesskit_node();
    match node.is_disabled() {
        false => Ok(()),
        true => Err(node.description().unwrap_or_default()),
    }
}

fn build(h: &mut Window) {
    until(h, "the button to be on", |h| is_on(h).is_ok());
    click(h, BUILD);
}

/// Builds the mesh and waits until it is drawn.
fn built(h: &mut Window) {
    build(h);
    until(h, "the mesh", |h| {
        fem(h).is_some_and(|fem| fem.opacity == 1.0)
    });
    settle(h);
    assert!(!says(h, "graphics card"), "the renderer takes it");
}

fn seen(h: &Window) -> &SceneSeen {
    h.state().scene_seen().expect("the scene is drawn")
}

/// How the mesh is drawn; none where it is not.
fn fem(h: &Window) -> Option<&FemLayer> {
    h.state()
        .scene_seen()?
        .layers
        .iter()
        .find_map(|layer| match &layer.kind {
            LayerKind::Fem(fem) => Some(fem),
            _ => None,
        })
}

fn tags_known(h: &Window) -> Option<Vec<(String, u8)>> {
    let tags = h.state().builder().unwrap().facts.mesh_tags.as_ref()?;
    Some(tags.iter().map(|tag| (tag.name.clone(), tag.dim)).collect())
}

/// What is said of the tag of the boundary.
fn said_of_the_tag(h: &Window) -> Vec<(Level, String)> {
    let checked = h
        .state()
        .builder()
        .unwrap()
        .current()
        .expect("it is checked");
    let at = At::new(Part::Study, "/fields/0/boundaries/0/tag");
    let messages = checked.messages.iter().filter(|m| m.at == at);
    messages.map(|m| (m.level, m.text.clone())).collect()
}

fn set_scene(h: &mut Window, pointer: &str, value: Value) {
    h.state_mut().edit_study(Command {
        label: "scene".into(),
        edits: vec![Edit::Set {
            at: At::new(Part::Scene, pointer),
            value,
        }],
        merge: None,
    });
    settle(h);
}

/// The user comes back to the window.
fn come_back(h: &mut Window) {
    h.event(Event::WindowFocused(true));
    h.step();
    settle(h);
}

/// The simulators that made a mesh, or are at it: all but those asked for their version.
fn meshers(bench: &Bench) -> usize {
    let asked = bench.simulator.with_file_name("asked.txt");
    let asked = std::fs::read_to_string(asked).unwrap_or_default();
    asked
        .lines()
        .filter(|line| line.contains("\"mesh\""))
        .count()
}

/// Nothing is left of the simulators the bench started. (Asked of their groups, which only unix
/// has: Windows ends the simulator and not what it started, an open item of the rulings.)
fn nothing_is_left(bench: &Bench) {
    #[cfg(unix)]
    bench.pids().into_iter().for_each(nothing_is_left_of);
    #[cfg(not(unix))]
    let _ = bench;
}

/// What is in the store of meshes.
fn stored(bench: &Bench) -> Vec<String> {
    let entries = std::fs::read_dir(bench.runs().join("meshes"));
    let entries = entries.into_iter().flatten();
    let names = entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned());
    names.collect()
}

fn click_at(h: &mut Window, pos: Pos2) {
    for pressed in [None, Some(true), Some(false)] {
        h.event(match pressed {
            None => Event::PointerMoved(pos),
            Some(pressed) => Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        });
        h.step();
    }
    settle(h);
}

fn on_screen(h: &Window, um: [f32; 3]) -> Pos2 {
    seen(h)
        .eye
        .project(um.into())
        .expect("in front of the camera")
}

fn selected(h: &Window) -> Option<String> {
    let picked = h.state().builder().unwrap().picked();
    picked.map(|at| at.pointer.clone())
}

/// Draws the window often enough for a new dialog to be there.
fn settle_drawn(h: &mut Window) {
    for _ in 0..4 {
        h.step();
    }
}

/// Asks the window to close, as its button does; what it does about it.
fn close(h: &mut Window) -> Vec<ViewportCommand> {
    let root = ViewportId::ROOT;
    let events = &mut h.input_mut().viewports.get_mut(&root).unwrap().events;
    events.push(egui::ViewportEvent::Close);
    h.step();
    let events = &mut h.input_mut().viewports.get_mut(&root).unwrap().events;
    events.clear();
    h.output().viewport_output[&root].commands.clone()
}

// --- the key ------------------------------------------------------------------------------------

fn by(version: &str, named: Option<&str>) -> Mesher {
    Mesher {
        version: version.into(),
        named: named.map(Into::into),
    }
}

fn key(scene: &Value, files: &[(String, [u8; 32])]) -> String {
    key_by(scene, files, &by("0.3.0", None))
}

#[test]
fn a_key_is_of_the_mesher_too() {
    let scene = json!({"dimension": 2});
    let all = [
        by("0.3.0", None),
        by("0.3.1", None),
        by("0.3.0", Some("own")),
        by("0.3.0", Some("mmg")),
        by("0.3.0", Some("")),
        by("0.3.0m", None),
    ];
    let keys = all.iter().map(|by| key_by(&scene, &[], by));
    let keys: std::collections::HashSet<String> = keys.collect();
    assert_eq!(keys.len(), all.len());
}

#[test]
fn a_key_is_of_what_the_mesh_depends_on_and_not_of_how_it_is_written() {
    let scene = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let file = [("/mesh/path".to_owned(), [7; 32])];
    let a = scene(r#"{"dimension": 2, "mesh": {"format": "gmsh", "path": "/a/x.msh"}}"#);
    let of_a = key(&a, &file);
    assert_eq!(of_a.len(), 64);
    assert!(of_a.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')));
    // the order of the keys, the spelling of a number, and the place of the file
    let b = scene(r#"{"mesh": {"path": "/b/y.msh", "format": "gmsh"}, "dimension": 2.0}"#);
    assert_eq!(key(&b, &file), of_a);
    // the maps are not meshed
    let mut c = a.clone();
    c["maps"] = json!([{"id": "m", "path": "/m"}]);
    assert_eq!(key(&c, &file), of_a);
    // everything else counts
    let mut d = a.clone();
    d["dimension"] = json!(3);
    assert_ne!(key(&d, &file), of_a);
    let mut e = a.clone();
    e["mesh"]["format"] = json!("polygons");
    assert_ne!(key(&e, &file), of_a);
    assert_ne!(key(&a, &[("/mesh/path".to_owned(), [8; 32])]), of_a);
    // and texts, numbers and lists are told apart
    let of = |value: Value| key(&json!({"mesh": value}), &[]);
    let all = [
        json!("1"),
        json!(1),
        json!([1]),
        json!([[1]]),
        json!({"1": null}),
        json!(true),
        json!(null),
        json!(["a", "b"]),
        json!(["ab"]),
        json!(1.5),
        json!(-1),
        json!(9_007_199_254_740_993_u64),
        json!(9_007_199_254_740_992_u64),
    ];
    let keys: std::collections::HashSet<String> = all.iter().map(|v| of(v.clone())).collect();
    assert_eq!(keys.len(), all.len());
}

// --- a mesh is built ----------------------------------------------------------------------------

#[test]
fn a_built_mesh_is_drawn_and_its_tags_are_checked() {
    let bench = gmsh(json!({"record": "asked.txt"}), "outlet");
    let mut h = window(&bench);
    assert_says(&h, "Not built yet");
    assert_says(&h, "Build the mesh to see it.");
    assert_eq!(tags_known(&h), None);
    let said = said_of_the_tag(&h);
    assert!(matches!(&said[..], [(Level::Warning, text)] if text.contains(NOT_KNOWN)));

    built(&mut h);
    assert_says(&h, "192 triangles");
    let known = [("vein", 1), ("edge", 1), ("tissue", 2)];
    let known = known.map(|(name, dim)| (name.to_owned(), dim));
    assert_eq!(tags_known(&h).unwrap(), known);
    // its walls have their colours
    let key: Vec<&str> = seen(&h).key.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(key, ["vein", "edge"]);
    // a tag it lacks is an error now, and one it has is none
    let said = said_of_the_tag(&h);
    assert!(
        matches!(&said[..], [(Level::Error, text)] if text.contains("vein")),
        "{said:?}"
    );
    h.state_mut()
        .edit_study(set("/fields/0/boundaries/0/tag", json!("vein")));
    settle(&mut h);
    assert_eq!(said_of_the_tag(&h), []);
    assert_eq!(h.state().builder().unwrap().errors(), Some(0));
    // a click on the wall of the vein selects the boundary there
    select(&mut h, "S");
    let at = on_screen(&h, [30.0, 0.0, 0.0]);
    click_at(&mut h, at);
    assert_eq!(selected(&h).as_deref(), Some("/fields/0/boundaries/0"));
    assert_eq!(seen(&h).marked.as_deref(), Some("vein"));
    // there is nothing to build again
    assert!(is_on(&h).unwrap_err().contains("is built"));
    assert_eq!((meshers(&bench), stored(&bench).len()), (1, 1));
    drop(h);

    // it is there in the next window
    let mut h = window(&bench);
    until(&mut h, "the mesh", |h| fem(h).is_some());
    assert_eq!(meshers(&bench), 1);
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn a_map_that_is_shown_is_not_hidden_by_a_flat_mesh() {
    let bench = gmsh(json!({}), "vein");
    let mut h = window(&bench);
    built(&mut h);
    let map = MapBuilder::new([3, 4], |r, c| (10 * r + c) as f64);
    map.write(&bench.study.with_file_name("fat.zarr"));
    let maps = json!([{
        "id": "fat", "path": "fat.zarr", "units": "1", "um_per_px": 100,
        "origin_um": [-150, -100]
    }]);
    h.state_mut().edit_study(Command {
        label: "a map".into(),
        edits: vec![Edit::Insert {
            at: At::new(Part::Scene, "/maps"),
            index: 4,
            value: maps,
        }],
        merge: None,
    });
    settle(&mut h);
    // a map changes nothing of the mesh
    assert_eq!(fem(&h).map(|fem| fem.opacity), Some(1.0));
    let switch = |h: &mut Window| {
        h.get_by_role_and_label(Role::Switch, "Show the map fat")
            .click();
        settle(h);
    };
    switch(&mut h);
    let is_map = |l: &voxstrata_render::Layer| matches!(l.kind, LayerKind::Slide(_));
    assert!(seen(&h).layers.iter().any(is_map));
    assert!(fem(&h).is_none(), "its faces would hide the map");
    assert_eq!(seen(&h).key.len(), 2, "its walls are drawn");
    switch(&mut h);
    assert!(fem(&h).is_some());
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn the_walls_of_a_3d_mesh_are_picked_on_its_faces() {
    let made = meshes::lobule(4, 4, Some(120.0), "central_wall", "section_edge");
    let mesh = json!({
        "format": "lobules", "rings": 0, "centre": {"radius_um": 30, "tag": "central_wall"},
        "corner": {"radius_um": 25, "tag": "portal_wall"}, "outer_tag": "section_edge",
        "area_tag": "tissue", "zonation": {"map": "zonation"},
    });
    let bench = bench_of(
        json!({"record": "asked.txt"}),
        3,
        mesh,
        "section_edge",
        &made,
    );
    let mut h = window(&bench);
    assert_says(&h, "Lobules in 3D are drawn from their mesh.");
    built(&mut h);
    let fem = fem(&h).unwrap();
    assert!(fem.tag_tint && fem.lit && fem.tags_shown == u32::MAX);
    select(&mut h, "S");
    // the middle of the side of the hexagon that is nearest to the camera
    let eye = seen(&h).eye;
    let far = 300.0 * (std::f32::consts::PI / 6.0).cos();
    let sides = (0..6).map(|k| (k as f32 + 0.5) * std::f32::consts::PI / 3.0);
    let sides = sides.map(|a| glam::vec3(far * a.cos(), far * a.sin(), 60.0));
    let near = sides.min_by(|a, b| {
        let away = |p: &glam::Vec3| p.distance(eye.camera.eye);
        away(a).total_cmp(&away(b))
    });
    let at = eye.project(near.unwrap()).unwrap();
    click_at(&mut h, at);
    assert_eq!(selected(&h).as_deref(), Some("/fields/0/boundaries/0"));
    assert_eq!(seen(&h).marked.as_deref(), Some("section_edge"));
    assert!(seen(&h).label.is_some(), "its name stands at it");
    // the top has no tag: a click there offers nothing
    let top = on_screen(&h, [0.0, 170.0, 120.0]);
    click_at(&mut h, top);
    assert!(!says(&h, "has no boundary at"));
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn the_button_is_not_there_for_an_avascular_scene() {
    let bench = Bench::new(json!({}));
    let mut h = window(&bench);
    settle(&mut h);
    assert!(!button(&h, BUILD) && !says(&h, "Not built yet"));
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn the_button_is_off_while_the_scene_has_an_error() {
    let bench = gmsh(json!({}), "vein");
    let mut h = window(&bench);
    until(&mut h, "the button to be on", |h| is_on(h).is_ok());
    // an error of the study alone does not matter to the mesh
    h.state_mut().edit_study(set("/time/dt", json!(-1)));
    settle(&mut h);
    assert_eq!(is_on(&h), Ok(()));
    set_scene(&mut h, "/dimension", json!(7));
    let why = is_on(&h).unwrap_err();
    assert!(why.starts_with("The scene has an error."), "{why}");
    // nor is a mesh made of a file that is not there
    set_scene(&mut h, "/dimension", json!(2));
    set_scene(&mut h, "/mesh/path", json!("gone.msh"));
    let why = is_on(&h).unwrap_err();
    assert!(why.starts_with("The scene has an error."), "{why}");
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn without_a_simulator_the_button_says_so() {
    let bench = gmsh(json!({}), "vein");
    bench.set(|settings| settings["simulator"] = "/nowhere/voxstrata".into());
    let mut h = window(&bench);
    let off = |h: &Window| is_on(h).is_err_and(|why| why.contains("Settings"));
    until(&mut h, "it is off", off);
}

// --- a mesh out of date -------------------------------------------------------------------------

#[test]
fn a_changed_scene_shows_the_mesh_as_out_of_date() {
    let made = meshes::lobule(4, 4, None, "vein", "edge");
    let mesh = json!({
        "format": "polygons", "path": "tissue.msh",
        "size": {"min_um": 5, "max_um": 20, "dist_min_um": 10, "dist_max_um": 200},
    });
    let bench = bench_of(json!({"record": "asked.txt"}), 2, mesh, "outlet", &made);
    let mut h = window(&bench);
    built(&mut h);
    assert_eq!(said_of_the_tag(&h)[0].0, Level::Error);

    set_scene(&mut h, "/mesh/size/max_um", json!(25));
    assert_says(&h, CHANGED);
    assert!(fem(&h).unwrap().opacity < 0.5, "it is dimmed");
    assert_eq!(tags_known(&h), None);
    let said = said_of_the_tag(&h);
    assert!(matches!(&said[..], [(Level::Warning, text)] if text.contains(NOT_KNOWN)));
    assert_eq!(is_on(&h), Ok(()));

    // a scene changed back finds it again, however the number is written
    set_scene(&mut h, "/mesh/size/max_um", json!(20.0));
    until(&mut h, "the mesh", |h| fem(h).unwrap().opacity == 1.0);
    assert!(!says(&h, CHANGED));
    assert!(tags_known(&h).is_some());
    assert_eq!(meshers(&bench), 1);

    // and of two that were built, each its own
    set_scene(&mut h, "/mesh/size/max_um", json!(25));
    built(&mut h);
    assert_eq!((meshers(&bench), stored(&bench).len()), (2, 2));
    set_scene(&mut h, "/mesh/size/max_um", json!(20));
    until(&mut h, "the first", |h| fem(h).unwrap().opacity == 1.0);
    assert_eq!(meshers(&bench), 2);
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn a_file_changed_in_place_changes_the_key() {
    let bench = gmsh(json!({"record": "asked.txt"}), "vein");
    let mut h = window(&bench);
    built(&mut h);
    let file = bench.study.with_file_name("tissue.msh");
    std::fs::write(&file, "another mesh of gmsh").unwrap();
    come_back(&mut h);
    until_said(&mut h, CHANGED);
    assert_eq!(tags_known(&h), None);
    std::fs::write(&file, "a mesh of gmsh").unwrap();
    come_back(&mut h);
    until(&mut h, "the mesh", |h| fem(h).unwrap().opacity == 1.0);
    assert!(!says(&h, CHANGED));
    assert_eq!(meshers(&bench), 1);
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn a_file_that_changes_while_it_is_meshed_gives_no_mesh() {
    let bench = gmsh(json!({"half_until": "go"}), "vein");
    let mut h = window(&bench);
    build(&mut h);
    until(&mut h, "the mesher", |h| button(h, "Stop"));
    until(&mut h, "its folder", |_| !stored(&bench).is_empty());
    std::fs::write(bench.study.with_file_name("tissue.msh"), "another").unwrap();
    std::fs::write(bench.simulator.with_file_name("go"), "").unwrap();
    until_said(&mut h, "changed while the mesh was built");
    settle(&mut h);
    assert!(fem(&h).is_none());
    assert_eq!(stored(&bench), [""; 0]);
    built(&mut h);
    drop(h);
    nothing_is_left(&bench);
}

/// Waits, without a frame of any window, until the folder in which a mesh is made is gone.
fn until_made(bench: &Bench) {
    let end = Instant::now() + Duration::from_secs(60);
    while stored(bench).iter().any(|name| name.starts_with('.')) {
        assert!(Instant::now() < end, "{:?}", stored(bench));
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_mesh_of_a_file_that_changed_never_gets_the_name_of_the_key() {
    let (bench, h) = at_half();
    let file = bench.study.with_file_name("tissue.msh");
    std::fs::write(&file, "another").unwrap();
    std::fs::write(bench.simulator.with_file_name("go"), "").unwrap();
    // the window draws no frame any more, as if it was killed
    until_made(&bench);
    assert_eq!(stored(&bench), [""; 0]);
    drop(h);
    std::fs::write(&file, "a mesh of gmsh").unwrap();
    let mut h = window(&bench);
    until(&mut h, "the button to be on", |h| is_on(h).is_ok());
    assert!(fem(&h).is_none());
    assert_eq!(meshers(&bench), 1);
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn a_good_mesh_of_another_window_stays() {
    let script = json!({"half_until": "go", "record": "asked.txt"});
    let bench = gmsh(script, "vein");
    let go = bench.simulator.with_file_name("go");
    std::fs::write(&go, "").unwrap();
    let mut h = window(&bench);
    built(&mut h);
    let name = stored(&bench).remove(0);
    let (place, aside) = (
        bench.runs().join("meshes").join(&name),
        bench.dir.path().join("aside"),
    );
    std::fs::rename(&place, &aside).unwrap();
    std::fs::remove_file(&go).unwrap();
    come_back(&mut h);
    build(&mut h);
    until(&mut h, "the mesher", |_| meshers(&bench) == 2);
    // another window has made it meanwhile, and then a file changes
    std::fs::rename(&aside, &place).unwrap();
    std::fs::write(bench.study.with_file_name("tissue.msh"), "another").unwrap();
    std::fs::write(&go, "").unwrap();
    until_said(&mut h, "changed while the mesh was built");
    assert_eq!(stored(&bench), [name]);
    drop(h);
    nothing_is_left(&bench);
}

// --- the simulator is a part of the key ---------------------------------------------------------

/// Changes the script of the simulator of `bench`.
fn script(bench: &Bench, change: impl FnOnce(&mut Value)) {
    let at = bench.simulator.with_file_name("fake.json");
    let mut script = json_of(&at);
    change(&mut script);
    std::fs::write(at, script.to_string()).unwrap();
}

#[test]
fn a_mesh_of_another_simulator_is_not_found() {
    let bench = gmsh(json!({"record": "asked.txt"}), "vein");
    let mut h = window(&bench);
    built(&mut h);
    drop(h);
    script(&bench, |script| script["version"] = "0.3.1".into());
    let mut h = window(&bench);
    until(&mut h, "the button to be on", |h| is_on(h).is_ok());
    assert!(fem(&h).is_none());
    assert_says(&h, "Not built yet");
    built(&mut h);
    assert_eq!((meshers(&bench), stored(&bench).len()), (2, 2));
    drop(h);

    // and so for the mesher that the environment names
    let with = |mesher: &'static str| {
        let app = bench.app();
        bench.window(Some(&bench.study.clone()), move |of| {
            app(of).with_environment(std::sync::Arc::new(move |name| {
                (name == "VOXSTRATA_MESHER").then(|| mesher.into())
            }))
        })
    };
    let mut h = with("own");
    until(&mut h, "the button to be on", |h| is_on(h).is_ok());
    assert!(fem(&h).is_none());
    built(&mut h);
    assert_eq!((meshers(&bench), stored(&bench).len()), (3, 3));
    drop(h);
    let mut h = with("mmg");
    until(&mut h, "the button to be on", |h| is_on(h).is_ok());
    assert!(fem(&h).is_none());
    drop(h);
    // each is found again
    let mut h = window(&bench);
    until(&mut h, "the mesh", |h| fem(h).is_some());
    drop(h);
    let mut h = with("own");
    until(&mut h, "the mesh", |h| fem(h).is_some());
    assert_eq!(meshers(&bench), 3);
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn a_simulator_that_changes_while_it_meshes_gives_no_mesh() {
    let (bench, mut h) = at_half();
    script(&bench, |script| script["version"] = "0.3.1".into());
    std::fs::write(bench.simulator.with_file_name("go"), "").unwrap();
    until_said(&mut h, "The simulator changed while the mesh was built");
    assert_eq!(stored(&bench), [""; 0]);
    // the new one is asked for its version, and builds it
    settle(&mut h);
    built(&mut h);
    assert_eq!(stored(&bench).len(), 1);
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn there_is_no_mesh_to_find_before_the_simulator_said_its_version() {
    let bench = gmsh(json!({}), "vein");
    let mut h = window(&bench);
    built(&mut h);
    drop(h);
    script(&bench, |script| script["version_ms"] = 1500.into());
    // (one that is settled has asked it)
    let (with, study) = (bench.app(), bench.study.display().to_string());
    let mut h = harness([1440.0, 900.0], move |cc| {
        with(StudioApp::launch(cc, Some(&study), None).expect("the window opens"))
    });
    until(&mut h, "it is looked for", |h| {
        is_on(h).is_err_and(|why| why.contains("looks for the simulator"))
    });
    assert!(fem(&h).is_none());
    until(&mut h, "the mesh", |h| fem(h).is_some());
    drop(h);
    // without one there is none, and it is not said that the scene changed
    bench.set(|settings| settings["simulator"] = "/nowhere/voxstrata".into());
    let mut h = window(&bench);
    until(&mut h, "it is off", |h| {
        is_on(h).is_err_and(|why| why.contains("Settings"))
    });
    settle(&mut h);
    assert!(fem(&h).is_none() && !says(&h, CHANGED));
    drop(h);
    nothing_is_left(&bench);
}

// --- areas --------------------------------------------------------------------------------------

/// `made` with its cells in `areas` tags in turn, called `area 1` and so on, each a part of the way
/// around.
fn in_areas(mut made: Value, areas: usize) -> Value {
    let (cells, dim) = match made["triangles"].as_array() {
        Some(cells) => (cells.len(), 2),
        None => (made["tetrahedra"].as_array().unwrap().len(), 3),
    };
    let tags = made["tags"].as_array_mut().unwrap();
    tags.truncate(2);
    tags.extend((1..=areas).map(|k| json!({"name": format!("area {k}"), "value": k, "dim": dim})));
    let of = (0..cells).map(|cell| 2 + cell * areas / cells);
    let key = if dim == 2 {
        "triangle_tags"
    } else {
        "tetrahedron_tags"
    };
    made[key] = of.collect();
    made
}

#[test]
fn areas_have_colours_and_names_where_there_are_several() {
    let names =
        |h: &Window| -> Vec<String> { seen(h).key.iter().map(|(tag, _)| tag.clone()).collect() };
    let bench = gmsh(json!({}), "vein");
    let one = meshes::lobule(4, 4, None, "vein", "edge");
    makes(&bench, &in_areas(one.clone(), 3).to_string());
    let mut h = window(&bench);
    built(&mut h);
    assert_eq!(names(&h), ["vein", "edge", "area 1", "area 2", "area 3"]);
    assert_says(&h, "Areas");
    let drawn = fem(&h).unwrap();
    assert!(drawn.tag_tint);
    let colours = drawn.tag_colours.clone();
    assert!(colours.len() == 3 && colours[0] != colours[1] && colours[1] != colours[2]);
    let all: std::collections::HashSet<_> = seen(&h).key.iter().map(|(_, c)| *c).collect();
    assert_eq!(all.len(), 5, "none is that of another");
    // in the picture too: three parts of the ring
    let picture = |h: &mut Window, at: [f32; 3]| {
        let at = on_screen(h, at);
        let picture = h.render().expect("the window is drawn");
        picture.get_pixel(at.x as u32, at.y as u32).0
    };
    let at = [[40.0, 11.0, 0.0], [80.0, 21.0, 0.0], [210.0, 57.0, 0.0]];
    let [a, b, c] = at.map(|at| picture(&mut h, at));
    assert!(a != b && b != c && a != c, "{a:?} {b:?} {c:?}");
    drop(h);
    nothing_is_left(&bench);

    // more than there are colours: it is said, and none is used twice
    let bench = gmsh(json!({}), "vein");
    makes(&bench, &in_areas(one.clone(), 11).to_string());
    let mut h = window(&bench);
    built(&mut h);
    assert_says(
        &h,
        "Only 8 of the 11 areas have a colour. The others are grey.",
    );
    let colours: Vec<_> = seen(&h).key[2..].iter().map(|(_, c)| *c).collect();
    let of_eight: std::collections::HashSet<_> = colours[..8].iter().collect();
    assert_eq!((colours.len(), of_eight.len()), (11, 8));
    assert!(
        colours[8..]
            .iter()
            .all(|c| *c == colours[8] && !of_eight.contains(c))
    );
    drop(h);
    nothing_is_left(&bench);

    // and of one area nothing is said
    let bench = gmsh(json!({}), "vein");
    let mut h = window(&bench);
    built(&mut h);
    assert!(!fem(&h).unwrap().tag_tint && !says(&h, "Areas"));
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn volumes_have_colours_where_no_wall_has_their_faces() {
    let made = meshes::lobule(4, 4, Some(120.0), "vein", "edge");
    let mesh = json!({"format": "gmsh", "path": "tissue.msh"});
    let bench = bench_of(json!({}), 3, mesh, "vein", &in_areas(made, 2));
    let mut h = window(&bench);
    built(&mut h);
    let key: Vec<&str> = seen(&h).key.iter().map(|(tag, _)| tag.as_str()).collect();
    assert_eq!(key, ["vein", "edge", "area 1", "area 2"]);
    assert_says(&h, "Volumes");
    assert_eq!(fem(&h).unwrap().tag_colours.len(), 4);
    // the top is of no wall: it is picked as nothing still
    let top = on_screen(&h, [0.0, 170.0, 120.0]);
    click_at(&mut h, top);
    assert!(!says(&h, "has no boundary at"));
    drop(h);
    nothing_is_left(&bench);
}

// --- what goes wrong ----------------------------------------------------------------------------

#[test]
fn a_mesh_that_is_none_is_refused_and_not_kept() {
    let bench = gmsh(json!({}), "vein");
    let mut bad = meshes::lobule(4, 4, None, "vein", "edge");
    bad["triangles"][3][1] = json!(4000);
    makes(&bench, &bad.to_string());
    let mut h = window(&bench);
    build(&mut h);
    until_said(&mut h, "Triangle 3 names vertex 4000");
    settle(&mut h);
    assert!(fem(&h).is_none() && tags_known(&h).is_none());
    assert_eq!(stored(&bench), [""; 0]);
    makes(
        &bench,
        &meshes::lobule(4, 4, None, "vein", "edge").to_string(),
    );
    built(&mut h);
    assert!(!says(&h, "names vertex"));
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn a_mesher_that_fails_says_why_with_its_log() {
    let script = json!({
        "lines": ["meshing: background box"], "exit": 1,
        "stderr": "error: the size field is too coarse",
    });
    let bench = gmsh(script, "vein");
    let mut h = window(&bench);
    build(&mut h);
    until_said(&mut h, "the size field is too coarse");
    assert_says(&h, "meshing: background box");
    // (its line is shown as it comes, its end a moment later)
    until(&mut h, "the button", |h| is_on(h) == Ok(()));
    assert_eq!(stored(&bench), [""; 0]);
    drop(h);
    nothing_is_left(&bench);
}

// --- stopping -----------------------------------------------------------------------------------

/// A bench whose mesher has written half a mesh and waits.
fn at_half() -> (Bench, Window) {
    let script = json!({"lines": ["meshing: adapted"], "half_until": "go", "record": "asked.txt"});
    let bench = gmsh(script, "vein");
    let mut h = window(&bench);
    build(&mut h);
    until_said(&mut h, "meshing: adapted");
    // (the panel grows with the log)
    settle(&mut h);
    assert_says(&h, "Building the mesh");
    (bench, h)
}

#[test]
fn a_stopped_mesh_leaves_no_half_mesh_in_the_store_of_meshes() {
    let (bench, mut h) = at_half();
    assert!(!button(&h, BUILD), "one is built at a time");
    click(&mut h, "Stop");
    until_said(&mut h, "Stopped");
    settle(&mut h);
    nothing_is_left(&bench);
    assert_eq!(stored(&bench), [""; 0]);
    assert!(fem(&h).is_none());
    // and it can be built after that
    std::fs::write(bench.simulator.with_file_name("go"), "").unwrap();
    built(&mut h);
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn a_second_mesh_is_refused_in_words() {
    let (bench, mut h) = at_half();
    h.state_mut().build_mesh();
    until_said(&mut h, "A mesh is being built already.");
    assert_eq!(meshers(&bench), 1);
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn a_window_that_closes_asks_about_a_mesh_that_is_built() {
    let (bench, mut h) = at_half();
    assert!(close(&mut h).contains(&ViewportCommand::CancelClose));
    until_said(&mut h, "Stop the mesh and close?");
    settle(&mut h);
    click(&mut h, "Cancel");
    h.step();
    assert_eq!(meshers(&bench), 1);
    assert!(button(&h, "Stop"));
    close(&mut h);
    until_said(&mut h, "Stop the mesh and close?");
    click(&mut h, "Stop and close");
    let started = Instant::now();
    let closes = |h: &Window| {
        let output = &h.output().viewport_output[&ViewportId::ROOT];
        output.commands.contains(&ViewportCommand::Close)
    };
    while !closes(&h) {
        common::step(&mut h);
        assert!(started.elapsed() < Duration::from_secs(20), "it stays open");
        std::thread::sleep(Duration::from_millis(5));
    }
    nothing_is_left(&bench);
    assert_eq!(stored(&bench), [""; 0]);
}

/// "Stop and close" stops what its question names. A run on a server is none of it: it goes on
/// there when the window closes.
#[test]
fn a_window_that_closes_over_a_mesh_leaves_the_run_on_a_server_alone() {
    use voxstrata_compute::run::RunState;
    use voxstrata_compute::serve::testing::FakeServe;
    let fake = FakeServe::start(Vec::new(), None);
    let script = json!({"lines": ["meshing: adapted"], "half_until": "go"});
    let bench = gmsh(script, "vein");
    let mut h = window(&bench);
    until(&mut h, "the button to be on", |h| is_on(h).is_ok());
    h.get_by_role_and_label(Role::ComboBox, "Target").click();
    settle(&mut h);
    h.query_all_by_label("A server").last().unwrap().click();
    settle(&mut h);
    type_into(&mut h, "Address", fake.base().as_str());
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    type_into(&mut h, "Study", "study.json");
    until(&mut h, "Run to be on", |h| {
        let run = h.get_by_role_and_label(Role::Button, "Run");
        !run.accesskit_node().is_disabled()
    });
    click(&mut h, "Run");
    run_until(&mut h, "the run on the server", |run| {
        run.state == Phase::Going(RunState::Running)
    });
    settle(&mut h);
    build(&mut h);
    until_said(&mut h, "meshing: adapted");
    settle(&mut h);
    assert!(close(&mut h).contains(&ViewportCommand::CancelClose));
    until_said(&mut h, "Stop the mesh and close?");
    assert!(!says(&h, "is running on this machine"));
    click(&mut h, "Stop and close");
    let started = Instant::now();
    let closes = |h: &Window| {
        let output = &h.output().viewport_output[&ViewportId::ROOT];
        output.commands.contains(&ViewportCommand::Close)
    };
    while !closes(&h) {
        common::step(&mut h);
        assert!(started.elapsed() < Duration::from_secs(20), "it stays open");
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(h);
    let stops = fake.asked().into_iter();
    let stops: Vec<_> = stops.filter(|a| a.what.starts_with("DELETE")).collect();
    assert_eq!(stops.len(), 0, "the server was asked to stop its run");
    assert_eq!(fake.runs().len(), 1);
    nothing_is_left(&bench);
}

#[test]
fn a_mesh_and_a_run_go_together() {
    // (the run has no `half_until` of its own here: it waits at its first frame)
    let script = json!({"half_until": "go", "step_ms": 0, "lines": ["at work"]});
    let bench = gmsh(script, "vein");
    let frame = bench.simulator.with_file_name("frames").join("0");
    std::fs::write(frame.join("zarr.json"), r#"{"zarr_format": 3}"#).unwrap();
    let mut h = window(&bench);
    build(&mut h);
    until(&mut h, "the mesher", |h| button(h, "Stop"));
    let on = |h: &Window| {
        let run = h.get_by_role_and_label(Role::Button, "Run");
        !run.accesskit_node().is_disabled()
    };
    until(&mut h, "Run to be on", on);
    click(&mut h, "Run");
    run_until(&mut h, "the run", |run| {
        matches!(run.state, Phase::Going(_))
    });
    until(&mut h, "both", |h| {
        h.query_all_by_role_and_label(Role::Button, "Stop").count() == 2
    });
    std::fs::write(bench.simulator.with_file_name("go"), "").unwrap();
    until(&mut h, "the mesh", |h| fem(h).is_some());
    run_until(&mut h, "its end", |run| {
        matches!(run.state, Phase::Ended(_))
    });
    drop(h);
    nothing_is_left(&bench);
}

/// A study that is left lets its mesh be built: it is there when the study is opened again.
#[test]
fn a_mesh_of_a_study_that_was_left_is_kept() {
    let (bench, mut h) = at_half();
    palette(&mut h, "New study");
    settle(&mut h);
    assert!(says(&h, "which is not open now"));
    std::fs::write(bench.simulator.with_file_name("go"), "").unwrap();
    until(&mut h, "its end", |h| !button(h, "Stop"));
    assert_eq!(stored(&bench).len(), 1);
    h.state_mut().open_study(bench.study.clone());
    until(&mut h, "the mesh", |h| fem(h).is_some());
    drop(h);
    nothing_is_left(&bench);
}

/// One that is opened again meanwhile hears of the end.
#[test]
fn a_study_opened_again_while_its_mesh_is_built_shows_it() {
    let (bench, mut h) = at_half();
    palette(&mut h, "New study");
    settle(&mut h);
    h.state_mut().open_study(bench.study.clone());
    until(&mut h, "the study", |h| {
        button(h, "Stop") && !says(h, "which is not open now")
    });
    std::fs::write(bench.simulator.with_file_name("go"), "").unwrap();
    until(&mut h, "the mesh", |h| {
        fem(h).is_some_and(|fem| fem.opacity == 1.0)
    });
    assert_eq!(meshers(&bench), 1);
    drop(h);
    nothing_is_left(&bench);
}

/// And of an end that is a failure, with why.
#[test]
fn a_study_opened_again_while_its_mesh_is_built_hears_that_it_failed() {
    let script = json!({
        "lines": ["meshing: adapted"], "half_until": "go", "exit": 1,
        "stderr": "error: the mesher gave up",
    });
    let bench = gmsh(script, "vein");
    let mut h = window(&bench);
    build(&mut h);
    until_said(&mut h, "meshing: adapted");
    palette(&mut h, "New study");
    settle(&mut h);
    h.state_mut().open_study(bench.study.clone());
    until(&mut h, "the study", |h| {
        button(h, "Stop") && !says(h, "which is not open now")
    });
    std::fs::write(bench.simulator.with_file_name("go"), "").unwrap();
    until(&mut h, "its end", |h| !button(h, "Stop"));
    settle(&mut h);
    assert_says(&h, "Failed");
    assert_says(&h, "the mesher gave up");
    drop(h);
    nothing_is_left(&bench);
}

/// How far the part below begins from the last line of that of the mesh, points.
#[test]
fn a_log_makes_no_room_for_a_bar_it_does_not_have() {
    let below = |script: Value, last: &str| {
        let bench = gmsh(script, "vein");
        let mut h = window(&bench);
        built(&mut h);
        let last = h.get_by_label_contains(last).rect().bottom();
        let next = h
            .get_by_role_and_label(Role::ComboBox, "Target")
            .rect()
            .top();
        drop(h);
        nothing_is_left(&bench);
        next - last
    };
    let without = below(json!({}), "192 triangles");
    let with = below(json!({"lines": ["mesh: short"]}), "mesh: short");
    assert!((with - without).abs() <= 3.0, "{with} and {without}");
}

// --- where meshes are kept ----------------------------------------------------------------------

#[test]
fn the_folder_of_runs_is_asked_for_once() {
    let bench = gmsh(json!({"record": "asked.txt"}), "vein");
    bench.set(|settings| {
        settings.as_object_mut().unwrap().remove("runs");
    });
    let (runs, with) = (bench.runs(), bench.app());
    let mut h = bench.window(Some(&bench.study.clone()), move |app| {
        with(app).with_folder_picker(Box::new(picks(&[&runs])))
    });
    build(&mut h);
    until_said(&mut h, "Where are runs kept?");
    assert_says(&h, "meshes");
    settle_drawn(&mut h);
    click(&mut h, "Cancel");
    settle(&mut h);
    assert_eq!(meshers(&bench), 0);
    build(&mut h);
    until_said(&mut h, "Where are runs kept?");
    settle_drawn(&mut h);
    click(&mut h, "Choose the folder");
    until(&mut h, "the mesh", |h| fem(h).is_some());
    assert_eq!(stored(&bench).len(), 1);
    drop(h);
    nothing_is_left(&bench);
}

fn settings(h: &mut Window) {
    palette(h, "Settings");
    settle(h);
}

#[test]
fn the_meshes_kept_are_removed_in_the_settings_and_nothing_else() {
    let bench = gmsh(json!({"record": "asked.txt"}), "vein");
    let run = bench.runs().join("channel-001");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::write(run.join("mesh.json"), "{}").unwrap();
    let mut h = window(&bench);
    settings(&mut h);
    assert_says(&h, "No mesh is kept");
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    built(&mut h);
    settings(&mut h);
    until_said(&mut h, "1 mesh, ");
    assert_says(&h, "KiB");
    click(&mut h, REMOVE);
    until_said(&mut h, "Remove the meshes kept?");
    settle(&mut h);
    click(&mut h, "Cancel");
    settle(&mut h);
    assert_eq!(stored(&bench).len(), 1);
    click(&mut h, REMOVE);
    settle(&mut h);
    click(&mut h, "Remove");
    until_said(&mut h, "No mesh is kept");
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(!bench.runs().join("meshes").exists());
    assert!(run.join("mesh.json").is_file());
    // the one drawn is still that of the scene, and is not kept any more
    until_said(&mut h, "is not kept any more");
    assert!(fem(&h).is_some() && tags_known(&h).is_some());
    build(&mut h);
    until(&mut h, "it is kept again", |_| stored(&bench).len() == 1);
    until(&mut h, "it says so", |h| !says(h, "is not kept any more"));
    assert_eq!(meshers(&bench), 2);
    drop(h);
    nothing_is_left(&bench);
}

#[test]
fn no_mesh_is_removed_while_one_is_built() {
    let (bench, mut h) = at_half();
    let key = "0".repeat(64);
    std::fs::create_dir(bench.runs().join("meshes").join(&key)).unwrap();
    settings(&mut h);
    until_said(&mut h, "1 mesh, ");
    let remove = h.get_by_role_and_label(Role::Button, REMOVE);
    let node = remove.accesskit_node();
    assert!(node.is_disabled());
    assert!(
        node.description()
            .unwrap()
            .contains("A mesh is being built")
    );
    assert!(stored(&bench).contains(&key));
    drop(h);
    nothing_is_left(&bench);
}

// --- with the simulator itself ------------------------------------------------------------------

#[test]
fn the_real_mesher_meshes_a_lobule() {
    let Some(simulator) = std::env::var_os("VOXSTRATA_BIN").map(PathBuf::from) else {
        println!("skipped: VOXSTRATA_BIN names no simulator");
        return;
    };
    let mesh = json!({
        "format": "lobules", "rings": 0, "centre": {"radius_um": 30, "tag": "central_wall"},
        "corner": {"radius_um": 25, "tag": "portal_wall"}, "outer_tag": "section_edge",
        "area_tag": "tissue", "zonation": {"map": "zonation"},
    });
    let bench = bench_of(json!({}), 2, mesh, "portal_wall", &json!({}));
    if !meshes(
        &simulator,
        &bench.study.with_file_name("scene.json"),
        bench.dir.path(),
    ) {
        println!("skipped: {} makes no meshes", simulator.display());
        return;
    }
    bench.set(|settings| settings["simulator"] = simulator.display().to_string().into());
    let mut h = window(&bench);
    built(&mut h);
    let tags = tags_known(&h).unwrap();
    println!("{tags:?}");
    for wall in ["central_wall", "portal_wall", "section_edge"] {
        assert!(tags.contains(&(wall.to_owned(), 1)), "{wall}");
    }
    assert_eq!(stored(&bench).len(), 1);
}

/// Whether `simulator` was built with what makes meshes.
fn meshes(simulator: &Path, scene: &Path, dir: &Path) -> bool {
    let made = std::process::Command::new(simulator)
        .args(["mesh".as_ref(), scene, "--out".as_ref(), &dir.join("probe")])
        .output();
    made.is_ok_and(|made| made.status.success())
}

// --- pictures -----------------------------------------------------------------------------------

fn pictures(h: &mut Window, results: &mut SnapshotResults, name: &str) {
    snapshot(h, results, &format!("scene_mesh{name}_dark"));
    h.state_mut().set_light();
    h.step();
    h.ctx
        .all_styles_mut(|s| s.visuals.text_cursor.blink = false);
    snapshot(h, results, &format!("scene_mesh{name}_light"));
}

#[test]
fn the_meshes_in_pictures() {
    let mut results = SnapshotResults::new();
    let lobules = |dimension: u8| {
        let height = (dimension == 3).then_some(120.0);
        let made = meshes::lobule(8, 8, height, "central_wall", "section_edge");
        let mesh = json!({
            "format": "lobules", "rings": 0, "jitter": 0,
            "centre": {"radius_um": 30, "tag": "central_wall"},
            "corner": {"radius_um": 25, "tag": "portal_wall"}, "outer_tag": "section_edge",
            "area_tag": "tissue", "zonation": {"map": "zonation"},
        });
        bench_of(json!({}), dimension, mesh, "section_edge", &made)
    };
    let show = |h: &mut Window| {
        let at = At::new(Part::Study, "/fields/0/boundaries/0/dirichlet");
        h.state_mut().show_in_study(at);
        settle(h);
    };
    let bench = lobules(3);
    let mut h = window(&bench);
    built(&mut h);
    show(&mut h);
    pictures(&mut h, &mut results, "");
    drop(h);
    nothing_is_left(&bench);

    let bench = gmsh(json!({"lines": ["mesh: mesher voxstrata"]}), "vein");
    let mut h = window(&bench);
    built(&mut h);
    show(&mut h);
    pictures(&mut h, &mut results, "_flat");
    drop(h);

    let mut h = window(&bench);
    until(&mut h, "the mesh", |h| fem(h).is_some());
    std::fs::write(bench.study.with_file_name("tissue.msh"), "another").unwrap();
    come_back(&mut h);
    until_said(&mut h, CHANGED);
    pictures(&mut h, &mut results, "_old");
    drop(h);
    nothing_is_left(&bench);

    let (bench, mut h) = at_half();
    pictures(&mut h, &mut results, "_going");
    drop(h);
    nothing_is_left(&bench);

    // two areas, and more tags than there are colours
    let made = meshes::lobule(8, 8, None, "vein", "edge");
    for (areas, name) in [(2, "_areas"), (11, "_many_areas")] {
        let bench = gmsh(json!({}), "vein");
        makes(&bench, &in_areas(made.clone(), areas).to_string());
        let mut h = window(&bench);
        built(&mut h);
        pictures(&mut h, &mut results, name);
        drop(h);
        nothing_is_left(&bench);
    }

    // the meshes kept, in the settings. What is said there names the folder of runs, so that is the
    // same on every machine: one mesh without a file, which is made again where it is not there, and
    // stays, as another test run may look at it now
    let runs = "/tmp/voxstrata-studio-pictures";
    let one = std::path::Path::new(runs)
        .join("meshes")
        .join("0".repeat(64));
    std::fs::create_dir_all(one).unwrap();
    let bench = Bench::new(json!({}));
    bench.set(|settings| {
        settings["simulator"] = "/home/ada/voxstrata/bin/voxstrata".into();
        settings["runs"] = runs.into();
    });
    let with = bench.app();
    let mut h = bench.window(None, move |app| {
        with(app).with_setting_check(std::sync::Arc::new(|_, _| Vec::new()))
    });
    for theme in ["dark", "light"] {
        if theme == "light" {
            h.state_mut().set_light();
            h.step();
            let still = |s: &mut egui::Style| s.visuals.text_cursor.blink = false;
            h.ctx.all_styles_mut(still);
        }
        settings(&mut h);
        until_said(&mut h, "1 mesh, ");
        snapshot(&mut h, &mut results, &format!("settings_meshes_{theme}"));
        click(&mut h, REMOVE);
        until_said(&mut h, "Remove the meshes kept?");
        settle(&mut h);
        snapshot(
            &mut h,
            &mut results,
            &format!("settings_meshes_ask_{theme}"),
        );
        click(&mut h, "Cancel");
        settle(&mut h);
        h.key_press(egui::Key::Escape);
        settle(&mut h);
    }
    drop(h);
    compare(results);
}

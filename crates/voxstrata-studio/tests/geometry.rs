//! Geometry stores (`geometry/1`, the geometry `voxstrata import` writes) in the window: a
//! cube's vessel trees as tubes or lines and their terminals as points coloured by tree; a
//! slide's areas, chains and rasters; alone, or over a result in the same um frame.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::settle;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_io::testing::{Result4Builder, geometry_fixture};
use voxstrata_render::{Layer, LayerKind, PointColour};
use voxstrata_studio::{Dataset, StudioApp};

const CUBE: &str = "geometry-cube-quad.zarr";
const SLIDE: &str = "geometry-slide-field.zarr";

fn harness(dataset: impl FnOnce() -> Dataset + 'static) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset()).expect("the window"))
}

fn of(path: PathBuf) -> Harness<'static, StudioApp> {
    harness(move || Dataset::open(&path, None).expect("the store opens"))
}

fn layers(h: &Harness<'static, StudioApp>) -> Vec<Layer> {
    h.state().layers_drawn(0)
}

fn snapshot(h: &mut Harness<'static, StudioApp>, name: &str) {
    let mut results = egui_kittest::SnapshotResults::new();
    snapshot_into(h, &mut results, name);
    finish(results);
}

/// The picture of `h` compared with its snapshot `name`, the result kept in `results`.
fn snapshot_into(
    h: &mut Harness<'static, StudioApp>,
    results: &mut egui_kittest::SnapshotResults,
    name: &str,
) {
    h.event(egui::Event::PointerGone);
    settle(h);
    results.add(common::try_snapshot(h, name));
}

fn finish(results: egui_kittest::SnapshotResults) {
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

fn until(h: &mut Harness<'static, StudioApp>, what: &str, done: impl Fn(&StudioApp) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(start.elapsed() < Duration::from_secs(120), "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn cube_trees_draw_as_tubes_and_lines() {
    let mut h = of(geometry_fixture(CUBE));
    settle(&mut h);
    // a 3D geometry without rasters opens in 3D: its trees as tubes, each tree in its colour
    assert_eq!(
        h.state().document().panels[0].settings.view,
        voxstrata_doc::ViewKind::ThreeD
    );
    let tubes: Vec<_> = layers(&h)
        .into_iter()
        .filter_map(|l| match l.kind {
            LayerKind::Tubes(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(tubes.len(), 1, "one layer of the trees");
    assert_eq!(tubes[0].style, voxstrata_render::TubeStyle::Tubes);
    // the trees' controls as for a store's own trees
    for tree in ["A", "B", "P", "V"] {
        assert!(
            h.query_by_label(&format!("Show the tree {tree}")).is_some(),
            "{tree}"
        );
    }
    // the store's name and contract in the sources
    assert!(
        h.query_by_role_and_label(Role::ListItem, "geometry-cube-quad.zarr")
            .is_some()
    );
    snapshot(&mut h, "studio_geometry_cube");
    h.get_by_label("Lines").click();
    settle(&mut h);
    let style = layers(&h).into_iter().find_map(|l| match l.kind {
        LayerKind::Tubes(t) => Some(t.style),
        _ => None,
    });
    assert_eq!(style, Some(voxstrata_render::TubeStyle::Lines));
    // a tree switched off is drawn no more
    h.get_by_label("Show the tree A").click();
    settle(&mut h);
    assert_eq!(
        h.state().document().shared.trees,
        Some(vec!["B".into(), "P".into(), "V".into()])
    );
}

#[test]
fn terminals_draw_as_points_coloured_by_label() {
    let mut h = of(geometry_fixture(CUBE));
    settle(&mut h);
    let points: Vec<_> = layers(&h)
        .into_iter()
        .filter_map(|l| match l.kind {
            LayerKind::Points(p) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(points.len(), 1, "the terminals");
    let PointColour::Label(colours) = &points[0].colour else {
        panic!("the terminals coloured by label: {:?}", points[0].colour);
    };
    // the labels are the trees' letters: in the trees' colours, as their tubes
    let trees: Vec<[u8; 3]> = ["A", "B", "P", "V"]
        .iter()
        .enumerate()
        .map(|(i, t)| voxstrata_doc::present::tree_colour(t, i))
        .collect();
    let keys = h.state().geometry_keys(0);
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].name, "trees.terminals");
    let names: Vec<_> = keys[0].entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["A", "B", "P", "V"]);
    let shown: Vec<[u8; 3]> = keys[0].entries.iter().map(|e| e.colour).collect();
    assert_eq!(shown, trees);
    assert_eq!(colours.len(), 4);
    // the key in the legend's corner
    assert!(h.query_all_by_label("trees.terminals").next().is_some());
    let mut results = egui_kittest::SnapshotResults::new();
    snapshot_into(&mut h, &mut results, "studio_geometry_terminals");
    // the light theme draws them too
    h.state_mut().set_light();
    snapshot_into(&mut h, &mut results, "studio_geometry_terminals_light");
    finish(results);
}

#[test]
fn a_raster_draws_as_an_image_plane() {
    let mut h = of(geometry_fixture(SLIDE));
    settle(&mut h);
    // the rasters are the store's variables; the first is shown on its slice
    assert_eq!(h.state().field(), "cyp2e1");
    let drawn = layers(&h);
    let slice = drawn.iter().find_map(|l| match &l.kind {
        LayerKind::Slice(s) => Some(*s),
        _ => None,
    });
    let slice = slice.expect("the raster's slice");
    assert_eq!(slice.axis, voxstrata_render::Axis::Z);
    assert_eq!(slice.level, 0);
    // over it, the outlines of the areas in their tags' colours and the chains: no fill hides
    // the raster
    let geometry = |kind: fn(&LayerKind) -> bool| {
        drawn
            .iter()
            .filter(|l| voxstrata_doc::present::is_geometry_layer(l.id) && kind(&l.kind))
            .count()
    };
    assert_eq!(geometry(|k| matches!(k, LayerKind::Fem(_))), 0);
    assert_eq!(
        geometry(|k| matches!(k, LayerKind::Lines(_))),
        2 + 6,
        "the area tags and the chain tags"
    );
    for raster in ["cyp2e1", "necrosis", "zonation"] {
        assert!(
            h.query_by_role_and_label(Role::ListItem, raster).is_some(),
            "{raster}"
        );
    }
    snapshot(&mut h, "studio_geometry_slide");
    // another raster, in place
    h.get_by_role_and_label(Role::ListItem, "zonation").click();
    settle(&mut h);
    assert_eq!(h.state().document().panels[0].variable, "zonation");
    assert!(
        layers(&h)
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Slice(_)))
    );
}

/// A result of 16 x 16 squares of 32 um over the slide fixture's field, in the frame of the
/// slide `slide` (um a pixel `um_per_px`), in `dir`.
fn result_on(dir: &Path, slide: &str, um_per_px: f64) -> PathBuf {
    // (named by its directory, as a run's)
    let path = dir.join("slide-run").join("result.zarr");
    Result4Builder::squares([16, 16], 32.0, &[0.0, 60.0])
        .moved(|p| [p[0] + 6135.0, p[1] + 2322.0, p[2]])
        .field("glucose", |t, p| f64::from(t) + p[0] / 1000.0)
        .slide(contracts::Slide {
            name: slide.into(),
            um_per_px,
        })
        .write(&path);
    path
}

const SLIDE_NAME: &str = "mouse_apap_281mg_m1_he";
const SLIDE_UM: f64 = 0.221_067_757_267_602_5;

#[test]
fn geometry_over_a_result_shares_its_frame() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), SLIDE_NAME, SLIDE_UM);
    let mut h = of(result);
    settle(&mut h);
    let before = h.state().camera(0);
    h.state_mut()
        .add_geometry(&geometry_fixture(SLIDE).display().to_string());
    until(&mut h, "the geometry over the result", |s| {
        s.geometry_name().is_some()
    });
    settle(&mut h);
    // the result's panel draws on, its frame as it was; the geometry over it
    assert_eq!(h.state().field(), "glucose");
    assert_eq!(h.state().camera(0), before);
    let drawn = layers(&h);
    assert!(
        drawn
            .iter()
            .any(|l| !voxstrata_doc::present::is_geometry_layer(l.id)
                && matches!(l.kind, LayerKind::Fem(_))),
        "the result's surface"
    );
    assert_eq!(
        drawn
            .iter()
            .filter(|l| voxstrata_doc::present::is_geometry_layer(l.id)
                && matches!(l.kind, LayerKind::Lines(_)))
            .count(),
        2 + 6,
        "the outlines of the areas and the chains"
    );
    // its rasters join the result's variables; its name the sources
    assert!(
        h.query_by_role_and_label(Role::ListItem, "cyp2e1")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::ListItem, "geometry-slide-field.zarr")
            .is_some()
    );
    snapshot(&mut h, "studio_geometry_over_result");
    // a raster over the result draws as any variable
    h.get_by_role_and_label(Role::ListItem, "necrosis").click();
    settle(&mut h);
    assert!(
        layers(&h)
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Slice(_)))
    );
}

#[test]
fn geometry_of_another_slide_is_refused_naming_both() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), "another_slide", 0.5);
    let mut h = of(result);
    settle(&mut h);
    h.state_mut()
        .add_geometry(&geometry_fixture(SLIDE).display().to_string());
    let said = format!(
        "The geometry is in the frame of the slide {SLIDE_NAME} at {SLIDE_UM} um a pixel, the \
         result in that of another_slide at 0.5 um a pixel, so it does not lie over it. Add the \
         geometry imported from the result's model."
    );
    let start = Instant::now();
    while h.query_by_label(&said).is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "the refusal");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.state().geometry_name().is_none());
}

#[test]
fn a_geometry_which_cannot_be_opened_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), SLIDE_NAME, SLIDE_UM);
    let mut h = of(result.clone());
    settle(&mut h);
    // a result is no geometry
    h.state_mut().add_geometry(&result.display().to_string());
    let said = format!(
        "The geometry {} could not be added: it is a result (result/4), not a geometry store. \
         Add the geometry voxstrata import wrote (geometry/1).",
        result.display()
    );
    let start = Instant::now();
    while h.query_by_label(&said).is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "the failure");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.state().geometry_name().is_none());
}

#[test]
fn the_sources_add_a_geometry_by_its_address() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), SLIDE_NAME, SLIDE_UM);
    let mut h = of(result);
    settle(&mut h);
    let address = geometry_fixture(SLIDE).display().to_string();
    // a row opens the field
    assert!(h.query_by_role(Role::TextInput).is_none());
    h.get_by_role_and_label(Role::ListItem, "Add a geometry")
        .click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::TextInput, "Add a geometry store")
        .focus();
    h.step();
    h.get_by_role_and_label(Role::TextInput, "Add a geometry store")
        .type_text(&address);
    h.step();
    h.get_by_role_and_label(Role::Button, "Add").click();
    until(&mut h, "the geometry added", |s| {
        s.geometry_name().is_some()
    });
    assert_eq!(
        h.state().geometry_name().as_deref(),
        Some("geometry-slide-field.zarr")
    );
}

#[test]
fn a_raster_not_in_the_store_is_refused_naming_those_it_has() {
    let opened = Dataset::open(&geometry_fixture(SLIDE), Some("glucose"));
    assert_eq!(
        opened.err().as_deref(),
        Some("The geometry store has no raster glucose: it has cyp2e1, necrosis, zonation.")
    );
    let opened = Dataset::open(&geometry_fixture(CUBE), Some("glucose"));
    assert_eq!(
        opened.err().as_deref(),
        Some("The geometry store has no raster glucose: it has none.")
    );
}

#[test]
fn the_slide_areas_are_triangulated_per_tag() {
    let store = pollster::block_on(voxstrata_io::open_any(std::sync::Arc::new(
        voxstrata_io::zarr3::FsStore::new(geometry_fixture(SLIDE)),
    )))
    .unwrap();
    let voxstrata_io::Opened::Geometry(store) = store else {
        panic!("a geometry store");
    };
    let made = voxstrata_studio::geometry::Made::of("slide", store, None, &[]);
    assert!(made.triangles() > 800, "{}", made.triangles());
}

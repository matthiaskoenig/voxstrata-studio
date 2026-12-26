//! Geometry stores (`geometry/1`, the geometry `voxstrata import` writes) in the window: a
//! cube's vessel trees as tubes or lines and their terminals as points coloured by tree; a
//! slide's areas, chains and rasters; alone, or over a result in the same um frame.

mod common;

use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::settle;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use voxstrata_doc::present::KeyMark;
use voxstrata_io::testing::{Result4Builder, geometry_copy_with_raster, geometry_fixture};
use voxstrata_render::{Layer, LayerKind, PointColour};
use voxstrata_studio::{Dataset, StudioApp};

const CUBE: &str = "geometry-cube-quad.zarr";
const SLIDE: &str = "geometry-slide-field.zarr";

fn harness(dataset: impl FnOnce() -> Dataset + 'static) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let mut app = StudioApp::new(cc, dataset()).expect("the window");
            app.keep_drawn();
            app
        })
}

/// A door before a server: who connects to it waits until it is opened, and talks to the server
/// from then on.
struct Door {
    /// Where it listens, as the start of an address.
    address: String,
    opened: Arc<(Mutex<bool>, Condvar)>,
}

impl Door {
    /// A shut door before the server at `url` (`http://host:port`).
    fn before(url: &str) -> Door {
        let server = url.trim_start_matches("http://").trim_end_matches('/');
        let server = server.to_owned();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let opened = Arc::new((Mutex::new(false), Condvar::new()));
        let waits = opened.clone();
        std::thread::spawn(move || {
            for near in listener.incoming().flatten() {
                let (waits, server) = (waits.clone(), server.clone());
                std::thread::spawn(move || {
                    let (shut, opened) = &*waits;
                    drop(opened.wait_while(shut.lock().unwrap(), |open| !*open));
                    let Ok(far) = TcpStream::connect(&server) else {
                        return;
                    };
                    let (mut asks, mut asked) =
                        (near.try_clone().unwrap(), far.try_clone().unwrap());
                    let (mut answers, mut answered) = (far, near);
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut asks, &mut asked);
                        let _ = asked.shutdown(Shutdown::Write);
                    });
                    let _ = std::io::copy(&mut answers, &mut answered);
                    let _ = answered.shutdown(Shutdown::Write);
                });
            }
        });
        Door { address, opened }
    }

    fn open(&self) {
        let (shut, opened) = &*self.opened;
        *shut.lock().unwrap() = true;
        opened.notify_all();
    }
}

fn of(path: PathBuf) -> Harness<'static, StudioApp> {
    harness(move || Dataset::open(&path, None).expect("the store opens"))
}

fn layers(h: &Harness<'static, StudioApp>) -> Vec<Layer> {
    h.state().layers_drawn(0)
}

/// The fills of the geometry's areas drawn among `layers`: see-through surfaces.
fn fills(layers: &[Layer]) -> usize {
    layers
        .iter()
        .filter(|l| l.visible && voxstrata_doc::present::is_area_fill_layer(l.id))
        .inspect(|l| match &l.kind {
            LayerKind::Fem(f) => assert!(f.opacity > 0.0 && f.opacity < 1.0, "{}", f.opacity),
            other => panic!("a fill is a surface: {other:?}"),
        })
        .count()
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
    results.add(common::window_snapshot(h, name));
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
        common::step(h);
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
    // a tree switched off is drawn no more: its pieces and its terminals
    h.get_by_label("Show the tree A").click();
    settle(&mut h);
    let drawn = layers(&h);
    let trees = drawn.iter().find_map(|l| match &l.kind {
        LayerKind::Tubes(t) => Some(t.visible_trees),
        _ => None,
    });
    // the trees in the store's order: A, B, P, V
    assert_eq!(trees, Some(0b1110));
    let labels = drawn.iter().find_map(|l| match &l.kind {
        LayerKind::Points(p) => Some(p.labels_shown),
        _ => None,
    });
    assert_eq!(labels, Some(0b1110));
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
    // the key in the legend's corner, in a box of its own: no empty box of a colour bar
    // under it (a geometry alone has no values to colour)
    assert!(h.query_all_by_label("trees.terminals").next().is_some());
    let chrome = h.state().panel_chrome(0).expect("the panel");
    let boxes: Vec<&str> = chrome.overlays.iter().map(|(key, _)| *key).collect();
    assert!(boxes.contains(&"keys"), "the keys' box: {boxes:?}");
    assert!(!boxes.contains(&"br"), "no legend's box: {boxes:?}");
    // the terminals alone: the trees not drawn
    h.get_by_role_and_label(Role::Tab, "Off").click();
    settle(&mut h);
    assert!(
        !layers(&h)
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Tubes(_)))
    );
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
    // over it, the areas outlined in their tags' colours (filled on asking), and the chains
    let geometry = |kind: fn(&LayerKind) -> bool| {
        drawn
            .iter()
            .filter(|l| {
                l.visible && voxstrata_doc::present::is_geometry_layer(l.id) && kind(&l.kind)
            })
            .count()
    };
    assert_eq!(fills(&drawn), 0, "over the raster, no fills by default");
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
    // the legend keys the tags
    let keys = h.state().geometry_keys(0);
    assert!(
        keys.iter()
            .any(|k| k.entries.iter().any(|e| e.mark == KeyMark::Area))
    );
    assert!(
        keys.iter()
            .any(|k| k.entries.iter().any(|e| e.mark == KeyMark::Line))
    );
    let mut results = egui_kittest::SnapshotResults::new();
    snapshot_into(&mut h, &mut results, "studio_geometry_slide");
    // the fills have their own switch: the outlines stay
    h.get_by_role_and_label(Role::ListItem, "geometry-slide-field.zarr \u{00b7} areas")
        .click();
    settle(&mut h);
    let drawn = layers(&h);
    assert_eq!(fills(&drawn), 2, "the fills of the two area tags");
    assert_eq!(
        drawn
            .iter()
            .filter(|l| l.visible && matches!(l.kind, LayerKind::Lines(_)))
            .count(),
        8
    );
    snapshot_into(&mut h, &mut results, "studio_geometry_slide_filled");
    finish(results);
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
    assert_eq!(fills(&drawn), 0, "the areas outlined alone over the result");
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
        opened.err().map(|e| e.to_string()).as_deref(),
        Some("The geometry store has no raster glucose: it has cyp2e1, necrosis, zonation.")
    );
    let opened = Dataset::open(&geometry_fixture(CUBE), Some("glucose"));
    assert_eq!(
        opened.err().map(|e| e.to_string()).as_deref(),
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

/// Whether pixel `p` of a panel's picture is its background `bg` (to a step of rounding).
fn background(p: &image::Rgba<u8>, bg: &image::Rgba<u8>) -> bool {
    p.0.iter().zip(bg.0).all(|(a, b)| a.abs_diff(b) <= 1)
}

/// The columns of `img` holding a pixel other than the background (its top left pixel's).
fn columns_drawn(img: &image::RgbaImage) -> Vec<u32> {
    let bg = *img.get_pixel(0, 0);
    (0..img.width())
        .filter(|&x| (0..img.height()).any(|y| !background(img.get_pixel(x, y), &bg)))
        .collect()
}

#[test]
fn a_geometry_added_again_draws_its_own_rasters_and_their_missing_values_as_missing() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), SLIDE_NAME, SLIDE_UM);
    // the slide's geometry again, its raster cyp2e1 of no value in its left half
    let changed = dir.path().join("again").join("geometry-slide-half.zarr");
    geometry_copy_with_raster(SLIDE, &changed, "cyp2e1", |col, _, v| {
        if col < 144 { f64::NAN } else { v }
    });
    let mut h = of(result);
    settle(&mut h);
    h.state_mut()
        .add_geometry(&geometry_fixture(SLIDE).display().to_string());
    until(&mut h, "the geometry", |s| s.geometry_name().is_some());
    h.get_by_role_and_label(Role::ListItem, "cyp2e1").click();
    settle(&mut h);
    // the raster alone: the geometry hidden
    h.get_by_label("Show geometry").click();
    settle(&mut h);
    let before = h.state_mut().capture_panel(0).expect("the panel's picture");
    let wide = columns_drawn(&before);
    assert!(wide.len() > 100, "the raster drawn: {} columns", wide.len());
    h.state_mut().add_geometry(&changed.display().to_string());
    until(&mut h, "the geometry replaced", |s| {
        s.geometry_name().as_deref() == Some("geometry-slide-half.zarr")
    });
    settle(&mut h);
    // the panel shows the new geometry's raster of the same name, once in the sources
    assert_eq!(h.state().document().panels[0].variable, "cyp2e1");
    assert_eq!(
        h.query_all_by_role_and_label(Role::ListItem, "cyp2e1")
            .count(),
        1
    );
    assert!(
        h.query_by_role_and_label(Role::ListItem, "geometry-slide-field.zarr")
            .is_none(),
        "the geometry replaced is gone from the sources"
    );
    let after = h.state_mut().capture_panel(0).expect("the panel's picture");
    let half = columns_drawn(&after);
    // half of it has no values: drawn as the background, in no colour
    let (lo, hi) = (wide[0], wide[wide.len() - 1]);
    let mid = (lo + hi) / 2;
    let left = half.iter().filter(|&&x| x > lo + 2 && x < mid - 2).count();
    let right = half.iter().filter(|&&x| x > mid + 2 && x < hi - 2).count();
    assert!(
        left == 0 && right > 0 || right == 0 && left > 0,
        "one half missing: {left} columns left and {right} right drawn"
    );
}

#[test]
fn a_geometry_is_not_added_over_a_geometry_alone() {
    let mut h = of(geometry_fixture(CUBE));
    settle(&mut h);
    let address = geometry_fixture(SLIDE).display().to_string();
    h.state_mut().add_geometry(&address);
    let said = format!(
        "The geometry {address} could not be added: this window shows the geometry \
         geometry-cube-quad.zarr alone, and a geometry is added over a result. Open the result, \
         then add the geometry over it."
    );
    let start = Instant::now();
    while h.query_by_label(&said).is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "the refusal");
        h.step();
    }
    assert_eq!(
        h.state().geometry_name().as_deref(),
        Some("geometry-cube-quad.zarr")
    );
    // the sources' row says why it adds none
    let row = h.get_by_role_and_label(Role::ListItem, "Add a geometry");
    assert!(row.accesskit_node().is_disabled());
}

#[test]
fn enter_adds_a_geometry_only_as_the_button_does() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), SLIDE_NAME, SLIDE_UM);
    let mut h = of(result);
    settle(&mut h);
    // (read through a door that is shut: it is being added for as long as the test wants, and
    // no row comes into the list while the test clicks in it)
    let store = geometry_fixture(SLIDE);
    let host = voxstrata_devhost::serve(store.parent().unwrap().to_owned(), 0).unwrap();
    let door = Door::before(&host.url(""));
    let address = format!("{}/{SLIDE}", door.address);
    // one being added: the button is off, and so is Enter
    h.state_mut().add_geometry(&address);
    h.get_by_role_and_label(Role::ListItem, "Add a geometry")
        .click();
    h.run_steps(2);
    let field = h.get_by_role_and_label(Role::TextInput, "Add a geometry store");
    field.focus();
    h.step();
    h.get_by_role_and_label(Role::TextInput, "Add a geometry store")
        .type_text(&address);
    h.step();
    assert!(
        h.get_by_role_and_label(Role::Button, "Add")
            .accesskit_node()
            .is_disabled()
    );
    h.key_press(egui::Key::Enter);
    h.step();
    // the address stays, to add once the first is in
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Add a geometry store")
            .is_some()
    );
    assert!(h.state().geometry_name().is_none());
    door.open();
    until(&mut h, "the first geometry", |s| {
        s.geometry_name().is_some()
    });
    settle(&mut h);
    assert!(
        !h.get_by_role_and_label(Role::Button, "Add")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn a_geometry_alone_offers_no_controls_which_do_nothing() {
    let mut h = of(geometry_fixture(CUBE));
    settle(&mut h);
    // no modes to draw values in, no variable to show or add, no time courses
    for absent in ["Cutaway", "Iso", "Volume", "Fields", "Time courses"] {
        assert!(h.query_by_label(absent).is_none(), "{absent}");
    }
    // the slice cuts the geometry with the clip on
    let slider = h.get_by_role_and_label(Role::Slider, "Slice position");
    assert!(slider.accesskit_node().is_disabled());
    slider.hover();
    h.run_steps(4);
    assert!(
        h.query_by_label_contains("Turn the clip on").is_some(),
        "the hover says why"
    );
    h.get_by_role_and_label(Role::Switch, "Clip").click();
    h.run_steps(2);
    assert!(
        !h.get_by_role_and_label(Role::Slider, "Slice position")
            .accesskit_node()
            .is_disabled()
    );
    // in 2D it is drawn whole: the position moves nothing, and says why
    h.state_mut().document_mut().panels[0].settings.view = voxstrata_doc::ViewKind::TwoD;
    settle(&mut h);
    assert!(h.query_by_role_and_label(Role::Switch, "Clip").is_none());
    let slider = h.get_by_role_and_label(Role::Slider, "Slice position");
    assert!(slider.accesskit_node().is_disabled());
    slider.hover();
    h.run_steps(4);
    assert!(
        h.query_by_label_contains("drawn whole in 2D").is_some(),
        "the hover says why"
    );
}

/// Fill the areas of the geometry `h` shows, whatever they were.
fn fill_areas(h: &mut Harness<'static, StudioApp>, name: &str) {
    if fills(&layers(h)) == 0 {
        h.get_by_role_and_label(Role::ListItem, &format!("{name} \u{00b7} areas"))
            .click();
        settle(h);
    }
    assert!(fills(&layers(h)) > 0, "the areas filled");
}

/// Panel 0's picture as it is drawn now.
fn picture(h: &mut Harness<'static, StudioApp>) -> image::RgbaImage {
    h.event(egui::Event::PointerGone);
    settle(h);
    h.state_mut().capture_panel(0).expect("the panel's picture")
}

fn differ(a: &image::Rgba<u8>, b: &image::Rgba<u8>) -> bool {
    a.0.iter().zip(b.0).any(|(x, y)| x.abs_diff(y) > 2)
}

/// A point of panel 0 inside an area over the data, filled: the middle of the widest run of
/// pixels which filling the areas changes, with their neighbours.
fn inside_an_area(h: &mut Harness<'static, StudioApp>, name: &str) -> egui::Pos2 {
    assert_eq!(fills(&layers(h)), 0, "outlined alone over the data");
    let without = picture(h);
    fill_areas(h, name);
    let with = picture(h);
    let (w, hgt) = without.dimensions();
    let changed = |x: u32, y: u32| differ(without.get_pixel(x, y), with.get_pixel(x, y));
    let mut best = None;
    let mut widest = 0;
    for y in 3..hgt - 3 {
        for x in 3..w - 3 {
            let mut r = 0;
            while x + r < w - 3 && (0..=3).all(|d| changed(x + r, y - d) && changed(x + r, y + d)) {
                r += 1;
            }
            if r > widest {
                widest = r;
                best = Some((x + r / 2, y));
            }
        }
    }
    let (x, y) = best.expect("an area filled");
    assert!(widest >= 4, "an area's run of {widest} px");
    let rect = h.state().panel_chrome(0).expect("the panel").panel;
    let ppp = h.ctx.pixels_per_point();
    rect.min + egui::vec2(x as f32, y as f32) / ppp
}

#[test]
fn the_probe_under_an_area_of_a_wide_store_reads_the_raster() {
    // the slide's geometry, its bounds 5000 um wide (the fills once lifted off the raster by
    // a thousandth of them, which the probe hit)
    let dir = tempfile::tempdir().unwrap();
    let wide = dir.path().join("geometry-slide-wide.zarr");
    geometry_copy_with_raster(SLIDE, &wide, "cyp2e1", |_, _, v| v);
    let root = wide.join("zarr.json");
    let mut attrs: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&root).unwrap()).unwrap();
    let bounds = &mut attrs["attributes"]["voxstrata"]["bounds_um"];
    bounds[1][0] = (bounds[0][0].as_f64().unwrap() + 5000.0).into();
    std::fs::write(&root, attrs.to_string()).unwrap();
    let mut h = of(wide);
    settle(&mut h);
    let at = inside_an_area(&mut h, "geometry-slide-wide.zarr");
    h.hover_at(at);
    let start = Instant::now();
    while !h.state().report()["probe"]["values"][0][1].is_number() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the probe reads the raster under the area: {}",
            h.state().report()["probe"]
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    let probe = &h.state().report()["probe"];
    assert_eq!(probe["at"][2].as_f64(), Some(0.0), "{probe}");
}

#[test]
fn the_probe_and_a_pin_over_the_result_under_an_area_lie_on_the_result() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), SLIDE_NAME, SLIDE_UM);
    let mut h = of(result);
    settle(&mut h);
    h.state_mut()
        .add_geometry(&geometry_fixture(SLIDE).display().to_string());
    until(&mut h, "the geometry", |s| s.geometry_name().is_some());
    settle(&mut h);
    let at = inside_an_area(&mut h, "geometry-slide-field.zarr");
    // the probe there reads the result on its plane
    h.hover_at(at);
    let start = Instant::now();
    while !h.state().report()["probe"]["values"][0][1].is_number() {
        assert!(start.elapsed() < Duration::from_secs(60), "the probe");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    let probe = &h.state().report()["probe"];
    assert_eq!(probe["at"][2].as_f64(), Some(0.0), "{probe}");
    // and so does a pin clicked there
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    let start = Instant::now();
    while h.state().report()["pins"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        assert!(start.elapsed() < Duration::from_secs(60), "the pin");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    let pin = &h.state().report()["pins"][0];
    assert_eq!(pin["at"][2].as_f64(), Some(0.0), "{pin}");
}

/// Whether `p` is off the colour map of panel 0 by more than its interpolation.
fn off_the_map(h: &Harness<'static, StudioApp>) -> impl Fn(&image::Rgba<u8>) -> bool {
    let map: voxstrata_render::Colormap = h.state().document().panels[0].settings.colormap.into();
    let colours: Vec<[u8; 3]> = (0..=1020)
        .map(|k| {
            map.sample(k as f32 / 1020.0)
                .map(|c| (c * 255.0).round() as u8)
        })
        .collect();
    move |p| {
        !colours
            .iter()
            .any(|c| c.iter().zip(p.0).all(|(a, b)| a.abs_diff(b) <= 4))
    }
}

#[test]
fn over_data_the_areas_are_outlined_and_the_data_keeps_its_colours() {
    let check = |mut h: Harness<'static, StudioApp>, name: &str, what: &str| {
        settle(&mut h);
        // by default the areas over the data are outlines alone, and so says the legend's key
        assert_eq!(fills(&layers(&h)), 0, "{what}: no fills by default");
        assert_eq!(h.state().areas_fill(0), None, "{what}");
        let outlined = picture(&mut h);
        // filled on asking, see-through
        fill_areas(&mut h, name);
        assert_eq!(
            h.state().areas_fill(0),
            Some(voxstrata_doc::present::AREA_OVER_DATA),
            "{what}"
        );
        let filled = picture(&mut h);
        // the pixels under the areas (with their outlines'): by default in the colour map's
        // colours but for the outlines', filled off them
        let off = off_the_map(&h);
        let under: Vec<_> = outlined
            .pixels()
            .zip(filled.pixels())
            .filter(|(a, b)| differ(a, b))
            .collect();
        let kept = under.iter().filter(|(a, _)| !off(a)).count();
        let tinted = under.iter().filter(|(_, b)| off(b)).count();
        assert!(
            under.len() > 1000,
            "{what}: {} pixels under the areas",
            under.len()
        );
        assert!(
            // (the outlines and the mesh's edges are about a tenth of them)
            kept * 20 >= 17 * under.len(),
            "{what}: {kept} of {} pixels under the areas in the colour map's colours",
            under.len()
        );
        assert!(
            tinted * 2 >= under.len(),
            "{what}: filled, {tinted} of {} tinted",
            under.len()
        );
    };
    check(
        of(geometry_fixture(SLIDE)),
        "geometry-slide-field.zarr",
        "over its raster",
    );
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), SLIDE_NAME, SLIDE_UM);
    let mut h = of(result);
    settle(&mut h);
    h.state_mut()
        .add_geometry(&geometry_fixture(SLIDE).display().to_string());
    until(&mut h, "the geometry", |s| s.geometry_name().is_some());
    // (the result's own edges off the colour map not drawn)
    h.state_mut().document_mut().panels[0].settings.edges = Some(false);
    check(h, "geometry-slide-field.zarr", "over the result");
}

#[test]
fn the_legend_key_wraps_within_each_of_two_panels() {
    let mut h = of(geometry_fixture(SLIDE));
    h.state_mut().show_variables(&["cyp2e1", "necrosis"]);
    settle(&mut h);
    let names: Vec<String> = h
        .state()
        .geometry_keys(0)
        .iter()
        .flat_map(|k| k.entries.iter().map(|e| e.name.clone()))
        .collect();
    assert!(names.iter().any(|n| n == "necrotic"), "{names:?}");
    snapshot(&mut h, "studio_geometry_slide_two_panels");
    for panel in 0..2 {
        let rect = h.state().panel_chrome(panel).expect("the panel").panel;
        for name in &names {
            // each entry of the panel's key, whole, within the panel
            let within = h
                .query_all_by_label(name)
                .map(|n| n.rect())
                .filter(|r| rect.intersects(*r))
                .collect::<Vec<_>>();
            assert_eq!(within.len(), 1, "panel {panel} {rect:?}: {name} {within:?}");
            assert!(
                rect.contains_rect(within[0]),
                "panel {panel}: {name} {within:?} in {rect:?}"
            );
        }
    }
}

#[test]
fn showing_the_geometry_keeps_the_fitted_slice_and_its_keys_their_own_box() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), SLIDE_NAME, SLIDE_UM);
    let mut h = of(result);
    settle(&mut h);
    h.state_mut()
        .add_geometry(&geometry_fixture(SLIDE).display().to_string());
    until(&mut h, "the geometry over the result", |s| {
        s.geometry_name().is_some()
    });
    settle(&mut h);
    let chrome = h.state().panel_chrome(0).expect("the panel");
    let slice = chrome.slice.expect("the slice");
    // hidden and shown again: the slice stays where it is
    for _ in 0..2 {
        h.get_by_label("Show geometry").click();
        settle(&mut h);
        let now = h.state().panel_chrome(0).expect("the panel").slice;
        assert_eq!(now, Some(slice), "the fitted slice");
    }
    // the colour bar's box and the keys' are apart, the bar as wide as without keys
    let corner = |key: &str| {
        chrome
            .overlays
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("the overlay {key}: {:?}", chrome.overlays))
    };
    let (legend, keys) = (corner("br"), corner("keys"));
    assert!(!legend.intersects(keys), "{legend:?} {keys:?}");
    let bar = h.state().legend(0).expect("the colour bar");
    assert!(
        bar.ticks.len() >= 2 && legend.height() < 60.0,
        "the bar's box holds the bar alone: {legend:?} {bar:?}"
    );
}

#[test]
fn an_area_key_shows_the_fill_as_drawn_over_the_view() {
    // the swatch of a filled area: its colour over the view's at the fills' opacity, blended
    // as the picture blends it (in linear light), whatever the overlay's box under the swatch
    let opacity = voxstrata_doc::present::AREA_OVER_DATA;
    let view = voxstrata_ui::Theme::new(voxstrata_ui::ThemeKind::GraphiteDark)
        .palette
        .view;
    let colour = egui::Color32::from_rgb(220, 60, 60);
    let swatch = voxstrata_studio::geometry::area_swatch(colour, opacity, view);
    let over = |c: egui::Color32| egui::Rgba::from(c);
    let want = over(view) * (1.0 - opacity) + over(colour) * opacity;
    let got = over(swatch);
    // opaque: the overlay's box under it does not show through
    for (k, (g, w)) in got.to_array().iter().zip(want.to_array()).enumerate() {
        assert!(
            (g - w).abs() < 0.01,
            "channel {k}: {got:?} against {want:?}"
        );
    }
}

#[test]
fn of_two_geometries_asked_for_the_last_asked_for_is_the_one_shown() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), SLIDE_NAME, SLIDE_UM);
    let mut h = of(result.clone());
    settle(&mut h);
    // a geometry, and before it is made another which is refused at once (a result is none):
    // the second is the one asked for last, and the first, which arrives after it, is not
    // shown in its place
    h.state_mut()
        .add_geometry(&geometry_fixture(SLIDE).display().to_string());
    h.state_mut().add_geometry(&result.display().to_string());
    let said = format!(
        "The geometry {} could not be added: it is a result (result/4), not a geometry store. \
         Add the geometry voxstrata import wrote (geometry/1).",
        result.display()
    );
    let start = Instant::now();
    while h.query_by_label(&said).is_none() || !h.state().settled() {
        assert!(start.elapsed() < Duration::from_secs(60), "the failure");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    settle(&mut h);
    assert_eq!(
        h.state().geometry_name(),
        None,
        "the geometry asked for first is not shown after the one asked for last"
    );
    // and the other way round: the one asked for last is shown, however late the first's
    // refusal comes
    h.state_mut().add_geometry(&result.display().to_string());
    h.state_mut()
        .add_geometry(&geometry_fixture(SLIDE).display().to_string());
    until(&mut h, "the geometry", |s| s.geometry_name().is_some());
    settle(&mut h);
    assert_eq!(h.state().geometry_name().as_deref(), Some(SLIDE));
}

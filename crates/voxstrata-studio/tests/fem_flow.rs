//! The perfusion, the vessel trees, the properties, the totals and the record of the run of a
//! result/4 store in the window: the pressure lines on the mesh's slice and its cut face, the
//! arrows of the cells' velocity, the flow lines through the cells, the trees' tubes with the
//! probe's vessel rows, the totals in mol and About this run; natively and where a mesh worker
//! holds the store.

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use common::settle;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;
use voxstrata_data::mesh::Location;
use voxstrata_doc::{Mode3d, Side, ViewKind};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::testing::{Result4Builder, TotalSpec, VesselSpec};
use voxstrata_io::zarr3::FsStore;
use voxstrata_studio::bridge::{decode, encode};
use voxstrata_studio::mesh_worker::{Answered, FromMesh, MeshServer, RemoteMesh, ToMesh};
use voxstrata_studio::{Dataset, StudioApp};

/// The edge of the cubes, um, and their number along each axis: a box of 40 um.
const H: f64 = 10.0;
const N: u32 = 4;

/// The velocity of cell `cell` of the cubes: along x in the cubes left of x = 20 um, along y
/// right of it (um/s).
fn velocity(cell: usize) -> [f64; 3] {
    let cube = cell as u32 / 6;
    if cube % N < 2 {
        [5.0, 0.0, 0.0]
    } else {
        [0.0, 5.0, 0.0]
    }
}

/// The pressure falling along x, Pa.
fn pressure(p: [f64; 3]) -> f64 {
    1000.0 - 10.0 * p[0]
}

/// A store of 4^3 cubes of 10 um in `dir`: the field `glucose`, the perfusion, an arterial and a
/// venous piece across the box, a property of the cells, the totals of glucose and the record
/// of its run.
fn store(dir: &Path) -> PathBuf {
    let path = dir.join("perfused.zarr");
    let amount = |values: [f64; 2]| TotalSpec {
        name: "glucose.amount".to_owned(),
        long_name: None,
        units: "mM*um^3".to_owned(),
        values: values.to_vec(),
    };
    Result4Builder::cubes([N; 3], H, &[0.0, 60.0])
        .field("glucose", |t, p| 1.0 + p[0] / 40.0 + f64::from(t))
        .flow(pressure, velocity)
        .vessels(VesselSpec {
            start: vec![[5.0, 15.0, 30.0], [5.0, 30.0, 30.0]],
            end: vec![[35.0, 15.0, 30.0], [35.0, 30.0, 30.0]],
            radius: vec![3.0, 2.0],
            tree: vec![0, 1],
            flow: vec![f64::NAN; 2],
            trees: vec!["A".into(), "V".into()],
            lumen: Vec::new(),
        })
        .property(
            "mesh.volume",
            "um^3",
            Location::Cell,
            vec![H * H * H / 6.0; (N * N * N * 6) as usize],
        )
        .totals(vec![
            amount([1000.0, 1500.0]),
            TotalSpec {
                name: "glucose.inflow.portal".to_owned(),
                long_name: None,
                units: "mM*um^3/s".to_owned(),
                values: vec![f64::NAN, 8.0],
            },
        ])
        .run(json!({
            "study_file": "perfused.study.json",
            "study": {"version": "study/1", "scene": "perfused.scene.json"},
            "scene": {"version": "scene/1", "dimension": 3},
            "voxstrata": {"version": "0.3.0", "commit": "8f0ee8b8a1b2"},
            "sbmlsim_core": "0.80.0",
            "petsc_options": ["-ksp_type", "gmres"],
            "solver": {"linear_rtol": 0.0001},
            "processes": 16,
            "threads": {"count": 1, "source": "cli"},
            "partition": {
                "partitioner": "ptscotch",
                "imbalance": {"owned_vertices": 1.11, "halo": 2.62}
            },
            "phases": {"setup": 62.5, "transport": 271.0, "output": 18.5},
            "started": "2026-12-12T12:08:31Z",
            "finished": "2026-12-12T12:14:37Z"
        }))
        .write(&path);
    path
}

fn window(dataset: Dataset) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset).expect("the window"))
}

/// The window of the store at `path`, keeping the lines and arrows it draws for the tests.
fn opened(path: &Path) -> Harness<'static, StudioApp> {
    let mut h = window(Dataset::open(path, Some("glucose")).expect("the store"));
    h.state_mut().keep_drawn();
    h
}

fn has_text(h: &Harness<'static, StudioApp>, text: &str) -> bool {
    h.query_all_by(|n| n.label().is_some_and(|l| l == text) || n.value().is_some_and(|v| v == text))
        .next()
        .is_some()
}

/// The cut face of the 3D cutaway at the slice (z = 20 um), its low side kept.
fn cutaway(h: &mut Harness<'static, StudioApp>) {
    h.state_mut().set_all_3d();
    let doc = h.state_mut().document_mut();
    doc.panels[0].settings.mode = Mode3d::Cutaway;
    doc.shared.clip = true;
    doc.shared.side = Side::Low;
    settle(h);
}

#[test]
fn results_with_a_perfusion_offer_pressure_without_a_time_course() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    // the Lines offer the pressure lines and the flow
    for switch in ["Pressure lines", "Flow arrows", "Flow lines"] {
        h.get_by_role_and_label(Role::Switch, switch);
    }
    // the pressure is a variable the same at every time
    h.get_by_role_and_label(Role::Button, "Add a variable")
        .click();
    settle(&mut h);
    h.get_by_label("Add pressure").click();
    settle(&mut h);
    assert!(has_text(&h, "property · Pa · the same at every time"));
    assert!(has_text(&h, "Perfusion"), "its chips' group");
    h.state_mut().set_time(1);
    settle(&mut h);
    assert_eq!(
        h.state().panel_times(),
        vec![1, 0],
        "the field at its time, the pressure at its one"
    );
    assert!(
        !h.state().notes().iter().any(|n| n.contains("Not written")),
        "the pressure is drawn at every time: {:?}",
        h.state().notes()
    );
}

#[test]
fn a_pin_on_the_pressure_has_no_time_course() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Add a variable")
        .click();
    settle(&mut h);
    h.get_by_label("Add pressure").click();
    settle(&mut h);
    h.state_mut().pin_points(&[vec![15.0, 25.0, 15.0]]);
    settle(&mut h);
    let report = h.state().report();
    assert_eq!(report["pins"].as_array().map(Vec::len), Some(1), "pinned");
    let lanes: Vec<&str> = report["courses"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|l| l["variable"].as_str())
        .collect();
    // the glucose over time; the pressure is the same at every time: the probe tells it
    assert_eq!(lanes, ["glucose"], "the lanes of the time courses");
    // only the pressure shown: no course, said in their place
    h.state_mut().document_mut().panels[0].variable = "pressure".to_owned();
    settle(&mut h);
    assert_eq!(h.state().report()["courses"], json!([]));
    assert!(has_text(
        &h,
        "The variables shown are the same at every time, so they have no time course: show \
         one which changes to plot its course here."
    ));
}

#[test]
fn a_window_keeps_no_copy_of_what_it_draws_unless_asked() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(Dataset::open(&store(dir.path()), Some("glucose")).expect("the store"));
    settle(&mut h);
    h.get_by_role_and_label(Role::Switch, "Pressure lines")
        .click();
    settle(&mut h);
    assert!(h.state().flow_drawn()[0] > 0, "the pressure lines drawn");
    assert!(h.state().lines_drawn().is_empty(), "no copy kept");
}

#[test]
fn pressure_lines_draw_on_the_mesh_slice_and_the_cut_face() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    assert!(h.state().lines_drawn().is_empty(), "none asked for");
    h.get_by_role_and_label(Role::Switch, "Pressure lines")
        .click();
    settle(&mut h);
    let step = |h: &Harness<'static, StudioApp>| {
        let legend = h.state().flow_legend(0).expect("the flow's legend");
        legend.pressure.expect("the pressure lines' step")
    };
    assert_eq!(step(&h), "Pressure lines every 50\u{a0}Pa");
    // each line at its level: x = 5, 10, ... um, on the slice at z = 20 um
    let on_levels = |h: &Harness<'static, StudioApp>| {
        let lines = h.state().lines_drawn();
        let segments: Vec<_> = lines.iter().flat_map(|l| l.segments.iter()).collect();
        assert!(segments.len() >= 7 * 4, "the lines: {}", segments.len());
        for s in &segments {
            assert!((s.a.x - s.b.x).abs() < 1e-3, "a line across x: {s:?}");
            let level = f64::from(s.a.x) / 5.0;
            assert!((level - level.round()).abs() < 1e-3, "at a level: {s:?}");
            assert!(
                (s.a.z - 20.0).abs() < 1e-3 && (s.b.z - 20.0).abs() < 1e-3,
                "on the plane: {s:?}"
            );
        }
    };
    on_levels(&h);
    // on every face of the cutaway: the sides of the low half and the face cut
    cutaway(&mut h);
    assert_eq!(on_faces(&h, 20.0), [true, true, true, true, true]);
    assert_eq!(step(&h), "Pressure lines every 50\u{a0}Pa");
    // without the clip on the whole box
    h.state_mut().document_mut().shared.clip = false;
    settle(&mut h);
    assert_eq!(on_faces(&h, 40.0), [true, true, true, true, false]);
}

/// Checks that each pressure line drawn lies at its level on a face of the box up to `top` um;
/// which of the faces y = 0, y = 40, z = 0, z = `top` and the z = 20 plane have some.
fn on_faces(h: &Harness<'static, StudioApp>, top: f32) -> [bool; 5] {
    let lines = h.state().lines_drawn();
    let mut on = [false; 5];
    for s in lines.iter().flat_map(|l| l.segments.iter()) {
        assert!((s.a.x - s.b.x).abs() < 1e-3, "a line across x: {s:?}");
        let level = f64::from(s.a.x) / 5.0;
        assert!((level - level.round()).abs() < 1e-3, "at a level: {s:?}");
        assert!(s.a.z.max(s.b.z) <= top + 1e-3, "of the part kept: {s:?}");
        let lies = |k: usize, at: f32| (s.a[k] - at).abs() < 1e-3 && (s.b[k] - at).abs() < 1e-3;
        let of = [
            lies(1, 0.0),
            lies(1, 40.0),
            lies(2, 0.0),
            lies(2, top),
            lies(2, 20.0),
        ];
        // (those along x's own faces, at x = 0 and 40, are of a level there)
        assert!(
            of.contains(&true) || lies(0, 0.0) || lies(0, 40.0),
            "on a face: {s:?}"
        );
        for (on, of) in on.iter_mut().zip(of) {
            *on |= of;
        }
    }
    on
}

/// The arrows the panels drew last, each with where it stands and where it points.
fn arrows(h: &Harness<'static, StudioApp>) -> Vec<voxstrata_render::Arrow> {
    h.state().arrows_drawn()
}

#[test]
fn flow_arrows_follow_the_cell_velocity() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    h.get_by_role_and_label(Role::Switch, "Flow arrows").click();
    settle(&mut h);
    let drawn = arrows(&h);
    assert!(drawn.len() >= 4, "the arrows: {}", drawn.len());
    for a in &drawn {
        assert!((a.at.z - 20.0).abs() < 1e-3, "on the slice: {a:?}");
        assert!((a.speed - 5.0).abs() < 1e-3, "the cell's speed: {a:?}");
        let along = if a.at.x < 15.0 {
            glam::Vec3::X
        } else if a.at.x > 25.0 {
            glam::Vec3::Y
        } else {
            continue;
        };
        assert!(a.dir.dot(along) > 0.999, "along its cell's velocity: {a:?}");
        assert!(a.length > 0.0 && a.length <= 8.0 + 1e-3, "{a:?}");
    }
    assert!(drawn.iter().any(|a| a.at.x < 15.0) && drawn.iter().any(|a| a.at.x > 25.0));
    let legend = h.state().flow_legend(0).expect("the flow's legend");
    let speed = legend.speed.expect("the speeds' colour bar");
    assert_eq!(speed.title, "Flow arrows");
    assert_eq!(speed.units, "um/s");
    // all as fast: full length (0.8 of the spacing of 10 um) where nothing shortens them
    assert!(drawn.iter().any(|a| (a.length - 8.0).abs() < 1e-3));
    assert!(
        speed.notes.contains(
            &"Arrows one every 10\u{a0}µm on the slice; their length grows with the log of the \
              speed in its plane"
                .to_owned()
        ),
        "{:?}",
        speed.notes
    );
    // the scale said on the panel, by the speeds' bar
    let caption = "Arrows full length from 5.00\u{a0}µm/s\n(95\u{a0}% of the slice's are not faster);\nfaster ones \
         are capped";
    assert_eq!(legend.arrows.as_deref(), Some(caption));
    assert!(has_text(&h, caption), "shown");
    // in 3D on the faces of the cutaway, each in its face: the cut one and the sides kept
    cutaway(&mut h);
    let drawn = arrows(&h);
    let on = |k: usize, at: f32| {
        let on: Vec<_> = drawn
            .iter()
            .filter(|a| a.normal[k].abs() > 0.999 && (a.at[k] - at).abs() < 1e-3)
            .collect();
        for a in &on {
            assert!(a.dir[k].abs() < 1e-3, "in its face: {a:?}");
        }
        on.len()
    };
    for (face, k, at) in [
        ("the cut", 2, 20.0),
        ("the bottom", 2, 0.0),
        ("the front", 1, 0.0),
    ] {
        assert!(on(k, at) > 0, "arrows on {face}: {drawn:?}");
    }
    assert!(
        drawn.iter().all(|a| a.at.z <= 20.0 + 1e-3),
        "of the part kept"
    );
    let legend = h.state().flow_legend(0).expect("the flow's legend");
    assert_eq!(
        legend.arrows.as_deref(),
        Some(
            "Arrows full length from 5.00\u{a0}µm/s\n(95\u{a0}% of the faces' are not faster);\n\
             faster ones are capped"
        )
    );
    // without the clip on the whole box
    h.state_mut().document_mut().shared.clip = false;
    settle(&mut h);
    let drawn = arrows(&h);
    assert!(drawn.iter().any(|a| (a.at.z - 40.0).abs() < 1e-3));
    assert!(
        drawn
            .iter()
            .all(|a| (a.at.z - 20.0).abs() > 1e-3 || a.normal.z.abs() < 0.5)
    );
}

#[test]
fn flow_lines_run_through_the_cells() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    h.get_by_role_and_label(Role::Switch, "Flow lines").click();
    settle(&mut h);
    let segments: Vec<_> = h
        .state()
        .lines_drawn()
        .iter()
        .flat_map(|l| l.segments.to_vec())
        .collect();
    assert!(segments.len() > 50, "the lines: {}", segments.len());
    for s in &segments {
        // in the slice's plane, inside the box, along the cell's velocity
        assert!((s.a.z - 20.0).abs() < 1e-3 && (s.b.z - 20.0).abs() < 1e-3);
        for p in [s.a, s.b] {
            assert!(
                p.min_element() >= -1e-3 && p.max_element() <= 40.0 + 1e-3,
                "{s:?}"
            );
        }
        assert!((s.value - 5.0).abs() < 1e-3, "valued by the speed: {s:?}");
        let d = (s.b - s.a).normalize();
        if s.a.x.max(s.b.x) < 19.0 {
            assert!(d.dot(glam::Vec3::X).abs() > 0.999, "along x: {s:?}");
        } else if s.a.x.min(s.b.x) > 21.0 {
            assert!(d.dot(glam::Vec3::Y).abs() > 0.999, "along y: {s:?}");
        }
    }
    // in 3D, traced through the cells from the slice
    h.state_mut().set_all_3d();
    settle(&mut h);
    assert!(!h.state().lines_drawn().is_empty(), "the lines in 3D");
}

/// Where world point `p` (um) lies on panel `index` of `h`.
fn on_panel(h: &Harness<'static, StudioApp>, index: usize, p: [f32; 3]) -> egui::Pos2 {
    let rect = h.state().panel_chrome(index).expect("the panel").panel;
    let camera = h.state().camera(index);
    let clip = camera.view_proj(rect.width() / rect.height()) * glam::Vec3::from(p).extend(1.0);
    let ndc = clip.truncate() / clip.w;
    egui::pos2(
        rect.min.x + (ndc.x + 1.0) * 0.5 * rect.width(),
        rect.min.y + (1.0 - ndc.y) * 0.5 * rect.height(),
    )
}

/// With the pointer at `at`, the vessel the probe reads once it reads `want` (none: no vessel
/// rows; false: no vessel here).
fn probed_vessel(h: &mut Harness<'static, StudioApp>, at: egui::Pos2, want: serde_json::Value) {
    h.hover_at(at);
    let start = Instant::now();
    loop {
        h.step();
        let probe = h.state().report()["probe"].clone();
        if probe["vessel"] == want {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "not {want}: {probe}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn vessel_tubes_of_a_result4_store_draw() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    // the trees are drawn in 3D only
    assert!(h.query_by_label("Show the tree A").is_none());
    assert_eq!(h.state().tubes_drawn(), 0);
    h.state_mut().set_all_3d();
    // the whole mesh, uncut: the trees above the slice drawn too
    h.state_mut().document_mut().shared.clip = false;
    settle(&mut h);
    h.get_by_label("Show the tree A");
    h.get_by_label("Show the tree V");
    assert!(h.state().tubes_drawn() > 0, "the tubes");
    // the mesh hidden: the tubes are what the pointer finds, and the probe names them (its
    // switch scrolled into the inspector's view first)
    h.get_by_label("Show mesh").scroll_to_me();
    settle(&mut h);
    h.get_by_label("Show mesh").click();
    settle(&mut h);
    let at = on_panel(&h, 0, [20.0, 15.0, 30.0]);
    probed_vessel(&mut h, at, json!({ "tree": "A", "radius": 3.0 }));
    assert!(h.query_by_label("Vessel").is_some());
    assert!(h.query_by_label("radius").is_some(), "the vessel's rows");
    let at = on_panel(&h, 0, [20.0, 30.0, 30.0]);
    probed_vessel(&mut h, at, json!({ "tree": "V", "radius": 2.0 }));
    // the tree hidden: the pointer on its tube finds no vessel there
    h.get_by_label("Show the tree V").click();
    settle(&mut h);
    assert_eq!(
        h.state().document().shared.trees,
        Some(vec!["A".to_owned()]),
        "the tree A shown alone"
    );
    let at = on_panel(&h, 0, [20.0, 30.0, 30.0]);
    h.hover_at(at);
    settle(&mut h);
    assert_ne!(
        h.state().report()["probe"]["vessel"],
        json!({ "tree": "V", "radius": 2.0 }),
        "no tube of the tree V"
    );
    assert_eq!(h.state().tubes_drawn(), 1);
    h.state_mut().document_mut().panels[0].settings.vessel_style = voxstrata_doc::VesselStyle::Off;
    settle(&mut h);
    assert_eq!(h.state().tubes_drawn(), 0, "no tubes once off");
    // by lumen: a result/4 store keeps no concentrations in the lumen, so it is not offered
    h.state_mut().document_mut().panels[0].settings.vessel_style =
        voxstrata_doc::VesselStyle::Tubes;
    settle(&mut h);
    assert!(
        h.get_by_label("By lumen").accesskit_node().is_disabled(),
        "nothing in the lumen to colour by"
    );
    h.get_by_label("By lumen").hover();
    settle(&mut h);
    assert!(
        has_text(
            &h,
            "This store keeps no concentrations in the vessels: they are coloured by tree"
        ),
        "why not by lumen"
    );
}

/// Why the switch `label` of the first panel is off, as its hover tells.
fn says_why_off(h: &mut Harness<'static, StudioApp>, label: &str, why: &str) {
    let switch = h.get_by_role_and_label(Role::Switch, label);
    assert!(switch.accesskit_node().is_disabled(), "{label} is off");
    switch.hover();
    settle(h);
    assert!(has_text(h, why), "{label} says why it is off: {why:?}");
}

#[test]
fn a_volume_view_says_where_the_arrows_are() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    h.state_mut().set_all_3d();
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Volume;
    settle(&mut h);
    says_why_off(
        &mut h,
        "Flow arrows",
        "The volume view draws no arrows: the cutaway and the 2D slice do.",
    );
}

#[test]
fn a_still_fluid_on_a_mesh_says_it_draws_no_flow() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("still.zarr");
    Result4Builder::cubes([N; 3], H, &[0.0])
        .field("glucose", |_, _| 1.0)
        .flow(pressure, |_| [0.0; 3])
        .write(&path);
    let mut h = opened(&path);
    settle(&mut h);
    says_why_off(
        &mut h,
        "Flow arrows",
        "The fluid velocity is zero throughout the mesh: no flow is drawn.",
    );
}

#[test]
fn totals_of_a_result4_store_plot_in_mol() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    assert_eq!(
        h.state().totals_shown(),
        vec![('A', "glucose amount".to_owned())]
    );
    h.get_by_label("A glucose amount: 1.00\u{a0}fmol");
    h.state_mut().set_time(1);
    settle(&mut h);
    h.get_by_label("A glucose amount: 1.50\u{a0}fmol");
    // the others to choose, by their group
    h.get_by_role_and_label(Role::Button, "Choose").click();
    settle(&mut h);
    h.get_by_role_and_label(Role::CheckBox, "glucose in through portal")
        .click();
    settle(&mut h);
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert_eq!(h.state().totals_lanes(), 2, "a lane for the rates");
    h.get_by_label("B glucose in through portal: 8.00\u{a0}amol/s");
}

#[test]
fn about_this_run_of_a_result4_store_lists_its_record() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    settle(&mut h);
    for text in [
        "Simulation",
        "perfused.study.json",
        "perfused.scene.json",
        "Run",
        "2026-12-12 12:08:31 UTC",
        "6 min 06 s",
        "16",
        "ptscotch",
        "Runtimes",
        "transport",
        "Engine",
        "0.3.0",
        "8f0ee8b8a1b2",
        "0.80.0",
        "Solver",
        "0.0001",
        "-ksp_type gmres",
        "Settings",
    ] {
        assert!(has_text(&h, text), "the record shows {text:?}");
    }
    // a section the record lacks
    assert!(has_text(&h, "Not recorded."), "the mesher is not recorded");
}

/// Whether a text of `h` contains `part`.
fn has_text_with(h: &Harness<'static, StudioApp>, part: &str) -> bool {
    h.query_all_by(|n| {
        n.label().is_some_and(|l| l.contains(part)) || n.value().is_some_and(|v| v.contains(part))
    })
    .next()
    .is_some()
}

/// Change the record of the run of the store at `path` on disk, as the engine writes it.
fn rewrite_run(path: &Path, change: impl FnOnce(&mut serde_json::Value)) {
    let file = path.join("run").join("zarr.json");
    let mut group: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    change(&mut group["attributes"]);
    std::fs::write(&file, serde_json::to_string(&group).unwrap()).unwrap();
}

/// Step `h` until `done` holds, at most a minute.
fn until(
    h: &mut Harness<'static, StudioApp>,
    what: &str,
    done: impl Fn(&Harness<'static, StudioApp>) -> bool,
) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed() < Duration::from_secs(60), "{what}");
        common::step(h);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Date the last output of the store at `path` (its root attributes last written) `utc`
/// (`12:10:31`, of 2026-12-12), as the engine raises `written` at each output time.
fn last_output_at(path: &Path, utc: &str) {
    let clock: Vec<u64> = utc.split(':').map(|n| n.parse().unwrap()).collect();
    // 2026-12-12T00:00:00Z
    let s = 1_797_033_600 + clock[0] * 3600 + clock[1] * 60 + clock[2];
    std::fs::File::options()
        .write(true)
        .open(path.join("zarr.json"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(s))
        .unwrap();
}

#[test]
fn about_this_run_follows_a_run_still_being_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = store(dir.path());
    rewrite_run(&path, |run| {
        run.as_object_mut().unwrap().remove("finished");
    });
    last_output_at(&path, "12:10:31");
    let mut h = opened(&path);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    // (a run not finished is read again while shown: the window does not rest)
    until(&mut h, "the record shows", |h| {
        has_text(h, "no end recorded")
    });
    assert!(has_text(&h, "Not final: the run has not recorded its end."));
    // the wall time up to its last output, said to be so; never a time which grows by itself
    assert!(has_text(&h, "2026-12-12 12:10:31 UTC"), "the last output");
    assert!(has_text(&h, "2 min 00 s up to the last output"));
    assert!(!has_text_with(&h, "so far"));
    // another output: followed without opening it again
    last_output_at(&path, "12:12:31");
    until(&mut h, "the next output shows", |h| {
        has_text(h, "4 min 00 s up to the last output")
    });
    // the run finishes after its last output: the dialog shows it without being opened again
    rewrite_run(&path, |run| {
        run["finished"] = json!("2026-12-12T12:14:37Z");
    });
    until(&mut h, "the end of the run shows", |h| {
        has_text(h, "6 min 06 s")
    });
    assert!(has_text(&h, "2026-12-12 12:14:37 UTC"));
    assert!(!has_text(
        &h,
        "Not final: the run has not recorded its end."
    ));
    assert!(
        !has_text(&h, "2026-12-12 12:12:31 UTC"),
        "no last output once ended"
    );
    let reads = h.state().record_reads();
    for _ in 0..40 {
        h.step();
    }
    assert_eq!(
        h.state().record_reads(),
        reads,
        "a finished run is not read again"
    );
}

#[test]
fn a_run_which_stopped_without_an_end_is_read_less_and_less_often() {
    let dir = tempfile::tempdir().unwrap();
    let path = store(dir.path());
    rewrite_run(&path, |run| {
        run.as_object_mut().unwrap().remove("finished");
    });
    last_output_at(&path, "12:10:31");
    let mut h = opened(&path);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    until(&mut h, "the record shows", |h| {
        has_text(h, "no end recorded")
    });
    let first = h.state().record_reads();
    // a minute of the window's clock: read again after 1, 2, 4, ... s while nothing changes, not
    // each second
    let clock = |h: &Harness<'static, StudioApp>| h.ctx.input(|i| i.time);
    let minute = clock(&h) + 60.0;
    while clock(&h) < minute {
        common::step(&mut h);
        std::thread::sleep(Duration::from_millis(5));
    }
    let reads = h.state().record_reads() - first;
    assert!(
        (3..=7).contains(&reads),
        "read again {reads} times in a minute"
    );
    // what it says stays: the time up to its last output, not one which grows
    assert!(has_text(&h, "2 min 00 s up to the last output"));
}

#[test]
fn a_record_read_again_in_vain_stays_shown() {
    let dir = tempfile::tempdir().unwrap();
    let path = store(dir.path());
    rewrite_run(&path, |run| {
        run.as_object_mut().unwrap().remove("finished");
    });
    let mut h = opened(&path);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    until(&mut h, "the record shows", |h| {
        has_text(h, "perfused.study.json")
    });
    // the engine's write races the read: the record shown stays, the failure is said in it
    std::fs::write(path.join("run").join("zarr.json"), "{").unwrap();
    until(&mut h, "the failed read is said", |h| {
        has_text_with(h, "Studio could not read the record again")
    });
    assert!(has_text(&h, "perfused.study.json"), "the record stays");
    assert!(
        !has_text_with(&h, "Studio could not read the record of the run"),
        "no toast"
    );
}

#[test]
fn a_record_which_cannot_be_read_is_said_in_a_toast() {
    let dir = tempfile::tempdir().unwrap();
    let path = store(dir.path());
    std::fs::write(path.join("run").join("zarr.json"), "{").unwrap();
    let mut h = opened(&path);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    until(&mut h, "the toast", |h| {
        has_text_with(h, "Studio could not read the record of the run:")
    });
    assert!(!has_text(&h, "perfused.study.json"), "no dialog");
}

#[test]
fn a_result4_property_tells_its_description() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = opened(&store(dir.path()));
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Add a variable")
        .click();
    settle(&mut h);
    let add = h.get_by_label("Add mesh.volume");
    // the variable menu says what it is on hover
    add.hover();
    settle(&mut h);
    assert!(has_text(&h, "What mesh.volume is."), "its description");
    h.get_by_label("Add mesh.volume").click();
    settle(&mut h);
    assert!(has_text(&h, "property · µm³ · the same at every time"));
}

/// A message to the worker and where its answer goes.
type Call = (Vec<u8>, Sender<Result<Vec<u8>, String>>);

/// The worker's inbox.
static WORKER: OnceLock<Mutex<Sender<Call>>> = OnceLock::new();

/// The window's link to the worker.
fn ask(request: Vec<u8>) -> Answered {
    let (reply, answer) = channel();
    if let Some(worker) = WORKER.get() {
        let _ = worker.lock().unwrap().send((request, reply));
    }
    Box::pin(async move { answer.recv().map_err(|_| "no mesh worker".to_owned())? })
}

/// A worker on a thread of its own holding the store at `path` once the window opens it.
fn start_worker(path: PathBuf) {
    let (inbox, calls) = channel::<Call>();
    assert!(WORKER.set(Mutex::new(inbox)).is_ok(), "one worker");
    std::thread::spawn(move || {
        let mut server: Option<MeshServer> = None;
        for (bytes, reply) in calls {
            let answer = match decode::<ToMesh>(&bytes).unwrap() {
                ToMesh::Open { .. } => {
                    let store =
                        pollster::block_on(Result4Store::open(Arc::new(FsStore::new(&path))))
                            .unwrap();
                    let held = pollster::block_on(MeshServer::new(Arc::new(store), None));
                    let state = held.state();
                    server = Some(held);
                    FromMesh::Opened(Ok(state))
                }
                request => pollster::block_on(server.as_ref().unwrap().answer(request)),
            };
            let _ = reply.send(Ok(encode(&answer)));
        }
    });
}

#[test]
fn a_mesh_worker_makes_the_perfusion_and_tells_the_trees_the_totals_and_the_record() {
    let dir = tempfile::tempdir().unwrap();
    start_worker(store(dir.path()));
    let work = voxstrata_pipeline::mesh::mesh_work_here();
    let remote = pollster::block_on(RemoteMesh::open("perfused.zarr", None, ask)).unwrap();
    let dataset =
        Dataset::of_remote_mesh("perfused".to_owned(), Arc::new(remote), Some("glucose")).unwrap();
    let mut h = window(dataset);
    h.state_mut().keep_drawn();
    settle(&mut h);
    {
        let settings = &mut h.state_mut().document_mut().panels[0].settings;
        settings.pressure_lines = true;
        settings.arrows = true;
        settings.flow_lines = true;
    }
    settle(&mut h);
    assert!(
        !h.state().lines_drawn().is_empty(),
        "the pressure and flow lines"
    );
    assert!(!arrows(&h).is_empty(), "the arrows");
    h.get_by_label("A glucose amount: 1.00\u{a0}fmol");
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    settle(&mut h);
    assert!(has_text(&h, "perfused.study.json"), "the record");
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    let doc = h.state_mut().document_mut();
    doc.panels[0].settings.view = ViewKind::ThreeD;
    settle(&mut h);
    assert!(h.state().tubes_drawn() > 0, "the tubes");
    assert_eq!(
        voxstrata_pipeline::mesh::mesh_work_here(),
        work,
        "no work on the mesh on the window's thread"
    );
}

/// Playback of a mesh store: in 2D, on a slice of a 3D mesh, and in its cutaway, each output
/// time is shown at the speed, its values drawn, until the first comes again.
#[test]
fn a_mesh_store_plays_through_its_times() {
    let dir = tempfile::tempdir().unwrap();
    let times = [0.0, 1.0, 2.0, 3.0];
    let cubes = dir.path().join("cubes.zarr");
    Result4Builder::cubes([N; 3], H, &times)
        .field("glucose", |t, p| p[0] + 10.0 * f64::from(t))
        .write(&cubes);
    let squares = dir.path().join("squares.zarr");
    Result4Builder::squares([N; 2], H, &times)
        .field("glucose", |t, p| p[0] + 10.0 * f64::from(t))
        .write(&squares);
    for (path, view) in [(&squares, "2d"), (&cubes, "2d"), (&cubes, "3d")] {
        let link = format!("?store={}&p1.view={view}&time=0&speed=5", path.display());
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_max_steps(64)
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_eframe(move |cc| StudioApp::open_link(cc, &link).expect("the window"));
        settle(&mut h);
        assert_eq!(h.state().time(), 0);
        h.get_by_role_and_label(Role::Button, "Play").click();
        let start = Instant::now();
        let mut seen = vec![0];
        while seen.len() < 6 {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{} in {view}: only the times {seen:?} were shown",
                path.display()
            );
            h.step();
            let t = h.state().time();
            if seen.last() != Some(&t) {
                seen.push(t);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(seen, [0, 1, 2, 3, 0, 1], "{view}");
    }
}

/// Playback of a store still being written, voxels or a mesh, in each view: it holds at the last
/// time written, whose picture stays, and goes on once the next is written.
#[test]
fn playback_holds_at_the_last_time_written_and_goes_on_with_the_run() {
    let dir = tempfile::tempdir().unwrap();
    let times = [0.0, 1.0, 2.0, 3.0];
    let field = |t: u32, p: [f64; 3]| p[0] + 10.0 * f64::from(t);
    let cubes = dir.path().join("cubes.zarr");
    let squares = dir.path().join("squares.zarr");
    let voxels = dir.path().join("voxels.zarr");
    let write = |path: &Path, n: u32| {
        if path == cubes {
            Result4Builder::cubes([N; 3], H, &times)
                .field("glucose", field)
                .written(n)
                .write(path);
        } else if path == squares {
            Result4Builder::squares([N; 2], H, &times)
                .field("glucose", field)
                .written(n)
                .write(path);
        } else {
            voxstrata_io::testing::Result5Builder::new([12, 12, 12], 5.0, &times)
                .field("glucose", "mM", |t, _, _, x| x as f32 + 10.0 * t as f32)
                .written(n)
                .write(path);
        }
    };
    for (path, view) in [
        (&voxels, "2d"),
        (&voxels, "3d"),
        (&squares, "2d"),
        (&cubes, "2d"),
        (&cubes, "3d"),
        (&cubes, "3d&p1.mode=iso"),
        (&cubes, "3d&p1.mode=volume"),
    ] {
        write(path, 2);
        let what = format!("{} in {view}", path.display());
        let link = format!("?store={}&p1.view={view}&time=0&speed=10", path.display());
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .with_max_steps(64)
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_eframe(move |cc| StudioApp::open_link(cc, &link).expect("the window"));
        settle(&mut h);
        h.get_by_role_and_label(Role::Button, "Play").click();
        let mut seen = vec![0];
        let mut play = |h: &mut Harness<'static, StudioApp>, until: u32, wait: Duration| {
            let start = Instant::now();
            while start.elapsed() < wait && seen.last() != Some(&until) {
                h.step();
                let t = h.state().time() as u32;
                if seen.last() != Some(&t) {
                    seen.push(t);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            seen.clone()
        };
        assert_eq!(play(&mut h, 1, Duration::from_secs(30)), [0, 1], "{what}");
        // ten beats of playback
        assert_eq!(
            play(&mut h, u32::MAX, Duration::from_secs(1)),
            [0, 1],
            "{what}: held at the last time written"
        );
        assert!(
            !has_text(&h, "Not written at this time."),
            "{what}: the picture stays"
        );
        write(path, 4);
        h.state_mut().refresh();
        assert_eq!(
            play(&mut h, 3, Duration::from_secs(30)),
            [0, 1, 2, 3],
            "{what}: goes on once written"
        );
    }
}

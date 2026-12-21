//! The vessel trees of a store in the 3D view: a box with its swatch per tree, their opacity,
//! whole trees; per panel tubes, lines or off, by lumen or by tree; nothing for a store without
//! trees.

mod common;

use common::settle;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;
use voxstrata_io::testing::{Result5Builder, VesselSpec};
use voxstrata_studio::{Dataset, StudioApp};

/// A 40 x 24 x 16 store of 5 um voxels from (10, 20, 30) um, two times, the field glucose;
/// with `trees`, three pieces of an arterial and a venous tree across it at mid-height, their
/// lumen without a tissue value and with glucose of its own.
fn store(trees: bool) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trees.zarr");
    // the lumen of the pieces (as a run's store) holds no tissue value
    let lumen = move |z: u32, y: u32, x: u32| {
        let c = |v: u32, origin: f32| origin + (v as f32 + 0.5) * 5.0;
        let (px, py, pz) = (c(x, 10.0), c(y, 20.0), c(z, 30.0));
        trees
            && (20.0..=200.0).contains(&px)
            && [(100.0, 6.0), (50.0, 5.0)]
                .iter()
                .any(|&(ay, r)| (py - ay).hypot(pz - 70.0) <= r)
    };
    let mut builder = Result5Builder::new([40, 24, 16], 5.0, &[0.0, 1.0]).field(
        "glucose",
        "mM",
        move |t, z, y, x| {
            if lumen(z, y, x) {
                f32::NAN
            } else {
                (t + x + y + z) as f32 / 10.0
            }
        },
    );
    if trees {
        builder = builder.vessels(VesselSpec {
            start: vec![
                [20.0, 100.0, 70.0],
                [110.0, 100.0, 70.0],
                [20.0, 50.0, 70.0],
            ],
            end: vec![
                [110.0, 100.0, 70.0],
                [200.0, 100.0, 70.0],
                [200.0, 50.0, 70.0],
            ],
            radius: vec![6.0, 6.0, 5.0],
            tree: vec![0, 0, 1],
            flow: vec![1.0, 1.0, -1.0],
            trees: vec!["A".into(), "V".into()],
            lumen: vec![(
                "glucose".into(),
                vec![vec![4.0, 5.5, 2.0], vec![5.0, 6.5, 3.0]],
            )],
        });
    }
    builder.write(&path);
    (dir, path)
}

fn harness_of(path: &std::path::Path) -> Harness<'static, StudioApp> {
    let path = path.to_owned();
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&path, None).expect("the store opens");
            StudioApp::new(cc, dataset).expect("the window")
        })
}

fn in_3d(h: &mut Harness<'static, StudioApp>) {
    h.get_by_role_and_label(Role::Button, "Show all panels in 3D")
        .click();
    settle(h);
}

#[test]
fn a_result_without_vessel_trees_has_no_controls() {
    let (_dir, path) = store(false);
    let mut h = harness_of(&path);
    settle(&mut h);
    in_3d(&mut h);
    assert!(h.query_by_label("Vessel trees").is_none());
    assert!(h.query_by_label("Vessel opacity").is_none());
    assert_eq!(h.state().tubes_drawn(), 0);
}

#[test]
fn the_trees_are_shown_hidden_and_drawn_as_the_panel_says() {
    let (_dir, path) = store(true);
    let mut h = harness_of(&path);
    settle(&mut h);
    // the 2D view draws no tubes and offers no trees
    assert!(h.query_by_label("Vessel trees").is_none());
    in_3d(&mut h);
    assert!(h.query_by_label("Vessel trees").is_some());
    assert_eq!(h.state().tubes_drawn(), 1);
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.step();
    let mut results = egui_kittest::SnapshotResults::new();
    results.add(common::try_snapshot(&mut h, "studio_vessels"));
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
    // the lumen's values of the time shown arrived
    assert_eq!(h.state().tube_values(), Some(vec![4.0, 5.5, 2.0]));
    h.get_by_label("Show the tree A").click();
    settle(&mut h);
    assert_eq!(
        h.state().document().shared.trees,
        Some(vec!["V".to_owned()])
    );
    h.get_by_label("Whole trees").click();
    settle(&mut h);
    assert!(h.state().document().shared.whole_trees);
    h.get_by_label("Lines").click();
    settle(&mut h);
    assert_eq!(
        h.state().document().panels[0].settings.vessel_style,
        voxstrata_doc::VesselStyle::Lines
    );
    h.get_by_label("By tree").click();
    settle(&mut h);
    assert_eq!(
        h.state().document().panels[0].settings.vessel_colour,
        voxstrata_doc::VesselColour::Tree
    );
    // the next time's lumen
    h.state_mut().set_time(1);
    settle(&mut h);
    assert_eq!(h.state().tube_values(), Some(vec![5.0, 6.5, 3.0]));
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
fn probed_vessel(
    h: &mut Harness<'static, StudioApp>,
    at: egui::Pos2,
    want: serde_json::Value,
) -> serde_json::Value {
    h.hover_at(at);
    let start = std::time::Instant::now();
    loop {
        h.step();
        let probe = h.state().report()["probe"].clone();
        if probe["vessel"] == want {
            return probe["vessel"].clone();
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "not {want}: {probe}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn the_probe_names_the_vessel_under_the_pointer() {
    let (_dir, path) = store(true);
    let mut h = harness_of(&path);
    settle(&mut h);
    in_3d(&mut h);
    // the field hidden: the tubes are what the pointer finds
    h.get_by_label("Show volume").click();
    settle(&mut h);
    let at = on_panel(&h, 0, [65.0, 100.0, 70.0]);
    probed_vessel(&mut h, at, json!({ "tree": "A", "radius": 6.0 }));
    assert!(h.query_by_label("Vessel").is_some());
    assert!(h.query_by_label("radius").is_some(), "the vessel's rows");
    let at = on_panel(&h, 0, [150.0, 50.0, 70.0]);
    probed_vessel(&mut h, at, json!({ "tree": "V", "radius": 5.0 }));
    // the field shown again: away from the tubes, no vessel there
    h.get_by_label("Show volume").click();
    settle(&mut h);
    // between the tubes, on the field
    let between = on_panel(&h, 0, [110.0, 75.0, 70.0]);
    probed_vessel(&mut h, between, json!(false));
    assert!(h.query_by_label("No vessel here").is_some());
}

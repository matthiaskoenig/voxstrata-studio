//! A store's flow in the window: the Lines section offers the pressure lines, the flow arrows,
//! their opacity and the flow lines; the Vectors take the flow's place; a store without flow has
//! none of them.

mod common;

use common::{assert_apart, settle};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use voxstrata_doc::{Mode3d, Side};
use voxstrata_io::testing::Result5Builder;
use voxstrata_studio::{Dataset, StudioApp};

/// A 40 x 32 x 8 store of 5 um voxels, glucose, the pressure falling along x, the velocity along
/// it swirling about the middle, two times; with `flow` false glucose alone.
fn store(flow: bool) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flow.zarr");
    let mut b =
        Result5Builder::new([40, 32, 8], 5.0, &[0.0, 1.0])
            .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0);
    if flow {
        b = b
            .field("pressure", "Pa", |_, _, _, x| 1000.0 - 20.0 * x as f32)
            .field("velocity_x", "um/s", |_, _, y, _| {
                1.0 + 0.2 * (y as f32 - 16.0)
            })
            .field("velocity_y", "um/s", |_, _, _, x| 0.1 * (x as f32 - 20.0))
            .field("velocity_z", "um/s", |_, _, _, _| 0.0);
    }
    b.write(&path);
    (dir, path)
}

fn harness_of(path: &std::path::Path) -> Harness<'static, StudioApp> {
    let path = path.to_owned();
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&path, Some("glucose")).expect("the store opens");
            StudioApp::new(cc, dataset).expect("the window")
        })
}

#[test]
fn a_store_without_flow_has_no_lines_section() {
    let (_dir, path) = store(false);
    let mut h = harness_of(&path);
    settle(&mut h);
    assert!(h.query_by_label("Pressure lines").is_none());
    assert!(h.query_by_label("Vectors").is_none());
}

#[test]
fn pressure_lines_and_flow_arrows_draw_on_the_slice() {
    let (_dir, path) = store(true);
    let mut h = harness_of(&path);
    settle(&mut h);
    assert_eq!(h.state().flow_drawn(), [0, 0]);
    h.get_by_role_and_label(Role::Switch, "Pressure lines")
        .click();
    settle(&mut h);
    let [lines, _] = h.state().flow_drawn();
    assert!(lines > 0, "the pressure lines");
    // the arrows' opacity waits for the arrows
    assert!(
        h.get_by_label("Arrows opacity")
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_role_and_label(Role::Switch, "Flow arrows").click();
    settle(&mut h);
    let [_, arrows] = h.state().flow_drawn();
    assert!(arrows > 0, "the flow arrows");
    // the arrows' scale, said on the panel by the speeds' bar: full length from the speed 95 %
    // of the slice's arrows do not exceed, the faster capped there
    let legend = h.state().flow_legend(0).expect("the flow's legend");
    let caption = legend.arrows.expect("the arrows' scale");
    assert!(
        caption.starts_with("Arrows full length from ")
            && caption.ends_with(
                "\u{a0}µm/s\n(95\u{a0}% of the slice's are not faster);\nfaster ones are capped"
            ),
        "{caption}"
    );
    assert!(h.query_by_label(&caption).is_some(), "shown: {caption}");
    let notes = legend.speed.expect("the speeds' colour bar").notes;
    assert!(
        notes.iter().any(|n| n.starts_with("Arrows one every ")
            && n.ends_with(
                " on the slice; their length grows with the log of the speed in its plane"
            )),
        "{notes:?}"
    );
    assert!(
        !h.get_by_label("Arrows opacity")
            .accesskit_node()
            .is_disabled()
    );
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.step();
    let mut results = SnapshotResults::new();
    // the arrows' and lines' antialiased edges differ by a level or two between software
    // rasterizers (llvmpipe of another LLVM): a threshold of 2 rather than 0.6
    results.add(common::try_snapshot_options(
        &mut h,
        "studio_flow",
        &egui_kittest::SnapshotOptions::new().threshold(2.0),
    ));
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
    // the Vectors take the bar's flow's place
    h.get_by_label("Vectors").click();
    settle(&mut h);
    h.get_by_label("Fluid velocity").click();
    settle(&mut h);
    assert!(h.get_by_label("Flow arrows").accesskit_node().is_disabled());
    let [_, arrows] = h.state().flow_drawn();
    assert!(arrows > 0, "the velocity's arrows");
    // in 3D its lines, from the slice through the bricks
    h.get_by_role_and_label(Role::Button, "Show all panels in 3D")
        .click();
    settle(&mut h);
    let [lines, arrows] = h.state().flow_drawn();
    assert_eq!(arrows, 0);
    assert!(lines > 0, "the velocity's lines in 3D");
}

#[test]
fn the_flow_legend_keeps_clear_of_the_slice_and_its_arrows() {
    let (_dir, path) = store(true);
    for width in [640.0, 760.0, 1024.0, 1280.0] {
        let p = path.clone();
        let mut h = Harness::builder()
            .with_size([width, 800.0])
            .with_max_steps(64)
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_eframe(move |cc| {
                let dataset = Dataset::open(&p, Some("glucose")).expect("the store opens");
                StudioApp::new(cc, dataset).expect("the window")
            });
        settle(&mut h);
        h.state_mut().show_variables(&["glucose"]);
        settle(&mut h);
        h.state_mut().document_mut().panels[0].settings.arrows = true;
        settle(&mut h);
        assert!(h.state().flow_drawn()[1] > 0, "the flow arrows");
        let chrome = h.state().panel_chrome(0).expect("the panel's chrome");
        assert!(
            chrome.panel.width() <= 360.0 || chrome.overlays.iter().any(|(k, _)| *k == "br"),
            "the flow's legend at {width} pt"
        );
        assert_apart(&h, 0, &format!("the flow at {width} pt"));
    }
}

#[test]
fn the_scale_bar_is_centred_on_the_slice() {
    let (_dir, path) = store(true);
    let mut h = harness_of(&path);
    settle(&mut h);
    // the flow's legend makes the overlays at the bottom differ in width
    h.state_mut().document_mut().panels[0].settings.arrows = true;
    settle(&mut h);
    let chrome = h.state().panel_chrome(0).expect("the panel's chrome");
    let (bar, slice) = (
        chrome.scale_bar.expect("a scale bar"),
        chrome.slice.expect("a slice"),
    );
    assert!(
        (bar.center().x - slice.center().x).abs() <= 1.0,
        "the bar at {}, the slice at {}",
        bar.center().x,
        slice.center().x
    );
    assert_apart(&h, 0, "the bar centred");
}

/// The cutaway of the store with its flow, its low part along z kept up to z = 50 um (of 30 to
/// 70); the
/// lines and arrows drawn kept for the test.
fn cutaway_of(path: &std::path::Path) -> Harness<'static, StudioApp> {
    let mut h = harness_of(path);
    h.state_mut().keep_drawn();
    settle(&mut h);
    h.state_mut().show_variables(&["glucose"]);
    h.state_mut().set_all_3d();
    let doc = h.state_mut().document_mut();
    doc.panels[0].settings.mode = Mode3d::Cutaway;
    doc.panels[0].settings.pressure_lines = true;
    doc.panels[0].settings.arrows = true;
    doc.shared.clip = true;
    doc.shared.side = Side::Low;
    doc.shared.slice.position_um[2] = Some(50.0);
    settle(&mut h);
    h
}

#[test]
fn a_cutaway_draws_its_flow_on_every_face() {
    let (_dir, path) = store(true);
    let mut h = cutaway_of(&path);
    let cut = 50.0;
    let lines: Vec<_> = h
        .state()
        .lines_drawn()
        .iter()
        .flat_map(|l| l.segments.to_vec())
        .collect();
    let arrows = h.state().arrows_drawn();
    let near = |a: f32, b: f32| (a - b).abs() < 1e-2;
    for (face, k, at) in [
        ("the front", 1, 20.0),
        ("the back", 1, 180.0),
        ("the bottom", 2, 30.0),
        ("the cut", 2, cut),
    ] {
        assert!(
            lines.iter().any(|s| near(s.a[k], at) && near(s.b[k], at)),
            "pressure lines on {face}"
        );
        assert!(
            arrows
                .iter()
                .any(|a| near(a.at[k], at) && a.normal[k].abs() > 0.99),
            "arrows on {face}"
        );
    }
    // only of the part kept, and the lines of a side up to the cut
    assert!(lines.iter().all(|s| s.a.z.max(s.b.z) <= cut + 1e-2));
    assert!(arrows.iter().all(|a| a.at.z <= cut + 1e-2));
    let top = lines
        .iter()
        .filter(|s| near(s.a.y, 20.0) && near(s.b.y, 20.0))
        .map(|s| s.a.z.max(s.b.z))
        .fold(0.0, f32::max);
    assert!(near(top, cut), "up to the cut: {top} of {cut}");
    let mut results = SnapshotResults::new();
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.step();
    results.add(common::try_snapshot_options(
        &mut h,
        "studio_flow_3d",
        &egui_kittest::SnapshotOptions::new().threshold(2.0),
    ));
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

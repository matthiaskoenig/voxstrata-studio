//! Studio's exports go through voxstrata-batch: a picture of the document is the picture the
//! window shows.

mod common;

use common::settle;
use egui_kittest::Harness;
use voxstrata_io::testing::Result5Builder;
use voxstrata_studio::{Dataset, StudioApp};

fn store() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.zarr");
    Result5Builder::new([48, 40, 16], 5.0, &[0.0, 1.0, 2.0])
        .field("glucose", "mM", |t, z, y, x| {
            ((x as f32 * 0.3).sin() + (y as f32 * 0.2).cos() + z as f32 * 0.05 + t as f32) / 4.0
        })
        .write(&path);
    (dir, path)
}

#[test]
fn render_writes_the_picture_studio_shows() {
    let (_dir, path) = store();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::new(cc, Dataset::open(&path, Some("glucose")).unwrap()).unwrap()
        });
    h.state_mut().set_time(1);
    settle(&mut h);
    let shown = h.state_mut().capture_panel(0).expect("the panel's picture");
    let size = [shown.width(), shown.height()];
    let exported = h.state_mut().export_picture(size).expect("the export");
    assert_eq!(
        (exported.width(), exported.height()),
        (shown.width(), shown.height())
    );
    let differ = shown
        .pixels()
        .zip(exported.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(
        differ, 0,
        "the export differs from the window in {differ} pixels"
    );
}

#[test]
fn the_export_command_saves_the_picture_and_says_where() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let (dir, path) = store();
    let export_dir = dir.path().to_owned();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::new(cc, Dataset::open(&path, Some("glucose")).unwrap())
                .unwrap()
                .with_export_dir(export_dir)
        });
    h.state_mut().set_time(0);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Search commands")
        .click();
    settle(&mut h);
    h.get_by_role(Role::TextInput).type_text("Export picture");
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    let png = dir.path().join("run-t0.png");
    let start = std::time::Instant::now();
    while h.query_by_label_contains("Saved ").is_none() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "no export was said"
        );
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let picture = image::open(&png).expect("the picture written");
    assert!(picture.width() > 400 && picture.height() > 300);
}

/// The window of `dataset`.
fn window(dataset: impl FnOnce() -> Dataset + 'static) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset()).expect("the window"))
}

/// Step `h` until `done`, for at most 30 s.
fn until(h: &mut Harness<'static, StudioApp>, what: &str, done: impl Fn(&StudioApp) -> bool) {
    let start = std::time::Instant::now();
    while !done(h.state()) {
        assert!(start.elapsed().as_secs() < 30, "never: {what}");
        common::step(h);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    settle(h);
}

/// The export of `h` at the size of its first panel is the picture that panel shows: at most
/// `off` pixels differ (the shares of pixels an edge covers, drawn twice).
fn exports_what_it_shows(h: &mut Harness<'static, StudioApp>, what: &str, off: usize) {
    h.event(egui::Event::PointerGone);
    settle(h);
    let shown = h.state_mut().capture_panel(0).expect("the panel's picture");
    let size = [shown.width(), shown.height()];
    let exported = h
        .state_mut()
        .export_picture(size)
        .unwrap_or_else(|e| panic!("{what}: the export failed: {e}"));
    assert_eq!(exported.dimensions(), shown.dimensions(), "{what}");
    let differ = shown
        .pixels()
        .zip(exported.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 2))
        .count();
    assert!(
        differ <= off,
        "{what}: the export differs from the window in {differ} pixels"
    );
}

#[test]
fn an_export_hides_what_the_window_hides() {
    use egui_kittest::kittest::Queryable;
    let (_dir, path) = store();
    let mut h = window(move || Dataset::open(&path, Some("glucose")).unwrap());
    settle(&mut h);
    let with_data = h.state_mut().capture_panel(0).expect("the panel's picture");
    h.get_by_label("Show volume").click();
    settle(&mut h);
    let without = h.state_mut().capture_panel(0).expect("the panel's picture");
    assert_ne!(with_data, without, "the data hidden is another picture");
    exports_what_it_shows(&mut h, "the data hidden", 0);
    h.get_by_label("Show bounds").click();
    settle(&mut h);
    exports_what_it_shows(&mut h, "the data and the bounds hidden", 0);
}

#[test]
fn an_export_shows_the_slide_under_the_data() {
    use voxstrata_io::testing::{Result4Builder, SlideBuilder};
    let dir = tempfile::tempdir().unwrap();
    let slide = dir.path().join("marks.zarr");
    SlideBuilder::small()
        .named("marks")
        .sized([400, 400], 0.5, 128, 3)
        .marks(vec![[40, 40], [40, 160]])
        .write(&slide);
    let path = dir.path().join("run").join("result.zarr");
    Result4Builder::squares([4, 4], 25.0, &[0.0])
        .field("glucose", |_, p| p[0] / 100.0)
        .slide(contracts::Slide {
            name: "marks".into(),
            um_per_px: 0.5,
        })
        .write(&path);
    let mut h = window(move || Dataset::open(&path, None).unwrap());
    settle(&mut h);
    let alone = h.state_mut().capture_panel(0).expect("the panel's picture");
    h.state_mut().add_slide(&slide.display().to_string());
    until(&mut h, "the slide shown", |a| a.slide_name().is_some());
    let over = h.state_mut().capture_panel(0).expect("the panel's picture");
    assert_ne!(alone, over, "the slide is a part of the picture");
    exports_what_it_shows(&mut h, "the slide under the data", 0);
}

#[test]
fn an_export_shows_the_geometry_over_the_data_and_alone() {
    use voxstrata_io::testing::{Result4Builder, geometry_fixture};
    // over a result in its frame
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("slide-run").join("result.zarr");
    Result4Builder::squares([16, 16], 32.0, &[0.0, 60.0])
        .moved(|p| [p[0] + 6135.0, p[1] + 2322.0, p[2]])
        .field("glucose", |t, p| f64::from(t) + p[0] / 1000.0)
        .slide(contracts::Slide {
            name: "mouse_apap_281mg_m1_he".into(),
            um_per_px: 0.221_067_757_267_602_5,
        })
        .write(&path);
    let mut h = window(move || Dataset::open(&path, None).unwrap());
    settle(&mut h);
    let alone = h.state_mut().capture_panel(0).expect("the panel's picture");
    h.state_mut().add_geometry(
        &geometry_fixture("geometry-slide-field.zarr")
            .display()
            .to_string(),
    );
    until(&mut h, "the geometry shown", |a| {
        a.geometry_name().is_some()
    });
    let over = h.state_mut().capture_panel(0).expect("the panel's picture");
    assert_ne!(alone, over, "the geometry is a part of the picture");
    exports_what_it_shows(&mut h, "the geometry over the data", 0);
    // alone: over its raster in 2D, and a 3D one whose camera nobody moved
    for name in ["geometry-slide-field.zarr", "geometry-cube-quad.zarr"] {
        let path = geometry_fixture(name);
        let mut h = window(move || Dataset::open(&path, None).unwrap());
        settle(&mut h);
        exports_what_it_shows(&mut h, &format!("{name} alone"), 0);
    }
}

#[test]
fn an_export_shows_the_vessel_trees_of_a_mesh_store() {
    use voxstrata_io::testing::{Result4Builder, VesselSpec};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("perfused.zarr");
    Result4Builder::cubes([4, 4, 4], 10.0, &[0.0, 60.0])
        .field("glucose", |t, p| 1.0 + p[0] / 40.0 + f64::from(t))
        .vessels(VesselSpec {
            // (out of the top of the mesh: whole, they show above its cut)
            start: vec![[5.0, 15.0, 10.0], [5.0, 30.0, 10.0]],
            end: vec![[35.0, 15.0, 70.0], [35.0, 30.0, 70.0]],
            radius: vec![3.0, 2.0],
            tree: vec![0, 1],
            flow: vec![f64::NAN; 2],
            trees: vec!["A".into(), "V".into()],
            lumen: Vec::new(),
        })
        .write(&path);
    let mut h = window(move || Dataset::open(&path, None).unwrap());
    settle(&mut h);
    h.state_mut().document_mut().panels[0].settings.view = voxstrata_doc::ViewKind::ThreeD;
    // (the trees whole: above the cut they show)
    h.state_mut().document_mut().shared.whole_trees = true;
    settle(&mut h);
    assert!(h.state().tubes_drawn() > 0, "the window draws the trees");
    exports_what_it_shows(&mut h, "the trees of a mesh store", 0);
}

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

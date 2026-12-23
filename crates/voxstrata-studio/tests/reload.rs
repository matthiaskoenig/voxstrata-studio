//! One address, one picture: whatever a control changed of the view is in the window's address,
//! and a window opened on that address (a reload) shows the view it was copied from.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::settle;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_io::testing::{Result4Builder, Result5Builder, SlideBuilder, TotalSpec};
use voxstrata_studio::StudioApp;

/// The window of the link `link` at `size` points.
fn window_of(link: &str, size: [f32; 2]) -> Harness<'static, StudioApp> {
    let link = link.to_owned();
    Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::open_link(cc, &link).expect("the window"))
}

/// Step `h` until `done`, for at most 30 s.
fn until(h: &mut Harness<'static, StudioApp>, what: &str, done: impl Fn(&StudioApp) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(start.elapsed() < Duration::from_secs(30), "never: {what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    settle(h);
}

/// Panel 0's picture as it is drawn now, the pointer away.
fn picture(h: &mut Harness<'static, StudioApp>) -> image::RgbaImage {
    h.event(egui::Event::PointerGone);
    settle(h);
    h.state_mut().capture_panel(0).expect("the panel's picture")
}

/// A window of the same size opened on the address of `h` (a reload), once `ready`: it has
/// the address and panel 0's picture of `h`. The reloaded window, to ask more of.
fn reloads(
    h: &mut Harness<'static, StudioApp>,
    what: &str,
    ready: impl Fn(&StudioApp) -> bool,
) -> Harness<'static, StudioApp> {
    settle(h);
    let address = h.state().address();
    let size = h.ctx.content_rect().size();
    let mut again = window_of(&address, [size.x, size.y]);
    until(&mut again, what, ready);
    assert_eq!(again.state().address(), address, "{what}: the address");
    let (was, is) = (picture(h), picture(&mut again));
    assert_eq!(
        was.dimensions(),
        is.dimensions(),
        "{what}: the picture's size"
    );
    if let Ok(dir) = std::env::var("RELOAD_PICTURES") {
        let name = what.replace(' ', "-");
        was.save(format!("{dir}/{name}-was.png")).unwrap();
        is.save(format!("{dir}/{name}-is.png")).unwrap();
    }
    let differ = was
        .pixels()
        .zip(is.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(
        differ, 0,
        "{what}: the reloaded picture differs in {differ} pixels ({address})"
    );
    again
}

/// A store of one field in 3D (24 x 20 x 8 voxels of 5 um) at three times, with four totals.
fn volume(path: &Path) {
    let times = [0.0, 1.0, 2.0];
    let total = |name: &str, units: &str, k: f64| TotalSpec {
        name: name.to_owned(),
        long_name: Some(format!("the {name}")),
        units: units.to_owned(),
        values: times.iter().map(|t| k * (1.0 + t)).collect(),
    };
    Result5Builder::new([24, 20, 8], 5.0, &times)
        .field("glucose", "mM", |t, z, y, x| {
            ((x as f32 * 0.3).sin() + (y as f32 * 0.2).cos() + z as f32 * 0.05 + t as f32) / 4.0
        })
        .totals(
            times.to_vec(),
            vec![
                total("glucose.amount.blood", "mM*um^3", 1000.0),
                total("glucose.amount.cells", "mM*um^3", 3000.0),
                total("glucose.flow.uptake", "mM*um^3/s", 2.0),
                total("glucose.balance", "mM*um^3", 0.5),
            ],
        )
        .write(path);
}

#[test]
fn a_camera_nobody_moved_is_the_same_after_a_reload_of_a_window_resized() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("run.zarr");
    volume(&store);
    let mut h = window_of(
        &format!("store={}&p1.view=3d", store.display()),
        [1280.0, 800.0],
    );
    settle(&mut h);
    // the window made lower and narrower: the panel is of another shape than it was fitted to
    h.set_size(egui::vec2(820.0, 760.0));
    settle(&mut h);
    assert!(
        !h.state().address().contains("cam="),
        "{}",
        h.state().address()
    );
    let camera = h.state().camera(0);
    let again = reloads(&mut h, "an untouched camera", |_| true);
    assert_eq!(again.state().camera(0), camera);
}

#[test]
fn what_the_layers_hide_and_the_totals_chosen_are_in_the_address() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("run.zarr");
    volume(&store);
    let mut h = window_of(
        &format!("store={}&p1.view=3d", store.display()),
        [1280.0, 800.0],
    );
    settle(&mut h);
    let plain = h.state().address();
    let first = picture(&mut h);
    // the bounds hidden
    h.get_by_label("Show bounds").click();
    settle(&mut h);
    assert_ne!(
        picture(&mut h),
        first,
        "the bounds are a part of the picture"
    );
    assert_ne!(
        h.state().address(),
        plain,
        "the bounds hidden are in the address"
    );
    reloads(&mut h, "the bounds hidden", |_| true);
    // the data hidden too
    h.get_by_label("Show volume").click();
    settle(&mut h);
    let hidden = h.state().address();
    reloads(&mut h, "the data hidden", |_| true);
    // shown again, both: the address is the plain one again
    h.get_by_label("Show bounds").click();
    h.get_by_label("Show volume").click();
    settle(&mut h);
    assert_ne!(hidden, plain);
    assert_eq!(h.state().address(), plain);
    // another choice of totals
    until(&mut h, "the totals read", |a| !a.totals_shown().is_empty());
    let chosen = h.state().totals_shown();
    assert!(h.state_mut().toggle_total("glucose.balance"));
    settle(&mut h);
    let shown = h.state().totals_shown();
    assert_ne!(shown, chosen);
    let again = reloads(&mut h, "the totals chosen", move |a| {
        a.totals_shown().len() == shown.len()
    });
    assert_eq!(again.state().totals_shown(), h.state().totals_shown());
    // back at the first ones, the address names none
    assert!(h.state_mut().toggle_total("glucose.balance"));
    settle(&mut h);
    assert_eq!(h.state().address(), plain);
}

#[test]
fn the_areas_and_the_data_over_a_slide_are_in_the_address() {
    let dir = tempfile::tempdir().unwrap();
    // a result in the frame of a slide, the slide beside it, and a geometry of areas
    let slide = dir.path().join("marks.zarr");
    SlideBuilder::small()
        .named("marks")
        .sized([400, 400], 0.5, 128, 3)
        .marks(vec![[40, 40], [40, 160]])
        .write(&slide);
    let store = dir.path().join("run").join("result.zarr");
    Result4Builder::squares([4, 4], 25.0, &[0.0])
        .field("glucose", |_, p| p[0] / 100.0)
        .slide(contracts::Slide {
            name: "marks".into(),
            um_per_px: 0.5,
        })
        .write(&store);
    let link = format!("store={}&slide={}", store.display(), slide.display());
    let mut h = window_of(&link, [1280.0, 800.0]);
    until(&mut h, "the slide shown", |a| a.slide_name().is_some());
    let plain = h.state().address();
    // the data fainter over the slide: an arrow a hundredth
    let slider = h.get_by_label("Data opacity over the slide");
    slider.focus();
    h.step();
    h.step();
    h.key_press(egui::Key::ArrowLeft);
    h.key_press(egui::Key::ArrowLeft);
    settle(&mut h);
    assert_ne!(
        h.state().address(),
        plain,
        "the data's opacity over the slide"
    );
    reloads(&mut h, "the data's opacity over the slide", |a| {
        a.slide_name().is_some()
    });

    // over its raster a geometry's areas are outlines alone; filled by choice, it reloads filled
    let field = voxstrata_io::testing::geometry_fixture("geometry-slide-field.zarr");
    let mut h = window_of(&format!("store={}", field.display()), [1280.0, 800.0]);
    settle(&mut h);
    let plain = h.state().address();
    assert!(h.state().areas_fill(0).is_none());
    h.get_by_label("Fill the areas").click();
    settle(&mut h);
    assert!(h.state().areas_fill(0).is_some());
    assert_ne!(h.state().address(), plain, "the areas filled");
    let again = reloads(&mut h, "the areas filled", |_| true);
    assert_eq!(again.state().areas_fill(0), h.state().areas_fill(0));
    // and the geometry hidden
    h.get_by_label("Show geometry").click();
    settle(&mut h);
    reloads(&mut h, "the geometry hidden", |_| true);
}

//! The main window on a small synthetic field: a snapshot once every brick arrived (made on
//! lavapipe), and the window operated through its accessibility tree.

mod common;

use std::time::Duration;

use common::settle;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use voxstrata_render::VolumeMode;
use voxstrata_studio::{Dataset, StudioApp};

fn harness() -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| StudioApp::new(cc, Dataset::synthetic(128, 2, 6)).expect("the window"))
}

/// Snapshots are compared unless VOXSTRATA_GOLDEN=skip (CI off Linux: other rasterizers).
fn check(results: SnapshotResults) {
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

#[test]
fn the_main_window() {
    let mut h = harness();
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.step();
    let mut results = SnapshotResults::new();
    results.add(common::try_snapshot(&mut h, "studio_main_window"));
    results.extend_harness(&mut h);
    check(results);
}

#[test]
fn the_3d_panel_opens_on_the_cutaway_with_its_clip() {
    let mut h = harness();
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "3D").click();
    settle(&mut h);
    assert!(h.query_all_by_label("cutaway \u{00b7} 3D").next().is_some());
    // the slice bar holds the 3D view's mode, the clip and the flip
    assert_eq!(
        h.state().document().panels[0].settings.mode,
        voxstrata_doc::Mode3d::Cutaway
    );
    let _ = h.get_by_role_and_label(Role::Tab, "Cutaway");
    assert!(h.state().document().shared.clip);
    h.get_by_label("Keep the part above the plane").click();
    settle(&mut h);
    assert_eq!(h.state().document().shared.side, voxstrata_doc::Side::High);
    h.get_by_role_and_label(Role::Switch, "Clip").click();
    settle(&mut h);
    assert!(!h.state().document().shared.clip);
    h.get_by_role_and_label(Role::Switch, "Clip").click();
    h.get_by_label("Keep the part below the plane").click();
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.step();
    let mut results = SnapshotResults::new();
    results.add(common::try_snapshot(&mut h, "studio_cutaway"));
    results.extend_harness(&mut h);
    check(results);
}

#[test]
fn the_iso_mode_draws_three_levels_inside_the_see_through_boundary() {
    let mut h = harness();
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "3D").click();
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "Iso").click();
    settle(&mut h);
    assert!(h.query_all_by_label("iso \u{00b7} 3D").next().is_some());
    assert_eq!(
        h.state().document().panels[0].settings.mode,
        voxstrata_doc::Mode3d::Iso
    );
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.step();
    let mut results = SnapshotResults::new();
    results.add(common::try_snapshot(&mut h, "studio_iso"));
    results.extend_harness(&mut h);
    check(results);
}

#[test]
fn the_command_palette_switches_to_mip() {
    let mut h = harness();
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Search commands")
        .click();
    settle(&mut h);
    h.get_by_role(Role::TextInput).type_text("intensity");
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    // one frame applies the command; the volume then refines (settle below), which a slow
    // rasterizer (WARP on Windows CI) takes more than `max_steps` frames for
    h.step();
    assert_eq!(h.state().volume_look().mode, VolumeMode::Mip);
    // the panel opens on its slice; its 3D view draws the projection
    h.get_by_role_and_label(Role::Tab, "3D").click();
    settle(&mut h);
    assert!(h.query_all_by_label("MIP \u{00b7} 3D").next().is_some());
}

#[test]
fn the_timeline_steps_through_the_times() {
    let mut h = harness();
    settle(&mut h);
    assert_eq!(h.state().time(), 0);
    h.get_by_label("Next time").click();
    settle(&mut h);
    assert_eq!(h.state().time(), 1);
    h.get_by_label("Next time").click();
    settle(&mut h);
    h.get_by_label("Previous time").click();
    settle(&mut h);
    assert_eq!(h.state().time(), 1);
}

/// A result store in the window, saved as a picture: `VOXSTRATA_STORE=<store> [VOXSTRATA_FIELD=f]
/// VOXSTRATA_SHOT=<png> cargo test -p voxstrata-studio --test window -- --ignored`.
#[test]
#[ignore = "needs a result store"]
fn a_result_store() {
    let Ok(store) = std::env::var("VOXSTRATA_STORE") else {
        return;
    };
    let field = std::env::var("VOXSTRATA_FIELD").ok();
    let mut h = Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::open(cc, std::path::Path::new(&store), field.as_deref()).expect("the store")
        });
    settle(&mut h);
    // VOXSTRATA_STEPS: times to step forward first
    let steps: usize = std::env::var("VOXSTRATA_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    for _ in 0..steps {
        h.get_by_label("Next time").click();
        h.step();
    }
    let started = std::time::Instant::now();
    settle(&mut h);
    eprintln!("settled in {:.2} s", started.elapsed().as_secs_f64());
    let image = h.render().expect("a picture");
    let out = std::env::var("VOXSTRATA_SHOT").unwrap_or_else(|_| "studio_store.png".to_owned());
    image.save(&out).expect("the picture saved");
}

/// Two fields, the second opened by the dataset's opener (as a store's other field is).
fn two_fields(field: &str) -> Dataset {
    use std::sync::Arc;
    use voxstrata_data::ImageInfo;
    let fields = vec![ImageInfo::field("a", "mM"), ImageInfo::field("b", "")];
    let source = Dataset::synthetic(64, 2, 6).bricks().expect("bricks");
    let opener: voxstrata_studio::FieldOpener = Arc::new(|name, sender| {
        let _ = sender.send(Ok(two_fields(&name)));
    });
    Dataset::new("two", "result/5", fields, field, source, Some(opener))
}

#[test]
fn a_click_on_another_field_shows_it_with_its_own_units() {
    let mut h = Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| StudioApp::new(cc, two_fields("a")).expect("the window"));
    settle(&mut h);
    // the units tag only the field they belong to
    let units = |h: &Harness<'static, StudioApp>, field: &str| {
        h.get_by_role_and_label(Role::ListItem, field)
            .accesskit_node()
            .description()
            .map(|d| d.to_string())
    };
    assert_eq!(
        (units(&h, "a"), units(&h, "b")),
        (Some("mM".to_owned()), None)
    );
    h.get_by_role_and_label(Role::ListItem, "b").click();
    settle(&mut h);
    assert_eq!(h.state().field(), "b");
    assert_eq!(
        (units(&h, "a"), units(&h, "b")),
        (Some("mM".to_owned()), None)
    );
}

/// A store whose every brick fails to read (a server answering 403).
struct Refusing(Arc<dyn voxstrata_data::volume::BrickSource>);

use std::sync::Arc;

impl voxstrata_data::volume::BrickSource for Refusing {
    fn grid(&self) -> voxstrata_render::volume::VolumeGrid {
        self.0.grid()
    }
    fn times(&self) -> u32 {
        self.0.times()
    }
    fn value_range(&self) -> [f32; 2] {
        self.0.value_range()
    }
    fn brick(
        &self,
        key: voxstrata_render::volume::BrickKey,
    ) -> Result<Vec<f32>, voxstrata_data::DataError> {
        Err(voxstrata_data::DataError::Store {
            what: format!("brick {:?}", key.brick),
            message: "HTTP 403".to_owned(),
        })
    }
}

#[test]
fn a_store_that_refuses_every_brick_is_told_once_and_the_window_rests() {
    let source = Dataset::synthetic(128, 2, 6).bricks().expect("bricks");
    let dataset = Dataset::new(
        "refusing",
        "result/5",
        Dataset::synthetic(128, 2, 6).fields,
        "blobs",
        Arc::new(Refusing(source)),
        None,
    );
    let mut h = Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| StudioApp::new(cc, dataset).expect("the window"));
    // failed bricks wait 5 s before they are asked for again: the window comes to rest
    settle(&mut h);
    assert_eq!(
        h.state().messages_shown(),
        1,
        "one message for all the bricks that failed"
    );
    // they are tried again and fail again: the failure is not told again
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(7) {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    settle(&mut h);
    assert_eq!(h.state().messages_shown(), 1, "the message is not repeated");
    assert!(
        h.query_all_by_label_contains("bricks could not be read")
            .next()
            .is_some(),
        "the status bar says so"
    );
    // and the panel over the slice it could not draw
    // (what happened and what to do; the detail is the log's)
    let unread = format!(
        "Some values of blobs could not be read: {}",
        voxstrata_doc::said::UNREACHABLE
    );
    let notes = h.state().panel_notes(0);
    assert!(notes.contains(&unread), "{notes:?}");
}

/// The canvas of the first panel, focused by a click (and the frame the focus asks for).
fn focus_canvas(h: &mut Harness<'static, StudioApp>) {
    h.get_by_role_and_label(Role::Canvas, "Panel 1: blobs")
        .click();
    h.step();
    h.step();
}

#[test]
fn keys_pan_zoom_and_fit_the_focused_canvas() {
    let mut h = harness();
    settle(&mut h);
    assert_eq!(h.state().document().shared.view2d, None, "fitted");
    focus_canvas(&mut h);
    assert_eq!(
        h.state().document().shared.view2d,
        None,
        "a click pans nothing"
    );
    // the arrows pan a tenth of the smaller side: x to the right, y downwards on a z slice
    h.key_press(egui::Key::ArrowRight);
    h.step();
    let moved = h.state().document().shared.view2d.expect("panned");
    let side = h.state().panel_points(0).min_elem() as f64;
    assert!((moved.centre_um[0] - 64.0 - 0.1 * side * moved.um_per_point).abs() < 1e-6);
    // as fitted, clear of the overlays: the panel's middle that far from the slice's (down the
    // screen and down y on a z slice)
    let chrome = h.state().panel_chrome(0).expect("the panel's chrome");
    let below = f64::from(chrome.slice.expect("a slice").center().y - chrome.panel.center().y);
    assert!(
        // (within half a point: the panel's whole pixels)
        (moved.centre_um[1] - (64.0 - below * moved.um_per_point)).abs() < 0.5 * moved.um_per_point,
        "{moved:?}, the slice {below} points below the middle"
    );
    h.key_press(egui::Key::ArrowDown);
    h.step();
    let down = h.state().document().shared.view2d.expect("panned");
    assert!(down.centre_um[1] > 64.0, "{down:?}");
    // + and - zoom about the centre
    h.key_press(egui::Key::Plus);
    h.step();
    let zoomed = h.state().document().shared.view2d.expect("zoomed");
    assert!(zoomed.um_per_point < moved.um_per_point);
    assert_eq!(zoomed.centre_um, down.centre_um);
    h.key_press(egui::Key::Minus);
    h.step();
    let back = h.state().document().shared.view2d.expect("zoomed");
    assert!((back.um_per_point - moved.um_per_point).abs() < 1e-9);
    // Home (or 0) fits
    h.key_press(egui::Key::Home);
    h.step();
    assert_eq!(h.state().document().shared.view2d, None);
    h.key_press(egui::Key::ArrowLeft);
    h.step();
    assert!(h.state().document().shared.view2d.is_some());
    h.key_press(egui::Key::Num0);
    h.step();
    assert_eq!(h.state().document().shared.view2d, None);
}

#[test]
fn the_slice_bar_moves_the_plane_by_keys() {
    let mut h = harness();
    settle(&mut h);
    let at = |h: &Harness<'static, StudioApp>| {
        let s = &h.state().document().shared.slice;
        (s.axis, s.position_um[2])
    };
    // a 128 um cube opens on z at mid-height
    assert_eq!(h.state().slice_position(), Some(64.0));
    h.get_by_role_and_label(Role::Slider, "Slice position")
        .focus();
    h.step();
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowRight);
    h.step();
    assert_eq!(at(&h), (voxstrata_doc::Axis::Z, Some(64.1)));
    // an arrow moves a hundredth of the extent, Page Up a tenth (to 0.1 um), End to the bound
    h.key_press(egui::Key::ArrowLeft);
    h.step();
    assert_eq!(h.state().slice_position(), Some(62.8));
    h.key_press(egui::Key::PageUp);
    h.step();
    assert_eq!(h.state().slice_position(), Some(75.6));
    h.key_press(egui::Key::End);
    h.step();
    assert_eq!(h.state().slice_position(), Some(128.0));
    h.key_press(egui::Key::Home);
    h.step();
    assert_eq!(h.state().slice_position(), Some(0.0));
    // each axis keeps its position; one not chosen yet opens at its middle
    h.get_by_role_and_label(Role::Tab, "x").click();
    h.step();
    assert_eq!(h.state().slice_position(), Some(64.0));
    h.get_by_role_and_label(Role::Tab, "z").click();
    h.step();
    assert_eq!(h.state().slice_position(), Some(0.0));
}

#[test]
fn the_fitted_slice_stays_put_while_the_probe_reads() {
    let mut h = harness();
    settle(&mut h);
    let slice = |h: &Harness<'static, StudioApp>| {
        h.state()
            .panel_chrome(0)
            .and_then(|c| c.slice)
            .expect("a slice")
    };
    let before = slice(&h);
    let centre = h
        .get_by_role_and_label(Role::Canvas, "Panel 1: blobs")
        .rect()
        .center();
    h.hover_at(centre);
    let start = std::time::Instant::now();
    while h.query_by_label_contains("level 0").is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the probe never read"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    for _ in 0..4 {
        h.step();
    }
    assert_eq!(slice(&h), before, "the slice moved for the probe's readout");
}

#[test]
fn the_probe_reads_under_the_pointer_and_a_click_pins_a_point() {
    let mut h = harness();
    settle(&mut h);
    let centre = h
        .get_by_role_and_label(Role::Canvas, "Panel 1: blobs")
        .rect()
        .center();
    h.hover_at(centre);
    let start = std::time::Instant::now();
    while h.query_by_label_contains("level 0").is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the probe never read"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    // a click pins the point once no second click follows
    h.get_by_role_and_label(Role::Canvas, "Panel 1: blobs")
        .click();
    let start = std::time::Instant::now();
    while h.query_by_label("Remove point 1").is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "no point was pinned"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.step();
    let mut results = SnapshotResults::new();
    results.add(common::try_snapshot(&mut h, "studio_pinned"));
    results.extend_harness(&mut h);
    check(results);
}

#[test]
fn a_screenshot_or_a_benchmark_gives_up_on_a_window_which_does_not_settle_in_time() {
    let dir = tempfile::tempdir().unwrap();
    let shot = dir.path().join("shot.png");
    for (bench, said) in [
        (false, "so no picture was saved"),
        (true, "so nothing was measured"),
    ] {
        let path = shot.clone();
        let mut h = Harness::builder()
            .with_size([1280.0, 800.0])
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_eframe(move |cc| {
                // a big field: not settled within no time at all
                let app = StudioApp::new(cc, Dataset::synthetic(256, 2, 32))
                    .expect("the window")
                    .settle_within(Duration::ZERO);
                if bench {
                    app.bench_when_settled(1.0, std::time::Instant::now())
                } else {
                    app.screenshot_when_settled(path)
                }
            });
        for _ in 0..4 {
            h.step();
        }
        let gave_up = h.state().gave_up().expect("gave up").to_owned();
        assert!(
            gave_up.starts_with("The window did not settle within 0 s, ") && gave_up.contains(said),
            "{gave_up}"
        );
        assert!(!shot.exists() && h.state().bench_report().is_none());
    }
}

#[test]
fn the_benchmark_turns_the_3d_views_while_playing_and_says_how_fast() {
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| {
            StudioApp::new(cc, Dataset::synthetic(64, 2, 6))
                .expect("the window")
                .bench_when_settled(1.0, std::time::Instant::now())
        });
    let start = std::time::Instant::now();
    while h.state().bench_report().is_none() {
        assert!(start.elapsed() < Duration::from_secs(60), "no benchmark");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    let report = h.state().bench_report().unwrap().clone();
    assert!(report["first_picture_s"].as_f64().unwrap() > 0.0);
    // a loaded machine (the whole suite at once) draws few frames in the second
    assert!(report["frames"].as_u64().unwrap() >= 2);
    assert!(report["frame_ms"]["p50"].as_f64().unwrap() > 0.0);
    assert!(report["playback"]["steps_per_s"].as_f64().is_some());
    // the panels were turned in 3D
    assert!(
        h.state()
            .document()
            .panels
            .iter()
            .all(|p| p.settings.view == voxstrata_doc::ViewKind::ThreeD)
    );
}

#[test]
fn a_store_of_more_levels_than_studio_draws_says_so_in_its_panels() {
    let mut h = Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| StudioApp::new(cc, Dataset::synthetic(64, 17, 1)).expect("the window"));
    h.state_mut().set_all_3d();
    settle(&mut h);
    let want = "No picture: this store has 17 levels, and Studio draws at most 16. Write it with \
                fewer levels.";
    let notes = h.state().notes();
    assert!(notes.iter().any(|n| n == want), "{notes:?}");
    assert_eq!(h.state().uploads_total(), 0, "no brick read");
}

#[test]
fn the_views_turn_for_as_long_as_asked() {
    let mut h = harness();
    h.state_mut().set_all_3d();
    settle(&mut h);
    let before = h.state().camera(0);
    h.state_mut().turn_for(0.3);
    for _ in 0..5 {
        h.step();
    }
    let turning = h.state().camera(0);
    assert_ne!(before.eye, turning.eye, "turning");
    std::thread::sleep(Duration::from_millis(400));
    settle(&mut h);
    let stopped = h.state().camera(0);
    h.step();
    assert_eq!(stopped.eye, h.state().camera(0).eye, "stopped after it");
}

#[test]
fn the_slice_bar_of_the_3d_view_takes_a_second_row_only_where_one_is_too_narrow() {
    // (296 pt: an element on a phone, whose modes take a row of their own)
    for (width, two_rows) in [(296.0, true), (390.0, true), (1280.0, false)] {
        let mut h = Harness::builder()
            .with_size([width, 844.0])
            .with_max_steps(64)
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_eframe(|cc| {
                StudioApp::new(cc, Dataset::synthetic(64, 2, 6)).expect("the window")
            });
        settle(&mut h);
        h.state_mut().document_mut().panels[0].settings.view = voxstrata_doc::ViewKind::ThreeD;
        settle(&mut h);
        let rect = |h: &Harness<'static, StudioApp>, role, name: &str| {
            h.get_by_role_and_label(role, name).rect()
        };
        let modes = rect(&h, Role::Tab, "Cutaway");
        let position = rect(&h, Role::Slider, "Slice position");
        let clip = rect(&h, Role::Switch, "Clip");
        let what = format!(
            "at {width} pt: the modes {modes:?}, the position {position:?}, the clip {clip:?}"
        );
        if two_rows {
            assert!(position.center().y > modes.center().y + 20.0, "{what}");
            assert!(
                (clip.center().y - position.center().y).abs() < 0.5,
                "{what}"
            );
        } else {
            assert!(
                (position.center().y - modes.center().y).abs() < 0.5,
                "{what}"
            );
        }
        // the bar and the time bar under it within the window (the panel's rect reaches past
        // it by 4 pt at any width; a bar too wide for its row widened it to 626 pt at 390)
        let report = h.state().report();
        let timeline = &report["places"]["timeline"];
        let right = timeline[2].as_f64().expect("the time bar's place");
        assert!(
            right <= f64::from(width) + 4.0,
            "{what}: the time bar {timeline}"
        );
        let volume = rect(&h, Role::Tab, "Volume");
        assert!(
            position.right() <= width && clip.right() <= width && volume.right() <= width,
            "{what}, the last mode {volume:?}"
        );
    }
}

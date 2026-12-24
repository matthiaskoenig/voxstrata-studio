//! The whole view in a link, and the session across stores: a link alone opens the view it
//! holds; what it holds that Studio does not know is said and left out of the address; the
//! address follows the view, and Copy link copies it; the choices of a store go with the user
//! to the next, the camera only where the next store's link gives one.

mod common;

use common::settle;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_doc::{Axis, Colormap, Mode3d, RangeMode, ViewKind};
use voxstrata_io::testing::{Result5Builder, VesselSpec};
use voxstrata_studio::{Dataset, PageLink, StudioApp};

/// A store of `fields` fields and a property (40 x 24 x 9 voxels of 5 um, from 10, 20, 30 um) at
/// the times `times`,
/// its values grown by `k`, the first `written` times written (all: none).
fn store_at(
    fields: usize,
    times: &[f64],
    k: u32,
    written: Option<u32>,
) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lobule.zarr");
    builder(fields, times, k, written).write(&path);
    (dir, path)
}

fn builder(fields: usize, times: &[f64], k: u32, written: Option<u32>) -> Result5Builder {
    let names = ["glucose", "oxygen", "lactate"];
    let mut builder = Result5Builder::new([40, 24, 9], 5.0, times);
    for (i, name) in names.iter().take(fields).enumerate() {
        builder = builder.field(name, "mM", move |t, z, y, x| {
            ((i as u32 + k) * 7 + t + x + y + z) as f32 / 10.0
        });
    }
    builder = builder.property("pressure", "Pa", |z, y, x| (x + y + z) as f32);
    match written {
        Some(n) => builder.written(n),
        None => builder,
    }
}

const TIMES: [f64; 4] = [0.0, 1.0, 2.0, 4.0];

/// The most frames the harness draws as it opens a window, before a test sees it. Each moves the
/// window's clock on by 0.25 s, however short it took, and a window reading its store asks for
/// frame after frame: with more of them, a machine which reads slower than it draws takes the
/// clock past the 6 s a message shows before the test looks for it. [`settle`] waits for the
/// reads.
const OPENING_STEPS: u64 = 8;

/// The window of the link `link`, as `voxstrata-studio <link>` opens it.
fn window_of(link: &str, reduced_motion: bool) -> Harness<'static, StudioApp> {
    let link = link.to_owned();
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(OPENING_STEPS)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::open_link(cc, &link)
                .expect("the window")
                .with_reduced_motion(reduced_motion)
        })
}

fn variables(h: &Harness<'static, StudioApp>) -> Vec<String> {
    h.state()
        .document()
        .panels
        .iter()
        .map(|p| p.variable.clone())
        .collect()
}

/// Whether the window shows a message (or any text) `text`.
fn says(h: &Harness<'static, StudioApp>, text: &str) -> bool {
    h.query_all_by(|n| n.label().is_some_and(|l| l == text) || n.value().is_some_and(|v| v == text))
        .next()
        .is_some()
}

/// Step the window `n` times, a little apart (playback's beat is the window's clock).
fn steps(h: &mut Harness<'static, StudioApp>, n: usize) {
    for _ in 0..n {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn the_view_restores_from_the_url_alone() {
    let (_dir, path) = store_at(3, &TIMES, 0, None);
    let store = path.display().to_string();
    let link = format!(
        "?store={store}&p1.var=oxygen&p2.var=lactate&p2.view=3d&p2.mode=volume\
         &pins=12.5,30,40;100,60,50&slice=y:40&cam=100,60,22.5,30,20,400&time=2.4"
    );
    let mut h = window_of(&link, false);
    settle(&mut h);
    assert_eq!(variables(&h), ["oxygen", "lactate"]);
    let d = h.state().document().clone();
    assert_eq!(d.panels[0].settings.view, ViewKind::TwoD);
    assert_eq!(d.panels[1].settings.view, ViewKind::ThreeD);
    assert_eq!(d.panels[1].settings.mode, Mode3d::Volume);
    assert_eq!(d.shared.slice.axis, Axis::Y);
    assert_eq!(d.shared.slice.position_um[1], Some(40.0));
    // the output time nearest 2.4 s
    assert_eq!(h.state().time(), 2);
    // the camera of the link, in the 3D panel
    let cam = d.shared.camera.expect("the link's camera");
    assert_eq!(cam.target, [100.0, 60.0, 22.5]);
    assert!(close(cam.yaw, 30.0) && close(cam.pitch, 20.0) && close(cam.distance, 400.0));
    let eye = h.state().camera(1).eye;
    let (yaw, pitch) = (30f32.to_radians(), 20f32.to_radians());
    let expected = glam::Vec3::new(100.0, 60.0, 22.5)
        + glam::Vec3::new(
            pitch.cos() * yaw.cos(),
            pitch.cos() * yaw.sin(),
            pitch.sin(),
        ) * 400.0;
    assert!((eye - expected).length() < 0.05, "{eye} {expected}");
    // the pins of the link, pinned
    assert_eq!(
        h.state().pinned(),
        [[12.5, 30.0, 40.0], [100.0, 60.0, 50.0]]
    );
    // the address holds the view as the window shows it: the output time, not 2.4 s
    assert_eq!(
        h.state().address(),
        format!(
            "store={store}&p1.var=oxygen&p2.var=lactate&p2.view=3d&p2.mode=volume&time=2\
             &pins=12.5,30,40;100,60,50&slice=y:40&cam=100,60,22.5,30,20,400"
        )
    );
    // Copy link copies its link (of a store on this machine: the query, which opens it here),
    // never a token
    h.get_by_role_and_label(Role::Button, "Copy link").click();
    h.step();
    assert_eq!(copied(&h), Some(format!("?{}", h.state().address())));
    // copied as the frame of the click ends, said in the next
    steps(&mut h, 2);
    assert!(h.state().link().starts_with("?store="));
}

#[test]
fn url_values_not_known_are_said_and_rewritten() {
    let (_dir, path) = store_at(3, &TIMES, 0, None);
    let store = path.display().to_string();
    let link = format!(
        "store={store}&p1.var=oxygen&p1.mode=wavy&zoom=3&p2.var=nope&p1.map=magma&time=soon"
    );
    let mut h = window_of(&link, false);
    // said as the window opens (each for a few seconds)
    steps(&mut h, 2);
    for said in [
        "The link's p1.mode=wavy is not cutaway, iso or volume, so the cutaway is shown.",
        "The link's zoom is not a setting Studio knows, so it is left out.",
        "The link's p2.var=nope is not a variable of this store, so its panel is left out.",
        "The link's time=soon is not a number of seconds, so the store opens at its own time.",
    ] {
        assert!(says(&h, said), "{said}");
    }
    settle(&mut h);
    assert_eq!(variables(&h), ["oxygen"]);
    assert_eq!(
        h.state().address(),
        format!("store={store}&p1.var=oxygen&p1.map=magma")
    );
}

#[test]
fn a_moved_clip_keeps_the_view_in_the_address() {
    let (_dir, path) = store_at(1, &TIMES, 0, None);
    let store = path.display().to_string();
    let cam = "100,60,22.5,30,20,400";
    let mut h = window_of(&format!("store={store}&p1.view=3d&cam={cam}"), false);
    settle(&mut h);
    let eye = h.state().camera(0).eye;
    assert_eq!(
        h.state().address(),
        format!("store={store}&p1.view=3d&cam={cam}")
    );
    // the clip moved and turned to the other side, as the slice bar does
    {
        let shared = &mut h.state_mut().document_mut().shared;
        shared.slice.position_um[2] = Some(20.0);
        shared.side = voxstrata_doc::Side::High;
    }
    settle(&mut h);
    // and the window resized
    h.set_size(egui::vec2(960.0, 640.0));
    settle(&mut h);
    assert_eq!(h.state().camera(0).eye, eye, "the camera stays");
    assert_eq!(
        h.state().address(),
        format!("store={store}&p1.view=3d&slice=z:20&cam={cam}&side=above")
    );
}

#[test]
fn time_of_the_url_is_the_nearest_and_follows_the_view() {
    let (_dir, path) = store_at(1, &TIMES, 0, None);
    let store = path.display().to_string();
    for (asked, index, written) in [
        ("3", 2, "&time=2"),
        ("-1", 0, "&time=0"),
        // (where the values are the largest, which it opens at without one)
        ("99", 3, ""),
        ("0.6", 1, "&time=1"),
    ] {
        let mut h = window_of(&format!("store={store}&time={asked}"), false);
        settle(&mut h);
        assert_eq!(h.state().time(), index, "time={asked}");
        assert_eq!(h.state().address(), format!("store={store}{written}"));
    }
    // a move is followed, playback is not until it pauses
    let mut h = window_of(&format!("store={store}&time=1"), false);
    settle(&mut h);
    h.state_mut().set_time(3);
    settle(&mut h);
    assert_eq!(h.state().address(), format!("store={store}"));
    h.state_mut().set_playing(true);
    let start = std::time::Instant::now();
    while h.state().time() == 3 || h.state().time() == 0 {
        steps(&mut h, 1);
        assert!(start.elapsed().as_secs() < 60, "playback did not step");
    }
    assert_eq!(h.state().address(), format!("store={store}"));
    h.state_mut().set_playing(false);
    settle(&mut h);
    let shown = TIMES[h.state().time()];
    assert_eq!(h.state().address(), format!("store={store}&time={shown}"));
}

#[test]
fn autoplay_starts_once_two_times_exist_but_not_with_reduced_motion() {
    let (_dir, path) = store_at(1, &TIMES, 0, None);
    let store = path.display().to_string();
    let mut h = window_of(&format!("store={store}&autoplay=1"), false);
    steps(&mut h, 8);
    assert!(h.state().playing(), "autoplay plays");
    assert!(h.state().document().shared.loop_, "looping");
    // the reader asked the system for reduced motion: no playback by itself
    let mut h = window_of(&format!("store={store}&autoplay=1"), true);
    steps(&mut h, 8);
    settle(&mut h);
    assert!(!h.state().playing());
    assert_eq!(h.state().address(), format!("store={store}&autoplay=1"));
    // a run with one time written waits for the second
    let (_dir, growing) = store_at(1, &TIMES, 0, Some(1));
    let mut h = window_of(&format!("store={}&autoplay=1", growing.display()), false);
    steps(&mut h, 8);
    settle(&mut h);
    assert!(!h.state().playing(), "one time: nothing to play");
    builder(1, &TIMES, 0, Some(2)).write(&growing);
    h.state_mut().refresh();
    let start = std::time::Instant::now();
    while !h.state().playing() {
        steps(&mut h, 1);
        assert!(start.elapsed().as_secs() < 60, "autoplay did not start");
    }
}

#[test]
fn the_session_keeps_its_choices_for_another_store() {
    let (_a, a) = store_at(3, &TIMES, 0, None);
    let (_b, b) = store_at(2, &[0.0, 5.0], 3, None);
    let mut h = window_of(
        &format!("store={}&p1.var=glucose&p2.var=oxygen", a.display()),
        false,
    );
    settle(&mut h);
    {
        let d = h.state_mut().document_mut();
        d.shared.loop_ = false;
        d.shared.speed = 5.0;
        let p = &mut d.panels[0].settings;
        p.colormap = Colormap::Magma;
        p.range = RangeMode::ThisTime;
        p.log = Some(true);
        p.edges = Some(true);
        let q = &mut d.panels[1].settings;
        q.colormap = Colormap::Grey;
        q.range = RangeMode::Fixed { lo: 0.1, hi: 0.2 };
    }
    settle(&mut h);
    // another store, of the same variables
    let dataset = Dataset::open(&b, None).expect("store b");
    let link = PageLink::read("p1.var=glucose&p2.var=oxygen");
    h.state_mut().open_store(dataset, Some(link));
    settle(&mut h);
    let d = h.state().document().clone();
    assert_eq!(variables(&h), ["glucose", "oxygen"]);
    assert!(!d.shared.loop_);
    assert_eq!(d.shared.speed, 5.0);
    let p = &d.panels[0].settings;
    assert_eq!(
        (p.colormap, p.range, p.log, p.edges),
        (Colormap::Magma, RangeMode::ThisTime, Some(true), Some(true))
    );
    let q = &d.panels[1].settings;
    assert_eq!(q.colormap, Colormap::Grey);
    // a fixed range starts again from this store's values
    match q.range {
        RangeMode::Fixed { lo, hi } => {
            assert!(lo.is_finite() && hi.is_finite() && hi > lo, "{lo} {hi}");
            assert!((lo, hi) != (0.1, 0.2), "the other store's ends");
        }
        other => panic!("a fixed range: {other:?}"),
    }
    // a variable added again starts from the defaults
    h.get_by_role_and_label(Role::Button, "Remove oxygen")
        .click();
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Add a variable")
        .click();
    settle(&mut h);
    h.get_by_label("Add oxygen").click();
    settle(&mut h);
    let q = &h.state().document().panels[1].settings;
    assert_eq!(
        (q.colormap, q.range, q.log),
        (Colormap::Viridis, RangeMode::AllTimes, None)
    );
    // and so it goes on to the next store
    let dataset = Dataset::open(&a, None).expect("store a");
    let link = PageLink::read("p1.var=glucose&p2.var=oxygen");
    h.state_mut().open_store(dataset, Some(link));
    settle(&mut h);
    let q = &h.state().document().panels[1].settings;
    assert_eq!(q.colormap, Colormap::Viridis);
}

#[test]
fn another_store_forgets_the_camera_unless_given_with_it() {
    let (_a, a) = store_at(1, &TIMES, 0, None);
    let (_b, b) = store_at(1, &TIMES, 2, None);
    let cam = "100,60,22.5,30,20,400";
    let mut h = window_of(
        &format!("store={}&p1.view=3d&cam={cam}", a.display()),
        false,
    );
    settle(&mut h);
    assert!(h.state().document().shared.camera.is_some());
    // another store, its panel in 3D: fitted to it, no camera in the address
    let link = PageLink::read("p1.view=3d");
    h.state_mut()
        .open_store(Dataset::open(&b, None).expect("store b"), Some(link));
    settle(&mut h);
    assert_eq!(h.state().document().shared.camera, None);
    let fitted = h.state().camera(0).eye;
    let given = glam::Vec3::new(100.0, 60.0, 22.5);
    assert!((fitted - given).length() > 1.0, "{fitted}");
    assert_eq!(
        h.state().address(),
        format!("store={}&p1.view=3d", b.display())
    );
    // a store whose link gives a camera keeps it
    let link = PageLink::read(&format!("p1.view=3d&cam={cam}"));
    h.state_mut()
        .open_store(Dataset::open(&a, None).expect("store a"), Some(link));
    settle(&mut h);
    let camera = h
        .state()
        .document()
        .shared
        .camera
        .expect("the camera given");
    assert_eq!(camera.target, [100.0, 60.0, 22.5]);
    assert!(close(camera.distance, 400.0));
    assert_eq!(
        h.state().address(),
        format!("store={}&p1.view=3d&cam={cam}", a.display())
    );
}

/// The text Copy link copied in the frame just drawn.
fn copied(h: &Harness<'static, StudioApp>) -> Option<String> {
    h.output()
        .platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
}

#[test]
fn a_3d_geometry_alone_keeps_a_2d_or_clipped_view_in_its_link() {
    let cube = voxstrata_io::testing::geometry_fixture("geometry-cube-quad.zarr");
    let cube = cube.display();
    // its defaults: 3D, unclipped, which the link leaves out
    let mut h = window_of(&format!("store={cube}"), false);
    settle(&mut h);
    let d = h.state().document().clone();
    assert_eq!(d.panels[0].settings.view, ViewKind::ThreeD);
    assert!(!d.shared.clip);
    assert_eq!(h.state().address(), format!("store={cube}"));
    // the user's 2D, clipped view, from the URL alone
    let mut h = window_of(&format!("store={cube}&p1.view=2d&clip=1"), false);
    settle(&mut h);
    let d = h.state().document().clone();
    assert_eq!(d.panels[0].settings.view, ViewKind::TwoD);
    assert!(d.shared.clip);
    assert_eq!(
        h.state().address(),
        format!("store={cube}&p1.view=2d&clip=1")
    );
    // a result's defaults are its own: 2D, clipped, which its link leaves out
    let (_dir, path) = store_at(1, &TIMES, 0, None);
    let mut h = window_of(
        &format!("store={}&p1.view=3d&clip=0", path.display()),
        false,
    );
    settle(&mut h);
    assert_eq!(
        h.state().address(),
        format!("store={}&p1.view=3d&clip=0", path.display())
    );
    h.state_mut().document_mut().panels[0].settings.view = ViewKind::TwoD;
    h.state_mut().document_mut().shared.clip = true;
    settle(&mut h);
    assert_eq!(h.state().address(), format!("store={}", path.display()));
}

#[test]
fn a_fixed_range_of_the_session_waits_for_the_values_and_never_shows_nan() {
    let (_a, a) = store_at(2, &TIMES, 0, None);
    let (_b, b) = store_at(2, &[0.0, 5.0], 3, None);
    let mut h = window_of(&format!("store={}&p1.var=glucose", a.display()), false);
    settle(&mut h);
    h.state_mut().document_mut().panels[0].settings.range = RangeMode::Fixed { lo: 0.1, hi: 0.2 };
    settle(&mut h);
    let dataset = Dataset::open(&b, None).expect("store b");
    h.state_mut()
        .open_store(dataset, Some(PageLink::read("p1.var=glucose")));
    // while the values are read: the default range, in the document and every link
    assert_eq!(
        h.state().document().panels[0].settings.range,
        RangeMode::AllTimes
    );
    let mut frames = 0;
    loop {
        h.step();
        frames += 1;
        let (link, address) = (h.state().link(), h.state().address());
        assert!(
            !link.contains("NaN") && !address.contains("NaN"),
            "{link} {address}"
        );
        if matches!(
            h.state().document().panels[0].settings.range,
            RangeMode::Fixed { .. }
        ) {
            break;
        }
        assert!(frames < 400, "the range was never fixed");
    }
    settle(&mut h);
    // fixed at the values of this store, and written
    let RangeMode::Fixed { lo, hi } = h.state().document().panels[0].settings.range else {
        unreachable!()
    };
    assert!(lo.is_finite() && hi.is_finite() && hi > lo && (lo, hi) != (0.1, 0.2));
    assert!(
        h.state().address().contains("&p1.range="),
        "{}",
        h.state().address()
    );
    assert!(!h.state().address().contains("NaN"));
}

#[test]
fn a_fixed_range_whose_values_cannot_be_read_lets_the_address_go() {
    let (_a, a) = store_at(2, &TIMES, 0, None);
    let (_b, b) = store_at(2, &[0.0, 5.0], 3, None);
    let mut h = window_of(&format!("store={}&p1.var=oxygen", a.display()), false);
    settle(&mut h);
    h.state_mut().document_mut().panels[0].settings.range = RangeMode::Fixed { lo: 0.1, hi: 0.2 };
    settle(&mut h);
    // the next store's oxygen cannot be read
    let dataset = Dataset::open(&b, None).expect("store b");
    std::fs::remove_dir_all(b.join("fields").join("oxygen")).expect("oxygen goes");
    h.state_mut()
        .open_store(dataset, Some(PageLink::read("p1.var=oxygen")));
    settle(&mut h);
    assert_eq!(
        h.state().document().panels[0].settings.range,
        RangeMode::AllTimes
    );
    assert_eq!(
        h.state().address(),
        format!("store={}&p1.var=oxygen", b.display())
    );
}

#[test]
fn the_budget_of_a_link_sizes_the_atlas() {
    let (_dir, path) = store_at(1, &TIMES, 0, None);
    let store = path.display().to_string();
    let mut h = window_of(&format!("store={store}"), false);
    settle(&mut h);
    let own = h.state().atlas_budget().expect("the window's device");
    let own_slots = h.state().atlas_slots();
    let mut h = window_of(&format!("store={store}&budget=64"), false);
    settle(&mut h);
    assert_eq!(h.state().atlas_budget(), Some(64 << 20));
    assert!(h.state().atlas_slots() < own_slots, "{own_slots}");
    assert_eq!(h.state().address(), format!("store={store}&budget=64"));
    // a new budget makes the atlas again
    h.state_mut().document_mut().shared.budget_mib = Some(32);
    settle(&mut h);
    assert_eq!(h.state().atlas_budget(), Some(32 << 20));
    let slots = h.state().atlas_slots();
    h.state_mut().document_mut().shared.budget_mib = None;
    settle(&mut h);
    assert_eq!(h.state().atlas_budget(), Some(own));
    assert!(h.state().atlas_slots() > slots);
    // a budget which is no number: said, and the device's own
    let mut h = window_of(&format!("store={store}&budget=lots"), false);
    steps(&mut h, 2);
    assert!(says(
        &h,
        "The link's budget=lots is not a whole number of MiB above 0, so the device's own \
         budget is used."
    ));
    settle(&mut h);
    assert_eq!(h.state().atlas_budget(), Some(own));
    assert_eq!(h.state().address(), format!("store={store}"));
}

#[test]
fn a_variable_not_known_is_said_by_the_panel_the_link_gave_it() {
    let (_dir, path) = store_at(2, &TIMES, 0, None);
    let mut h = window_of(
        &format!("store={}&p1.var=glucose&p3.var=nope", path.display()),
        false,
    );
    steps(&mut h, 2);
    assert!(says(
        &h,
        "The link's p3.var=nope is not a variable of this store, so its panel is left out."
    ));
}

#[test]
fn a_growing_store_reopens_at_the_time_shown() {
    let (_dir, path) = store_at(1, &TIMES, 0, Some(3));
    let store = path.display().to_string();
    // it opens at its last written time, which its link leaves out
    let mut h = window_of(&format!("store={store}"), false);
    settle(&mut h);
    assert_eq!(h.state().time(), 2);
    assert_eq!(h.state().address(), format!("store={store}"));
    // the first time shown: in the link, and the link opens at it
    let mut h = window_of(&format!("store={store}&time=0"), false);
    settle(&mut h);
    assert_eq!(h.state().time(), 0);
    assert_eq!(h.state().address(), format!("store={store}&time=0"));
}

#[test]
fn copy_link_of_a_store_on_this_machine_copies_the_link_which_opens_it_here() {
    let (_dir, path) = store_at(1, &TIMES, 0, None);
    let mut h = window_of(&format!("store={}&time=1", path.display()), false);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Copy link").click();
    h.step();
    assert_eq!(
        copied(&h),
        Some(format!("?store={}&time=1", path.display()))
    );
    steps(&mut h, 2);
    assert!(says(
        &h,
        "The link of this view is copied. Its store is a directory on this machine, so no web \
         page can open it: paste it in quotes after voxstrata-studio in a terminal on this \
         machine."
    ));
}

#[test]
fn a_links_scene_and_workers_stay_in_the_address() {
    let (_dir, path) = store_at(1, &TIMES, 0, None);
    let store = path.display().to_string();
    let link = format!("store={store}&scene=lobule&workers=4");
    let mut h = window_of(&link, false);
    settle(&mut h);
    let run = h.state().document().run.clone();
    assert_eq!(
        (run.scene.as_deref(), run.workers),
        (Some("lobule"), Some(4))
    );
    assert_eq!(h.state().address(), link);
}

#[test]
fn the_geometrys_look_restores_from_the_link() {
    let cube = voxstrata_io::testing::geometry_fixture("geometry-cube-quad.zarr");
    let link = format!("store={}&geometry.shown=0", cube.display());
    let mut h = window_of(&link, false);
    settle(&mut h);
    assert!(!h.state().geometry_shown());
    assert_eq!(h.state().address(), link);
}

#[test]
fn the_lines_and_the_vessels_restore_from_the_address() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("perfused.zarr");
    builder(2, &TIMES, 0, None)
        .field("velocity_x", "um/s", |_, _, _, _| 6.0)
        .field("velocity_y", "um/s", |_, _, _, _| 8.0)
        .field("velocity_z", "um/s", |_, _, _, _| 0.0)
        .vessels(VesselSpec {
            start: vec![[20.0, 100.0, 50.0], [20.0, 50.0, 50.0]],
            end: vec![[200.0, 100.0, 50.0], [200.0, 50.0, 50.0]],
            radius: vec![6.0, 5.0],
            tree: vec![0, 1],
            flow: vec![f64::NAN; 2],
            trees: vec!["A".into(), "V".into()],
            lumen: Vec::new(),
        })
        .write(&path);
    let store = path.display().to_string();
    // the pressure lines of one panel, the arrows of the other; one tree, faint and whole
    let link = format!(
        "store={store}&p1.var=glucose&p1.lines.pressure=1&p2.var=oxygen&p2.view=3d&p2.arrows=1\
         &vessels.trees=V&vessels.opacity=0.4&vessels.whole=1"
    );
    let same = |h: &Harness<'static, StudioApp>| {
        let d = h.state().document();
        let lines = |i: usize| {
            let s = &d.panels[i].settings;
            (s.pressure_lines, s.arrows)
        };
        assert_eq!([lines(0), lines(1)], [(true, false), (false, true)]);
        assert_eq!(d.shared.trees, Some(vec!["V".to_owned()]));
        assert!((d.shared.vessel_opacity - 0.4).abs() < 1e-6);
        assert!(d.shared.whole_trees);
    };
    let mut h = window_of(&link, false);
    settle(&mut h);
    same(&h);
    let [lines, arrows] = h.state().flow_drawn();
    assert!(lines > 0 && arrows > 0, "drawn: {lines} {arrows}");
    // a reload opens the address
    let address = h.state().address();
    drop(h);
    let mut h = window_of(&address, false);
    settle(&mut h);
    same(&h);
    assert_eq!(h.state().address(), address);
    // a tree the store has not, and an opacity which is none, are said
    let mut h = window_of(
        &format!("store={store}&vessels.trees=Q&vessels.opacity=thick"),
        false,
    );
    // (the messages go again by themselves)
    steps(&mut h, 3);
    assert!(
        says(
            &h,
            "The link's vessels.opacity=thick is not a share from 0 to 1, so the vessels are \
             opaque."
        ),
        "the opacity"
    );
    assert!(
        says(
            &h,
            "The link's vessels.trees=Q is no tree of this store (A, V), so all of them are shown."
        ),
        "the tree"
    );
    let trees = h.state().document().shared.trees.clone();
    assert_eq!(trees, None, "all of the trees shown");
    for (named, said, shown) in [
        (
            "Q,R",
            "The link's vessels.trees=Q,R are no trees of this store (A, V), so all of them are \
             shown.",
            None,
        ),
        (
            "Q,V,R",
            "The link's vessels.trees=Q,R are no trees of this store (A, V), so they are left out.",
            Some(vec!["V".to_owned()]),
        ),
    ] {
        let mut h = window_of(&format!("store={store}&vessels.trees={named}"), false);
        steps(&mut h, 3);
        assert!(says(&h, said), "{said}");
        assert_eq!(h.state().document().shared.trees, shown);
    }
}

#[test]
fn the_volumes_look_restores_from_the_address() {
    let (_dir, path) = store_at(1, &TIMES, 0, None);
    let link = format!("store={}&p1.view=3d&p1.mode=volume", path.display());
    let mut h = window_of(&link, false);
    settle(&mut h);
    let opened = h.state().volume_look();
    // as it opens, the address names none of it
    assert!(
        !h.state().address().contains("volume."),
        "{}",
        h.state().address()
    );
    // each slider moved by its keys, and the projection by its button
    for (name, key) in [
        ("Opacity from", egui::Key::ArrowRight),
        ("Opacity full at", egui::Key::ArrowLeft),
        ("Density", egui::Key::ArrowRight),
        ("Step", egui::Key::ArrowRight),
    ] {
        h.get_by_role_and_label(Role::Slider, name).focus();
        steps(&mut h, 2);
        for _ in 0..12 {
            h.key_press(key);
            h.step();
        }
    }
    h.get_by_label("MIP").click();
    h.step();
    h.get_by_label("Full").click();
    settle(&mut h);
    let look = h.state().volume_look();
    assert_ne!(look.mode, opened.mode);
    assert!(look.opacity[0] > opened.opacity[0] && look.opacity[1] < opened.opacity[1]);
    assert!(look.density > opened.density && look.step > opened.step);
    let shown = h.state_mut().capture_panel(0).expect("the picture");
    let address = h.state().address();
    drop(h);
    // a reload opens the address: the same picture
    let mut h = window_of(&address, false);
    settle(&mut h);
    let again = h.state().volume_look();
    let near = |a: f32, b: f32, by: f32| (a - b).abs() <= by;
    assert!(
        again.mode == look.mode
            && near(again.opacity[0], look.opacity[0], 0.00051)
            && near(again.opacity[1], look.opacity[1], 0.00051)
            && near(again.density, look.density, look.density * 1e-3)
            && near(again.step, look.step, 0.00051),
        "{again:?} of {look:?} ({address})"
    );
    assert_eq!(h.state().address(), address);
    let redrawn = h.state_mut().capture_panel(0).expect("the picture");
    let far = shown
        .pixels()
        .zip(redrawn.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > 4))
        .count();
    assert_eq!(far, 0, "pixels of another picture");
    // what is no look of a volume is said, and the store's own shown
    let mut h = window_of(
        &format!("{link}&volume.opacity=0.9,0.1&volume.density=0&volume.projection=side"),
        false,
    );
    steps(&mut h, 3);
    for said in [
        "The link's volume.opacity=0.9,0.1 is not two shares from 0 to 1 joined by a comma, the \
         first below the second, so the default opacity is shown.",
        "The link's volume.density=0 is not a number above 0 and at most 1, so the store's own \
         density is shown.",
        "The link's volume.projection=side is not composite or maximum, so the volume is \
         composited.",
    ] {
        assert!(says(&h, said), "{said}");
    }
    assert_eq!(h.state().volume_look(), opened);
}

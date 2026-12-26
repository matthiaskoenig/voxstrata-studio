//! What the window does for either kind of store, voxels (result/5) and a mesh (result/4), on
//! the kind the tests of the capability itself do not show: each here goes by what the user
//! does, so that a capability which works for one kind alone does not pass for both.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::settle;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;
use voxstrata_doc::present::NOT_WRITTEN;
use voxstrata_doc::{Axis, Colormap, Iso, Mode3d, RangeMode, ViewKind};
use voxstrata_io::testing::{Result4Builder, Result5Builder, VesselSpec};
use voxstrata_studio::{Dataset, PageLink, StudioApp};

const TIMES: [f64; 4] = [0.0, 1.0, 2.0, 4.0];

/// A mesh of 4^3 cubes of 10 um (from 0 to 40 um), its `glucose` growing along x and in time
/// (0 to 1 at the first, 3 to 4 at the last), its `oxygen` along z.
fn cubes() -> Result4Builder {
    Result4Builder::cubes([4; 3], 10.0, &TIMES)
        .field("glucose", |t, p| p[0] / 40.0 + f64::from(t))
        .field("oxygen", |_, p| 1.0 + p[2] / 40.0)
}

/// The mesh with a perfusion along x and two vessels.
fn perfused() -> Result4Builder {
    cubes()
        .flow(|p| 1000.0 - 10.0 * p[0], |_| [6.0, 8.0, 0.0])
        .vessels(VesselSpec {
            start: vec![[5.0, 15.0, 30.0], [5.0, 30.0, 30.0]],
            end: vec![[35.0, 15.0, 30.0], [35.0, 30.0, 30.0]],
            radius: vec![3.0, 2.0],
            tree: vec![0, 1],
            flow: vec![f64::NAN; 2],
            trees: vec!["A".into(), "V".into()],
            lumen: Vec::new(),
        })
}

fn written(builder: &Result4Builder) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cubes.zarr");
    builder.write(&path);
    (dir, path)
}

/// The window of the link `link`, reading a store which grows every `every`.
fn window_every(link: &str, every: Duration) -> Harness<'static, StudioApp> {
    let link = link.to_owned();
    Harness::builder()
        .with_size([1280.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::open_link(cc, &link)
                .expect("the window")
                .with_refresh_every(every)
        })
}

fn window(path: &Path, rest: &str) -> Harness<'static, StudioApp> {
    let mut h = window_every(
        &format!("store={}{rest}", path.display()),
        Duration::from_secs(60),
    );
    settle(&mut h);
    h
}

fn until(h: &mut Harness<'static, StudioApp>, what: &str, done: impl Fn(&StudioApp) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited for {what}: {}",
            h.state().unsettled()
        );
        common::step(h);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Whether the window shows a text which holds `text`.
fn says(h: &Harness<'static, StudioApp>, text: &str) -> bool {
    h.query_all_by(|n| {
        n.label().is_some_and(|l| l.contains(text)) || n.value().is_some_and(|v| v.contains(text))
    })
    .next()
    .is_some()
}

#[test]
fn a_growing_mesh_is_followed_at_its_last_time_and_not_before_it() {
    let (_dir, path) = written(&cubes().written(2));
    let mut h = window_every(
        &format!("store={}&time=1", path.display()),
        voxstrata_studio::refresh::EVERY,
    );
    settle(&mut h);
    assert_eq!(h.state().time(), 1);
    cubes().written(3).write(&path);
    until(&mut h, "the next time", |a| a.time() == 2);
    settle(&mut h);
    assert!(!h.state().notes().iter().any(|n| n == NOT_WRITTEN));
    assert!(h.state().refresh_failed().is_none());
    // before the last time it stays
    h.state_mut().set_time(0);
    settle(&mut h);
    cubes().write(&path);
    until(&mut h, "the last time", |a| a.times_written() == Some(4));
    settle(&mut h);
    assert_eq!(h.state().time(), 0);
}

/// How much is drawn in `rect` of `picture` over its darkest pixel.
fn ink(picture: &image::RgbaImage, rect: egui::Rect) -> f32 {
    let (xs, ys) = (rect.x_range(), rect.y_range());
    let xs = (xs.min as u32)..(xs.max as u32);
    let pixels = xs.flat_map(|x| ((ys.min as u32)..(ys.max as u32)).map(move |y| (x, y)));
    let light = |(x, y)| {
        picture.get_pixel(x, y).0[..3]
            .iter()
            .map(|c| f32::from(*c))
            .sum()
    };
    let pixels: Vec<f32> = pixels.map(light).collect();
    let floor = pixels.iter().copied().fold(f32::INFINITY, f32::min);
    pixels.iter().map(|l| l - floor).sum()
}

/// The notice stands over the views, which are dark in every theme: its words are as strong in the
/// light theme as in the dark one, as all text there.
#[test]
fn the_notice_of_a_failed_refresh_is_as_strong_in_both_themes() {
    let of = |theme: &str| {
        let (_dir, path) = written(&cubes().written(1));
        let mut h = window(&path, &format!("&theme={theme}"));
        std::fs::write(path.join("zarr.json"), "{").unwrap();
        h.state_mut().refresh();
        until(&mut h, "the failure", |a| a.refresh_failed().is_some());
        settle(&mut h);
        let words = h.get_by_label_contains(voxstrata_studio::refresh::FAILED);
        let rect = words.rect();
        let picture = h.render().expect("a picture");
        (ink(&picture, rect), rect)
    };
    let ((dark, at), (light, at_light)) = (of("dark"), of("light"));
    assert!((at.height() - at_light.height()).abs() < 0.01);
    let ratio = light / dark;
    assert!(
        (0.9..=1.1).contains(&ratio),
        "light against dark: {ratio:.3}"
    );
}

#[test]
fn a_failed_refresh_of_a_mesh_is_said_until_one_succeeds() {
    let (_dir, path) = written(&cubes().written(1));
    let mut h = window(&path, "");
    std::fs::write(path.join("zarr.json"), "{").unwrap();
    h.state_mut().refresh();
    until(&mut h, "the failure", |a| a.refresh_failed().is_some());
    h.step();
    assert!(says(&h, voxstrata_studio::refresh::FAILED));
    cubes().write(&path);
    h.get_by_role_and_label(Role::Button, "Retry").click();
    until(&mut h, "the store read", |a| a.refresh_failed().is_none());
    settle(&mut h);
    assert!(!says(&h, voxstrata_studio::refresh::FAILED));
}

#[test]
fn the_map_the_range_and_the_log_of_a_mesh_are_chosen_in_the_inspector() {
    let (_dir, path) = written(&cubes());
    let mut h = window(&path, "&p1.var=glucose&time=0");
    let settings = |h: &Harness<'static, StudioApp>| {
        let s = &h.state().document().panels[0].settings;
        (s.colormap, s.range)
    };
    let range = |h: &Harness<'static, StudioApp>| h.state().legend(0).expect("the legend").range;
    assert_eq!(settings(&h), (Colormap::Viridis, RangeMode::AllTimes));
    assert_eq!(range(&h), [0.0, 4.0], "of all times");
    let before = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_role_and_label(Role::ComboBox, "Colour map")
        .click();
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "magma").click();
    settle(&mut h);
    assert_eq!(settings(&h).0, Colormap::Magma);
    assert_ne!(before, h.state_mut().capture_panel(0).expect("the panel"));
    h.get_by_label("This time").click();
    settle(&mut h);
    assert_eq!(range(&h), [0.0, 1.0], "of the first time");
    h.state_mut().set_time(3);
    settle(&mut h);
    assert_eq!(range(&h), [3.0, 4.0], "of the last");
    // an end entered fixes it
    h.get_by_role_and_label(Role::SpinButton, "Range to")
        .increment_accesskit();
    settle(&mut h);
    let RangeMode::Fixed { lo, hi } = settings(&h).1 else {
        panic!("an end entered fixes the range: {:?}", settings(&h));
    };
    assert!(lo == 3.0 && hi > 4.0, "{lo} {hi}");
    // a range too narrow for log
    let h = window(&path, "&p1.var=glucose&p1.scale=log&p1.range=2,2.001");
    assert!(!h.state().legend(0).expect("the legend").log);
    assert!(says(&h, "linear: the range is too narrow for log"));
}

#[test]
fn the_slice_bar_moves_the_plane_through_a_mesh() {
    let (_dir, path) = written(&cubes());
    let mut h = window(&path, "&p1.var=oxygen");
    assert_eq!(h.state().slice_position(), Some(20.0), "at mid-height");
    h.get_by_role_and_label(Role::Slider, "Slice position")
        .focus();
    h.step();
    for (key, modifiers, at) in [
        (egui::Key::ArrowRight, egui::Modifiers::SHIFT, 20.1),
        (egui::Key::ArrowLeft, egui::Modifiers::NONE, 19.7),
        (egui::Key::PageUp, egui::Modifiers::NONE, 23.7),
        (egui::Key::End, egui::Modifiers::NONE, 40.0),
        (egui::Key::Home, egui::Modifiers::NONE, 0.0),
    ] {
        h.key_press_modifiers(modifiers, key);
        h.step();
        assert_eq!(h.state().slice_position(), Some(at), "{key:?}");
    }
    // the mesh is drawn on both of its bounds
    for at in [0.0, 40.0] {
        h.state_mut().document_mut().shared.slice.position_um[2] = Some(at);
        settle(&mut h);
        assert!(
            h.state().notes().is_empty(),
            "{at}: {:?}",
            h.state().notes()
        );
    }
    // across x and y, z points up: the oxygen, which grows along z, is brighter above
    for axis in ["x", "y"] {
        h.get_by_role_and_label(Role::Tab, axis).click();
        settle(&mut h);
        assert_eq!(h.state().slice_position(), Some(20.0), "{axis}: its own");
        let chrome = h.state().panel_chrome(0).expect("the panel");
        let slice = chrome.slice.expect("the slice");
        let picture = h.state_mut().capture_panel(0).expect("the picture");
        let scale = picture.width() as f32 / chrome.panel.width();
        let light = |y: f32| {
            let at =
                (egui::pos2(slice.left() + 0.42 * slice.width(), y) - chrome.panel.min) * scale;
            let p = picture.get_pixel(at.x as u32, at.y as u32).0;
            u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])
        };
        let (top, bottom) = (
            light(slice.top() + 0.08 * slice.height()),
            light(slice.bottom() - 0.08 * slice.height()),
        );
        assert!(top > bottom + 100, "{axis}: {top} above, {bottom} below");
    }
    // a position beyond the mesh is its bound
    let h = window(&path, "&slice=z:500");
    assert_eq!(h.state().slice_position(), Some(40.0));
}

#[test]
fn iso_levels_of_a_mesh_are_entered_and_say_why_they_draw_nothing() {
    let (_dir, path) = written(&cubes());
    // every level below the values of the time shown
    let h = window(
        &path,
        "&p1.var=glucose&p1.view=3d&p1.mode=iso&p1.range=0,2&time=4",
    );
    assert!(
        says(&h, "its values lie between 3.00\u{a0}mM and 4.00\u{a0}mM."),
        "{:?}",
        h.state().notes()
    );
    let mut h = window(&path, "&p1.var=glucose&p1.view=3d&p1.mode=iso&time=4");
    let marks = |h: &Harness<'static, StudioApp>| h.state().legend(0).expect("the legend").marks;
    assert_eq!(
        marks(&h),
        [1.0, 2.0, 3.0],
        "a quarter, half, three quarters"
    );
    let ids: Vec<_> = h
        .query_all_by_role(Role::TextInput)
        .filter(|n| n.accesskit_node().label().as_deref() == Some("Iso"))
        .map(|n| n.accesskit_node().id())
        .collect();
    assert_eq!(ids.len(), 3, "a field a level");
    for (id, typed) in [(ids[0], Some("3.5")), (ids[1], None)] {
        h.get_by(|n| n.id() == id).click();
        h.step();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.key_press(egui::Key::Backspace);
        if let Some(typed) = typed {
            h.get_by(|n| n.id() == id).type_text(typed);
        }
        h.key_press(egui::Key::Enter);
        settle(&mut h);
    }
    assert_eq!(
        h.state().document().panels[0].settings.iso,
        [Iso::At(3.5), Iso::Off, Iso::Auto]
    );
    assert_eq!(marks(&h), [3.5, 3.0]);
    // the levels stay in units whatever the range
    h.get_by_label("This time").click();
    settle(&mut h);
    assert!(marks(&h).contains(&3.5), "{:?}", marks(&h));
    // between the surfaces a click pins nothing, and says what to click
    h.state_mut().document_mut().shared.tissue_opacity = 0.0;
    h.state_mut().document_mut().panels[0].settings.iso = [Iso::At(3.98), Iso::Off, Iso::Off];
    settle(&mut h);
    let panel = h.state().panel_chrome(0).expect("the panel").panel;
    let beside = egui::pos2(panel.left() + 30.0, panel.center().y);
    h.hover_at(beside);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: beside,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    let start = Instant::now();
    while !says(&h, "Click a surface to pin a point.") {
        assert!(start.elapsed() < Duration::from_secs(30), "not said");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.state().pinned().is_empty());
}

#[test]
fn the_view_of_a_mesh_restores_from_the_url_alone() {
    let (_dir, path) = written(&perfused());
    let store = path.display().to_string();
    let link = format!(
        "store={store}&p1.var=oxygen&p1.lines.pressure=1&p2.var=glucose&p2.view=3d&p2.arrows=1\
         &time=2.4&pins=12.5,30,20;10,20,15&slice=y:15&cam=20,20,20,30,20,150\
         &vessels.trees=V&vessels.opacity=0.4&vessels.whole=1"
    );
    let mut h = window_every(&link, Duration::from_secs(60));
    let mut address = String::new();
    // the link, then the address it wrote: a reload
    for _ in 0..2 {
        settle(&mut h);
        let d = h.state().document().clone();
        let names: Vec<&str> = d.panels.iter().map(|p| p.variable.as_str()).collect();
        assert_eq!(names, ["oxygen", "glucose"]);
        assert_eq!(d.panels[0].settings.view, ViewKind::TwoD);
        assert_eq!(d.panels[1].settings.view, ViewKind::ThreeD);
        assert_eq!(d.shared.slice.axis, Axis::Y);
        assert_eq!(h.state().slice_position(), Some(15.0));
        assert_eq!(h.state().time(), 2, "the output time nearest 2.4 s");
        assert_eq!(h.state().pinned(), [[12.5, 30.0, 20.0], [10.0, 20.0, 15.0]]);
        assert_eq!(d.shared.camera.expect("the camera").target, [20.0; 3]);
        assert_eq!(d.shared.trees, Some(vec!["V".to_owned()]));
        assert!(d.shared.whole_trees && (d.shared.vessel_opacity - 0.4).abs() < 1e-6);
        let [lines, arrows] = h.state().flow_drawn();
        assert!(lines > 0 && arrows > 0, "drawn: {lines} {arrows}");
        assert_eq!(h.state().tubes_drawn(), 1, "one tree");
        address = h.state().address();
        h = window_every(&address, Duration::from_secs(60));
    }
    settle(&mut h);
    assert_eq!(h.state().address(), address);
}

#[test]
fn a_mesh_plays_by_itself_where_its_link_asks_and_takes_the_sessions_choices() {
    let (_dir, path) = written(&cubes());
    let mut h = window_every(
        &format!("store={}&autoplay=1", path.display()),
        Duration::from_secs(60),
    );
    until(&mut h, "playback", |a| a.playing() && a.time() > 0);
    h.state_mut().set_playing(false);
    {
        let d = h.state_mut().document_mut();
        d.shared.loop_ = false;
        d.shared.speed = 5.0;
        let s = &mut d.panels[0].settings;
        s.colormap = Colormap::Magma;
        s.range = RangeMode::ThisTime;
        s.edges = Some(false);
    }
    settle(&mut h);
    // the next store, a mesh too
    let (_other, other) = written(&cubes());
    let dataset = Dataset::open(&other, None).expect("the other store");
    h.state_mut()
        .open_store(dataset, Some(PageLink::read("p1.var=glucose")));
    settle(&mut h);
    let d = h.state().document();
    assert!(!d.shared.loop_);
    assert_eq!(d.shared.speed, 5.0);
    let s = &d.panels[0].settings;
    assert_eq!(
        (s.colormap, s.range, s.edges),
        (Colormap::Magma, RangeMode::ThisTime, Some(false))
    );
    // not looping: Play at the end starts from the first time, and ends at the last
    h.state_mut().set_time(3);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Play").click();
    h.step();
    assert_eq!(h.state().time(), 0);
    until(&mut h, "the end", |a| !a.playing());
    assert_eq!(h.state().time(), 3);
}

#[test]
fn a_mesh_without_flow_or_vessels_offers_none() {
    let (_dir, path) = written(&cubes());
    let h = window(
        &path,
        "&p1.view=3d&p1.lines.pressure=1&p1.arrows=1&p1.lines.flow=1",
    );
    for control in [
        "Pressure lines",
        "Flow arrows",
        "Vessel trees",
        "Vessel opacity",
    ] {
        assert!(h.query_by_label(control).is_none(), "{control}");
    }
    assert_eq!(h.state().flow_drawn(), [0, 0]);
    assert_eq!(h.state().tubes_drawn(), 0);
}

#[test]
fn the_iso_surfaces_of_a_mesh_lie_inside_its_see_through_boundary() {
    let (_dir, path) = written(&cubes());
    let mut h = window(
        &path,
        "&p1.var=oxygen&p1.view=3d&p1.mode=iso&p1.edges=0&bounds=0",
    );
    let mut picture = |opacity: f32| {
        let d = h.state_mut().document_mut();
        assert_eq!(d.panels[0].settings.mode, Mode3d::Iso);
        d.shared.tissue_opacity = opacity;
        settle(&mut h);
        h.state_mut().capture_panel(0).expect("the panel")
    };
    let [clear, half, opaque] = [picture(0.0), picture(0.5), picture(1.0)];
    let background = *clear.get_pixel(clear.width() / 2, clear.height() - 4);
    let drawn = |p: &image::RgbaImage| p.pixels().filter(|&&q| q != background).count();
    assert!(
        drawn(&clear) > 1000,
        "the surfaces alone: {}",
        drawn(&clear)
    );
    assert!(drawn(&half) > drawn(&clear), "the boundary around them");
    let differ = |a: &image::RgbaImage, b: &image::RgbaImage| {
        a.pixels().zip(b.pixels()).filter(|(a, b)| a != b).count()
    };
    assert!(differ(&half, &opaque) > 1000, "hidden by it once opaque");
}

#[test]
fn a_pin_on_voxels_same_at_every_time_has_no_time_course() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("voxels.zarr");
    Result5Builder::new([16, 16, 8], 5.0, &TIMES)
        .field("glucose", "mM", |t, _, _, x| (t + x) as f32)
        .property("pressure", "Pa", |_, _, x| x as f32)
        .write(&path);
    let mut h = window(&path, "&p1.var=glucose&p2.var=pressure&pins=30,40,45");
    let lanes = |h: &Harness<'static, StudioApp>| {
        let report = h.state().report();
        let lanes = report["courses"].as_array().expect("the courses").clone();
        lanes
            .iter()
            .map(|l| l["variable"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(lanes(&h), [json!("glucose")]);
    h.get_by_role_and_label(Role::Button, "Remove glucose")
        .click();
    settle(&mut h);
    assert!(lanes(&h).is_empty());
    assert!(says(&h, "so they have no time course"));
}

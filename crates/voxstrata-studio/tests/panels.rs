//! Panels: one per variable, laid out by their number; chips to add, switch and remove them;
//! shared time, slice and camera; per-panel settings in a popover, applied to all at will.

mod common;

use common::{assert_apart, settle};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use voxstrata_doc::CameraState;
use voxstrata_io::testing::Result5Builder;
use voxstrata_studio::panels::layout;
use voxstrata_studio::{Dataset, StudioApp};

#[test]
fn layout_by_the_number_of_variables() {
    let close = |a: f32, b: f32| (a - b).abs() < 1e-5;
    for width in [1280.0, 600.0] {
        for n in 1..=9usize {
            let rects = layout(n, width);
            assert_eq!(rects.len(), n);
            // within the area, none overlapping
            for (i, r) in rects.iter().enumerate() {
                assert!(r.min.x >= 0.0 && r.max.x <= 1.0 + 1e-6 && r.max.y <= 1.0 + 1e-6);
                for s in &rects[i + 1..] {
                    assert!(r.intersect(*s).area() < 1e-6, "{n} at {width}: {r:?} {s:?}");
                }
            }
        }
    }
    assert_eq!(
        layout(1, 1280.0)[0],
        egui::Rect::from_min_max([0.0, 0.0].into(), [1.0, 1.0].into())
    );
    // two: side by side, stacked when narrow
    let wide = layout(2, 1280.0);
    assert!(close(wide[0].width(), 0.5) && close(wide[0].height(), 1.0));
    let narrow = layout(2, 600.0);
    assert!(close(narrow[0].width(), 1.0) && close(narrow[0].height(), 0.5));
    // three and four: a 2 x 2 grid
    for n in [3, 4] {
        assert!(
            layout(n, 1280.0)
                .iter()
                .all(|r| close(r.width(), 0.5) && close(r.height(), 0.5))
        );
    }
    // more: ceil(sqrt(n)) columns
    assert!(
        layout(5, 1280.0)
            .iter()
            .all(|r| close(r.width(), 1.0 / 3.0))
    );
    assert!(
        layout(9, 1280.0)
            .iter()
            .all(|r| close(r.width(), 1.0 / 3.0) && close(r.height(), 1.0 / 3.0))
    );
    assert!(
        layout(8, 1280.0)
            .iter()
            .all(|r| close(r.height(), 1.0 / 3.0))
    );
}

/// A store of three fields and a property (40 x 24 x 9 voxels of 5 um, four times).
fn store(fields: usize) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lobule.zarr");
    let names = [
        "glucose", "oxygen", "lactate", "urea", "bile", "ammonia", "ATP", "insulin",
    ];
    let mut builder = Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0, 2.0, 4.0]);
    for (k, name) in names.iter().take(fields).enumerate() {
        builder = builder.field(name, "mM", move |t, z, y, x| {
            (k as u32 * 7 + t + x + y + z) as f32 / 10.0
        });
    }
    builder = builder.property("pressure", "Pa", |z, y, x| (x + y + z) as f32);
    builder.write(&path);
    (dir, path)
}

fn harness_of(path: &std::path::Path, size: [f32; 2]) -> Harness<'static, StudioApp> {
    let path = path.to_owned();
    Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&path, Some("glucose")).expect("the store opens");
            StudioApp::new(cc, dataset).expect("the window")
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

/// Add variable `name` by the Add chip's list.
fn add(h: &mut Harness<'static, StudioApp>, name: &str) {
    h.get_by_role_and_label(Role::Button, "Add a variable")
        .click();
    settle(h);
    h.get_by_label(&format!("Add {name}")).click();
    settle(h);
}

#[test]
fn variables_are_added_removed_and_in_the_document() {
    let (_dir, path) = store(3);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    assert_eq!(variables(&h), vec!["glucose"]);
    // the last variable has no remove button
    assert!(h.query_by_label("Remove glucose").is_none());
    add(&mut h, "oxygen");
    settle(&mut h);
    assert_eq!(variables(&h), vec!["glucose", "oxygen"]);
    assert!(h.query_by_label_contains("Panel 2: oxygen").is_some());
    // a chip's list switches its panel in place
    h.get_by_role_and_label(Role::Button, "Variable oxygen")
        .click();
    settle(&mut h);
    h.get_by_label("Show lactate in panel 2").click();
    settle(&mut h);
    assert_eq!(variables(&h), vec!["glucose", "lactate"]);
    h.get_by_role_and_label(Role::Button, "Remove glucose")
        .click();
    settle(&mut h);
    assert_eq!(variables(&h), vec!["lactate"]);
}

#[test]
fn adding_the_last_variable_focuses_its_chip() {
    let (_dir, path) = store(2);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    add(&mut h, "oxygen");
    settle(&mut h);
    // the last of the store's variables (a property): Add is off, its chip has the focus
    add(&mut h, "pressure");
    settle(&mut h);
    assert_eq!(variables(&h), vec!["glucose", "oxygen", "pressure"]);
    assert!(
        h.get_by_role_and_label(Role::Button, "Variable pressure")
            .is_focused()
    );
    assert!(
        h.get_by_role_and_label(Role::Button, "Add a variable")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn variables_by_keyboard() {
    let (_dir, path) = store(3);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    add(&mut h, "oxygen");
    settle(&mut h);
    // the chip focused, Delete removes its variable and the focus goes to the chip before it
    h.get_by_role_and_label(Role::Button, "Variable oxygen")
        .focus();
    settle(&mut h);
    h.key_press(egui::Key::Delete);
    settle(&mut h);
    settle(&mut h);
    assert_eq!(variables(&h), vec!["glucose"]);
    assert!(
        h.get_by_role_and_label(Role::Button, "Variable glucose")
            .is_focused()
    );
}

#[test]
fn panels_share_the_time_and_the_slice() {
    let (_dir, path) = store(2);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    add(&mut h, "oxygen");
    settle(&mut h);
    h.state_mut().set_time(2);
    settle(&mut h);
    // every panel's label shows the one time, every panel's slice the one plane
    let shown = h.state().panel_times();
    assert_eq!(shown, vec![2, 2]);
    let planes = h.state_mut().panel_slices();
    assert_eq!(planes.len(), 2);
    assert_eq!(planes[0], planes[1]);
}

#[test]
fn turning_one_panel_turns_all_3d_panels() {
    let (_dir, path) = store(2);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    add(&mut h, "oxygen");
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Show all panels in 3D")
        .click();
    settle(&mut h);
    let before = h.state().camera(1);
    let canvas = h
        .get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .rect();
    h.drag_at(canvas.center());
    h.step();
    h.hover_at(canvas.center() + egui::vec2(80.0, 10.0));
    h.step();
    h.drop_at(canvas.center() + egui::vec2(80.0, 10.0));
    settle(&mut h);
    let (first, second) = (h.state().camera(0), h.state().camera(1));
    assert_ne!(before, second, "the second panel turned too");
    assert_eq!(first, second);
    assert!(h.state().document().shared.camera.is_some());
}

#[test]
fn apply_to_all_panels_copies_a_panels_settings() {
    let (_dir, path) = store(2);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    add(&mut h, "oxygen");
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Settings of panel 2")
        .click();
    settle(&mut h);
    // (the popover's switch: the inspector of the panel selected has one too)
    h.query_all_by_label("Log scale of panel 2")
        .last()
        .expect("the popover's log switch")
        .click();
    settle(&mut h);
    assert_eq!(h.state().document().panels[1].settings.log, Some(true));
    assert_eq!(h.state().document().panels[0].settings.log, None);
    h.get_by_role_and_label(Role::Button, "Apply to all panels")
        .click();
    settle(&mut h);
    let logs = h.state().document().panels.iter().map(|p| p.settings.log);
    assert!(logs.into_iter().all(|log| log == Some(true)));
}

#[test]
fn the_settings_popover_closes_on_escape_and_outside() {
    let (_dir, path) = store(2);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    add(&mut h, "oxygen");
    settle(&mut h);
    let open = |h: &Harness<'static, StudioApp>| h.query_by_label("Apply to all panels").is_some();
    h.get_by_role_and_label(Role::Button, "Settings of panel 2")
        .click();
    settle(&mut h);
    assert!(open(&h));
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(!open(&h));
    h.get_by_role_and_label(Role::Button, "Settings of panel 2")
        .click();
    settle(&mut h);
    assert!(open(&h));
    click_at(&h, egui::pos2(5.0, 795.0));
    settle(&mut h);
    assert!(!open(&h));
}

/// A click of the primary button at `pos`.
fn click_at(h: &Harness<'static, StudioApp>, pos: egui::Pos2) {
    h.hover_at(pos);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
}

#[test]
fn eight_panels_share_the_atlas_without_thrashing() {
    let (_dir, path) = store(8);
    let path2 = path.clone();
    let mut h = Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&path2, Some("glucose")).expect("the store opens");
            StudioApp::new(cc, dataset)
                .expect("the window")
                .with_web_budgets()
        });
    let names = [
        "glucose", "oxygen", "lactate", "urea", "bile", "ammonia", "ATP", "insulin",
    ];
    h.state_mut().show_variables(&names);
    settle(&mut h);
    assert_eq!(variables(&h), names);
    let uploads = h.state().uploads_total();
    for _ in 0..60 {
        h.step();
    }
    assert_eq!(
        h.state().uploads_total(),
        uploads,
        "no brick was uploaded again"
    );
}

#[test]
fn eight_panels_on_a_store_too_large_for_level_0_draw_coarser_with_their_note() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.zarr");
    let names = [
        "glucose", "oxygen", "lactate", "urea", "bile", "ammonia", "ATP", "insulin",
    ];
    // 9 bricks of level 0, 4 of level 1 and 1 of level 2 a field
    let mut builder = Result5Builder::new([192, 192, 9], 5.0, &[0.0]);
    for (k, name) in names.iter().enumerate() {
        builder = builder.field(name, "mM", move |_, z, y, x| {
            (k as u32 * 7 + x + y + z) as f32 / 10.0
        });
    }
    builder.write(&path);
    let mut h = harness_of(&path, [1800.0, 1200.0]);
    settle(&mut h);
    h.state_mut().show_variables(&names);
    // an atlas of fewer bricks than level 0 of all of them
    h.state_mut().document_mut().shared.budget_mib = Some(24);
    settle(&mut h);
    let brick = 64 * 64 * 64 * 2;
    let capacity = h.state().atlas_budget().expect("the window's device") / brick;
    assert!(capacity < 8 * 9, "an atlas of {capacity} bricks");
    let says = |h: &Harness<'static, StudioApp>, k: usize| {
        let notes = h.state().panel_notes(k);
        notes.iter().any(|n| n.starts_with("Drawn from level "))
    };
    for three_d in [false, true] {
        if three_d {
            h.state_mut().set_all_3d();
            // near enough that a voxel is more than a pixel
            h.state_mut().document_mut().shared.camera = Some(CameraState {
                target: [490.0, 500.0, 50.0],
                yaw: 40.0,
                pitch: 60.0,
                distance: 900.0,
            });
        }
        settle(&mut h);
        for k in 0..8 {
            assert!(
                says(&h, k),
                "3D {three_d}: panel {k}: {:?}",
                h.state().panel_notes(k)
            );
        }
        // and they rest: no panel takes the bricks of another
        let uploads = h.state().uploads_total();
        for _ in 0..60 {
            h.step();
        }
        assert_eq!(h.state().uploads_total(), uploads, "3D {three_d}: at rest");
    }
}

fn snapshot(path: &std::path::Path, size: [f32; 2], dark: bool, name: &str) -> SnapshotResults {
    let mut h = harness_of(path, size);
    if !dark {
        h.state_mut().set_light();
    }
    settle(&mut h);
    h.state_mut()
        .show_variables(&["glucose", "oxygen", "lactate"]);
    settle(&mut h);
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    let mut results = SnapshotResults::new();
    results.add(common::window_snapshot(&mut h, name));
    results
}

#[test]
fn layout_at_390_px_and_1280_px() {
    let (_dir, path) = store(3);
    let mut all = SnapshotResults::new();
    for (size, label) in [([390.0, 844.0], "390"), ([1280.0, 800.0], "1280")] {
        for (dark, theme) in [(true, "dark"), (false, "light")] {
            let results = snapshot(&path, size, dark, &format!("panels_{label}_{theme}"));
            all.extend(results);
        }
    }
    check(all);
}

#[test]
fn layout_of_three_panels_at_760_px() {
    // the narrowest: both side panels are open
    let (_dir, path) = store(3);
    let mut all = SnapshotResults::new();
    for (dark, name) in [(true, "panels_760_dark"), (false, "panels_760_light")] {
        all.extend(snapshot(&path, [760.0, 640.0], dark, name));
    }
    check(all);
}

/// The snapshots compared, unless the run compares none (a GPU other than the reference's).
fn check(results: SnapshotResults) {
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

#[test]
fn overlays_the_scale_bar_and_the_slice_keep_apart_at_every_width() {
    let (_dir, path) = store(4);
    let names = ["glucose", "oxygen", "lactate", "urea"];
    for width in [390.0, 560.0, 760.0, 1024.0, 1280.0, 1600.0] {
        let mut h = harness_of(&path, [width, 800.0]);
        settle(&mut h);
        for n in 1..=4 {
            h.state_mut().show_variables(&names[..n]);
            settle(&mut h);
            for index in 0..n {
                let chrome = h.state().panel_chrome(index).expect("the panel's chrome");
                let what = format!("{n} panels at {width} pt, panel {index}");
                assert!(chrome.slice.is_some(), "{what}: a slice");
                // a panel wide enough has its scale bar, and its legend
                if chrome.panel.width() > 200.0 {
                    assert!(chrome.scale_bar.is_some(), "{what}: a scale bar");
                }
                // a panel wide enough has its legend: over it, or in the side panel where it is
                // too low for it
                if chrome.panel.width() > 360.0 {
                    match h.state().legend(index).map(|l| l.place) {
                        Some(voxstrata_studio::LegendPlace::Panel(_)) => assert!(
                            chrome.overlays.iter().any(|(c, _)| *c == "br"),
                            "{what}: a legend over it"
                        ),
                        Some(voxstrata_studio::LegendPlace::SidePanel(_)) => {}
                        None => panic!("{what}: a legend"),
                    }
                }
                assert_apart(&h, index, &what);
            }
        }
    }
}

#[test]
fn the_search_field_drops_its_shortcut_where_both_do_not_fit() {
    let (_dir, path) = store(1);
    for (width, shortcut) in [(1280.0, true), (720.0, false)] {
        let mut h = harness_of(&path, [width, 800.0]);
        settle(&mut h);
        assert_eq!(
            h.query_by_label("Ctrl K").is_some(),
            shortcut,
            "the shortcut at {width} pt"
        );
    }
}

#[test]
fn a_voxel_document_keeps_its_3d_mode_while_its_variables_open() {
    use voxstrata_doc::{Mode3d, ViewKind};
    let (_dir, path) = store(3);
    for mode in [Mode3d::Iso, Mode3d::Volume] {
        let mut h = harness_of(&path, [1280.0, 800.0]);
        settle(&mut h);
        // a document of three panels in 3D, in `mode`: the two variables not shown yet open
        h.state_mut()
            .show_variables(&["glucose", "oxygen", "lactate"]);
        for panel in &mut h.state_mut().document_mut().panels {
            panel.settings.view = ViewKind::ThreeD;
            panel.settings.mode = mode;
        }
        let modes = |h: &Harness<'static, StudioApp>| -> Vec<Mode3d> {
            h.state()
                .document()
                .panels
                .iter()
                .map(|p| p.settings.mode)
                .collect()
        };
        h.step();
        assert_eq!(modes(&h), [mode; 3], "while they open");
        settle(&mut h);
        assert_eq!(modes(&h), [mode; 3], "once they opened");
    }
}

#[test]
fn a_flat_voxel_store_in_the_iso_mode_opens_in_the_cutaway() {
    use voxstrata_doc::{Mode3d, ViewKind};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flat.zarr");
    Result5Builder::new([40, 24, 1], 5.0, &[0.0])
        .field("glucose", "mM", |_, _, y, x| (x + y) as f32)
        .write(&path);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    for panel in &mut h.state_mut().document_mut().panels {
        panel.settings.view = ViewKind::ThreeD;
        panel.settings.mode = Mode3d::Iso;
    }
    settle(&mut h);
    assert_eq!(
        h.state().document().panels[0].settings.mode,
        Mode3d::Cutaway
    );
}

#[test]
fn the_report_places_each_panels_2d_3d_toggle() {
    // a page's test clicks the 3D half of the toggle the report places
    let (_dir, path) = store(1);
    let mut h = Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&path, Some("glucose")).expect("the store opens");
            StudioApp::new(cc, dataset).expect("the window")
        });
    settle(&mut h);
    let report = h.state().report();
    let toggle = &report["places"]["view_toggles"][0];
    let [x0, y0, x1, y1] = [0, 1, 2, 3].map(|k| toggle[k].as_f64().expect("a rect") as f32);
    let panel = h.state().panel_chrome(0).expect("the panel").panel;
    assert!(panel.contains(egui::pos2(x0, y0)) && panel.contains(egui::pos2(x1, y1)));
    click_at(&h, egui::pos2(x1 - (x1 - x0) / 4.0, (y0 + y1) / 2.0));
    settle(&mut h);
    assert_eq!(
        h.state().document().panels[0].settings.view,
        voxstrata_doc::ViewKind::ThreeD
    );
}

/// Hover `at` and step until the probe reads a value there.
fn probe_at(h: &mut Harness<'static, StudioApp>, at: egui::Pos2) {
    h.hover_at(at);
    let start = std::time::Instant::now();
    loop {
        h.step();
        let report = h.state().report();
        if report["probe"]["values"][0][1].is_number() {
            break;
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "the probe never read at {at:?}: {}",
            report["probe"]
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    settle(h);
}

/// Where the overlay `key` of panel `index` that comes and goes was drawn last.
fn floating(h: &Harness<'static, StudioApp>, index: usize, key: &str) -> Option<egui::Rect> {
    let chrome = h.state().panel_chrome(index).expect("the panel's chrome");
    chrome
        .floating
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, r)| *r)
}

#[test]
fn the_probe_readout_leaves_the_pointer_to_the_panel_under_it() {
    let (_dir, path) = store(1);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    // the slice zoomed in to fill the panel: a value under the readout too
    h.state_mut().document_mut().shared.view2d = Some(voxstrata_doc::View2d {
        axis: voxstrata_doc::Axis::Z,
        centre_um: [100.0, 60.0],
        um_per_point: 0.05,
    });
    settle(&mut h);
    let panel = h.state().panel_chrome(0).expect("the panel").panel;
    probe_at(&mut h, panel.center());
    let readout = floating(&h, 0, "probe").expect("the readout");
    // the pointer under the readout's text: the panel keeps it, the probe reads on, frame
    // after frame
    let under = h
        .get_by_label_contains("\u{00b5}m \u{00b7} level")
        .rect()
        .center();
    assert!(readout.contains(under), "{under:?} in {readout:?}");
    h.hover_at(under);
    for frame in 0..30 {
        h.step();
        let report = h.state().report();
        assert!(
            report["probe"]["values"][0][1].is_number(),
            "frame {frame} under the readout: {}",
            report["probe"]
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // and a click there is the panel's: it pins the point under it, or says why not
    h.event(egui::Event::PointerButton {
        pos: readout.center(),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.event(egui::Event::PointerButton {
        pos: readout.center(),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    let start = std::time::Instant::now();
    loop {
        h.step();
        let pinned = h.state().report()["pins"]
            .as_array()
            .is_some_and(|p| !p.is_empty());
        if pinned || h.query_by_label_contains("not on the grid").is_some() {
            break;
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(30),
            "a click under the readout did not reach the panel"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// A store whose panels say things at time 1: level 0 is written every other time only, and
/// its voxels are small enough that their edges are hidden in a narrow panel.
fn store_with_notes() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lobule.zarr");
    Result5Builder::new([320, 200, 9], 5.0, &[0.0, 1.0, 2.0, 4.0])
        .level0_every(2)
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0)
        .field("oxygen", "mM", |t, z, y, x| {
            (t + 2 * x + y + z) as f32 / 10.0
        })
        .write(&path);
    (dir, path)
}

#[test]
fn the_notes_sit_below_the_controls_and_never_meet_the_probe() {
    let (_dir, path) = store_with_notes();
    // a narrow panel, a short one (the notes and the readout vie for its height) and two wide
    // ones
    for (size, shown) in [
        ([360.0, 640.0], 1),
        ([480.0, 440.0], 1),
        ([1440.0, 900.0], 2),
    ] {
        let mut h = harness_of(&path, size);
        h.state_mut()
            .show_variables(&["glucose", "oxygen"][..shown]);
        h.state_mut().set_time(1);
        // the voxels' edges asked for: hidden where they are too small, and said so
        h.state_mut().document_mut().panels[0].settings.edges = Some(true);
        settle(&mut h);
        let chrome = h.state().panel_chrome(0).expect("the panel");
        let what = format!("at {size:?}: {:?}", h.state().notes());
        assert!(!h.state().notes().is_empty(), "{what}");
        let notes =
            floating(&h, 0, "notes").unwrap_or_else(|| panic!("{what}: no notes in {chrome:?}"));
        // the token gap below the title and the controls
        let head = chrome
            .overlays
            .iter()
            .filter(|(k, _)| *k == "tl" || *k == "tr")
            .map(|(_, r)| r.bottom())
            .fold(f32::MIN, f32::max);
        assert!(
            notes.top() >= head + 4.0 - 0.5,
            "{what}: the notes ({notes:?}) less than the gap below the controls ({head})"
        );
        // with the probe over the panel: the notes, the readout and the overlays at the bottom
        // (the time's too: the readout sits above it) keep apart
        for at in [
            chrome.panel.center(),
            chrome.panel.left_bottom() + egui::vec2(60.0, -80.0),
        ] {
            probe_at(&mut h, at);
            let chrome = h.state().panel_chrome(0).expect("the panel");
            let probe = floating(&h, 0, "probe").expect("the readout");
            let notes = floating(&h, 0, "notes");
            let mut parts: Vec<(&str, egui::Rect)> = vec![("probe", probe)];
            parts.extend(notes.map(|n| ("notes", n)));
            parts.extend(
                chrome
                    .overlays
                    .iter()
                    .filter(|(k, _)| *k != "tr" && *k != "tl")
                    .copied(),
            );
            assert!(
                parts.iter().any(|(k, _)| *k == "bl"),
                "{what}: the time is shown: {parts:?}"
            );
            for (i, (a, ra)) in parts.iter().enumerate() {
                assert!(
                    chrome.panel.contains_rect(*ra),
                    "{what}: the {a} ({ra:?}) beyond its panel"
                );
                for (b, rb) in &parts[i + 1..] {
                    assert!(
                        !ra.intersects(*rb),
                        "{what}, probing at {at:?}: the {a} ({ra:?}) meets the {b} ({rb:?})"
                    );
                }
            }
        }
    }
}

#[test]
fn a_panel_switched_to_another_variable_shows_it() {
    // two fields which run opposite ways: the panel's picture is another when switched (it is
    // not drawn while the new variable opens, and must not keep the old picture after)
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lobule.zarr");
    Result5Builder::new([48, 24, 9], 5.0, &[0.0])
        .field("glucose", "mM", |_, _, _, x| x as f32 / 48.0)
        .field("oxygen", "mM", |_, _, _, x| 1.0 - x as f32 / 48.0)
        .write(&path);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    let shown = |h: &mut Harness<'static, StudioApp>| {
        let rect = h.state().panel_chrome(0).expect("the panel").panel;
        let image = h.render().expect("the window's picture");
        let scale = image.width() as f32 / 1280.0;
        let c = rect.center();
        // a row of pixels across the middle of the panel
        (0..100)
            .map(|k| {
                let x = c.x - 150.0 + 3.0 * k as f32;
                image.get_pixel((x * scale) as u32, (c.y * scale) as u32).0
            })
            .collect::<Vec<_>>()
    };
    let before = shown(&mut h);
    h.state_mut().document_mut().panels[0].variable = "oxygen".to_owned();
    settle(&mut h);
    assert!(h.query_by_label_contains("Panel 1: oxygen").is_some());
    let after = shown(&mut h);
    let changed = before.iter().zip(&after).filter(|(a, b)| a != b).count();
    assert!(
        changed > 50,
        "{changed} of 100 pixels changed: the old picture is shown"
    );
    // the picture shown is the one drawn: the gradient runs the other way
    let left = after[10][0] as i32 + after[10][1] as i32;
    let right = after[90][0] as i32 + after[90][1] as i32;
    let (l0, r0) = (
        before[10][0] as i32 + before[10][1] as i32,
        before[90][0] as i32 + before[90][1] as i32,
    );
    assert!(
        (left - right).signum() == -(l0 - r0).signum(),
        "{before:?} {after:?}"
    );
}

#[test]
fn a_hint_over_a_panel_has_room_clear_of_its_overlays() {
    let (_dir, path) = store(1);
    // the element's sizes in a docs page's column and on a phone
    for size in [[960.0, 600.0], [296.0, 480.0]] {
        for view in ["2D", "3D"] {
            let mut h = harness_of(&path, size);
            settle(&mut h);
            if view == "3D" {
                h.state_mut().document_mut().panels[0].settings.view =
                    voxstrata_doc::ViewKind::ThreeD;
                settle(&mut h);
            }
            let what = format!("{view} at {size:?}");
            let panel = h.state().panel_chrome(0).expect("the panel").panel;
            // the pointer on the panel (the probe's readout drawn), then away from it
            probe_at(&mut h, panel.center());
            assert!(
                floating(&h, 0, "probe").is_some(),
                "{what}: the readout is drawn"
            );
            let with = h.state().panel_chrome(0).expect("the panel");
            // the readout over none of the panel's parts at its bottom: the time, the legend,
            // the scale bar
            let probe = floating(&h, 0, "probe").expect("the readout");
            for (key, r) in with
                .overlays
                .iter()
                .filter(|(k, _)| ["bl", "br"].contains(k))
                .map(|(k, r)| (*k, *r))
                .chain(with.scale_bar.map(|r| ("scale bar", r)))
            {
                assert!(
                    !probe.intersects(r),
                    "{what}: the readout {probe:?} over the {key} at {r:?}"
                );
            }
            h.hover_at(egui::pos2(1.0, size[1] - 1.0));
            settle(&mut h);
            let away = h.state().panel_chrome(0).expect("the panel");
            for (when, chrome) in [("with the readout", &with), ("without it", &away)] {
                // room for the hint's lines somewhere: two across, or more beside
                assert!(
                    chrome
                        .hint_rooms
                        .iter()
                        .any(|r| r.height() >= 48.0 && r.width() >= 100.0),
                    "{what}, {when}: room for a hint in {chrome:?}"
                );
                for room in &chrome.hint_rooms {
                    assert!(
                        panel.contains_rect(*room),
                        "{what}, {when}: {room:?} in the panel {panel:?}"
                    );
                    // (what the pointer brings back is kept clear of too)
                    let drawn = with
                        .overlays
                        .iter()
                        .chain(&with.floating)
                        .chain(&chrome.overlays)
                        .chain(&chrome.floating)
                        .map(|(k, r)| (*k, *r))
                        .chain(chrome.scale_bar.map(|r| ("scale bar", r)))
                        .chain(chrome.view_toggle.map(|r| ("toggle", r)));
                    for (key, r) in drawn {
                        assert!(
                            !room.intersects(r),
                            "{what}, {when}: the room {room:?} covers the {key} at {r:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_low_panel_keeps_the_readout_within_it() {
    // a low element's 3D view: the probe's readout stays whole within the panel however low it
    // is, and what it would cover (the title, which it names, the time, the scale bar) is not
    // drawn under it
    fn walk(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => out.push((
                t.galley.text().to_owned(),
                t.galley.rect.translate(t.pos.to_vec2()),
            )),
            _ => {}
        }
    }
    let (_dir, path) = store(1);
    for height in [380.0, 398.0, 406.0, 414.0, 422.0, 430.0, 480.0] {
        let mut h = harness_of(&path, [296.0, height]);
        h.state_mut().document_mut().panels[0].settings.view = voxstrata_doc::ViewKind::ThreeD;
        settle(&mut h);
        let panel = h.state().panel_chrome(0).expect("the panel").panel;
        probe_at(&mut h, panel.center());
        for _ in 0..3 {
            h.step();
        }
        let chrome = h.state().panel_chrome(0).expect("the panel");
        let readout = floating(&h, 0, "probe").expect("the readout");
        assert!(
            chrome.panel.contains_rect(readout),
            "at {height}: the readout {readout:?} within its panel {:?}",
            chrome.panel
        );
        assert!(
            chrome.scale_bar.is_none_or(|r| !r.intersects(readout)),
            "at {height}: the readout {readout:?} over the scale bar {:?}",
            chrome.scale_bar
        );
        let mut texts = Vec::new();
        for clipped in &h.output().shapes {
            walk(&clipped.shape, &mut texts);
        }
        let under = |name: &str| {
            texts
                .iter()
                .filter(|(text, at)| text == name && readout.intersects(*at))
                .count()
        };
        // (the readout names the variable once itself)
        assert_eq!(
            under("glucose"),
            1,
            "at {height}: the title under the readout"
        );
        assert_eq!(under("t"), 0, "at {height}: the time under the readout");
        // the readout covers no part of the legend nor of the tools: what it would cover is
        // not drawn while it is, as the title and the time; and the panel's parts keep apart
        for (key, r) in &chrome.overlays {
            assert!(
                ["tl", "bl"].contains(key) || !r.intersects(readout),
                "at {height}: the readout {readout:?} over the {key} at {r:?}"
            );
        }
        assert_apart(&h, 0, &format!("at {height}, with the readout"));
        // a hint over the panel, where no room is clear of all its parts, covers neither the
        // tools nor the readout
        if let Some(over) = chrome.hint_over {
            let tools = chrome
                .overlays
                .iter()
                .find(|(k, _)| *k == "tr")
                .expect("tools");
            assert!(
                chrome.panel.contains_rect(over)
                    && !over.intersects(tools.1)
                    && !over.intersects(readout),
                "at {height}: a hint in {over:?} over the tools {:?} or the readout {readout:?}",
                tools.1
            );
        }
        // the pointer away: the parts apart, however low the panel
        h.hover_at(egui::pos2(1.0, height - 1.0));
        settle(&mut h);
        assert_apart(&h, 0, &format!("at {height}"));
    }
}

#[test]
fn the_title_and_the_readout_end_before_the_tools_in_a_narrow_panel() {
    // panels narrow and low (two of a phone, one under the other; two side by side in a low
    // window), each with its tools and its settings' button: neither the title nor the probe's
    // readout, at the panel's top where it is low, reaches under them
    // (of a large tissue: long coordinates)
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tissue.zarr");
    Result5Builder::new([40, 24, 9], 487.3, &[0.0, 1.0])
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0)
        .field("oxygen", "mM", |t, z, y, x| {
            (7 + t + x + y + z) as f32 / 10.0
        })
        .write(&path);
    for (size, view) in [
        ([296.0, 560.0], voxstrata_doc::ViewKind::ThreeD),
        ([500.0, 400.0], voxstrata_doc::ViewKind::ThreeD),
        ([640.0, 400.0], voxstrata_doc::ViewKind::ThreeD),
        ([760.0, 400.0], voxstrata_doc::ViewKind::ThreeD),
        ([820.0, 560.0], voxstrata_doc::ViewKind::ThreeD),
        ([1024.0, 420.0], voxstrata_doc::ViewKind::ThreeD),
    ] {
        let mut h = harness_of(&path, size);
        settle(&mut h);
        h.state_mut().show_variables(&["glucose", "oxygen"]);
        for panel in &mut h.state_mut().document_mut().panels {
            panel.settings.view = view;
        }
        settle(&mut h);
        let what = format!("{view:?} at {size:?}");
        for index in 0..2 {
            assert_apart(&h, index, &format!("{what}, panel {index}"));
        }
        let panel = h.state().panel_chrome(0).expect("the panel").panel;
        probe_at(&mut h, panel.center());
        for _ in 0..3 {
            h.step();
        }
        let chrome = h.state().panel_chrome(0).expect("the panel");
        let readout = floating(&h, 0, "probe").expect("the readout");
        let tools = chrome
            .overlays
            .iter()
            .find(|(k, _)| *k == "tr")
            .expect("the tools")
            .1;
        assert!(
            !readout.intersects(tools.expand(2.0)),
            "{what}: the readout {readout:?} under the tools {tools:?} of {panel:?}"
        );
    }
}

#[test]
fn every_panel_is_named_however_narrow() {
    // three fields in a window whose side panels leave little: where the tools leave no room
    // beside them for a name, the panel's number is with them
    use voxstrata_doc::ViewKind;
    let (_dir, path) = store(3);
    let names = ["glucose", "oxygen", "lactate"];
    for size in [
        [320.0, 700.0],
        [390.0, 844.0],
        [720.0, 640.0],
        [760.0, 400.0],
        [760.0, 800.0],
        [1280.0, 800.0],
    ] {
        for (view, dark) in [
            (ViewKind::TwoD, true),
            (ViewKind::TwoD, false),
            (ViewKind::ThreeD, true),
        ] {
            let mut h = harness_of(&path, size);
            settle(&mut h);
            if !dark {
                h.state_mut().set_light();
            }
            h.state_mut().show_variables(&names);
            for panel in &mut h.state_mut().document_mut().panels {
                panel.settings.view = view;
            }
            settle(&mut h);
            for (index, name) in names.iter().enumerate() {
                let what = format!("{view:?} at {size:?}, dark {dark}, panel {index}");
                let chrome = h.state().panel_chrome(index).expect("the panel");
                let of = |key: &str| {
                    let mut all = chrome.overlays.iter();
                    all.find(|(k, _)| *k == key).map(|(_, r)| *r)
                };
                let tools = of("tr").expect("the tools");
                assert!(chrome.panel.contains_rect(tools), "{what}: {tools:?}");
                // its name, or where there is no room for it its number, which says it on hover
                let (says, within, least) = match of("tl") {
                    Some(title) => {
                        assert!(!title.intersects(tools), "{what}: {title:?} {tools:?}");
                        ((*name).to_owned(), title, 24.0)
                    }
                    None => (format!("Panel {} \u{00b7} {name}", index + 1), tools, 5.0),
                };
                // (the side panels name the field too)
                let label = h
                    .query_all_by_label(&says)
                    .find(|n| within.contains_rect(n.rect()))
                    .unwrap_or_else(|| panic!("{what}: no {says} in {within:?}"));
                assert!(label.rect().width() >= least, "{what}: {:?}", label.rect());
            }
            // it stays as it is: whether the number is there does not hang on itself
            let tools = |h: &Harness<'static, StudioApp>| {
                let chrome = h.state().panel_chrome(0).expect("the panel");
                chrome.overlays.clone()
            };
            let before = tools(&h);
            for _ in 0..4 {
                h.step();
                assert_eq!(tools(&h), before, "{view:?} at {size:?}, dark {dark}");
            }
        }
    }
}

#[test]
fn the_number_of_a_narrow_panel_says_its_name_on_hover() {
    let (_dir, path) = store(3);
    let mut h = harness_of(&path, [760.0, 640.0]);
    settle(&mut h);
    h.state_mut()
        .show_variables(&["glucose", "oxygen", "lactate"]);
    settle(&mut h);
    let named = "Panel 2 \u{00b7} oxygen";
    let chrome = h.state().panel_chrome(1).expect("the panel");
    let panel = chrome.panel;
    let number = h
        .query_all_by_label(named)
        .map(|n| n.rect())
        .find(|r| panel.contains_rect(*r))
        .expect("its number");
    let buttons = h.get_by_label("Settings of panel 2").rect();
    let off = number.center().y - buttons.center().y;
    assert!(off.abs() <= 1.0, "{off} beside the middle of its buttons");
    let before = h.query_all_by_label(named).count();
    h.hover_at(number.center());
    for _ in 0..60 {
        h.step();
    }
    assert_eq!(h.query_all_by_label(named).count(), before + 1, "a tooltip");
}

#[test]
fn the_text_over_the_panels_is_heavier_in_the_light_theme() {
    // all of it, whatever draws it: what takes the plain font there is thinner than the rest
    let (_dir, path) = store(3);
    for size in [[1280.0, 800.0], [760.0, 640.0]] {
        for three_d in [false, true] {
            let mut h = harness_of(&path, size);
            h.state_mut().set_light();
            settle(&mut h);
            h.state_mut()
                .show_variables(&["glucose", "oxygen", "pressure"]);
            if three_d {
                h.state_mut().set_all_3d();
            }
            settle(&mut h);
            let center = h.state().panel_chrome(0).expect("the panel").panel.center();
            probe_at(&mut h, center);
            for _ in 0..3 {
                h.step();
            }
            let mut seen = 0;
            for index in 0..3 {
                let chrome = h.state().panel_chrome(index).expect("the panel");
                let over: Vec<egui::Rect> = chrome
                    .overlays
                    .iter()
                    .chain(&chrome.floating)
                    .map(|(_, r)| *r)
                    .chain(chrome.scale_bar)
                    .map(|r| r.intersect(chrome.panel))
                    .collect();
                for clipped in &h.output().shapes {
                    let egui::Shape::Text(text) = &clipped.shape else {
                        continue;
                    };
                    let job = &text.galley.job;
                    let at = text.visual_bounding_rect();
                    if !over.iter().any(|r| r.expand(1.0).contains_rect(at))
                        || !job.text.chars().any(|c| c.is_ascii_alphanumeric())
                    {
                        continue;
                    }
                    seen += 1;
                    for section in &job.sections {
                        let stated = section.format.coords.as_ref().last().map(|(_, w)| *w);
                        let family = format!("{:?}", section.format.font_id.family);
                        assert!(
                            stated.map_or(family.contains("over-views"), |w| w > 600.0),
                            "{size:?}, 3D {three_d}: {:?} in {family} at {stated:?}",
                            job.text
                        );
                    }
                }
            }
            assert!(seen > 10, "{seen} texts over the panels");
        }
    }
}

#[test]
fn a_pin_behind_the_volume_is_hidden_until_it_is_seen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.zarr");
    Result5Builder::new([32, 32, 32], 5.0, &[0.0])
        .field("glucose", "mM", |_, z, y, x| (x + y + z) as f32 / 100.0)
        .write(&path);
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, Dataset::open(&path, None).unwrap()).unwrap());
    settle(&mut h);
    h.state_mut().set_all_3d();
    {
        // the lower half kept, its cut face up; seen from above
        let shared = &mut h.state_mut().document_mut().shared;
        shared.slice.position_um[2] = Some(80.0);
        shared.side = voxstrata_doc::Side::Low;
    }
    settle(&mut h);
    let eye = h.state().camera(0).eye;
    assert!(eye.z > 80.0, "{eye}");
    // on the cut face; inside the half kept; in the half cut away
    h.state_mut().pin_points(&[
        vec![80.0, 80.0, 80.0],
        vec![80.0, 80.0, 40.0],
        vec![80.0, 80.0, 120.0],
    ]);
    settle(&mut h);
    let numbers = |h: &Harness<'static, StudioApp>| {
        h.state()
            .panel_chrome(0)
            .expect("the panel")
            .markers
            .iter()
            .map(|m| (m.number, m.faded))
            .collect::<Vec<_>>()
    };
    assert_eq!(numbers(&h), [(1, false), (3, true)]);
    // see-through as a cloud it hides none
    h.state_mut().document_mut().panels[0].settings.mode = voxstrata_doc::Mode3d::Volume;
    settle(&mut h);
    assert_eq!(numbers(&h).len(), 3);
    h.state_mut().document_mut().panels[0].settings.mode = voxstrata_doc::Mode3d::Cutaway;
    // the clip taken down to the second: it shows on the cut face, the first is cut away
    h.state_mut().document_mut().shared.slice.position_um[2] = Some(40.0);
    settle(&mut h);
    assert_eq!(numbers(&h), [(1, true), (2, false), (3, true)]);
}

/// A store of a field, a cell value, an observation, a property and the perfusion's pressure.
fn store_of_kinds() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kinds.zarr");
    let v = |z: u32, y: u32, x: u32| (x + y + z) as f32;
    Result5Builder::new([24, 20, 9], 5.0, &[0.0, 1.0, 2.0])
        .field("glucose", "mM", move |t, z, y, x| t as f32 + v(z, y, x))
        .property("porosity", "", v)
        .property("pressure", "Pa", v)
        .write(&path);
    (dir, path)
}

#[test]
fn the_variables_of_a_voxel_store_are_chips_grouped_as_for_fem() {
    let (_dir, path) = store_of_kinds();
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    // added in another order than that of the groups
    for name in ["porosity", "pressure"] {
        add(&mut h, name);
    }
    assert_eq!(variables(&h), ["glucose", "pressure", "porosity"]);
    let left = |h: &Harness<'static, StudioApp>, label: &str| {
        let found = h
            .query_all_by_label(label)
            .map(|n| n.rect())
            .find(|r| r.min.y < 80.0);
        found.unwrap_or_else(|| panic!("no {label:?}")).min.x
    };
    let order = [
        "Fields",
        "Variable glucose",
        "Perfusion",
        "Variable pressure",
        "Properties",
        "Variable porosity",
    ];
    let at = order.map(|label| left(&h, label));
    assert!(at.is_sorted(), "{order:?} at {at:?}");
}

#[test]
fn an_image_written_at_one_time_only_offers_every_time() {
    let (_dir, path) = store_of_kinds();
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    // the porosity alone, the same at every time: the timeline still has the store's times
    h.state_mut().show_variables(&["porosity"]);
    settle(&mut h);
    for time in 0..3 {
        h.state_mut().set_time(time);
        settle(&mut h);
        assert_eq!(h.state().time(), time, "every time is offered");
        assert_eq!(h.state().panel_times(), [0], "its one image");
        assert!(h.state().panel_notes(0).is_empty(), "and drawn");
    }
}

#[test]
fn a_time_not_written_says_so_in_its_panel() {
    // a store still being written, the time of the link past its last
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("growing.zarr");
    Result5Builder::new([24, 20, 9], 5.0, &[0.0, 1.0, 2.0])
        .field("glucose", "mM", |t, _, _, x| (t + x) as f32)
        .written(2)
        .write(&path);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    h.state_mut().set_time(1);
    settle(&mut h);
    assert!(h.state().panel_notes(0).is_empty());
    h.state_mut().set_time(2);
    settle(&mut h);
    assert_eq!(h.state().time(), 2);
    assert_eq!(h.state().panel_notes(0), ["Not written at this time."]);
}

#[test]
fn panels_share_the_probe_the_pins_and_the_opacity() {
    let (_dir, path) = store(2);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    h.state_mut().keep_drawn();
    settle(&mut h);
    add(&mut h, "oxygen");
    let canvas = h
        .get_by_role_and_label(Role::Canvas, "Panel 2: oxygen")
        .rect();
    // the pointer over the second panel reads both variables there
    probe_at(&mut h, canvas.center());
    let probe = h.state().report()["probe"].clone();
    let names: Vec<_> = probe["values"]
        .as_array()
        .expect("the values")
        .iter()
        .map(|v| (v[0].as_str().unwrap().to_owned(), v[1].is_number()))
        .collect();
    assert_eq!(
        names,
        [("glucose".to_owned(), true), ("oxygen".to_owned(), true)]
    );
    // a point pinned in it shows in both, at one place
    click_at(&h, canvas.center());
    settle(&mut h);
    let marks = |panel: usize| -> Vec<_> {
        let chrome = h.state().panel_chrome(panel).expect("the chrome");
        let of = chrome.markers.iter();
        of.map(|m| (m.number, (m.at - chrome.panel.min).round()))
            .collect()
    };
    assert_eq!(marks(0).len(), 1);
    assert_eq!(marks(0), marks(1));
    // the opacity of the tissue is the document's: one for all the panels
    h.state_mut().document_mut().shared.tissue_opacity = 0.4;
    settle(&mut h);
    for panel in 0..2 {
        let layers = h.state().layers_drawn(panel);
        let opacity = layers.iter().find_map(|l| match &l.kind {
            voxstrata_render::LayerKind::Slice(s) => Some(s.opacity),
            _ => None,
        });
        assert_eq!(opacity, Some(0.4), "panel {panel}");
    }
}

#[test]
fn a_field_whose_least_voxel_is_far_below_its_bulk_opens_linear() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("outlier.zarr");
    Result5Builder::new([24, 20, 9], 5.0, &[0.0])
        .field("glucose", "mM", |_, z, y, x| {
            if [x, y, z] == [3, 3, 3] {
                1e-9
            } else {
                5.0 + x as f32 / 10.0
            }
        })
        .write(&path);
    let mut h = harness_of(&path, [1280.0, 800.0]);
    settle(&mut h);
    let legend = h.state().legend(0).expect("the legend");
    assert_eq!(h.state().document().panels[0].settings.log, None);
    assert!(!legend.log, "{legend:?}");
    assert!((legend.range[1] - 7.3).abs() < 1e-3, "{legend:?}");
}

#[test]
fn the_2d_3d_switch_shows_for_3d_results_only() {
    let dir = tempfile::tempdir().unwrap();
    let toggle = |dims: [u32; 3], name: &str| {
        let path = dir.path().join(name);
        Result5Builder::new(dims, 5.0, &[0.0])
            .field("glucose", "mM", |_, _, y, x| (x + y) as f32)
            .write(&path);
        let mut h = harness_of(&path, [1280.0, 800.0]);
        settle(&mut h);
        let shown = h.state().report()["places"]["view_toggles"][0].is_array();
        (shown, h.query_by_label("Show all panels in 3D").is_some())
    };
    assert_eq!(toggle([24, 20, 9], "deep.zarr"), (true, true));
    assert_eq!(toggle([24, 20, 1], "flat.zarr"), (false, false));
}

//! The panels' legends and settings: the colour bar (its decades in log, its range over all
//! times at once, the iso levels entered on it and marked), the image's description behind the
//! (i) beside its name, a total's entry highlighting its line, the settings of a panel (none to
//! open where there is one panel, the toolbar's mixed state, what a panel cannot draw disabled
//! with why), each panel's own tags, and where the legends go when panels are small.

mod common;

use std::path::{Path, PathBuf};

use common::settle;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use voxstrata_doc::{Iso, Mode3d, ViewKind};
use voxstrata_io::testing::{Result4Builder, Result5Builder, TotalSpec};
use voxstrata_studio::{Dataset, LegendPlace, StudioApp};

/// A store of `fields` fields over four times (40 x 24 x 9 voxels of 5 um), each a ramp whose
/// values grow with the time, and a property `pressure`; `name` its first field's name.
fn store(fields: &[&str]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lobule.zarr");
    let mut builder = Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0, 2.0, 4.0]);
    for (k, name) in fields.iter().enumerate() {
        builder = builder.field(name, "mM", move |t, z, y, x| {
            (k as u32 * 7 + 10 * t + x + y + z) as f32 / 10.0 + 0.1
        });
    }
    builder = builder.property("pressure", "Pa", |z, y, x| (x + y + z) as f32);
    builder.write(&path);
    (dir, path)
}

fn window(path: &Path, size: [f32; 2]) -> Harness<'static, StudioApp> {
    let path = path.to_owned();
    Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&path, None).expect("the store opens");
            StudioApp::new(cc, dataset).expect("the window")
        })
}

/// Show the variables `names`, a panel each.
fn panels(h: &mut Harness<'static, StudioApp>, names: &[&str]) {
    h.state_mut().show_variables(names);
    settle(h);
}

#[test]
fn the_range_over_all_times_is_shown_at_once() {
    // a mesh store: its values over all times (0 to 3.5) are recorded, those of its first time
    // (0 to 0.5) too; its frames are read only as they are shown
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cubes.zarr");
    Result4Builder::cubes([4, 4, 4], 10.0, &[0.0, 60.0, 120.0, 180.0])
        .field("ramp", |t, p| p[0] / 80.0 + f64::from(t))
        .write(&path);
    let mut h = window(&path, [1280.0, 800.0]);
    // the first frames, before the first time's values are read
    let mut shown = None;
    for _ in 0..40 {
        h.step();
        if let Some(legend) = h.state().legend(0) {
            shown = Some(legend);
            break;
        }
    }
    let legend = shown.expect("a colour bar before the first frame is read");
    assert!(
        (legend.range[0] - 0.0).abs() < 1e-3 && (legend.range[1] - 3.5).abs() < 1e-3,
        "the range over all times: {:?}",
        legend.range
    );
    settle(&mut h);
    assert_eq!(
        h.state().legend(0).expect("the colour bar").range,
        legend.range
    );
}

#[test]
fn iso_levels_are_entered_on_the_legend_and_marked() {
    let (_dir, path) = store(&["glucose"]);
    let (_other_dir, other) = store(&["glucose"]);
    let mut h = window(&path, [1280.0, 800.0]);
    settle(&mut h);
    h.state_mut().set_all_3d();
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Iso;
    settle(&mut h);
    let legend = h.state().legend(0).expect("the colour bar");
    assert_eq!(
        legend.marks.len(),
        3,
        "the default levels marked: {legend:?}"
    );
    // each surface built of the coarsest level first, to stand in for the finer one
    let built: Vec<u64> = h.state().report()["iso_built"]
        .as_array()
        .expect("the surfaces")
        .iter()
        .filter_map(|s| s["lod"].as_u64())
        .collect();
    assert!(built.contains(&0), "{built:?}");
    assert!(built.iter().any(|&lod| lod > 0), "{built:?}");
    assert!(
        legend
            .marks
            .iter()
            .all(|m| (legend.range[0]..=legend.range[1]).contains(m))
    );
    // a level entered on the legend, another emptied (off)
    let field = |h: &Harness<'static, StudioApp>, k: usize| {
        h.query_all_by_role(Role::TextInput)
            .filter(|n| n.accesskit_node().label().as_deref() == Some("Iso"))
            .nth(k)
            .expect("an iso level's field")
            .accesskit_node()
            .id()
    };
    for (k, typed) in [(0usize, Some("1.5")), (1, None)] {
        let id = field(&h, k);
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
    let iso = h.state().document().panels[0].settings.iso;
    assert_eq!(iso[0], Iso::At(1.5));
    assert_eq!(iso[1], Iso::Off);
    let marks = h.state().legend(0).expect("the colour bar").marks;
    assert_eq!(
        marks.len(),
        2,
        "the level entered and the default: {marks:?}"
    );
    assert!(marks.contains(&1.5));
    // the cutaway and back: the levels entered stay
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Cutaway;
    settle(&mut h);
    assert!(
        h.state()
            .legend(0)
            .expect("the colour bar")
            .marks
            .is_empty()
    );
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Iso;
    settle(&mut h);
    assert_eq!(h.state().document().panels[0].settings.iso, iso);
    assert_eq!(h.state().legend(0).expect("the colour bar").marks, marks);
    // another store forgets them
    let dataset = Dataset::open(&other, None).expect("the other store");
    h.state_mut().open_store(
        dataset,
        Some(voxstrata_studio::PageLink::read("view=3d&mode=iso")),
    );
    settle(&mut h);
    assert_eq!(h.state().document().panels[0].settings.iso, [Iso::Auto; 3]);
}

#[test]
fn the_info_button_opens_the_image_description() {
    let long = "glucose_in_the_space_of_disse_of_the_periportal_zone";
    let (_dir, path) = store(&[long, "oxygen"]);
    let mut h = window(&path, [1280.0, 800.0]);
    panels(&mut h, &[long]);
    let name = h
        .query_all_by_value(long)
        .chain(h.query_all_by_label(long))
        .find(|n| n.rect().left() > 1000.0)
        .expect("the variable's name in the inspector")
        .rect();
    let about = format!("About {long}");
    let button = h.get_by_role_and_label(Role::Button, &about);
    let at = button.rect();
    // the name wraps in the inspector; the button follows its last line, within the inspector
    let line = 14.0;
    assert!(name.height() > 1.5 * line, "the name wraps: {name:?}");
    assert!(
        at.center().y > name.top() + line,
        "the button follows the last line: {at:?} after {name:?}"
    );
    assert!(
        at.right() <= 1280.0 && at.left() < name.right(),
        "{at:?} {name:?}"
    );
    button.click();
    settle(&mut h);
    assert!(
        h.query_by_label_contains(&format!("What {long} shows."))
            .is_some(),
        "the image's description"
    );
    // its kind and units, in the inspector and in the description
    assert_eq!(
        h.query_all_by_label("field \u{b7} mM").count(),
        2,
        "its units"
    );
}

#[test]
fn a_one_panel_viewer_has_no_settings_button() {
    let (_dir, path) = store(&["glucose", "oxygen"]);
    let mut h = window(&path, [1280.0, 800.0]);
    settle(&mut h);
    assert!(h.query_by_label("Settings of panel 1").is_none());
    panels(&mut h, &["glucose", "oxygen"]);
    assert!(h.query_by_label("Settings of panel 1").is_some());
    assert!(h.query_by_label("Settings of panel 2").is_some());
    panels(&mut h, &["oxygen"]);
    assert!(h.query_by_label("Settings of panel 1").is_none());
}

#[test]
fn the_toolbar_shows_a_mixed_state() {
    let (_dir, path) = store(&["glucose", "oxygen"]);
    let mut h = window(&path, [1280.0, 800.0]);
    panels(&mut h, &["glucose", "oxygen"]);
    let toggled = |h: &Harness<'static, StudioApp>, label: &str| {
        h.get_by_role_and_label(Role::Button, label)
            .accesskit_node()
            .toggled()
    };
    let (two, three) = ("Show all panels in 2D", "Show all panels in 3D");
    assert_eq!(toggled(&h, two), Some(Toggled::True));
    assert_eq!(toggled(&h, three), Some(Toggled::False));
    h.state_mut().document_mut().panels[1].settings.view = ViewKind::ThreeD;
    settle(&mut h);
    // neither: the panels differ, and the buttons say so
    for label in [two, three] {
        let node = h.get_by_role_and_label(Role::Button, label);
        assert_eq!(
            node.accesskit_node().toggled(),
            Some(Toggled::False),
            "{label}"
        );
        let said = node.accesskit_node().description().map(|d| d.to_string());
        let said = said.unwrap_or_default();
        assert!(said.contains("differ"), "{label}: {said:?}");
    }
    h.get_by_role_and_label(Role::Button, three).click();
    settle(&mut h);
    assert_eq!(toggled(&h, three), Some(Toggled::True));
    assert!(
        h.state()
            .document()
            .panels
            .iter()
            .all(|p| p.settings.view == ViewKind::ThreeD)
    );
    // the 3D modes too: none chosen where the panels' differ, and why
    let tab = |h: &Harness<'static, StudioApp>, label: &str| {
        h.get_by_role_and_label(Role::Tab, label)
            .accesskit_node()
            .toggled()
    };
    assert_eq!(tab(&h, "Cutaway"), Some(Toggled::True));
    h.state_mut().document_mut().panels[1].settings.mode = Mode3d::Iso;
    settle(&mut h);
    for label in ["Cutaway", "Iso", "Volume"] {
        assert_eq!(tab(&h, label), Some(Toggled::False), "{label}");
    }
    let said: Vec<String> = h
        .query_all_by_role(Role::TabList)
        .filter_map(|n| n.accesskit_node().description().map(|d| d.to_string()))
        .collect();
    assert!(
        said.iter().any(|d| d.contains("differ")),
        "the modes say why none is chosen: {said:?}"
    );
    // a mode chosen (the first panel's too) is every panel's
    h.get_by_role_and_label(Role::Tab, "Cutaway").click();
    settle(&mut h);
    assert_eq!(tab(&h, "Cutaway"), Some(Toggled::True));
    assert!(
        h.state()
            .document()
            .panels
            .iter()
            .all(|p| p.settings.mode == Mode3d::Cutaway)
    );
}

#[test]
fn a_setting_a_panel_cannot_draw_is_disabled_with_the_reason() {
    let (_dir, path) = store(&["glucose", "oxygen"]);
    let mut h = window(&path, [1280.0, 800.0]);
    panels(&mut h, &["glucose", "oxygen"]);
    h.state_mut().document_mut().panels[0].settings.view = ViewKind::ThreeD;
    for panel in &mut h.state_mut().document_mut().panels {
        panel.settings.mode = Mode3d::Volume;
    }
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Settings of panel 1")
        .click();
    settle(&mut h);
    // a volume view draws no edges, no pressure lines: off, with why as its description
    // (in the popover, and in the inspector of the panel selected)
    for (label, why) in [
        ("Voxel edges of panel 1", "volume view draws no edges"),
        (
            "Pressure lines of panel 1",
            "volume view draws no pressure lines",
        ),
    ] {
        let nodes: Vec<_> = h.query_all_by_label(label).collect();
        assert!(!nodes.is_empty(), "{label}");
        for node in nodes {
            assert!(node.accesskit_node().is_disabled(), "{label} is off");
            let said = node.accesskit_node().description().map(|d| d.to_string());
            let said = said.unwrap_or_default();
            assert!(said.contains(why), "{label}: {said:?}");
        }
    }
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    // the 2D panel draws them
    h.get_by_role_and_label(Role::Button, "Settings of panel 2")
        .click();
    settle(&mut h);
    for label in ["Voxel edges of panel 2", "Pressure lines of panel 2"] {
        assert!(
            !h.get_by_label(label).accesskit_node().is_disabled(),
            "{label}"
        );
    }
    // a store one voxel thick has no 3D view: its panels' view is off, with why
    let flat_dir = tempfile::tempdir().unwrap();
    let flat = flat_dir.path().join("flat.zarr");
    Result5Builder::new([40, 24, 1], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |t, _, y, x| (t + x + y) as f32 / 10.0)
        .field("oxygen", "mM", |t, _, y, x| (t + 2 * x + y) as f32 / 10.0)
        .write(&flat);
    let mut h = window(&flat, [1280.0, 800.0]);
    panels(&mut h, &["glucose", "oxygen"]);
    h.get_by_role_and_label(Role::Button, "Settings of panel 1")
        .click();
    settle(&mut h);
    let view = h.get_by_role_and_label(Role::TabList, "View of panel 1");
    assert!(view.accesskit_node().is_disabled(), "the view is off");
    let said = view.accesskit_node().description().map(|d| d.to_string());
    let said = said.unwrap_or_default();
    assert!(said.contains("no 3D view"), "the view: {said:?}");
}

/// A mesh store of two walls, `septum` and `wall`, and two fields.
fn walls(dir: &Path) -> PathBuf {
    let n = 4u32;
    let vertex = |i: u32, j: u32, k: u32| i + (n + 1) * (j + (n + 1) * k);
    let plane = |i: u32| {
        let mut faces = Vec::new();
        for k in 0..n {
            for j in 0..n {
                for mut f in [
                    [
                        vertex(i, j, k),
                        vertex(i, j + 1, k),
                        vertex(i, j + 1, k + 1),
                    ],
                    [
                        vertex(i, j, k),
                        vertex(i, j, k + 1),
                        vertex(i, j + 1, k + 1),
                    ],
                ] {
                    f.sort_unstable();
                    faces.push(f);
                }
            }
        }
        faces
    };
    let path = dir.join("walls.zarr");
    Result4Builder::cubes([n, n, n], 10.0, &[0.0, 60.0])
        .field("glucose", |_, p| p[1] / 40.0)
        .field("ramp", |t, p| p[0] / 40.0 + f64::from(t))
        .facet_tag("septum", plane(2))
        .facet_tag("wall", plane(1))
        .write(&path);
    path
}

#[test]
fn each_panel_outlines_its_own_tags() {
    let dir = tempfile::tempdir().unwrap();
    let path = walls(dir.path());
    let mut h = window(&path, [1280.0, 800.0]);
    h.state_mut().keep_drawn();
    panels(&mut h, &["glucose", "ramp"]);
    h.get_by_role_and_label(Role::Button, "Settings of panel 1")
        .click();
    settle(&mut h);
    // the store's tags, each a box, all on
    let boxes = |h: &Harness<'static, StudioApp>, label: &str| {
        h.query_all_by_role_and_label(Role::CheckBox, label)
            .map(|n| n.accesskit_node().toggled())
            .collect::<Vec<_>>()
    };
    for tag in ["septum", "wall"] {
        let label = format!("Outline {tag} in panel 1");
        let on = boxes(&h, &label);
        assert!(!on.is_empty(), "{label}");
        assert!(
            on.iter().all(|t| *t == Some(Toggled::True)),
            "{tag}: {on:?}"
        );
    }
    h.query_all_by_role_and_label(Role::CheckBox, "Outline septum in panel 1")
        .last()
        .expect("the popover's box")
        .click();
    settle(&mut h);
    let d = h.state().document();
    assert_eq!(d.panels[0].settings.tags, Some(vec!["wall".to_owned()]));
    assert_eq!(
        d.panels[1].settings.tags, None,
        "the other panel keeps its own"
    );
    // and each draws its own: the faces' tags shown, one in panel 1, both in panel 2
    let tags_drawn = |h: &Harness<'static, StudioApp>, panel: usize| {
        h.state()
            .layers_drawn(panel)
            .iter()
            .filter_map(|l| match &l.kind {
                voxstrata_render::LayerKind::Fem(f) if l.visible => Some(f.tags_shown),
                _ => None,
            })
            .collect::<Vec<u32>>()
    };
    let (one, two) = (tags_drawn(&h, 0), tags_drawn(&h, 1));
    assert!(
        !one.is_empty() && one.iter().all(|b| b.count_ones() == 1),
        "panel 1 outlines the wall alone: {one:?}"
    );
    assert!(
        !two.is_empty() && two.iter().all(|b| b.count_ones() == 2),
        "panel 2 outlines both: {two:?}"
    );
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Settings of panel 2")
        .click();
    settle(&mut h);
    let on = boxes(&h, "Outline septum in panel 2");
    assert!(
        !on.is_empty() && on.iter().all(|t| *t == Some(Toggled::True)),
        "{on:?}"
    );

    // a store without tags filters by its vessel trees
    let (_trees_dir, trees) = vessel_store();
    let dataset = Dataset::open(&trees, None).expect("the store of trees");
    h.state_mut().open_store(dataset, None);
    settle(&mut h);
    assert!(h.query_by_label_contains("Outline").is_none());
    h.state_mut().set_all_3d();
    settle(&mut h);
    for tree in ["A", "V"] {
        h.get_by_role_and_label(Role::CheckBox, &format!("Show the tree {tree}"));
    }
}

/// A store of two vessel trees and no tags.
fn vessel_store() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("trees.zarr");
    Result5Builder::new([40, 24, 16], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0)
        .vessels(voxstrata_io::testing::VesselSpec {
            start: vec![[20.0, 100.0, 70.0], [20.0, 50.0, 70.0]],
            end: vec![[110.0, 100.0, 70.0], [200.0, 50.0, 70.0]],
            radius: vec![6.0, 5.0],
            tree: vec![0, 1],
            flow: vec![1.0, -1.0],
            trees: vec!["A".into(), "V".into()],
            lumen: Vec::new(),
        })
        .write(&path);
    (dir, path)
}

/// A store of four fields and the totals of a run, one of them of a long name.
fn four_with_totals() -> (tempfile::TempDir, PathBuf) {
    let times = [0.0, 1.0, 2.0];
    let total = |name: &str, long: &str, f: fn(f64) -> f64| TotalSpec {
        name: name.to_owned(),
        long_name: Some(long.to_owned()),
        units: "mM*um^3".to_owned(),
        values: times.iter().map(|&t| f(t)).collect(),
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.zarr");
    let mut builder = Result5Builder::new([40, 24, 9], 5.0, &times);
    for (k, name) in ["glucose", "oxygen", "lactate", "urea"].iter().enumerate() {
        builder = builder.field(name, "mM", move |t, z, y, x| {
            (k as u32 * 7 + t + x + y + z) as f32 / 10.0
        });
    }
    builder
        .totals(
            times.to_vec(),
            vec![
                total("glucose.amount", "glucose in the blood", |t| 1000.0 + t),
                total(
                    "lactate.amount",
                    "glucose in the extracellular fluid of the periportal region",
                    |t| 500.0 * t,
                ),
            ],
        )
        .write(&path);
    (dir, path)
}

#[test]
fn four_panels_at_1400x900_keep_their_legends() {
    let (_dir, path) = four_with_totals();
    let four = ["glucose", "oxygen", "lactate", "urea"];
    let mut results = egui_kittest::SnapshotResults::new();
    for (size, side, name) in [
        ([1400.0, 900.0], false, "studio_four_panels_1400"),
        ([1000.0, 640.0], true, "studio_four_panels_aside"),
    ] {
        let mut h = window(&path, size);
        panels(&mut h, &four);
        h.event(egui::Event::PointerGone);
        settle(&mut h);
        results.add(common::window_snapshot(&mut h, name));
        let mut in_side = Vec::new();
        for i in 0..4 {
            let legend = h
                .state()
                .legend(i)
                .unwrap_or_else(|| panic!("at {size:?}: panel {} has its legend", i + 1));
            match legend.place {
                LegendPlace::Panel(rect) => {
                    let chrome = h.state().panel_chrome(i).expect("the panel");
                    assert!(
                        chrome.panel.contains_rect(rect),
                        "at {size:?}: within its panel"
                    );
                    common::assert_apart(&h, i, &format!("panel {} at {size:?}", i + 1));
                }
                LegendPlace::SidePanel(rect) => {
                    assert!(rect.left() >= size[0] - 400.0, "at {size:?}: {rect:?}");
                    assert!(rect.bottom() <= size[1], "at {size:?}: {rect:?} in view");
                    for other in &in_side {
                        assert!(!rect.intersects(*other), "at {size:?}: legends apart");
                    }
                    in_side.push(rect);
                }
            }
        }
        assert_eq!(
            !in_side.is_empty(),
            side,
            "at {size:?}: legends in the side panel {in_side:?}"
        );
        // a long total's name whole: wrapped, never cut short
        let long = "glucose in the extracellular fluid of the periportal region";
        let name = h
            .query_all_by_value(long)
            .chain(h.query_all_by_label(long))
            .next()
            .unwrap_or_else(|| panic!("at {size:?}: the total's name"))
            .rect();
        let small = voxstrata_ui::theme(&h.ctx).text.small;
        let whole = h.ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                long.to_owned(),
                egui::FontId::proportional(small),
                egui::Color32::WHITE,
            )
            .size()
        });
        assert!(
            name.width() >= whole.x - 0.5 || name.height() > 1.5 * whole.y,
            "at {size:?}: the name {name:?} shows whole ({whole:?})"
        );
    }
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    }
}

#[test]
fn a_total_entry_highlights_its_line() {
    let (_dir, path) = four_with_totals();
    let mut h = window(&path, [1280.0, 800.0]);
    settle(&mut h);
    let lines = h.state().totals_lines();
    assert!(lines.len() >= 2, "{lines:?}");
    assert!(lines.iter().all(|l| l.highlighted.is_none()));
    // pointed at: its line stands out, the others step back
    let entry = h.get_by_label_contains("B glucose in the extracellular fluid");
    entry.hover();
    settle(&mut h);
    let lines = h.state().totals_lines();
    for l in &lines {
        assert_eq!(l.highlighted, Some(l.letter == 'B'), "{lines:?}");
    }
    let b = lines.iter().find(|l| l.letter == 'B').expect("line B");
    let a = lines.iter().find(|l| l.letter == 'A').expect("line A");
    assert!(b.width > a.width && a.alpha < 1.0, "{lines:?}");
    // focused (the keyboard's way): the same
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    h.get_by_label_contains("A glucose in the blood").focus();
    settle(&mut h);
    let lines = h.state().totals_lines();
    assert_eq!(
        lines
            .iter()
            .find(|l| l.letter == 'A')
            .and_then(|l| l.highlighted),
        Some(true)
    );
}

/// A store of a field and three totals of three units, one of them (a rate) the same at every
/// time.
fn three_units() -> (tempfile::TempDir, PathBuf) {
    let times = [0.0, 1.0, 2.0, 3.0];
    let total = |name: &str, units: &str, f: fn(f64) -> f64| TotalSpec {
        name: name.to_owned(),
        long_name: Some(name.replace('.', " ")),
        units: units.to_owned(),
        values: times.iter().map(|&t| f(t)).collect(),
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rates.zarr");
    Result5Builder::new([40, 24, 9], 5.0, &times)
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0)
        .totals(
            times.to_vec(),
            vec![
                total("glucose.amount", "mM*um^3", |t| 1000.0 + 10.0 * t),
                total("glucose.uptake", "mM*um^3/s", |_| 29.8),
                total("glucose.mean", "mM", |t| 4.0 + 0.1 * t),
            ],
        )
        .write(&path);
    (dir, path)
}

/// A number as drawn: its text, where it is, its colour and what its drawing is clipped to.
struct Number {
    text: String,
    at: egui::Rect,
    colour: egui::Color32,
    clip: egui::Rect,
}

/// The numbers drawn last (an axis' labels among them).
fn numbers(h: &Harness<'static, StudioApp>) -> Vec<Number> {
    fn walk(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<Number>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, clip, out)),
            egui::Shape::Text(text) => {
                let said = text.galley.text().replace('\u{2212}', "-");
                if said.trim().parse::<f64>().is_ok() {
                    let colour = text
                        .galley
                        .job
                        .sections
                        .first()
                        .map_or(text.fallback_color, |s| s.format.color);
                    let colour = text.override_text_color.unwrap_or(colour);
                    let colour = colour.gamma_multiply(text.opacity_factor);
                    out.push(Number {
                        text: said,
                        at: text.galley.rect.translate(text.pos.to_vec2()),
                        colour,
                        clip,
                    });
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for clipped in &h.output().shapes {
        walk(&clipped.shape, clipped.clip_rect, &mut out);
    }
    out
}

/// The labels drawn in the plots at `plots`: a list a plot, each label's text and where it is,
/// each drawn at full strength (an axis fades the labels it crowds) and, in a plot whole in view,
/// whole.
fn labels_in(
    h: &Harness<'static, StudioApp>,
    plots: &[egui::Rect],
    what: &str,
) -> Vec<Vec<(String, egui::Rect)>> {
    let mut out = vec![Vec::new(); plots.len()];
    for Number {
        text,
        at,
        colour,
        clip,
    } in numbers(h)
    {
        if let Some(k) = plots.iter().position(|p| p.contains(at.center())) {
            assert_eq!(
                colour.a(),
                255,
                "{what}: the label {text} at {at:?} drawn at full strength ({colour:?})"
            );
            assert!(
                !clip.expand(0.5).contains_rect(plots[k]) || clip.contains_rect(at.shrink(1.0)),
                "{what}: the label {text} at {at:?} drawn whole within {clip:?}"
            );
            out[k].push((text, at));
        }
    }
    out
}

#[test]
fn a_lanes_unit_covers_no_line() {
    // lanes too short for their unit along them, their lines through all four corners (a total
    // which falls and one which rises): the unit's caption stands over none of the lines, of its
    // own lane or of the one above, nor over an axis' label
    let times: Vec<f64> = (0..=30).map(f64::from).collect();
    let total = |name: &str, units: &str, f: &dyn Fn(f64) -> f64| TotalSpec {
        name: name.to_owned(),
        long_name: Some(name.replace('.', " ")),
        units: units.to_owned(),
        values: times.iter().map(|&t| f(t)).collect(),
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rate.zarr");
    let falls = |t: f64| 2.0 * (-t / 4.0).exp() - 1.0;
    Result5Builder::new([40, 24, 9], 5.0, &times)
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0)
        .totals(
            times.clone(),
            vec![
                total("glucose.influx", "fmol/(um^2*s)", &|t| 10.0 + falls(t)),
                total("glucose.efflux", "fmol/(um^2*s)", &|t| 10.0 - falls(t)),
                total("glucose.uptake", "fmol/(um*s)", &|t| 29.8 + 0.1 * falls(t)),
                total("glucose.release", "fmol/(um*s)", &|t| 29.8 - 0.1 * falls(t)),
            ],
        )
        .write(&path);
    for size in [[1280.0, 800.0], [390.0, 844.0]] {
        let mut h = window(&path, size);
        settle(&mut h);
        let lanes = h.state().totals_drawn_lanes();
        assert_eq!(lanes.len(), 2, "at {size:?}: {lanes:?}");
        let labels = numbers(&h);
        for lane in &lanes {
            assert!(
                !lane.along,
                "at {size:?}: a lane too short for its unit: {lane:?}"
            );
            let caption = h.get_by_label(&lane.units).rect();
            for line in lanes.iter().flat_map(|l| &l.lines) {
                for pair in line.windows(2) {
                    for k in 0..=20 {
                        let at = pair[0].lerp(pair[1], k as f32 / 20.0);
                        assert!(
                            !caption.contains(at),
                            "at {size:?}: the unit {} at {caption:?} over a line at {at:?}",
                            lane.units
                        );
                    }
                }
            }
            for n in labels.iter().filter(|n| lane.rect.contains(n.at.center())) {
                assert!(
                    !n.at.intersects(caption),
                    "at {size:?}: the unit at {caption:?} over the label {} at {:?}",
                    n.text,
                    n.at
                );
            }
        }
    }
}

#[test]
fn a_short_lane_keeps_its_unit_and_two_labels() {
    let (_dir, path) = three_units();
    for size in [
        [1280.0, 800.0],
        [1280.0, 640.0],
        [1280.0, 2000.0],
        [390.0, 844.0],
    ] {
        let mut h = window(&path, size);
        settle(&mut h);
        // (all three shown first)
        assert_eq!(h.state().totals_shown().len(), 3);
        let lanes = h.state().totals_drawn_lanes();
        assert_eq!(lanes.len(), 3, "{lanes:?} {:?}", h.state().totals_shown());
        // the lanes apart, one under the other
        for pair in lanes.windows(2) {
            assert!(
                pair[0].rect.bottom() <= pair[1].rect.top(),
                "at {size:?}: the lanes apart: {:?} {:?}",
                pair[0].rect,
                pair[1].rect
            );
        }
        let rects: Vec<egui::Rect> = lanes.iter().map(|l| l.rect).collect();
        let labels = labels_in(&h, &rects, &format!("at {size:?}"));
        // (the lanes in view: where the pane is too low for all of them, they scroll)
        let pane = h.state().totals_rect();
        let view = h.state().totals_drawn_view().expect("the lanes' view");
        let in_view: Vec<_> = lanes
            .iter()
            .zip(&labels)
            .filter(|(l, _)| view.expand(0.5).contains_rect(l.rect))
            .collect();
        assert!(
            !in_view.is_empty(),
            "at {size:?}: a lane in view of {pane:?}"
        );
        for (lane, labels) in in_view {
            // its unit along its axis, or as a caption in its own corner
            if !lane.along {
                // (the inspector may show the same unit)
                assert_eq!(
                    h.query_all_by_label(&lane.units)
                        .filter(|n| lane.rect.contains_rect(n.rect()))
                        .count(),
                    1,
                    "at {size:?}: the unit of {lane:?}"
                );
            }
            // two values or more labelled up it, a few however high it is (the time axis' under
            // the last lane besides)
            let up: Vec<&String> = labels
                .iter()
                .filter(|(_, at)| at.right() < lane.rect.left() + 60.0)
                .map(|(t, _)| t)
                .collect();
            assert!(
                (2..=voxstrata_studio::axes::MOST_LABELS).contains(&up.len()),
                "at {size:?}: {lane:?}: {up:?}"
            );
        }
        // the lowest label up a lane and the highest up the next as far apart as two labels of
        // one lane are, at least: they read as two axes
        let up: Vec<Vec<f32>> = lanes
            .iter()
            .zip(&labels)
            .map(|(l, labels)| {
                labels
                    .iter()
                    .filter(|(_, at)| at.right() < l.rect.left() + 60.0)
                    .map(|(_, at)| at.center().y)
                    .collect()
            })
            .collect();
        for pair in up.windows(2) {
            let low = pair[0].iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let high = pair[1].iter().copied().fold(f32::INFINITY, f32::min);
            if low.is_finite() && high.is_finite() {
                assert!(
                    high - low >= voxstrata_studio::axes::Y_LABEL_SPACING,
                    "at {size:?}: the lanes' end labels at {low} and {high} apart"
                );
            }
        }
        // no label over another
        let all: Vec<&(String, egui::Rect)> = labels.iter().flatten().collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(
                    !a.1.shrink(0.5).intersects(b.1.shrink(0.5)),
                    "at {size:?}: the labels {a:?} and {b:?} apart"
                );
            }
        }
    }
}

#[test]
fn a_phone_shows_the_dock_as_tabs() {
    let (_dir, path) = four_with_totals();
    for (width, tabbed) in [(390.0, true), (1280.0, false)] {
        let mut h = window(&path, [width, 844.0]);
        settle(&mut h);
        let courses = h.get_by_label("Time courses").rect();
        let totals = h.get_by_label("Totals over time").rect();
        // as tabs, the two names on a row; side by side, the panes' names apart
        assert_eq!(
            (courses.center().y - totals.center().y).abs() < 1.0 && totals.left() < width / 2.0,
            tabbed,
            "at {width}: {courses:?} {totals:?}"
        );
        // the totals' legend over the pane's whole width
        let entry = h.get_by_label_contains("A glucose in the blood").rect();
        if tabbed {
            assert!(entry.width() > width - 60.0, "at {width}: {entry:?}");
        }
    }
}

#[test]
fn the_time_course_legend_shows_a_point_whole() {
    // a window whose time courses' pane is narrow
    let (_dir, path) = store(&["glucose"]);
    let mut h = window(&path, [760.0, 800.0]);
    settle(&mut h);
    h.state_mut()
        .pin_points(&[vec![150.0, 20.0, 52.5], vec![20.0, 100.0, 32.5]]);
    settle(&mut h);
    let pinned = h.state().pinned();
    assert_eq!(pinned.len(), 2, "{pinned:?}");
    let whole = voxstrata_doc::format::format_point(pinned[0]);
    let whole = whole.as_str();
    let said: Vec<String> = h
        .query_all_by_label_contains("\u{00b5}m")
        .filter_map(|n| n.accesskit_node().label().map(|l| l.to_string()))
        .collect();
    let node = h
        .query_by_label(whole)
        .unwrap_or_else(|| panic!("{said:?}"));
    let rect = node.rect();
    let small = voxstrata_ui::theme(&h.ctx).text.small;
    let width = h.ctx.fonts_mut(|f| {
        f.layout_no_wrap(
            whole.to_owned(),
            egui::FontId::monospace(small),
            egui::Color32::WHITE,
        )
        .size()
    });
    assert!(
        rect.width() >= width.x - 0.5 || rect.height() > 1.5 * width.y,
        "the point {rect:?} whole ({width:?})"
    );
    // where it wraps, its unit stays with its last coordinate
    fn walk(shape: &egui::Shape, rows: &mut Vec<String>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, rows)),
            egui::Shape::Text(t) => rows.extend(t.galley.rows.iter().map(|r| r.text())),
            _ => {}
        }
    }
    for width in [760.0, 900.0, 1000.0, 1280.0] {
        h.set_size(egui::vec2(width, 800.0));
        settle(&mut h);
        let mut rows = Vec::new();
        for clipped in &h.output().shapes {
            walk(&clipped.shape, &mut rows);
        }
        assert!(
            !rows.iter().any(|r| r.trim() == "\u{00b5}m"),
            "at {width}: the unit alone on a row: {rows:?}"
        );
    }
}

#[test]
fn a_window_320_wide_keeps_its_bars_whole() {
    let (_dir, short) = store(&["glucose"]);
    // a store of a long name
    let path = short.with_file_name("liver_lobule_simulation_of_glucose.zarr");
    std::fs::rename(&short, &path).unwrap();
    let mut results = egui_kittest::SnapshotResults::new();
    for (dark, name) in [
        (true, "studio_narrow_320"),
        (false, "studio_narrow_320_light"),
    ] {
        let mut h = window(&path, [320.0, 700.0]);
        if !dark {
            h.state_mut().set_light();
        }
        settle(&mut h);
        h.event(egui::Event::PointerGone);
        settle(&mut h);
        h.state_mut().clear_frame_times();
        h.step();
        // the store's name clear of the search; the status bar's parts within the window
        let name_at = h
            .query_all_by_value("liver_lobule_simulation_of_glucose.zarr")
            .chain(h.query_all_by_label("liver_lobule_simulation_of_glucose.zarr"))
            .next()
            .expect("the store's name")
            .rect();
        let search = h
            .get_by_role_and_label(egui::accesskit::Role::Button, "Search commands")
            .rect();
        assert!(
            name_at.right() + 4.0 <= search.left(),
            "the name {name_at:?} clear of the search {search:?}"
        );
        for part in [
            "ready",
            "40 \u{d7} 24 \u{d7} 9 \u{b7} 3 levels \u{b7} 5 \u{b5}m",
        ] {
            if let Some(node) = h.query_all_by_value(part).next() {
                let r = node.rect();
                assert!(r.right() <= 320.0 + 0.5 && r.left() >= 0.0, "{part}: {r:?}");
            }
        }
        results.add(common::window_snapshot(&mut h, name));
    }
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    }
}

#[test]
fn the_range_choice_keeps_its_labels_whole_in_a_narrow_inspector() {
    // the inspector at its least (220 pt, 200 inside its margins) has no room beside the
    // colour range's name for its three choices: they go under it, each label whole
    let caps = voxstrata_doc::present::PanelCaps {
        three_d: true,
        iso: true,
        volume: true,
        flow: false,
        pressure: false,
        vessels: false,
        lumen: false,
        range: [0.0, 1.0],
        log: false,
        mesh: false,
        reasons: Vec::new(),
    };
    for width in [200.0, 300.0] {
        let caps = caps.clone();
        let mut h = Harness::builder()
            .with_size([width, 120.0])
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_ui(move |ui| {
                voxstrata_ui::install(ui.ctx(), voxstrata_ui::ThemeKind::GraphiteDark);
                let mut settings = voxstrata_doc::PanelSettings::default();
                voxstrata_studio::settings_popover::range_ui(ui, &mut settings, &caps, false, None);
            });
        h.run();
        let font = egui::FontId::proportional(voxstrata_ui::theme(&h.ctx).text.body);
        let list = h
            .get_by_role_and_label(Role::TabList, "Colour range")
            .rect();
        assert!(
            list.right() <= width,
            "at {width}: the choice {list:?} in the window"
        );
        for label in ["All times", "This time", "Fixed"] {
            let tab = h.get_by_role_and_label(Role::Tab, label).rect();
            let text = h
                .ctx
                .fonts_mut(|f| {
                    f.layout_no_wrap(label.to_owned(), font.clone(), egui::Color32::WHITE)
                })
                .size()
                .x;
            assert!(
                tab.width() >= text + 8.0,
                "at {width}: {label} whole, its segment {tab:?} for {text} pt of text"
            );
        }
    }
}

#[test]
fn a_low_time_course_pane_cuts_no_row_of_its_hint() {
    // a low window (an element on a page): the time courses' pane holds its name, its hint's
    // rows where they fit, never a row cut by the bars under it
    let (_dir, path) = store(&["glucose"]);
    for height in [440.0, 470.0, 500.0, 560.0] {
        let mut h = window(&path, [400.0, height]);
        settle(&mut h);
        // the bar under the dock: the slice's row (its name centred in it) and the bar's margin
        let slice = h.get_by_label("Slice").rect();
        let bar = slice.center().y - 14.0 - 8.0;
        let hints = h.query_all_by(|n| {
            n.value()
                .is_some_and(|v| v.starts_with("Click a point of a view"))
        });
        for hint in hints {
            let at = hint.rect();
            assert!(
                at.bottom() <= bar,
                "at {height}: the hint {at:?} above the bar at {bar}"
            );
        }
    }
}

/// The rows of the text drawn that starts with `start`, each with its width.
fn rows_of(h: &Harness<'static, StudioApp>, start: &str) -> Vec<(String, f32)> {
    fn walk(shape: &egui::Shape, start: &str, rows: &mut Vec<(String, f32)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, start, rows)),
            egui::Shape::Text(t) if t.galley.text().starts_with(start) => {
                rows.extend(t.galley.rows.iter().map(|r| (r.text(), r.rect().width())));
            }
            _ => {}
        }
    }
    let mut rows = Vec::new();
    for clipped in &h.output().shapes {
        walk(&clipped.shape, start, &mut rows);
    }
    rows
}

#[test]
fn the_hint_of_the_time_courses_leaves_no_word_alone() {
    let (_dir, path) = store(&["glucose"]);
    for width in [320.0, 360.0, 390.0, 430.0, 600.0, 760.0, 900.0] {
        let mut h = window(&path, [width, 844.0]);
        settle(&mut h);
        let rows = rows_of(&h, "Click a point of a view");
        assert!(!rows.is_empty(), "at {width}: the hint");
        let widest = rows.iter().map(|r| r.1).fold(0.0, f32::max);
        let last = rows.last().unwrap().1;
        assert!(last >= 0.6 * widest, "at {width}: {rows:?}");
    }
}

#[test]
fn the_chips_keep_clear_of_the_view_buttons() {
    let names = ["glucose", "oxygen", "lactate"];
    let (_dir, path) = store(&names);
    let mut near = Vec::new();
    for width in (320..=640).step_by(10) {
        let mut h = window(&path, [width as f32, 844.0]);
        settle(&mut h);
        panels(&mut h, &names);
        let button = h.get_by_label("Show all panels in 2D").rect();
        for name in names {
            let chip = h.get_by_label(&format!("Variable {name}")).rect();
            let x = h.get_by_label(&format!("Remove {name}")).rect();
            if x.right() + 8.0 > button.left() || (x.center().y - chip.center().y).abs() > 1.0 {
                near.push(format!("at {width}: {name} {chip:?} {x:?}, 2D {button:?}"));
            }
        }
    }
    assert!(near.is_empty(), "{near:#?}");
}

#[test]
fn a_narrow_time_course_labels_its_first_and_last_time() {
    // a run's output times (0 to 1750 s, 29.2 min) in a narrow time course: the time axis
    // labels its start and its end at least, each at full strength, apart
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lobule.zarr");
    let times: Vec<f64> = (0..=7).map(|k| f64::from(k) * 250.0).collect();
    Result5Builder::new([40, 24, 9], 5.0, &times)
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0)
        .write(&path);
    let last = 1750.0 / 60.0;
    for width in [560.0, 700.0, 1100.0, 1150.0, 1280.0] {
        let mut h = window(&path, [width, 800.0]);
        settle(&mut h);
        h.state_mut().pin_points(&[vec![150.0, 20.0, 52.5]]);
        settle(&mut h);
        let plots = h.state().course_plots();
        assert_eq!(plots.len(), 1, "at {width}: the course's plot");
        let labels = labels_in(&h, &plots, &format!("at {width}"));
        // the time axis' labels: the lowest row
        let low = labels[0]
            .iter()
            .map(|(_, at)| at.top())
            .fold(f32::NEG_INFINITY, f32::max);
        let row: Vec<&(String, egui::Rect)> = labels[0]
            .iter()
            .filter(|(_, at)| at.top() >= low - 1.0)
            .collect();
        for (i, a) in row.iter().enumerate() {
            for b in &row[i + 1..] {
                assert!(
                    a.1.right() + 4.0 <= b.1.left() || b.1.right() + 4.0 <= a.1.left(),
                    "at {width}: the labels {a:?} and {b:?} apart"
                );
            }
        }
        let along: Vec<f64> = row.iter().filter_map(|(t, _)| t.parse().ok()).collect();
        let lo = along.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = along.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!(
            along.len() >= 2 && lo.abs() < 1e-9 && (hi - last).abs() < 0.06,
            "at {width}: the start and the end along {:?}: {along:?}",
            plots[0]
        );
    }
}

#[test]
fn a_small_panel_without_a_side_panel_keeps_its_colour_bar() {
    // a phone, or an element on a page (no side panel): however small the panel, its colour
    // bar is over it, whole and within it
    let (_dir, path) = store(&["glucose"]);
    for size in [[360.0, 520.0], [300.0, 480.0], [390.0, 844.0]] {
        let mut h = window(&path, size);
        settle(&mut h);
        let legend = h.state().legend(0).expect("the colour bar");
        let LegendPlace::Panel(at) = legend.place else {
            panic!("at {size:?}: the colour bar over its panel: {legend:?}");
        };
        let panel = h.state().panel_chrome(0).expect("the panel").panel;
        assert!(
            panel.contains_rect(at),
            "at {size:?}: the colour bar {at:?} within its panel {panel:?}"
        );
    }
}

#[test]
fn four_iso_panels_keep_their_legends() {
    // the viewer's case: four panels in 3D iso, each legend its three levels over its colour
    // bar (its tallest and widest): over its panel at 1400 x 900, whole and apart from the
    // panel's other parts; in the side panel where the panels are too small, apart and in view
    let (_dir, path) = four_with_totals();
    let four = ["glucose", "oxygen", "lactate", "urea"];
    for (size, side) in [([1400.0, 900.0], false), ([1000.0, 640.0], true)] {
        let mut h = window(&path, size);
        panels(&mut h, &four);
        h.state_mut().set_all_3d();
        for panel in &mut h.state_mut().document_mut().panels {
            panel.settings.mode = Mode3d::Iso;
        }
        h.event(egui::Event::PointerGone);
        settle(&mut h);
        let mut in_side = Vec::new();
        for i in 0..4 {
            let legend = h
                .state()
                .legend(i)
                .unwrap_or_else(|| panic!("at {size:?}: panel {} has its legend", i + 1));
            assert_eq!(legend.marks.len(), 3, "at {size:?}: the levels marked");
            match legend.place {
                LegendPlace::Panel(rect) => {
                    let chrome = h.state().panel_chrome(i).expect("the panel");
                    assert!(
                        chrome.panel.contains_rect(rect),
                        "at {size:?}: {rect:?} within its panel {:?}",
                        chrome.panel
                    );
                    common::assert_apart(&h, i, &format!("panel {} at {size:?}", i + 1));
                }
                LegendPlace::SidePanel(rect) => {
                    assert!(rect.left() >= size[0] - 400.0, "at {size:?}: {rect:?}");
                    for other in &in_side {
                        assert!(!rect.intersects(*other), "at {size:?}: legends apart");
                    }
                    in_side.push(rect);
                }
            }
        }
        assert_eq!(
            !in_side.is_empty(),
            side,
            "at {size:?}: legends in the side panel {in_side:?}"
        );
        // the levels' fields whole: each as wide as its text needs, within the window
        let fields: Vec<egui::Rect> = h
            .query_all_by_role(Role::TextInput)
            .filter(|n| n.accesskit_node().label().as_deref() == Some("Iso"))
            .map(|n| n.rect())
            .collect();
        assert_eq!(fields.len(), 12, "at {size:?}: three levels a panel");
        for f in &fields {
            assert!(
                f.right() <= size[0] && f.width() >= 40.0,
                "at {size:?}: a level's field whole: {f:?}"
            );
        }
    }
}

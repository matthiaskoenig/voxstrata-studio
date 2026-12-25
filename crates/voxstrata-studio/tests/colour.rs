//! How a panel's values take their colours: an image over more than three decades opens in log,
//! log on a range from 0 starts by the rule of its store and its range and the legend names the
//! rule, a range too narrow for log says so, and the map and the range are chosen in the
//! inspector, each panel its own.

mod common;

use std::path::{Path, PathBuf};

use common::settle;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_doc::{Colormap, RangeMode};
use voxstrata_io::testing::{Result4Builder, Result5Builder};
use voxstrata_studio::{LegendShown, StudioApp};

/// The window of the store at `path`, opened by the link's settings `rest`.
fn window(path: &Path, rest: &str) -> Harness<'static, StudioApp> {
    let link = format!("store={}{rest}", path.display());
    let mut h = Harness::builder()
        .with_size([1280.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::open_link(cc, &link).expect("the window"));
    settle(&mut h);
    h
}

fn legend(h: &Harness<'static, StudioApp>, panel: usize) -> LegendShown {
    h.state().legend(panel).expect("the legend")
}

/// Whether the window shows the text `text`.
fn shows(h: &Harness<'static, StudioApp>, text: &str) -> bool {
    h.query_all_by_label(text).next().is_some()
}

/// Whether `end` is the lower edge of the histogram's bin `value` lies in, where the low end of
/// most values is set: ten bins a decade, so up to a fifth below the value. (Within 0.1 %.)
fn bin_of(end: f32, value: f32) -> bool {
    let edge = 10f32.powf((value.log10() * 10.0).floor() / 10.0);
    (end / edge - 1.0).abs() < 1e-3
}

/// A voxel store of two times of 24 x 20 x 9 voxels: `wide` spans six decades at the last time
/// (and none at the first), `zeroed` is 0 in a sixth of the grid and 2 to 6 elsewhere.
fn voxels(dir: &Path) -> PathBuf {
    let path = dir.join("voxels.zarr");
    Result5Builder::new([24, 20, 9], 5.0, &[0.0, 1.0])
        .field("wide", "mM", |t, _, _, x| {
            if t == 0 {
                1.0
            } else {
                10f32.powf(-6.0 + 6.0 * x as f32 / 23.0)
            }
        })
        .field("zeroed", "mM", |_, _, _, x| {
            if x < 4 {
                0.0
            } else {
                2.0 + (x - 4) as f32 / 5.0
            }
        })
        .write(&path);
    path
}

#[test]
fn an_image_over_more_than_three_decades_opens_in_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = voxels(dir.path());
    // whichever time it opens at: its values at the last time written say it
    for time in ["&time=0", "&time=1"] {
        let h = window(&path, &format!("&p1.var=wide&p2.var=zeroed{time}"));
        let shown = legend(&h, 0);
        assert!(shown.log, "{time}: {shown:?}");
        assert!(!legend(&h, 1).log, "a narrow image opens linear");
        // the store's own choice, so the address does not name it
        assert!(
            !h.state().address().contains("scale"),
            "{}",
            h.state().address()
        );
    }
    // switched off it stays off, also from its link
    let mut h = window(&path, "&p1.var=wide");
    h.get_by_role_and_label(Role::Switch, "Log scale").click();
    settle(&mut h);
    assert!(!legend(&h, 0).log);
    assert!(
        h.state().address().contains("p1.scale=linear"),
        "{}",
        h.state().address()
    );
    let h = window(&path, "&p1.var=wide&p1.scale=linear");
    assert!(!legend(&h, 0).log);
}

#[test]
fn a_run_whose_values_come_to_span_decades_turns_to_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.zarr");
    let run = |written| {
        Result5Builder::new([24, 20, 9], 5.0, &[0.0, 1.0])
            .field("dose", "mM", |t, _, _, x| {
                if t == 0 {
                    1.0
                } else {
                    10f32.powf(-6.0 + 6.0 * x as f32 / 23.0)
                }
            })
            .written(written)
            .write(&path);
    };
    run(1);
    let mut h = window(&path, "&p1.var=dose");
    assert!(!legend(&h, 0).log, "one value: linear");
    run(2);
    h.state_mut().refresh();
    h.step();
    settle(&mut h);
    assert!(legend(&h, 0).log, "{:?}", legend(&h, 0));
}

#[test]
fn log_on_voxels_from_0_starts_at_the_low_end_of_most_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = voxels(dir.path());
    let rule = "log from the low end of most values";
    for range in ["all", "time", "0,5"] {
        let h = window(
            &path,
            &format!("&p1.var=zeroed&p1.scale=log&p1.range={range}"),
        );
        let shown = legend(&h, 0);
        assert!(shown.log, "{range}: {shown:?}");
        assert!(bin_of(shown.range[0], 2.0), "{range}: {shown:?}");
        assert!(shows(&h, rule), "{range}: the legend names the rule");
    }
}

#[test]
fn log_on_a_mesh_from_0_starts_by_the_rule_of_its_range() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mesh.zarr");
    // 0 at x = 0, else 0.5 to 2 at the first time and 100 times that at the last
    Result4Builder::cubes([4, 4, 4], 10.0, &[0.0, 60.0])
        .field("dose", |t, p| {
            p[0] / 20.0 * if t == 0 { 1.0 } else { 100.0 }
        })
        .write(&path);
    for view in ["2d", "3d"] {
        let at = |range: &str, time: u32| {
            window(
                &path,
                &format!("&p1.var=dose&p1.view={view}&p1.scale=log&p1.range={range}&time={time}"),
            )
        };
        // this time: from its least value above 0
        for (time, low, high) in [(0, 0.5, 2.0), (60, 50.0, 200.0)] {
            let h = at("time", time);
            let shown = legend(&h, 0);
            assert!(shown.log, "{view} at {time}: {shown:?}");
            assert!(
                (shown.range[0] - low).abs() < 1e-3 && (shown.range[1] - high).abs() < 1e-3,
                "{view} at {time}: {shown:?}"
            );
            assert!(shows(&h, "log from the least value above 0"));
        }
        // all times and fixed: six decades below the high end, whatever time is shown
        for (range, low) in [("all", 200e-6f32), ("0,2", 2e-6)] {
            let h = at(range, 0);
            let shown = legend(&h, 0);
            assert!(
                (shown.range[0] / low - 1.0).abs() < 1e-3,
                "{view}: {shown:?}"
            );
            assert!(shows(&h, "log over 6 decades"), "{view} {range}");
        }
    }
}

#[test]
fn a_range_too_narrow_for_log_is_drawn_linear_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = voxels(dir.path());
    let h = window(&path, "&p1.var=zeroed&p1.scale=log&p1.range=5,5.001");
    assert!(!legend(&h, 0).log);
    assert!(shows(&h, "linear: the range is too narrow for log"));
    // a log range above 0 follows no rule: the bar's own note says log, and no line is added
    let h = window(&path, "&p1.var=zeroed&p1.scale=log&p1.range=1,10");
    let shown = legend(&h, 0);
    assert!(shown.log && shown.note.ends_with("log"), "{shown:?}");
    assert!(h.query_by_label_contains("log from").is_none());
}

#[test]
fn the_map_and_the_range_are_chosen_in_the_inspector() {
    let dir = tempfile::tempdir().unwrap();
    let path = voxels(dir.path());
    let mut h = window(&path, "&p1.var=zeroed&p2.var=wide");
    let settings = |h: &Harness<'static, StudioApp>| {
        h.state()
            .document()
            .panels
            .iter()
            .map(|p| (p.settings.colormap, p.settings.range))
            .collect::<Vec<_>>()
    };
    assert_eq!(settings(&h), [(Colormap::Viridis, RangeMode::AllTimes); 2]);
    // each map, of the panel selected alone
    for (label, map) in [
        ("cividis", Colormap::Cividis),
        ("magma", Colormap::Magma),
        ("diverging", Colormap::Diverging),
        ("grey", Colormap::Grey),
        ("viridis", Colormap::Viridis),
    ] {
        h.get_by_role_and_label(Role::ComboBox, "Colour map")
            .click();
        settle(&mut h);
        h.get_by_role_and_label(Role::Button, label).click();
        settle(&mut h);
        assert_eq!(settings(&h)[0].0, map, "{label}");
        assert_eq!(settings(&h)[1].0, Colormap::Viridis, "the other panel's");
    }
    // the range of this time and of all times
    h.get_by_label("This time").click();
    settle(&mut h);
    assert_eq!(settings(&h)[0].1, RangeMode::ThisTime);
    h.get_by_label("All times").click();
    settle(&mut h);
    assert_eq!(settings(&h)[0].1, RangeMode::AllTimes);
    // an end entered fixes the range
    h.get_by_role_and_label(Role::SpinButton, "Range to")
        .increment_accesskit();
    settle(&mut h);
    let RangeMode::Fixed { lo, hi } = settings(&h)[0].1 else {
        panic!("an end entered fixes the range: {:?}", settings(&h));
    };
    assert!(lo == 0.0 && hi > 5.8, "{lo} {hi}");
    assert_eq!(legend(&h, 0).range, [lo as f32, hi as f32]);
    assert_eq!(settings(&h)[1].1, RangeMode::AllTimes, "the other panel's");
}

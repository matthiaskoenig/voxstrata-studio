//! What a store says beyond its images: the totals over time, the record of the run, the
//! properties.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::settle;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use serde_json::{Value, json};
use voxstrata_io::result5::ResultStore;
use voxstrata_io::testing::{Result5Builder, TotalSpec};
use voxstrata_io::zarr3::FsStore;
use voxstrata_studio::totals::TotalsView;
use voxstrata_studio::{Dataset, StoreInfo, StudioApp};

const TIMES: [f64; 5] = [0.0, 0.5, 1.0, 1.5, 2.0];

fn total(name: &str, long_name: Option<&str>, units: &str, f: impl Fn(f64) -> f64) -> TotalSpec {
    TotalSpec {
        name: name.to_owned(),
        long_name: long_name.map(str::to_owned),
        units: units.to_owned(),
        values: TIMES.iter().map(|&t| f(t)).collect(),
    }
}

/// The totals of a run of glucose with trees: its amounts, its flows, its balance and a region.
fn glucose_totals() -> Vec<TotalSpec> {
    vec![
        total(
            "glucose.amount.blood",
            Some("glucose in the blood"),
            "mM*um^3",
            |t| 1000.0 + 500.0 * t,
        ),
        total(
            "glucose.amount.lumen",
            Some("glucose in the lumen"),
            "mM*um^3",
            |t| 200.0 * t,
        ),
        total(
            "glucose.inflow.A_root",
            Some("glucose in through A root"),
            "mM*um^3",
            |t| 800.0 * t,
        ),
        total(
            "glucose.outflow.V_root",
            Some("glucose out through V root"),
            "mM*um^3",
            |t| 100.0 * t,
        ),
        total(
            "glucose.residual",
            Some("glucose balance residual"),
            "1",
            |_| 1e-14,
        ),
        total(
            "region.all.glucose.mean.blood",
            Some("glucose mean in the blood (all)"),
            "mM",
            |t| 1.0 + 0.5 * t,
        ),
    ]
}

fn builder(totals: Vec<TotalSpec>) -> Result5Builder {
    Result5Builder::new([16, 16, 8], 5.0, &[0.0, 1.0, 2.0])
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0)
        .totals(TIMES.to_vec(), totals)
}

fn store_of(b: &Result5Builder) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.zarr");
    b.write(&path);
    (dir, path)
}

fn harness_of(path: &Path) -> Harness<'static, StudioApp> {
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

fn shown(h: &Harness<'static, StudioApp>) -> Vec<(char, String)> {
    h.state().totals_shown()
}

/// A picture of the window, resting, into `results`.
fn snapshot(h: &mut Harness<'static, StudioApp>, results: &mut SnapshotResults, name: &str) {
    h.event(egui::Event::PointerGone);
    settle(h);
    results.add(common::window_snapshot(h, name));
}

/// The pictures compared (not on a machine which renders them otherwise).
fn compare(results: SnapshotResults) {
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

#[test]
fn the_totals_plot_shows_a_time_course() {
    let (_dir, path) = store_of(&builder(glucose_totals()));
    let mut h = harness_of(&path);
    h.state_mut().set_time(0);
    settle(&mut h);
    // the field's amounts first
    assert_eq!(
        shown(&h),
        vec![
            ('A', "glucose in the blood".to_owned()),
            ('B', "glucose in the lumen".to_owned()),
        ]
    );
    // the legend gives the values at the time shown, amounts in mol
    h.get_by_label("A glucose in the blood: 1.00\u{a0}fmol");
    h.get_by_label("B glucose in the lumen: 0.00\u{a0}fmol");
    h.state_mut().set_time(1);
    settle(&mut h);
    h.get_by_label("A glucose in the blood: 1.50\u{a0}fmol");
    h.get_by_label("B glucose in the lumen: 200\u{a0}amol");
    // a line of another unit takes a lane of its own
    h.get_by_role_and_label(Role::Button, "Choose").click();
    settle(&mut h);
    h.get_by_label("Regions");
    h.get_by_label("Flows through each boundary tag");
    let mut results = SnapshotResults::new();
    snapshot(&mut h, &mut results, "studio_totals_choose");
    h.get_by_role_and_label(Role::CheckBox, "glucose mean in the blood (all)")
        .click();
    settle(&mut h);
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert_eq!(h.state().totals_lanes(), 2);
    h.get_by_label("C glucose mean in the blood (all): 1.50\u{a0}mM");
    // the lanes, the time axis and its unit under the last, whole within the pane
    let pane = h.state().totals_rect();
    for lane in h.state().totals_drawn_lanes() {
        assert!(
            lane.rect.bottom() <= pane.bottom() - 8.0 + 0.1,
            "the lane {lane:?} within the pane {pane:?} and its margin, none faded at its edge"
        );
    }
    // in the legend, each value stands with its own total's name, not with the next one's
    let at = |text: &str| h.get_by_role_and_label(Role::Label, text).rect();
    let (name, value) = (at("glucose in the blood"), at("1.50\u{a0}fmol"));
    let next = at("glucose in the lumen");
    assert!(
        value.top() - name.bottom() + 2.0 <= next.top() - value.bottom(),
        "the value {value:?} by its name {name:?}, apart from the next {next:?}"
    );
    snapshot(&mut h, &mut results, "studio_totals");
    compare(results);
}

#[test]
fn choose_allows_at_most_eight() {
    let many = (0..10)
        .map(|i| {
            total(
                &format!("s{i}.amount.blood"),
                Some(&format!("s{i} in the blood")),
                "mM*um^3",
                move |t| f64::from(i) + t,
            )
        })
        .collect();
    let (_dir, path) = store_of(&builder(many));
    let mut h = harness_of(&path);
    settle(&mut h);
    assert_eq!(shown(&h).len(), 8);
    h.get_by_role_and_label(Role::Button, "Choose").click();
    settle(&mut h);
    h.get_by_label("At most 8 at once.");
    let ninth = h.get_by_role_and_label(Role::CheckBox, "s8 in the blood");
    assert!(ninth.accesskit_node().is_disabled());
    // a total let go frees its letter for the next
    h.get_by_role_and_label(Role::CheckBox, "s0 in the blood")
        .click();
    settle(&mut h);
    h.get_by_role_and_label(Role::CheckBox, "s8 in the blood")
        .click();
    settle(&mut h);
    let now = shown(&h);
    assert_eq!(now.len(), 8);
    assert_eq!(now[0], ('A', "s8 in the blood".to_owned()));
    assert_eq!(now[1], ('B', "s1 in the blood".to_owned()));
}

#[test]
fn totals_grow_with_a_growing_run() {
    // a run of three output times, one written, its totals up to then
    let early: Vec<TotalSpec> = glucose_totals()
        .into_iter()
        .map(|mut s| {
            for v in &mut s.values[1..] {
                *v = f64::NAN;
            }
            s
        })
        .collect();
    let (_dir, path) = store_of(&builder(early).written(1));
    let store = Arc::new(
        pollster::block_on(ResultStore::open(Arc::new(FsStore::new(&path)))).expect("the store"),
    );
    let mut view = TotalsView::default();
    let mut ui = Harness::new_ui(|_| {});
    let read = |view: &mut TotalsView, store: &Arc<ResultStore>, ui: &mut Harness| {
        for _ in 0..2000 {
            view.poll(Some(&StoreInfo::Voxels(store.clone())));
            if !view.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
            ui.step();
        }
    };
    read(&mut view, &store, &mut ui);
    assert_eq!(view.reached(), Some(0.0));
    // the run goes on: its next times and totals written
    builder(glucose_totals()).write(&path);
    assert!(pollster::block_on(store.refresh()).expect("refreshed"));
    read(&mut view, &store, &mut ui);
    assert_eq!(view.reached(), Some(2.0));
    assert!(view.error().is_none());
}

#[test]
fn a_read_which_fails_is_told_until_one_succeeds() {
    let b = builder(glucose_totals());
    let (_dir, path) = store_of(&b);
    std::fs::remove_file(path.join("totals/glucose.amount.lumen/zarr.json")).unwrap();
    let mut h = harness_of(&path);
    settle(&mut h);
    let told = starting(&h, "The totals could not be read: ").count();
    assert_eq!(told, 1, "the failure is told");
    assert!(shown(&h).is_empty());
    // told again on a retry which fails too
    h.get_by_role_and_label(Role::Button, "Retry").click();
    settle(&mut h);
    assert!(starting(&h, "The totals could not be read: ").count() == 1);
    // the store mended: the next read succeeds and the failure goes
    b.write(&path);
    h.get_by_role_and_label(Role::Button, "Retry").click();
    settle(&mut h);
    assert!(
        starting(&h, "The totals could not be read")
            .next()
            .is_none()
    );
    assert_eq!(shown(&h).len(), 2);
}

#[test]
fn a_store_whose_totals_have_no_long_names_says_to_run_it_again() {
    let old = glucose_totals()
        .into_iter()
        .map(|mut s| {
            s.long_name = None;
            s
        })
        .collect();
    let (_dir, path) = store_of(&builder(old));
    let mut h = harness_of(&path);
    settle(&mut h);
    h.get_by_label(
        "The totals of this store were written before the engine named them: run it again to plot them.",
    );
    assert!(shown(&h).is_empty());
    assert!(
        h.get_by_role_and_label(Role::Button, "Choose")
            .accesskit_node()
            .is_disabled()
    );
}

fn record() -> Value {
    let file = |name: &str, stored: Option<&str>| json!({"name": name, "sha256": "ab".repeat(32), "bytes": 1234, "stored": stored});
    json!({
        "simulation": {
            "study": file("study.json", Some("inputs/study.json")),
            "scene": file("scene.json", None),
            "vessels": file("vessels.h5", None),
            "cell_model": null
        },
        "engine": {
            "version": "0.3.0", "commit": "8f0ee8b8a1b2c3d4", "dirty": false,
            "profile": "release", "rustc": "1.100.1", "cuda": true
        },
        "voxels": {
            "min_um": [10.0, 20.0, 30.0], "voxel_um": 5.0, "dims": [16, 16, 8],
            "levels": [[16, 16, 8], [8, 8, 4]], "voxels": 2048
        },
        "composition": {
            "tissue_voxels": 2000, "tissue_um3": 2.4e5, "blood_um3": 1.2e4, "bile_um3": null,
            "lumen_um3": {"A": 1500.0}, "pieces": {"A": 10, "V": 11},
            "terminals": {"A": 5, "V": 6}, "roots": {"A": 1, "V": 2},
            "held_voxels": 0, "secreting_voxels": null
        },
        "settings": {"time": {"end": 2.0}, "voxel": {"threads": 4}},
        "run": {
            "started_utc": "2026-12-09T13:57:32Z", "ended_utc": "2026-12-09T14:01:02Z",
            "command": ["voxstrata", "run", "study.json"], "threads": 4, "ranks": 1,
            "device_requested": "auto", "device_used": "cuda",
            "precision_requested": "single", "precision_used": "single"
        },
        "runtimes": {
            "phases": {"setup": 1.5, "transport": 200.25, "output": 8.0, "total": 209.75},
            "batches": [{"fields": ["glucose"], "plan_s": 0.5, "steps_s": 190.0, "output_s": 0.25}],
            "host_peak_bytes": 2147483648u64, "device_peak_bytes": [1073741824u64]
        },
        "infrastructure": {
            "host": "hu-gpu", "os": "Linux", "kernel": "7.0.0", "cpu": "EPYC 9554",
            "cores": 256, "memory_bytes": 2199023255552u64,
            "devices": [{
                "index": 0, "name": "RTX 4090", "compute_capability": [8, 9],
                "memory_bytes": 25769803776u64, "driver": "575.51", "cuda_runtime": "12.9",
                "nvrtc": null, "pci_bus_id": "0000:41:00.0",
                "uuid": "GPU-5f3c2a10-1b2c-3d4e-5f60-718293a4b5c6"
            }]
        }
    })
}

/// The nodes whose text starts with `prefix`.
fn starting<'h>(
    h: &'h Harness<'static, StudioApp>,
    prefix: &'h str,
) -> impl Iterator<Item = egui_kittest::Node<'h>> + 'h {
    h.query_all_by(move |n| {
        n.label().is_some_and(|l| l.starts_with(prefix))
            || n.value().is_some_and(|v| v.starts_with(prefix))
    })
    .filter(|n| n.accesskit_node().role() != Role::TextRun)
}

fn has_text(h: &Harness<'static, StudioApp>, text: &str) -> bool {
    h.query_all_by(|n| n.label().is_some_and(|l| l == text) || n.value().is_some_and(|v| v == text))
        .next()
        .is_some()
}

#[test]
fn about_this_run_lists_the_record() {
    let (_dir, path) = store_of(&builder(glucose_totals()).provenance(record()));
    let mut h = harness_of(&path);
    settle(&mut h);
    // the keyboard opens it: its button focused, Enter
    h.get_by_role_and_label(Role::Button, "About this run")
        .focus();
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    for text in [
        "Simulation",
        "study.json",
        "scene.json",
        "vessels.h5",
        "Run",
        "2026-12-09 13:57:32 UTC",
        "3 min 30 s",
        "Threads",
        "4",
        "CUDA (asked for auto)",
        "Runtimes",
        "transport",
        "3 min 20 s",
        "Engine",
        "0.3.0",
        "8f0ee8b8a1b2",
        "Voxels",
        "2,048 (16 × 16 × 8)",
        "Composition",
        "Infrastructure",
        "EPYC 9554, 256 logical CPUs",
        "Settings",
    ] {
        assert!(has_text(&h, text), "the record shows {text:?}");
    }
    let mut results = SnapshotResults::new();
    snapshot(&mut h, &mut results, "studio_about");
    compare(results);
    // and closes it: Escape
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(!has_text(&h, "Infrastructure"), "closed");
}

#[test]
fn the_stored_inputs_are_saved_from_the_record() {
    let (dir, path) = store_of(&builder(glucose_totals()).provenance(record()));
    std::fs::create_dir(path.join("inputs")).unwrap();
    std::fs::write(path.join("inputs/study.json"), b"{\"study\": 1}").unwrap();
    let saved = dir.path().join("saved");
    std::fs::create_dir(&saved).unwrap();
    let chosen = saved.clone();
    let opened = path.clone();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&opened, None).expect("the store opens");
            StudioApp::new(cc, dataset)
                .expect("the window")
                .with_folder_picker(Box::new(move |_| {
                    let chosen = chosen.clone();
                    Box::pin(async move { Some(chosen) })
                }))
        });
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    settle(&mut h);
    // only a file the store keeps has a button
    assert!(h.query_by_label("Save scene.json").is_none());
    h.get_by_label("Save study.json").click();
    let file = saved.join("study.json");
    // (the message goes again by itself: looked for step by step)
    let until_said = |h: &mut Harness<'static, StudioApp>, text: &str| {
        for _ in 0..2000 {
            h.step();
            if starting(h, text).next().is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("nothing said {text:?}");
    };
    until_said(&mut h, &format!("Saved {}.", file.display()));
    assert_eq!(std::fs::read(&file).unwrap(), b"{\"study\": 1}");
    settle(&mut h);
    // a file of its name in the folder is the reader's: it is left as it is
    std::fs::write(&file, b"mine").unwrap();
    h.get_by_label("Save study.json").click();
    let free = saved.join("study-1.json");
    until_said(
        &mut h,
        &format!("Saved {}: study.json was there already.", free.display()),
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"mine");
    assert_eq!(std::fs::read(&free).unwrap(), b"{\"study\": 1}");
    settle(&mut h);
    // one which the store lost says so
    std::fs::remove_file(path.join("inputs/study.json")).unwrap();
    std::fs::remove_file(&file).unwrap();
    h.get_by_label("Save study.json").click();
    until_said(
        &mut h,
        "Studio could not save study.json: the store holds no inputs/study.json.",
    );
    assert!(!file.exists());
}

#[test]
fn about_this_run_fits_a_phone() {
    let (_dir, path) = store_of(&builder(glucose_totals()).provenance(record()));
    let mut results = SnapshotResults::new();
    for (width, name) in [(320.0, None), (390.0, Some("studio_about_phone"))] {
        let opened = path.clone();
        let mut h = Harness::builder()
            .with_size([width, 640.0])
            .with_max_steps(64)
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_eframe(move |cc| {
                let dataset = Dataset::open(&opened, None).expect("the store opens");
                StudioApp::new(cc, dataset).expect("the window")
            });
        settle(&mut h);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
        h.step();
        h.get_by_role(Role::TextInput).type_text("About this run");
        h.step();
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        for label in ["Close", "Save study.json", "2026-12-09 13:57:32 UTC"] {
            let rect = h.get_by_label(label).rect();
            assert!(
                rect.min.x >= 8.0 && rect.max.x <= width - 8.0,
                "{label} at {width} pt: {rect:?}"
            );
        }
        // one column: the tissue's sections below the run's
        let [left, right] = ["Runtimes", "Composition"].map(|title| h.get_by_label(title).rect());
        assert!(right.min.y > left.max.y && (right.min.x - left.min.x).abs() < 1.0);
        if let Some(name) = name {
            snapshot(&mut h, &mut results, name);
            h.state_mut().set_light();
            snapshot(&mut h, &mut results, &format!("{name}_light"));
        }
    }
    compare(results);
}

#[test]
fn a_store_without_a_record_has_no_about_panel() {
    let (_dir, path) = store_of(&builder(glucose_totals()));
    let mut h = harness_of(&path);
    settle(&mut h);
    assert!(h.query_by_label("About this run").is_none());
}

#[test]
fn a_damaged_section_says_so_while_the_others_show() {
    let mut damaged = record();
    damaged["engine"] = json!({"version": 3});
    damaged.as_object_mut().unwrap().remove("infrastructure");
    let (_dir, path) = store_of(&builder(glucose_totals()).provenance(damaged));
    let mut h = harness_of(&path);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    settle(&mut h);
    assert!(has_text(&h, "study.json"), "the others show");
    assert!(has_text(&h, "Not recorded."), "a section missing");
    assert_eq!(
        starting(&h, "This section of the record is damaged: ").count(),
        1,
        "the damaged section says so"
    );
}

#[test]
fn a_property_tells_its_units_and_description_and_leaves_other_panels() {
    let b = builder(glucose_totals()).property("porosity", "1", |z, _, _| z as f32 / 8.0);
    let (_dir, path) = store_of(&b);
    let mut h = harness_of(&path);
    settle(&mut h);
    let field_before = h.state().panel_times();
    h.get_by_role_and_label(Role::Button, "Add a variable")
        .click();
    settle(&mut h);
    h.get_by_label("Add porosity").click();
    settle(&mut h);
    let variables: Vec<String> = h
        .state()
        .document()
        .panels
        .iter()
        .map(|p| p.variable.clone())
        .collect();
    assert_eq!(variables, vec!["glucose", "porosity"]);
    assert_eq!(
        h.state().panel_times()[0],
        field_before[0],
        "the field's panel unchanged"
    );
    // the inspector of the property says what it is
    assert!(has_text(&h, "property · no units · the same at every time"));
}

/// Change the root attributes of the voxel store at `path` on disk, as the engine rewrites
/// them.
fn rewrite_root(path: &Path, change: impl FnOnce(&mut Value)) {
    let file = path.join("zarr.json");
    let mut root: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    change(&mut root["attributes"]["voxstrata"]);
    std::fs::write(&file, serde_json::to_string(&root).unwrap()).unwrap();
}

/// Date the last write of the root attributes of the store at `path` `utc` (`13:59:32`, of
/// 2026-12-09).
fn root_written_at(path: &Path, utc: &str) {
    let clock: Vec<u64> = utc.split(':').map(|n| n.parse().unwrap()).collect();
    // 2026-12-09T00:00:00Z
    let s = 1_796_774_400 + clock[0] * 3600 + clock[1] * 60 + clock[2];
    std::fs::File::options()
        .write(true)
        .open(path.join("zarr.json"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(s))
        .unwrap();
}

/// The record of a run which has not recorded its end.
fn unended() -> Value {
    let mut r = record();
    r["run"]["ended_utc"] = Value::Null;
    r
}

/// Step `h` until `done` holds, at most a minute.
fn until(
    h: &mut Harness<'static, StudioApp>,
    what: &str,
    done: impl Fn(&Harness<'static, StudioApp>) -> bool,
) {
    let start = std::time::Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "{what}"
        );
        common::step(h);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn about_this_run_follows_a_voxel_run_to_its_end() {
    // every output time written: the store is followed no more, the run's end comes after
    let (_dir, path) = store_of(&builder(glucose_totals()).provenance(unended()));
    root_written_at(&path, "13:59:32");
    let mut h = harness_of(&path);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    until(&mut h, "the record shows", |h| {
        has_text(h, "no end recorded")
    });
    // (the store holds its record, when its root was written is read)
    until(&mut h, "the last output", |h| {
        has_text(h, "2026-12-09 13:59:32 UTC")
    });
    assert!(has_text(&h, "2 min 00 s up to the last output"));
    // the engine records the end in the root after its last output
    rewrite_root(&path, |v| {
        v["provenance"]["run"]["ended_utc"] = json!("2026-12-09T14:01:02Z");
    });
    root_written_at(&path, "14:01:02");
    until(&mut h, "the end of the run shows", |h| {
        has_text(h, "3 min 30 s")
    });
    assert!(has_text(&h, "2026-12-09 14:01:02 UTC"));
    assert!(!has_text(&h, "no end recorded"));
}

#[test]
fn a_run_with_no_output_yet_says_so() {
    let (_dir, path) = store_of(&builder(glucose_totals()).provenance(unended()).written(0));
    let mut h = harness_of(&path);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    until(&mut h, "the record shows", |h| {
        has_text(h, "no end recorded")
    });
    // no time of an output which does not exist
    assert!(has_text(&h, "none yet"), "the last output");
    assert!(has_text(&h, "not known: nothing is output yet"));
    assert_eq!(starting(&h, "2026-").count(), 1, "the start's time alone");
}

#[test]
fn a_store_which_keeps_no_count_of_its_outputs_tells_no_last_output() {
    // a writer before the root kept `written`: the root is not rewritten at each output
    let (_dir, path) = store_of(&builder(glucose_totals()).provenance(unended()));
    rewrite_root(&path, |v| {
        v.as_object_mut().unwrap().remove("written");
    });
    let mut h = harness_of(&path);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "About this run")
        .click();
    until(&mut h, "the record shows", |h| {
        has_text(h, "no end recorded")
    });
    assert!(has_text(
        &h,
        "not known: no end recorded, no time of its last output"
    ));
    assert!(h.query_by_label("Last output").is_none());
}

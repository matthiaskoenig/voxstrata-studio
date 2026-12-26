//! A study run from Build mode on this machine: when Run is on, what it sends, what is seen of the
//! run, and how the window closes over one. The simulator is a fake but in the last test, and each
//! test checks that nothing of what it started is left.
#![cfg(not(target_arch = "wasm32"))]

#[path = "common/archive.rs"]
mod archive;
#[path = "common/bench.rs"]
mod bench;
#[path = "common/build.rs"]
mod build;
mod common;
#[path = "builder_run/page.rs"]
mod page;
#[path = "common/plain_store.rs"]
mod plain_store;
#[path = "builder_run/server.rs"]
mod server;
#[path = "../../voxstrata-compute/tests/supervised/mod.rs"]
mod supervised;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bench::{Bench, TIMES, run_until};
use build::*;
use egui::accesskit::Role;
use egui::{Key, ViewportCommand, ViewportId};
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use voxstrata_compute::run::{
    RunEnd, RunEvent, RunRequest, RunState, Runner, StoreAt, TargetOptions,
};
use voxstrata_doc::builder::check::{Checked, MAX_MESSAGES};
use voxstrata_doc::builder::facts::Facts;
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_studio::StudioApp;
use voxstrata_studio::builder::Place;
use voxstrata_studio::builder::checks::{CheckId, Checks};
use voxstrata_studio::builder::files::{self, Disk, Files, SaveError};
use voxstrata_studio::builder::run::Phase;
use voxstrata_studio::builder::take_in::{Origin, TakeInError, take_in};

/// Longer than a test waits.
const LIVES: u64 = 90_000;

const INLET: &str = "boundaries 1 fixed concentration";

// --- helpers ------------------------------------------------------------------------------------

/// Whether Run is on; else why not.
fn run_is_on(h: &Window) -> Result<(), String> {
    let node = h.get_by_role_and_label(Role::Button, "Run");
    let node = node.accesskit_node();
    match node.is_disabled() {
        false => Ok(()),
        true => Err(node.description().unwrap_or_default()),
    }
}

/// Waits until Run is on, and clicks it.
fn run(h: &mut Window) {
    until(h, "Run to be on", |h| run_is_on(h).is_ok());
    click(h, "Run");
}

fn set_run(h: &mut Window, pointer: &str, value: Value) {
    h.state_mut().edit_study(set(pointer, value));
    settle(h);
}

fn running(h: &mut Window) {
    run_until(h, "the simulator", |run| {
        run.state == Phase::Going(RunState::Running)
    });
}

fn ended(h: &mut Window) -> RunEnd {
    run_until(h, "the end", |run| matches!(run.state, Phase::Ended(_)));
    match &h.state().study_run().unwrap().state {
        Phase::Ended(end) => end.clone(),
        other => panic!("{other:?}"),
    }
}

/// A runner that keeps what it was given, and tells what the test says.
#[derive(Clone, Default)]
struct Kept(Rc<RefCell<KeptRuns>>);

#[derive(Default)]
struct KeptRuns {
    started: Vec<RunRequest>,
    stops: usize,
    /// How often a run that waited was told to go on.
    proceeds: usize,
    /// The files that were downloaded.
    saved: Vec<(String, Vec<u8>)>,
    events: Vec<RunEvent>,
}

impl Runner for Kept {
    fn start(&mut self, request: RunRequest) {
        let mut runs = self.0.borrow_mut();
        runs.started.push(request);
        runs.events.push(RunEvent::State(RunState::Starting));
        runs.events.push(RunEvent::State(RunState::Running));
    }

    fn stop(&mut self) {
        let mut runs = self.0.borrow_mut();
        runs.stops += 1;
        runs.events.push(RunEvent::State(RunState::Stopping));
    }

    fn take(&mut self) -> Vec<RunEvent> {
        std::mem::take(&mut self.0.borrow_mut().events)
    }

    fn proceed(&mut self) {
        self.0.borrow_mut().proceeds += 1;
    }

    fn save(&mut self, name: &str, parts: &[Arc<[u8]>]) -> Result<(), String> {
        let saved = (name.to_owned(), parts.concat());
        self.0.borrow_mut().saved.push(saved);
        Ok(())
    }
}

impl Kept {
    fn tell(&self, event: RunEvent) {
        self.0.borrow_mut().events.push(event);
    }

    fn proceeds(&self) -> usize {
        self.0.borrow().proceeds
    }

    fn started(&self) -> Vec<RunRequest> {
        self.0.borrow().started.clone()
    }

    fn app(&self, bench: &Bench) -> impl FnOnce(StudioApp) -> StudioApp + 'static {
        let (kept, with) = (self.clone(), bench.app());
        move |app| with(app).with_runner(Box::new(|_| Box::new(kept)))
    }
}

/// The channel in a window whose runner starts nothing.
fn kept() -> (Bench, Kept, Window) {
    let (bench, kept) = (Bench::new(json!({})), Kept::default());
    let mut h = bench.window(Some(&bench.study.clone()), kept.app(&bench));
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    (bench, kept, h)
}

/// Asks the window to close, as its button does; what it does about it.
fn close(h: &mut Window) -> Vec<ViewportCommand> {
    let root = ViewportId::ROOT;
    let events = &mut h.input_mut().viewports.get_mut(&root).unwrap().events;
    events.push(egui::ViewportEvent::Close);
    let done = step(h);
    let events = &mut h.input_mut().viewports.get_mut(&root).unwrap().events;
    events.clear();
    done
}

/// Draws the window once; what it asks of its system.
fn step(h: &mut Window) -> Vec<ViewportCommand> {
    h.step();
    h.output().viewport_output[&ViewportId::ROOT]
        .commands
        .clone()
}

/// Draws the window often enough for a new dialog to be there.
fn settle_drawn(h: &mut Window) {
    for _ in 0..4 {
        h.step();
    }
}

/// Steps until the window closes itself.
fn until_closed(h: &mut Window) {
    let started = Instant::now();
    let closes = |h: &Window| {
        let output = &h.output().viewport_output[&ViewportId::ROOT];
        output.commands.contains(&ViewportCommand::Close)
    };
    // (it may have done so in the pass of the last click)
    while !closes(h) {
        common::step(h);
        assert!(started.elapsed() < Duration::from_secs(20), "it stays open");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn archive_of(study: &Path, scene: Option<Value>) -> Vec<u8> {
    let dir = study.parent().unwrap();
    let of = |name: &str| std::fs::read(dir.join(name)).unwrap();
    let scene = scene.map_or_else(|| of("scene.json"), |scene| scene.to_string().into());
    archive::zip(&[
        archive::entry("cell.xml", &of("cell.xml")),
        archive::entry("scene.json", &scene),
        archive::entry("study.json", &of("study.json")),
        archive::entry("domains.json", b"{}"),
    ])
}

/// The window with nothing in it, which is given the archive of the channel, with `scene`, and
/// `folders` one after another.
fn takes_in(bench: &Bench, scene: Option<Value>, folders: &[&Path]) -> Window {
    let zip = bench.dir.path().join("channel.zip");
    std::fs::write(&zip, archive_of(&bench.study, scene)).unwrap();
    let (with, zips, folders) = (bench.app(), picks(&[&zip, &zip]), picks(folders));
    bench.window(None, |app| {
        with(app)
            .with_archive_picker(Box::new(zips))
            .with_folder_picker(Box::new(folders))
    })
}

fn is_at(h: &Window, path: &Path) -> bool {
    let builder = h.state().builder();
    builder.is_some_and(|b| b.place == Place::Disk(path.to_owned()))
}

fn scene_path(h: &Window) -> Value {
    let builder = h.state().builder().unwrap();
    let at = At::new(Part::Scene, "/mesh/path");
    builder.doc.get(&at).cloned().unwrap_or_default()
}

fn new_folder(bench: &Bench, name: &str) -> PathBuf {
    let folder = bench.dir.path().join(name);
    std::fs::create_dir(&folder).unwrap();
    folder
}

/// Makes the study of the bench one of two lobules, for the finite elements unless the voxel engine
/// is chosen; with `cells` it has those of the channel.
fn lobules(bench: &Bench, cells: bool) {
    let dir = bench.study.parent().unwrap();
    let contracts =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../voxstrata-doc/tests/studies/contracts");
    std::fs::copy(contracts.join("scene-lobules.json"), dir.join("scene.json")).unwrap();
    let mut study = json!({
        "version": "study/1",
        "scene": "scene.json",
        "fields": [{
            "id": "oxygen",
            "diffusion": 2000,
            "boundaries": [{"tag": "portal_wall", "dirichlet": 0.1}],
        }],
        "perfusion": {
            "viscosity": 0.0035,
            "k_across": 0.0175,
            "boundaries": [
                {"tag": "portal_wall", "pressure": 200},
                {"tag": "central_wall", "pressure": 100},
            ],
        },
        "time": {"end": 10, "dt": 0.5, "outputs": [0, 10]},
    });
    if cells {
        study["cells"] = json_of(&bench.study)["cells"].clone();
        // (that is for the voxel engine alone)
        let volumes = study["cells"]["volumes"].as_object_mut().unwrap();
        volumes.remove("voxel");
        study["fields"][0]["id"] = json!("S");
        study["fields"][0]["porosity"] = json!(0.2);
        let mut other = study["fields"][0].clone();
        other["id"] = json!("P");
        study["fields"].as_array_mut().unwrap().push(other);
    }
    std::fs::write(&bench.study, study.to_string()).unwrap();
}

// --- taking in ----------------------------------------------------------------------------------

#[test]
fn the_channel_study_is_taken_in_edited_run_and_watched() {
    let bench = Bench::gated(json!({"lines": ["voxel run: 8 voxels"]}));
    let taken = new_folder(&bench, "taken");
    let mut h = takes_in(&bench, None, &[&taken]);
    click(&mut h, "Take in an archive");
    let study = taken.join("study.json");
    until(&mut h, "the study", |h| is_at(h, &study));
    settle(&mut h);
    assert!(h.state().building() && !unsaved(&h));

    select(&mut h, "S");
    type_into(&mut h, INLET, "2");
    settle(&mut h);
    assert!(unsaved(&h));
    run(&mut h);
    running(&mut h);
    // saved first
    assert_eq!(
        json_of(&study)["fields"][0]["boundaries"][0]["dirichlet"],
        2
    );
    assert!(!unsaved(&h));
    assert_eq!(run_is_on(&h), Err("A run is going. Stop it first.".into()));
    assert_says(&h, "This machine");
    assert_says(&h, "taken-001");
    let run = bench.sub("taken-001");
    until_said(&mut h, "voxel run: 8 voxels");

    // the store is begun: nothing opens yet, and nobody calls that an error
    bench.open(0);
    run_until(&mut h, "the store", |run| run.store.is_some());
    wait(&mut h);
    assert_eq!(h.state().store_name(), None);
    assert!(!says(&h, "could not be"));
    // its first time: it opens by itself, in the views, beside the study
    bench.open(1);
    until(&mut h, "the store", |h| h.state().store_name().is_some());
    assert_eq!(h.state().store_name(), Some("taken-001"));
    assert!(h.state().building());
    until_said(&mut h, "1 of 4 times");
    assert_eq!(h.state().time(), 0);
    // it grows, and the views follow it
    for (n, at) in [(2, "5"), (3, "10"), (4, "20")] {
        bench.open(n);
        until_said(&mut h, &format!("{n} of 4 times"));
        until(&mut h, "the time", |h| h.state().time() == n - 1);
        assert_says(&h, &format!("{at} of 20 s"));
    }
    bench.open(5);
    bench.open(6);
    assert!(matches!(ended(&mut h), RunEnd::Done { .. }));
    // what is written last is there by itself as well, and the views stay at their time
    until(&mut h, "the totals", |h| {
        !h.state().totals_shown().is_empty()
    });
    settle(&mut h);
    assert_eq!(h.state().time(), 3);
    assert!(!says(&h, "was made again"));
    assert_says(&h, "Done");
    assert_eq!(run_is_on(&h), Ok(()));

    // what ran is the study with its edit
    let ran = json_of(&run.join("study.json"));
    assert_eq!(ran["fields"][0]["boundaries"][0]["dirichlet"], 2);
    let cell = ran["cells"]["model"].as_str().unwrap();
    assert_eq!(Path::new(cell), taken.join("cell.xml"));
    drop(h);
    bench.nothing_is_left();
}

#[test]
fn a_folder_that_holds_a_study_is_asked_about_and_untouched_until_then() {
    let bench = Bench::new(json!({}));
    let folder = new_folder(&bench, "there");
    std::fs::write(folder.join("study.json"), "mine").unwrap();
    let mut h = takes_in(&bench, None, &[&folder, &folder]);
    let names = |folder: &Path| std::fs::read_dir(folder).unwrap().count();
    click(&mut h, "Take in an archive");
    until_said(&mut h, "Replace the file?");
    assert_says(&h, "study.json");
    assert_eq!(std::fs::read(folder.join("study.json")).unwrap(), b"mine");
    assert_eq!(names(&folder), 1);
    click(&mut h, "Cancel");
    settle(&mut h);
    assert_eq!(std::fs::read(folder.join("study.json")).unwrap(), b"mine");
    assert_eq!(names(&folder), 1);
    assert!(h.state().builder().is_none());
    // from the palette as well
    palette(&mut h, "Take in a study archive");
    until_said(&mut h, "Replace the file?");
    click(&mut h, "Replace");
    until(&mut h, "the study", |h| {
        is_at(h, &folder.join("study.json"))
    });
    assert_eq!(names(&folder), 4);
}

#[test]
fn the_file_of_where_a_study_came_from_is_not_called_a_file_of_the_archive() {
    // (the archive holds none: the one in the folder says where another study came from, and goes)
    let bench = Bench::new(json!({}));
    let folder = new_folder(&bench, "there");
    std::fs::write(folder.join("voxstrata-studio.json"), "older").unwrap();
    let mut h = takes_in(&bench, None, &[&folder, &folder]);
    click(&mut h, "Take in an archive");
    until_said(&mut h, "Replace the file?");
    let goes = "voxstrata-studio.json, which says where the study in that folder came from. It \
        is removed: this archive does not say where it came from.";
    assert_says(&h, &format!("{} already holds {goes}", folder.display()));
    assert!(!says(&h, "of the archive"));
    assert!(!says(&h, "What it holds is lost."));
    click(&mut h, "Cancel");
    settle(&mut h);
    // beside a file of the archive it is told apart from it
    std::fs::write(folder.join("study.json"), "mine").unwrap();
    palette(&mut h, "Take in a study archive");
    until_said(&mut h, "Replace the files?");
    let holds = format!(
        "{} already holds a file of the archive: study.json.",
        folder.display()
    );
    assert_says(&h, &holds);
    assert_says(&h, "What it holds is lost.");
    assert_says(&h, &format!("It also holds {goes}"));
    // (the question is laid out anew for what it holds now)
    settle_drawn(&mut h);
    click(&mut h, "Replace");
    until(&mut h, "the study", |h| {
        is_at(h, &folder.join("study.json"))
    });
    assert!(!folder.join("voxstrata-studio.json").exists());
}

#[test]
fn what_a_studio_that_was_killed_left_in_the_folder_is_told() {
    let bench = Bench::new(json!({}));
    let folder = new_folder(&bench, "there");
    // (as one leaves it between two moves over the user's files, and one in the writing)
    let [moving, writing] = [".take-in.1.0.tmp", ".take-in.1.7.tmp"].map(|n| folder.join(n));
    std::fs::create_dir_all(moving.join("old")).unwrap();
    std::fs::write(moving.join("old/mine.json"), "mine").unwrap();
    std::fs::create_dir_all(writing.join("new")).unwrap();
    let mut h = takes_in(&bench, None, &[&folder, &folder]);
    click(&mut h, "Take in an archive");
    // it is no file of the user's that is asked about: the study is taken in
    until_said(&mut h, "An earlier archive was cut off");
    assert!(folder.join("study.json").exists());
    let said = |h: &Window| {
        assert_says(h, ".take-in.1.0.tmp");
        assert_says(h, ".take-in.1.7.tmp");
        let old = moving.join("old").display().to_string();
        assert_says(h, &format!("The files that it was replacing are in {old}."));
    };
    settle_drawn(&mut h);
    said(&h);
    click(&mut h, "OK");
    until(&mut h, "the study", |h| {
        is_at(h, &folder.join("study.json"))
    });
    settle(&mut h);
    assert!(!says(&h, ".take-in"));
    // it is not touched, and told again where a question about the folder is asked
    assert_eq!(
        std::fs::read(moving.join("old/mine.json")).unwrap(),
        b"mine"
    );
    palette(&mut h, "Take in a study archive");
    until_said(&mut h, "Replace the files?");
    settle_drawn(&mut h);
    said(&h);
    click(&mut h, "Cancel");
}

#[test]
fn an_archive_that_is_refused_says_why() {
    let bench = Bench::new(json!({}));
    let folder = new_folder(&bench, "empty");
    let mut h = takes_in(&bench, None, &[&folder]);
    let entries = [archive::entry("../study.json", b"{}")];
    std::fs::write(bench.dir.path().join("channel.zip"), archive::zip(&entries)).unwrap();
    click(&mut h, "Take in an archive");
    until_said(&mut h, "leads out of the folder");
    assert_says(&h, "The archive could not be taken in");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
}

fn vessels(path: &str) -> Value {
    json!({
        "version": "scene/1",
        "dimension": 3,
        "units": {"length": "um"},
        "mesh": {
            "format": "voxels",
            "path": path,
            "voxel_um": 100,
            "bounds_um": [[0, 0, 0], [800, 100, 100]],
        },
    })
}

#[test]
fn a_tree_study_gets_the_vessels_folder_of_the_settings() {
    let bench = Bench::new(json!({}));
    let trees = new_folder(&bench, "Rectangle_quad_10");
    let [first, second] = ["first", "second"].map(|name| new_folder(&bench, name));
    let scene = vessels("Rectangle_quad_10");
    bench.set(|settings| settings["compose"] = json!({"vessels": trees}));
    let mut h = takes_in(&bench, Some(scene.clone()), &[&first]);
    click(&mut h, "Take in an archive");
    until(&mut h, "the study", |h| is_at(h, &first.join("study.json")));
    settle(&mut h);
    // it is an edit of the study: seen, not saved, and undone as any other
    assert_eq!(scene_path(&h), json!(trees));
    assert!(unsaved(&h));
    assert_eq!(json_of(&first.join("scene.json")), scene);
    click(&mut h, "Undo");
    settle(&mut h);
    assert_eq!(scene_path(&h), "Rectangle_quad_10");
    assert!(!unsaved(&h));
    drop(h);
    // without the setting it is asked for, and kept
    bench.set(|settings| settings["compose"] = json!({}));
    let mut h = takes_in(&bench, Some(scene.clone()), &[&second, &trees]);
    click(&mut h, "Take in an archive");
    until_said(&mut h, "Where are the vessels?");
    assert_eq!(scene_path(&h), "Rectangle_quad_10");
    click(&mut h, "Choose the folder");
    until(&mut h, "the folder", |h| scene_path(h) == json!(trees));
    until(&mut h, "the settings", |_| {
        bench.kept()["compose"]["vessels"] == json!(trees)
    });
    settle(&mut h);
}

// --- the gate -----------------------------------------------------------------------------------

#[test]
fn run_is_off_while_the_study_has_an_error_and_says_which() {
    let (_bench, kept, mut h) = kept();
    set_run(&mut h, "/time/dt", json!(-1));
    let why = run_is_on(&h).unwrap_err();
    assert!(why.contains("Time") && why.contains("dt"), "{why}");
    palette(&mut h, "Build run");
    settle(&mut h);
    assert!(kept.started().is_empty());
    set_run(&mut h, "/time/dt", json!(0.5));
    assert_eq!(run_is_on(&h), Ok(()));
    palette(&mut h, "Build run");
    until(&mut h, "the run", |_| kept.started().len() == 1);
    assert_eq!(kept.started()[0].study["time"]["dt"], 0.5);
}

#[test]
fn run_is_off_while_there_is_no_simulator_or_no_compiler_and_says_so() {
    let bench = Bench::new(json!({}));
    bench.set(|settings| settings["simulator"] = json!("/nowhere/voxstrata"));
    let mut h = bench.channel();
    until(&mut h, "the reason", |h| {
        run_is_on(h).is_err_and(|why| why.contains("/nowhere/voxstrata"))
    });
    assert!(run_is_on(&h).unwrap_err().contains("Settings"));
    // set right in the window, it is looked for again
    let mut settings = h.state().settings().clone();
    settings.simulator = Some(bench.simulator.clone());
    h.state_mut().set_settings(settings);
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    drop(h);

    bench.set(|settings| settings["simulator"] = json!(bench.simulator));
    let (folder, path) = (bench.settings(), bench.study.clone());
    let mut h = bench.window(Some(&path), |app| {
        app.with_settings(folder)
            .with_environment(Arc::new(|_| None))
    });
    until(&mut h, "the reason", |h| {
        run_is_on(h).is_err_and(|why| why.contains("compiler"))
    });
}

#[test]
fn a_study_with_unknown_fields_cannot_run() {
    let bench = Bench::new(json!({}));
    let mut study = json_of(&bench.study);
    study["time"]["warp"] = json!(9);
    std::fs::write(&bench.study, study.to_string()).unwrap();
    let mut h = bench.channel();
    until(&mut h, "Run", |h| {
        h.query_by_role_and_label(Role::Button, "Run").is_some()
    });
    let why = run_is_on(&h).unwrap_err();
    assert!(why.contains("Time \u{203a} warp"), "{why}");
}

#[test]
fn what_this_machine_refuses_is_said_beside_the_options() {
    // (the exclusive model with a flow that changes is for the browser)
    let (_bench, kept, mut h) = kept();
    let exclusive = Command {
        label: "exclusive".into(),
        edits: vec![
            Edit::Set {
                at: At::new(Part::Study, "/time/dt"),
                value: json!(0.5),
            },
            Edit::Set {
                at: At::new(Part::Study, "/voxel"),
                value: json!({"exclusive": {
                    "version": "exclusive/1", "seed": 1, "step_s": 1, "tumor_fraction": 0.5,
                    "resistant_fraction": 0.5, "center_um": [400, 50, 50],
                    "semiaxes_um": [100, 40, 40], "rotation_deg": [0, 0, 0],
                    "coupling": "dynamic",
                }}),
            },
        ],
        merge: None,
    };
    h.state_mut().edit_study(exclusive);
    settle(&mut h);
    let why = run_is_on(&h).unwrap_err();
    let refused = "This machine does not run voxel.exclusive with the coupling dynamic.";
    assert!(why.starts_with(refused), "{why}");
    assert!(kept.started().is_empty());
    // seen as well, not only by who points at Run: under the options, over the state of the run
    let said = h.get_all_by_label_contains(refused);
    let said = said.map(|n| n.rect()).find(|r| r.left() < 220.0);
    let said = said.expect("it is in the panel of the run");
    let options = h.get_by_role_and_label(Role::ComboBox, "Device").rect();
    let state = h.get_by_label("Nothing was run yet").rect();
    assert!(options.bottom() <= said.top() && said.bottom() <= state.top());
}

#[test]
fn a_study_with_errors_that_are_not_listed_does_not_run() {
    /// Checks as ever, and lists nothing.
    struct Silent(Held);
    impl Checks for Silent {
        fn ask(&mut self, id: CheckId, study: Value, scene: Value, facts: Facts) {
            self.0.ask(id, study, scene, facts);
            self.0.let_go(id);
        }
        fn take(&mut self) -> Option<(CheckId, Checked)> {
            let (id, mut checked) = self.0.take()?;
            checked.messages.clear();
            Some((id, checked))
        }
    }
    let (bench, kept) = (Bench::new(json!({})), Kept::default());
    let with = kept.app(&bench);
    let mut h = bench.window(Some(&bench.study.clone()), |app| {
        with(app).with_checks(Box::new(Silent(Held::default())))
    });
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    // more errors than are listed
    let field = json!({"id": "S", "diffusion": -1});
    set_run(&mut h, "/fields", vec![field; 2 * MAX_MESSAGES].into());
    let why = "The study has errors that are not listed.";
    until(&mut h, "Run to be off", |h| run_is_on(h).is_err());
    assert_eq!(run_is_on(&h), Err(why.into()));
    palette(&mut h, "Build run");
    wait(&mut h);
    assert!(kept.started().is_empty());
}

#[test]
fn a_click_waits_while_the_settings_are_open() {
    let (bench, kept) = (Bench::new(json!({})), Kept::default());
    let disk = Arc::new(Slow::default());
    let (with, given) = (kept.app(&bench), disk.clone());
    let mut h = bench.window(Some(&bench.study.clone()), move |app| {
        with(app).with_files(given)
    });
    // (a save holds the click back until the settings are open)
    set_run(&mut h, "/time/dt", json!(0.5));
    let go = disk.hold();
    save_keys(&mut h);
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    palette(&mut h, "Build run");
    palette(&mut h, "Settings");
    until_said(&mut h, "Simulator");
    go.send(()).unwrap();
    wait(&mut h);
    assert!(!unsaved(&h) && kept.started().is_empty());
    h.key_press(Key::Escape);
    until(&mut h, "the run", |_| kept.started().len() == 1);
}

#[test]
fn a_compiler_of_another_engine_does_not_count() {
    // the voxel engine needs C++, which is there; the finite elements need C, which is not
    let bench = Bench::new(json!({}));
    lobules(&bench, true);
    let (kept, folder) = (Kept::default(), bench.settings());
    let runner = kept.clone();
    let mut h = bench.window(Some(&bench.study.clone()), move |app| {
        let here = std::env::current_exe().unwrap();
        app.with_settings(folder)
            .with_environment(Arc::new(move |name| {
                (name == "CXX").then(|| here.clone().into())
            }))
            .with_runner(Box::new(|_| Box::new(runner)))
    });
    let no_c = |h: &Window| run_is_on(h).is_err_and(|why| why.contains("No C compiler"));
    until(&mut h, "no C compiler", no_c);
    let choose = |h: &mut Window, name: &str, option: &str| {
        h.get_by_role_and_label(Role::ComboBox, name).click();
        settle(h);
        h.get_by_label(option).click();
        settle(h);
    };
    choose(&mut h, "Engine", "Voxels");
    type_into(&mut h, "Voxel edge", "20");
    settle(&mut h);
    choose(&mut h, "Device", "CPU");
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    choose(&mut h, "Engine", "Finite elements");
    until(&mut h, "no C compiler", no_c);
    palette(&mut h, "Build run");
    wait(&mut h);
    assert!(kept.started().is_empty());
}

#[test]
fn an_edit_between_the_click_and_the_start_never_runs_unchecked() {
    let (bench, kept, mut h) = kept();
    let disk = Arc::new(Slow::default());
    // (the window is made anew with a disk that is held)
    drop(h);
    let (with, held) = (kept.app(&bench), disk.clone());
    h = bench.window(Some(&bench.study.clone()), move |app| {
        with(app).with_files(held)
    });
    set_run(&mut h, "/time/dt", json!(0.5));
    let go = disk.hold();
    run(&mut h);
    wait(&mut h);
    // while the study is being saved it gets an error, which nothing checked before the start
    h.state_mut().edit_study(set("/time/dt", json!(-1)));
    h.step();
    assert!(kept.started().is_empty());
    go.send(()).unwrap();
    until(&mut h, "the run", |_| kept.started().len() == 1);
    settle(&mut h);
    let sent = kept.started();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].study["time"]["dt"], 0.5);
    assert_eq!(json_of(&bench.study)["time"]["dt"], 0.5);
    assert_eq!(value(&h, "/time/dt"), -1);
    assert_says(&h, "The result is of the study as it was at Run.");
}

#[test]
fn a_click_while_the_study_is_checked_waits_for_that_check() {
    let bench = Bench::new(json!({}));
    let (kept, checks) = (Kept::default(), Held::default());
    let (with, given) = (kept.app(&bench), checks.clone());
    let mut h = harness([1440.0, 900.0], {
        let path = bench.study.display().to_string();
        move |cc| {
            let app = StudioApp::launch(cc, Some(&path), None).unwrap();
            with(app).with_checks(Box::new(given))
        }
    });
    until(&mut h, "the facts", |h| {
        h.state().builder().is_some_and(|b| b.facts.model.is_some())
    });
    h.step();
    checks.let_go(checks.last());
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    // an edit with an error, and Run before anybody knows of it
    h.state_mut().edit_study(set("/time/dt", json!(-1)));
    h.step();
    palette(&mut h, "Build run");
    wait(&mut h);
    assert!(kept.started().is_empty());
    until(&mut h, "Run to be off", |h| run_is_on(h).is_err());
    checks.let_go(checks.last());
    until_said(&mut h, "The study does not run");
    assert!(kept.started().is_empty());
    assert_eq!(json_of(&bench.study)["time"]["dt"], 0.25, "it was saved");
}

// --- saving first -------------------------------------------------------------------------------

/// The disk, whose saves wait or fail as the test says.
#[derive(Default)]
struct Slow {
    held: std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    fails: std::sync::atomic::AtomicBool,
}

/// Lets a disk go on that is held.
type Go = std::sync::mpsc::Sender<()>;

impl Slow {
    fn hold(&self) -> Go {
        let (go, held) = std::sync::mpsc::channel();
        *self.held.lock().unwrap() = Some(held);
        go
    }
}

type Saved = voxstrata_data::BoxFuture<'static, Result<(), SaveError>>;

impl Files for Slow {
    fn open(
        &self,
        path: PathBuf,
    ) -> voxstrata_data::BoxFuture<'static, Result<voxstrata_doc::builder::StudyDoc, String>> {
        Disk.open(path)
    }

    fn save(&self, files: Vec<(PathBuf, Vec<u8>)>, read: Vec<Vec<u8>>) -> Saved {
        let held = self.held.lock().unwrap().take();
        let fails = self.fails.load(std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move {
            if let Some(held) = held {
                let _ = held.recv_timeout(Duration::from_secs(60));
            }
            if fails {
                return Err(SaveError::Failed {
                    path: files[1].0.clone(),
                    why: "the disk is full".into(),
                    written: Vec::new(),
                });
            }
            files::save(files, read).await
        })
    }

    fn facts(
        &self,
        files: Vec<(voxstrata_doc::builder::SideFile, PathBuf)>,
    ) -> voxstrata_data::BoxFuture<'static, voxstrata_doc::builder::facts::Facts> {
        Disk.facts(files)
    }

    fn take_in(
        &self,
        archive: Arc<[u8]>,
        folder: PathBuf,
        overwrite: bool,
        origin: Option<Origin>,
    ) -> voxstrata_data::BoxFuture<'static, Result<PathBuf, TakeInError>> {
        let held = self.held.lock().unwrap().take();
        let fails = self.fails.load(std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move {
            if let Some(held) = held {
                let _ = held.recv_timeout(Duration::from_secs(60));
            }
            if fails {
                let (path, why) = (folder, "the disk is full".into());
                return Err(TakeInError::Io { path, why });
            }
            take_in(archive, folder, overwrite, origin).await
        })
    }
}

#[test]
fn a_save_that_fails_starts_nothing_and_says_why() {
    let (bench, kept) = (Bench::new(json!({})), Kept::default());
    let disk = Arc::new(Slow::default());
    disk.fails.store(true, std::sync::atomic::Ordering::SeqCst);
    let (with, given) = (kept.app(&bench), disk.clone());
    let mut h = bench.window(Some(&bench.study.clone()), move |app| {
        with(app).with_files(given)
    });
    set_run(&mut h, "/time/dt", json!(0.5));
    run(&mut h);
    until_said(&mut h, "the disk is full");
    assert_says(&h, "nothing runs");
    wait(&mut h);
    assert!(kept.started().is_empty());
    // the next one goes
    disk.fails.store(false, std::sync::atomic::Ordering::SeqCst);
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
}

#[test]
fn a_file_changed_by_another_program_is_asked_about_before_the_run() {
    let (bench, kept, mut h) = kept();
    let theirs = std::fs::read_to_string(&bench.study).unwrap() + "\n";
    std::fs::write(&bench.study, &theirs).unwrap();
    set_run(&mut h, "/time/dt", json!(0.5));
    run(&mut h);
    until_said(&mut h, "Replace the file?");
    assert!(kept.started().is_empty());
    click(&mut h, "Cancel");
    settle(&mut h);
    assert!(kept.started().is_empty());
    assert_eq!(std::fs::read_to_string(&bench.study).unwrap(), theirs);
    // Cancel is of the run as well: it does not start with a later save
    save(&mut h);
    until_said(&mut h, "Replace the file?");
    click(&mut h, "Replace");
    settle(&mut h);
    assert!(!unsaved(&h) && kept.started().is_empty());
    set_run(&mut h, "/time/dt", json!(0.125));
    std::fs::write(&bench.study, &theirs).unwrap();
    run(&mut h);
    until_said(&mut h, "Replace the file?");
    click(&mut h, "Replace");
    until(&mut h, "the run", |_| kept.started().len() == 1);
    assert_eq!(kept.started()[0].study["time"]["dt"], 0.125);
}

#[test]
fn the_folder_of_runs_is_asked_for_once_and_kept() {
    let (bench, kept) = (Bench::new(json!({})), Kept::default());
    bench.set(|settings| settings["runs"] = Value::Null);
    let runs = new_folder(&bench, "my runs");
    let (with, pick) = (kept.app(&bench), picks(&[&runs]));
    let mut h = bench.window(Some(&bench.study.clone()), |app| {
        with(app).with_folder_picker(Box::new(pick))
    });
    run(&mut h);
    until_said(&mut h, "Where are runs kept?");
    click(&mut h, "Cancel");
    settle(&mut h);
    assert!(kept.started().is_empty());
    run(&mut h);
    until_said(&mut h, "Where are runs kept?");
    click(&mut h, "Choose the folder");
    until(&mut h, "the run", |_| kept.started().len() == 1);
    let TargetOptions::Local(options) = &kept.started()[0].options else {
        panic!("a run on this machine");
    };
    assert_eq!(options.runs, runs);
    until(&mut h, "the settings", |_| {
        bench.kept()["runs"] == json!(runs)
    });
    kept.tell(RunEvent::Ended(RunEnd::Done { seconds: 1.0 }));
    run(&mut h);
    until(&mut h, "the next run", |_| kept.started().len() == 2);
}

#[test]
fn a_new_study_is_saved_in_a_folder_before_it_runs() {
    let (bench, kept) = (Bench::new(json!({})), Kept::default());
    let folder = new_folder(&bench, "first study");
    let (with, pick) = (kept.app(&bench), picks(&[&folder]));
    let mut h = bench.window(None, |app| with(app).with_folder_picker(Box::new(pick)));
    click(&mut h, "New study");
    settle(&mut h);
    let of = |part, pointer: &str, value| Edit::Set {
        at: At::new(part, pointer),
        value,
    };
    let study = json_of(&bench.study);
    let scene = json_of(&bench.study.with_file_name("scene.json"));
    let edits = vec![
        of(Part::Study, "/fields", study["fields"].clone()),
        of(Part::Study, "/time", study["time"].clone()),
        Edit::Insert {
            at: At::new(Part::Study, "/perfusion"),
            index: 3,
            value: study["perfusion"].clone(),
        },
        of(Part::Scene, "/mesh", scene["mesh"].clone()),
        of(Part::Scene, "/dimension", json!(3)),
    ];
    h.state_mut().edit_study(Command {
        label: "the channel".into(),
        edits,
        merge: None,
    });
    settle(&mut h);
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    assert!(is_at(&h, &folder.join("study.json")));
    assert_eq!(kept.started()[0].name, "first study");
    assert_eq!(json_of(&folder.join("study.json"))["time"]["end"], 20);
}

// --- the run ------------------------------------------------------------------------------------

#[test]
fn a_run_that_fails_leads_to_its_field() {
    let bench = Bench::new(json!({
        "stderr": "error: field 'P': diffusion must be > 0, got -1",
        "exit": 1,
    }));
    let mut h = bench.channel();
    run(&mut h);
    assert!(matches!(ended(&mut h), RunEnd::Failed { at: Some(_), .. }));
    settle(&mut h);
    assert_says(&h, "channel-001");
    let said = ["Field P", "got -1"];
    let failure = h.query_all_by_role(Role::Button).find(|n| {
        let label = n.accesskit_node().label().unwrap_or_default();
        said.iter().all(|part| label.contains(part))
    });
    failure.expect("the failure leads to its field").click();
    settle(&mut h);
    assert_eq!(h.state().builder().unwrap().selected.pointer, "/fields/1");
    drop(h);
    bench.nothing_is_left();
}

#[test]
fn a_failure_of_another_study_leads_nowhere() {
    let (bench, kept, mut h) = kept();
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    let other = bench.dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let other = study::channel(&other);
    h.state_mut().open_study(other.clone());
    until(&mut h, "the other", |h| is_at(h, &other));
    let at = Some(At::new(Part::Study, "/fields/1/diffusion"));
    let message = "too steep".to_owned();
    kept.tell(RunEvent::Ended(RunEnd::Failed { message, at }));
    until_said(&mut h, "too steep");
    let leads = |h: &Window| {
        h.query_all_by_role(Role::Button).any(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.contains("too steep"))
        })
    };
    assert!(!leads(&h));
}

#[test]
fn a_view_at_the_newest_time_ends_at_the_last_one() {
    let bench = Bench::gated(json!({}));
    let app = bench.app();
    // (the store is not read again between: the last times are found as the run ends)
    let mut h = bench.window(Some(&bench.study.clone()), |start| {
        app(start).with_refresh_every(Duration::from_secs(3600))
    });
    run(&mut h);
    for gate in 0..=2 {
        bench.open(gate);
    }
    until(&mut h, "the store", |h| {
        h.state().store_name() == Some("channel-001")
    });
    settle(&mut h);
    let written = h.state().times_written().unwrap() as usize;
    assert_eq!(h.state().time() + 1, written, "the view is at the newest");
    for gate in 3..=TIMES.len() + 2 {
        bench.open(gate);
    }
    assert!(matches!(ended(&mut h), RunEnd::Done { .. }));
    until_said(&mut h, "4 of 4 times");
    settle(&mut h);
    assert_eq!(h.state().time(), TIMES.len() - 1, "the last time is shown");
    // (and what the simulator writes last is there: the store was opened once more)
    until(&mut h, "the totals", |h| {
        !h.state().totals_shown().is_empty()
    });
    assert_eq!(h.state().time(), TIMES.len() - 1, "and stays shown");
}

/// In a narrow window Stop stands where Run stood, in its size: nothing in the bar moves as a run
/// starts.
#[test]
fn stop_takes_the_room_of_run_in_a_narrow_window() {
    let bench = Bench::gated(json!({}));
    let mut h = bench.channel();
    h.set_size(egui::vec2(700.0, 800.0));
    settle(&mut h);
    let in_bar = |h: &Window, name: &str| {
        let all = h.query_all_by_role_and_label(Role::Button, name);
        let mut all = all.map(|node| node.rect()).filter(|rect| rect.top() < 40.0);
        all.next().unwrap_or_else(|| panic!("no {name} in the bar"))
    };
    let (run_at, save_at) = (in_bar(&h, "Run"), in_bar(&h, "Save"));
    run(&mut h);
    let stops = |h: &Window| h.query_all_by_role_and_label(Role::Button, "Stop").count();
    until(&mut h, "Stop", |h| stops(h) > 0);
    settle(&mut h);
    assert_eq!(in_bar(&h, "Stop"), run_at);
    assert_eq!(in_bar(&h, "Save"), save_at);
    let stop = h.query_all_by_role_and_label(Role::Button, "Stop").next();
    stop.unwrap().click();
    h.step();
    assert_eq!(ended(&mut h), RunEnd::Stopped);
}

#[test]
fn a_run_that_is_stopped_says_where_and_keeps_its_store() {
    let bench = Bench::gated(json!({}));
    let mut h = bench.channel();
    run(&mut h);
    for gate in 0..=2 {
        bench.open(gate);
    }
    until_said(&mut h, "2 of 4 times");
    click(&mut h, "Stop");
    assert_eq!(ended(&mut h), RunEnd::Stopped);
    settle(&mut h);
    assert_says(&h, "Stopped at 5 of 20 s");
    assert_eq!(h.state().store_name(), Some("channel-001"));
    assert_eq!(run_is_on(&h), Ok(()));
    assert!(!button(&h, "Stop"));
    // the next one has a folder of its own, and its store takes the place of the first's
    run(&mut h);
    until(&mut h, "the next store", |h| {
        h.state().store_name() == Some("channel-002")
    });
    palette(&mut h, "Build stop");
    assert_eq!(ended(&mut h), RunEnd::Stopped);
    drop(h);
    assert_eq!(bench.subs(), ["channel-001", "channel-002"]);
    bench.nothing_is_left();
}

/// The channel whose run wrote two of its four times, and then another store shown in the views.
fn beside_another_result() -> (Bench, Window) {
    let bench = Bench::gated(json!({"exit": 3}));
    let mut h = bench.channel();
    run(&mut h);
    for gate in 0..=2 {
        bench.open(gate);
    }
    until_said(&mut h, "2 of 4 times");
    let other = bench.dir.path().join("other.zarr");
    bench.write_store(&other, 1);
    let other = pollster::block_on(voxstrata_studio::Dataset::open_at(
        &other.display().to_string(),
        None,
    ));
    h.state_mut().open_store(other.unwrap(), None);
    until(&mut h, "the other", |h| {
        h.state().store_name() == Some("other.zarr")
    });
    settle(&mut h);
    (bench, h)
}

#[test]
fn a_run_beside_another_result_is_told_as_it_is() {
    // stopped: its own store says where, whichever is shown
    let (bench, mut h) = beside_another_result();
    let last = "as its result was last shown";
    assert_says(&h, "2 of 4 times");
    assert_says(&h, last);
    // (it goes on meanwhile)
    bench.open(3);
    let zarr = bench.sub("channel-001").join("out/result.zarr");
    until(&mut h, "the next time", |_| written(&zarr) == 3);
    click(&mut h, "Stop");
    assert_eq!(ended(&mut h), RunEnd::Stopped);
    until_said(&mut h, "Stopped at 10 of 20 s");
    assert_says(&h, "3 of 4 times");
    assert!(!says(&h, last));
    assert_eq!(h.state().store_name(), Some("other.zarr"));
    drop(h);
    bench.nothing_is_left();
    // failed, once it had written all it had
    let (bench, mut h) = beside_another_result();
    for gate in 3..=6 {
        bench.open(gate);
    }
    assert!(matches!(ended(&mut h), RunEnd::Failed { .. }));
    until_said(&mut h, "4 of 4 times");
    assert_says(&h, "20 of 20 s");
    assert!(!says(&h, last));
    assert_eq!(h.state().store_name(), Some("other.zarr"));
    drop(h);
    bench.nothing_is_left();
}

#[test]
fn a_run_whose_store_cannot_be_read_does_not_say_where_it_stopped() {
    let (bench, mut h) = beside_another_result();
    let zarr = bench.sub("channel-001").join("out/result.zarr");
    std::fs::rename(&zarr, zarr.with_extension("away")).unwrap();
    click(&mut h, "Stop");
    assert_eq!(ended(&mut h), RunEnd::Stopped);
    settle(&mut h);
    wait(&mut h);
    assert_says(&h, "Stopped");
    assert!(!says(&h, "Stopped at") && !says(&h, "before its first time"));
    drop(h);
    bench.nothing_is_left();
}

#[test]
fn a_run_stopped_before_its_first_time_says_so() {
    let (bench, kept, mut h) = kept();
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    let store = bench.sub("channel-001").join("out/result.zarr");
    bench.write_store(&store, 0);
    kept.tell(RunEvent::Store(StoreAt::Path(store)));
    wait(&mut h);
    kept.tell(RunEvent::Ended(RunEnd::Stopped));
    until_said(&mut h, "Stopped before its first time");
    assert_says(&h, "0 of 4 times");
    assert_eq!(h.state().store_name(), None);
}

/// The times written of the store at `path`.
fn written(path: &Path) -> u32 {
    let path = path.display().to_string();
    let store = pollster::block_on(voxstrata_studio::Dataset::open_at(&path, None));
    store.map_or(0, |store| store.info().map_or(0, |info| info.written()))
}

#[test]
fn a_run_that_ends_without_a_result_says_so() {
    let bench = Bench::new(json!({"lines": ["nothing to do"]}));
    let mut h = bench.channel();
    run(&mut h);
    assert!(matches!(ended(&mut h), RunEnd::Done { .. }));
    until_said(&mut h, "without a result");
    assert_eq!(h.state().store_name(), None);
    bench.nothing_is_left();
}

#[test]
fn a_store_that_never_opens_is_told_once_the_run_ended() {
    let (_bench, kept, mut h) = kept();
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    let nowhere = PathBuf::from("/nowhere/channel-001/out/result.zarr");
    kept.tell(RunEvent::Store(StoreAt::Path(nowhere)));
    wait(&mut h);
    assert!(!says(&h, "could not be"));
    kept.tell(RunEvent::Ended(RunEnd::Done { seconds: 1.0 }));
    until_said(&mut h, "The result could not be opened");
}

#[test]
fn an_edit_during_a_run_is_not_of_the_run() {
    let (_bench, kept, mut h) = kept();
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    settle(&mut h);
    let word = "The result is of the study as it was at Run.";
    assert!(!says(&h, word));
    set_run(&mut h, "/time/dt", json!(0.5));
    assert_says(&h, word);
    assert_eq!(kept.started()[0].study["time"]["dt"], 0.25);
    click(&mut h, "Undo");
    settle(&mut h);
}

#[test]
fn the_log_follows_its_end_until_it_is_scrolled_and_lays_out_what_is_in_sight() {
    let (_bench, kept, mut h) = kept();
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    for i in 0..5000 {
        kept.tell(RunEvent::Log(format!("line {i} of the log")));
    }
    until_said(&mut h, "line 4999 of");
    settle(&mut h);
    let laid = |h: &Window| words(h).iter().filter(|w| w.contains("of the log")).count();
    assert!(laid(&h) < 60, "{} lines are laid out", laid(&h));
    kept.tell(RunEvent::Log("line 5000 of the log".into()));
    until_said(&mut h, "line 5000 of");
    // scrolled up: it stays where it is as more comes
    let at = h.get_by_label("Log of the run").rect().center();
    let wheel = |h: &mut Window, y: f32| {
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        settle(h);
    };
    wheel(&mut h, 2000.0);
    assert!(!says(&h, "line 5000 of"));
    let shown = |h: &Window| -> Vec<String> {
        let words = words(h).into_iter();
        words.filter(|w| w.contains("of the log")).collect()
    };
    let before = shown(&h);
    kept.tell(RunEvent::Log("line 5001 of the log".into()));
    wait(&mut h);
    assert_eq!(shown(&h), before);
    wheel(&mut h, -4000.0);
    assert_says(&h, "line 5001 of");
    kept.tell(RunEvent::Log("line 5002 of the log".into()));
    until_said(&mut h, "line 5002 of");
}

#[test]
fn four_lines_of_the_log_stand_whole_under_a_failure() {
    let (bench, kept, mut h) = kept();
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    kept.tell(RunEvent::Folder(bench.sub("channel-001")));
    for i in 1..=4 {
        kept.tell(RunEvent::Log(format!("line {i} of the log")));
    }
    let message = "diffusion must be > 0, got -1".to_owned();
    let at = Some(At::new(Part::Study, "/fields/1/diffusion"));
    kept.tell(RunEvent::Ended(RunEnd::Failed { message, at }));
    until_said(&mut h, "got -1");
    settle(&mut h);
    let log = h.get_by_label("Log of the run").rect();
    for i in 1..=4 {
        let line = h.get_by_label(&format!("line {i} of the log")).rect();
        assert!(
            log.top() <= line.top() && line.bottom() <= log.bottom(),
            "line {i} at {line:?} is cut by the log at {log:?}"
        );
    }
}

// --- the options --------------------------------------------------------------------------------

#[test]
fn only_options_the_study_takes_are_offered() {
    let (bench, _kept, h) = kept();
    // the channel is tissue without vessels, for the voxel engine: it runs on the CPU
    let offered = |h: &Window, name| h.query_by_role_and_label(Role::ComboBox, name).is_some();
    assert!(!offered(&h, "Engine"));
    let node = h.get_by_role_and_label(Role::ComboBox, "Device");
    assert_eq!(node.value().as_deref(), Some("Automatic"));
    drop((h, bench));

    // nothing is offered on the word of a study that does not read as one
    let bench = Bench::new(json!({}));
    let mut h = bench.channel();
    let edit = Edit::Remove {
        at: At::new(Part::Study, "/time/dt"),
    };
    h.state_mut().edit_study(Command {
        label: "no step".into(),
        edits: vec![edit],
        merge: None,
    });
    settle(&mut h);
    assert!(run_is_on(&h).is_err() && !offered(&h, "Engine"));
    drop((h, bench));

    let bench = Bench::new(json!({}));
    lobules(&bench, false);
    let kept = Kept::default();
    let mut h = bench.window(Some(&bench.study.clone()), kept.app(&bench));
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    // finite elements: no device
    assert!(!offered(&h, "Device"));
    assert!(h.query_by_label("Voxel edge").is_none());
    let engine = h.get_by_role_and_label(Role::ComboBox, "Engine");
    assert_eq!(engine.value().as_deref(), Some("Finite elements"));
    engine.click();
    settle(&mut h);
    h.get_by_label("Voxels").click();
    settle(&mut h);
    assert!(offered(&h, "Device"));
    // (it has no edge yet, and says so where it is chosen)
    assert!(run_is_on(&h).is_err_and(|why| why.contains("Give the edge")));
    let mut results = SnapshotResults::new();
    snapshot(&mut h, &mut results, "builder_run_options");
    compare(results);
    type_into(&mut h, "Voxel edge", "20");
    settle(&mut h);
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    let TargetOptions::Local(options) = &kept.started()[0].options else {
        panic!("a run on this machine");
    };
    assert_eq!(options.voxel_um, Some(20.0));
    assert_eq!(
        options.engine,
        Some(voxstrata_doc::builder::check::Engine::Voxel)
    );
}

// --- closing ------------------------------------------------------------------------------------

#[test]
fn closing_asks_and_stops_the_run() {
    let bench = Bench::new(json!({"lines": ["up"], "step_ms": LIVES}));
    let mut h = bench.channel();
    assert!(close(&mut h).is_empty(), "nothing holds it");
    run(&mut h);
    until_said(&mut h, "up");
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    settle(&mut h);
    assert_says(&h, "Stop the run and close?");
    // no: it runs on
    click(&mut h, "Cancel");
    settle(&mut h);
    assert!(!says(&h, "Stop the run and close?"));
    assert_eq!(
        h.state().study_run().unwrap().state,
        Phase::Going(RunState::Running)
    );
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    settle(&mut h);
    click(&mut h, "Stop and close");
    until_closed(&mut h);
    assert!(matches!(
        h.state().study_run().unwrap().state,
        Phase::Ended(RunEnd::Stopped)
    ));
    assert!(close(&mut h).is_empty(), "it is held again");
    bench.nothing_is_left();
}

#[test]
fn the_window_draws_while_a_run_is_stopping() {
    // it does not obey: it is killed two seconds later
    let bench = Bench::new(json!({
        "lines": ["up"], "step_ms": LIVES, "ignore_sigterm": true,
    }));
    let after = Duration::from_secs(2);
    let mut h = bench.window(Some(&bench.study.clone()), bench.app_killing(after));
    run(&mut h);
    until_said(&mut h, "up");
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    settle(&mut h);
    let stopped = Instant::now();
    click(&mut h, "Stop and close");
    // (a dialog is measured in its first pass and drawn from the next on)
    step(&mut h);
    let (mut frames, mut slowest) = (0, Duration::ZERO);
    loop {
        let began = Instant::now();
        // it is asked again and again, which does not skip the wait
        let done = if frames % 10 == 5 {
            let done = close(&mut h);
            let ended = done.contains(&ViewportCommand::Close);
            assert!(ended || done == [ViewportCommand::CancelClose], "{done:?}");
            done
        } else {
            step(&mut h)
        };
        slowest = slowest.max(began.elapsed());
        if done.contains(&ViewportCommand::Close) {
            break;
        }
        assert_says(&h, "Stopping the run");
        frames += 1;
        assert!(stopped.elapsed() < Duration::from_secs(20), "it stays open");
        std::thread::sleep(Duration::from_millis(10));
    }
    // (Windows has no way to ask that a program could refuse: it is ended at once there)
    if cfg!(unix) {
        assert!(stopped.elapsed() >= after, "it did not wait for the kill");
        // (how many is the machine's speed; that none held the window is said below)
        assert!(frames >= 2, "{frames} frames");
    }
    assert!(slowest < Duration::from_secs(1), "a frame took {slowest:?}");
    bench.nothing_is_left();
}

#[test]
fn what_is_not_saved_is_asked_about_as_well_and_not_lost_by_a_cancel() {
    let (_bench, kept, mut h) = kept();
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    set_run(&mut h, "/time/dt", json!(0.5));
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    settle(&mut h);
    assert_says(&h, "Save the changes to channel?");
    click(&mut h, "Discard");
    settle(&mut h);
    assert_says(&h, "Stop the run and close?");
    click(&mut h, "Cancel");
    settle(&mut h);
    // what was given up for that close is not given up for the next
    kept.tell(RunEvent::Ended(RunEnd::Done { seconds: 1.0 }));
    settle(&mut h);
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    settle(&mut h);
    assert_says(&h, "Save the changes to channel?");
    click(&mut h, "Discard");
    until_closed(&mut h);
    assert_eq!(kept.0.borrow().stops, 0);
}

#[test]
fn a_run_that_was_asked_for_does_not_start_in_a_window_that_closes() {
    let (bench, kept) = (Bench::new(json!({})), Kept::default());
    let disk = Arc::new(Slow::default());
    let (with, given) = (kept.app(&bench), disk.clone());
    let mut h = bench.window(Some(&bench.study.clone()), move |app| {
        with(app).with_files(given)
    });
    set_run(&mut h, "/time/dt", json!(0.5));
    let go = disk.hold();
    run(&mut h);
    wait(&mut h);
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    go.send(()).unwrap();
    wait(&mut h);
    assert!(kept.started().is_empty());
}

/// The window with the archive of the channel on its way into a folder, on a disk that is held.
fn being_taken_in(bench: &Bench, disk: &Arc<Slow>) -> (Window, PathBuf, Go) {
    let folder = new_folder(bench, "taken");
    let zip = bench.dir.path().join("channel.zip");
    std::fs::write(&zip, archive_of(&bench.study, None)).unwrap();
    let (with, given) = (bench.app(), disk.clone());
    let (zips, folders) = (picks(&[&zip, &zip]), picks(&[&folder, &folder]));
    let mut h = bench.window(None, |app| {
        with(app)
            .with_files(given)
            .with_archive_picker(Box::new(zips))
            .with_folder_picker(Box::new(folders))
    });
    let go = disk.hold();
    click(&mut h, "Take in an archive");
    until(&mut h, "the disk", |_| disk.held.lock().unwrap().is_none());
    (h, folder, go)
}

#[test]
fn closing_waits_until_an_archive_is_taken_in() {
    let (bench, disk) = (Bench::new(json!({})), Arc::new(Slow::default()));
    let (mut h, folder, go) = being_taken_in(&bench, &disk);
    // however often it is asked
    for _ in 0..3 {
        assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
        wait(&mut h);
        assert_says(&h, "Taking in the archive");
    }
    go.send(()).unwrap();
    until_closed(&mut h);
    assert!(folder.join("study.json").exists());
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4);
    assert!(close(&mut h).is_empty(), "it is held again");
    drop(h);
    // one that cannot be taken in is not lost with the window: it stays, and says why
    let disk = Arc::new(Slow::default());
    disk.fails.store(true, std::sync::atomic::Ordering::SeqCst);
    let bench = Bench::new(json!({}));
    let (mut h, _, go) = being_taken_in(&bench, &disk);
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    go.send(()).unwrap();
    until_said(&mut h, "the disk is full");
    assert!(!says(&h, "Taking in the archive"));
    assert!(step(&mut h).is_empty());
    assert!(close(&mut h).is_empty(), "nothing holds it");
}

/// What was taken in while the window waited to close is not lost where the window stays after
/// all: the study is opened as it would have been.
#[test]
fn an_archive_taken_in_while_the_window_closes_is_opened_where_it_stays() {
    let (bench, disk) = (Bench::new(json!({})), Arc::new(Slow::default()));
    let folder = new_folder(&bench, "taken");
    let zip = bench.dir.path().join("channel.zip");
    std::fs::write(&zip, archive_of(&bench.study, None)).unwrap();
    let (with, given) = (bench.app(), disk.clone());
    let (zips, folders) = (picks(&[&zip]), picks(&[&folder]));
    let mut h = bench.window(Some(&bench.study.clone()), |app| {
        with(app)
            .with_files(given)
            .with_archive_picker(Box::new(zips))
            .with_folder_picker(Box::new(folders))
    });
    let go = disk.hold();
    palette(&mut h, "Take in a study archive");
    until(&mut h, "the disk", |_| disk.held.lock().unwrap().is_none());
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    wait(&mut h);
    assert_says(&h, "Taking in the archive");
    // the study open is edited while the window waits (as by undoing with the keyboard)
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    h.step();
    go.send(()).unwrap();
    until_said(&mut h, "Save the changes");
    settle_drawn(&mut h);
    click(&mut h, "Cancel");
    // the window stays, and the study that was taken in comes as it would have
    until_said(&mut h, "Save the changes");
    settle_drawn(&mut h);
    click(&mut h, "Discard");
    let taken = folder.join("study.json");
    until(&mut h, "the study that was taken in", |h| {
        let builder = h.state().builder();
        builder.is_some_and(|b| b.place == Place::Disk(taken.clone()))
    });
    assert!(step(&mut h).is_empty(), "the window stays");
}

#[test]
fn a_disk_that_does_not_answer_does_not_keep_the_window_open() {
    let (bench, disk) = (Bench::new(json!({})), Arc::new(Slow::default()));
    let (mut h, _, _go) = being_taken_in(&bench, &disk);
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    settle_drawn(&mut h);
    click(&mut h, "Close now");
    until_closed(&mut h);
}

#[test]
fn closing_waits_for_a_save_that_is_being_written() {
    let (bench, disk) = (Bench::new(json!({})), Arc::new(Slow::default()));
    let (with, given) = (bench.app(), disk.clone());
    let mut h = bench.window(Some(&bench.study.clone()), move |app| {
        with(app).with_files(given)
    });
    set_run(&mut h, "/time/dt", json!(0.5));
    let go = disk.hold();
    save_keys(&mut h);
    for _ in 0..3 {
        assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
        wait(&mut h);
        assert_says(&h, "Saving channel");
        assert!(!says(&h, "Save the changes"), "it is being saved");
    }
    go.send(()).unwrap();
    until_closed(&mut h);
    assert_eq!(json_of(&bench.study)["time"]["dt"], 0.5);
    drop(h);

    // one that fails leaves the window open, with what is not saved
    let given = disk.clone();
    let with = bench.app();
    let mut h = bench.window(Some(&bench.study.clone()), move |app| {
        with(app).with_files(given)
    });
    set_run(&mut h, "/time/dt", json!(0.125));
    disk.fails.store(true, std::sync::atomic::Ordering::SeqCst);
    let go = disk.hold();
    save_keys(&mut h);
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    go.send(()).unwrap();
    until_said(&mut h, "the disk is full");
    assert!(step(&mut h).is_empty());
    assert!(unsaved(&h));
}

// --- the real simulator -------------------------------------------------------------------------

/// Runs only where `VOXSTRATA_BIN` names a simulator.
#[test]
fn the_channel_study_runs_on_the_real_simulator() {
    let Some(simulator) = std::env::var_os("VOXSTRATA_BIN").map(PathBuf::from) else {
        println!("skipped: VOXSTRATA_BIN names no simulator");
        return;
    };
    let bench = Bench::new(json!({}));
    let real =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../voxstrata-compute/tests/channel/cell.xml");
    std::fs::copy(real, bench.study.with_file_name("cell.xml")).unwrap();
    let study = include_str!("../../voxstrata-doc/tests/studies/channel/study.json");
    std::fs::write(&bench.study, study).unwrap();
    bench.set(|settings| settings["simulator"] = json!(simulator));
    let folder = bench.settings();
    let mut h = bench.window(Some(&bench.study.clone()), move |app| {
        app.with_settings(folder)
            .with_refresh_every(Duration::from_millis(50))
    });
    select(&mut h, "S");
    type_into(&mut h, INLET, "2");
    run(&mut h);
    let end = ended(&mut h);
    let log = h.state().study_run().unwrap().log.iter().cloned();
    assert!(
        matches!(end, RunEnd::Done { .. }),
        "{end:?}\n{}",
        log.collect::<Vec<_>>().join("\n")
    );
    until_said(&mut h, "4 of 4 times");
    settle(&mut h);
    let store = bench.sub("channel-001").join("out/result.zarr");
    let store = voxstrata_io::zarr3::FsStore::new(&store);
    let inlet = pollster::block_on(async {
        let store = voxstrata_io::result5::ResultStore::open(Arc::new(store))
            .await
            .unwrap();
        let field = store.field("S").await.unwrap();
        field.extent_at(3).expect("the values of S")
    });
    // (the inlet is held at 2 mM: nothing in the channel is above, and its first voxel is near)
    assert!(inlet[1] <= 2.0 + 1e-4 && inlet[1] > 1.2, "{inlet:?}");
}

// --- pictures -----------------------------------------------------------------------------------

#[test]
fn a_run_in_pictures() {
    let mut results = SnapshotResults::new();
    for theme in ["dark", "light"] {
        // (told by the test: the time a run takes is in the picture)
        let (bench, kept, mut h) = kept();
        if theme == "light" {
            h.state_mut().set_light();
        }
        settle(&mut h);
        let folder = bench.sub("channel-001");
        let store = folder.join("out/result.zarr");
        let mut picture = |h: &mut Window, name: &str| {
            snapshot(h, &mut results, &format!("builder_run{name}_{theme}"));
        };
        picture(&mut h, "_ready");
        run(&mut h);
        until(&mut h, "the run", |_| kept.started().len() == 1);
        kept.tell(RunEvent::Folder(folder));
        for line in [
            "voxel run: 8 voxels of 100 um",
            "2 fields, 1 cell model",
            "device: cpu",
            "t = 5 s",
        ] {
            kept.tell(RunEvent::Log(line.into()));
        }
        bench.write_store(&store, 2);
        kept.tell(RunEvent::Store(StoreAt::Path(store.clone())));
        until_said(&mut h, "2 of 4 times");
        picture(&mut h, "ning");
        kept.tell(RunEvent::Ended(RunEnd::Stopped));
        until_said(&mut h, "Stopped at 5 of 20 s");
        picture(&mut h, "_stopped");
        let message = "diffusion must be > 0, got -1".to_owned();
        let at = Some(At::new(Part::Study, "/fields/1/diffusion"));
        kept.tell(RunEvent::Ended(RunEnd::Failed { message, at }));
        until_said(&mut h, "got -1");
        picture(&mut h, "_failed");
        bench.write_store(&store, 4);
        kept.tell(RunEvent::Log("t = 20 s".into()));
        kept.tell(RunEvent::Ended(RunEnd::Done { seconds: 75.0 }));
        until_said(&mut h, "4 of 4 times");
        picture(&mut h, "_done");
        run(&mut h);
        until(&mut h, "the run", |_| kept.started().len() == 2);
        close(&mut h);
        settle(&mut h);
        picture(&mut h, "_close");
        click(&mut h, "Stop and close");
        for _ in 0..4 {
            h.step();
        }
        assert_says(&h, "Stopping the run");
    }
    compare(results);
}

#[test]
fn keys_of_a_question_do_not_reach_the_study() {
    let (_bench, kept, mut h) = kept();
    run(&mut h);
    until(&mut h, "the run", |_| kept.started().len() == 1);
    assert_eq!(close(&mut h), [ViewportCommand::CancelClose]);
    settle(&mut h);
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(!says(&h, "Stop the run and close?"));
    assert_eq!(kept.0.borrow().stops, 0);
}

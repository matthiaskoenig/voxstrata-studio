//! Runs on this machine: the folder of a run, the simulator in it, what is told, and each way it
//! ends. The simulator is a fake but in one test, and each test checks that nothing of what it
//! started is left.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use supervised::*;
use tempfile::TempDir;
use voxstrata_compute::process::KEPT_LINES;
use voxstrata_compute::run::local::{LocalEnv, LocalRunner, compiler_needed, refusal};
use voxstrata_compute::run::{
    Device, LocalOptions, RunEnd, RunEvent, RunRequest, RunState, Runner, StoreAt, TargetOptions,
};
use voxstrata_devhost::fakes;
use voxstrata_doc::builder::check::{Checker, Engine, Layer, Level, Message};
use voxstrata_doc::builder::facts::Facts;
use voxstrata_doc::builder::{Source, StudyDoc};
use voxstrata_doc::command::{At, Command, Edit, Part};

const STUDY: &str = include_str!("../../voxstrata-doc/tests/studies/channel/study.json");
const SCENE: &str = include_str!("../../voxstrata-doc/tests/studies/channel/scene.json");
const CELL: &str = include_str!("channel/cell.xml");
const LOBULES: &str =
    include_str!("../../voxstrata-doc/tests/studies/contracts/scene-lobules.json");
const PERFUSED: &str =
    include_str!("../../voxstrata-doc/tests/studies/contracts/study-perfusion.json");

/// How long a fake lives when nothing ends it: longer than a test waits.
const LIVES_MS: u64 = 90_000;

/// How long nothing is to happen before a test believes that it does not.
const QUIET: Duration = Duration::from_millis(400);

fn parsed(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn read(path: &Path) -> Value {
    parsed(&std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

/// A folder with a fake simulator, the folder of its runs and a runner.
struct Bench {
    dir: TempDir,
    simulator: PathBuf,
    runner: LocalRunner,
    woken: Receiver<()>,
    events: Vec<RunEvent>,
}

impl Bench {
    /// One whose simulator follows `script`. Each lookup finds a compiler.
    fn new(script: Value) -> Bench {
        Bench::with(script, |_| Some(std::env::current_exe().unwrap().into()))
    }

    /// One whose runner sees `env` as its environment.
    fn with(
        mut script: Value,
        env: impl Fn(&str) -> Option<OsString> + Send + Sync + 'static,
    ) -> Bench {
        let dir = tempfile::tempdir().unwrap();
        let frame = dir.path().join("frames/0");
        std::fs::create_dir_all(&frame).unwrap();
        std::fs::write(frame.join("zarr.json"), r#"{"zarr_format": 3}"#).unwrap();
        script["pids"] = "pids.txt".into();
        script["record"] = "asked.txt".into();
        let simulator = fakes::simulator(&script, dir.path());
        let (wake, woken) = channel();
        // (longer than a test waits: a fake that ends obeyed)
        let runner = LocalRunner::new(Arc::new(move || {
            let _ = wake.send(());
        }))
        .with_env(Arc::new(env) as LocalEnv)
        .with_kill_after(Duration::from_secs(100));
        Bench {
            dir,
            simulator,
            runner,
            woken,
            events: Vec::new(),
        }
    }

    fn runs(&self) -> PathBuf {
        self.dir.path().join("runs")
    }

    fn options(&self) -> LocalOptions {
        LocalOptions {
            simulator: self.simulator.clone(),
            runs: self.runs(),
            engine: None,
            voxel_um: None,
            threads: None,
            device: Device::Auto,
        }
    }

    fn request(&self) -> RunRequest {
        RunRequest {
            name: "channel".into(),
            study: parsed(STUDY),
            scene: parsed(SCENE),
            files: Vec::new(),
            options: TargetOptions::Local(self.options()),
        }
    }

    fn start(&mut self) {
        let request = self.request();
        self.runner.start(request);
    }

    /// Wait until what it told fulfils `done`, looking again at each wake.
    fn until(&mut self, what: &str, done: impl Fn(&[RunEvent]) -> bool) {
        let end = Instant::now() + BOUND;
        loop {
            self.events.extend(self.runner.take());
            if done(&self.events) {
                return;
            }
            let left = end.saturating_duration_since(Instant::now());
            if self.woken.recv_timeout(left).is_err() {
                let last = &self.events[self.events.len().saturating_sub(5)..];
                panic!("{what} did not come; the last it told: {last:?}");
            }
        }
    }

    /// Wait for the end: it is told once and last, and nothing is left of the simulator.
    fn end(&mut self) -> RunEnd {
        self.until("the end", |events| {
            matches!(events.last(), Some(RunEvent::Ended(_)))
        });
        self.nothing_is_left();
        self.events.extend(self.runner.take());
        let ends = self.events.iter();
        let ends = ends.filter(|e| matches!(e, RunEvent::Ended(_))).count();
        assert_eq!(ends, 1, "{:?}", self.events);
        match self.events.last() {
            Some(RunEvent::Ended(end)) => end.clone(),
            other => panic!("{other:?} came after the end"),
        }
    }

    /// The message and the place of its failure, waited for.
    fn failure(&mut self) -> (String, Option<At>) {
        match self.end() {
            RunEnd::Failed { message, at } => (message, at),
            other => panic!("{other:?}"),
        }
    }

    /// The simulators started so far.
    fn pids(&self) -> Vec<i32> {
        let pids = std::fs::read_to_string(self.dir.path().join("pids.txt"));
        let pids = pids.unwrap_or_default();
        pids.lines().map(|pid| pid.parse().unwrap()).collect()
    }

    fn nothing_is_left(&self) {
        #[cfg(unix)]
        self.pids().into_iter().for_each(nothing_is_left_of);
    }

    /// The arguments of each start.
    fn asked(&self) -> Vec<Vec<String>> {
        let asked = std::fs::read_to_string(self.dir.path().join("asked.txt"));
        let asked = asked.unwrap_or_default();
        let list = |line: &str| serde_json::from_str(line).unwrap();
        asked.lines().map(list).collect()
    }

    fn logs(&self) -> Vec<&str> {
        let log = |e: &'_ RunEvent| matches!(e, RunEvent::Log(_));
        let logs = self.events.iter().filter(|e| log(e));
        logs.map(|e| match e {
            RunEvent::Log(line) => line.as_str(),
            _ => unreachable!(),
        })
        .collect()
    }

    fn states(&self) -> Vec<RunState> {
        let states = self.events.iter().filter_map(|e| match e {
            RunEvent::State(state) => Some(*state),
            _ => None,
        });
        states.collect()
    }

    fn stores(&self) -> Vec<&StoreAt> {
        let stores = self.events.iter().filter_map(|e| match e {
            RunEvent::Store(at) => Some(at),
            _ => None,
        });
        stores.collect()
    }

    fn sub(&self, name: &str) -> PathBuf {
        self.runs().join(name)
    }

    /// The names of the folders of its runs.
    fn subs(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.runs()) else {
            return Vec::new();
        };
        let mut names: Vec<_> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Bench {
    /// A test that failed leaves no simulator either.
    fn drop(&mut self) {
        self.runner.stop();
    }
}

fn running(events: &[RunEvent]) -> bool {
    events.contains(&RunEvent::State(RunState::Running))
}

fn has_log(events: &[RunEvent], line: &str) -> bool {
    events.contains(&RunEvent::Log(line.into()))
}

#[test]
fn a_run_gets_its_own_folder_and_a_copy_of_the_study() {
    let mut bench = Bench::new(json!({"lines": ["one", "two"], "frames": "frames", "stderr": "x"}));
    bench.start();
    let end = bench.end();
    assert!(matches!(end, RunEnd::Done { seconds } if seconds > 0.0 && seconds < 60.0));
    let sub = bench.sub("channel-001");
    assert_eq!(bench.subs(), ["channel-001"]);
    assert_eq!(read(&sub.join("study.json")), parsed(STUDY));
    assert_eq!(read(&sub.join("scene.json")), parsed(SCENE));
    // the keys keep their order
    let study = std::fs::read_to_string(sub.join("study.json")).unwrap();
    assert!(study.find("\"viscosity\"") < study.find("\"k_across\""));
    let path = |name: &str| sub.join(name).to_str().unwrap().to_owned();
    assert_eq!(
        bench.asked(),
        [["run", &path("study.json"), "--out", &path("out")]]
    );
    let log = std::fs::read_to_string(sub.join("run.log")).unwrap();
    assert!(log.contains("one\ntwo\n") && log.contains("x\n"), "{log}");
    assert_eq!(bench.states(), [RunState::Starting, RunState::Running]);
    assert_eq!(bench.events[0], RunEvent::State(RunState::Starting));
    // the first line says where the run is
    assert!(bench.logs()[0].contains(sub.to_str().unwrap()));
    assert!(
        ["one", "two", "x"]
            .iter()
            .all(|line| has_log(&bench.events, line))
    );
    assert_eq!(
        bench.stores(),
        [&StoreAt::Path(sub.join("out/result.zarr"))]
    );
}

#[test]
fn the_options_are_those_of_the_simulator() {
    let mut bench = Bench::new(json!({}));
    let options = LocalOptions {
        engine: Some(Engine::Voxel),
        voxel_um: Some(12.5),
        threads: Some(3),
        device: Device::Cpu,
        ..bench.options()
    };
    let mut request = bench.request();
    request.options = TargetOptions::Local(options.clone());
    bench.runner.start(request);
    bench.end();
    assert_eq!(
        bench.asked()[0][4..],
        [
            "--engine",
            "voxel",
            "--voxel-um",
            "12.5",
            "--threads",
            "3",
            "--device",
            "cpu"
        ]
    );
    bench.events.clear();
    let mut request = bench.request();
    request.options = TargetOptions::Local(LocalOptions {
        engine: Some(Engine::Fem),
        voxel_um: None,
        threads: None,
        device: Device::Cuda,
        ..options
    });
    bench.runner.start(request);
    bench.end();
    assert_eq!(
        bench.asked()[1][4..],
        ["--engine", "fem", "--device", "cuda"]
    );
}

#[test]
fn an_edit_of_the_study_and_its_scene_after_the_start_changes_nothing_of_the_run() {
    let mut bench = Bench::new(json!({"lines": ["up"], "step_ms": LIVES_MS}));
    // the user's own files, with the side file named beside them
    let own = bench.dir.path().join("own");
    std::fs::create_dir(&own).unwrap();
    for (name, text) in [
        ("study.json", STUDY),
        ("scene.json", SCENE),
        ("cell.xml", CELL),
    ] {
        std::fs::write(own.join(name), text).unwrap();
    }
    let source = |name: &str, text: &str| Source {
        name: name.into(),
        bytes: text.into(),
    };
    let mut doc = StudyDoc::read(source("study.json", STUDY), source("scene.json", SCENE)).unwrap();
    let (study, scene) = doc.absolute(&own, &own).unwrap();
    let request = RunRequest {
        study: study.clone(),
        scene: scene.clone(),
        ..bench.request()
    };
    bench.runner.start(request);
    let edits = [
        (Part::Study, "/time/end", json!(5)),
        (Part::Scene, "/mesh/voxel_um", json!(50)),
    ]
    .map(|(part, pointer, value)| Edit::Set {
        at: At::new(part, pointer),
        value,
    });
    let command = Command {
        label: "Shorter".into(),
        edits: edits.into(),
        merge: None,
    };
    doc.apply(command, Instant::now()).unwrap();
    for (part, name) in [(Part::Study, "study.json"), (Part::Scene, "scene.json")] {
        std::fs::write(own.join(name), doc.bytes(part)).unwrap();
    }
    bench.until("the simulator", |events| has_log(events, "up"));
    let sub = bench.sub("channel-001");
    let copy = read(&sub.join("study.json"));
    assert_eq!(copy, study);
    assert_eq!(read(&sub.join("scene.json")), scene);
    // the run reads the copied scene, and the cell model where it is
    assert_eq!(copy["scene"], "scene.json");
    assert_eq!(
        copy["cells"]["model"],
        own.join("cell.xml").to_str().unwrap()
    );
    assert_eq!(copy["time"]["end"], 20);
    bench.runner.stop();
    assert_eq!(bench.end(), RunEnd::Stopped);
}

/// An environment that is held at its first lookup, which is made before the folder of a run,
/// until something is sent; and a message once it is held.
fn held() -> (
    impl Fn(&str) -> Option<OsString> + Send + Sync,
    std::sync::mpsc::Sender<()>,
    Receiver<()>,
) {
    let (go, gone) = channel::<()>();
    let (at, held) = channel();
    let gate = Mutex::new((gone, at));
    let env = move |_: &str| {
        let gate = gate.lock().unwrap();
        let _ = gate.1.send(());
        // (an error: the test let it go for good)
        let _ = gate.0.recv_timeout(BOUND);
        Some(std::env::current_exe().unwrap().into())
    };
    (env, go, held)
}

#[test]
fn start_returns_before_the_process_is_there() {
    let (env, go, held) = held();
    let mut bench = Bench::with(json!({"lines": ["up"]}), env);
    bench.start();
    held.recv_timeout(BOUND).unwrap();
    // it returned, and nothing was made so far
    assert_eq!(bench.runner.take(), [RunEvent::State(RunState::Starting)]);
    assert_eq!((bench.pids().len(), bench.subs().len()), (0, 0));
    drop(go);
    assert!(matches!(bench.end(), RunEnd::Done { .. }));
    assert_eq!(bench.pids().len(), 1);
}

#[test]
fn a_stop_before_the_process_is_there_starts_none() {
    let (env, go, held) = held();
    let mut bench = Bench::with(json!({"lines": ["up"]}), env);
    bench.start();
    held.recv_timeout(BOUND).unwrap();
    bench.runner.stop();
    bench.runner.stop();
    drop(go);
    assert_eq!(bench.end(), RunEnd::Stopped);
    assert_eq!(
        bench.events,
        [
            RunEvent::State(RunState::Starting),
            RunEvent::State(RunState::Stopping),
            RunEvent::Ended(RunEnd::Stopped)
        ]
    );
    assert_eq!((bench.pids().len(), bench.subs().len()), (0, 0));
}

#[test]
fn a_stop_at_any_moment_ends_once_and_leaves_nothing() {
    // (from the call of start until well into the simulator's life)
    let mut bench = Bench::new(json!({"lines": ["up"], "step_ms": LIVES_MS}));
    for i in 0..60_u64 {
        bench.start();
        std::thread::sleep(Duration::from_micros(i * i * 8));
        bench.runner.stop();
        assert_eq!(bench.end(), RunEnd::Stopped, "after {i}");
        bench.runner.stop();
        assert_eq!(bench.runner.take(), []);
        bench.events.clear();
    }
}

#[test]
fn two_runs_of_one_study_do_not_share_a_folder() {
    let mut bench = Bench::new(json!({"lines": ["up"]}));
    for _ in 0..2 {
        bench.start();
        assert!(matches!(bench.end(), RunEnd::Done { .. }));
        bench.events.clear();
    }
    assert_eq!(bench.subs(), ["channel-001", "channel-002"]);
    // a free number is taken, and what is there stays, also a file
    std::fs::remove_dir_all(bench.sub("channel-001")).unwrap();
    std::fs::write(bench.sub("channel-001"), "mine").unwrap();
    bench.start();
    bench.end();
    assert_eq!(bench.subs(), ["channel-001", "channel-002", "channel-003"]);
    // several windows at once
    let mut windows: Vec<Bench> = (0..8)
        .map(|_| Bench::new(json!({"lines": ["up"]})))
        .collect();
    let runs = bench.sub("shared");
    for window in &mut windows {
        let options = LocalOptions {
            runs: runs.clone(),
            ..window.options()
        };
        let request = RunRequest {
            options: TargetOptions::Local(options),
            ..window.request()
        };
        window.runner.start(request);
    }
    let mut outs: Vec<String> = Vec::new();
    for window in &mut windows {
        assert!(matches!(window.end(), RunEnd::Done { .. }));
        outs.push(window.asked()[0][3].clone());
    }
    outs.sort();
    let expected: Vec<_> = (1..=8)
        .map(|n| {
            runs.join(format!("channel-{n:03}/out"))
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(outs, expected);
}

#[test]
fn past_999_the_number_gets_longer() {
    let mut bench = Bench::new(json!({}));
    for n in 1..=999 {
        std::fs::create_dir_all(bench.sub(&format!("channel-{n:03}"))).unwrap();
    }
    bench.start();
    bench.end();
    assert!(bench.sub("channel-1000/study.json").is_file());
}

#[test]
fn a_name_gives_a_folder_in_the_folder_of_runs() {
    let mut bench = Bench::new(json!({}));
    let long = "\u{e4}".repeat(400);
    let cases = [
        ("", "run".to_owned()),
        ("..", "run".to_owned()),
        ("/", "run".to_owned()),
        ("../../up", "up".to_owned()),
        ("/etc/passwd", "etc-passwd".to_owned()),
        ("a\\b:c\0d\ne", "a-b-c-d-e".to_owned()),
        ("4 nM_v1.2", "4-nM_v1.2".to_owned()),
        ("L\u{e4}ppchen", "L\u{e4}ppchen".to_owned()),
        ("-x.", "x".to_owned()),
        (&long, "\u{e4}".repeat(50)),
    ];
    for (name, folder) in cases {
        let runs = tempfile::tempdir_in(bench.dir.path()).unwrap();
        let options = LocalOptions {
            runs: runs.path().to_owned(),
            ..bench.options()
        };
        let request = RunRequest {
            name: name.into(),
            options: TargetOptions::Local(options),
            ..bench.request()
        };
        bench.runner.start(request);
        assert!(matches!(bench.end(), RunEnd::Done { .. }), "{name:?}");
        bench.events.clear();
        let made: Vec<_> = std::fs::read_dir(runs.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(made, [format!("{folder}-001")], "{name:?}");
    }
}

#[test]
fn the_store_is_told_when_its_root_is_there() {
    let mut bench = Bench::new(json!({
        "lines": ["up"], "frames": "frames", "half_until": "whole", "step_ms": 1,
    }));
    bench.start();
    let store = bench.sub("channel-001").join("out/result.zarr");
    appears(&store.join("zarr.json"));
    // half of it is there: nothing is told
    std::thread::sleep(QUIET);
    bench.events.extend(bench.runner.take());
    assert_eq!(bench.stores().len(), 0);
    assert!(running(&bench.events));
    std::fs::write(bench.dir.path().join("whole"), "").unwrap();
    // it is told once, and before the end also where the run is short
    assert!(matches!(bench.end(), RunEnd::Done { .. }));
    assert_eq!(bench.stores(), [&StoreAt::Path(store)]);
}

#[test]
fn a_root_that_never_gets_whole_is_not_told() {
    let mut bench = Bench::new(json!({"frames": "frames"}));
    let root = bench.dir.path().join("frames/0/zarr.json");
    std::fs::write(root, r#"{"zarr_format": "#).unwrap();
    bench.start();
    bench.end();
    assert_eq!(bench.stores().len(), 0);
}

#[test]
fn a_refused_run_leads_to_the_field_the_simulator_names() {
    // what `voxstrata run` 0.3.0-rc.1 says of the channel
    let cases = [
        (
            "voxstrata: voxel run: setup\nerror: an earlier one\nerror: cells.split_step (-1) must be \
             an even multiple of time.dt (0.25): the cells run between two halves of whole \
             transport steps\nhint: none",
            "cells.split_step (-1) must be an even multiple of time.dt (0.25): the cells run \
             between two halves of whole transport steps",
            Some((Part::Study, "/cells/split_step")),
        ),
        (
            "error: field 'P': diffusion must be > 0, got -1",
            "field 'P': diffusion must be > 0, got -1",
            Some((Part::Study, "/fields/1/diffusion")),
        ),
        // past what the simulator was doing
        (
            "error: the cell model: cells.volumes.voxel 'Vvoxel' must name an independent \
             compartment",
            "the cell model: cells.volumes.voxel 'Vvoxel' must name an independent compartment",
            Some((Part::Study, "/cells/volumes/voxel")),
        ),
        (
            "error: voxel_um must be finite and > 0, got -1",
            "voxel_um must be finite and > 0, got -1",
            Some((Part::Scene, "/mesh/voxel_um")),
        ),
        // a path is not taken for the name of a section
        (
            "error: cannot write /home/a/cells/time/result.zarr: No space left on device",
            "cannot write /home/a/cells/time/result.zarr: No space left on device",
            None,
        ),
        (
            "\u{1b}[31merror:\u{1b}[0m \u{7}cannot initialize PETSc",
            "cannot initialize PETSc",
            None,
        ),
    ];
    let mut bench = Bench::new(json!({}));
    for (stderr, message, at) in cases {
        let script = json!({
            "stderr": stderr, "exit": 1, "pids": "pids.txt", "record": "asked.txt",
        });
        fakes::simulator(&script, bench.dir.path());
        bench.start();
        let at = at.map(|(part, pointer)| At::new(part, pointer));
        assert_eq!(bench.failure(), (message.to_owned(), at));
        assert!(bench.logs().iter().all(|line| !line.contains('\u{1b}')));
        bench.events.clear();
    }
}

#[test]
fn a_failure_without_an_error_line_says_how_it_ended() {
    let mut bench = Bench::new(json!({"stderr": "Segmentation of all\n\n", "exit": 7}));
    bench.start();
    let (message, at) = bench.failure();
    assert!(message.contains("code 7"), "{message}");
    assert!(message.contains("Segmentation of all"), "{message}");
    assert_eq!(at, None);
    // a line without end is cut
    bench.events.clear();
    let script = json!({
        "stderr": format!("error: {}", "a".repeat(100_000)), "exit": 1, "pids": "pids.txt",
    });
    fakes::simulator(&script, bench.dir.path());
    bench.start();
    let (message, _) = bench.failure();
    assert!(
        message.len() < 2000 && message.starts_with("aaa"),
        "{message}"
    );
    // one that says nothing, ended by a signal that Studio did not send
    #[cfg(unix)]
    {
        bench.events.clear();
        let script = json!({"lines": ["up"], "step_ms": LIVES_MS, "pids": "pids.txt"});
        fakes::simulator(&script, bench.dir.path());
        bench.start();
        bench.until("the simulator", |events| has_log(events, "up"));
        let pid = *bench.pids().last().unwrap();
        // (the fake of this test, which still runs)
        let pid = rustix::process::Pid::from_raw(pid).unwrap();
        rustix::process::kill_process(pid, rustix::process::Signal::KILL).unwrap();
        let (message, _) = bench.failure();
        assert!(message.contains("signal 9"), "{message}");
    }
}

#[test]
fn a_simulator_that_does_not_start_is_named() {
    let mut bench = Bench::new(json!({}));
    let missing = bench.dir.path().join("no-such-program");
    let request = RunRequest {
        options: TargetOptions::Local(LocalOptions {
            simulator: missing.clone(),
            ..bench.options()
        }),
        ..bench.request()
    };
    bench.runner.start(request);
    let (message, at) = bench.failure();
    assert!(message.contains(missing.to_str().unwrap()), "{message}");
    assert_eq!(at, None);
    assert_eq!(bench.states(), [RunState::Starting]);
}

#[test]
fn a_folder_that_cannot_be_made_is_named() {
    let mut bench = Bench::new(json!({}));
    std::fs::write(bench.runs(), "a file").unwrap();
    bench.start();
    let (message, at) = bench.failure();
    let runs = bench.runs();
    assert!(message.contains(runs.to_str().unwrap()), "{message}");
    assert_eq!(at, None);
    assert_eq!(bench.pids().len(), 0);
}

#[test]
fn a_study_with_cells_needs_the_compiler_before_it_starts() {
    let mut bench = Bench::with(json!({}), |name| {
        (name == "CXX").then(|| "/no/such/compiler".into())
    });
    bench.start();
    let (message, at) = bench.failure();
    assert!(message.contains("/no/such/compiler"), "{message}");
    assert_eq!(at, Some(At::new(Part::Study, "/cells")));
    assert_eq!((bench.pids().len(), bench.subs().len()), (0, 0));
    // without cells it is not looked for
    bench.events.clear();
    let mut request = bench.request();
    request.study.as_object_mut().unwrap().remove("cells");
    bench.runner.start(request);
    assert!(matches!(bench.end(), RunEnd::Done { .. }));
}

#[test]
fn the_compiler_is_that_of_the_engine_that_runs_the_cells() {
    let bench = Bench::new(json!({}));
    let of = |study: &Value, scene: &Value, engine, device| {
        let options = LocalOptions {
            engine,
            device,
            ..bench.options()
        };
        compiler_needed(study, scene, &options)
    };
    let (channel, tissue) = (parsed(STUDY), parsed(SCENE));
    let (fem, lobules) = (parsed(PERFUSED), parsed(LOBULES));
    let mut cells = fem.clone();
    cells["cells"] = channel["cells"].clone();
    let (voxel, auto) = (Some(Engine::Voxel), Device::Auto);
    // tissue without vessels runs on the CPU
    assert_eq!(of(&channel, &tissue, None, auto), voxel);
    assert_eq!(of(&fem, &lobules, None, auto), None);
    assert_eq!(of(&cells, &lobules, None, auto), Some(Engine::Fem));
    // a GPU compiles its own, and may be there
    assert_eq!(of(&cells, &lobules, voxel, Device::Cpu), voxel);
    assert_eq!(of(&cells, &lobules, voxel, Device::Cuda), None);
    assert_eq!(of(&cells, &lobules, voxel, auto), None);
    cells["voxel"] = json!({"voxel_um": 10, "cell_outputs": ["x"]});
    assert_eq!(of(&cells, &lobules, None, auto), voxel);
}

#[test]
fn a_stopped_run_ends_as_stopped_and_keeps_its_store() {
    let mut bench = Bench::new(json!({"frames": "frames", "step_ms": 1}));
    // two frames, the second long after
    let script = json!({
        "frames": "frames", "lines": ["up"], "step_ms": 700, "pids": "pids.txt",
    });
    for i in 1..200 {
        let frame = bench.dir.path().join(format!("frames/{i}"));
        std::fs::create_dir(&frame).unwrap();
        std::fs::write(frame.join("zarr.json"), "{}").unwrap();
    }
    fakes::simulator(&script, bench.dir.path());
    bench.start();
    bench.until("the store", |events| {
        events.iter().any(|e| matches!(e, RunEvent::Store(_)))
    });
    bench.runner.stop();
    bench.runner.stop();
    assert_eq!(bench.end(), RunEnd::Stopped);
    assert_eq!(
        bench.states(),
        [RunState::Starting, RunState::Running, RunState::Stopping]
    );
    let store = bench.sub("channel-001").join("out/result.zarr");
    assert!(store.join("zarr.json").is_file());
    assert_eq!(bench.stores(), [&StoreAt::Path(store)]);
    // after the end a stop is nothing
    bench.runner.stop();
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(bench.runner.take(), []);
}

#[test]
fn a_stop_before_any_run_is_nothing() {
    let mut bench = Bench::new(json!({}));
    bench.runner.stop();
    assert_eq!(bench.runner.take(), []);
    bench.start();
    assert!(matches!(bench.end(), RunEnd::Done { .. }));
    // what only the browser's runs have
    bench.runner.proceed();
    assert_eq!(
        bench.runner.save("run.zip", &[]),
        Err("this window cannot save files".to_owned())
    );
}

#[cfg(unix)]
#[test]
fn a_simulator_that_ignores_the_stop_is_killed_and_its_child_too() {
    let script = json!({
        "lines": ["up"], "step_ms": LIVES_MS, "ignore_sigterm": true, "child": true,
    });
    let mut bench = Bench::new(script);
    bench.runner = std::mem::replace(&mut bench.runner, LocalRunner::new(Arc::new(|| {})))
        .with_kill_after(Duration::from_secs(1));
    bench.start();
    bench.until("the simulator", |events| has_log(events, "up"));
    let stopped = Instant::now();
    bench.runner.stop();
    assert!(stopped.elapsed() < Duration::from_millis(900), "it waited");
    assert_eq!(bench.end(), RunEnd::Stopped);
    assert!(stopped.elapsed() >= Duration::from_secs(1));
}

#[test]
fn a_second_start_leaves_the_run_that_goes_alone() {
    let mut bench = Bench::new(json!({"lines": ["up"], "step_ms": LIVES_MS}));
    bench.start();
    bench.until("the simulator", |events| has_log(events, "up"));
    bench.start();
    bench.until(
        "the refusal",
        |events| matches!(events.last(), Some(RunEvent::Log(line)) if line.contains("still going")),
    );
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!((bench.pids().len(), bench.subs().len()), (1, 1));
    // also while it is being stopped
    bench.runner.stop();
    assert_eq!(bench.end(), RunEnd::Stopped);
    assert_eq!(
        bench.states(),
        [RunState::Starting, RunState::Running, RunState::Stopping]
    );
    // and then the next may start, its end not taken for that of the first
    bench.events.clear();
    bench.start();
    bench.until("the next", |events| has_log(events, "up"));
    bench.runner.stop();
    assert_eq!(bench.end(), RunEnd::Stopped);
}

#[test]
fn a_runner_let_go_stops_its_run() {
    let mut bench = Bench::new(json!({"lines": ["up"], "step_ms": LIVES_MS}));
    bench.start();
    bench.until("the simulator", |events| has_log(events, "up"));
    let gone = Instant::now();
    bench.runner = LocalRunner::new(Arc::new(|| {}));
    assert!(gone.elapsed() < Duration::from_secs(5), "it waited");
    assert_eq!(bench.pids().len(), 1);
    bench.nothing_is_left();
    // one that has no process yet gets none
    let (env, go, held) = held();
    let mut early = Bench::with(json!({"lines": ["up"]}), env);
    early.start();
    held.recv_timeout(BOUND).unwrap();
    early.runner = LocalRunner::new(Arc::new(|| {}));
    drop(go);
    std::thread::sleep(QUIET);
    assert_eq!((early.pids().len(), early.subs().len()), (0, 0));
}

#[test]
fn a_simulator_that_writes_without_end_does_not_fill_the_memory() {
    let written = 3 * KEPT_LINES;
    let lines: Vec<String> = (0..written).map(|i| format!("line {i}")).collect();
    let mut bench = Bench::new(json!({"lines": lines, "frames": "frames"}));
    bench.start();
    // nobody takes them while it writes; its wakes are let go
    let store = bench.sub("channel-001").join("out/result.zarr/zarr.json");
    appears(&store);
    bench.nothing_is_left();
    let end = Instant::now() + BOUND;
    let quiet = |bench: &Bench| bench.woken.recv_timeout(QUIET).is_err();
    while !quiet(&bench) {
        assert!(Instant::now() < end);
    }
    let events = bench.runner.take();
    let logs = events.iter().filter(|e| matches!(e, RunEvent::Log(_)));
    assert_eq!(logs.count(), KEPT_LINES);
    // the newest are kept, and what is no line
    bench.events = events;
    assert_eq!(bench.logs().last(), Some(&lines[written - 1].as_str()));
    assert_eq!(bench.states(), [RunState::Starting, RunState::Running]);
    assert_eq!(bench.stores().len(), 1);
    assert!(matches!(bench.end(), RunEnd::Done { .. }));
    let log = std::fs::read_to_string(bench.sub("channel-001/run.log")).unwrap();
    assert!(log.lines().eq(lines.iter().map(String::as_str)));
}

/// What this machine refuses of a study that is checked first.
fn refused(study: &Value, scene: &Value, engine: Option<Engine>) -> (usize, Vec<Message>) {
    let checked = Checker::new().check(study, scene, &Facts::default());
    let messages = refusal(&checked, study, scene, engine);
    for message in &messages {
        assert_eq!(
            (message.level, message.layer),
            (Level::Error, Layer::Target)
        );
    }
    (checked.errors(), messages)
}

#[test]
fn an_engine_of_the_options_is_checked_with_its_own_checks() {
    let (channel, tissue) = (parsed(STUDY), parsed(SCENE));
    // the study's own engine was checked
    assert_eq!(refused(&channel, &tissue, None), (0, vec![]));
    assert_eq!(refused(&channel, &tissue, Some(Engine::Voxel)), (0, vec![]));
    let (_, messages) = refused(&channel, &tissue, Some(Engine::Fem));
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].at, At::new(Part::Scene, "/mesh/format"));
    assert!(messages[0].text.contains("requires the voxel engine"));
    // lobules of the finite elements, which the voxel engine maps to its grid: the table of the
    // diffusion is not for it, and a number is
    let (mut study, scene) = (parsed(PERFUSED), parsed(LOBULES));
    let own = refused(&study, &scene, Some(Engine::Fem));
    assert_eq!(own, (0, vec![]));
    let (_, messages) = refused(&study, &scene, Some(Engine::Voxel));
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].at, At::new(Part::Study, "/fields/0/diffusion"));
    assert!(
        messages[0].text.contains("takes a constant"),
        "{messages:?}"
    );
    study["fields"][0]["diffusion"] = json!(500);
    assert_eq!(refused(&study, &scene, Some(Engine::Voxel)), (0, vec![]));
}

#[test]
fn the_dynamic_exclusive_model_is_refused_here() {
    let (mut study, scene) = (parsed(STUDY), parsed(SCENE));
    study["time"]["dt"] = json!(0.5);
    study["voxel"] = json!({"exclusive": {
        "version": "exclusive/1", "seed": 1, "step_s": 1, "tumor_fraction": 0.5,
        "resistant_fraction": 0.5, "center_um": [400, 50, 50], "semiaxes_um": [100, 40, 40],
        "rotation_deg": [0, 0, 0],
    }});
    // (`dynamic` is what it is where nothing is said)
    for coupling in [None, Some("dynamic")] {
        if let Some(coupling) = coupling {
            study["voxel"]["exclusive"]["coupling"] = coupling.into();
        }
        let (errors, messages) = refused(&study, &scene, None);
        assert_eq!(errors, 0, "the contracts take it");
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].at, At::new(Part::Study, "/voxel/exclusive"));
        assert!(messages[0].text.contains("browser"), "{messages:?}");
    }
    // with fixed flows on vessel trees it runs here
    study["voxel"]["exclusive"]["coupling"] = "fixed_vascular".into();
    assert_eq!(refused(&study, &scene, None).1.len(), 1);
    let mut trees = scene;
    trees["mesh"] = json!({"format": "voxels", "terminals": "trees"});
    assert_eq!(refused(&study, &trees, None).1, []);
    trees["mesh"]["terminals"] = "beads".into();
    assert_eq!(refused(&study, &trees, None).1.len(), 1);
}

#[test]
fn the_real_simulator_runs_the_channel_study() {
    let Some(simulator) = std::env::var_os("VOXSTRATA_BIN") else {
        println!("skipped: VOXSTRATA_BIN is not set");
        return;
    };
    let mut bench = Bench::with(json!({}), |name| std::env::var_os(name));
    let own = bench.dir.path().join("own");
    std::fs::create_dir(&own).unwrap();
    std::fs::write(own.join("cell.xml"), CELL).unwrap();
    let mut study = parsed(STUDY);
    study["cells"]["model"] = own.join("cell.xml").to_str().unwrap().into();
    let options = LocalOptions {
        simulator: simulator.into(),
        threads: Some(2),
        device: Device::Cpu,
        engine: Some(Engine::Voxel),
        ..bench.options()
    };
    let request = RunRequest {
        study: study.clone(),
        options: TargetOptions::Local(options),
        ..bench.request()
    };
    bench.runner.start(request.clone());
    let end = bench.end();
    println!("{end:?}");
    bench.logs().iter().for_each(|line| println!("  {line}"));
    assert!(matches!(end, RunEnd::Done { .. }), "{end:?}");
    let store = bench.sub("channel-001").join("out/result.zarr");
    assert_eq!(bench.stores(), [&StoreAt::Path(store.clone())]);
    let root = read(&store.join("zarr.json"));
    assert_eq!(
        root["attributes"]["voxstrata"]["contract"], "result/5",
        "{root}"
    );
    // nothing of it is left: its command line names the folder of this test
    #[cfg(target_os = "linux")]
    {
        let folder = bench.runs().to_str().unwrap().to_owned();
        let processes = std::fs::read_dir("/proc").unwrap().flatten();
        let lines = processes.filter_map(|p| std::fs::read(p.path().join("cmdline")).ok());
        let left = lines.filter(|line| String::from_utf8_lossy(line).contains(&folder));
        assert_eq!(left.count(), 0);
    }
    // and what it refuses leads to the field
    bench.events.clear();
    study["cells"]["split_step"] = json!(-1);
    bench.runner.start(RunRequest { study, ..request });
    let (message, at) = bench.failure();
    println!("{message}");
    assert_eq!(at, Some(At::new(Part::Study, "/cells/split_step")));
}

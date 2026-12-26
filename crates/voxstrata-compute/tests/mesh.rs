//! Meshes made on this machine: the mesher as a supervised process, and the store of what it
//! made. The simulator is a fake but in one test, and each test checks that nothing of what it
//! started is left.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use supervised::{BOUND, appears};
use tempfile::TempDir;
use voxstrata_compute::find::{self, FindError};
use voxstrata_compute::mesh::{self, Check, MESHES, MeshEvent, MeshRun};
use voxstrata_devhost::fakes;

const MESH: &str = r#"{"tags": [], "vertices": []}"#;
const KEY: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const OTHER: &str = "ff112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

/// How long a fake lives when nothing ends it: longer than a test waits.
const LIVES_MS: u64 = 90_000;

/// A folder with a fake simulator and the folder of its runs.
struct Bench {
    dir: TempDir,
    simulator: PathBuf,
}

/// A build that is followed.
struct Build {
    run: MeshRun,
    woken: Receiver<()>,
    events: Vec<MeshEvent>,
}

impl Bench {
    fn new(mut script: Value) -> Bench {
        let dir = tempfile::tempdir().unwrap();
        let frame = dir.path().join("frames/0");
        std::fs::create_dir_all(&frame).unwrap();
        std::fs::write(frame.join("mesh.json"), MESH).unwrap();
        script["pids"] = "pids.txt".into();
        script["record"] = "asked.txt".into();
        let simulator = fakes::simulator(&script, dir.path());
        Bench { dir, simulator }
    }

    fn runs(&self) -> PathBuf {
        self.dir.path().join("runs")
    }

    fn meshes(&self) -> PathBuf {
        self.runs().join(MESHES)
    }

    fn start(&self, key: &str) -> Build {
        self.start_killing(key, Duration::from_secs(100))
    }

    fn start_killing(&self, key: &str, kill_after: Duration) -> Build {
        self.start_checked(key, kill_after, Box::new(|_, _, _| Ok(())))
    }

    fn start_checked(&self, key: &str, kill_after: Duration, check: Check) -> Build {
        let (wake, woken) = channel();
        let wake = Arc::new(move || {
            let _ = wake.send(());
        });
        let dir = self.meshes().join(key);
        let scene = json!({"dimension": 2});
        let run =
            MeshRun::start_killing(self.simulator.clone(), scene, dir, check, wake, kill_after);
        Build {
            run,
            woken,
            events: Vec::new(),
        }
    }

    fn pids(&self) -> Vec<i32> {
        let pids = std::fs::read_to_string(self.dir.path().join("pids.txt")).unwrap_or_default();
        pids.lines().map(|pid| pid.parse().unwrap()).collect()
    }

    fn nothing_is_left(&self) {
        #[cfg(unix)]
        self.pids()
            .into_iter()
            .for_each(supervised::nothing_is_left_of);
    }

    /// What is in the store of meshes, hidden or not.
    fn stored(&self) -> Vec<String> {
        names(&self.meshes())
    }
}

/// The names in the folder `dir`, in order.
fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten();
    let name = |e: std::io::Result<std::fs::DirEntry>| e.unwrap().file_name();
    let mut names: Vec<String> = entries
        .map(|e| name(e).to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

impl Build {
    fn until(&mut self, what: &str, done: impl Fn(&[MeshEvent]) -> bool) {
        let end = Instant::now() + BOUND;
        loop {
            self.events.extend(self.run.take());
            if done(&self.events) {
                return;
            }
            let left = end.saturating_duration_since(Instant::now());
            if self.woken.recv_timeout(left).is_err() {
                panic!("{what} did not come: {:?}", self.events);
            }
        }
    }

    /// Wait for its end, which is told once and last.
    fn end(&mut self) -> MeshEvent {
        let is_end = |e: &MeshEvent| !matches!(e, MeshEvent::Log(_));
        self.until("the end", |events| events.last().is_some_and(is_end));
        assert!(!self.run.goes());
        assert_eq!(self.events.iter().filter(|e| is_end(e)).count(), 1);
        self.events.last().unwrap().clone()
    }

    fn logs(&self) -> Vec<&str> {
        let lines = self.events.iter().filter_map(|e| match e {
            MeshEvent::Log(line) => Some(line.as_str()),
            _ => None,
        });
        lines.collect()
    }
}

#[test]
fn a_mesh_is_made_in_the_folder_of_its_key() {
    let bench = Bench::new(json!({
        "frames": "frames", "lines": ["meshing: \u{1b}[1mtagged", "mesh: mesher mmg"],
    }));
    let mut build = bench.start(KEY);
    let made = bench.meshes().join(KEY).join("mesh.json");
    assert_eq!(build.end(), MeshEvent::Made(made.clone()));
    assert_eq!(build.logs(), ["meshing: tagged", "mesh: mesher mmg"]);
    assert_eq!(std::fs::read_to_string(made).unwrap(), MESH);
    assert_eq!(bench.stored(), [KEY]);
    // the scene it is of and what the mesher said lie beside it
    let folder = bench.meshes().join(KEY);
    assert_eq!(names(&folder), ["mesh.json", "mesh.log", "scene.json"]);
    let scene = std::fs::read_to_string(folder.join("scene.json")).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&scene).unwrap(),
        json!({"dimension": 2})
    );
    let asked = std::fs::read_to_string(bench.dir.path().join("asked.txt")).unwrap();
    let asked: Vec<String> = serde_json::from_str(asked.trim()).unwrap();
    assert_eq!((asked[0].as_str(), asked[2].as_str()), ("mesh", "--out"));
    // one that is there is not made again
    let mut again = bench.start(KEY);
    assert!(matches!(again.end(), MeshEvent::Made(_)));
    assert_eq!(bench.pids().len(), 1);
    bench.nothing_is_left();
}

#[test]
fn a_stopped_mesh_leaves_no_half_mesh_in_the_store_of_meshes() {
    let bench = Bench::new(json!({
        "frames": "frames", "half_until": "never", "lines": ["{pid} {child}"], "child": true,
    }));
    let mut build = bench.start(KEY);
    build.until("its line", |events| !events.is_empty());
    let folder = bench.stored().into_iter().find(|n| !n.ends_with(".lock"));
    let folder = folder.expect("it is made in a folder beside");
    assert_ne!(folder, KEY);
    appears(&bench.meshes().join(folder).join("mesh.json"));
    assert!(build.run.goes());
    build.run.stop();
    build.run.stop();
    assert_eq!(build.end(), MeshEvent::Stopped);
    bench.nothing_is_left();
    // (Windows ends the simulator alone: what it started lives on in the folder, which stays
    // until that has ended. An open item of the rulings)
    #[cfg(unix)]
    assert_eq!(bench.stored(), [""; 0]);
}

#[test]
fn a_mesher_that_does_not_obey_a_stop_is_killed() {
    let bench = Bench::new(json!({
        "lines": ["here"], "ignore_sigterm": true, "step_ms": LIVES_MS,
    }));
    let mut build = bench.start_killing(KEY, Duration::from_millis(300));
    build.until("its line", |events| !events.is_empty());
    build.run.stop();
    assert_eq!(build.end(), MeshEvent::Stopped);
    bench.nothing_is_left();
    assert_eq!(bench.stored(), [""; 0]);
}

#[test]
fn a_build_that_is_let_go_of_is_stopped() {
    let bench = Bench::new(json!({"lines": ["here"], "step_ms": LIVES_MS}));
    let mut build = bench.start(KEY);
    build.until("its line", |events| !events.is_empty());
    drop(build);
    bench.nothing_is_left();
    let end = Instant::now() + BOUND;
    while !bench.stored().is_empty() {
        assert!(Instant::now() < end, "{:?}", bench.stored());
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_mesher_that_fails_says_why_and_leaves_nothing() {
    for (script, says) in [
        (
            json!({"exit": 1, "stderr": "warning: x\nerror: the size field is too coarse"}),
            "the size field is too coarse",
        ),
        (
            json!({"exit": 3, "stderr": "what now"}),
            "The simulator failed with code 3. Its last line: what now",
        ),
        (json!({}), "but it wrote no mesh"),
    ] {
        let bench = Bench::new(script);
        let mut build = bench.start(KEY);
        match build.end() {
            MeshEvent::Failed(why) => assert!(why.contains(says), "{why}"),
            other => panic!("{other:?}"),
        }
        bench.nothing_is_left();
        assert_eq!(bench.stored(), [""; 0]);
    }
    // a simulator that is not there
    let mut bench = Bench::new(json!({}));
    bench.simulator = bench.dir.path().join("gone");
    let mut build = bench.start(KEY);
    assert!(matches!(build.end(), MeshEvent::Failed(why) if why.contains("it was not found")));
    assert_eq!(bench.stored(), [""; 0]);
}

#[test]
fn an_error_names_no_folder_that_is_gone() {
    // (the real one names the file it was given)
    let bench = Bench::new(json!({}));
    let shell = bench.dir.path().join("mesher");
    std::fs::write(
        &shell,
        "#!/bin/sh\necho \"error: cannot load the scene: $2: no field\" >&2\nexit 1\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bench = Bench {
            simulator: shell,
            ..bench
        };
        let why = "cannot load the scene: scene.json: no field".to_owned();
        assert_eq!(bench.start(KEY).end(), MeshEvent::Failed(why));
    }
}

#[test]
fn a_mesh_gets_its_place_only_when_it_is_that_of_its_key() {
    let bench = Bench::new(json!({"frames": "frames"}));
    let long = Duration::from_secs(100);
    let folder = bench.meshes().join(KEY);
    let place = folder.clone();
    let check: Check = Box::new(move |made, goes_on, _| {
        assert!(goes_on() && made.join("mesh.json").is_file());
        assert!(!place.exists(), "it has no name of a key yet");
        Err("A file changed.".to_owned())
    });
    let mut build = bench.start_checked(KEY, long, check);
    assert_eq!(build.end(), MeshEvent::Failed("A file changed.".into()));
    assert_eq!(bench.stored(), [""; 0]);

    // one that another window made meanwhile stays as it is
    let place = folder.clone();
    let check: Check = Box::new(move |_, _, _| {
        std::fs::create_dir(&place).unwrap();
        std::fs::write(place.join("mesh.json"), "that of another window").unwrap();
        Err("A file changed.".to_owned())
    });
    let mut build = bench.start_checked(KEY, long, check);
    assert!(matches!(build.end(), MeshEvent::Failed(_)));
    assert_eq!(bench.stored(), [KEY]);
    let made = std::fs::read_to_string(folder.join("mesh.json")).unwrap();
    assert_eq!(made, "that of another window");
    bench.nothing_is_left();
}

#[test]
fn a_build_is_stopped_while_its_mesh_is_looked_at() {
    let bench = Bench::new(json!({"frames": "frames"}));
    let (looks, looked) = channel();
    let check: Check = Box::new(move |_, goes_on, _| {
        looks.send(()).unwrap();
        let end = Instant::now() + BOUND;
        while goes_on() {
            assert!(Instant::now() < end, "it is not stopped");
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    });
    let mut build = bench.start_checked(KEY, Duration::from_secs(100), check);
    looked.recv_timeout(BOUND).expect("it looks");
    build.run.stop();
    assert_eq!(build.end(), MeshEvent::Stopped);
    assert_eq!(bench.stored(), [""; 0]);
    bench.nothing_is_left();
}

/// The check asks programs too, as the simulator for its version: a stop ends the one it waits for.
#[test]
fn a_stop_ends_the_program_the_look_at_the_mesh_waits_for() {
    let bench = Bench::new(json!({"frames": "frames", "version_ms": LIVES_MS}));
    let (looks, looked) = channel();
    let simulator = bench.simulator.clone();
    let check: Check = Box::new(move |_, _, stop| {
        looks.send(()).unwrap();
        let long = Duration::from_millis(LIVES_MS);
        let said = find::simulator_within(Some(&simulator), &|_| None, long, stop);
        assert_eq!(said, Err(FindError::Stopped));
        Ok(())
    });
    let mut build = bench.start_checked(KEY, Duration::from_secs(100), check);
    looked.recv_timeout(BOUND).expect("it looks");
    let stopped = Instant::now();
    build.run.stop();
    assert_eq!(build.end(), MeshEvent::Stopped);
    assert!(stopped.elapsed() < BOUND, "the program was waited for");
    assert_eq!(bench.stored(), [""; 0]);
    bench.nothing_is_left();
}

#[test]
fn meshes_that_are_removed_again_and_again_disturb_no_build() {
    let bench = Bench::new(json!({"frames": "frames"}));
    let (runs, done) = (
        bench.runs(),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    let over = done.clone();
    let removes = std::thread::spawn(move || {
        while !over.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = mesh::remove_kept(&runs);
            // (many times as often as anybody clicks, but not without a pause)
            std::thread::sleep(Duration::from_micros(100));
        }
    });
    let ends: Vec<MeshEvent> = (0..40).map(|_| bench.start(KEY).end()).collect();
    done.store(true, std::sync::atomic::Ordering::Relaxed);
    removes.join().unwrap();
    let made = |end: &MeshEvent| matches!(end, MeshEvent::Made(_));
    assert!(ends.iter().all(made), "{ends:?}");
    bench.nothing_is_left();
}

#[test]
fn two_builds_of_one_mesh_do_not_disturb_each_other() {
    let bench = Bench::new(json!({"frames": "frames", "half_until": "go", "lines": ["here"]}));
    let mut builds = [bench.start(KEY), bench.start(KEY)];
    for build in &mut builds {
        build.until("its line", |events| !events.is_empty());
    }
    std::fs::write(bench.dir.path().join("go"), "").unwrap();
    for build in &mut builds {
        assert!(matches!(build.end(), MeshEvent::Made(_)));
    }
    assert_eq!(bench.stored(), [KEY]);
    let made = bench.meshes().join(KEY).join("mesh.json");
    assert_eq!(std::fs::read_to_string(made).unwrap(), MESH);
    bench.nothing_is_left();
}

#[test]
fn what_a_killed_build_left_goes_and_what_is_not_studios_stays() {
    let bench = Bench::new(json!({"frames": "frames", "half_until": "go", "lines": ["here"]}));
    // one that goes
    let mut going = bench.start(OTHER);
    going.until("its line", |events| !events.is_empty());
    let goes = bench.stored();
    assert_eq!(goes.len(), 2, "{goes:?}");
    // one that was killed, with its lock and without
    let meshes = bench.meshes();
    for left in [".studio-mesh-1-2-3", ".studio-mesh-4-5-6"] {
        std::fs::create_dir(meshes.join(left)).unwrap();
        std::fs::write(meshes.join(left).join("mesh.json"), "{").unwrap();
    }
    std::fs::write(meshes.join(".studio-mesh-1-2-3.lock"), "").unwrap();
    // and what the user has there
    std::fs::create_dir(meshes.join("mine")).unwrap();
    std::fs::write(meshes.join(".studio-notes"), "").unwrap();
    std::fs::write(bench.dir.path().join("go"), "").unwrap();
    let mut build = bench.start(KEY);
    assert!(matches!(build.end(), MeshEvent::Made(_)));
    assert!(matches!(going.end(), MeshEvent::Made(_)));
    assert_eq!(bench.stored(), [".studio-notes", KEY, OTHER, "mine"]);
    bench.nothing_is_left();
}

#[test]
fn a_folder_of_a_key_without_a_mesh_is_filled() {
    let bench = Bench::new(json!({"frames": "frames"}));
    let folder = bench.meshes().join(KEY);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("quality.json"), "{}").unwrap();
    let mut build = bench.start(KEY);
    assert!(matches!(build.end(), MeshEvent::Made(_)));
    assert!(folder.join("mesh.json").is_file());
    bench.nothing_is_left();
}

#[test]
fn a_store_that_cannot_be_made_is_a_failure_in_words() {
    let bench = Bench::new(json!({"frames": "frames"}));
    std::fs::write(bench.runs(), "a file").unwrap();
    let mut build = bench.start(KEY);
    match build.end() {
        MeshEvent::Failed(why) => assert!(why.contains("cannot be made"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert!(bench.pids().is_empty());
}

#[test]
fn the_meshes_kept_are_measured_and_removed_and_nothing_else() {
    let bench = Bench::new(json!({"frames": "frames"}));
    assert_eq!(mesh::kept(&bench.runs()).unwrap(), (0, 0));
    assert_eq!(mesh::remove_kept(&bench.runs()), Ok(0));
    for key in [KEY, OTHER] {
        assert!(matches!(bench.start(key).end(), MeshEvent::Made(_)));
    }
    let meshes = bench.meshes();
    std::fs::create_dir(meshes.join(".studio-mesh-1-2-3")).unwrap();
    std::fs::write(meshes.join(".studio-mesh-1-2-3/mesh.json"), [0; 1000]).unwrap();
    // what is not Studio's: a run beside the store, a folder and a file in it, a link of a key's
    // name
    let run = bench.runs().join("channel-001");
    std::fs::create_dir(&run).unwrap();
    std::fs::write(run.join("mesh.json"), [0; 5000]).unwrap();
    std::fs::create_dir(meshes.join("mine")).unwrap();
    std::fs::write(meshes.join("mine/mesh.json"), [0; 5000]).unwrap();
    let link = KEY.replace('0', "a");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&run, meshes.join(&link)).unwrap();
    // and a link in a mesh leads nowhere
    #[cfg(unix)]
    std::os::unix::fs::symlink(&run, meshes.join(KEY).join("run")).unwrap();

    let (count, bytes) = mesh::kept(&bench.runs()).unwrap();
    assert_eq!(count, 2);
    assert!((1000..4000).contains(&bytes), "{bytes}");
    assert_eq!(mesh::remove_kept(&bench.runs()), Ok(2));
    assert!(run.join("mesh.json").is_file());
    assert!(meshes.join("mine/mesh.json").is_file());
    let left = bench.stored();
    assert_eq!(
        left,
        if cfg!(unix) {
            vec![link, "mine".into()]
        } else {
            vec!["mine".into()]
        }
    );
    // with nothing else in it, the store goes too
    std::fs::remove_dir_all(meshes.join("mine")).unwrap();
    #[cfg(unix)]
    std::fs::remove_file(meshes.join(&left[0])).unwrap();
    assert!(matches!(bench.start(KEY).end(), MeshEvent::Made(_)));
    assert_eq!(mesh::remove_kept(&bench.runs()), Ok(1));
    assert!(!meshes.exists());
    assert!(run.is_dir());
    bench.nothing_is_left();
}

#[cfg(unix)]
#[test]
fn a_store_that_is_a_link_is_left_alone() {
    let bench = Bench::new(json!({}));
    let elsewhere = bench.dir.path().join("elsewhere");
    std::fs::create_dir_all(elsewhere.join(KEY)).unwrap();
    std::fs::create_dir(bench.runs()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, bench.meshes()).unwrap();
    let why = mesh::remove_kept(&bench.runs()).unwrap_err();
    assert!(why.contains("is a link"), "{why}");
    assert!(elsewhere.join(KEY).is_dir());
}

#[test]
fn a_build_that_goes_keeps_its_folder_as_the_meshes_are_removed() {
    let bench = Bench::new(json!({"frames": "frames", "half_until": "go", "lines": ["here"]}));
    let mut build = bench.start(KEY);
    build.until("its line", |events| !events.is_empty());
    assert_eq!(mesh::remove_kept(&bench.runs()), Ok(0));
    std::fs::write(bench.dir.path().join("go"), "").unwrap();
    assert!(matches!(build.end(), MeshEvent::Made(_)));
    assert_eq!(bench.stored(), [KEY]);
    bench.nothing_is_left();
}

#[test]
fn the_real_mesher_makes_a_mesh() {
    let Some(simulator) = std::env::var_os("VOXSTRATA_BIN") else {
        println!("skipped: VOXSTRATA_BIN names no simulator");
        return;
    };
    let scene = include_str!("../../voxstrata-doc/tests/studies/contracts/scene-lobules.json");
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join(MESHES).join(KEY);
    let (wake, woken) = channel();
    let mut build = Build {
        run: MeshRun::start(
            simulator.into(),
            serde_json::from_str(scene).unwrap(),
            folder.clone(),
            Box::new(|_, _, _| Ok(())),
            Arc::new(move || {
                let _ = wake.send(());
            }),
        ),
        woken,
        events: Vec::new(),
    };
    assert_eq!(build.end(), MeshEvent::Made(folder.join("mesh.json")));
    println!("{}", build.logs().join("\n"));
}

//! A signal to Studio: what it started ends with it, and it ends as one that was ended by the
//! signal. Each test sends its signal to one process, a child it started itself: this test binary
//! again, in the place of Studio without its window.
#![cfg(unix)]

#[path = "common/archive.rs"]
mod archive;
#[path = "../../voxstrata-compute/tests/supervised/mod.rs"]
mod supervised;

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process, test_kill_process};
use serde_json::json;
use supervised::{BOUND, leads_a_group, nothing_is_left_of};
use voxstrata_compute::run::local::LocalRunner;
use voxstrata_compute::run::{Device, LocalOptions, RunRequest, Runner, TargetOptions};
use voxstrata_devhost::fakes;
use voxstrata_studio::builder::files::save;
use voxstrata_studio::builder::take_in::take_in;
use voxstrata_studio::signals;

/// Names the folder of the child that stands for Studio.
const FOLDER: &str = "VOXSTRATA_TEST_SIGNALS";

/// Names what that child does: a run, unless it is [`TAKES_IN`] or [`SAVES`].
const DOES: &str = "VOXSTRATA_TEST_SIGNALS_DOES";
const TAKES_IN: &str = "take in";
const SAVES: &str = "save";

/// How many files the archive holds that is taken in, and how large each is.
const FILES: usize = 100;
const FILE: usize = 100_000;

/// Studio without its window: it watches for signals as `main` does, runs a study, and waits.
/// Alone it does nothing.
#[test]
fn studio_without_its_window() {
    let Some(folder) = std::env::var_os(FOLDER).map(std::path::PathBuf::from) else {
        return;
    };
    signals::watch().expect("the signals are watched");
    match std::env::var(DOES).as_deref() {
        Ok(TAKES_IN) => return takes_in(&folder),
        Ok(SAVES) => return saves(&folder),
        _ => {}
    }
    // it does not obey, and has a child that does not either: only one who waits ends both
    let script = json!({
        "lines": ["{pid} {child}"],
        "step_ms": 90_000,
        "ignore_sigterm": true,
        "child": true,
    });
    let simulator = fakes::simulator(&script, &folder);
    let (wake, woken) = channel();
    let mut runner = LocalRunner::new(Arc::new(move || {
        let _ = wake.send(());
    }))
    .with_kill_after(Duration::from_millis(500));
    runner.start(RunRequest {
        name: "study".into(),
        study: json!({"scene": "scene.json"}),
        scene: json!({}),
        files: Vec::new(),
        options: TargetOptions::Local(LocalOptions {
            simulator,
            runs: folder.join("runs"),
            engine: None,
            voxel_um: None,
            threads: None,
            device: Device::Auto,
        }),
    });
    let ends = Instant::now() + BOUND;
    while Instant::now() < ends {
        for event in runner.take() {
            if let voxstrata_compute::run::RunEvent::Log(line) = event {
                let new = folder.join("new");
                std::fs::write(&new, line).unwrap();
                std::fs::rename(new, folder.join("pids")).unwrap();
            }
        }
        let _ = woken.recv_timeout(Duration::from_millis(100));
    }
    panic!("no signal came");
}

/// Takes an archive into the folder `into` again and again: a signal meets it at any point.
fn takes_in(folder: &Path) {
    let empty = |name: &str| archive::entry(name, b"{}");
    let mut files = vec![empty("study.json"), empty("scene.json")];
    for i in 2..FILES {
        files.push(archive::entry(&format!("{i}.bin"), &vec![i as u8; FILE]));
    }
    let archive: Arc<[u8]> = archive::zip(&files).into();
    let into = folder.join("into");
    let ends = Instant::now() + BOUND;
    let mut first = true;
    while Instant::now() < ends {
        let taken = take_in(archive.clone(), into.clone(), !first, None);
        // (it is refused once Studio ends, and then the process does)
        let _ = pollster::block_on(taken);
        if std::mem::take(&mut first) {
            std::fs::write(folder.join("goes"), "").unwrap();
        }
    }
    panic!("no signal came");
}

/// Saves a study and its scene again and again, both with the same mark.
fn saves(folder: &Path) {
    let into = folder.join("into");
    std::fs::create_dir(&into).unwrap();
    let paths = ["study.json", "scene.json"].map(|name| into.join(name));
    let marked = |i: u8| [vec![i; 20 * FILE], vec![i; 20 * FILE]];
    let mut read = vec![Vec::new(), Vec::new()];
    let ends = Instant::now() + BOUND;
    for i in (0..=u8::MAX).cycle() {
        assert!(Instant::now() < ends, "no signal came");
        let next = marked(i);
        let files = paths.iter().cloned().zip(next.clone()).collect();
        if pollster::block_on(save(files, read.clone())).is_ok() {
            read = next.into();
        }
        if i == 0 {
            std::fs::write(folder.join("goes"), "").unwrap();
        }
    }
}

/// The child, which is killed where its test fails.
struct Studio(Child);

impl Drop for Studio {
    fn drop(&mut self) {
        // (one that ended was waited for: its number is not given to `kill` again)
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Studio {
    fn start(folder: &Path) -> Studio {
        Studio::with(folder, "run", &[])
    }

    /// One that `does` this, and was started with the signals `ignored`, as a script starts a
    /// program in its background.
    fn with(folder: &Path, does: &str, ignored: &[&str]) -> Studio {
        let here = std::env::current_exe().unwrap();
        // (the shell becomes the program: the child is that one)
        let script = format!("trap '' {} && exec \"$0\" \"$@\"", ignored.join(" "));
        let mut command = match ignored {
            [] => Command::new(here),
            _ => {
                let mut shell = Command::new("sh");
                shell.arg("-c").arg(script).arg(here);
                shell
            }
        };
        let studio = command
            .args(["--exact", "studio_without_its_window", "--nocapture"])
            .env(FOLDER, folder)
            .env(DOES, does)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        Studio(studio.unwrap())
    }

    fn end(&mut self) -> ExitStatus {
        let ends = Instant::now() + BOUND;
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < ends, "it does not end");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn ends_with_all(signal: Signal) {
    let folder = tempfile::tempdir().unwrap();
    let mut studio = Studio::start(folder.path());
    supervised::appears(&folder.path().join("pids"));
    let pids = std::fs::read_to_string(folder.path().join("pids")).unwrap();
    let pids: Vec<i32> = pids.split(' ').map(|pid| pid.parse().unwrap()).collect();
    let (simulator, child) = (pids[0], pids[1]);
    leads_a_group(simulator);
    let of_studio = Pid::from_child(&studio.0);
    assert_eq!(studio.0.try_wait().unwrap(), None);
    kill_process(of_studio, signal).unwrap();
    // the shells say 128 and the number of it
    let status = studio.end();
    assert_eq!(status.signal(), Some(signal.as_raw()), "{status:?}");
    // it waited for what it started: both are gone by now, and nothing of their group is left
    let gone = |pid: i32| test_kill_process(Pid::from_raw(pid).unwrap()).is_err();
    assert!(gone(simulator), "the simulator outlives Studio");
    let _ = child;
    nothing_is_left_of(simulator);
}

#[test]
fn sigterm_ends_studio_and_what_it_started() {
    ends_with_all(Signal::TERM);
}

#[test]
fn sigint_ends_studio_and_what_it_started() {
    ends_with_all(Signal::INT);
}

#[test]
fn sighup_ends_studio_and_what_it_started() {
    ends_with_all(Signal::HUP);
}

/// The names in the folder `into`, and that none is of a file on its way.
fn whole(folder: &Path) -> Vec<String> {
    let there = std::fs::read_dir(folder.join("into")).unwrap();
    let names = there.map(|there| there.unwrap().file_name().into_string().unwrap());
    let names: Vec<String> = names.collect();
    let left: Vec<_> = names.iter().filter(|name| name.ends_with(".tmp")).collect();
    assert!(left.is_empty(), "{left:?} is left");
    names
}

#[test]
fn a_signal_leaves_no_archive_half_taken_in() {
    // (it may come between two of them: not each time)
    for after in [0, 15, 40] {
        let folder = tempfile::tempdir().unwrap();
        let mut studio = Studio::with(folder.path(), TAKES_IN, &[]);
        supervised::appears(&folder.path().join("goes"));
        std::thread::sleep(Duration::from_millis(after));
        kill_process(Pid::from_child(&studio.0), Signal::TERM).unwrap();
        assert_eq!(studio.end().signal(), Some(Signal::TERM.as_raw()));
        assert_eq!(whole(folder.path()).len(), FILES);
    }
}

#[test]
fn a_signal_leaves_no_study_half_saved() {
    for after in [0, 7, 20] {
        let folder = tempfile::tempdir().unwrap();
        let mut studio = Studio::with(folder.path(), SAVES, &[]);
        supervised::appears(&folder.path().join("goes"));
        std::thread::sleep(Duration::from_millis(after));
        kill_process(Pid::from_child(&studio.0), Signal::TERM).unwrap();
        assert_eq!(studio.end().signal(), Some(Signal::TERM.as_raw()));
        assert_eq!(whole(folder.path()).len(), 2);
        let into = folder.path().join("into");
        let [study, scene] =
            ["study.json", "scene.json"].map(|name| std::fs::read(into.join(name)).unwrap());
        assert_eq!(study.len(), 20 * FILE);
        assert!(study == scene, "the study is saved without its scene");
    }
}

/// On Linux alone: what was ignored at the start is read from `/proc`, which the other systems do
/// not have, and Studio is ended there by such a signal too (an open item of the rulings).
#[cfg(target_os = "linux")]
#[test]
fn a_signal_that_was_ignored_at_the_start_stays_ignored() {
    let folder = tempfile::tempdir().unwrap();
    let mut studio = Studio::with(folder.path(), "run", &["INT", "HUP"]);
    supervised::appears(&folder.path().join("pids"));
    let pids = std::fs::read_to_string(folder.path().join("pids")).unwrap();
    let simulator: i32 = pids.split(' ').next().unwrap().parse().unwrap();
    let of_studio = Pid::from_child(&studio.0);
    for signal in [Signal::INT, Signal::HUP] {
        kill_process(of_studio, signal).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(studio.0.try_wait().unwrap(), None, "{signal:?} ends it");
        assert!(test_kill_process(Pid::from_raw(simulator).unwrap()).is_ok());
    }
    // the others end it as ever
    kill_process(of_studio, Signal::TERM).unwrap();
    assert_eq!(studio.end().signal(), Some(Signal::TERM.as_raw()));
    nothing_is_left_of(simulator);
}

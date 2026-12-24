//! A signal to Studio: what it started ends with it, and it ends as one that was ended by the
//! signal. Each test sends its signal to one process, a child it started itself: this test binary
//! again, in the place of Studio without its window.
#![cfg(unix)]

#[path = "../../voxstrata-compute/tests/supervised/mod.rs"]
mod supervised;

use std::os::unix::process::ExitStatusExt;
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
use voxstrata_studio::signals;

/// Names the folder of the child that stands for Studio.
const FOLDER: &str = "VOXSTRATA_TEST_SIGNALS";

/// Studio without its window: it watches for signals as `main` does, runs a study, and waits.
/// Alone it does nothing.
#[test]
fn studio_without_its_window() {
    let Some(folder) = std::env::var_os(FOLDER).map(std::path::PathBuf::from) else {
        return;
    };
    signals::watch().expect("the signals are watched");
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
    fn start(folder: &std::path::Path) -> Studio {
        let here = std::env::current_exe().unwrap();
        let studio = Command::new(here)
            .args(["--exact", "studio_without_its_window", "--nocapture"])
            .env(FOLDER, folder)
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

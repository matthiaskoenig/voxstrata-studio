//! The end of Studio: every process it started is stopped. Alone in its file, because it stops
//! those of every test in the same process and lets no other start.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use serde_json::json;
use supervised::*;
use voxstrata_compute::process::{Ended, StartError, finish};
use voxstrata_compute::run::local::LocalRunner;
use voxstrata_compute::run::{
    Device, LocalOptions, RunEnd, RunEvent, RunRequest, RunState, Runner, TargetOptions,
};
use voxstrata_devhost::fakes;

#[test]
fn finish_ends_every_process_of_studio() {
    let lives = 90_000;
    let never = Duration::from_secs(100);
    let scripts = [
        (json!({"lines": ["{pid}"], "step_ms": lives}), never),
        (
            json!({"lines": ["{pid} {child}"], "child": true, "step_ms": lives}),
            never,
        ),
        (
            json!({"lines": ["{pid}"], "step_ms": lives, "ignore_sigterm": true}),
            Duration::from_millis(300),
        ),
    ];
    let mut running: Vec<Watched> = scripts
        .iter()
        .map(|(script, kill_after)| Watched::fake(script, *kill_after))
        .collect();
    let mut groups: Vec<i32> = running.iter_mut().map(|p| p.numbers()[0]).collect();
    // one that ended before
    let mut ended = Watched::fake(&json!({"exit": 2}), never);
    assert_eq!(ended.end(), Ended::Code(2));
    // and one let go of, which has not ended yet
    let (script, kill_after) = &scripts[2];
    let mut dropped = Watched::fake(script, *kill_after);
    groups.push(dropped.numbers()[0]);
    drop(dropped);

    // and a run of a study
    let dir = tempfile::tempdir().unwrap();
    let script = json!({"lines": ["{pid}"], "step_ms": lives});
    let request = RunRequest {
        name: "study".into(),
        study: json!({"scene": "scene.json"}),
        scene: json!({}),
        files: Vec::new(),
        options: TargetOptions::Local(LocalOptions {
            simulator: fakes::simulator(&script, dir.path()),
            runs: dir.path().join("runs"),
            engine: None,
            voxel_um: None,
            threads: None,
            device: Device::Auto,
        }),
    };
    let (wake, woken) = channel();
    let mut runner = LocalRunner::new(Arc::new(move || {
        let _ = wake.send(());
    }));
    runner.start(request.clone());
    let told = told_until(
        &mut runner,
        &woken,
        |e| matches!(e, RunEvent::Log(line) if line.parse::<i32>().is_ok()),
    );
    let Some(RunEvent::Log(pid)) = told.last() else {
        unreachable!()
    };
    groups.push(pid.parse().unwrap());

    // called from two threads at once, as the window's end and the watchdog may
    let finished = finishing(2);
    finished.recv_timeout(BOUND).expect("the first returns");

    // all have ended when the first of the two returns, not only been asked to
    for process in &running {
        assert!(!process.process.running());
    }
    finished.recv_timeout(BOUND).expect("the second returns");
    for process in &mut running {
        assert_eq!(process.end(), Ended::Stopped);
    }
    #[cfg(unix)]
    for group in groups {
        nothing_is_left_of(group);
    }
    // a start on another thread that comes too late would leave its process behind
    let late = Watched::try_start(launch(std::env::current_exe().unwrap(), &["--list"]));
    assert!(matches!(late, Err(StartError::Closing)));
    // the run was stopped too, and the next is before it has a process
    let stopped = RunEvent::Ended(RunEnd::Stopped);
    told_until(&mut runner, &woken, |e| *e == stopped);
    runner.start(request);
    let told = told_until(&mut runner, &woken, |e| *e == stopped);
    assert!(!told.contains(&RunEvent::State(RunState::Running)));
    // and with nothing left it returns, however often it is called
    let again = finishing(1);
    again.recv_timeout(BOUND).expect("a later one returns");
}

/// What `runner` tells up to the event that is `last`, waited for by its wakes.
fn told_until(
    runner: &mut LocalRunner,
    woken: &Receiver<()>,
    last: impl Fn(&RunEvent) -> bool,
) -> Vec<RunEvent> {
    let mut told = Vec::new();
    loop {
        told.extend(runner.take());
        if let Some(at) = told.iter().position(&last) {
            told.truncate(at + 1);
            return told;
        }
        let woken = woken.recv_timeout(BOUND);
        assert!(woken.is_ok(), "it did not come: {told:?}");
    }
}

/// Call `finish` on `threads` threads at once: a message as each returns. (On threads of their
/// own, so that one which never returns fails the test instead of holding it.)
fn finishing(threads: usize) -> Receiver<()> {
    let (done, finished) = channel();
    let together = Arc::new(Barrier::new(threads));
    for _ in 0..threads {
        let (done, together) = (done.clone(), together.clone());
        std::thread::spawn(move || {
            together.wait();
            finish();
            let _ = done.send(());
        });
    }
    finished
}

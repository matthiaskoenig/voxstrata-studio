//! The end of Studio: every process it started is stopped. Alone in its file, because it stops
//! those of every test in the same process and lets no other start.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use serde_json::json;
use supervised::*;
use voxstrata_compute::mesh::{MeshEvent, MeshRun};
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
    let mut told = Vec::new();
    let pid = |events: &[RunEvent]| {
        events.iter().find_map(|e| match e {
            RunEvent::Log(line) => line.parse::<i32>().ok(),
            _ => None,
        })
    };
    told_until(&mut runner, &woken, &mut told, "its number", |events| {
        pid(events).is_some()
    });
    groups.push(pid(&told).unwrap());

    // and the mesh of a scene
    let store = dir.path().join("runs/meshes");
    let (wake, built) = channel();
    let mesh = MeshRun::start(
        fakes::simulator(&script, dir.path()),
        json!({}),
        store.join("0".repeat(64)),
        Box::new(|_, _, _| Ok(())),
        Arc::new(move || {
            let _ = wake.send(());
        }),
    );
    built.recv_timeout(BOUND).expect("it says its number");
    match mesh.take().first() {
        Some(MeshEvent::Log(line)) => groups.push(line.parse().unwrap()),
        other => panic!("{other:?}"),
    }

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
    // the mesh was stopped, and nothing is left of it in the store
    voxstrata_compute::mesh::finish_within(BOUND);
    assert_eq!(std::fs::read_dir(&store).unwrap().count(), 0);
    built.recv_timeout(BOUND).expect("it tells its end");
    assert_eq!(mesh.take(), [MeshEvent::Stopped]);
    // the run was stopped too, and the next is before it has a process
    let stopped = |events: &[RunEvent]| events.last() == Some(&RunEvent::Ended(RunEnd::Stopped));
    told_until(&mut runner, &woken, &mut told, "its end", stopped);
    told.clear();
    runner.start(request);
    told_until(
        &mut runner,
        &woken,
        &mut told,
        "the end of the next",
        stopped,
    );
    assert!(!told.contains(&RunEvent::State(RunState::Running)));
    // and with nothing left it returns, however often it is called
    let again = finishing(1);
    again.recv_timeout(BOUND).expect("a later one returns");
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

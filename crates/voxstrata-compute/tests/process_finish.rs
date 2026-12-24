//! The end of Studio: every process it started is stopped. Alone in its file, because it stops
//! those of every test in the same process and lets no other start.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::time::Duration;

use serde_json::json;
use supervised::*;
use voxstrata_compute::process::{Ended, StartError, finish};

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

    // (on a thread, so that a finish which never returns fails the test)
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        finish();
        let _ = done.send(());
    });
    finished.recv_timeout(BOUND).expect("finish returns");

    // all have ended when it returns, not only been asked to
    for process in &running {
        assert!(!process.process.running());
    }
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
    // and with nothing left it returns
    finish();
}

//! The end of Studio while a mesh is built by a mesher that does not obey: it is killed, and its
//! folder is cleared before Studio is gone. Alone in its file, because no process starts in the test
//! binary afterwards.
#![cfg(unix)]

#[path = "../../voxstrata-compute/tests/supervised/mod.rs"]
mod supervised;

use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Instant;

use serde_json::json;
use supervised::{BOUND, nothing_is_left_of};
use voxstrata_compute::mesh::{MeshEvent, MeshRun};
use voxstrata_devhost::fakes;
use voxstrata_studio::ending::{WRITES_WITHIN, finish};

#[test]
fn a_deaf_mesher_leaves_nothing_as_studio_ends() {
    let dir = tempfile::tempdir().unwrap();
    let script = json!({"lines": ["{pid}"], "step_ms": 90_000, "ignore_sigterm": true});
    let store = dir.path().join("runs/meshes");
    let (wake, woken) = channel();
    let mesh = MeshRun::start(
        fakes::simulator(&script, dir.path()),
        json!({}),
        store.join("0".repeat(64)),
        Box::new(|_, _, _| Ok(())),
        Arc::new(move || {
            let _ = wake.send(());
        }),
    );
    woken.recv_timeout(BOUND).expect("it says its number");
    let Some(MeshEvent::Log(pid)) = mesh.take().into_iter().next() else {
        panic!("no number");
    };
    // (much of what its folder holds takes a while to remove)
    let folder = std::fs::read_dir(&store).unwrap();
    let folder = folder.map(|e| e.unwrap().path()).find(|p| p.is_dir());
    let many = folder.unwrap().join("many");
    std::fs::create_dir(&many).unwrap();
    for k in 0..20_000 {
        std::fs::write(many.join(k.to_string()), "").unwrap();
    }
    let began = Instant::now();
    finish();
    let took = began.elapsed();
    let left = std::fs::read_dir(&store).unwrap().count();
    assert_eq!(left, 0, "after {took:?}");
    assert!(took < WRITES_WITHIN, "{took:?}");
    nothing_is_left_of(pid.parse().unwrap());
}

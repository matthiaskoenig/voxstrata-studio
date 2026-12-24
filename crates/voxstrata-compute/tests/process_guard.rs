//! A panic that ends Studio stops its processes too: `main` holds a guard. Alone in its file,
//! because it lets no other process of the test binary start.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::sync::mpsc::channel;
use std::time::Duration;

use serde_json::json;
use supervised::*;
use voxstrata_compute::process::{Ended, FinishOnDrop};

#[test]
fn a_panic_past_the_guard_ends_every_process() {
    // it does not obey, so only a guard that waits for the kill leaves nothing
    let mut fake = Watched::fake(
        &json!({"lines": ["{pid}"], "step_ms": 90_000, "ignore_sigterm": true}),
        Duration::from_millis(200),
    );
    #[cfg_attr(not(unix), allow(unused_variables))]
    let group = fake.numbers()[0];
    let (done, unwound) = channel();
    std::thread::spawn(move || {
        let panicked = std::panic::catch_unwind(|| {
            let _finish = FinishOnDrop;
            // (without the message of a panic, which would look like a failure)
            std::panic::resume_unwind(Box::new("the window panicked"));
        });
        let _ = done.send(panicked.is_err());
    });
    assert!(unwound.recv_timeout(BOUND).expect("the guard lets go"));
    assert!(!fake.process.running(), "it runs on past the panic");
    assert_eq!(fake.end(), Ended::Stopped);
    #[cfg(unix)]
    nothing_is_left_of(group);
}

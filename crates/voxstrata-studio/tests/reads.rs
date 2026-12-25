//! Reads off the UI thread whose results come back in the order they were asked for.

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use voxstrata_studio::reads::InOrder;

#[test]
fn results_come_back_in_the_order_their_reads_were_asked_for() {
    let mut reads: InOrder<&'static str> = InOrder::default();
    // the first read waits until it is let go, the second and third end at once
    let (go, wait) = channel::<()>();
    reads.spawn(async move {
        let _ = wait.recv();
        "first"
    });
    reads.spawn(async { "second" });
    reads.spawn(async { "third" });
    assert_eq!(reads.in_flight(), 3);
    // the later ones are back, and wait for the first
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(300) {
        assert_eq!(reads.take(), Vec::<&str>::new());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(reads.in_flight(), 3);
    go.send(()).unwrap();
    let mut back = Vec::new();
    while back.len() < 3 {
        assert!(start.elapsed() < Duration::from_secs(20), "{back:?}");
        back.extend(reads.take());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(back, ["first", "second", "third"]);
    assert_eq!(reads.in_flight(), 0);
    // and on: one asked later comes back by itself
    reads.spawn(async { "fourth" });
    while reads.in_flight() > 0 {
        assert!(start.elapsed() < Duration::from_secs(20));
        back.extend(reads.take());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(back.last(), Some(&"fourth"));
}

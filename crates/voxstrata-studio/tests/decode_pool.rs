//! The book of a decode pool: a read goes to the least busy worker alive; the reads of a worker
//! which stopped fail at once and another is started in its place, until one place has stopped
//! too often in a row.

use voxstrata_studio::decode_pool::{Book, STARTS};

#[test]
fn a_read_goes_to_the_least_busy_worker() {
    let mut book = Book::new(3);
    let a = book.ask().expect("a worker");
    let b = book.ask().expect("a worker");
    let c = book.ask().expect("a worker");
    let mut members = [a.1, b.1, c.1];
    members.sort_unstable();
    assert_eq!(members, [0, 1, 2], "each worker one read");
    assert_eq!(book.answered(b.0), Some(b.1));
    let d = book.ask().expect("a worker");
    assert_eq!(d.1, b.1, "the worker which answered is the least busy");
    assert_ne!(d.0, b.0, "each read its own number");
    assert_eq!(book.answered(b.0), None, "answered once");
}

#[test]
fn the_reads_of_a_worker_which_stopped_fail_at_once_and_another_is_started() {
    let mut book = Book::new(2);
    let reads: Vec<(u32, usize)> = (0..6).map(|_| book.ask().expect("a worker")).collect();
    let of_first: Vec<u32> = reads.iter().filter(|r| r.1 == 0).map(|r| r.0).collect();
    assert_eq!(of_first.len(), 3);
    let stopped = book.stopped(0);
    let mut failed = stopped.failed.clone();
    failed.sort_unstable();
    assert_eq!(
        failed, of_first,
        "the reads of the worker which stopped, no other"
    );
    assert!(stopped.start, "another worker is started in its place");
    // its answers, should one still come, are of no read
    assert_eq!(book.answered(of_first[0]), None);
    // the new worker, with nothing asked, is the least busy
    assert_eq!(book.ask().expect("a worker").1, 0);
    // the other's reads wait on
    let other = reads
        .iter()
        .find(|r| r.1 == 1)
        .expect("a read of the other");
    assert_eq!(book.answered(other.0), Some(1));
}

#[test]
fn a_place_which_stops_again_and_again_is_given_up_and_the_others_read_on() {
    let mut book = Book::new(2);
    for n in 1..STARTS {
        assert!(book.stopped(0).start, "start {n} of {STARTS}");
    }
    let last = book.stopped(0);
    assert!(!last.start, "started {STARTS} times in a row: given up");
    for _ in 0..4 {
        assert_eq!(book.ask().expect("a worker").1, 1, "the worker alive reads");
    }
    assert!(!book.stopped(1).failed.is_empty());
    // (an answer between two stops says the place works: it is counted anew)
    let mut book = Book::new(1);
    for _ in 0..3 * STARTS {
        let (id, member) = book.ask().expect("a worker");
        assert_eq!(book.answered(id), Some(member));
        assert!(
            book.stopped(0).start,
            "a worker which answered is started again"
        );
    }
}

#[test]
fn a_pool_of_no_worker_alive_reads_nothing() {
    let mut book = Book::new(1);
    for _ in 0..STARTS {
        book.stopped(0);
    }
    assert_eq!(book.ask(), None);
    assert_eq!(Book::new(0).ask(), None);
    // a worker which could not be started is not alive either
    let mut book = Book::new(2);
    book.not_started(1);
    assert_eq!(book.ask().expect("a worker").1, 0);
    assert_eq!(book.ask().expect("a worker").1, 0);
}

//! The brick scheduler: the latest wishes win, visible bricks first, a read that hangs or fails
//! comes back later and is named once it failed for good.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use voxstrata_data::DataError;
use voxstrata_data::schedule::{Clock, Priority, Request, Scheduler};
use voxstrata_render::volume::BrickKey;

/// A clock the test moves.
#[derive(Clone, Default)]
struct Manual(Arc<AtomicU64>);

impl Manual {
    fn advance(&self, seconds: f64) {
        self.0.fetch_add((seconds * 1e9) as u64, Ordering::SeqCst);
    }
    fn clock(&self) -> Clock {
        let at = self.0.clone();
        Arc::new(move || Duration::from_nanos(at.load(Ordering::SeqCst)))
    }
}

fn key(time: u32, x: u32) -> BrickKey {
    BrickKey {
        time,
        level: 0,
        brick: [x, 0, 0],
    }
}

fn request(time: u32, x: u32, priority: Priority) -> Request {
    Request {
        key: key(time, x),
        source: 7,
        priority,
    }
}

/// Room for `n` bricks of 64^3 float32 in flight.
fn bytes(n: usize) -> usize {
    n * 64 * 64 * 64 * 4
}

fn drain(s: &mut Scheduler) -> Vec<BrickKey> {
    std::iter::from_fn(|| s.next()).map(|r| r.key).collect()
}

fn failure() -> DataError {
    DataError::Store {
        what: "brick".to_owned(),
        message: "HTTP 503".to_owned(),
    }
}

#[test]
fn stale_requests_are_cancelled_when_the_view_moves() {
    let clock = Manual::default();
    let mut s = Scheduler::with_clock(bytes(16), Duration::from_secs(30), clock.clock());
    s.submit(
        1,
        (0..3).map(|x| request(0, x, Priority::Visible)).collect(),
    );
    s.submit(
        2,
        (10..12).map(|x| request(0, x, Priority::Visible)).collect(),
    );
    assert_eq!(drain(&mut s), [key(0, 10), key(0, 11)]);
    assert_eq!(s.cancelled(), 3);
    // a wish already being read is not cancelled nor asked for again
    s.submit(
        3,
        vec![
            request(0, 10, Priority::Visible),
            request(0, 12, Priority::Visible),
        ],
    );
    assert_eq!(drain(&mut s), [key(0, 12)]);
    assert_eq!(s.cancelled(), 3);
    assert_eq!(s.in_flight(), 3);
}

#[test]
fn visible_bricks_come_before_prefetch() {
    let clock = Manual::default();
    let mut s = Scheduler::with_clock(bytes(16), Duration::from_secs(30), clock.clock());
    s.submit(
        1,
        vec![
            request(3, 0, Priority::Prefetch(2)),
            request(2, 0, Priority::Prefetch(1)),
            request(0, 1, Priority::NearFocus),
            request(0, 0, Priority::Visible),
            request(0, 2, Priority::Visible),
        ],
    );
    assert_eq!(
        drain(&mut s),
        [key(0, 0), key(0, 2), key(0, 1), key(2, 0), key(3, 0)]
    );
    assert!(Priority::Visible < Priority::NearFocus);
    assert!(Priority::NearFocus < Priority::Prefetch(0));
    assert!(Priority::Prefetch(1) < Priority::Prefetch(2));
}

#[test]
fn the_bytes_in_flight_bound_the_reads() {
    let clock = Manual::default();
    let mut s = Scheduler::with_clock(bytes(2), Duration::from_secs(30), clock.clock());
    s.submit(
        1,
        (0..5).map(|x| request(0, x, Priority::Visible)).collect(),
    );
    assert_eq!(drain(&mut s), [key(0, 0), key(0, 1)]);
    s.done(7, key(0, 0), Ok(()));
    assert_eq!(drain(&mut s), [key(0, 2)]);
    assert_eq!(s.pending(), 4, "two in flight, two waiting");
}

#[test]
fn a_hung_read_ends_with_the_store_timeout() {
    let clock = Manual::default();
    let mut s = Scheduler::with_clock(bytes(1), Duration::from_millis(50), clock.clock());
    s.submit(
        1,
        vec![
            request(0, 0, Priority::Visible),
            request(0, 1, Priority::Visible),
        ],
    );
    assert_eq!(drain(&mut s), [key(0, 0)]);
    // the store never answers: after its timeout the read counts as failed, and frees its room
    clock.advance(0.06);
    assert_eq!(drain(&mut s), [key(0, 1)]);
    s.done(7, key(0, 1), Ok(()));
    // retried half a second after it failed
    clock.advance(0.3);
    assert_eq!(drain(&mut s), []);
    clock.advance(0.25);
    assert_eq!(drain(&mut s), [key(0, 0)]);
    // the late answer of the hung read is taken without harm
    s.done(7, key(0, 0), Ok(()));
    assert!(s.failed().is_empty());
}

#[test]
fn a_failing_brick_comes_back_after_half_a_second_one_and_two_then_is_named() {
    let clock = Manual::default();
    let mut s = Scheduler::with_clock(bytes(4), Duration::from_secs(30), clock.clock());
    let wish = vec![request(0, 0, Priority::Visible)];
    s.submit(1, wish.clone());
    for wait in [0.5, 1.0, 2.0] {
        assert_eq!(drain(&mut s), [key(0, 0)]);
        s.done(7, key(0, 0), Err(failure()));
        s.submit(2, wish.clone());
        clock.advance(wait - 0.01);
        assert_eq!(drain(&mut s), [], "not before {wait} s");
        clock.advance(0.02);
    }
    assert_eq!(drain(&mut s), [key(0, 0)]);
    s.done(7, key(0, 0), Err(failure()));
    s.submit(3, wish);
    clock.advance(10.0);
    assert_eq!(drain(&mut s), [], "failed for good");
    let failed = s.failed();
    assert_eq!(failed.len(), 1);
    assert_eq!((failed[0].0, failed[0].1), (7, key(0, 0)));
    assert!(
        failed[0].2.to_string().contains("HTTP 503"),
        "{}",
        failed[0].2
    );
    // asked to try again (the store grew, the user asked): it is read again
    s.retry_failed();
    s.submit(4, vec![request(0, 0, Priority::Visible)]);
    assert_eq!(drain(&mut s), [key(0, 0)]);
}

#[test]
fn a_brick_read_is_not_asked_for_again_before_it_was_delivered() {
    let clock = Manual::default();
    let mut s = Scheduler::with_clock(bytes(4), Duration::from_secs(30), clock.clock());
    s.submit(1, vec![request(0, 0, Priority::Visible)]);
    assert_eq!(drain(&mut s), [key(0, 0)]);
    s.done(7, key(0, 0), Ok(()));
    // the frame that wishes it again has not received it yet
    s.submit(2, vec![request(0, 0, Priority::Visible)]);
    assert_eq!(drain(&mut s), []);
    // once delivered, a wish for it is a new read (it was evicted, say)
    s.delivered(7, key(0, 0));
    s.submit(3, vec![request(0, 0, Priority::Visible)]);
    assert_eq!(drain(&mut s), [key(0, 0)]);
}

#[test]
fn a_scheduler_of_reads_not_bricks_has_its_slots_as_given() {
    // the slides' tiles: so many reads at once, whatever a read's size
    let s = Scheduler::with_slots(6, Duration::from_secs(1));
    assert_eq!(s.slots(), 6);
    assert_eq!(Scheduler::with_slots(0, Duration::from_secs(1)).slots(), 1);
}

#[test]
fn a_brick_refused_fails_for_good_at_once_and_is_not_read_again() {
    let clock = Manual::default();
    let mut s = Scheduler::with_clock(bytes(4), Duration::from_secs(10), clock.clock());
    s.submit(1, vec![request(0, 1, Priority::Visible)]);
    assert_eq!(drain(&mut s), vec![key(0, 1)]);
    s.done(7, key(0, 1), Ok(()));
    s.delivered(7, key(0, 1));
    // read, but not of its size: refused, not asked for again
    s.refuse(7, key(0, 1), failure());
    assert_eq!(s.failed().len(), 1);
    clock.advance(10.0);
    s.submit(2, vec![request(0, 1, Priority::Visible)]);
    assert!(drain(&mut s).is_empty());
    // asked for again once the failed are
    s.retry_failed();
    s.submit(3, vec![request(0, 1, Priority::Visible)]);
    assert_eq!(drain(&mut s), vec![key(0, 1)]);
}

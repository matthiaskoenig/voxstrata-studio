//! Which bricks are read next: the wishes of the latest frame replace the last frame's (latest
//! wins: a view that moved does not wait for the bricks of where it was), visible bricks before
//! those near the focus before those prefetched, within a budget of bytes in flight. A read that
//! does not end within the store's timeout counts as failed; a failed brick comes back after
//! 0.5 s, 1 s and 2 s, and is then named in [`Scheduler::failed`] and not asked for again until
//! [`Scheduler::retry_failed`].
//!
//! The scheduler only decides: the reads run on the loader's threads natively and on the page's
//! event loop in the browser, both taking [`Scheduler::next`] and answering with
//! [`Scheduler::done`].

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use voxstrata_render::volume::{BRICK, BrickKey};

use crate::DataError;

/// The source a brick is read from (a volume of the window).
pub type SourceId = u64;

/// The time since some fixed moment: the scheduler's clock.
pub type Clock = Arc<dyn Fn() -> Duration + Send + Sync>;

/// How much a brick is needed, the most needed first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    /// Drawn in a view now.
    Visible,
    /// Near what a view shows (the next finer level, the neighbours of the slice).
    NearFocus,
    /// For a time ahead of playback: the times nearer first.
    Prefetch(u8),
}

/// A brick wished for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Request {
    /// The brick.
    pub key: BrickKey,
    /// Its source.
    pub source: SourceId,
    /// How much it is needed.
    pub priority: Priority,
}

/// The bytes of one brick in flight (float32 texels).
const BRICK_BYTES: usize = (BRICK * BRICK * BRICK) as usize * 4;

/// The waits before a failed brick is asked for again; one failure more and it failed for good.
const BACKOFF: [f64; 3] = [0.5, 1.0, 2.0];

/// A brick of a source.
type Id = (SourceId, BrickKey);

/// A brick that failed and waits to be read again.
struct Backoff {
    failures: usize,
    retry_at: Duration,
}

/// The brick scheduler of a window.
pub struct Scheduler {
    clock: Clock,
    timeout: Duration,
    slots: usize,
    frame: u64,
    /// The wishes of the latest frame not taken yet, most needed first.
    queue: Vec<Request>,
    /// The reads under way, with when they started.
    in_flight: HashMap<Id, Duration>,
    backoff: HashMap<Id, Backoff>,
    /// The bricks that failed for good, with why.
    failed: HashMap<Id, DataError>,
    /// The bricks read and not delivered to the frame yet: not asked for again meanwhile.
    arrived: HashSet<Id>,
    cancelled: usize,
}

/// The clock of the system (monotonic; the page's in the browser).
fn system_clock() -> Clock {
    let start = web_time::Instant::now();
    Arc::new(move || start.elapsed())
}

impl Scheduler {
    /// A scheduler with `bytes_in_flight` of bricks read at once (at least one brick), a read
    /// not done within `timeout` counting as failed.
    pub fn new(bytes_in_flight: usize, timeout: Duration) -> Scheduler {
        Scheduler::with_clock(bytes_in_flight, timeout, system_clock())
    }

    /// A scheduler of `slots` reads at once (at least one), whatever a read's size (a slide's
    /// tiles), a read not done within `timeout` counting as failed.
    pub fn with_slots(slots: usize, timeout: Duration) -> Scheduler {
        Scheduler::of(slots, timeout, system_clock())
    }

    /// [`Scheduler::new`] on `clock`.
    pub fn with_clock(bytes_in_flight: usize, timeout: Duration, clock: Clock) -> Scheduler {
        Scheduler::of(bytes_in_flight / BRICK_BYTES, timeout, clock)
    }

    /// A scheduler of `slots` reads at once (at least one) on `clock`.
    fn of(slots: usize, timeout: Duration, clock: Clock) -> Scheduler {
        Scheduler {
            clock,
            timeout,
            slots: slots.max(1),
            frame: 0,
            queue: Vec::new(),
            in_flight: HashMap::new(),
            backoff: HashMap::new(),
            failed: HashMap::new(),
            arrived: HashSet::new(),
            cancelled: 0,
        }
    }

    /// The bricks read at once.
    pub fn slots(&self) -> usize {
        self.slots
    }

    /// The wishes of frame `frame`, replacing the last frame's: the wishes not taken yet that
    /// are not wished again are cancelled. A brick being read or failed for good is not asked for
    /// again.
    pub fn submit(&mut self, frame: u64, requests: Vec<Request>) {
        self.frame = self.frame.max(frame);
        let mut seen: HashSet<Id> = HashSet::new();
        let mut queue: Vec<Request> = requests
            .into_iter()
            .filter(|r| {
                let id = (r.source, r.key);
                seen.insert(id)
                    && !self.in_flight.contains_key(&id)
                    && !self.failed.contains_key(&id)
                    && !self.arrived.contains(&id)
            })
            .collect();
        queue.sort_by_key(|r| r.priority);
        self.cancelled += self
            .queue
            .iter()
            .filter(|r| !seen.contains(&(r.source, r.key)))
            .count();
        self.queue = queue;
    }

    /// The reads that took longer than the timeout count as failed.
    fn expire(&mut self) {
        let now = (self.clock)();
        let late: Vec<Id> = self
            .in_flight
            .iter()
            .filter(|&(_, &start)| now.saturating_sub(start) >= self.timeout)
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            self.in_flight.remove(&id);
            let message = format!("no answer within {:.0?}", self.timeout);
            self.fail(
                id,
                DataError::Store {
                    what: format!("brick {:?}", id.1),
                    message,
                },
            );
        }
    }

    /// Brick `id` failed: back in the queue after its wait, or failed for good.
    fn fail(&mut self, id: Id, why: DataError) {
        let now = (self.clock)();
        let failures = self.backoff.get(&id).map_or(0, |b| b.failures) + 1;
        match BACKOFF.get(failures - 1) {
            Some(&wait) => {
                self.backoff.insert(
                    id,
                    Backoff {
                        failures,
                        retry_at: now + Duration::from_secs_f64(wait),
                    },
                );
                // wished again until the next frame says otherwise
                if !self.queue.iter().any(|r| (r.source, r.key) == id) {
                    let request = Request {
                        key: id.1,
                        source: id.0,
                        priority: Priority::Visible,
                    };
                    let at = self
                        .queue
                        .partition_point(|r| r.priority <= request.priority);
                    self.queue.insert(at, request);
                }
            }
            None => {
                self.backoff.remove(&id);
                self.queue.retain(|r| (r.source, r.key) != id);
                self.failed.insert(id, why);
            }
        }
    }

    /// The most needed brick to read now, if a read may start: none while the bytes in flight
    /// are spent, or where every wish waits after a failure.
    // not an iterator: a `None` now is not the end (a read ends, a retry falls due)
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<Request> {
        self.expire();
        if self.in_flight.len() >= self.slots {
            return None;
        }
        let now = (self.clock)();
        let at = self.queue.iter().position(|r| {
            self.backoff
                .get(&(r.source, r.key))
                .is_none_or(|b| b.retry_at <= now)
        })?;
        let request = self.queue.remove(at);
        self.in_flight.insert((request.source, request.key), now);
        Some(request)
    }

    /// The read of brick `key` of `source` ended. A failure counts towards its retries; an
    /// answer after the read timed out is taken (a success ends its retries).
    pub fn done(&mut self, source: SourceId, key: BrickKey, result: Result<(), DataError>) {
        let id = (source, key);
        let was_in_flight = self.in_flight.remove(&id).is_some();
        match result {
            Ok(()) => {
                self.backoff.remove(&id);
                self.failed.remove(&id);
                self.queue.retain(|r| (r.source, r.key) != id);
                self.arrived.insert(id);
            }
            Err(e) if was_in_flight => self.fail(id, e),
            // the read had timed out and counted as failed already
            Err(_) => {}
        }
    }

    /// Brick `key` of `source`, read, could not be used (it is not what its source says it
    /// is): it failed for good at once, for `why`, a read again giving the same.
    pub fn refuse(&mut self, source: SourceId, key: BrickKey, why: DataError) {
        let id = (source, key);
        self.in_flight.remove(&id);
        self.arrived.remove(&id);
        self.backoff.remove(&id);
        self.queue.retain(|r| (r.source, r.key) != id);
        self.failed.insert(id, why);
    }

    /// Brick `key` of `source`, read, reached the frame: a later wish for it is a new read.
    pub fn delivered(&mut self, source: SourceId, key: BrickKey) {
        self.arrived.remove(&(source, key));
    }

    /// The bricks that failed for good, with why (the last failure).
    pub fn failed(&self) -> Vec<(SourceId, BrickKey, DataError)> {
        let mut out: Vec<(SourceId, BrickKey, DataError)> = self
            .failed
            .iter()
            .map(|(&(s, k), m)| (s, k, m.clone()))
            .collect();
        out.sort_by_key(|(s, k, _)| (*s, *k));
        out
    }

    /// Ask for the bricks that failed for good again (the store grew, the user asked).
    pub fn retry_failed(&mut self) {
        self.failed.clear();
        self.backoff.clear();
    }

    /// Forget everything of `source` (it was closed): its wishes, reads and failures.
    pub fn forget(&mut self, source: SourceId) {
        self.queue.retain(|r| r.source != source);
        self.in_flight.retain(|(s, _), _| *s != source);
        self.backoff.retain(|(s, _), _| *s != source);
        self.failed.retain(|(s, _), _| *s != source);
        self.arrived.retain(|(s, _)| *s != source);
    }

    /// The wishes dropped because a later frame did not wish them again.
    pub fn cancelled(&self) -> usize {
        self.cancelled
    }

    /// The reads under way.
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// The bricks wished for and not arrived: waiting (or waiting to be retried) and under way.
    pub fn pending(&self) -> usize {
        self.queue.len() + self.in_flight.len()
    }

    /// How long until the scheduler has something new to give without an answer: the next
    /// retry or timeout; none where nothing waits on the clock.
    pub fn next_due(&self) -> Option<Duration> {
        let now = (self.clock)();
        let retries = self
            .queue
            .iter()
            .filter_map(|r| self.backoff.get(&(r.source, r.key)))
            .map(|b| b.retry_at);
        let timeouts = self.in_flight.values().map(|&start| start + self.timeout);
        retries
            .chain(timeouts)
            .min()
            .map(|at| at.saturating_sub(now))
    }

    /// The latest frame whose wishes were submitted.
    pub fn frame(&self) -> u64 {
        self.frame
    }
}

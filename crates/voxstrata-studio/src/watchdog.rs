//! The watchdog of `--screenshot` and `--bench`: it gives up on a window which shows no sign of
//! life, which the window itself cannot tell (it runs only when drawn). A hidden window, or one
//! on a locked screen, is not drawn at all.
//!
//! The window says what keeps it busy when it is drawn but does not settle in time
//! ([`crate::StudioApp::settle_within`]). The watchdog covers the rest: a window which did not
//! open, and one which opened and then was not drawn. Its clock starts again at every sign of
//! life (the process's start, the window opened, a frame drawn), so it never ends a window
//! which is still drawn.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// How long past the wait the watchdog still waits: a single slow frame (or a wait of no time
/// at all) is not a window which is not drawn.
pub const GRACE: Duration = Duration::from_secs(5);

/// The signs of life of a window: when it opened, and when it last drew a frame.
#[derive(Debug)]
pub struct Pulse {
    /// The process's start: the first sign of life.
    start: Instant,
    /// The last sign of life, in ms since `start`.
    last_ms: AtomicU64,
    /// Whether the window opened.
    opened: AtomicBool,
}

/// What the watchdog found ([`Pulse::check`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    /// A sign of life came in time: look again after this long.
    Alive(Duration),
    /// No sign of life came in time.
    Stalled(Stalled),
}

/// How a window stalled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stalled {
    /// The window did not open: its data took too long.
    NotOpened,
    /// The window opened, and then no frame was drawn.
    NotDrawn,
}

impl Stalled {
    /// What happened and what to do, after a wait of `wait`; `lost` says what was not done
    /// ("so no picture was saved").
    pub fn said(self, wait: Duration, lost: &str) -> String {
        let s = wait.as_secs_f64();
        match self {
            Stalled::NotOpened => format!(
                "The window did not open for more than {s} s, {lost}: its data took too long \
                 to open. Check that the store answers, or wait longer with --wait."
            ),
            Stalled::NotDrawn => format!(
                "The window was not drawn for more than {s} s, {lost} (a hidden window, or one \
                 on a locked screen, is not drawn). Show the window or unlock the screen, then \
                 try again. --wait sets how long to wait."
            ),
        }
    }
}

impl Pulse {
    /// The pulse of a process which started at `start`.
    pub fn starting(start: Instant) -> Pulse {
        Pulse {
            start,
            last_ms: AtomicU64::new(0),
            opened: AtomicBool::new(false),
        }
    }

    /// The window opened at `now`.
    pub fn opened(&self, now: Instant) {
        self.opened.store(true, Ordering::SeqCst);
        self.beat(now);
    }

    /// A frame of the window was drawn at `now`.
    pub fn beat(&self, now: Instant) {
        let ms = now.saturating_duration_since(self.start).as_millis();
        self.last_ms
            .fetch_max(u64::try_from(ms).unwrap_or(u64::MAX), Ordering::SeqCst);
    }

    /// Whether a sign of life came within `wait` and `grace` before `now`.
    pub fn check(&self, now: Instant, wait: Duration, grace: Duration) -> Check {
        let within = wait.saturating_add(grace);
        let last = Duration::from_millis(self.last_ms.load(Ordering::SeqCst));
        let idle = now
            .saturating_duration_since(self.start)
            .saturating_sub(last);
        if idle < within {
            Check::Alive(within - idle)
        } else if self.opened.load(Ordering::SeqCst) {
            Check::Stalled(Stalled::NotDrawn)
        } else {
            Check::Stalled(Stalled::NotOpened)
        }
    }
}

/// Watch `pulse` from a thread of its own: once no sign of life came within `wait` and `grace`,
/// call `stalled` with what happened and what to do (`lost` says what was not done), and end.
pub fn watch(
    pulse: Arc<Pulse>,
    wait: Duration,
    grace: Duration,
    lost: &'static str,
    stalled: impl FnOnce(String) + Send + 'static,
) {
    std::thread::spawn(move || {
        loop {
            match pulse.check(Instant::now(), wait, grace) {
                // a wait without end is looked at again now and then
                Check::Alive(left) => std::thread::sleep(left.min(Duration::from_secs(60))),
                Check::Stalled(how) => return stalled(how.said(wait, lost)),
            }
        }
    });
}

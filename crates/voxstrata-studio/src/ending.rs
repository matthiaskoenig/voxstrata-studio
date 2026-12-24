//! How Studio ends: nothing it started outlives it, and no file is left half written.
//!
//! A window that closes waits for what it writes while it still draws. What is here is the net under
//! that, and all there is where no window is asked: a signal, a panic, a Studio that gives up.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long Studio waits for its files at its end: as long as for a program it started. A disk
/// that does not answer (of a server that is gone) does not keep it.
pub const WRITES_WITHIN: Duration = Duration::from_secs(10);

/// The writes under way.
struct Writes {
    going: usize,
    /// Whether Studio ends: no other begins then.
    ending: bool,
}

static WRITES: Mutex<Writes> = Mutex::new(Writes {
    going: 0,
    ending: false,
});

/// Told of each write that is done.
static DONE: Condvar = Condvar::new();

fn writes() -> MutexGuard<'static, Writes> {
    // (a thread that panicked with it changed one number, or did not)
    WRITES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Files being written that belong together: Studio does not end before this is dropped, but for
/// [`WRITES_WITHIN`].
#[must_use]
pub(crate) struct Writing(());

impl Writing {
    /// Begins to write; or says why not, in words that follow a colon.
    pub(crate) fn begin() -> Result<Writing, String> {
        let mut writes = writes();
        if writes.ending {
            return Err("Studio is closing".to_owned());
        }
        writes.going += 1;
        Ok(Writing(()))
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        writes().going -= 1;
        DONE.notify_all();
    }
}

/// Whether Studio ends: what takes long and can be taken back is taken back then.
pub(crate) fn begun() -> bool {
    writes().ending
}

/// Stops what Studio started and waits for its end, and for the files being written. No program
/// starts and no write begins from then on. It is called on each way out of Studio; with nothing
/// left it returns at once.
#[cfg(not(target_arch = "wasm32"))]
pub fn finish() {
    let ends = std::time::Instant::now() + WRITES_WITHIN;
    // (both at once: the files are written while the programs end)
    writes().ending = true;
    voxstrata_compute::process::finish();
    // (a mesh that was being made leaves nothing)
    let left = ends.saturating_duration_since(std::time::Instant::now());
    voxstrata_compute::mesh::finish_within(left);
    let mut writes = writes();
    while writes.going > 0 {
        let left = ends.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        let waited = DONE.wait_timeout(writes, left);
        writes = waited.unwrap_or_else(PoisonError::into_inner).0;
    }
}

/// Calls [`finish`] when it is dropped. `main` holds one, so a panic that unwinds it leaves
/// nothing behind either.
#[cfg(not(target_arch = "wasm32"))]
pub struct FinishOnDrop;

#[cfg(not(target_arch = "wasm32"))]
impl Drop for FinishOnDrop {
    fn drop(&mut self) {
        finish();
    }
}

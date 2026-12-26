//! How Studio ends: nothing it started outlives it, and no file is left half written.
//!
//! A window that closes waits for what it writes while it still draws. What is here is the net under
//! that, and all there is where no window is asked: a signal, a panic, a Studio that gives up.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// How long Studio waits for its files at its end: as long as for a program it started. A disk
/// that does not answer (of a server that is gone) does not keep it.
pub const WRITES_WITHIN: Duration = Duration::from_secs(10);

/// The least of that time that the files have to themselves, however long the programs took to
/// stop: a pair of files that is being put in place is not left in the middle for a program that
/// would not end.
pub const WRITES_OWN: Duration = Duration::from_secs(1);

/// The writes under way.
struct Writes {
    going: usize,
    /// Whether Studio ends: no other begins then.
    ending: bool,
}

/// The writes of a Studio, and the word of each that is done.
struct Net {
    writes: Mutex<Writes>,
    done: Condvar,
}

static NET: Net = Net::new();

impl Net {
    const fn new() -> Net {
        Net {
            writes: Mutex::new(Writes {
                going: 0,
                ending: false,
            }),
            done: Condvar::new(),
        }
    }

    fn writes(&self) -> MutexGuard<'_, Writes> {
        // (a thread that panicked with it changed one number, or did not)
        self.writes.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a write that begins; or says why it does not, in words that follow a colon.
    fn begin(&self) -> Result<(), String> {
        let mut writes = self.writes();
        if writes.ending {
            return Err("Studio is closing".to_owned());
        }
        writes.going += 1;
        Ok(())
    }

    fn end(&self) {
        self.writes().going -= 1;
        self.done.notify_all();
    }

    /// The end: no write begins from now on, `programs` stops what was started, `meshes` clears
    /// what was being made in the time it is given, and the writes under way are waited for. All
    /// of it within `within`, but that the meshes and the writes each have `own` at the least.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page ends with its tab")
    )]
    fn finish(
        &self,
        [within, own]: [Duration; 2],
        programs: impl FnOnce(),
        meshes: impl FnOnce(Duration),
    ) {
        let now = web_time::Instant::now;
        let ends = now() + within;
        // (both at once: the files are written while the programs end)
        self.writes().ending = true;
        programs();
        // (a mesh that was being made leaves nothing)
        meshes(ends.saturating_duration_since(now()).max(own));
        let ends = ends.max(now() + own);
        let mut writes = self.writes();
        while writes.going > 0 {
            let left = ends.saturating_duration_since(now());
            if left.is_zero() {
                break;
            }
            let waited = self.done.wait_timeout(writes, left);
            writes = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// Files being written that belong together: Studio does not end before this is dropped, but for
/// [`WRITES_WITHIN`].
#[must_use]
pub(crate) struct Writing(());

impl Writing {
    /// Begins to write; or says why not, in words that follow a colon.
    pub(crate) fn begin() -> Result<Writing, String> {
        NET.begin().map(|()| Writing(()))
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        NET.end();
    }
}

/// Whether Studio ends: what takes long and can be taken back is taken back then.
pub(crate) fn begun() -> bool {
    NET.writes().ending
}

/// Stops what Studio started and waits for its end, and for the files being written. No program
/// starts and no write begins from then on. It is called on each way out of Studio; with nothing
/// left it returns at once.
#[cfg(not(target_arch = "wasm32"))]
pub fn finish() {
    NET.finish(
        [WRITES_WITHIN, WRITES_OWN],
        voxstrata_compute::process::finish,
        voxstrata_compute::mesh::finish_within,
    );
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn the_files_have_time_of_their_own_where_the_programs_took_all_of_it() {
        // (a program that does not end is killed at the end of the time: a pair of files that is
        // being put in place then had none left, and was left in the middle)
        static NET: Net = Net::new();
        static WRITTEN: AtomicBool = AtomicBool::new(false);
        let (within, own) = (Duration::from_millis(50), Duration::from_secs(5));
        NET.begin().unwrap();
        let mut for_meshes = Duration::ZERO;
        let programs = || {
            // (the write goes on after the programs are gone)
            std::thread::sleep(within + Duration::from_millis(30));
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                WRITTEN.store(true, Ordering::SeqCst);
                NET.end();
            });
        };
        NET.finish([within, own], programs, |left| for_meshes = left);
        assert!(WRITTEN.load(Ordering::SeqCst), "the write was left");
        assert_eq!(for_meshes, own);
        assert_eq!(NET.begin(), Err("Studio is closing".to_owned()));
        // one that does not end is not waited for longer than that
        static HELD: Net = Net::new();
        HELD.begin().unwrap();
        let (within, own) = (Duration::from_millis(20), Duration::from_millis(60));
        let began = web_time::Instant::now();
        HELD.finish([within, own], || {}, |_| {});
        let took = began.elapsed();
        assert!(took >= own && took < Duration::from_secs(4), "{took:?}");
    }
}

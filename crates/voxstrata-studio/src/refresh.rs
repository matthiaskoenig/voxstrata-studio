//! Following a store still being written: its root read again every few seconds while times are
//! missing, and when asked (Refresh, or the server saying it grew); what it found, and why a
//! read failed, which the window shows over the views until a read succeeds.

use std::sync::Arc;
use std::time::Duration;

use voxstrata_io::result5::ResultStore;

use crate::reads::Reads;
use crate::ticker::Ticker;

/// How often a store still being written is read again.
pub const EVERY: Duration = Duration::from_secs(3);

/// What the window says over the views when a read of the store failed.
pub const FAILED: &str = "The store could not be read again";

/// The reads of a store's root.
pub struct StoreRefresh {
    every: Duration,
    ticker: Option<Ticker>,
    /// When (s, the window's clock) the next read is due.
    due: Option<f64>,
    asked: bool,
    /// The read running: the times written before it, and the store it reads.
    reads: Reads<(u32, Result<u32, String>)>,
    /// The store read (its identity): a read of another one is forgotten.
    store: Option<usize>,
    failed: Option<String>,
}

impl Default for StoreRefresh {
    fn default() -> Self {
        StoreRefresh {
            every: EVERY,
            ticker: None,
            due: None,
            asked: false,
            reads: Reads::default(),
            store: None,
            failed: None,
        }
    }
}

impl StoreRefresh {
    /// Read the store every `every` while it is written (tests: less than [`EVERY`]).
    pub fn set_every(&mut self, every: Duration) {
        self.every = every;
        self.ticker = None;
        self.due = None;
    }

    /// Read the store again at the next frame.
    pub fn ask(&mut self) {
        self.asked = true;
    }

    /// Whether a read is running.
    pub fn busy(&self) -> bool {
        self.reads.in_flight() > 0
    }

    /// Why the last read failed, until one succeeds.
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Read `store` again when due; the times written before and after a read which found more.
    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        store: Option<&Arc<ResultStore>>,
    ) -> Option<(u32, u32)> {
        let Some(store) = store else {
            *self = StoreRefresh {
                every: self.every,
                ..StoreRefresh::default()
            };
            return None;
        };
        let identity = Arc::as_ptr(store) as usize;
        if self.store != Some(identity) {
            self.store = Some(identity);
            self.failed = None;
            self.due = None;
        }
        let mut grew = None;
        for (before, result) in self.reads.take() {
            match result {
                Ok(after) => {
                    self.failed = None;
                    if after > before {
                        grew = Some((before, after));
                    }
                }
                Err(e) => self.failed = Some(e),
            }
        }
        let now = ctx.input(|i| i.time);
        let growing = store.written() < store.times();
        if growing {
            if self.ticker.is_none() {
                self.ticker = Some(Ticker::start(ctx, self.every));
            }
            let due = *self.due.get_or_insert(now + self.every.as_secs_f64());
            if now >= due {
                self.asked = true;
            }
        } else {
            self.ticker = None;
            self.due = None;
        }
        if self.asked && !self.busy() {
            self.asked = false;
            self.due = Some(now + self.every.as_secs_f64());
            let (store, before) = (store.clone(), store.written());
            self.reads.spawn(async move {
                let result = store.refresh().await.map_err(|e| e.to_string());
                (before, result.map(|_| store.written()))
            });
        }
        grew
    }
}

//! Following a store still being written: its root read again every few seconds while times are
//! missing, and when asked (Refresh, or the server saying it grew); what it found, and why a
//! read failed, which the window shows over the views until a read succeeds.

use std::sync::Arc;
use std::time::Duration;

use voxstrata_data::mesh::MeshSource;
use voxstrata_io::result5::ResultStore;

use crate::reads::Reads;
use crate::ticker::Ticker;

/// How often a store still being written is read again.
pub const EVERY: Duration = Duration::from_secs(3);

/// What the window says over the views when a read of the store failed.
pub const FAILED: &str = "The store could not be read again";

/// A store followed while it is written, of either kind.
#[derive(Clone)]
pub enum Followed {
    /// A store of voxels.
    Voxels(Arc<ResultStore>),
    /// A mesh store.
    Mesh(Arc<dyn MeshSource>),
}

impl Followed {
    /// The store's identity: a read of another one is forgotten.
    fn identity(&self) -> usize {
        match self {
            Followed::Voxels(s) => Arc::as_ptr(s) as usize,
            Followed::Mesh(s) => Arc::as_ptr(s) as *const () as usize,
        }
    }

    /// The times written.
    fn written(&self) -> u32 {
        match self {
            Followed::Voxels(s) => s.written(),
            Followed::Mesh(s) => s.written(),
        }
    }

    /// The times the run writes.
    fn times(&self) -> u32 {
        match self {
            Followed::Voxels(s) => s.times(),
            Followed::Mesh(s) => s.times().len() as u32,
        }
    }

    /// Read the store's root again.
    async fn refresh(&self) -> Result<(), String> {
        match self {
            Followed::Voxels(s) => s.refresh().await.map(|_| ()).map_err(|e| e.to_string()),
            Followed::Mesh(s) => s.refresh().await.map(|_| ()).map_err(|e| e.to_string()),
        }
    }
}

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

    /// Read `store` again when due at `now` (s); the times written before and after a read which
    /// found more.
    pub fn poll(
        &mut self,
        ctx: &egui::Context,
        store: Option<Followed>,
        now: f64,
    ) -> Option<(u32, u32)> {
        let Some(store) = store else {
            *self = StoreRefresh {
                every: self.every,
                ..StoreRefresh::default()
            };
            return None;
        };
        let identity = store.identity();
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
            let before = store.written();
            self.reads.spawn(async move {
                let result = store.refresh().await;
                (before, result.map(|()| store.written()))
            });
        }
        grew
    }
}

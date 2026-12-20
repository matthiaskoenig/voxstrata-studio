//! Reads the bricks of the window's sources off the UI thread, in the order of one
//! [`Scheduler`] for all of them (a source per variable shown, by its volume id): the latest
//! frame's wishes replace the last's, visible bricks first, a hung read ends with the store's
//! timeout and a failed one is asked for again later. Natively worker threads take
//! [`Scheduler::next`]; in the browser the reads are fetches on the page's event loop, as many at
//! once as the scheduler allows ([`IN_FLIGHT`]). Finished bricks wait for the next frame.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use voxstrata_data::DataError;
use voxstrata_data::schedule::{Request, Scheduler, SourceId};
use voxstrata_data::volume::BrickSource;
use voxstrata_render::volume::{BRICK, BrickKey};

/// The reads in flight at once in the browser.
#[cfg(target_arch = "wasm32")]
pub const IN_FLIGHT: usize = 8;

/// A read that has not ended after this long counts as failed (the HTTP store's own timeout).
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// The bytes of a brick read (float32 texels).
const BRICK_BYTES: usize = (BRICK * BRICK * BRICK) as usize * 4;

/// A brick of a source that arrived, or why it did not.
pub type Fetched = (SourceId, BrickKey, Result<Vec<f32>, String>);

struct Shared {
    scheduler: Scheduler,
    sources: HashMap<SourceId, Arc<dyn BrickSource>>,
    closed: bool,
}

/// The brick reader of the window's volume sources.
pub struct Loader {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    results: Receiver<Fetched>,
    frame: u64,
    #[cfg(target_arch = "wasm32")]
    sender: Sender<Fetched>,
}

/// Report the end of the read of `key` of `source` to the scheduler; the result for the frame.
fn finish(
    shared: &(Mutex<Shared>, Condvar),
    source: SourceId,
    key: BrickKey,
    result: Result<Vec<f32>, DataError>,
) -> Fetched {
    let (lock, ready) = shared;
    let mut s = lock.lock().expect("the scheduler lock");
    let fetched = match result {
        Ok(texels) => {
            s.scheduler.done(source, key, Ok(()));
            (source, key, Ok(texels))
        }
        Err(e) => {
            let message = e.to_string();
            s.scheduler.done(source, key, Err(e));
            (source, key, Err(message))
        }
    };
    // a slot is free
    ready.notify_one();
    fetched
}

impl Loader {
    /// A loader with `workers` threads (natively; in the browser [`IN_FLIGHT`] fetches at
    /// once), of no source yet.
    pub fn new(workers: usize) -> Loader {
        Loader::with_scheduler(
            workers,
            Scheduler::new(workers.max(1) * BRICK_BYTES, READ_TIMEOUT),
        )
    }

    /// A loader on `scheduler` (its bytes in flight set how many reads run at once).
    pub fn with_scheduler(workers: usize, scheduler: Scheduler) -> Loader {
        #[cfg(target_arch = "wasm32")]
        let scheduler = {
            let _ = workers;
            let mut s = scheduler;
            if s.slots() > IN_FLIGHT {
                s = Scheduler::new(IN_FLIGHT * BRICK_BYTES, READ_TIMEOUT);
            }
            s
        };
        let shared = Arc::new((
            Mutex::new(Shared {
                scheduler,
                sources: HashMap::new(),
                closed: false,
            }),
            Condvar::new(),
        ));
        let (sender, results) = channel::<Fetched>();
        #[cfg(not(target_arch = "wasm32"))]
        for i in 0..workers.max(1) {
            let shared = shared.clone();
            let sender: Sender<Fetched> = sender.clone();
            std::thread::Builder::new()
                .name(format!("brick-fetch-{i}"))
                .spawn(move || {
                    loop {
                        let (request, source) = {
                            let (lock, ready) = &*shared;
                            let mut s = lock.lock().expect("the scheduler lock");
                            loop {
                                if s.closed {
                                    return;
                                }
                                if let Some(r) = s.scheduler.next() {
                                    match s.sources.get(&r.source).cloned() {
                                        Some(source) => break (r, source),
                                        // a source closed since it was asked for
                                        None => {
                                            s.scheduler.done(
                                                r.source,
                                                r.key,
                                                Err(DataError::Metadata(
                                                    "the variable was closed".into(),
                                                )),
                                            );
                                            continue;
                                        }
                                    }
                                }
                                // a retry or a timeout may make a brick due without a notice
                                let wait = s
                                    .scheduler
                                    .next_due()
                                    .unwrap_or(Duration::from_millis(250))
                                    .clamp(Duration::from_millis(1), Duration::from_millis(250));
                                s = ready.wait_timeout(s, wait).expect("the scheduler lock").0;
                            }
                        };
                        let result = source.brick(request.key);
                        let fetched = finish(&shared, request.source, request.key, result);
                        if sender.send(fetched).is_err() {
                            return;
                        }
                    }
                })
                .expect("a fetch thread");
        }
        Loader {
            shared,
            results,
            frame: 0,
            #[cfg(target_arch = "wasm32")]
            sender,
        }
    }

    /// Read the bricks of `source` for requests of source id `id`.
    pub fn add_source(&self, id: SourceId, source: Arc<dyn BrickSource>) {
        self.shared
            .0
            .lock()
            .expect("the scheduler lock")
            .sources
            .insert(id, source);
    }

    /// Read no more of source `id`.
    pub fn remove_source(&self, id: SourceId) {
        self.shared
            .0
            .lock()
            .expect("the scheduler lock")
            .sources
            .remove(&id);
    }

    /// The wishes of this frame (most needed first within a priority), replacing the last
    /// frame's.
    pub fn request(&mut self, requests: Vec<Request>) {
        self.frame += 1;
        let (lock, ready) = &*self.shared;
        lock.lock()
            .expect("the scheduler lock")
            .scheduler
            .submit(self.frame, requests);
        ready.notify_all();
    }

    /// The bricks wished for and not arrived: waiting, waiting to be retried, being read.
    pub fn pending(&self) -> usize {
        self.shared
            .0
            .lock()
            .expect("the scheduler lock")
            .scheduler
            .pending()
    }

    /// The bricks that failed for good, of which source, with why.
    pub fn failed(&self) -> Vec<(SourceId, BrickKey, String)> {
        self.shared
            .0
            .lock()
            .expect("the scheduler lock")
            .scheduler
            .failed()
    }

    /// Ask for the bricks that failed for good again.
    pub fn retry_failed(&self) {
        let (lock, ready) = &*self.shared;
        lock.lock()
            .expect("the scheduler lock")
            .scheduler
            .retry_failed();
        ready.notify_all();
    }

    /// How long until a retry or a timeout is due (the window looks again then).
    pub fn next_due(&self) -> Option<Duration> {
        self.shared
            .0
            .lock()
            .expect("the scheduler lock")
            .scheduler
            .next_due()
    }

    /// The bricks that arrived since the last call (and, in the browser, the next reads
    /// started).
    pub fn poll(&self) -> Vec<Fetched> {
        #[cfg(target_arch = "wasm32")]
        {
            let requests: Vec<(Request, Option<Arc<dyn BrickSource>>)> = {
                let mut s = self.shared.0.lock().expect("the scheduler lock");
                let next: Vec<Request> = std::iter::from_fn(|| s.scheduler.next()).collect();
                next.into_iter()
                    .map(|r| {
                        let source = s.sources.get(&r.source).cloned();
                        (r, source)
                    })
                    .collect()
            };
            for (request, source) in requests {
                let (shared, sender) = (self.shared.clone(), self.sender.clone());
                let Some(source) = source else {
                    let _ = finish(
                        &shared,
                        request.source,
                        request.key,
                        Err(DataError::Metadata("the variable was closed".into())),
                    );
                    continue;
                };
                wasm_bindgen_futures::spawn_local(async move {
                    let result = source.brick_async(request.key).await;
                    let _ = sender.send(finish(&shared, request.source, request.key, result));
                });
            }
        }
        let fetched: Vec<Fetched> = self.results.try_iter().collect();
        if !fetched.is_empty() {
            let mut s = self.shared.0.lock().expect("the scheduler lock");
            for (source, key, _) in &fetched {
                s.scheduler.delivered(*source, *key);
            }
        }
        fetched
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.shared.0.lock().expect("the scheduler lock").closed = true;
        self.shared.1.notify_all();
    }
}

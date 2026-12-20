//! Reads bricks off the UI thread, in the order of the window's [`Scheduler`]: the latest
//! frame's wishes replace the last's, visible bricks first, a hung read ends with the store's
//! timeout and a failed one is asked for again later. Natively worker threads take
//! [`Scheduler::next`]; in the browser the reads are fetches on the page's event loop, as many at
//! once as the scheduler allows ([`IN_FLIGHT`]). Finished bricks wait for the next frame.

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

/// A brick that arrived, or why it did not.
pub type Fetched = (BrickKey, Result<Vec<f32>, String>);

struct Shared {
    scheduler: Scheduler,
    closed: bool,
}

/// The brick reader of one volume source.
pub struct Loader {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    results: Receiver<Fetched>,
    source_id: SourceId,
    frame: u64,
    #[cfg(target_arch = "wasm32")]
    source: Arc<dyn BrickSource>,
    #[cfg(target_arch = "wasm32")]
    sender: Sender<Fetched>,
}

/// The source id of every request of a loader (one source per loader).
const SOURCE: SourceId = 0;

/// Report the end of the read of `key` to the scheduler; the result for the frame.
fn finish(
    shared: &(Mutex<Shared>, Condvar),
    key: BrickKey,
    result: Result<Vec<f32>, DataError>,
) -> Fetched {
    let (lock, ready) = shared;
    let mut s = lock.lock().expect("the scheduler lock");
    let fetched = match result {
        Ok(texels) => {
            s.scheduler.done(SOURCE, key, Ok(()));
            (key, Ok(texels))
        }
        Err(e) => {
            let message = e.to_string();
            s.scheduler.done(SOURCE, key, Err(e));
            (key, Err(message))
        }
    };
    // a slot is free
    ready.notify_one();
    fetched
}

impl Loader {
    /// A loader of `source` with `workers` threads (natively; in the browser [`IN_FLIGHT`]
    /// fetches at once).
    pub fn new(source: Arc<dyn BrickSource>, workers: usize) -> Loader {
        Loader::with_scheduler(
            source,
            workers,
            Scheduler::new(workers.max(1) * BRICK_BYTES, READ_TIMEOUT),
        )
    }

    /// A loader on `scheduler` (its bytes in flight set how many reads run at once).
    pub fn with_scheduler(
        source: Arc<dyn BrickSource>,
        workers: usize,
        scheduler: Scheduler,
    ) -> Loader {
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
                closed: false,
            }),
            Condvar::new(),
        ));
        let (sender, results) = channel::<Fetched>();
        #[cfg(not(target_arch = "wasm32"))]
        for i in 0..workers.max(1) {
            let shared = shared.clone();
            let source = source.clone();
            let sender: Sender<Fetched> = sender.clone();
            std::thread::Builder::new()
                .name(format!("brick-fetch-{i}"))
                .spawn(move || {
                    loop {
                        let request = {
                            let (lock, ready) = &*shared;
                            let mut s = lock.lock().expect("the scheduler lock");
                            loop {
                                if s.closed {
                                    return;
                                }
                                if let Some(r) = s.scheduler.next() {
                                    break r;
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
                        let fetched = finish(&shared, request.key, result);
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
            source_id: SOURCE,
            frame: 0,
            #[cfg(target_arch = "wasm32")]
            source,
            #[cfg(target_arch = "wasm32")]
            sender,
        }
    }

    /// The wishes of this frame (most needed first within a priority), replacing the last
    /// frame's.
    pub fn request(&mut self, requests: Vec<Request>) {
        self.frame += 1;
        let requests = requests
            .into_iter()
            .map(|r| Request {
                source: self.source_id,
                ..r
            })
            .collect();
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

    /// The bricks that failed for good, with why.
    pub fn failed(&self) -> Vec<(BrickKey, String)> {
        self.shared
            .0
            .lock()
            .expect("the scheduler lock")
            .scheduler
            .failed()
            .into_iter()
            .map(|(_, key, why)| (key, why))
            .collect()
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
            let requests: Vec<Request> = {
                let mut s = self.shared.0.lock().expect("the scheduler lock");
                std::iter::from_fn(|| s.scheduler.next()).collect()
            };
            for request in requests {
                let (source, shared, sender) = (
                    self.source.clone(),
                    self.shared.clone(),
                    self.sender.clone(),
                );
                wasm_bindgen_futures::spawn_local(async move {
                    let result = source.brick_async(request.key).await;
                    let _ = sender.send(finish(&shared, request.key, result));
                });
            }
        }
        let fetched: Vec<Fetched> = self.results.try_iter().collect();
        if !fetched.is_empty() {
            let mut s = self.shared.0.lock().expect("the scheduler lock");
            for (key, _) in &fetched {
                s.scheduler.delivered(SOURCE, *key);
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

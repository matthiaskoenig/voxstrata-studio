//! Reads the bricks of the window's sources off the UI thread, in the order of one
//! [`Scheduler`] for all of them (a source per variable shown, by its volume id): the latest
//! frame's wishes replace the last's, visible bricks first, a hung read ends with the store's
//! timeout and a failed one is asked for again later. Natively worker threads take
//! [`Scheduler::next`]; in the browser the reads are fetches on the page's event loop, as many at
//! once as the scheduler allows ([`IN_FLIGHT`]), each in a decode worker where the page has
//! them ([`set_reader`]). Each brick's guide ([`Brick`]) is made where it is read (a fetch
//! thread, a decode worker, a mesh worker), so that the frame only copies it. Finished bricks
//! wait for the next frame.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use voxstrata_data::DataError;
use voxstrata_data::schedule::{Request, Scheduler, SourceId};
use voxstrata_data::volume::BrickSource;
use voxstrata_render::volume::{BRICK, Brick, BrickKey};

/// The reads in flight at once in the browser.
#[cfg(target_arch = "wasm32")]
pub const IN_FLIGHT: usize = 8;

/// A read that has not ended after this long counts as failed (the HTTP store's own timeout).
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// The bytes of a brick read (float32 texels).
const BRICK_BYTES: usize = (BRICK * BRICK * BRICK) as usize * 4;

/// A brick of a source that arrived, or why it did not.
pub type Fetched = (SourceId, BrickKey, Result<Brick, String>);

struct Shared {
    scheduler: Scheduler,
    sources: HashMap<SourceId, Arc<dyn BrickSource>>,
    /// Where another wasm instance reads the sources' bricks (the browser's decode workers).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    descs: HashMap<SourceId, crate::bridge::SourceDesc>,
    closed: bool,
}

/// Reads brick `key` of the source `desc` describes elsewhere: in a decode worker.
#[cfg(target_arch = "wasm32")]
pub type ReadFn =
    fn(
        &crate::bridge::SourceDesc,
        BrickKey,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Brick, DataError>>>>;

#[cfg(target_arch = "wasm32")]
thread_local! {
    static READER: std::cell::Cell<Option<ReadFn>> = const { std::cell::Cell::new(None) };
}

/// Read the bricks of the sources with a description through `read` (the page's decode
/// workers) rather than on this thread.
#[cfg(target_arch = "wasm32")]
pub fn set_reader(read: ReadFn) {
    READER.with(|r| r.set(Some(read)));
}

/// Read the bricks on this thread again (the decode workers were let go): a page's instance
/// used again by another element starts as a new one does.
#[cfg(target_arch = "wasm32")]
pub fn unset_reader() {
    READER.with(|r| r.set(None));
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
    result: Result<Brick, DataError>,
) -> Fetched {
    let (lock, ready) = shared;
    let mut s = lock.lock().expect("the scheduler lock");
    let fetched = match result {
        Ok(brick) => {
            s.scheduler.done(source, key, Ok(()));
            (source, key, Ok(brick))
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
    /// once, whichever thread it runs on), of no source yet.
    pub fn new(workers: usize) -> Loader {
        #[cfg(target_arch = "wasm32")]
        let slots = IN_FLIGHT;
        #[cfg(not(target_arch = "wasm32"))]
        let slots = workers.max(1);
        Loader::with_scheduler(workers, Scheduler::new(slots * BRICK_BYTES, READ_TIMEOUT))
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
                descs: HashMap::new(),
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
                        // its guide made here, with it
                        let result = source.brick(request.key).map(Brick::new);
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

    /// Read the bricks of `source` for requests of source id `id`; `desc` says where another
    /// wasm instance reads them (the browser reads them there, when it has a reader).
    pub fn add_source(
        &self,
        id: SourceId,
        source: Arc<dyn BrickSource>,
        desc: Option<crate::bridge::SourceDesc>,
    ) {
        let mut s = self.shared.0.lock().expect("the scheduler lock");
        s.sources.insert(id, source);
        match desc {
            Some(desc) => s.descs.insert(id, desc),
            None => s.descs.remove(&id),
        };
    }

    /// Read no more of source `id`.
    pub fn remove_source(&self, id: SourceId) {
        let mut s = self.shared.0.lock().expect("the scheduler lock");
        s.sources.remove(&id);
        s.descs.remove(&id);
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
    pub fn failed(&self) -> Vec<(SourceId, BrickKey, DataError)> {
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
            type Taken = (
                Request,
                Option<Arc<dyn BrickSource>>,
                Option<crate::bridge::SourceDesc>,
            );
            let reader = READER.with(std::cell::Cell::get);
            let requests: Vec<Taken> = {
                let mut s = self.shared.0.lock().expect("the scheduler lock");
                let next: Vec<Request> = std::iter::from_fn(|| s.scheduler.next()).collect();
                next.into_iter()
                    .map(|r| {
                        let source = s.sources.get(&r.source).cloned();
                        let desc = s.descs.get(&r.source).cloned();
                        (r, source, desc)
                    })
                    .collect()
            };
            for (request, source, desc) in requests {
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
                    let result = match (reader, desc) {
                        (Some(read), Some(desc)) if desc.spec.decoded() => {
                            read(&desc, request.key).await
                        }
                        _ => source.brick_made(request.key).await,
                    };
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

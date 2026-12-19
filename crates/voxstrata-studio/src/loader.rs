//! Fetches bricks off the UI thread: worker threads take the newest requests first, a request
//! list replaces the last one (latest wins), and finished bricks wait for the next frame.

use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use voxstrata_data::volume::BrickSource;
use voxstrata_render::volume::BrickKey;

/// A brick that arrived, or why it did not.
pub type Fetched = (BrickKey, Result<Vec<f32>, String>);

#[derive(Default)]
struct Queue {
    waiting: VecDeque<BrickKey>,
    in_flight: HashSet<BrickKey>,
    closed: bool,
}

/// The brick fetcher of one volume source.
pub struct Loader {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    results: Receiver<Fetched>,
    #[cfg(target_arch = "wasm32")]
    source: Arc<dyn BrickSource>,
    #[cfg(target_arch = "wasm32")]
    sender: Sender<Fetched>,
}

fn fetch(source: &dyn BrickSource, key: BrickKey) -> Fetched {
    (key, source.brick(key).map_err(|e| e.to_string()))
}

impl Loader {
    /// A loader of `source` with `workers` threads (none on the web: fetched inline per frame).
    pub fn new(source: Arc<dyn BrickSource>, workers: usize) -> Loader {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (sender, results) = channel::<Fetched>();
        #[cfg(not(target_arch = "wasm32"))]
        for i in 0..workers.max(1) {
            let queue = queue.clone();
            let source = source.clone();
            let sender: Sender<Fetched> = sender.clone();
            std::thread::Builder::new()
                .name(format!("brick-fetch-{i}"))
                .spawn(move || {
                    loop {
                        let key = {
                            let (lock, ready) = &*queue;
                            let mut q = lock.lock().expect("the queue lock");
                            loop {
                                if q.closed {
                                    return;
                                }
                                if let Some(key) = q.waiting.pop_front() {
                                    q.in_flight.insert(key);
                                    break key;
                                }
                                q = ready.wait(q).expect("the queue lock");
                            }
                        };
                        let fetched = fetch(source.as_ref(), key);
                        queue
                            .0
                            .lock()
                            .expect("the queue lock")
                            .in_flight
                            .remove(&key);
                        if sender.send(fetched).is_err() {
                            return;
                        }
                    }
                })
                .expect("a fetch thread");
        }
        #[cfg(target_arch = "wasm32")]
        let _ = workers;
        Loader {
            queue,
            results,
            #[cfg(target_arch = "wasm32")]
            source,
            #[cfg(target_arch = "wasm32")]
            sender,
        }
    }

    /// Replace the waiting requests with `keys` (in order); keys already being fetched are not
    /// asked for again.
    pub fn request(&self, keys: impl IntoIterator<Item = BrickKey>) {
        let (lock, ready) = &*self.queue;
        let mut q = lock.lock().expect("the queue lock");
        let in_flight = q.in_flight.clone();
        q.waiting = keys
            .into_iter()
            .filter(|k| !in_flight.contains(k))
            .collect();
        ready.notify_all();
    }

    /// The number of bricks waiting or being fetched.
    pub fn pending(&self) -> usize {
        let q = self.queue.0.lock().expect("the queue lock");
        q.waiting.len() + q.in_flight.len()
    }

    /// The bricks that arrived since the last call.
    pub fn poll(&self) -> Vec<Fetched> {
        #[cfg(target_arch = "wasm32")]
        {
            // no threads: fetch a few inline
            let keys: Vec<BrickKey> = {
                let mut q = self.queue.0.lock().expect("the queue lock");
                let n = q.waiting.len().min(4);
                q.waiting.drain(..n).collect()
            };
            for key in keys {
                let _ = self.sender.send(fetch(self.source.as_ref(), key));
            }
        }
        self.results.try_iter().collect()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.queue.0.lock().expect("the queue lock").closed = true;
        self.queue.1.notify_all();
    }
}

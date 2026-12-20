//! Reads off the UI thread: natively each on a thread of its own (a read may wait on the disk or
//! the network), in the browser as tasks of its event loop; their results wait for the next frame.

use std::future::Future;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Runs reads and hands back their results.
pub struct Reads<T> {
    sender: Sender<T>,
    results: Receiver<T>,
    in_flight: usize,
}

impl<T: Send + 'static> Default for Reads<T> {
    fn default() -> Self {
        let (sender, results) = channel();
        Reads {
            sender,
            results,
            in_flight: 0,
        }
    }
}

impl<T: Send + 'static> Reads<T> {
    /// Run `read`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn spawn(&mut self, read: impl Future<Output = T> + Send + 'static) {
        self.in_flight += 1;
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(pollster::block_on(read));
        });
    }

    /// Run `read` (the browser's reads are not `Send`: they run on its one thread).
    #[cfg(target_arch = "wasm32")]
    pub fn spawn(&mut self, read: impl Future<Output = T> + 'static) {
        self.in_flight += 1;
        let sender = self.sender.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = sender.send(read.await);
        });
    }

    /// The results since the last call.
    pub fn take(&mut self) -> Vec<T> {
        let out: Vec<T> = self.results.try_iter().collect();
        self.in_flight -= out.len();
        out
    }

    /// The reads not back yet.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }
}

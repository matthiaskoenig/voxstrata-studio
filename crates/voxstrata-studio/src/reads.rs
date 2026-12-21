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

/// Runs reads and hands back their results in the order the reads were asked for, whichever
/// ends first: a result waits for those asked before it (points pinned as they were clicked).
pub struct InOrder<T> {
    reads: Reads<(u64, T)>,
    /// How many were asked for.
    asked: u64,
    /// The next to hand back.
    next: u64,
    /// The results back before one asked earlier.
    early: std::collections::BTreeMap<u64, T>,
}

impl<T: Send + 'static> Default for InOrder<T> {
    fn default() -> Self {
        InOrder {
            reads: Reads::default(),
            asked: 0,
            next: 0,
            early: std::collections::BTreeMap::new(),
        }
    }
}

impl<T: Send + 'static> InOrder<T> {
    /// Run `read`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn spawn(&mut self, read: impl Future<Output = T> + Send + 'static) {
        let at = self.asked;
        self.asked += 1;
        self.reads.spawn(async move { (at, read.await) });
    }

    /// Run `read` (the browser's reads are not `Send`: they run on its one thread).
    #[cfg(target_arch = "wasm32")]
    pub fn spawn(&mut self, read: impl Future<Output = T> + 'static) {
        let at = self.asked;
        self.asked += 1;
        self.reads.spawn(async move { (at, read.await) });
    }

    /// The results since the last call, in the order their reads were asked for.
    pub fn take(&mut self) -> Vec<T> {
        self.early.extend(self.reads.take());
        let mut out = Vec::new();
        while let Some(read) = self.early.remove(&self.next) {
            out.push(read);
            self.next += 1;
        }
        out
    }

    /// The reads whose results were not handed back yet.
    pub fn in_flight(&self) -> usize {
        (self.asked - self.next) as usize
    }
}

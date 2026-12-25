//! Reads off the UI thread: natively each on a thread of its own (a read may wait on the disk or
//! the network), in the browser as tasks of its event loop; their results wait for the next frame.

use std::future::Future;
use std::sync::mpsc::{Receiver, Sender, channel};

/// The most bytes gone through in one go where there is no other thread: a few milliseconds, so
/// that the page is drawn between them.
pub const PIECE: usize = 4 << 20;

/// Lets the page go on between two [`PIECE`]s of a longer work.
#[cfg(target_arch = "wasm32")]
pub async fn pause() {
    use wasm_bindgen::JsCast;
    let next = js_sys::Promise::new(&mut |done, _| {
        let global = js_sys::global();
        let wait = js_sys::Reflect::get(&global, &"setTimeout".into()).ok();
        let wait = wait.and_then(|wait| wait.dyn_into::<js_sys::Function>().ok());
        // (0 ms: once what waits is done)
        if wait.is_none_or(|wait| wait.call2(&global, &done, &0.into()).is_err()) {
            let _ = done.call0(&global);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(next).await;
}

/// The same on a thread of its own, which holds up nothing.
#[cfg(not(target_arch = "wasm32"))]
pub async fn pause() {}

/// Runs reads and hands back their results.
///
/// A read that panics has no result, and is not in flight any more: [`Reads::panics`] says why.
pub struct Reads<T> {
    sender: Sender<Result<T, String>>,
    results: Receiver<Result<T, String>>,
    in_flight: usize,
    panics: Vec<String>,
}

impl<T: 'static> Default for Reads<T> {
    fn default() -> Self {
        let (sender, results) = channel();
        Reads {
            sender,
            results,
            in_flight: 0,
            panics: Vec::new(),
        }
    }
}

impl<T: 'static> Reads<T> {
    /// Run `read`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn spawn(&mut self, read: impl Future<Output = T> + Send + 'static)
    where
        T: Send,
    {
        self.run(read, || {});
    }

    /// Run `read` (the browser's reads are not `Send`: they run on its one thread).
    #[cfg(target_arch = "wasm32")]
    pub fn spawn(&mut self, read: impl Future<Output = T> + 'static) {
        self.run(read, || {});
    }

    /// Run `read`, and draw `ctx`'s window again once its result is there to take (asked for by
    /// the read itself, that frame could come before the result, and none after it), also where
    /// it panicked.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn spawn_waking(
        &mut self,
        ctx: &egui::Context,
        read: impl Future<Output = T> + Send + 'static,
    ) where
        T: Send,
    {
        let ctx = ctx.clone();
        self.run(read, move || ctx.request_repaint());
    }

    /// Run `read`, and draw `ctx`'s window again once its result is there to take.
    #[cfg(target_arch = "wasm32")]
    pub fn spawn_waking(&mut self, ctx: &egui::Context, read: impl Future<Output = T> + 'static) {
        let ctx = ctx.clone();
        self.run(read, move || ctx.request_repaint());
    }

    /// Run `read`, and `then` once its result is there to take.
    #[cfg(not(target_arch = "wasm32"))]
    fn run(
        &mut self,
        read: impl Future<Output = T> + Send + 'static,
        then: impl FnOnce() + Send + 'static,
    ) where
        T: Send,
    {
        self.in_flight += 1;
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            // (nothing of the read is used after it panicked)
            let read = std::panic::AssertUnwindSafe(|| pollster::block_on(read));
            let _ = sender.send(std::panic::catch_unwind(read).map_err(|why| said(&*why)));
            then();
        });
    }

    /// Run `read`, and `then` once its result is there to take.
    #[cfg(target_arch = "wasm32")]
    fn run(&mut self, read: impl Future<Output = T> + 'static, then: impl FnOnce() + 'static) {
        self.in_flight += 1;
        let sender = self.sender.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let _ = sender.send(Ok(read.await));
            then();
        });
    }

    /// The results since the last call.
    pub fn take(&mut self) -> Vec<T> {
        let mut out = Vec::new();
        for result in self.results.try_iter() {
            self.in_flight -= 1;
            match result {
                Ok(result) => out.push(result),
                Err(why) => self.panics.push(why),
            }
        }
        out
    }

    /// Why reads panicked that [`Reads::take`] met since the last call.
    pub fn panics(&mut self) -> Vec<String> {
        std::mem::take(&mut self.panics)
    }

    /// The reads not back yet.
    pub fn in_flight(&self) -> usize {
        self.in_flight
    }
}

/// What a panic said.
#[cfg(not(target_arch = "wasm32"))]
fn said(why: &(dyn std::any::Any + Send)) -> String {
    let text = why.downcast_ref::<&str>().map(|s| (*s).to_owned());
    let text = text.or_else(|| why.downcast_ref::<String>().cloned());
    text.unwrap_or_else(|| "it stopped without a word".into())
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

    /// Run `read`, and draw `ctx`'s window again once its result is there ([`Reads::spawn_waking`]).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn spawn_waking(
        &mut self,
        ctx: &egui::Context,
        read: impl Future<Output = T> + Send + 'static,
    ) {
        let at = self.asked;
        self.asked += 1;
        self.reads
            .spawn_waking(ctx, async move { (at, read.await) });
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn the_window_is_woken_once_the_result_is_there() {
        let mut reads = Reads::default();
        for n in 0..100 {
            // (one tells of a repaint asked for once until it draws)
            let ctx = egui::Context::default();
            let (told, woken) = channel();
            ctx.set_request_repaint_callback(move |_| {
                let _ = told.send(());
            });
            reads.spawn_waking(&ctx, async move { n });
            woken
                .recv_timeout(std::time::Duration::from_secs(20))
                .expect("a wake");
            assert_eq!(reads.take(), [n]);
            assert_eq!(reads.in_flight(), 0);
        }
    }

    #[test]
    fn a_read_that_panicked_wakes_the_window_too() {
        let ctx = egui::Context::default();
        let (told, woken) = channel();
        ctx.set_request_repaint_callback(move |_| {
            let _ = told.send(());
        });
        let mut reads = Reads::<u8>::default();
        reads.spawn_waking(&ctx, async { panic!("no result") });
        woken
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("a wake");
        assert!(reads.take().is_empty());
        assert_eq!(reads.panics(), ["no result"]);
        assert_eq!(reads.in_flight(), 0);
    }
}

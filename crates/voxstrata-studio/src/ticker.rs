//! A wake every so often, for what the window looks at again on its own (a store still being
//! written): natively a thread, in the browser a task of its event loop. It asks for a frame
//! from outside the frame, so a window at rest between two wakes counts as at rest.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Wakes the window every `every` until dropped.
pub struct Ticker {
    stop: Arc<AtomicBool>,
}

impl Ticker {
    /// Wake `ctx` every `every`.
    pub fn start(ctx: &egui::Context, every: Duration) -> Ticker {
        let stop = Arc::new(AtomicBool::new(false));
        run(ctx.clone(), every, stop.clone());
        Ticker { stop }
    }
}

impl Drop for Ticker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// The steps a wait is cut into, to end soon after the ticker is dropped.
#[cfg(not(target_arch = "wasm32"))]
const STEP: Duration = Duration::from_millis(50);

#[cfg(not(target_arch = "wasm32"))]
fn run(ctx: egui::Context, every: Duration, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        loop {
            let start = std::time::Instant::now();
            while start.elapsed() < every {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                std::thread::sleep(STEP.min(every));
            }
            if stop.load(Ordering::Acquire) {
                return;
            }
            ctx.request_repaint();
        }
    });
}

#[cfg(target_arch = "wasm32")]
fn run(ctx: egui::Context, every: Duration, stop: Arc<AtomicBool>) {
    wasm_bindgen_futures::spawn_local(async move {
        loop {
            sleep(every.as_millis().min(i32::MAX as u128) as i32).await;
            if stop.load(Ordering::Acquire) {
                return;
            }
            ctx.request_repaint();
        }
    });
}

/// Wait `ms` milliseconds in the browser.
#[cfg(target_arch = "wasm32")]
pub(crate) async fn sleep(ms: i32) {
    use wasm_bindgen::JsCast;
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let global = js_sys::global();
        if let Some(window) = global.dyn_ref::<web_sys::Window>() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        } else {
            let _ = global
                .unchecked_into::<web_sys::WorkerGlobalScope>()
                .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

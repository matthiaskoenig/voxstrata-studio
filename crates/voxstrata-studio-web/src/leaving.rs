//! The page left for the browser's back/forward cache, which keeps a page left as it was, its
//! workers running, to show it again at once. Chrome keeps several such pages a tab, and the
//! wasm memories of their workers (a page's decode pool, render worker and mesh worker, about
//! 18 instances, some 43 GB of address space reserved) leave the tab's next page none to start
//! its own ("WebAssembly.instantiate(): Out of memory: Cannot allocate Wasm memory for new
//! instance" after about four pages). So the workers stop as the page goes into the cache, and
//! a page shown from it is loaded again. An element does the same in its page (`element.js`):
//! it lets its instance go ([`crate::element::let_go`]) as the page goes into the cache, and
//! starts again as the page is shown from there.

use std::cell::RefCell;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

thread_local! {
    static WORKERS: RefCell<Vec<web_sys::Worker>> = const { RefCell::new(Vec::new()) };
}

/// Stop `worker` (one the page started) when the page goes into the back/forward cache.
pub fn stop_on_leaving(worker: &web_sys::Worker) {
    WORKERS.with(|w| w.borrow_mut().push(worker.clone()));
}

/// Stop every worker the page started (its element is let go, [`crate::element::let_go`]).
pub fn stop_workers() {
    for worker in WORKERS.with(|w| std::mem::take(&mut *w.borrow_mut())) {
        worker.terminate();
    }
}

/// Stop the page's workers when it goes into the back/forward cache, and load the page again
/// when it is shown from there.
pub fn on_the_page(window: &web_sys::Window) -> Result<(), JsValue> {
    let hide = Closure::<dyn FnMut(web_sys::PageTransitionEvent)>::new(
        |event: web_sys::PageTransitionEvent| {
            if event.persisted() {
                stop_workers();
            }
        },
    );
    window.add_event_listener_with_callback("pagehide", hide.as_ref().unchecked_ref())?;
    hide.forget();
    let show = Closure::<dyn FnMut(web_sys::PageTransitionEvent)>::new(
        |event: web_sys::PageTransitionEvent| {
            if event.persisted()
                && let Some(window) = web_sys::window()
            {
                let _ = window.location().reload();
            }
        },
    );
    window.add_event_listener_with_callback("pageshow", show.as_ref().unchecked_ref())?;
    show.forget();
    Ok(())
}

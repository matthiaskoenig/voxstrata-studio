//! The errors of the devices of the page and of its workers which nothing caught: what WebGPU
//! refused (a shader module, a pipeline). Each is said in the console of where it happened; a
//! worker's is also sent to the page, which keeps them all for its tests
//! ([`crate::errors::told`]): the console of a worker is not the page's.

use std::cell::RefCell;

use js_sys::{Object, Reflect};
use wasm_bindgen::JsCast;

/// How many errors the page keeps (the first ones).
const KEPT: usize = 32;

/// How much of an error the page keeps: its first line, cut (the whole is in the console; the
/// page's stats stay short).
const KEPT_CHARS: usize = 160;

thread_local! {
    static TOLD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The errors of the devices of the page and its workers told so far.
pub fn told() -> Vec<String> {
    TOLD.with(|t| t.borrow().clone())
}

/// Forget the errors told (the element they were of is let go).
pub(crate) fn forget() {
    TOLD.with(|t| t.borrow_mut().clear());
}

/// Keep `error` (the page's, or one a worker sent): its first line, cut.
pub(crate) fn keep(error: String) {
    let first: String = error
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(KEPT_CHARS)
        .collect();
    TOLD.with(|t| {
        let mut t = t.borrow_mut();
        if t.len() < KEPT {
            t.push(first);
        }
    });
}

/// The page's devices' errors: said in its console and kept.
pub(crate) fn on_the_page() {
    log_reads();
    voxstrata_render::set_gpu_error_hook(|error| {
        web_sys::console::error_1(&format!("WebGPU: {error}").into());
        keep(error);
    });
}

/// A worker's devices' errors: said in its console and sent to the page (as a message whose
/// `gpu_error` is the text).
pub(crate) fn in_a_worker() {
    log_reads();
    voxstrata_render::set_gpu_error_hook(|error| {
        web_sys::console::error_1(&format!("WebGPU: {error}").into());
        let message = Object::new();
        let _ = Reflect::set(&message, &"gpu_error".into(), &error.into());
        let scope: web_sys::DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
        let _ = scope.post_message(&message);
    });
}

/// The raw details of reads which failed (a decoder's words, an HTTP status), which Studio's
/// words leave out ([`voxstrata_studio::said`]): said in the console.
pub(crate) fn log_reads() {
    voxstrata_studio::said::set_log(|line| web_sys::console::warn_1(&line.into()));
}

/// Keep the error a worker's message `data` carries, if it carries one: whether it did.
pub(crate) fn kept_from(data: &wasm_bindgen::JsValue) -> bool {
    match Reflect::get(data, &"gpu_error".into())
        .ok()
        .and_then(|e| e.as_string())
    {
        Some(error) => {
            keep(error);
            true
        }
        None => false,
    }
}

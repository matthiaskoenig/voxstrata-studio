//! The keys the browser keeps: an arrow with Alt, Ctrl or Cmd (Alt and an arrow is back or
//! forward, Cmd and an arrow too on macOS) goes past the window to the browser. eframe prevents
//! the browser's action for every arrow on its canvas, so these are stopped before eframe's own
//! listener hears them: the window never takes them, and the browser does as it would.

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

/// The listener on a canvas which leaves those keys to the browser, removed as it is dropped.
pub struct BrowserKeys {
    canvas: web_sys::HtmlCanvasElement,
    listener: Closure<dyn FnMut(web_sys::KeyboardEvent)>,
}

/// Whether `key` with `alt`, `ctrl` or `meta` is the browser's.
fn is_the_browsers(key: &str, alt: bool, ctrl: bool, meta: bool) -> bool {
    (alt || ctrl || meta) && matches!(key, "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown")
}

impl BrowserKeys {
    /// Leave the browser's keys pressed on `canvas` to it.
    pub fn on(canvas: &web_sys::HtmlCanvasElement) -> BrowserKeys {
        let listener =
            Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(|event: web_sys::KeyboardEvent| {
                if is_the_browsers(
                    &event.key(),
                    event.alt_key(),
                    event.ctrl_key(),
                    event.meta_key(),
                ) {
                    // (at the canvas, its capturing listeners come before eframe's)
                    event.stop_immediate_propagation();
                }
            });
        // (their release still reaches egui, which saw no press of them: it keeps no key down)
        let _ = canvas.add_event_listener_with_callback_and_bool(
            "keydown",
            listener.as_ref().unchecked_ref(),
            true,
        );
        BrowserKeys {
            canvas: canvas.clone(),
            listener,
        }
    }
}

impl Drop for BrowserKeys {
    fn drop(&mut self) {
        let _ = self.canvas.remove_event_listener_with_callback_and_bool(
            "keydown",
            self.listener.as_ref().unchecked_ref(),
            true,
        );
    }
}

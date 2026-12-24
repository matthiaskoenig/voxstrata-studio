//! The keys the browser keeps: an arrow with Alt, Ctrl or Cmd (Alt and an arrow is back or
//! forward, Cmd and an arrow too on macOS) goes past the window to the browser. eframe prevents
//! the browser's action for every arrow on its canvas, so these are stopped before eframe's own
//! listener hears them: the window never takes them, and the browser does as it would.
//!
//! The other way round for the window's own keys with Ctrl or Cmd: the browser does not do what it
//! would with them (Ctrl+J opens Chrome's downloads, Ctrl+B Firefox' bookmarks).

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;

type Listener = Closure<dyn FnMut(web_sys::KeyboardEvent)>;

/// The listeners for those keys, removed as this is dropped: on a canvas, and on what holds it with
/// the field eframe types in.
pub struct BrowserKeys {
    on: Vec<(web_sys::EventTarget, Listener)>,
}

/// Whether `key` with `alt`, `ctrl` or `meta` is the browser's.
fn is_the_browsers(key: &str, alt: bool, ctrl: bool, meta: bool) -> bool {
    (alt || ctrl || meta) && matches!(key, "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown")
}

/// Whether `key` with `alt` and with Ctrl or Cmd is the window's: those of its shortcuts which
/// eframe leaves to the browser.
fn is_the_windows(key: &str, alt: bool, command: bool) -> bool {
    // (with Shift it is a capital)
    let key = key.to_ascii_lowercase();
    command && !alt && matches!(key.as_str(), "b" | "i" | "j" | "k" | "s" | "z")
}

/// Has `listener` hear the keys pressed in `target` first.
fn hear(target: web_sys::EventTarget, listener: Listener) -> (web_sys::EventTarget, Listener) {
    let _ = target.add_event_listener_with_callback_and_bool(
        "keydown",
        listener.as_ref().unchecked_ref(),
        true,
    );
    (target, listener)
}

impl BrowserKeys {
    /// Leave the browser's keys pressed on `canvas` to it, and keep the window's from it.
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
        let mut on = vec![hear(canvas.clone().into(), listener)];
        if let Some(parent) = canvas.parent_node() {
            let ours = Listener::new(|event: web_sys::KeyboardEvent| {
                let command = event.ctrl_key() || event.meta_key();
                if is_the_windows(&event.key(), event.alt_key(), command) {
                    // (eframe hears it all the same)
                    event.prevent_default();
                }
            });
            on.push(hear(parent.into(), ours));
        }
        BrowserKeys { on }
    }
}

impl Drop for BrowserKeys {
    fn drop(&mut self) {
        for (target, listener) in &self.on {
            let _ = target.remove_event_listener_with_callback_and_bool(
                "keydown",
                listener.as_ref().unchecked_ref(),
                true,
            );
        }
    }
}

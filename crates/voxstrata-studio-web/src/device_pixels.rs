//! The browser's device pixels, checked once before Studio's canvas is first sized.
//!
//! eframe sizes the canvas by the device-pixel box a `ResizeObserver` reports
//! (`devicePixelContentBoxSize`) and lays egui out in that size divided by the device-pixel
//! ratio. A browser whose box disagrees with its ratio (Chrome's device emulation tells the box
//! in CSS pixels while it emulates a ratio above 1) would have egui lay itself out in a fraction
//! of the canvas. Where the box of a probe disagrees so, the box is taken away from the
//! browser's entries, and eframe sizes the canvas as on a browser without it (Safari): by the
//! CSS box times the ratio. A real device's box agrees with its ratio, and nothing changes there.

use std::cell::Cell;

use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// The probe's side, CSS px.
const SIDE: f64 = 100.0;

/// How long the check waits for the probe's box, ms (a hidden page may report none until shown:
/// then nothing is changed).
const WAIT_MS: i32 = 500;

thread_local! {
    static CHECKED: Cell<bool> = const { Cell::new(false) };
}

/// Check the device-pixel box against the ratio, once for the page: take the box away where it
/// disagrees. Whether it was taken away.
pub async fn check() -> bool {
    if CHECKED.with(|c| c.replace(true)) {
        return false;
    }
    let Some(window) = web_sys::window() else {
        return false;
    };
    let ratio = window.device_pixel_ratio();
    let prototype = js_sys::Reflect::get(&js_sys::global(), &"ResizeObserverEntry".into())
        .and_then(|entry| js_sys::Reflect::get(&entry, &"prototype".into()))
        .ok()
        .filter(JsValue::is_object);
    let Some(prototype) = prototype else {
        return false;
    };
    let name = JsValue::from_str("devicePixelContentBoxSize");
    if !js_sys::Reflect::has(&prototype, &name).unwrap_or(false) {
        return false;
    }
    let Some(width) = probe(&window).await else {
        return false;
    };
    let disagrees = (width - SIDE * ratio).abs() > 2.0;
    if disagrees {
        let _ = js_sys::Reflect::delete_property::<JsValue>(prototype.unchecked_ref(), &name);
        web_sys::console::info_1(
            &format!(
                "The browser's device pixels ({width} for {SIDE} CSS px) disagree with its \
                 pixel ratio ({ratio}), as in its device emulation: Studio sizes its canvas by \
                 the ratio."
            )
            .into(),
        );
    }
    disagrees
}

/// The width in device pixels the browser reports of a canvas [`SIDE`] CSS px wide (none: none
/// reported within [`WAIT_MS`]).
async fn probe(window: &web_sys::Window) -> Option<f64> {
    let document = window.document()?;
    let canvas: web_sys::HtmlElement = document.create_element("canvas").ok()?.dyn_into().ok()?;
    canvas
        .set_attribute(
            "style",
            &format!(
                "position:fixed;left:0;top:0;width:{SIDE}px;height:{SIDE}px;\
                 visibility:hidden;pointer-events:none"
            ),
        )
        .ok()?;
    canvas.set_attribute("aria-hidden", "true").ok()?;
    // (the observer is let go of before its callback is: a callback after the probe left the
    // page reports its box of nothing)
    let resolved: std::rc::Rc<Cell<Option<js_sys::Function>>> = Default::default();
    let reported = {
        let resolved = resolved.clone();
        js_sys::Promise::new(&mut |resolve, _| resolved.set(Some(resolve)))
    };
    let told = Closure::<dyn FnMut(js_sys::Array)>::new(move |entries: js_sys::Array| {
        let width = entries
            .get(0)
            .dyn_into::<web_sys::ResizeObserverEntry>()
            .ok()
            .and_then(|e| {
                e.device_pixel_content_box_size()
                    .get(0)
                    .dyn_into::<web_sys::ResizeObserverSize>()
                    .ok()
            })
            .map_or(JsValue::NULL, |s| JsValue::from_f64(s.inline_size()));
        if let Some(resolve) = resolved.take() {
            let _ = resolve.call1(&JsValue::NULL, &width);
        }
    });
    let observer = web_sys::ResizeObserver::new(told.as_ref().unchecked_ref()).ok()?;
    observer.observe(&canvas);
    let waited = js_sys::Promise::new(&mut |resolve, _| {
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, WAIT_MS);
    });
    let _ = document
        .document_element()
        .map(|root| root.append_child(&canvas));
    let width = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::race(&js_sys::Array::of2(
        &reported, &waited,
    )))
    .await
    .ok()
    .and_then(|w| w.as_f64());
    observer.disconnect();
    canvas.remove();
    drop(told);
    width
}

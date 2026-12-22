//! Files the reader downloads from Studio's page (a run's archive): a `Blob` of the file's
//! parts, saved through an anchor's `download`. The page's address and its history are not
//! touched: the anchor is never part of the document, its address an object URL let go once
//! the browser took the file.

use js_sys::{Array, Uint8Array};
use wasm_bindgen::JsCast;

/// How long the object URL of a file saved is kept, ms: the browser reads the blob first.
const KEEP_URL_MS: i32 = 60_000;

/// Save `parts`, joined, as the file `name` of type `mime`; why not, where the browser refused.
pub fn save(name: &str, mime: &str, parts: &[voxstrata_studio::zip::Part]) -> Result<(), String> {
    let refused = |what: &str, e: wasm_bindgen::JsValue| {
        web_sys::console::error_1(&e);
        format!("the browser refused {what}")
    };
    let window = web_sys::window().ok_or("this page has no window")?;
    let document = window.document().ok_or("this page has no document")?;
    let blobs = Array::new();
    for part in parts {
        blobs.push(&Uint8Array::from(&part[..]));
    }
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&blobs, &options)
        .map_err(|e| refused("the file", e))?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)
        .map_err(|e| refused("the file's address", e))?;
    let anchor: web_sys::HtmlAnchorElement = document
        .create_element("a")
        .map_err(|e| refused("the file's link", e))?
        .dyn_into()
        .map_err(|_| "the browser made no link".to_owned())?;
    anchor.set_href(&url);
    anchor.set_download(name);
    anchor.click();
    let revoke = wasm_bindgen::closure::Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    let _ = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), KEEP_URL_MS);
    Ok(())
}

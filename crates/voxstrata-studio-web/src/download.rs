//! Files the reader downloads from Studio's page (a run's archive): a `Blob` of the file's
//! parts, saved through an anchor's `download`. The page's address and its history are not
//! touched: the anchor is never part of the document, its address an object URL let go once
//! the browser took the file.

use js_sys::{Array, Uint8Array};
use wasm_bindgen::JsCast;

/// How long the object URL of a file saved is kept, ms: the browser reads the blob first.
const KEEP_URL_MS: i32 = 60_000;

/// The bytes of the parts a piece of the file holds at most: the browser copies each piece
/// into its blob store as it is made.
const PIECE_BYTES: usize = 8 << 20;

/// A `Blob` of `parts`, joined, made without a copy of them all in the page's JavaScript: the
/// parts are copied out of wasm's memory a piece at a time, each piece copied by the browser
/// into a `Blob` of its own at once (its JavaScript copy let go), and the file a `Blob` of
/// those, which the browser joins without copying them again. Besides the store and the blobs,
/// at most a piece is held.
fn blob_of(
    parts: &[voxstrata_studio::zip::Part],
    options: &web_sys::BlobPropertyBag,
) -> Result<web_sys::Blob, wasm_bindgen::JsValue> {
    let pieces = Array::new();
    let mut piece = Array::new();
    let mut held = 0;
    for (i, part) in parts.iter().enumerate() {
        piece.push(&Uint8Array::from(&part[..]).into());
        held += part.len();
        if held >= PIECE_BYTES || i + 1 == parts.len() {
            pieces.push(&web_sys::Blob::new_with_u8_array_sequence(&piece)?.into());
            piece = Array::new();
            held = 0;
        }
    }
    web_sys::Blob::new_with_blob_sequence_and_options(&pieces, options)
}

/// The same as [`blob_of`], the browser drawing between two pieces.
pub async fn blob_slowly(
    parts: &[voxstrata_studio::zip::Part],
    mime: &str,
) -> Result<web_sys::Blob, wasm_bindgen::JsValue> {
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let pieces = Array::new();
    // (many small parts are one piece, and a large one is several)
    let mut rest: Vec<&[u8]> = parts.iter().map(|part| &part[..]).collect();
    rest.reverse();
    while !rest.is_empty() {
        let piece = Array::new();
        let mut room = PIECE_BYTES;
        while let Some(part) = rest.pop() {
            let (now, later) = part.split_at(part.len().min(room));
            piece.push(&Uint8Array::from(now).into());
            room -= now.len();
            if !later.is_empty() {
                rest.push(later);
            }
            if room == 0 {
                break;
            }
        }
        pieces.push(&web_sys::Blob::new_with_u8_array_sequence(&piece)?.into());
        voxstrata_studio::reads::pause().await;
    }
    web_sys::Blob::new_with_blob_sequence_and_options(&pieces, &options)
}

/// What to say where the browser refused `what`.
fn refused(what: &str, e: &wasm_bindgen::JsValue) -> String {
    web_sys::console::error_1(e);
    format!("the browser refused {what}")
}

/// Save `parts`, joined, as the file `name` of type `mime`; why not, where the browser refused.
pub fn save(name: &str, mime: &str, parts: &[voxstrata_studio::zip::Part]) -> Result<(), String> {
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = blob_of(parts, &options).map_err(|e| refused("the file", &e))?;
    offer(name, &blob)
}

/// The same, the browser drawing meanwhile: for a file that may be large.
pub async fn save_slowly(
    name: &str,
    mime: &str,
    parts: &[voxstrata_studio::zip::Part],
) -> Result<(), String> {
    let blob = blob_slowly(parts, mime).await;
    offer(name, &blob.map_err(|e| refused("the file", &e))?)
}

/// Gives the browser `blob` to download as the file `name`.
fn offer(name: &str, blob: &web_sys::Blob) -> Result<(), String> {
    let window = web_sys::window().ok_or("this page has no window")?;
    let document = window.document().ok_or("this page has no document")?;
    let url = web_sys::Url::create_object_url_with_blob(blob)
        .map_err(|e| refused("the file's address", &e))?;
    let anchor: web_sys::HtmlAnchorElement = document
        .create_element("a")
        .map_err(|e| refused("the file's link", &e))?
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

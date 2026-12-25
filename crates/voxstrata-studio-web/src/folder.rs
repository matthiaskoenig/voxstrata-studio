//! Open folder in the browser: the File System Access API's directory picker, which Chrome and
//! Edge have. The folder's handle stays with the page, which names it by an address of its own
//! ([`voxstrata_studio::folder`]).

use js_sys::{Function, Object, Promise, Reflect};
use voxstrata_studio::FolderPicker;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

/// The browser's `showDirectoryPicker`, where it has one.
fn show() -> Option<Function> {
    let window = web_sys::window()?;
    Reflect::get(&window, &"showDirectoryPicker".into())
        .ok()?
        .dyn_into()
        .ok()
}

/// What asks the reader for a folder; none in a browser which has no picker (Firefox, Safari).
pub fn picker() -> Option<FolderPicker> {
    show()?;
    Some(Box::new(|_| {
        let options = Object::new();
        let _ = Reflect::set(&options, &"mode".into(), &"read".into());
        // asked at once: the picker needs the reader's click
        let asked = show().and_then(|show| {
            let window = web_sys::window()?;
            show.call1(&window, &options)
                .map_err(|why| web_sys::console::warn_1(&why))
                .ok()
        });
        Box::pin(async move {
            // (a picker closed without a folder rejects)
            let folder = JsFuture::from(asked?.dyn_into::<Promise>().ok()?)
                .await
                .ok()?;
            voxstrata_studio::folder::keep(folder.dyn_into().ok()?)
                .map_err(|why| web_sys::console::warn_1(&why))
                .ok()
                .map(Into::into)
        })
    }))
}

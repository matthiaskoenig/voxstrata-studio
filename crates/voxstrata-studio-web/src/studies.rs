//! Studies in a page: chosen as a ZIP archive or a folder of the reader's machine, and downloaded as
//! an archive. The browser reads a file only once the reader chose it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use js_sys::{Promise, Uint8Array};
use voxstrata_studio::BoxFuture;
use voxstrata_studio::builder::draft::Drafts;
use voxstrata_studio::builder::gather::{ARCHIVE, Entry, Room, Shelf, Unread};
use voxstrata_studio::builder::supplied::{MAX_MESH_HELD, too_large};
use voxstrata_studio::folder::FolderStore;
use voxstrata_studio::reads::{PIECE, pause};
use voxstrata_studio::zip::Part;
use voxstrata_studio::{PageStudies, PickedArchive};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

/// What a page gives its window to work with studies; drafts are kept in `drafts`.
pub fn studies(drafts: Option<Rc<dyn Drafts>>) -> PageStudies {
    PageStudies {
        pick_archive: Box::new(pick_archive),
        folder: Box::new(|path| Arc::new(Folder(FolderStore::new(&path.to_string_lossy())))),
        save_archive: Arc::new(|name, parts| {
            Box::pin(
                async move { crate::download::save_slowly(&name, "application/zip", &parts).await },
            )
        }),
        drafts,
        when,
    }
}

/// The time `ms` as the reader's language writes it.
fn when(ms: f64) -> String {
    let options = js_sys::Object::new();
    for (name, value) in [("dateStyle", "medium"), ("timeStyle", "short")] {
        let _ = js_sys::Reflect::set(&options, &name.into(), &value.into());
    }
    // (none: the reader's language)
    let text = js_sys::Date::new(&ms.into()).to_locale_string("default", &options);
    // (Studio's font has no narrow spaces)
    String::from(text).replace(['\u{202f}', '\u{a0}'], " ")
}

/// A folder of the reader's machine, by the address the page keeps it by.
struct Folder(FolderStore);

impl Shelf for Folder {
    fn read<'a>(&'a self, path: &'a str, room: Room<'a>) -> BoxFuture<'a, Result<Part, Unread>> {
        Box::pin(async move { self.0.read_within(path, room).await.map(Part::from) })
    }

    fn list<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>> {
        Box::pin(async move {
            let entries = self.0.list(path).await?.into_iter();
            let entry = |(name, folder)| Entry { name, folder };
            Ok(Some(entries.map(entry).collect()))
        })
    }
}

/// Asks the reader for an archive.
fn pick_archive() -> BoxFuture<'static, Option<PickedArchive>> {
    let too_large = |name: &str| {
        let most = ARCHIVE.bytes >> 20;
        format!("{name} is larger than {most} MiB, the most Studio opens.")
    };
    pick(".zip,application/zip", ARCHIVE.bytes as f64, too_large)
}

/// Asks the reader for the `mesh.json` of a scene.
pub fn pick_mesh() -> BoxFuture<'static, Option<PickedArchive>> {
    pick(".json,application/json", MAX_MESH_HELD as f64, too_large)
}

/// Asks the reader for a file that the browser takes for `accept`, of at most `most` bytes: why a
/// larger one is not read is `too_large` of its name.
fn pick(
    accept: &str,
    most: f64,
    too_large: fn(&str) -> String,
) -> BoxFuture<'static, Option<PickedArchive>> {
    // (asked at once: the browser wants the reader's click)
    let asked = ask_for_file(accept);
    Box::pin(async move {
        let file = match asked {
            Ok(asked) => JsFuture::from(asked).await,
            Err(why) => Err(why),
        };
        match file {
            Ok(file) => read(file.dyn_into().ok()?, most, too_large).await.into(),
            Err(why) => {
                web_sys::console::warn_1(&why);
                Some(Err("The browser gave no file.".into()))
            }
        }
    })
}

/// The file that the reader chooses; null where they choose none.
fn ask_for_file(accept: &str) -> Result<Promise, JsValue> {
    let document = web_sys::window().and_then(|w| w.document());
    let document = document.ok_or("no document")?;
    let input: web_sys::HtmlInputElement = document.create_element("input")?.dyn_into()?;
    input.set_type("file");
    input.set_accept(accept);
    // (kept until the reader answered: the browser may let go an element that is in no page)
    type Heard = Closure<dyn FnMut()>;
    let kept: Rc<RefCell<Option<Heard>>> = Rc::default();
    let answer = Promise::new(&mut |done, _| {
        let (chosen, kept_by) = (input.clone(), kept.clone());
        let hear = Closure::<dyn FnMut()>::new(move || {
            let file = chosen.files().and_then(|files| files.get(0));
            let _ = done.call1(&JsValue::NULL, &file.map_or(JsValue::NULL, JsValue::from));
            // (this one is running: it goes once the browser is back)
            let kept_by = kept_by.clone();
            wasm_bindgen_futures::spawn_local(async move {
                kept_by.borrow_mut().take();
            });
        });
        for event in ["change", "cancel"] {
            let hear = hear.as_ref().unchecked_ref();
            let _ = input.add_event_listener_with_callback(event, hear);
        }
        *kept.borrow_mut() = Some(hear);
    });
    input.click();
    Ok(answer)
}

/// The name and the bytes of `file`, read a piece at a time; nothing is read of one of more than
/// `most` bytes.
async fn read(file: web_sys::File, most: f64, too_large: fn(&str) -> String) -> PickedArchive {
    let (name, size) = (file.name(), file.size());
    if size > most {
        return Err(too_large(&name));
    }
    let refused = |why: JsValue| {
        web_sys::console::warn_1(&why);
        format!("The browser could not read {name}.")
    };
    let mut bytes = Vec::with_capacity(size as usize);
    while (bytes.len() as f64) < size {
        let start = bytes.len() as f64;
        let end = (start + PIECE as f64).min(size);
        let piece = file.slice_with_f64_and_f64(start, end).map_err(refused)?;
        let piece = JsFuture::from(piece.array_buffer())
            .await
            .map_err(refused)?;
        let piece = Uint8Array::new(&piece).to_vec();
        if piece.is_empty() {
            return Err(refused("the file is shorter than it was".into()));
        }
        bytes.extend(piece);
        pause().await;
    }
    Ok((name, bytes))
}

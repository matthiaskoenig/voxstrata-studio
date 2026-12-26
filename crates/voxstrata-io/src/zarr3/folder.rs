//! A store in a folder the reader chose in the browser (the File System Access API of Chrome and
//! Edge). The page holds the folder's handle and names it by an address (`folder:<id>/<name>`),
//! which goes wherever a store's URL does; a worker of the page which reads the store asks the
//! page for the handle over a broadcast channel, once. A folder lasts as long as its page.

use std::cell::RefCell;
use std::collections::HashMap;

use js_sys::{Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    BroadcastChannel, DomException, File, FileSystemDirectoryHandle, FileSystemFileHandle,
    FileSystemHandle, FileSystemHandleKind, MessageEvent,
};

use super::{BoxFuture, ByteRange, Store};
use crate::plain::{Room, Unread};
use voxstrata_data::DataError;

/// What the address of a folder starts with.
pub const SCHEME: &str = "folder:";

/// The channel the page and its workers speak of folders on.
const CHANNEL: &str = "voxstrata-studio-folders";

/// How long a worker waits for its page to answer, ms.
const WAIT_MS: i32 = 10_000;

/// The page's end of the channel, and what listens to it.
type Listening = (BroadcastChannel, Closure<dyn FnMut(MessageEvent)>);

thread_local! {
    /// The folders this thread holds, by their id.
    static FOLDERS: RefCell<HashMap<String, FileSystemDirectoryHandle>> =
        RefCell::new(HashMap::new());
    /// The directories below them reached so far, by the folder's id and their path.
    static BELOW: RefCell<HashMap<(String, String), FileSystemDirectoryHandle>> =
        RefCell::new(HashMap::new());
    static LISTENING: RefCell<Option<Listening>> = const { RefCell::new(None) };
}

fn field(of: &JsValue, name: &str) -> Option<JsValue> {
    Reflect::get(of, &name.into())
        .ok()
        .filter(|v| !v.is_undefined() && !v.is_null())
}

fn message(id: &str, folder: Option<&FileSystemDirectoryHandle>) -> Object {
    let out = Object::new();
    let _ = Reflect::set(&out, &"id".into(), &id.into());
    if let Some(folder) = folder {
        let _ = Reflect::set(&out, &"folder".into(), folder);
    }
    out
}

/// Whether `address` is a folder's ([`keep`]).
pub fn is_folder(address: &str) -> bool {
    address.starts_with(SCHEME)
}

/// Hold the folder `folder` the reader chose, for this page and its workers: its address, which
/// opens the store in it as a URL does.
pub fn keep(folder: FileSystemDirectoryHandle) -> Result<String, JsValue> {
    // (no other page of the origin may answer for it)
    let part = || (js_sys::Math::random() * f64::from(u32::MAX)) as u32;
    let id = format!("{:08x}{:08x}{:08x}", part(), part(), part());
    let name = folder.name();
    FOLDERS.with(|f| f.borrow_mut().insert(id.clone(), folder));
    let listens = LISTENING.with(|l| l.borrow().is_some());
    if !listens {
        let channel = BroadcastChannel::new(CHANNEL)?;
        let answers = channel.clone();
        let hear = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let data = event.data();
            if field(&data, "folder").is_some() {
                return;
            }
            let Some(id) = field(&data, "id").and_then(|id| id.as_string()) else {
                return;
            };
            if let Some(folder) = FOLDERS.with(|f| f.borrow().get(&id).cloned()) {
                let _ = answers.post_message(&message(&id, Some(&folder)));
            }
        });
        channel.set_onmessage(Some(hear.as_ref().unchecked_ref()));
        LISTENING.with(|l| *l.borrow_mut() = Some((channel, hear)));
    }
    Ok(format!("{SCHEME}{id}/{name}"))
}

/// The folder `id`: this thread's, or asked of the page.
async fn folder(id: &str) -> Result<FileSystemDirectoryHandle, DataError> {
    if let Some(folder) = FOLDERS.with(|f| f.borrow().get(id).cloned()) {
        return Ok(folder);
    }
    let gone = || {
        DataError::Failed(
            "The folder is no longer open in this page. Open it again with Open folder.".to_owned(),
        )
    };
    let channel = BroadcastChannel::new(CHANNEL).map_err(|_| gone())?;
    let mut hear = None;
    let answer = Promise::new(&mut |done, _| {
        let wanted = id.to_owned();
        let found = done.clone();
        let closure = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let data = event.data();
            let id = field(&data, "id").and_then(|id| id.as_string());
            if id.as_deref() == Some(wanted.as_str())
                && let Some(folder) = field(&data, "folder")
            {
                let _ = found.call1(&JsValue::NULL, &folder);
            }
        });
        channel.set_onmessage(Some(closure.as_ref().unchecked_ref()));
        hear = Some(closure);
        // (setTimeout of a window or of a worker)
        if let Some(wait) = field(&js_sys::global(), "setTimeout") {
            let wait: js_sys::Function = wait.unchecked_into();
            let _ = wait.call2(&JsValue::NULL, &done, &WAIT_MS.into());
        }
    });
    channel
        .post_message(&message(id, None))
        .map_err(|_| gone())?;
    let answer = JsFuture::from(answer).await;
    channel.set_onmessage(None);
    channel.close();
    drop(hear);
    let folder = answer
        .ok()
        .and_then(|a| a.dyn_into::<FileSystemDirectoryHandle>().ok())
        .ok_or_else(gone)?;
    FOLDERS.with(|f| f.borrow_mut().insert(id.to_owned(), folder.clone()));
    Ok(folder)
}

/// A store in a folder of the reader's machine.
#[derive(Debug, Clone)]
pub struct FolderStore {
    id: String,
    name: String,
}

/// What the browser said of a read of `what`: `None` where there is no such file.
fn answered<T>(what: &str, answer: Result<T, JsValue>) -> Result<Option<T>, DataError> {
    match answer {
        Ok(v) => Ok(Some(v)),
        Err(e) => match e.dyn_ref::<DomException>().map(|e| (e.name(), e.message())) {
            Some((name, _)) if matches!(name.as_str(), "NotFoundError" | "TypeMismatchError") => {
                Ok(None)
            }
            Some((name, _)) if name == "NotAllowedError" => Err(DataError::Failed(
                "The browser no longer lets this page read the folder. Open it again with Open \
                 folder."
                    .to_owned(),
            )),
            Some((_, message)) => Err(DataError::Store {
                what: what.to_owned(),
                message,
            }),
            None => Err(DataError::Store {
                what: what.to_owned(),
                message: super::http::thrown(&e),
            }),
        },
    }
}

impl FolderStore {
    /// The store at the address `address` ([`keep`]).
    pub fn new(address: &str) -> FolderStore {
        let rest = address.strip_prefix(SCHEME).unwrap_or(address);
        let (id, name) = rest.split_once('/').unwrap_or((rest, ""));
        FolderStore {
            id: id.to_owned(),
            name: name.trim_end_matches('/').to_owned(),
        }
    }

    /// The folder `path`, on the way to `key`; `None` where there is none.
    async fn directory(
        &self,
        path: &str,
        key: &str,
    ) -> Result<Option<FileSystemDirectoryHandle>, DataError> {
        let at = (self.id.clone(), path.to_owned());
        if let Some(known) = BELOW.with(|b| b.borrow().get(&at).cloned()) {
            return Ok(Some(known));
        }
        let mut directory = folder(&self.id).await?;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let below = JsFuture::from(directory.get_directory_handle(part)).await;
            match answered(key, below)? {
                Some(below) => directory = below.unchecked_into(),
                None => return Ok(None),
            }
        }
        BELOW.with(|b| b.borrow_mut().insert(at, directory.clone()));
        Ok(Some(directory))
    }

    /// The file `key`; `None` where there is none.
    async fn file(&self, key: &str) -> Result<Option<File>, DataError> {
        let (path, name) = key.rsplit_once('/').unwrap_or(("", key));
        let Some(directory) = self.directory(path, key).await? else {
            return Ok(None);
        };
        let handle = JsFuture::from(directory.get_file_handle(name)).await;
        let Some(handle) = answered(key, handle)? else {
            return Ok(None);
        };
        let handle: FileSystemFileHandle = handle.unchecked_into();
        let file = answered(key, JsFuture::from(handle.get_file()).await)?;
        Ok(file.map(JsCast::unchecked_into))
    }
}

/// The most files and folders told of one folder.
const MOST_ENTRIES: usize = 10_000;

/// Why a file or a folder is not read, by what the browser said.
fn unread(why: DataError) -> Unread {
    Unread::Failed(match why {
        DataError::Failed(why) => why,
        why => format!("The browser could not read it: {why}."),
    })
}

impl FolderStore {
    /// The file `key`, its bytes taken from `room` before they are read.
    pub async fn read_within(&self, key: &str, room: Room<'_>) -> Result<Vec<u8>, Unread> {
        let file = self.file(key).await.map_err(unread)?;
        let file = file.ok_or(Unread::Missing)?;
        if !room(file.size() as u64) {
            return Err(Unread::NoRoom);
        }
        // (one that changed since its size was told is refused by the browser)
        let bytes = answered(key, JsFuture::from(file.array_buffer()).await).map_err(unread)?;
        let bytes = bytes.ok_or(Unread::Missing)?;
        Ok(Uint8Array::new(&bytes).to_vec())
    }

    /// What is in the folder `path` below this one (empty: this one), each with whether it is a
    /// folder.
    pub async fn list(&self, path: &str) -> Result<Vec<(String, bool)>, Unread> {
        let directory = self.directory(path, path).await.map_err(unread)?;
        let entries = directory.ok_or(Unread::Missing)?.values();
        let mut out = Vec::new();
        loop {
            let next = entries.next().map(JsFuture::from);
            let next = match next {
                Ok(next) => answered(path, next.await),
                Err(why) => answered(path, Err(why)),
            };
            let Some(next) = next.map_err(unread)? else {
                return Err(Unread::Missing);
            };
            if field(&next, "done").is_none_or(|done| done.is_truthy()) {
                return Ok(out);
            }
            let entry = field(&next, "value").and_then(|v| v.dyn_into::<FileSystemHandle>().ok());
            if let Some(entry) = entry {
                let folder = entry.kind() == FileSystemHandleKind::Directory;
                out.push((entry.name(), folder));
            }
            if out.len() > MOST_ENTRIES {
                return Err(Unread::Failed(format!(
                    "A folder of more than {MOST_ENTRIES} files is not looked through."
                )));
            }
        }
    }
}

impl Store for FolderStore {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(async move {
            let Some(file) = self.file(key).await? else {
                return Ok(None);
            };
            let size = file.size();
            let (start, end) = match range {
                ByteRange::All => (0.0, size),
                ByteRange::At { start, len } => (start as f64, (start + len) as f64),
                ByteRange::Suffix(n) => ((size - n as f64).max(0.0), size),
            };
            let part = if start == 0.0 && end >= size {
                file.unchecked_into()
            } else {
                match answered(key, file.slice_with_f64_and_f64(start, end.min(size)))? {
                    Some(part) => part,
                    None => return Ok(None),
                }
            };
            let bytes = answered(key, JsFuture::from(part.array_buffer()).await)?;
            Ok(bytes.map(|b| Uint8Array::new(&b).to_vec()))
        })
    }

    fn whole<'a>(
        &'a self,
        key: &'a str,
        most: u64,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(async move {
            // (its size is known before it is read)
            match self.file(key).await? {
                Some(file) if file.size() > most as f64 => Err(super::too_large(key, most)),
                Some(_) => self.get(key, ByteRange::All).await,
                None => Ok(None),
            }
        })
    }

    fn place(&self) -> Option<String> {
        Some(self.name.clone())
    }

    fn modified<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<f64>, DataError>> {
        Box::pin(async move { Ok(self.file(key).await?.map(|f| f.last_modified() / 1000.0)) })
    }
}

//! The drafts of studies, kept in the browser's IndexedDB: the newest of each page of the origin.
//!
//! What is written there takes a while, which a page that is left does not have. So the last edits
//! are written down in the tab's `sessionStorage` then, at once: a note, which the page that comes
//! after joins with the draft it belongs to.

use std::rc::Rc;

use futures_util::lock::Mutex;
use js_sys::{Object, Promise, Reflect, Uint8Array};
use voxstrata_studio::BoxFuture;
use voxstrata_studio::builder::draft::{Draft, Drafts, MAX_DRAFT, Unfit};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, DomException, IdbDatabase, IdbKeyRange, IdbObjectStore, IdbOpenDbRequest, IdbRequest,
    IdbTransaction, IdbTransactionMode,
};

const DATABASE: &str = "voxstrata-studio";
const STORE: &str = "drafts";

/// The most bytes read of a draft: it says of itself what its parts are.
const MAX_BYTES: f64 = (MAX_DRAFT + (1 << 20)) as f64;

/// The most drafts kept of a page: the oldest goes.
const MOST: usize = 5;

/// What the name of a note begins with; the name of its page follows.
const NOTE: &str = "voxstrata-studio-draft ";

/// The drafts of the page called `page`.
#[derive(Clone)]
pub struct Browser {
    page: Rc<str>,
    /// One thing at a time, in the order they were asked for.
    turn: Rc<Mutex<()>>,
}

impl Browser {
    pub fn new(page: &str) -> Browser {
        Browser {
            page: page.into(),
            turn: Rc::default(),
        }
    }
}

/// What `why` says, as words that follow a colon.
fn words(why: &JsValue) -> String {
    match why.dyn_ref::<DomException>() {
        Some(e) if e.name() == "QuotaExceededError" => {
            "there is no room left in the browser's storage.".into()
        }
        Some(e) => format!("the browser says {}: {}", e.name(), e.message()),
        None => "the browser gives this page no storage, as in a private window.".into(),
    }
}

/// Waits for `on` to say one of `good`, or one of `bad`, which is an error.
async fn event(on: &web_sys::EventTarget, good: &[&str], bad: &[&str]) -> Result<(), JsValue> {
    let mut heard = Vec::new();
    let said = Promise::new(&mut |done, failed| {
        for (names, say) in [(good, done), (bad, failed)] {
            let hear = Closure::<dyn FnMut()>::new(move || {
                let _ = say.call0(&JsValue::NULL);
            });
            for name in names {
                let _ = on.add_event_listener_with_callback(name, hear.as_ref().unchecked_ref());
            }
            heard.push(hear);
        }
    });
    let said = JsFuture::from(said).await;
    // (what is asked twice, as `error` and then `abort`, may come once more)
    for hear in &heard {
        for name in good.iter().chain(bad) {
            let _ = on.remove_event_listener_with_callback(name, hear.as_ref().unchecked_ref());
        }
    }
    said.map(drop)
}

/// The answer to `request`.
async fn answer(request: &IdbRequest) -> Result<JsValue, JsValue> {
    match event(request, &["success"], &["error"]).await {
        Ok(()) => request.result(),
        Err(_) => Err(request.error()?.map_or(JsValue::NULL, JsValue::from)),
    }
}

async fn open() -> Result<IdbDatabase, JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let factory = window.indexed_db()?.ok_or(JsValue::NULL)?;
    let request: IdbOpenDbRequest = factory.open_with_u32(DATABASE, 1)?;
    let made = request.clone();
    let make = Closure::<dyn FnMut()>::new(move || {
        // (the first page of the origin)
        if let Ok(database) = made.result()
            && let Ok(database) = database.dyn_into::<IdbDatabase>()
        {
            let _ = database.create_object_store(STORE);
        }
    });
    request.set_onupgradeneeded(Some(make.as_ref().unchecked_ref()));
    let database = answer(&request).await;
    request.set_onupgradeneeded(None);
    database?.dyn_into()
}

/// The drafts, to read or to write them in one transaction.
fn drafts(
    database: &IdbDatabase,
    mode: IdbTransactionMode,
) -> Result<(IdbTransaction, IdbObjectStore), JsValue> {
    let transaction = database.transaction_with_str_and_mode(STORE, mode)?;
    let store = transaction.object_store(STORE)?;
    Ok((transaction, store))
}

/// Waits until what was written in `transaction` is kept.
async fn kept(transaction: &IdbTransaction) -> Result<(), JsValue> {
    let done = event(transaction, &["complete"], &["error", "abort"]).await;
    done.map_err(|_| transaction.error().map_or(JsValue::NULL, JsValue::from))
}

/// A draft as it is kept: what is known of it without reading it, and it.
struct Record {
    id: u64,
    at_ms: f64,
    draft: Blob,
}

impl Record {
    fn new(value: &JsValue) -> Option<Record> {
        let of = |name: &str| Reflect::get(value, &name.into()).ok();
        Some(Record {
            id: of("id")?.as_string()?.parse().ok()?,
            at_ms: of("at")?.as_f64()?,
            draft: of("draft")?.dyn_into().ok()?,
        })
    }

    async fn read(&self) -> Result<Draft, String> {
        if self.draft.size() > MAX_BYTES {
            return Err(DAMAGED.into());
        }
        let bytes = JsFuture::from(self.draft.array_buffer()).await;
        let bytes = bytes.map_err(|_| DAMAGED.to_owned())?;
        let draft = Draft::read(&Uint8Array::new(&bytes).to_vec())?;
        match draft.id == self.id && draft.is_whole() {
            true => Ok(draft),
            false => Err(DAMAGED.into()),
        }
    }
}

impl Browser {
    /// The key of the draft `id`: those of a page follow each other.
    fn key(&self, id: u64) -> JsValue {
        format!("{}\n{id:020}", self.page).into()
    }

    /// The drafts of the page in `store`, the newest first.
    async fn records(&self, store: &IdbObjectStore) -> Result<Vec<Record>, JsValue> {
        let (first, last) = (self.key(0), self.key(u64::MAX));
        let range = IdbKeyRange::bound(&first, &last)?;
        let all = answer(&store.get_all_with_key(&range)?).await?;
        let all: js_sys::Array = all.dyn_into()?;
        let mut all: Vec<Record> = all.iter().filter_map(|value| Record::new(&value)).collect();
        all.sort_by(|a, b| b.at_ms.total_cmp(&a.at_ms));
        Ok(all)
    }

    async fn put(&self, draft: &Draft) -> Result<(), JsValue> {
        let blob = crate::download::blob_slowly(&draft.parts(), "application/octet-stream").await?;
        let record = Object::new();
        Reflect::set(&record, &"id".into(), &draft.id.to_string().into())?;
        Reflect::set(&record, &"at".into(), &draft.at_ms.into())?;
        Reflect::set(&record, &"draft".into(), &blob)?;
        let database = open().await?;
        let done = async {
            let (transaction, store) = drafts(&database, IdbTransactionMode::Readwrite)?;
            store.put_with_key(&record, &self.key(draft.id))?;
            for old in self.records(&store).await?.into_iter().skip(MOST) {
                store.delete(&self.key(old.id))?;
            }
            kept(&transaction).await
        };
        let done = done.await;
        database.close();
        done
    }

    async fn all(&self) -> Result<Vec<Record>, JsValue> {
        let database = open().await?;
        let found = async {
            let (_, store) = drafts(&database, IdbTransactionMode::Readonly)?;
            self.records(&store).await
        };
        let found = found.await;
        database.close();
        found
    }

    async fn delete(&self, id: u64) -> Result<(), JsValue> {
        let database = open().await?;
        let done = async {
            let (transaction, store) = drafts(&database, IdbTransactionMode::Readwrite)?;
            store.delete(&self.key(id))?;
            kept(&transaction).await
        };
        let done = done.await;
        database.close();
        done
    }

    // --- the note -------------------------------------------------------------------------------

    fn note_name(&self) -> String {
        format!("{NOTE}{}", self.page)
    }

    /// The note of this tab; none where there is none, or it does not read.
    fn noted(&self) -> Option<Draft> {
        let text = session()?.get_item(&self.note_name()).ok()??;
        // (a character is a byte)
        let bytes: Option<Vec<u8>> = text.chars().map(|c| u8::try_from(c).ok()).collect();
        Draft::read(&bytes?).ok()
    }

    fn forget_note(&self) {
        if let Some(session) = session() {
            let _ = session.remove_item(&self.note_name());
        }
    }

    /// Makes the note a draft like the others, where it is newer than what is kept of it. Where
    /// that fails the note stays, and the draft is given back.
    async fn take_note(&self, all: &[Record]) -> Option<Draft> {
        let note = self.noted()?;
        let of = all.iter().find(|record| record.id == note.id);
        let draft = match of {
            Some(kept) if kept.at_ms >= note.at_ms => None,
            Some(kept) => kept.read().await.ok().map(|kept| note.joined(kept)),
            None => Some(note).filter(Draft::is_whole),
        };
        if let Some(draft) = draft
            && let Err(why) = self.put(&draft).await
        {
            web_sys::console::warn_1(&why);
            return Some(draft);
        }
        self.forget_note();
        None
    }
}

/// What the browser keeps for as long as the tab is there.
fn session() -> Option<web_sys::Storage> {
    web_sys::window()?.session_storage().ok()?
}

const DAMAGED: &str = "The draft of a study is damaged, so it is let go.";

impl Drafts for Browser {
    fn put(&self, draft: Draft) -> BoxFuture<'static, Result<(), String>> {
        let it = self.clone();
        Box::pin(async move {
            let _turn = it.turn.lock().await;
            let put = Browser::put(&it, &draft).await;
            put.map_err(|why| words(&why))
        })
    }

    fn newest(&self, skip: Vec<u64>) -> BoxFuture<'static, Result<Option<Draft>, Unfit>> {
        let it = self.clone();
        Box::pin(async move {
            let _turn = it.turn.lock().await;
            // (a browser that keeps nothing says so once there is something to keep)
            let nothing = |why: JsValue| {
                web_sys::console::warn_1(&why);
                Vec::new()
            };
            let mut all = it.all().await.unwrap_or_else(nothing);
            if it.noted().is_some_and(|note| !skip.contains(&note.id)) {
                if let Some(draft) = it.take_note(&all).await {
                    return Ok(Some(draft));
                }
                all = it.all().await.unwrap_or_else(nothing);
            }
            let Some(newest) = all.into_iter().find(|record| !skip.contains(&record.id)) else {
                return Ok(None);
            };
            let id = Some(newest.id);
            newest
                .read()
                .await
                .map(Some)
                .map_err(|why| Unfit { id, why })
        })
    }

    fn clear(&self, id: u64) -> BoxFuture<'static, Result<(), String>> {
        let it = self.clone();
        if it.noted().is_some_and(|note| note.id == id) {
            it.forget_note();
        }
        Box::pin(async move {
            let _turn = it.turn.lock().await;
            it.delete(id).await.map_err(|why| words(&why))
        })
    }

    fn note(&self, draft: &Draft) -> bool {
        let bytes = draft.parts().concat();
        let text: String = bytes.iter().map(|&byte| char::from(byte)).collect();
        // (it refuses what there is no room for)
        session().is_some_and(|session| session.set_item(&self.note_name(), &text).is_ok())
    }
}

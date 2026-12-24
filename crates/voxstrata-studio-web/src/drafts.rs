//! The draft of a study, kept in the browser's IndexedDB: one for each page of the origin.

use std::rc::Rc;

use futures_util::lock::Mutex;
use js_sys::{Object, Promise, Reflect, Uint8Array};
use voxstrata_studio::BoxFuture;
use voxstrata_studio::builder::draft::{Draft, Drafts, MAX_DRAFT};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Blob, DomException, IdbDatabase, IdbObjectStore, IdbOpenDbRequest, IdbRequest, IdbTransaction,
    IdbTransactionMode,
};

const DATABASE: &str = "voxstrata-studio";
const STORE: &str = "drafts";

/// The most bytes read of a draft: it says of itself what its parts are.
const MAX_BYTES: f64 = (MAX_DRAFT + (1 << 20)) as f64;

/// The draft of the page called `key`.
#[derive(Clone)]
pub struct Browser {
    key: Rc<str>,
    /// One thing at a time, in the order they were asked for.
    turn: Rc<Mutex<()>>,
}

impl Browser {
    pub fn new(key: &str) -> Browser {
        Browser {
            key: key.into(),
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

/// The number of the draft `record`.
fn id_of(record: &JsValue) -> Option<String> {
    Reflect::get(record, &"id".into()).ok()?.as_string()
}

async fn put(key: &str, draft: Draft) -> Result<(), JsValue> {
    let parts = draft.parts();
    let blob = crate::download::blob_slowly(&parts, "application/octet-stream").await?;
    let record = Object::new();
    Reflect::set(&record, &"id".into(), &draft.id.to_string().into())?;
    Reflect::set(&record, &"draft".into(), &blob)?;
    let database = open().await?;
    let done = async {
        let (transaction, store) = drafts(&database, IdbTransactionMode::Readwrite)?;
        store.put_with_key(&record, &key.into())?;
        kept(&transaction).await
    };
    let done = done.await;
    database.close();
    done
}

async fn get(key: &str) -> Result<Option<Blob>, JsValue> {
    let database = open().await?;
    let found = async {
        let (_, store) = drafts(&database, IdbTransactionMode::Readonly)?;
        answer(&store.get(&key.into())?).await
    };
    let found = found.await;
    database.close();
    let found = found?;
    match found.is_object() {
        true => Reflect::get(&found, &"draft".into())?.dyn_into().map(Some),
        false => Ok(None),
    }
}

async fn clear(key: &str, id: Option<u64>) -> Result<(), JsValue> {
    let database = open().await?;
    let done = async {
        let (transaction, store) = drafts(&database, IdbTransactionMode::Readwrite)?;
        let there = answer(&store.get(&key.into())?).await?;
        if id.is_none_or(|id| id_of(&there) == Some(id.to_string())) {
            store.delete(&key.into())?;
        }
        kept(&transaction).await
    };
    let done = done.await;
    database.close();
    done
}

const DAMAGED: &str = "The draft of a study is damaged, so it is let go.";

impl Drafts for Browser {
    fn put(&self, draft: Draft) -> BoxFuture<'static, Result<(), String>> {
        let it = self.clone();
        Box::pin(async move {
            let _turn = it.turn.lock().await;
            put(&it.key, draft).await.map_err(|why| words(&why))
        })
    }

    fn get(&self) -> BoxFuture<'static, Result<Option<Draft>, String>> {
        let it = self.clone();
        Box::pin(async move {
            let _turn = it.turn.lock().await;
            // (a browser that keeps nothing says so once there is something to keep)
            let blob = match get(&it.key).await {
                Ok(Some(blob)) => blob,
                Ok(None) => return Ok(None),
                Err(why) => {
                    web_sys::console::warn_1(&why);
                    return Ok(None);
                }
            };
            if blob.size() > MAX_BYTES {
                return Err(DAMAGED.into());
            }
            let bytes = JsFuture::from(blob.array_buffer()).await;
            let bytes = bytes.map_err(|_| DAMAGED.to_owned())?;
            Draft::read(&Uint8Array::new(&bytes).to_vec()).map(Some)
        })
    }

    fn clear(&self, id: Option<u64>) -> BoxFuture<'static, Result<(), String>> {
        let it = self.clone();
        Box::pin(async move {
            let _turn = it.turn.lock().await;
            clear(&it.key, id).await.map_err(|why| words(&why))
        })
    }
}

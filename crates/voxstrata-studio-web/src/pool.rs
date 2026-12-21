//! The decode pool: workers (one wasm instance each) that fetch and decode the bricks of the
//! sources a description names and the tiles of slides, and hand them back as transferred
//! buffers, so that neither the page's thread nor the render worker decodes. The loaders of the
//! thread that starts the pool (the render worker, or the page where no worker draws) read
//! through it ([`voxstrata_studio::set_reader`], [`voxstrata_studio::set_tile_reader`]).

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use futures_util::FutureExt;
use futures_util::future::{LocalBoxFuture, Shared};
use js_sys::{Array, Float32Array, Object, Reflect, Uint8Array, Uint32Array};
use voxstrata_render::volume::{Brick, BrickKey};
use voxstrata_render::{Rgba8Tile, TileKey};
use voxstrata_studio::bridge::{
    Asked, DataError, GuideSaid, SlideSpec, SourceDesc, SourceSpec, decode, encode, guide_heard,
    guide_said,
};
use voxstrata_studio::host::{Opened, open_spec, read_brick};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// The workers of a pool for a machine of `threads` hardware threads: all but two, at least two.
pub fn pool_size(threads: f64) -> u32 {
    (threads as u32).saturating_sub(2).max(2)
}

/// What a decode worker read.
enum Read {
    Brick(Brick),
    Tile(Rgba8Tile),
}

type Answer = Rc<RefCell<Option<Result<Read, DataError>>>>;

/// A read waiting for its worker's answer.
struct Waiting {
    answer: Answer,
    waker: Option<std::task::Waker>,
    member: usize,
}

struct Member {
    worker: web_sys::Worker,
    in_flight: usize,
    _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _onerror: Closure<dyn FnMut(web_sys::ErrorEvent)>,
}

struct Pool {
    members: Vec<Member>,
    waiting: HashMap<u32, Waiting>,
    next: u32,
}

thread_local! {
    static POOL: RefCell<Option<Pool>> = const { RefCell::new(None) };
}

fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

/// Start `size` decode workers (from `script`, the wasm `module`) and read through them.
pub fn start(module: &JsValue, size: u32, script: &str) -> Result<(), JsValue> {
    let mut members = Vec::new();
    for i in 0..size as usize {
        let options = web_sys::WorkerOptions::new();
        options.set_type(web_sys::WorkerType::Module);
        options.set_name(&format!("decode-{i}"));
        let worker = web_sys::Worker::new_with_options(script, &options)?;
        // where the page starts the pool (the render worker's stops with it)
        crate::leaving::stop_on_leaving(&worker);
        let onmessage = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
            move |event: web_sys::MessageEvent| answered(&event.data()),
        );
        worker.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
        let onerror =
            Closure::<dyn FnMut(web_sys::ErrorEvent)>::new(move |event: web_sys::ErrorEvent| {
                web_sys::console::error_1(
                    &format!("A decode worker failed: {}", event.message()).into(),
                );
            });
        worker.set_onerror(Some(onerror.as_ref().unchecked_ref()));
        let init = Object::new();
        Reflect::set(&init, &"module".into(), module)?;
        worker.post_message(&init)?;
        members.push(Member {
            worker,
            in_flight: 0,
            _onmessage: onmessage,
            _onerror: onerror,
        });
    }
    POOL.with(|p| {
        *p.borrow_mut() = Some(Pool {
            members,
            waiting: HashMap::new(),
            next: 1,
        })
    });
    voxstrata_studio::set_reader(read);
    voxstrata_studio::set_tile_reader(read_tile);
    Ok(())
}

/// Let the pool go (its element is let go): its workers terminated, each read waiting failed,
/// the sources its workers opened forgotten, the window's reads no longer sent to it.
pub fn let_go() {
    let pool = POOL.with(|p| p.borrow_mut().take());
    SOURCES.with(|s| s.borrow_mut().clear());
    // the readers through the pool gone with it
    voxstrata_studio::unset_reader();
    voxstrata_studio::unset_tile_reader();
    let Some(pool) = pool else {
        return;
    };
    for member in &pool.members {
        member.worker.terminate();
    }
    for (_, waiting) in pool.waiting {
        *waiting.answer.borrow_mut() = Some(Err(DataError::Failed("Studio was let go".into())));
        if let Some(waker) = waiting.waker {
            waker.wake();
        }
    }
}

/// A worker's answer: the texels of read `id`, or why it failed.
fn answered(data: &JsValue) {
    let Some(id) = field(data, "id").as_f64().map(|id| id as u32) else {
        return;
    };
    let rgba = field(data, "rgba").dyn_into::<Uint8Array>().ok();
    let result = match field(data, "texels").dyn_into::<Float32Array>() {
        // a slide's tile, rows by columns
        _ if let Some(rgba) = rgba => {
            let size = ["rows", "cols"].map(|k| field(data, k).as_f64().unwrap_or(0.0) as u32);
            Ok(Read::Tile(Rgba8Tile {
                size,
                pixels: rgba.to_vec(),
            }))
        }
        Ok(texels) => {
            // the guide as the decode worker made it: its words, or its tag
            let guide = field(data, "guide");
            let words = guide.dyn_ref::<Uint32Array>().map(Uint32Array::to_vec);
            guide_heard(guide.as_string().as_deref(), words)
                .map(|guide| {
                    Read::Brick(Brick {
                        texels: texels.to_vec(),
                        guide,
                    })
                })
                .map_err(DataError::Failed)
        }
        // why, as the decode worker said it (its cause kept)
        Err(_) => Err(match field(data, "error").dyn_into::<Uint8Array>() {
            Ok(bytes) => decode::<DataError>(&bytes.to_vec()).unwrap_or_else(DataError::Failed),
            Err(_) => DataError::Failed("a decode worker failed".to_owned()),
        }),
    };
    POOL.with(|p| {
        let mut p = p.borrow_mut();
        let Some(pool) = p.as_mut() else {
            return;
        };
        if let Some(waiting) = pool.waiting.remove(&id) {
            if let Some(m) = pool.members.get_mut(waiting.member) {
                m.in_flight = m.in_flight.saturating_sub(1);
            }
            *waiting.answer.borrow_mut() = Some(result);
            if let Some(waker) = waiting.waker {
                waker.wake();
            }
        }
    });
}

/// A read of the pool: done once its answer arrived.
struct Reading {
    id: u32,
    answer: Answer,
}

impl Future for Reading {
    type Output = Result<Read, DataError>;

    fn poll(
        self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        if let Some(result) = self.answer.borrow_mut().take() {
            return std::task::Poll::Ready(result);
        }
        POOL.with(|p| {
            if let Some(w) = p
                .borrow_mut()
                .as_mut()
                .and_then(|pool| pool.waiting.get_mut(&self.id))
            {
                w.waker = Some(cx.waker().clone());
            }
        });
        std::task::Poll::Pending
    }
}

/// Read brick `key` of the source `desc` describes in the least busy worker.
fn read(
    desc: &SourceDesc,
    key: BrickKey,
) -> Pin<Box<dyn Future<Output = Result<Brick, DataError>>>> {
    let reading = ask(&Asked::Brick(desc.spec.clone(), key));
    Box::pin(async move {
        match reading.await? {
            Read::Brick(brick) => Ok(brick),
            Read::Tile(_) => Err(DataError::Failed("a decode worker answered a tile".into())),
        }
    })
}

/// Read tile `key` of the slide `spec` names in the least busy worker.
fn read_tile(
    spec: &SlideSpec,
    key: TileKey,
) -> Pin<Box<dyn Future<Output = Result<Rgba8Tile, DataError>>>> {
    let reading = ask(&Asked::Tile(spec.clone(), key));
    Box::pin(async move {
        match reading.await? {
            Read::Tile(tile) => Ok(tile),
            Read::Brick(_) => Err(DataError::Failed("a decode worker answered a brick".into())),
        }
    })
}

/// Send `asked` to the least busy worker; its answer.
fn ask(asked: &Asked) -> Pin<Box<dyn Future<Output = Result<Read, DataError>>>> {
    let request = encode(asked);
    let sent = POOL.with(|p| {
        let mut p = p.borrow_mut();
        let pool = p.as_mut().ok_or("no decode pool")?;
        let member = (0..pool.members.len())
            .min_by_key(|&i| pool.members[i].in_flight)
            .ok_or("a decode pool of no worker")?;
        let id = pool.next;
        pool.next = pool.next.wrapping_add(1).max(1);
        let message = Object::new();
        let bytes = Uint8Array::from(&request[..]);
        Reflect::set(&message, &"id".into(), &id.into()).map_err(|_| "a message")?;
        Reflect::set(&message, &"request".into(), &bytes).map_err(|_| "a message")?;
        let transfer = Array::of1(&bytes.buffer());
        pool.members[member]
            .worker
            .post_message_with_transfer(&message, &transfer)
            .map_err(|_| "the decode worker took no message")?;
        pool.members[member].in_flight += 1;
        let answer: Answer = Rc::new(RefCell::new(None));
        pool.waiting.insert(
            id,
            Waiting {
                answer: answer.clone(),
                waker: None,
                member,
            },
        );
        Ok::<_, &str>(Reading { id, answer })
    });
    match sent {
        Ok(read) => Box::pin(read),
        Err(why) => Box::pin(std::future::ready(Err(DataError::Failed(why.to_owned())))),
    }
}

// --- in a decode worker ---------------------------------------------------------------------

type Opening = Shared<LocalBoxFuture<'static, Result<Opened, DataError>>>;

thread_local! {
    /// The sources this decode worker opened (or is opening), by where they are.
    static SOURCES: RefCell<HashMap<SourceSpec, Opening>> = RefCell::new(HashMap::new());
}

fn open(spec: &SourceSpec) -> Opening {
    SOURCES.with(|s| {
        s.borrow_mut()
            .entry(spec.clone())
            .or_insert_with(|| {
                let spec = spec.clone();
                async move { open_spec(&spec).await }.boxed_local().shared()
            })
            .clone()
    })
}

fn scope() -> web_sys::DedicatedWorkerGlobalScope {
    js_sys::global().unchecked_into()
}

/// A read for this decode worker (a message of the pool's): fetch and decode the brick, answer
/// with its texels (transferred) or why it failed.
#[wasm_bindgen]
pub fn decode_message(data: JsValue) {
    crate::errors::log_reads();
    let Some(id) = field(&data, "id").as_f64() else {
        return;
    };
    let Ok(bytes) = field(&data, "request").dyn_into::<Uint8Array>() else {
        return;
    };
    let request = decode::<Asked>(&bytes.to_vec());
    wasm_bindgen_futures::spawn_local(async move {
        let result = match request {
            Ok(Asked::Tile(spec, key)) => {
                let answer = Object::new();
                let _ = Reflect::set(&answer, &"id".into(), &id.into());
                let posted = match voxstrata_studio::slide::read_tile(spec, key).await {
                    Ok(tile) => {
                        let rgba = Uint8Array::from(&tile.pixels[..]);
                        let _ = Reflect::set(&answer, &"rgba".into(), &rgba);
                        let _ = Reflect::set(&answer, &"rows".into(), &tile.size[0].into());
                        let _ = Reflect::set(&answer, &"cols".into(), &tile.size[1].into());
                        scope().post_message_with_transfer(&answer, &Array::of1(&rgba.buffer()))
                    }
                    Err(why) => {
                        let why = Uint8Array::from(&encode(&why)[..]);
                        let _ = Reflect::set(&answer, &"error".into(), &why);
                        scope().post_message(&answer)
                    }
                };
                if let Err(e) = posted {
                    web_sys::console::error_1(&e);
                }
                return;
            }
            Ok(Asked::Brick(spec, key)) => match open(&spec).await {
                Ok(source) => read_brick(&source, key).await,
                Err(e) => {
                    // opened again at the next read (the server may answer then); said by its
                    // cause, as a read is
                    SOURCES.with(|s| s.borrow_mut().remove(&spec));
                    Err(e)
                }
            },
            Err(e) => {
                web_sys::console::error_1(&format!("A decode worker took no request: {e}").into());
                Err(DataError::Failed(
                    "a decode worker of the page did not understand the request; reload the page"
                        .to_owned(),
                ))
            }
        };
        let answer = Object::new();
        let _ = Reflect::set(&answer, &"id".into(), &id.into());
        let posted = match result {
            Ok(brick) => {
                // the texels and the guide made here, both transferred
                let texels = Float32Array::from(&brick.texels[..]);
                let _ = Reflect::set(&answer, &"texels".into(), &texels);
                let transfer = Array::of1(&texels.buffer());
                match guide_said(&brick.guide) {
                    GuideSaid::Words(words) => {
                        let words = Uint32Array::from(words);
                        let _ = Reflect::set(&answer, &"guide".into(), &words);
                        transfer.push(&words.buffer());
                    }
                    GuideSaid::Tag(tag) => {
                        let _ = Reflect::set(&answer, &"guide".into(), &tag.into());
                    }
                }
                scope().post_message_with_transfer(&answer, &transfer)
            }
            Err(why) => {
                let why = Uint8Array::from(&encode(&why)[..]);
                let _ = Reflect::set(&answer, &"error".into(), &why);
                scope().post_message(&answer)
            }
        };
        if let Err(e) = posted {
            web_sys::console::error_1(&e);
        }
    });
}

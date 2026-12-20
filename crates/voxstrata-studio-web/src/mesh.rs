//! The mesh worker: a worker (a wasm instance of its own) that holds the mesh store the page
//! opens, its mesh and its copy for the kernels, and makes the pieces the panels want on a
//! device of its own ([`voxstrata_studio::mesh_worker::MeshServer`]), so that the page's thread
//! neither decodes the mesh nor runs a kernel. The page asks through
//! [`voxstrata_studio::mesh_worker::set_mesh_link`].
//!
//! A worker that stops (a fault in its wasm) is started again at the next message, and given
//! the store the page opened before it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use futures_util::FutureExt;
use futures_util::future::{LocalBoxFuture, Shared};
use js_sys::{Array, Object, Reflect, Uint8Array};
use voxstrata_studio::bridge::{decode, encode};
use voxstrata_studio::mesh_worker::{Answered, FromMesh, MeshServer, NewGpu, ToMesh};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

type Answer = Rc<RefCell<Option<Result<Vec<u8>, String>>>>;

/// A message waiting for the worker's answer.
struct Waiting {
    answer: Answer,
    waker: Option<std::task::Waker>,
}

/// The page's side: the worker, the messages it has not answered.
struct Link {
    script: String,
    module: JsValue,
    worker: Option<Running>,
    /// The store's opening, sent again to a worker started again.
    open: Option<Vec<u8>>,
    waiting: HashMap<u32, Waiting>,
    next: u32,
}

struct Running {
    worker: web_sys::Worker,
    _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _onerror: Closure<dyn FnMut(web_sys::ErrorEvent)>,
}

thread_local! {
    static LINK: RefCell<Option<Link>> = const { RefCell::new(None) };
}

fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

/// Hold the mesh stores the page opens in a mesh worker (from `script`, the wasm `module`).
pub fn start(module: &JsValue, script: &str) {
    LINK.with(|l| {
        *l.borrow_mut() = Some(Link {
            script: script.to_owned(),
            module: module.clone(),
            worker: None,
            open: None,
            waiting: HashMap::new(),
            next: 1,
        })
    });
    voxstrata_studio::mesh_worker::set_mesh_link(ask);
}

/// A worker started from the link's script.
fn run(link: &Link) -> Result<Running, JsValue> {
    let options = web_sys::WorkerOptions::new();
    options.set_type(web_sys::WorkerType::Module);
    options.set_name("mesh");
    let worker = web_sys::Worker::new_with_options(&link.script, &options)?;
    let onmessage =
        Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            answered(&event.data())
        });
    worker.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
    let onerror =
        Closure::<dyn FnMut(web_sys::ErrorEvent)>::new(move |event: web_sys::ErrorEvent| {
            stopped(&event.message());
        });
    worker.set_onerror(Some(onerror.as_ref().unchecked_ref()));
    let init = Object::new();
    Reflect::set(&init, &"module".into(), &link.module)?;
    worker.post_message(&init)?;
    Ok(Running {
        worker,
        _onmessage: onmessage,
        _onerror: onerror,
    })
}

/// The worker stopped: what it was asked fails, the next message starts another.
fn stopped(why: &str) {
    web_sys::console::error_1(&format!("The mesh worker stopped: {why}").into());
    let waiting = LINK.with(|l| {
        let mut l = l.borrow_mut();
        let Some(link) = l.as_mut() else {
            return Vec::new();
        };
        if let Some(running) = link.worker.take() {
            running.worker.terminate();
        }
        link.waiting.drain().map(|(_, w)| w).collect()
    });
    for w in waiting {
        *w.answer.borrow_mut() = Some(Err(format!("the mesh worker stopped: {why}")));
        if let Some(waker) = w.waker {
            waker.wake();
        }
    }
}

/// The worker's answer to message `id`.
fn answered(data: &JsValue) {
    let Some(id) = field(data, "id").as_f64().map(|id| id as u32) else {
        return;
    };
    let result = match field(data, "answer").dyn_into::<Uint8Array>() {
        Ok(bytes) => Ok(bytes.to_vec()),
        Err(_) => Err(field(data, "error")
            .as_string()
            .unwrap_or_else(|| "the mesh worker failed".to_owned())),
    };
    let waiting = LINK.with(|l| l.borrow_mut().as_mut()?.waiting.remove(&id));
    if let Some(w) = waiting {
        *w.answer.borrow_mut() = Some(result);
        if let Some(waker) = w.waker {
            waker.wake();
        }
    }
}

/// Post `bytes` as message `id` to `worker`.
fn post(worker: &web_sys::Worker, id: u32, bytes: &[u8]) -> Result<(), JsValue> {
    let message = Object::new();
    let bytes = Uint8Array::from(bytes);
    Reflect::set(&message, &"id".into(), &id.into())?;
    Reflect::set(&message, &"request".into(), &bytes)?;
    worker.post_message_with_transfer(&message, &Array::of1(&bytes.buffer()))
}

/// A message's answer: there once the worker answered.
struct Asked {
    id: u32,
    answer: Answer,
}

impl std::future::Future for Asked {
    type Output = Result<Vec<u8>, String>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        if let Some(result) = self.answer.borrow_mut().take() {
            return std::task::Poll::Ready(result);
        }
        LINK.with(|l| {
            if let Some(w) = l
                .borrow_mut()
                .as_mut()
                .and_then(|link| link.waiting.get_mut(&self.id))
            {
                w.waker = Some(cx.waker().clone());
            }
        });
        std::task::Poll::Pending
    }
}

/// Send `request` (a [`ToMesh`]'s bytes) to the worker, started (and given the store) where it
/// is not running; its answer.
fn ask(request: Vec<u8>) -> Answered {
    let sent = LINK.with(|l| {
        let mut l = l.borrow_mut();
        let link = l.as_mut().ok_or("no mesh worker")?;
        if matches!(decode::<ToMesh>(&request), Ok(ToMesh::Open { .. })) {
            link.open = Some(request.clone());
        }
        if link.worker.is_none() {
            let running = run(link).map_err(|e| format!("the mesh worker: {e:?}"))?;
            // a worker started again holds the store first (its answer is not waited for)
            if let Some(open) = link.open.clone().filter(|o| *o != request) {
                post(&running.worker, 0, &open).map_err(|e| format!("{e:?}"))?;
            }
            link.worker = Some(running);
        }
        let id = link.next;
        link.next = link.next.wrapping_add(1).max(1);
        let worker = &link.worker.as_ref().ok_or("no mesh worker")?.worker;
        post(worker, id, &request)
            .map_err(|e| format!("the mesh worker took no message: {e:?}"))?;
        let answer: Answer = Rc::new(RefCell::new(None));
        link.waiting.insert(
            id,
            Waiting {
                answer: answer.clone(),
                waker: None,
            },
        );
        Ok::<_, String>(Asked { id, answer })
    });
    match sent {
        Ok(asked) => Box::pin(asked),
        Err(why) => Box::pin(std::future::ready(Err(why))),
    }
}

// --- in the mesh worker ---------------------------------------------------------------------

type Holding = Shared<LocalBoxFuture<'static, Result<Rc<MeshServer>, String>>>;

thread_local! {
    /// The store this worker holds (or is opening).
    static SERVER: RefCell<Option<Holding>> = const { RefCell::new(None) };
}

fn scope() -> web_sys::DedicatedWorkerGlobalScope {
    js_sys::global().unchecked_into()
}

/// A device of this worker's for the kernels; none where it has no WebGPU.
fn new_gpu() -> NewGpu {
    Box::pin(async {
        match crate::worker::device().await {
            Ok((_, _, gpu)) => Some(gpu),
            Err(why) => {
                web_sys::console::warn_1(
                    &format!("The mesh's pieces are made without a device: {why}").into(),
                );
                None
            }
        }
    })
}

/// Answer `request`: hold the store it opens, or answer with the store held.
async fn answer(request: ToMesh) -> FromMesh {
    if let ToMesh::Open { url, token } = &request {
        let (url, token) = (url.clone(), token.clone());
        let holding: Holding = async move {
            MeshServer::open_url(&url, token, Some(new_gpu))
                .await
                .map(Rc::new)
        }
        .boxed_local()
        .shared();
        SERVER.with(|s| *s.borrow_mut() = Some(holding.clone()));
        return FromMesh::Opened(holding.await.map(|server| server.state()));
    }
    let Some(holding) = SERVER.with(|s| s.borrow().clone()) else {
        return FromMesh::Opened(Err("the mesh worker holds no store".to_owned()));
    };
    match holding.await {
        Ok(server) => server.answer(request).await,
        Err(why) => FromMesh::Opened(Err(why)),
    }
}

/// A message of the page's to the mesh worker: answer it with the bytes of a [`FromMesh`]
/// (transferred).
#[wasm_bindgen]
pub fn mesh_worker_message(data: JsValue) {
    let Some(id) = field(&data, "id").as_f64() else {
        return;
    };
    let Ok(bytes) = field(&data, "request").dyn_into::<Uint8Array>() else {
        return;
    };
    let request = decode::<ToMesh>(&bytes.to_vec());
    wasm_bindgen_futures::spawn_local(async move {
        let reply = Object::new();
        let _ = Reflect::set(&reply, &"id".into(), &id.into());
        let posted = match request {
            Ok(request) => {
                let bytes = Uint8Array::from(&encode(&answer(request).await)[..]);
                let _ = Reflect::set(&reply, &"answer".into(), &bytes);
                scope().post_message_with_transfer(&reply, &Array::of1(&bytes.buffer()))
            }
            Err(why) => {
                let _ = Reflect::set(&reply, &"error".into(), &why.into());
                scope().post_message(&reply)
            }
        };
        if let Err(e) = posted {
            web_sys::console::error_1(&e);
        }
    });
}

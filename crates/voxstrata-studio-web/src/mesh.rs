//! The mesh worker: a worker (a wasm instance of its own) that holds the mesh store the page
//! opens, its mesh and its copy for the kernels, and makes the pieces the panels want on a
//! device of its own ([`voxstrata_studio::mesh_worker::MeshServer`]), so that the page's thread
//! neither decodes the mesh nor runs a kernel. The page asks through
//! [`voxstrata_studio::mesh_worker::set_mesh_link`].
//!
//! A worker that stops (a fault in its wasm), or neither answers a message nor says it is alive
//! in time (a hang, or a fault which never reached the page), is started again: at once where
//! messages wait, else for the next message. Every worker started is given the store the page
//! opened first, then asked again what was not answered
//! ([`voxstrata_studio::mesh_worker::Unanswered`]). A worker busy says it is alive every
//! [`ALIVE_EVERY_MS`](voxstrata_studio::mesh_worker::ALIVE_EVERY_MS); a message it leaves
//! unanswered for long though alive ([`ANSWER_CAP`](voxstrata_studio::mesh_worker::ANSWER_CAP)
//! deadlines) is sent to it again, and then fails with why.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use futures_util::FutureExt;
use futures_util::future::{LocalBoxFuture, Shared};
use js_sys::{Array, Object, Reflect, Uint8Array};
use voxstrata_studio::bridge::{decode, encode};
use voxstrata_studio::mesh_worker::{
    ALIVE_EVERY_MS, Answered, FromMesh, LiveAsk, LiveRange, LiveRead, LiveReading, MeshServer,
    NewGpu, Spawned, Stopped, ToMesh, Unanswered, answer_live,
};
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
    /// The last worker stopped, terminated: kept until the next stops (its handlers may be
    /// running when it stops).
    retired: Option<Running>,
    /// The messages sent and not answered, and the store's opening.
    book: Unanswered,
    waiting: HashMap<u32, Waiting>,
    /// Looks for a message not answered in time, every second.
    _watch: Option<(i32, Closure<dyn FnMut()>)>,
}

struct Running {
    worker: web_sys::Worker,
    _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _onerror: Closure<dyn FnMut(web_sys::ErrorEvent)>,
}

thread_local! {
    static LINK: RefCell<Option<Link>> = const { RefCell::new(None) };
    /// The render worker, which the page links to each mesh worker it starts.
    static RENDER: RefCell<Option<web_sys::Worker>> = const { RefCell::new(None) };
}

/// Link the render worker `render` to the mesh worker (the one running now, and each started
/// later): the render worker asks it for the bricks of a mesh's volume directly
/// ([`crate::mesh_port`]).
pub fn link_render_worker(render: web_sys::Worker) {
    RENDER.with(|r| *r.borrow_mut() = Some(render));
    LINK.with(|l| {
        if let Some(running) = l.borrow().as_ref().and_then(|link| link.worker.as_ref()) {
            connect(&running.worker);
        }
    });
}

/// Give the mesh worker `mesh` and the render worker the two ports of a new channel, where the
/// page has a render worker.
fn connect(mesh: &web_sys::Worker) {
    let Some(render) = RENDER.with(|r| r.borrow().clone()) else {
        return;
    };
    let linked = (|| {
        let channel = web_sys::MessageChannel::new()?;
        let (to_render, to_mesh) = (channel.port1(), channel.port2());
        let message = Object::new();
        Reflect::set(&message, &"port".into(), &to_render)?;
        mesh.post_message_with_transfer(&message, &Array::of1(&to_render))?;
        let message = Object::new();
        Reflect::set(&message, &"meshPort".into(), &to_mesh)?;
        render.post_message_with_transfer(&message, &Array::of1(&to_mesh))
    })();
    if let Err(e) = linked {
        web_sys::console::error_2(
            &"the render worker could not be linked to the mesh worker".into(),
            &e,
        );
    }
}

fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

/// Hold the mesh stores the page opens in a mesh worker (from `script`, the wasm `module`).
pub fn start(module: &JsValue, script: &str) {
    let watch = Closure::<dyn FnMut()>::new(|| {
        let overdue = LINK.with(|l| {
            l.borrow()
                .as_ref()
                .is_some_and(|link| link.book.overdue(js_sys::Date::now()))
        });
        if overdue {
            stopped(Stopped::Silent, "it did not answer in time");
        } else {
            capped();
        }
    });
    let watch = web_sys::window().and_then(|w| {
        w.set_interval_with_callback_and_timeout_and_arguments_0(
            watch.as_ref().unchecked_ref(),
            1000,
        )
        .ok()
        .map(|id| (id, watch))
    });
    LINK.with(|l| {
        *l.borrow_mut() = Some(Link {
            script: script.to_owned(),
            module: module.clone(),
            worker: None,
            retired: None,
            book: Unanswered::default(),
            waiting: HashMap::new(),
            _watch: watch,
        })
    });
    voxstrata_studio::mesh_worker::set_mesh_link(ask);
}

/// Whether a mesh worker runs now (one is started for the first message that needs it).
pub fn worker_running() -> bool {
    LINK.with(|l| {
        l.borrow()
            .as_ref()
            .is_some_and(|link| link.worker.is_some())
    })
}

/// Let the mesh worker go (its element is let go): the watch for answers stopped, the worker
/// terminated, each message waiting for it failed; the next [`start`] begins anew.
pub fn let_go() {
    let link = LINK.with(|l| l.borrow_mut().take());
    RENDER.with(|r| r.borrow_mut().take());
    RESTARTS.with(|r| r.set(0));
    let Some(link) = link else {
        return;
    };
    if let (Some((id, _)), Some(window)) = (&link._watch, web_sys::window()) {
        window.clear_interval_with_handle(*id);
    }
    for running in [&link.worker, &link.retired].into_iter().flatten() {
        running.worker.terminate();
    }
    for (_, waiting) in link.waiting {
        *waiting.answer.borrow_mut() = Some(Err("Studio was let go".to_owned()));
        if let Some(waker) = waiting.waker {
            waker.wake();
        }
    }
}

/// A worker started from the link's script.
fn run(link: &Link) -> Result<Running, JsValue> {
    let options = web_sys::WorkerOptions::new();
    options.set_type(web_sys::WorkerType::Module);
    options.set_name("mesh");
    let worker = web_sys::Worker::new_with_options(&link.script, &options)?;
    crate::leaving::stop_on_leaving(&worker);
    let onmessage =
        Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            answered(&event.data())
        });
    worker.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
    let onerror =
        Closure::<dyn FnMut(web_sys::ErrorEvent)>::new(move |event: web_sys::ErrorEvent| {
            stopped(Stopped::Ended, &event.message());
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

/// Start a worker for `link`, given the store first and then each message not answered
/// ([`Unanswered::restart`]; the opening left out where `opening` is the message about to be
/// sent): the messages which fail.
fn spawn(link: &mut Link, opening: bool) -> Spawned {
    let restart = link.book.restart(js_sys::Date::now());
    let mut failed = Spawned {
        asked_out: restart.failed,
        ..Spawned::default()
    };
    let post: Vec<_> = restart
        .post
        .into_iter()
        .filter(|(id, _)| !(opening && *id == 0))
        .collect();
    match run(link) {
        Ok(running) => {
            for (id, bytes) in &post {
                if let Err(e) = post_to(&running.worker, *id, bytes)
                    && *id != 0
                {
                    web_sys::console::error_2(&"The mesh worker took no message:".into(), &e);
                    failed.not_taken.push(*id);
                }
            }
            connect(&running.worker);
            link.worker = Some(running);
        }
        Err(e) => {
            web_sys::console::error_2(&"The mesh worker could not be started:".into(), &e);
            failed.not_started.extend(post.iter().map(|(id, _)| *id));
        }
    }
    failed
}

/// The worker stopped (or did not answer in time): another is started at once where messages
/// wait (else for the next), given the store and asked again what was not answered; what was
/// asked [`SENDS`] times fails.
///
/// [`SENDS`]: voxstrata_studio::mesh_worker::SENDS
fn stopped(how: Stopped, why: &str) {
    web_sys::console::error_1(&format!("The mesh worker stopped: {why}").into());
    RESTARTS.with(|r| r.set(r.get() + 1));
    let failed = LINK.with(|l| {
        let mut l = l.borrow_mut();
        let Some(link) = l.as_mut() else {
            return Vec::new();
        };
        if let Some(running) = link.worker.take() {
            running.worker.terminate();
            link.retired = Some(running);
        }
        let spawned = if link.book.waiting() || link.book.port_waits() {
            spawn(link, false)
        } else {
            Spawned::default()
        };
        // each with what happened to it: the console has the browser's words
        spawned
            .failed(how)
            .into_iter()
            .filter_map(|(id, why)| {
                link.book.answered(id);
                Some((link.waiting.remove(&id)?, why))
            })
            .collect::<Vec<_>>()
    });
    // the console says why messages failed, each reason once (as of a worker which is alive
    // and does not answer: `capped`)
    let mut said: Vec<&str> = Vec::new();
    for (_, why) in &failed {
        if !said.contains(&why.as_str()) {
            said.push(why);
            web_sys::console::error_1(&format!("The mesh worker failed: {why}.").into());
        }
    }
    for (w, why) in failed {
        *w.answer.borrow_mut() = Some(Err(why));
        if let Some(waker) = w.waker {
            waker.wake();
        }
    }
}

/// The messages the worker, alive, has not answered within the cap
/// ([`ANSWER_CAP`](voxstrata_studio::mesh_worker::ANSWER_CAP) deadlines): sent again to it,
/// and where sent again already, failed with why.
fn capped() {
    let (failed, why) = LINK.with(|l| {
        let mut l = l.borrow_mut();
        let Some(link) = l.as_mut() else {
            return (Vec::new(), String::new());
        };
        let capped = link.book.capped(js_sys::Date::now());
        let mut failed: Vec<u32> = capped.failed;
        for (id, bytes) in &capped.again {
            web_sys::console::warn_1(
                &format!("The mesh worker has not answered message {id} in time: asked again")
                    .into(),
            );
            let posted = link
                .worker
                .as_ref()
                .is_some_and(|running| post_to(&running.worker, *id, bytes).is_ok());
            if !posted {
                link.book.answered(*id);
                failed.push(*id);
            }
        }
        let failed: Vec<Waiting> = failed
            .into_iter()
            .filter_map(|id| link.waiting.remove(&id))
            .collect();
        (failed, link.book.capped_why())
    });
    if failed.is_empty() {
        return;
    }
    web_sys::console::error_1(&format!("The mesh worker failed: {why}.").into());
    for w in failed {
        *w.answer.borrow_mut() = Some(Err(why.clone()));
        if let Some(waker) = w.waker {
            waker.wake();
        }
    }
}

/// The worker's answer to message `id`, or its saying that it is alive.
fn answered(data: &JsValue) {
    if crate::errors::kept_from(data) {
        return;
    }
    LINK.with(|l| {
        if let Some(link) = l.borrow_mut().as_mut() {
            link.book.alive(js_sys::Date::now());
        }
    });
    if field(data, "alive").is_truthy() {
        return;
    }
    if let Some(read) = field(data, "read").as_f64() {
        read_for_the_worker(read, data);
        return;
    }
    let Some(id) = field(data, "id").as_f64().map(|id| id as u32) else {
        return;
    };
    let result = match field(data, "answer").dyn_into::<Uint8Array>() {
        Ok(bytes) => Ok(bytes.to_vec()),
        Err(_) => Err(field(data, "error")
            .as_string()
            .unwrap_or_else(|| "the mesh worker failed".to_owned())),
    };
    let waiting = LINK.with(|l| {
        let mut l = l.borrow_mut();
        let link = l.as_mut()?;
        link.book.answered(id);
        link.waiting.remove(&id)
    });
    if let Some(w) = waiting {
        *w.answer.borrow_mut() = Some(result);
        if let Some(waker) = w.waker {
            waker.wake();
        }
    }
}

/// Answer the worker's read `read` of a key of the page's run ([`LiveAsk`] as [`ask_of`]
/// posts it): `bytes` (transferred), `at`, `missing`, or `error`.
fn read_for_the_worker(read: f64, data: &JsValue) {
    let reply = Object::new();
    let _ = Reflect::set(&reply, &"readAnswer".into(), &read.into());
    let mut transfer = Array::new();
    let answer = match ask_of(data) {
        Some(ask) => answer_live(&ask),
        None => LiveRead::Failed("the mesh worker's read was not understood".to_owned()),
    };
    match answer {
        LiveRead::Bytes(bytes) => {
            let bytes = Uint8Array::from(&bytes[..]);
            transfer = Array::of1(&bytes.buffer());
            let _ = Reflect::set(&reply, &"bytes".into(), &bytes);
        }
        LiveRead::At(at) => {
            let _ = Reflect::set(&reply, &"at".into(), &at.into());
        }
        LiveRead::Missing => {
            let _ = Reflect::set(&reply, &"missing".into(), &true.into());
        }
        LiveRead::Failed(why) => {
            let _ = Reflect::set(&reply, &"error".into(), &why.into());
        }
    }
    LINK.with(|l| {
        if let Some(running) = l.borrow().as_ref().and_then(|link| link.worker.as_ref())
            && let Err(e) = running.worker.post_message_with_transfer(&reply, &transfer)
        {
            web_sys::console::error_1(&e);
        }
    });
}

/// The read a message of the worker's asks: `run`, `key`, and `start` and `len`, `suffix` or
/// `modified` (else all of the key).
fn ask_of(data: &JsValue) -> Option<LiveAsk> {
    let run = field(data, "run").as_f64()? as u32;
    let key = field(data, "key").as_string()?;
    let range = if field(data, "modified").is_truthy() {
        LiveRange::Modified
    } else if let (Some(start), Some(len)) =
        (field(data, "start").as_f64(), field(data, "len").as_f64())
    {
        LiveRange::At {
            start: start as u64,
            len: len as u64,
        }
    } else if let Some(n) = field(data, "suffix").as_f64() {
        LiveRange::Suffix(n as u64)
    } else {
        LiveRange::All
    };
    Some(LiveAsk { run, key, range })
}

/// Post `bytes` as message `id` to `worker`.
fn post_to(worker: &web_sys::Worker, id: u32, bytes: &[u8]) -> Result<(), JsValue> {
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
    let idle = LINK.with(|l| {
        l.borrow()
            .as_ref()
            .is_some_and(|link| link.worker.is_none())
    });
    if idle && ToMesh::is_idle_close(&request) {
        // nothing open to close where no worker runs: none started for it
        let done = voxstrata_studio::bridge::encode(&FromMesh::Done);
        return Box::pin(std::future::ready(Ok(done)));
    }
    let sent = LINK.with(|l| {
        let mut l = l.borrow_mut();
        let link = l.as_mut().ok_or("no mesh worker")?;
        if link.worker.is_none() {
            // a worker started for this message (the first, or the first after one stopped
            // while nothing waited) holds the store first
            spawn(link, ToMesh::is_open(&request));
        }
        let worker = &link
            .worker
            .as_ref()
            .ok_or("the mesh worker could not be started; reload the page to try again")?
            .worker;
        let id = link.book.send(request.clone(), js_sys::Date::now());
        if let Err(e) = post_to(worker, id, &request) {
            link.book.answered(id);
            web_sys::console::error_2(&"The mesh worker took no message:".into(), &e);
            return Err(
                "the mesh worker took no message; reload the page to start it again".to_owned(),
            );
        }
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

/// The render worker has waited since `since` (ms; none: it waits for nothing) for the
/// worker's answers over its port.
pub fn port_waiting(since: Option<f64>) {
    LINK.with(|l| {
        if let Some(link) = l.borrow_mut().as_mut() {
            link.book.port_waiting(since);
        }
    });
}

/// A message no longer waited for (its future was dropped) is forgotten: neither sent again to
/// a worker started again nor taken for unanswered.
impl Drop for Asked {
    fn drop(&mut self) {
        let _ = LINK.try_with(|l| {
            if let Ok(mut l) = l.try_borrow_mut()
                && let Some(link) = l.as_mut()
                && link.waiting.remove(&self.id).is_some()
            {
                link.book.answered(self.id);
            }
        });
    }
}

thread_local! {
    /// How often the page started a worker again.
    static RESTARTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// How often the page started its mesh worker again (after it stopped or did not answer).
pub fn restarts() -> u32 {
    RESTARTS.with(std::cell::Cell::get)
}

/// Hang the running worker (for the page's tests) and take it for stopped once a message
/// waits `deadline_ms`.
pub fn stall(deadline_ms: f64) {
    LINK.with(|l| {
        let mut l = l.borrow_mut();
        let Some(link) = l.as_mut() else {
            return;
        };
        link.book.set_deadline(deadline_ms);
        if let Some(running) = &link.worker {
            let message = Object::new();
            let _ = Reflect::set(&message, &"stall".into(), &true.into());
            let _ = running.worker.post_message(&message);
        }
    });
}

/// Take the running worker for stopped while it waits for nothing (for the page's tests): the
/// next message starts another.
pub fn stop() {
    stopped(Stopped::Ended, "stopped for the page's tests");
}

/// Keep the running worker busy (alive) for `busy_ms` before it answers, take it for stopped
/// when a message waits `deadline_ms` without its saying it is alive, and wait `cap_ms` at most
/// for an answer (0: [`ANSWER_CAP`](voxstrata_studio::mesh_worker::ANSWER_CAP) deadlines) (for
/// the page's tests): a worker busy but alive is not started again.
pub fn slow(deadline_ms: f64, cap_ms: f64, busy_ms: f64) {
    LINK.with(|l| {
        let mut l = l.borrow_mut();
        let Some(link) = l.as_mut() else {
            return;
        };
        link.book.set_deadline(deadline_ms);
        link.book.set_cap((cap_ms > 0.0).then_some(cap_ms));
        if let Some(running) = &link.worker {
            let message = Object::new();
            let _ = Reflect::set(&message, &"slow".into(), &busy_ms.into());
            let _ = running.worker.post_message(&message);
        }
    });
}

// --- in the mesh worker ---------------------------------------------------------------------

thread_local! {
    /// Until when (ms) this worker is kept busy before it answers (for the page's tests).
    static SLOW_UNTIL: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// The messages this worker is answering.
    static BUSY: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Says the worker is alive while it is busy, every [`ALIVE_EVERY_MS`].
    static PULSE: RefCell<Option<Closure<dyn FnMut()>>> = const { RefCell::new(None) };
}

/// Say that this worker is alive every [`ALIVE_EVERY_MS`] while it answers a message: the page
/// waits for a worker busy, and takes one silent for stopped.
fn pulse() {
    PULSE.with(|p| {
        let mut p = p.borrow_mut();
        if p.is_some() {
            return;
        }
        let beat = Closure::<dyn FnMut()>::new(|| {
            if BUSY.with(std::cell::Cell::get) > 0 {
                let message = Object::new();
                let _ = Reflect::set(&message, &"alive".into(), &true.into());
                let _ = scope().post_message(&message);
            }
        });
        let _ = scope().set_interval_with_callback_and_timeout_and_arguments_0(
            beat.as_ref().unchecked_ref(),
            ALIVE_EVERY_MS,
        );
        *p = Some(beat);
    });
}

/// A future ready after `ms` in this worker.
async fn sleep(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let _ = scope().set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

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
    crate::errors::in_a_worker();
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

thread_local! {
    /// The reads of the page's run's store asked of the page, by their number.
    static READS: RefCell<(u32, HashMap<u32, Read>)> = RefCell::new((0, HashMap::new()));
}

/// A read asked of the page: its answer once there, and who waits for it.
#[derive(Default)]
struct Read {
    answer: Option<LiveRead>,
    waker: Option<std::task::Waker>,
}

/// The page's answer to read `number`.
struct PageRead {
    number: u32,
}

impl std::future::Future for PageRead {
    type Output = LiveRead;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<LiveRead> {
        READS.with(|r| {
            let mut r = r.borrow_mut();
            let Some(read) = r.1.get_mut(&self.number) else {
                return std::task::Poll::Ready(LiveRead::Failed("the read was lost".to_owned()));
            };
            match read.answer.take() {
                Some(answer) => {
                    r.1.remove(&self.number);
                    std::task::Poll::Ready(answer)
                }
                None => {
                    read.waker = Some(cx.waker().clone());
                    std::task::Poll::Pending
                }
            }
        })
    }
}

/// Ask the page for `ask` (a key of its run's store): the worker holds none of its keys.
fn read_from_the_page(ask: LiveAsk) -> LiveReading {
    let number = READS.with(|r| {
        let mut r = r.borrow_mut();
        r.0 = r.0.wrapping_add(1);
        let number = r.0;
        r.1.insert(number, Read::default());
        number
    });
    let message = Object::new();
    let _ = Reflect::set(&message, &"read".into(), &number.into());
    let _ = Reflect::set(&message, &"run".into(), &ask.run.into());
    let _ = Reflect::set(&message, &"key".into(), &ask.key.into());
    match ask.range {
        LiveRange::All => {}
        LiveRange::At { start, len } => {
            let _ = Reflect::set(&message, &"start".into(), &(start as f64).into());
            let _ = Reflect::set(&message, &"len".into(), &(len as f64).into());
        }
        LiveRange::Suffix(n) => {
            let _ = Reflect::set(&message, &"suffix".into(), &(n as f64).into());
        }
        LiveRange::Modified => {
            let _ = Reflect::set(&message, &"modified".into(), &true.into());
        }
    }
    if let Err(e) = scope().post_message(&message) {
        READS.with(|r| r.borrow_mut().1.remove(&number));
        let why = format!("the page took no read: {e:?}");
        return Box::pin(std::future::ready(LiveRead::Failed(why)));
    }
    Box::pin(PageRead { number })
}

/// The page's answer to a read of its run's store (`readAnswer`: its number).
fn read_answered(number: u32, data: &JsValue) {
    let answer = if let Ok(bytes) = field(data, "bytes").dyn_into::<Uint8Array>() {
        LiveRead::Bytes(bytes.to_vec())
    } else if let Some(at) = field(data, "at").as_f64() {
        LiveRead::At(at)
    } else if field(data, "missing").is_truthy() {
        LiveRead::Missing
    } else {
        LiveRead::Failed(
            field(data, "error")
                .as_string()
                .unwrap_or_else(|| "the page could not read the run's store".to_owned()),
        )
    };
    let waker = READS.with(|r| {
        let mut r = r.borrow_mut();
        let read = r.1.get_mut(&number)?;
        read.answer = Some(answer);
        read.waker.take()
    });
    if let Some(waker) = waker {
        waker.wake();
    }
}

/// Answer `request`: hold the store it opens, or answer with the store held.
async fn answer(request: ToMesh) -> FromMesh {
    // the page's voxels: read from the page, whatever mesh store this worker holds
    if let ToMesh::LiveBrick { run, field, key } = &request {
        return FromMesh::Brick(
            voxstrata_studio::live_voxels::brick(*run, field, *key, Some(read_from_the_page)).await,
        );
    }
    if let ToMesh::CloseLive { run } = &request {
        voxstrata_studio::live_voxels::close(*run);
        return FromMesh::Done;
    }
    // a study of the builder's: no store
    if let ToMesh::Check(ask) = &request {
        return FromMesh::Checked(voxstrata_studio::builder::checks::answer(ask));
    }
    if let ToMesh::Supplied { bytes, dimension } = &request {
        let answer = voxstrata_studio::builder::supplied::answer(bytes, *dimension).await;
        return FromMesh::Supplied(answer);
    }
    let opening = match &request {
        ToMesh::Open { url, token } => {
            let (url, token) = (url.clone(), token.clone());
            Some(
                async move {
                    MeshServer::open_url(&url, token, Some(new_gpu))
                        .await
                        .map(Rc::new)
                }
                .boxed_local(),
            )
        }
        ToMesh::OpenLive { run } => {
            let run = *run;
            Some(
                async move {
                    MeshServer::open_live(run, read_from_the_page, Some(new_gpu))
                        .await
                        .map(Rc::new)
                }
                .boxed_local(),
            )
        }
        _ => None,
    };
    if let Some(opening) = opening {
        let holding: Holding = opening.shared();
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
    if field(&data, "stall").is_truthy() {
        // a hang, as a fault which never reaches the page (for the page's tests)
        loop {
            std::hint::spin_loop();
        }
    }
    if let Some(ms) = field(&data, "slow").as_f64() {
        SLOW_UNTIL.with(|s| s.set(js_sys::Date::now() + ms));
        return;
    }
    if let Some(number) = field(&data, "readAnswer").as_f64() {
        read_answered(number as u32, &data);
        return;
    }
    if let Ok(port) = field(&data, "port").dyn_into::<web_sys::MessagePort>() {
        serve(port);
        return;
    }
    let Some(id) = field(&data, "id").as_f64() else {
        return;
    };
    let Ok(bytes) = field(&data, "request").dyn_into::<Uint8Array>() else {
        return;
    };
    let request = decode::<ToMesh>(&bytes.to_vec());
    pulse();
    BUSY.with(|b| b.set(b.get() + 1));
    wasm_bindgen_futures::spawn_local(async move {
        let reply = Object::new();
        let _ = Reflect::set(&reply, &"id".into(), &id.into());
        // kept busy (for the page's tests), awake all the while
        while js_sys::Date::now() < SLOW_UNTIL.with(std::cell::Cell::get) {
            sleep(100).await;
        }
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
        BUSY.with(|b| b.set(b.get().saturating_sub(1)));
        if let Err(e) = posted {
            web_sys::console::error_1(&e);
        }
    });
}

/// A port and its handler.
type Served = (
    web_sys::MessagePort,
    Closure<dyn FnMut(web_sys::MessageEvent)>,
);

thread_local! {
    /// The render worker's port and its handler.
    static SERVED: RefCell<Option<Served>> = const { RefCell::new(None) };
}

/// Answer the render worker's messages over `port` (the bricks of a mesh's volume), each with
/// the bytes of a [`FromMesh`] (transferred).
fn serve(port: web_sys::MessagePort) {
    let reply_to = port.clone();
    let onmessage =
        Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            let data = event.data();
            let Some(id) = field(&data, "id").as_f64() else {
                return;
            };
            let Ok(bytes) = field(&data, "request").dyn_into::<Uint8Array>() else {
                return;
            };
            let request = decode::<ToMesh>(&bytes.to_vec());
            let port = reply_to.clone();
            pulse();
            BUSY.with(|b| b.set(b.get() + 1));
            wasm_bindgen_futures::spawn_local(async move {
                let reply = Object::new();
                let _ = Reflect::set(&reply, &"id".into(), &id.into());
                let posted = match request {
                    Ok(request) => {
                        let bytes = Uint8Array::from(&encode(&answer(request).await)[..]);
                        let _ = Reflect::set(&reply, &"answer".into(), &bytes);
                        port.post_message_with_transferable(&reply, &Array::of1(&bytes.buffer()))
                    }
                    Err(why) => {
                        let _ = Reflect::set(&reply, &"error".into(), &why.into());
                        port.post_message(&reply)
                    }
                };
                BUSY.with(|b| b.set(b.get().saturating_sub(1)));
                if let Err(e) = posted {
                    web_sys::console::error_1(&e);
                }
            });
        });
    port.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
    SERVED.with(|s| {
        if let Some((last, _)) = s.borrow_mut().replace((port, onmessage)) {
            last.close();
        }
    });
}

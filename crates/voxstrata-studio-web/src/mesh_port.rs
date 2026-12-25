//! The render worker's link to the mesh worker: a port of a `MessageChannel` the page made
//! between them, over which the render worker's loader asks for the bricks of a mesh's volume
//! ([`voxstrata_studio::host::described_opener_with_mesh`]) and the mesh worker answers with
//! them (their bytes transferred). The page's thread carries none of them: a brick being made
//! holds no frame of the page's.
//!
//! The page links each mesh worker it starts: a new port fails what the last one's worker did not
//! answer (the loader asks again), and asks the new worker from then on. Every second the render
//! worker tells the page since when it has waited for the mesh worker without an answer: the
//! page starts again a mesh worker silent to the render worker as one silent to the page.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use js_sys::{Array, Object, Reflect, Uint8Array};
use voxstrata_studio::mesh_worker::Answered;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

type Answer = Rc<RefCell<Option<Result<Vec<u8>, String>>>>;

/// A message waiting for its answer.
struct Waiting {
    answer: Answer,
    waker: Option<std::task::Waker>,
}

/// The port to the mesh worker and the messages it has not answered.
struct Port {
    port: web_sys::MessagePort,
    next: u32,
    waiting: HashMap<u32, Waiting>,
    /// When the first message since the worker's last answer was sent, ms (a message dropped
    /// unanswered and asked again keeps it).
    unanswered_since: Option<f64>,
    _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
}

thread_local! {
    static PORT: RefCell<Option<Port>> = const { RefCell::new(None) };
    /// Tells the page every second since when the render worker waits for the mesh worker.
    static TELL: RefCell<Option<Closure<dyn FnMut()>>> = const { RefCell::new(None) };
}

/// Since when (ms) the render worker has waited for the mesh worker without an answer; none
/// where it waits for nothing.
fn waiting_since() -> Option<f64> {
    PORT.with(|p| {
        let p = p.borrow();
        let port = p.as_ref()?;
        if port.waiting.is_empty() {
            None
        } else {
            port.unanswered_since
        }
    })
}

/// Tell the page every second since when the render worker waits for the mesh worker
/// (`{meshWaiting: ms}`, null once it waits for nothing).
fn tell_the_page() {
    TELL.with(|t| {
        let mut t = t.borrow_mut();
        if t.is_some() {
            return;
        }
        let told = std::rc::Rc::new(std::cell::Cell::new(false));
        let tell = Closure::<dyn FnMut()>::new(move || {
            let since = waiting_since();
            if since.is_none() && !told.get() {
                return;
            }
            told.set(since.is_some());
            let message = Object::new();
            let since = since.map_or(JsValue::NULL, JsValue::from_f64);
            let _ = Reflect::set(&message, &"meshWaiting".into(), &since);
            let scope: web_sys::DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
            let _ = scope.post_message(&message);
        });
        let scope: web_sys::DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
        let _ = scope.set_interval_with_callback_and_timeout_and_arguments_0(
            tell.as_ref().unchecked_ref(),
            1000,
        );
        *t = Some(tell);
    });
}

fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

/// Give `answer` to `waiting`, and wake what waits for it.
fn give(waiting: Waiting, answer: Result<Vec<u8>, String>) {
    *waiting.answer.borrow_mut() = Some(answer);
    if let Some(waker) = waiting.waker {
        waker.wake();
    }
}

/// Ask the mesh worker over `port` from now on: what the last port's worker did not answer
/// fails.
pub fn attach(port: web_sys::MessagePort) {
    let onmessage =
        Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            answered(&event.data())
        });
    port.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
    tell_the_page();
    let last = PORT.with(|p| {
        p.borrow_mut().replace(Port {
            port,
            next: 0,
            waiting: HashMap::new(),
            unanswered_since: None,
            _onmessage: onmessage,
        })
    });
    if let Some(last) = last {
        last.port.close();
        for (_, waiting) in last.waiting {
            give(waiting, Err("the mesh worker was started again".to_owned()));
        }
    }
}

/// The mesh worker's answer to message `id`.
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
    let waiting = PORT.with(|p| {
        let mut p = p.borrow_mut();
        let port = p.as_mut()?;
        let waiting = port.waiting.remove(&id);
        // answered: the worker is alive to the render worker
        port.unanswered_since = (!port.waiting.is_empty()).then(js_sys::Date::now);
        waiting
    });
    if let Some(waiting) = waiting {
        give(waiting, result);
    }
}

/// A message's answer: there once the mesh worker answered.
struct Asked {
    id: u32,
    answer: Answer,
}

/// A message no longer waited for (its read was dropped) is forgotten: its answer, should it
/// come, goes nowhere.
impl Drop for Asked {
    fn drop(&mut self) {
        let _ = PORT.try_with(|p| {
            if let Ok(mut p) = p.try_borrow_mut()
                && let Some(port) = p.as_mut()
            {
                port.waiting.remove(&self.id);
            }
        });
    }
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
        PORT.with(|p| {
            if let Some(w) = p
                .borrow_mut()
                .as_mut()
                .and_then(|port| port.waiting.get_mut(&self.id))
            {
                w.waker = Some(cx.waker().clone());
            }
        });
        std::task::Poll::Pending
    }
}

/// Send `request` (a [`voxstrata_studio::mesh_worker::ToMesh`]'s bytes) to the mesh worker over
/// the port; its answer (a [`voxstrata_studio::mesh_worker::FromMesh`]'s bytes).
pub fn ask(request: Vec<u8>) -> Answered {
    let sent = PORT.with(|p| {
        let mut p = p.borrow_mut();
        let port = p
            .as_mut()
            .ok_or("the page has not linked the mesh worker yet")?;
        let id = port.next;
        port.next = port.next.wrapping_add(1);
        let message = Object::new();
        let bytes = Uint8Array::from(&request[..]);
        let _ = Reflect::set(&message, &"id".into(), &id.into());
        let _ = Reflect::set(&message, &"request".into(), &bytes);
        port.port
            .post_message_with_transferable(&message, &Array::of1(&bytes.buffer()))
            .map_err(|e| format!("the mesh worker took no message: {e:?}"))?;
        let answer: Answer = Rc::new(RefCell::new(None));
        port.unanswered_since.get_or_insert_with(js_sys::Date::now);
        port.waiting.insert(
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

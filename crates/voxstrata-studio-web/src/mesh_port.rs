//! The render worker's link to the mesh worker: a port of a `MessageChannel` the page made
//! between them, over which the render worker's loader asks for the bricks of a mesh's volume
//! ([`voxstrata_studio::host::described_opener_with_mesh`]) and the mesh worker answers with
//! them (their bytes transferred). The page's thread carries none of them: a brick being made
//! holds no frame of the page's.
//!
//! The page links each mesh worker it starts: a new port fails what the last one's worker did not
//! answer (the loader asks again), and asks the new worker from then on.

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
    _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
}

thread_local! {
    static PORT: RefCell<Option<Port>> = const { RefCell::new(None) };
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
    let last = PORT.with(|p| {
        p.borrow_mut().replace(Port {
            port,
            next: 0,
            waiting: HashMap::new(),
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
    if let Some(waiting) = PORT.with(|p| p.borrow_mut().as_mut()?.waiting.remove(&id)) {
        give(waiting, result);
    }
}

/// A message's answer: there once the mesh worker answered.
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

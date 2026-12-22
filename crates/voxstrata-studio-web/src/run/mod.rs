//! Runs in the browser: the run worker (`run-worker.js`), which loads voxstrata's live API (the
//! `@voxstrata/wasm` bundle, served beside the page under `voxstrata/`), runs a scene's study on
//! a pool of kernel workers, and posts what it computes as the keys of a `result/4` store
//! ([`LiveRun`], the [`Runner`] of the page's run panel).
//!
//! What the worker is asked is the scene's ([`lobule`]: the lobule demo); what it posts is the
//! same for any scene: `meshing`, `meshed`, then per output time `progress`, its `chunks` and
//! `written`, and at the end `done`, or `failed` with voxstrata's message. The worker compiles
//! voxstrata's modules once and hands them to the page, which gives them to the next worker: a
//! run stopped ends its worker (and its pool), and the next run starts without compiling again.
//!
//! The kernel pool needs `SharedArrayBuffer`, which only a cross-origin isolated page has (Studio's
//! page is isolated by its service worker, `coi.js`); without it a run is on one core, and the
//! panel says why ([`Isolation`]).

pub mod lobule;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use js_sys::{Array, Object, Reflect, Uint8Array};
use voxstrata_studio::run_panel::{
    Isolation, Meshed, Mode, Progress, RunMessage, RunRequest, Runner, worker_why,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

thread_local! {
    /// Whether the next run's kernel workers are to fail as they start (for the page's tests).
    static FAIL_POOL: Cell<bool> = const { Cell::new(false) };
}

/// Have the next run's kernel workers fail as they start, as a browser which cannot start them
/// would (for the page's tests): that run is on one core and says why, and the one after it
/// starts them again.
pub fn fail_next_pool() {
    FAIL_POOL.with(|f| f.set(true));
}

/// Whether this page (or the worker) is cross-origin isolated.
pub fn isolated() -> bool {
    Reflect::get(&js_sys::global(), &"crossOriginIsolated".into())
        .ok()
        .is_some_and(|v| v.is_truthy())
}

/// What the page knows of its isolation: `isolated`, else why not, by what it `found`
/// ([`Isolation::found`]).
pub fn isolation(isolated: bool, found: &str) -> Isolation {
    Isolation::found(isolated, found)
}

/// The run worker and its handlers.
struct Running {
    worker: web_sys::Worker,
    _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _onerror: Closure<dyn FnMut(web_sys::ErrorEvent)>,
}

/// What the worker posted, waiting for the panel; voxstrata's modules, once compiled.
#[derive(Default)]
struct Posted {
    messages: VecDeque<RunMessage>,
    modules: Option<JsValue>,
}

/// Runs in the run worker: the [`Runner`] of the page's run panel.
pub struct LiveRun {
    /// The run worker's script.
    script: String,
    /// Where voxstrata's bundle is served (no `/` at its end).
    bundle: String,
    running: Option<Running>,
    posted: Rc<RefCell<Posted>>,
}

impl LiveRun {
    /// Runs of the worker `script`, voxstrata's bundle at `bundle`, on a page of `isolation`
    /// (what the panel is told first).
    pub fn new(script: &str, bundle: &str, isolation: Isolation) -> LiveRun {
        let posted = Rc::new(RefCell::new(Posted::default()));
        posted
            .borrow_mut()
            .messages
            .push_back(RunMessage::Settled(isolation));
        LiveRun {
            script: script.to_owned(),
            bundle: bundle.trim_end_matches('/').to_owned(),
            running: None,
            posted,
        }
    }

    /// Start the run worker, its messages taken into `posted`.
    fn spawn(&self) -> Result<Running, JsValue> {
        let options = web_sys::WorkerOptions::new();
        options.set_type(web_sys::WorkerType::Module);
        let worker = web_sys::Worker::new_with_options(&self.script, &options)?;
        crate::leaving::stop_on_leaving(&worker);
        let posted = self.posted.clone();
        let onmessage = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
            move |event: web_sys::MessageEvent| {
                let data = event.data();
                let mut posted = posted.borrow_mut();
                if text(&data, "type") == "compiled" {
                    posted.modules = Some(field(&data, "modules"));
                    return;
                }
                match message_of(&data) {
                    Ok(Some(message)) => posted.messages.push_back(message),
                    Ok(None) => {}
                    Err(why) => posted.messages.push_back(RunMessage::Failed(why)),
                }
            },
        );
        let posted = self.posted.clone();
        let onerror =
            Closure::<dyn FnMut(web_sys::ErrorEvent)>::new(move |event: web_sys::ErrorEvent| {
                event.prevent_default();
                let said = event.message();
                let why = if said.is_empty() {
                    "the run's worker stopped".to_owned()
                } else {
                    format!("the run's worker stopped: {said}")
                };
                posted
                    .borrow_mut()
                    .messages
                    .push_back(RunMessage::Failed(why));
            });
        worker.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
        worker.set_onerror(Some(onerror.as_ref().unchecked_ref()));
        Ok(Running {
            worker,
            _onmessage: onmessage,
            _onerror: onerror,
        })
    }

    /// End the run worker, if one runs.
    fn end(&mut self) {
        if let Some(running) = self.running.take() {
            running.worker.terminate();
            crate::leaving::forget(&running.worker);
        }
    }
}

impl Drop for LiveRun {
    fn drop(&mut self) {
        self.end();
    }
}

impl Runner for LiveRun {
    fn start(&mut self, request: &RunRequest) {
        // a run gets a worker of its own: the last one's pool held no other simulation
        self.end();
        let posted = self.posted.clone();
        let fail = |why: String| {
            posted
                .borrow_mut()
                .messages
                .push_back(RunMessage::Failed(why));
        };
        let running = match self.spawn() {
            Ok(running) => running,
            Err(e) => {
                web_sys::console::error_1(&e);
                fail("the run's worker could not be started; reload the page to try again".into());
                return;
            }
        };
        let message = match lobule::message(request, &self.bundle) {
            Ok(message) => message,
            Err(e) => {
                web_sys::console::error_1(&e);
                fail("the run could not be asked of its worker".into());
                return;
            }
        };
        if let Some(modules) = &self.posted.borrow().modules {
            let _ = Reflect::set(&message, &"modules".into(), modules);
        }
        if FAIL_POOL.with(|f| f.replace(false)) {
            let _ = Reflect::set(&message, &"failPool".into(), &true.into());
        }
        if let Err(e) = running.worker.post_message(&message) {
            web_sys::console::error_1(&e);
            fail("the run's worker took no message; reload the page to try again".into());
            return;
        }
        self.running = Some(running);
    }

    fn stop(&mut self) {
        self.end();
        self.posted.borrow_mut().messages.clear();
    }

    fn take(&mut self) -> Vec<RunMessage> {
        self.posted.borrow_mut().messages.drain(..).collect()
    }
}

fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn text(object: &JsValue, name: &str) -> String {
    field(object, name).as_string().unwrap_or_default()
}

fn number(object: &JsValue, name: &str) -> f64 {
    field(object, name).as_f64().unwrap_or(f64::NAN)
}

/// The cores of a message of the worker's (`cores`, and the word `why` one, [`worker_why`]).
fn mode_of(data: &JsValue) -> Mode {
    Mode {
        cores: field(data, "cores")
            .as_f64()
            .map_or(1, |c| c.max(1.0) as u32),
        why: field(data, "why").as_string().and_then(|w| worker_why(&w)),
    }
}

/// The panel's message of a message of the run worker's (none: not one of the panel's).
fn message_of(data: &JsValue) -> Result<Option<RunMessage>, String> {
    Ok(Some(match text(data, "type").as_str() {
        "meshing" => RunMessage::Meshing,
        "meshed" => RunMessage::Meshed(Meshed {
            elements: number(data, "elements") as u64,
            dimension: number(data, "dimension") as u8,
            quality_deg: number(data, "quality"),
            seconds: number(data, "seconds"),
            bytes_per_time: number(data, "bytesPerTime") as u64,
            times: number(data, "times") as u32,
            mode: mode_of(data),
        }),
        "progress" => RunMessage::Progress(Progress {
            index: number(data, "index") as u32,
            time_s: number(data, "time"),
            cells_s: number(data, "cells"),
            transport_s: number(data, "transport"),
            seconds: number(data, "seconds"),
            mode: mode_of(data),
        }),
        "chunks" => {
            let keys: Array = field(data, "keys")
                .dyn_into()
                .map_err(|_| "the run's worker posted chunks without keys".to_owned())?;
            let values: Array = field(data, "values")
                .dyn_into()
                .map_err(|_| "the run's worker posted chunks without bytes".to_owned())?;
            let chunks = keys
                .iter()
                .zip(values.iter())
                .map(|(key, bytes)| {
                    let bytes: Uint8Array = bytes
                        .dyn_into()
                        .map_err(|_| "the run's worker posted a chunk of no bytes".to_owned())?;
                    Ok((key.as_string().unwrap_or_default(), bytes.to_vec()))
                })
                .collect::<Result<Vec<_>, String>>()?;
            RunMessage::Chunks(chunks)
        }
        "written" => RunMessage::Written(number(data, "written") as u32),
        "done" => RunMessage::Done {
            seconds: number(data, "seconds"),
        },
        "failed" => RunMessage::Failed(
            field(data, "message")
                .as_string()
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| "voxstrata stopped without saying why".to_owned()),
        ),
        _ => return Ok(None),
    }))
}

/// An object of `pairs`.
pub(crate) fn object(pairs: &[(&str, JsValue)]) -> Result<Object, JsValue> {
    let object = Object::new();
    for (name, value) in pairs {
        Reflect::set(&object, &(*name).into(), value)?;
    }
    Ok(object)
}

//! Runs in the browser: the run worker (`run-worker.js`), which loads voxstrata's live API (the
//! `@voxstrata/wasm` bundle, served beside the page under `voxstrata/`), runs a scene's study on
//! a pool of kernel workers, and posts what it computes as the keys of a `result/4` store
//! ([`LiveRun`], the [`Runner`] of the page's run panel).
//!
//! What the worker is asked is the scene's ([`lobule`]: the lobule demo); what it posts is the
//! same for any scene: `meshing`, `meshed`, then per output time `progress`, its `chunks` and
//! `written`, and at the end `done`, or `failed` with voxstrata's message. The HCC demo
//! ([`hcc`]) runs voxels: the page reads the bundle's study and makes the run of the form's
//! settings before the worker starts, and the worker posts `setting-up`, `voxels`, and one
//! `frame` per output time, which the panel writes into its `result/5` store. The worker compiles
//! voxstrata's modules once and hands them to the page, which gives them to the next worker: a
//! run stopped ends its worker (and its pool), and the next run starts without compiling again.
//!
//! The kernel pool needs `SharedArrayBuffer`, which only a cross-origin isolated page has (Studio's
//! page is isolated by its service worker, `coi.js`); without it a run is on one core, and the
//! panel says why ([`Isolation`]).

pub mod hcc;
pub mod lobule;
pub mod study;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use js_sys::{Array, Float32Array, Object, Reflect, Uint8Array, Uint32Array};
use voxstrata_studio::hcc_plan::HccPlan;
use voxstrata_studio::run_panel::{
    Broken, Isolation, Meshed, Mode, PORTAL_TAG, Progress, RunMessage, RunRequest, Runner,
    VoxelFrame, VoxelSetup, worker_why,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

thread_local! {
    /// Whether the next run's kernel workers are to fail as they start (for the page's tests).
    static FAIL_POOL: Cell<bool> = const { Cell::new(false) };
    /// Whether an HCC run's loading is held before it reads the bundle (for the page's tests).
    static HOLD_LOADING: Cell<bool> = const { Cell::new(false) };
}

/// Hold an HCC run in its loading (`hold`), before it reads the bundle's study, or let it go on
/// (for the page's tests: a stop meanwhile must cancel the run before its worker).
pub fn hold_loading(hold: bool) {
    HOLD_LOADING.with(|h| h.set(hold));
}

/// Wait `ms`.
async fn sleep(ms: i32) {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        let set = Reflect::get(&js_sys::global(), &"setTimeout".into())
            .ok()
            .and_then(|f| f.dyn_into::<js_sys::Function>().ok());
        if let Some(set) = set {
            let _ = set.call2(&JsValue::NULL, &resolve, &JsValue::from(ms));
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

/// Have the next run's kernel workers fail as they start, as a browser which cannot start them
/// would (for the page's tests): that run is on one core and says why, and the one after it
/// starts them again.
pub fn fail_next_pool() {
    FAIL_POOL.with(|f| f.set(true));
}

/// Whether the kernel workers of the run that starts now are to fail as they start; the next run's
/// are not.
fn pool_fails() -> bool {
    FAIL_POOL.with(|f| f.replace(false))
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

/// What the worker posted, waiting for the panel; voxstrata's modules, once compiled; the voxel
/// run asked of it.
#[derive(Default)]
struct Posted {
    messages: VecDeque<RunMessage>,
    modules: Option<JsValue>,
    plan: Option<Arc<HccPlan>>,
}

/// Runs in the run worker: the [`Runner`] of the page's run panel.
pub struct LiveRun {
    /// The run worker's script.
    script: String,
    /// Where voxstrata's bundle is served (no `/` at its end).
    bundle: String,
    running: Rc<RefCell<Option<Running>>>,
    posted: Rc<RefCell<Posted>>,
    /// Counts the runs started and stopped: a run made ready off the frame (the HCC demo's,
    /// its files read) starts only if none was since.
    generation: Rc<Cell<u32>>,
    /// The worker's script and the message of a run planned, until the panel proceeds.
    pending: Rc<RefCell<Option<Pending>>>,
}

/// The worker's script and the message which asks it for a run.
type Pending = (String, Result<Object, JsValue>);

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
            running: Rc::new(RefCell::new(None)),
            posted,
            generation: Rc::new(Cell::new(0)),
            pending: Rc::new(RefCell::new(None)),
        }
    }

    /// End the run worker, if one runs.
    fn end(&mut self) {
        self.pending.borrow_mut().take();
        end(&self.running);
    }
}

/// End the run worker in `running`, if one runs.
fn end(running: &RefCell<Option<Running>>) {
    if let Some(running) = running.borrow_mut().take() {
        running.worker.terminate();
        crate::leaving::forget(&running.worker);
    }
}

/// Start the run worker of `script`, its messages taken into `posted`.
fn spawn(script: &str, posted: &Rc<RefCell<Posted>>) -> Result<Running, JsValue> {
    let options = web_sys::WorkerOptions::new();
    options.set_type(web_sys::WorkerType::Module);
    let worker = web_sys::Worker::new_with_options(script, &options)?;
    crate::leaving::stop_on_leaving(&worker);
    let taken = posted.clone();
    let onmessage =
        Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
            let data = event.data();
            let mut posted = taken.borrow_mut();
            if text(&data, "type") == "compiled" {
                posted.modules = Some(field(&data, "modules"));
                return;
            }
            let plan = posted.plan.clone();
            match message_of(&data, plan) {
                Ok(Some(message)) => posted.messages.push_back(message),
                Ok(None) => {}
                Err(why) => posted
                    .messages
                    .push_back(RunMessage::Broken(Broken::Worker(why))),
            }
        });
    let posted = posted.clone();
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
                .push_back(RunMessage::Broken(Broken::Worker(why)));
        });
    worker.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
    worker.set_onerror(Some(onerror.as_ref().unchecked_ref()));
    Ok(Running {
        worker,
        _onmessage: onmessage,
        _onerror: onerror,
    })
}

/// Start a worker of `script` and post it `message` (voxstrata's modules and the page's test's
/// failure of the pool with it); the worker, or why not, in `posted`.
fn post_run(
    script: &str,
    posted: &Rc<RefCell<Posted>>,
    message: Result<Object, JsValue>,
) -> Option<Running> {
    let fail = |why: &str| {
        posted
            .borrow_mut()
            .messages
            .push_back(RunMessage::Broken(Broken::Worker(why.to_owned())));
    };
    let running = match spawn(script, posted) {
        Ok(running) => running,
        Err(e) => {
            web_sys::console::error_1(&e);
            fail("the run's worker could not be started; reload the page to try again");
            return None;
        }
    };
    let message = match message {
        Ok(message) => message,
        Err(e) => {
            web_sys::console::error_1(&e);
            running.worker.terminate();
            crate::leaving::forget(&running.worker);
            fail("the run could not be asked of its worker");
            return None;
        }
    };
    if let Some(modules) = &posted.borrow().modules {
        let _ = Reflect::set(&message, &"modules".into(), modules);
    }
    if pool_fails() {
        let _ = Reflect::set(&message, &"failPool".into(), &true.into());
    }
    if let Err(e) = running.worker.post_message(&message) {
        web_sys::console::error_1(&e);
        running.worker.terminate();
        crate::leaving::forget(&running.worker);
        fail("the run's worker took no message; reload the page to try again");
        return None;
    }
    Some(running)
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
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        self.posted.borrow_mut().plan = None;
        if !request.scene.is_hcc() {
            let message = lobule::message(request, &self.bundle);
            *self.running.borrow_mut() = post_run(&self.script, &self.posted, message);
            return;
        }
        // the study is read and made first: a stop meanwhile ends the run before its worker
        let (script, bundle, request) = (self.script.clone(), self.bundle.clone(), request.clone());
        let (posted, pending, now) = (
            self.posted.clone(),
            self.pending.clone(),
            self.generation.clone(),
        );
        wasm_bindgen_futures::spawn_local(async move {
            while HOLD_LOADING.with(Cell::get) && now.get() == generation {
                sleep(50).await;
            }
            let plan = hcc::plan(request.hcc, &bundle).await;
            if now.get() != generation {
                return;
            }
            let plan = match plan {
                Ok(plan) => plan,
                Err(why) => {
                    posted
                        .borrow_mut()
                        .messages
                        .push_back(RunMessage::Broken(Broken::Bundle(why)));
                    return;
                }
            };
            // the panel keeps it, or refuses it, before its worker starts (`proceed`)
            let message = hcc::message(&request, &plan, &bundle);
            *pending.borrow_mut() = Some((script, message));
            let mut posted = posted.borrow_mut();
            posted.plan = Some(plan.clone());
            posted.messages.push_back(RunMessage::Planned(plan));
        });
    }

    fn stop(&mut self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.pending.borrow_mut().take();
        self.end();
        self.posted.borrow_mut().messages.clear();
    }

    fn save(&mut self, name: &str, parts: &[voxstrata_studio::zip::Part]) -> Result<(), String> {
        crate::download::save(name, "application/zip", parts)
    }

    fn proceed(&mut self) {
        let Some((script, message)) = self.pending.borrow_mut().take() else {
            return;
        };
        *self.running.borrow_mut() = post_run(&script, &self.posted, message);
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

/// The JSON of `value` (a message's object).
fn json_of(value: &JsValue) -> serde_json::Value {
    js_sys::JSON::stringify(value)
        .ok()
        .and_then(|s| s.as_string())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::Value::Null)
}

/// The arrays of `name` of a message, each of type `A` and read by `read`.
fn arrays<A: JsCast, T>(
    data: &JsValue,
    name: &str,
    read: impl Fn(&A) -> Vec<T>,
) -> Result<Vec<Vec<T>>, String> {
    let list: Array = field(data, name)
        .dyn_into()
        .map_err(|_| format!("the run's worker posted a frame without {name}"))?;
    list.iter()
        .map(|v| {
            v.dyn_into::<A>()
                .map(|a| read(&a))
                .map_err(|_| format!("the run's worker posted {name} of another type"))
        })
        .collect()
}

/// The panel's message of a message of the run worker's (none: not one of the panel's), the
/// voxel run asked `plan`.
fn message_of(data: &JsValue, plan: Option<Arc<HccPlan>>) -> Result<Option<RunMessage>, String> {
    let planned = || {
        plan.clone()
            .ok_or("the run's worker posted voxels not asked for".to_owned())
    };
    Ok(Some(match text(data, "type").as_str() {
        "setting-up" => RunMessage::SettingUp,
        "voxels" => RunMessage::VoxelSetup(Box::new(VoxelSetup {
            plan: planned()?,
            times: json_of(&field(data, "times"))
                .as_array()
                .map(|t| t.iter().filter_map(serde_json::Value::as_f64).collect())
                .unwrap_or_default(),
            memory_bytes: number(data, "memoryBytes") as u64,
            grouped_cells: number(data, "groupedCells") as u64,
            engine: json_of(&field(data, "build")),
            resolved: json_of(&field(data, "resolved")),
            loaded_s: number(data, "loaded"),
            seconds: number(data, "seconds"),
            mode: mode_of(data),
        })),
        "frame" => RunMessage::VoxelFrame(Box::new(VoxelFrame {
            index: number(data, "index") as u32,
            time_s: number(data, "time"),
            images: arrays(data, "images", Float32Array::to_vec)?,
            lineage: arrays(data, "lineage", Uint32Array::to_vec)?,
            events: json_of(&field(data, "events")),
            balance: json_of(&field(data, "balance")),
            memory_bytes: number(data, "memoryBytes") as u64,
            simulation_s: number(data, "simulation"),
            seconds: number(data, "seconds"),
            mode: mode_of(data),
        })),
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
            portal_inflow: Some(number(&field(data, "flows"), PORTAL_TAG))
                .filter(|v| v.is_finite()),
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

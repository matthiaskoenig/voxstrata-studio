//! The runner of the builder's studies in this page: a run worker for each (`run-worker.js`), which
//! is given the study's values and fetches nothing but voxstrata's bundle.
//!
//! What the worker posts is looked at before it is copied: a list of another length than the plan
//! gives it, or more than the page keeps, ends the run. So does a worker that is gone. One that
//! computes says nothing for as long as a step takes, so its silence alone says nothing after its
//! first word: it holds a lock while it lives, and the page waits for that. A stop ends the worker
//! at once, whatever it does.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use js_sys::{Array, Float32Array, Function, Object, Reflect, Uint8Array, Uint32Array};
use serde_json::Value;
use voxstrata_studio::PageRuns;
use voxstrata_studio::builder::gather::{Shelf, Web};
use voxstrata_studio::compute::run::browser::{
    self, Broken, ImageRead, Isolation, KEEP_BYTES, Meshed, Progress, VoxelFrame, VoxelPlan,
    VoxelSetup, WASM32_PAGES, voxel_plan,
};
use voxstrata_studio::compute::run::{
    RunEnd, RunEvent, RunRequest, RunState, Runner, TargetOptions,
};
use voxstrata_studio::run_panel::PORTAL_TAG;
use voxstrata_studio::zip::Part;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use super::{field, json_of, mode_of, number, object, sleep, text};

/// How long a worker takes at most until its first word, ms: it is started then, no more.
const FIRST_WORD_MS: f64 = 60_000.0;

/// How long voxstrata takes at most to be loaded and compiled, ms.
const LOADED_MS: f64 = 600_000.0;

/// How long what a worker posted before it ended may be on its way, ms.
const LAST_WORDS_MS: i32 = 500;

/// How many bytes a message of chunks holds at most: all the page keeps, and a mesh.
const CHUNKS_BYTES: f64 = (KEEP_BYTES + (256 << 20)) as f64;

/// What a page gives its window to run studies: Studio's files are at `base`, the page is of
/// `isolation`, on a machine of `threads`.
pub fn page_runs(base: &str, isolation: Isolation, threads: f64) -> PageRuns {
    let (script, bundle) = (format!("{base}/run-worker.js"), format!("{base}/voxstrata"));
    // (read as any study by its address: without a token, no further than its bounds)
    let demos = Web::new(&format!("{bundle}/live/demo.study.json"));
    let demos = demos.ok().map(|(live, _)| Arc::new(live) as Arc<dyn Shelf>);
    PageRuns {
        make: Box::new(move |ctx| Box::new(StudyRun::new(ctx, script, bundle, isolation))),
        threads: threads.max(1.0) as u32,
        keep_bytes: KEEP_BYTES,
        pick_mesh: Box::new(crate::studies::pick_mesh),
        demos,
    }
}

/// How far the worker is.
#[derive(Clone, Copy, PartialEq)]
enum Heard {
    Nothing,
    /// It is started, and loads voxstrata.
    Started,
    /// It runs the study.
    Loaded,
}

/// The run's worker and what it calls.
struct Working {
    worker: web_sys::Worker,
    _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _onerror: Closure<dyn FnMut(web_sys::Event)>,
}

/// The run that goes.
struct Going {
    /// Its number among those of this runner.
    number: u32,
    /// What the worker is asked, until it is.
    ask: Option<Object>,
    worker: Option<Working>,
    /// Its voxels, where it is a run of those: the plan and how many there are.
    plan: Option<(Arc<VoxelPlan>, usize)>,
    study: Value,
    scene: Value,
    heard: Heard,
}

/// What the runner and what its worker calls share.
struct Shared {
    ctx: egui::Context,
    script: String,
    events: RefCell<VecDeque<RunEvent>>,
    /// voxstrata's modules, once a worker compiled them.
    modules: RefCell<Option<JsValue>>,
    going: RefCell<Option<Going>>,
    started: Cell<u32>,
}

/// Runs the studies of the builder in this page.
pub struct StudyRun {
    shared: Rc<Shared>,
    bundle: String,
}

impl StudyRun {
    /// Runs in workers of `script` with voxstrata's bundle at `bundle`, in a page of `isolation`; the
    /// window `ctx` is drawn again as they tell something.
    pub fn new(
        ctx: egui::Context,
        script: String,
        bundle: String,
        isolation: Isolation,
    ) -> StudyRun {
        let shared = Shared {
            ctx,
            script,
            events: RefCell::new([RunEvent::Settled(isolation)].into()),
            modules: RefCell::default(),
            going: RefCell::default(),
            started: Cell::new(0),
        };
        StudyRun {
            shared: Rc::new(shared),
            bundle,
        }
    }
}

impl Shared {
    fn tell(&self, event: RunEvent) {
        self.events.borrow_mut().push_back(event);
        self.ctx.request_repaint();
    }

    /// Ends the run that goes, and its worker with it.
    fn end(&self, end: RunEnd) {
        let going = self.going.borrow_mut().take();
        let Some(going) = going else {
            return;
        };
        if let Some(working) = &going.worker {
            working.worker.set_onmessage(None);
            working.worker.set_onerror(None);
            working.worker.terminate();
            crate::leaving::forget(&working.worker);
        }
        // (one of its closures may be what calls this: it goes once that is back)
        wasm_bindgen_futures::spawn_local(async move { drop(going) });
        self.tell(RunEvent::Ended(end));
    }

    fn breaks(&self, why: &str) {
        self.end(RunEnd::Broken(Broken::Worker(why.to_owned())));
    }

    /// Whether the run `number` still goes.
    fn goes(&self, number: u32) -> bool {
        let going = self.going.borrow();
        going.as_ref().is_some_and(|going| going.number == number)
    }

    fn heard(&self) -> Heard {
        let going = self.going.borrow();
        going.as_ref().map_or(Heard::Nothing, |going| going.heard)
    }

    /// Takes what the worker of the run `number` posted.
    fn take(self: &Rc<Self>, number: u32, data: &JsValue) {
        if !self.goes(number) {
            return;
        }
        let said = text(data, "type");
        let heard = match said.as_str() {
            "started" => Heard::Started,
            "compiled" => {
                *self.modules.borrow_mut() = Some(field(data, "modules"));
                Heard::Loaded
            }
            _ => Heard::Loaded,
        };
        if let Some(going) = self.going.borrow_mut().as_mut() {
            going.heard = heard;
        }
        match said.as_str() {
            "started" => self.wait_for_its_end(number),
            "compiled" => {}
            "done" => self.end(RunEnd::Done {
                seconds: number_of(data, "seconds"),
            }),
            "failed" => {
                let end = self.failed(data);
                self.end(end);
            }
            _ => {
                let events = {
                    let going = self.going.borrow();
                    going.as_ref().map(|going| going.events_of(data))
                };
                match events {
                    Some(Ok(events)) => events.into_iter().for_each(|event| self.tell(event)),
                    Some(Err(why)) => self.breaks(&format!("the run's worker went wrong: {why}")),
                    None => {}
                }
            }
        }
    }

    /// The end of a run that failed: by the engine's word, at the field it names.
    fn failed(&self, data: &JsValue) -> RunEnd {
        let message = browser::first_line(&text(data, "message")).to_owned();
        if text(data, "stage") == "bundle" {
            return RunEnd::Broken(Broken::Bundle(message));
        }
        let going = self.going.borrow();
        let at = going
            .as_ref()
            .map(|going| browser::named(&message, &going.study, &going.scene));
        RunEnd::Failed { message, at }
    }

    /// Asks a new worker for the run that goes.
    fn work(self: &Rc<Self>) {
        let (number, ask) = {
            let mut going = self.going.borrow_mut();
            let Some(going) = going.as_mut() else {
                return;
            };
            let Some(ask) = going.ask.take() else {
                return;
            };
            (going.number, ask)
        };
        let started = self.asked(number, &ask);
        match started {
            Ok(working) => {
                if let Some(going) = self.going.borrow_mut().as_mut() {
                    going.worker = Some(working);
                }
                self.watch(number);
            }
            Err(why) => {
                web_sys::console::error_1(&why);
                self.breaks("the run's worker could not be started");
            }
        }
    }

    fn asked(self: &Rc<Self>, number: u32, ask: &Object) -> Result<Working, JsValue> {
        if let Some(modules) = self.modules.borrow().as_ref() {
            Reflect::set(ask, &"modules".into(), modules)?;
        }
        if super::pool_fails() {
            Reflect::set(ask, &"failPool".into(), &true.into())?;
        }
        let options = web_sys::WorkerOptions::new();
        options.set_type(web_sys::WorkerType::Module);
        let worker = web_sys::Worker::new_with_options(&self.script, &options)?;
        crate::leaving::stop_on_leaving(&worker);
        let shared = Rc::downgrade(self);
        let onmessage = move |event: web_sys::MessageEvent| {
            if let Some(shared) = shared.upgrade() {
                shared.take(number, &event.data());
            }
        };
        let onmessage = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(onmessage);
        let shared = Rc::downgrade(self);
        let onerror = move |event: web_sys::Event| {
            event.prevent_default();
            let why = match text(&event, "message") {
                said if said.is_empty() => "the run's worker stopped".to_owned(),
                said => format!("the run's worker stopped: {said}"),
            };
            if let Some(shared) = shared.upgrade().filter(|shared| shared.goes(number)) {
                shared.breaks(&why);
            }
        };
        let onerror = Closure::<dyn FnMut(web_sys::Event)>::new(onerror);
        worker.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
        worker.set_onerror(Some(onerror.as_ref().unchecked_ref()));
        worker.set_onmessageerror(Some(onerror.as_ref().unchecked_ref()));
        if let Err(why) = worker.post_message(ask) {
            worker.terminate();
            crate::leaving::forget(&worker);
            return Err(why);
        }
        Ok(Working {
            worker,
            _onmessage: onmessage,
            _onerror: onerror,
        })
    }

    /// Ends the run `number` where its worker says nothing, or never loads voxstrata.
    fn watch(self: &Rc<Self>, number: u32) {
        let shared = Rc::downgrade(self);
        let since = js_sys::Date::now();
        wasm_bindgen_futures::spawn_local(async move {
            loop {
                sleep(1000).await;
                let Some(shared) = shared.upgrade().filter(|shared| shared.goes(number)) else {
                    return;
                };
                let waited = js_sys::Date::now() - since;
                match shared.heard() {
                    Heard::Loaded => return,
                    Heard::Nothing if waited > FIRST_WORD_MS => {
                        return shared.breaks("the run's worker did not answer");
                    }
                    Heard::Started if waited > LOADED_MS => {
                        return shared.breaks("the engine was not loaded in ten minutes");
                    }
                    _ => {}
                }
            }
        });
    }

    /// Ends the run `number` once its worker is gone, which gives its lock free. (Nothing says that
    /// where the browser has no locks, as in a page that is not served safely: the panel says so
    /// there, with why the run is on one core, [`Isolation::found`].)
    fn wait_for_its_end(self: &Rc<Self>, number: u32) {
        let locks = field(&field(&js_sys::global(), "navigator"), "locks");
        let Ok(request) = field(&locks, "request").dyn_into::<Function>() else {
            return;
        };
        let shared = Rc::downgrade(self);
        let gone = Closure::once_into_js(move || {
            wasm_bindgen_futures::spawn_local(async move {
                sleep(LAST_WORDS_MS).await;
                if let Some(shared) = shared.upgrade().filter(|shared| shared.goes(number)) {
                    shared.breaks("the run's worker stopped");
                }
            });
        });
        if let Err(why) = request.call2(&locks, &lock_of(number).into(), &gone) {
            web_sys::console::warn_1(&why);
        }
    }
}

/// The name of the lock of the run `number`: of no other page's.
fn lock_of(number: u32) -> String {
    thread_local! {
        static PAGE: String = format!("{:x}", (js_sys::Math::random() * 1e15) as u64);
    }
    PAGE.with(|page| format!("voxstrata-run-{page}-{number}"))
}

fn number_of(data: &JsValue, name: &str) -> f64 {
    let number = number(data, name);
    if number.is_finite() { number } else { 0.0 }
}

/// The arrays `name` of a message, `count` of them and each of `length` items by `len`, read by
/// `read`.
fn arrays<A: JsCast, T>(
    data: &JsValue,
    name: &str,
    (count, length): (usize, usize),
    len: impl Fn(&A) -> u32,
    read: impl Fn(&A) -> Vec<T>,
) -> Result<Vec<Vec<T>>, String> {
    let list: Array = field(data, name)
        .dyn_into()
        .map_err(|_| format!("a time without {name}"))?;
    if list.length() as usize != count {
        return Err(format!("{} {name}, not {count}", list.length()));
    }
    let array = |value: JsValue| {
        let array: A = value
            .dyn_into()
            .map_err(|_| format!("{name} of another type"))?;
        match len(&array) as usize == length {
            true => Ok(read(&array)),
            false => Err(format!("{} voxels, not {length}", len(&array))),
        }
    };
    list.iter().map(array).collect()
}

/// The keys and the bytes of a message of chunks.
fn chunks(data: &JsValue) -> Result<Vec<(String, Vec<u8>)>, String> {
    let list = |name: &str| {
        let list = field(data, name).dyn_into::<Array>();
        list.map_err(|_| format!("chunks without {name}"))
    };
    let (keys, values) = (list("keys")?, list("values")?);
    if keys.length() != values.length() {
        return Err("chunks without their names".to_owned());
    }
    let mut room = CHUNKS_BYTES;
    let mut out = Vec::with_capacity(keys.length() as usize);
    for (key, bytes) in keys.iter().zip(values.iter()) {
        let bytes: Uint8Array = bytes.dyn_into().map_err(|_| "a chunk of no bytes")?;
        let key = key.as_string().ok_or("a chunk without a name")?;
        room -= f64::from(bytes.length());
        if room < 0.0 {
            return Err("more than the page keeps".to_owned());
        }
        out.push((key, bytes.to_vec()));
    }
    Ok(out)
}

impl Going {
    /// What a message of the worker tells; or what is wrong with it.
    fn events_of(&self, data: &JsValue) -> Result<Vec<RunEvent>, String> {
        let planned = || self.plan.as_ref().ok_or("voxels that were not asked for");
        let whole = |name: &str| number_of(data, name) as u64;
        let seconds = number_of(data, "seconds");
        Ok(match text(data, "type").as_str() {
            "meshing" => vec![RunEvent::State(RunState::Meshing)],
            "setting-up" => vec![RunEvent::State(RunState::SettingUp)],
            "meshed" => vec![
                RunEvent::Meshed(Meshed {
                    elements: whole("elements"),
                    dimension: number_of(data, "dimension") as u8,
                    quality_deg: number(data, "quality"),
                    seconds,
                    bytes_per_time: whole("bytesPerTime"),
                    times: number_of(data, "times") as u32,
                    mode: mode_of(data),
                }),
                RunEvent::State(RunState::Running),
            ],
            "progress" => vec![RunEvent::Progress(Progress {
                index: number_of(data, "index") as u32,
                time_s: number_of(data, "time"),
                cells_s: number_of(data, "cells"),
                transport_s: number_of(data, "transport"),
                seconds,
                portal_inflow: Some(number(&field(data, "flows"), PORTAL_TAG))
                    .filter(|flow| flow.is_finite()),
                mode: mode_of(data),
            })],
            "chunks" => vec![RunEvent::Chunks(chunks(data)?)],
            "written" => vec![RunEvent::Written(number_of(data, "written") as u32)],
            "voxels" => {
                let (plan, _) = planned()?;
                let times = field(data, "times").dyn_into::<Array>();
                let times = times.map_err(|_| "a run without output times")?;
                let setup = VoxelSetup {
                    plan: plan.clone(),
                    times: times.iter().filter_map(|time| time.as_f64()).collect(),
                    memory_bytes: whole("memoryBytes"),
                    grouped_cells: whole("groupedCells"),
                    engine: json_of(&field(data, "build")),
                    resolved: json_of(&field(data, "resolved")),
                    loaded_s: number_of(data, "loaded"),
                    seconds,
                    mode: mode_of(data),
                };
                vec![
                    RunEvent::VoxelSetup(Box::new(setup)),
                    RunEvent::State(RunState::Running),
                ]
            }
            "frame" => {
                let (plan, voxels) = planned()?;
                let of_images = (plan.images.len(), *voxels);
                let of_ids = (plan.lineage.len(), *voxels);
                let (floats, ids) = (Float32Array::length, Uint32Array::length);
                vec![RunEvent::VoxelFrame(Box::new(VoxelFrame {
                    index: number_of(data, "index") as u32,
                    time_s: number_of(data, "time"),
                    images: arrays(data, "images", of_images, floats, Float32Array::to_vec)?,
                    lineage: arrays(data, "lineage", of_ids, ids, Uint32Array::to_vec)?,
                    events: json_of(&field(data, "events")),
                    balance: json_of(&field(data, "balance")),
                    memory_bytes: whole("memoryBytes"),
                    simulation_s: number_of(data, "simulation"),
                    seconds,
                    mode: mode_of(data),
                }))]
            }
            // (a later worker may say more)
            _ => Vec::new(),
        })
    }
}

/// The images of `plan` as the worker reads them.
fn images_of(plan: &VoxelPlan) -> Result<Array, JsValue> {
    let images = Array::new();
    for image in &plan.images {
        let (kind, id, axis) = match &image.read {
            ImageRead::Field(id) => ("field", id, None),
            ImageRead::Cell(id) => ("cell", id, None),
            ImageRead::Property(id) => ("property", id, None),
            ImageRead::Flux(id, axis) => ("flux", id, Some(*axis)),
        };
        let axis = axis.map_or(JsValue::UNDEFINED, JsValue::from);
        let read = object(&[("kind", kind.into()), ("id", id.into()), ("axis", axis)])?;
        images.push(&read);
    }
    Ok(images)
}

/// What the worker is asked for `request`: all of the study by its values.
fn ask_of(
    request: &RunRequest,
    plan: Option<&VoxelPlan>,
    bundle: &str,
    number: u32,
) -> Result<Object, JsValue> {
    let options = match &request.options {
        TargetOptions::Browser(options) => *options,
        _ => return Err("the run is not one for this page".into()),
    };
    let to_js = |value: &Value| js_sys::JSON::parse(&value.to_string());
    let bytes_of = |path: &Value| {
        let file = browser::file(&request.files, path.as_str()?)?;
        Some(JsValue::from(Uint8Array::from(&*file.bytes)))
    };
    let (study, scene) = (&request.study, &request.scene);
    let sbml = bytes_of(&study["cells"]["model"]).unwrap_or(JsValue::UNDEFINED);
    let mesh = bytes_of(&scene["mesh"]["path"]).unwrap_or(JsValue::UNDEFINED);
    let kind = if plan.is_some() { "voxels" } else { "run" };
    let ask = object(&[
        ("type", kind.into()),
        ("bundle", bundle.into()),
        ("lock", lock_of(number).into()),
        ("study", to_js(study)?),
        ("scene", to_js(scene)?),
        ("sbml", sbml),
        ("mesh", mesh),
        ("workers", options.workers.into()),
        (
            "memoryPages",
            options.memory_pages.unwrap_or(WASM32_PAGES).into(),
        ),
    ])?;
    if let Some(plan) = plan {
        let lineage: Array = plan.lineage.iter().map(JsValue::from).collect();
        let images = images_of(plan)?;
        Reflect::set(&ask, &"images".into(), &images)?;
        Reflect::set(&ask, &"lineage".into(), &lineage)?;
    }
    Ok(ask)
}

impl Runner for StudyRun {
    fn start(&mut self, request: RunRequest) {
        let shared = &self.shared;
        if shared.going.borrow().is_some() {
            let why = "A run is going, and none is started beside it.";
            return shared.tell(RunEvent::Log(why.to_owned()));
        }
        shared.tell(RunEvent::State(RunState::Starting));
        let number = shared.started.get().wrapping_add(1);
        shared.started.set(number);
        let grid = browser::grid(&request.scene);
        let voxels = grid.and_then(|grid| usize::try_from(grid.voxels()?).ok());
        let plan = voxels.map(|voxels| Ok((Arc::new(voxel_plan(&request)?), voxels)));
        let plan: Result<Option<(Arc<VoxelPlan>, usize)>, String> = plan.transpose();
        let plan = match plan {
            Ok(plan) => plan,
            Err(message) => {
                let end = RunEnd::Failed { message, at: None };
                return shared.tell(RunEvent::Ended(end));
            }
        };
        let of_voxels = plan.as_ref().map(|(plan, _)| plan.clone());
        let ask = match ask_of(&request, of_voxels.as_deref(), &self.bundle, number) {
            Ok(ask) => ask,
            Err(why) => {
                web_sys::console::error_1(&why);
                let why = "the run could not be asked of its worker".to_owned();
                let end = RunEnd::Broken(Broken::Worker(why));
                return shared.tell(RunEvent::Ended(end));
            }
        };
        *shared.going.borrow_mut() = Some(Going {
            number,
            ask: Some(ask),
            worker: None,
            plan,
            study: request.study,
            scene: request.scene,
            heard: Heard::Nothing,
        });
        match of_voxels {
            // (its worker is started once the page may keep it)
            Some(plan) => shared.tell(RunEvent::Planned(plan)),
            None => shared.work(),
        }
    }

    fn stop(&mut self) {
        self.shared.end(RunEnd::Stopped);
    }

    fn take(&mut self) -> Vec<RunEvent> {
        self.shared.events.borrow_mut().drain(..).collect()
    }

    fn proceed(&mut self) {
        self.shared.work();
    }

    fn save(&mut self, name: &str, parts: &[Part]) -> Result<(), String> {
        crate::download::save(name, "application/zip", parts)
    }
}

impl Drop for StudyRun {
    fn drop(&mut self) {
        self.stop();
    }
}

//! The page's end of the bridge to the render worker: it starts the worker, sends it the
//! window's messages, keeps what it answers for the window's next frame (waking egui), and puts
//! the panels' canvases where egui placed them, each transferred to the worker when it is made.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use js_sys::{Array, Object, Reflect, Uint8Array};
use voxstrata_studio::bridge::{FromWorker, ToWorker, decode, encode};
use voxstrata_studio::stage::{Link, Placement};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// A second of the worker's frame clock: when it ended (ms since the epoch), the largest gap
/// between two ticks in it (ms), and its ticks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TickReport {
    /// When the second ended, ms since the epoch.
    pub at_ms: f64,
    /// The largest gap between two ticks, ms.
    pub max_gap_ms: f64,
    /// The ticks.
    pub ticks: u32,
}

/// The worker's last seconds as it told them (at most [`TICKS_KEPT`]).
pub type Ticks = Rc<RefCell<VecDeque<TickReport>>>;

/// The seconds of the worker's frame clock kept.
pub const TICKS_KEPT: usize = 120;

/// The render worker, from the page.
pub struct WorkerLink {
    worker: web_sys::Worker,
    adapter: String,
    atlas_slots: u32,
    inbox: Rc<RefCell<Vec<FromWorker>>>,
    ticks: Ticks,
    ctx: Rc<RefCell<Option<egui::Context>>>,
    container: RefCell<Option<web_sys::HtmlElement>>,
    canvases: RefCell<HashMap<u64, web_sys::HtmlCanvasElement>>,
    _onmessage: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _onerror: Closure<dyn FnMut(web_sys::ErrorEvent)>,
}

fn field(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &JsValue::from_str(name)).unwrap_or(JsValue::UNDEFINED)
}

/// Whether this browser can hand a canvas to a worker.
pub fn has_offscreen_canvas() -> bool {
    let global = js_sys::global();
    let Ok(canvas) = Reflect::get(&global, &"HTMLCanvasElement".into()) else {
        return false;
    };
    let prototype = Reflect::get(&canvas, &"prototype".into()).unwrap_or(JsValue::UNDEFINED);
    Reflect::has(&global, &"OffscreenCanvas".into()).unwrap_or(false)
        && Reflect::has(&prototype, &"transferControlToOffscreen".into()).unwrap_or(false)
}

impl WorkerLink {
    /// The render worker.
    pub fn worker(&self) -> &web_sys::Worker {
        &self.worker
    }

    /// Start the render worker (`script`) on the wasm `module`, its decode pool of `pool`
    /// workers; once it says it draws. Err: why it cannot (the page draws then).
    pub async fn start(script: &str, module: &JsValue, pool: u32) -> Result<WorkerLink, String> {
        let options = web_sys::WorkerOptions::new();
        options.set_type(web_sys::WorkerType::Module);
        options.set_name("render");
        let worker = web_sys::Worker::new_with_options(script, &options)
            .map_err(|e| format!("the render worker could not start: {e:?}"))?;
        crate::leaving::stop_on_leaving(&worker);
        // its first answer: ready, or why not
        let first = js_sys::Promise::new(&mut |resolve, _reject| {
            let w = worker.clone();
            let once = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(
                move |event: web_sys::MessageEvent| {
                    let _ = resolve.call1(&JsValue::NULL, &event.data());
                },
            );
            w.set_onmessage(Some(once.as_ref().unchecked_ref()));
            once.forget();
        });
        let start = Object::new();
        Reflect::set(&start, &"module".into(), module).map_err(|_| "a message")?;
        Reflect::set(&start, &"pool".into(), &pool.into()).map_err(|_| "a message")?;
        worker
            .post_message(&start)
            .map_err(|e| format!("the render worker took no message: {e:?}"))?;
        let data = wasm_bindgen_futures::JsFuture::from(first)
            .await
            .map_err(|e| format!("{e:?}"))?;
        let bytes = field(&data, "bytes")
            .dyn_into::<Uint8Array>()
            .map_err(|_| "the render worker said nothing")?;
        let (adapter, atlas_slots) = match decode::<FromWorker>(&bytes.to_vec())? {
            FromWorker::Ready {
                adapter,
                atlas_slots,
            } => (adapter, atlas_slots),
            FromWorker::Failed { why } => {
                worker.terminate();
                return Err(why);
            }
            _ => return Err("the render worker did not start".to_owned()),
        };
        let inbox: Rc<RefCell<Vec<FromWorker>>> = Rc::default();
        let ticks: Ticks = Rc::default();
        let ctx: Rc<RefCell<Option<egui::Context>>> = Rc::default();
        let onmessage = {
            let (inbox, ticks, ctx) = (inbox.clone(), ticks.clone(), ctx.clone());
            Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |event: web_sys::MessageEvent| {
                let data = event.data();
                crate::errors::kept_from(&data);
                // since when the render worker waits for the mesh worker
                let since = field(&data, "meshWaiting");
                if !since.is_undefined() {
                    crate::mesh::port_waiting(since.as_f64());
                }
                if let Ok(bytes) = field(&data, "bytes").dyn_into::<Uint8Array>() {
                    match decode::<FromWorker>(&bytes.to_vec()) {
                        Ok(message) => {
                            inbox.borrow_mut().push(message);
                            if let Some(ctx) = ctx.borrow().as_ref() {
                                ctx.request_repaint();
                            }
                        }
                        Err(e) => web_sys::console::error_1(&e.into()),
                    }
                }
                let t = field(&data, "ticks");
                if !t.is_undefined() {
                    let mut ticks = ticks.borrow_mut();
                    if ticks.len() == TICKS_KEPT {
                        ticks.pop_front();
                    }
                    ticks.push_back(TickReport {
                        at_ms: field(&t, "at_ms").as_f64().unwrap_or(0.0),
                        max_gap_ms: field(&t, "max_gap_ms").as_f64().unwrap_or(0.0),
                        ticks: field(&t, "ticks").as_f64().unwrap_or(0.0) as u32,
                    });
                }
            })
        };
        worker.set_onmessage(Some(onmessage.as_ref().unchecked_ref()));
        // a worker that fails (a panic, an error thrown) draws no more: the window says so
        let onerror = {
            let (inbox, ctx) = (inbox.clone(), ctx.clone());
            Closure::<dyn FnMut(web_sys::ErrorEvent)>::new(move |event: web_sys::ErrorEvent| {
                let why = event.message();
                web_sys::console::error_1(&format!("The render worker failed: {why}").into());
                inbox.borrow_mut().push(FromWorker::Failed { why });
                if let Some(ctx) = ctx.borrow().as_ref() {
                    ctx.request_repaint();
                }
            })
        };
        worker.set_onerror(Some(onerror.as_ref().unchecked_ref()));
        Ok(WorkerLink {
            worker,
            adapter,
            atlas_slots,
            inbox,
            ticks,
            ctx,
            container: RefCell::new(None),
            canvases: RefCell::new(HashMap::new()),
            _onmessage: onmessage,
            _onerror: onerror,
        })
    }

    /// The window the worker's answers wake, and the element the canvases go in.
    pub fn attach(&self, ctx: &egui::Context, container: Option<web_sys::HtmlElement>) {
        *self.ctx.borrow_mut() = Some(ctx.clone());
        *self.container.borrow_mut() = container;
    }

    /// The worker's frame clock.
    pub fn ticks(&self) -> Ticks {
        self.ticks.clone()
    }

    /// Panel `key`'s canvas, made and transferred to the worker the first time.
    fn canvas(&self, key: u64) -> Option<web_sys::HtmlCanvasElement> {
        if let Some(c) = self.canvases.borrow().get(&key) {
            return Some(c.clone());
        }
        let container = self.container.borrow().clone()?;
        let document = web_sys::window()?.document()?;
        let canvas: web_sys::HtmlCanvasElement =
            document.create_element("canvas").ok()?.dyn_into().ok()?;
        let style = canvas.style();
        for (name, value) in [
            ("position", "absolute"),
            ("display", "none"),
            ("pointer-events", "none"),
            ("margin", "0"),
            ("padding", "0"),
            ("border", "0"),
        ] {
            let _ = style.set_property(name, value);
        }
        let _ = canvas.set_attribute("aria-hidden", "true");
        container.append_child(&canvas).ok()?;
        let offscreen = canvas.transfer_control_to_offscreen().ok()?;
        let message = Object::new();
        let _ = Reflect::set(&message, &"canvas".into(), &offscreen);
        let _ = Reflect::set(&message, &"key".into(), &(key as f64).into());
        if let Err(e) = self
            .worker
            .post_message_with_transfer(&message, &Array::of1(&offscreen))
        {
            web_sys::console::error_1(&e);
            return None;
        }
        self.canvases.borrow_mut().insert(key, canvas.clone());
        Some(canvas)
    }
}

impl Drop for WorkerLink {
    fn drop(&mut self) {
        self.worker.terminate();
        for canvas in self.canvases.borrow().values() {
            canvas.remove();
        }
    }
}

impl Link for WorkerLink {
    fn send(&self, message: &ToWorker) {
        let bytes = Uint8Array::from(&encode(message)[..]);
        let data = Object::new();
        let _ = Reflect::set(&data, &"bytes".into(), &bytes);
        if let Err(e) = self
            .worker
            .post_message_with_transfer(&data, &Array::of1(&bytes.buffer()))
        {
            web_sys::console::error_1(&e);
        }
    }

    fn receive(&self) -> Vec<FromWorker> {
        std::mem::take(&mut *self.inbox.borrow_mut())
    }

    fn place(&self, views: &[Placement]) {
        let shown: Vec<u64> = views.iter().map(|v| v.key).collect();
        for v in views {
            let Some(canvas) = self.canvas(v.key) else {
                continue;
            };
            let style = canvas.style();
            let r = v.rect;
            // the part shown, as insets from the rect's sides
            let inset = format!(
                "inset({}px {}px {}px {}px)",
                (v.visible.min.y - r.min.y).max(0.0),
                (r.max.x - v.visible.max.x).max(0.0),
                (r.max.y - v.visible.max.y).max(0.0),
                (v.visible.min.x - r.min.x).max(0.0),
            );
            for (name, value) in [
                ("display", "block".to_owned()),
                ("left", format!("{}px", r.min.x)),
                ("top", format!("{}px", r.min.y)),
                ("width", format!("{}px", r.width())),
                ("height", format!("{}px", r.height())),
                ("z-index", v.z_index.to_string()),
                ("clip-path", inset),
                ("border-radius", format!("{}px", v.radius)),
            ] {
                if style.get_property_value(name).ok().as_deref() != Some(value.as_str()) {
                    let _ = style.set_property(name, &value);
                }
            }
        }
        for (key, canvas) in self.canvases.borrow().iter() {
            if !shown.contains(key) {
                let _ = canvas.style().set_property("display", "none");
            }
        }
    }

    fn adapter(&self) -> String {
        self.adapter.clone()
    }

    fn atlas_slots(&self) -> u32 {
        self.atlas_slots
    }
}

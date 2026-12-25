//! Studio started on a canvas, for its own page ([`crate::start`]) and for the
//! `<voxstrata-studio>` element ([`crate::element`]): the store opened (a mesh's in the mesh
//! worker), the panels drawn in a render worker (or on the page's thread where none can draw),
//! the window started showing the view, with what the page or the element gives it
//! ([`Embedding`]). Nothing here reads or writes the page's address or its history, which are
//! the full page's alone (`cargo xtask check-deps` holds this module to that).

use std::rc::Rc;
use std::sync::Arc;
use voxstrata_studio::Credential;

use voxstrata_render::Gpu;
use voxstrata_studio::run_panel::{RunPanel, Scene};
use voxstrata_studio::stage::Link;
use voxstrata_studio::{Dataset, OpenError, Opens, PageLink, StudioApp};
use wasm_bindgen::prelude::*;

use crate::bridge::{Ticks, WorkerLink, has_offscreen_canvas};
use crate::pool;

/// The running app, kept by the page or the element.
#[wasm_bindgen]
pub struct WebHandle {
    pub(crate) runner: eframe::WebRunner,
    ticks: Option<Ticks>,
    _browser_keys: crate::browser_keys::BrowserKeys,
}

#[wasm_bindgen]
impl WebHandle {
    /// What the window shows, as JSON (for the page's tests): [`StudioApp::report`] and
    /// the render worker's frame clock.
    pub fn stats(&self) -> String {
        let mut report = self
            .runner
            .app_mut::<StudioApp>()
            .map_or(serde_json::Value::Null, |app| app.report());
        if let (Some(ticks), Some(map)) = (&self.ticks, report.as_object_mut()) {
            let seconds: Vec<serde_json::Value> = ticks
                .borrow()
                .iter()
                .map(|t| {
                    serde_json::json!({
                        "at_ms": t.at_ms,
                        "max_gap_ms": t.max_gap_ms,
                        "ticks": t.ticks,
                    })
                })
                .collect();
            map.insert("worker_ticks".into(), seconds.into());
        }
        if let Some(map) = report.as_object_mut() {
            map.insert("mesh_restarts".into(), crate::mesh::restarts().into());
            map.insert("gpu_errors".into(), crate::errors::told().into());
        }
        report.to_string()
    }

    /// Where a hint over the panel under (`x`, `y`) of the canvas (CSS pixels; else over the
    /// first panel) covers none of its overlays, in the canvas's CSS pixels: left, top, right,
    /// bottom of each, one after another ([`StudioApp::hint_rooms`]); undefined while the
    /// window is busy.
    pub fn hint_rooms(&self, x: f32, y: f32) -> Option<Vec<f32>> {
        let app = self.runner.app_mut::<StudioApp>()?;
        Some(app.hint_rooms([x, y]).into_iter().flatten().collect())
    }

    /// Where such a hint may stand over the panel's overlays where it fits none of these rooms:
    /// within the panel, under its tools and clear of its probe's readout
    /// ([`StudioApp::hint_over`]; empty: nowhere); undefined while the window is busy.
    pub fn hint_over(&self, x: f32, y: f32) -> Option<Vec<f32>> {
        let app = self.runner.app_mut::<StudioApp>()?;
        Some(app.hint_over([x, y]).into_iter().flatten().collect())
    }

    /// Show the place `pointer` of the study open in its form, its field to type in (for the
    /// page's tests).
    pub fn show_in_study(&self, pointer: &str) {
        if let Some(mut app) = self.runner.app_mut::<StudioApp>() {
            app.show_in_study_at(pointer);
        }
    }

    /// Lose the render worker's device, as the browser does where a tab is put away or the
    /// driver resets (for the page's tests): the worker comes back on a new one.
    pub fn lose_device(&self) {
        if let Some(mut app) = self.runner.app_mut::<StudioApp>() {
            app.lose_worker_device();
        }
    }

    /// Turn the 3D views at a quarter turn a second for `seconds` (for the page's tests:
    /// the frames of a volume orbited).
    pub fn turn_views(&self, seconds: f64) {
        if let Some(mut app) = self.runner.app_mut::<StudioApp>() {
            app.turn_for(seconds);
        }
    }

    /// Draw the perfusion on every panel: its pressure lines, arrows and flow lines (for the
    /// page's tests).
    pub fn show_flow(&self) {
        if let Some(mut app) = self.runner.app_mut::<StudioApp>() {
            app.show_flow();
        }
    }

    /// Hang the mesh worker, as a fault which never reaches the page would, and take it for
    /// stopped when a message waits `deadline_ms` for its answer (for the page's tests): the
    /// page starts it again, gives it the store and asks again.
    pub fn stall_mesh_worker(&self, deadline_ms: f64) {
        crate::mesh::stall(deadline_ms);
    }

    /// Take the mesh worker for stopped while it waits for nothing, as a fault between
    /// messages would (for the page's tests): the next message starts another, given the
    /// store.
    pub fn stop_mesh_worker(&self) {
        crate::mesh::stop();
    }

    /// Keep the mesh worker busy for `busy_ms` before it answers, take it for stopped when
    /// a message waits `deadline_ms` without its saying it is alive, and wait `cap_ms` at
    /// most for an answer (0: the page's own cap) (for the page's tests): busy but alive,
    /// it is not started again.
    pub fn slow_mesh_worker(&self, deadline_ms: f64, cap_ms: f64, busy_ms: f64) {
        crate::mesh::slow(deadline_ms, cap_ms, busy_ms);
    }

    /// Have the next run's kernel workers fail as they start (for the page's tests): that run
    /// is on one core and says why, the run after it starts them again.
    pub fn fail_kernel_pool(&self) {
        crate::run::fail_next_pool();
    }

    /// Hold an HCC run in its loading, before it reads the bundle, or let it go on (`hold`
    /// false) (for the page's tests: a stop while it loads cancels it).
    pub fn hold_run_loading(&self, hold: bool) {
        crate::run::hold_loading(hold);
    }

    /// Lose the mesh worker's device (for the page's tests): it makes the next pieces on a
    /// new one.
    pub fn lose_mesh_device(&self) {
        let remote = self
            .runner
            .app_mut::<StudioApp>()
            .and_then(|app| app.remote_mesh());
        if let Some(remote) = remote {
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(why) = remote.lose_device().await {
                    web_sys::console::warn_1(&why.into());
                }
            });
        }
    }
}

/// The machine's hardware threads.
fn threads(window: &web_sys::Window) -> f64 {
    window.navigator().hardware_concurrency()
}

/// What the page opens.
enum Opening {
    /// A store, or the synthetic field.
    Dataset(Dataset),
    /// A server, its stores and runs.
    Server(voxstrata_studio::Url),
    /// A run in the browser, and its panel.
    Run(Box<RunPanel>),
    /// The form to open a store, with the link's address and why it did not open.
    Start(Option<(String, String)>),
}

/// What did not open and why, as the window takes it.
fn said(failed: &Option<(String, String)>) -> Option<(&str, &str)> {
    failed.as_ref().map(|(at, why)| (at.as_str(), why.as_str()))
}

/// What `link` opens, read with `token`; a run's panel made by `run_panel`. A store which does not
/// open is the reason beside the form to open another (`form`: a page's), else the error; so is
/// a link which names nothing the form, else the synthetic field.
async fn opening(
    link: &PageLink,
    token: Option<Credential>,
    form: bool,
    run_panel: impl FnOnce() -> RunPanel,
) -> Result<Opening, String> {
    let server = |url: &str| {
        voxstrata_studio::Url::parse(url)
            .map(Opening::Server)
            .map_err(|e| format!("{url}: {e}"))
    };
    match link.opens() {
        // the server's list, then the store from it (the window opens it with the view)
        Opens::Server(url) | Opens::StoreOfServer(_, url) => server(&url),
        Opens::Store(url) => match Dataset::open_current(&url, token, None).await {
            Ok(dataset) => Ok(Opening::Dataset(dataset)),
            // its server's list asks for the token, and opens the store with it
            Err(OpenError::Locked(_)) => voxstrata_studio::Url::parse(&url)
                .map(|u| Opening::Server(voxstrata_studio::server_view::server_to_ask(&u)))
                .map_err(|e| format!("{url}: {e}")),
            Err(why) if form => Ok(Opening::Start(Some((url, why.to_string())))),
            Err(why) => Err(why.to_string()),
        },
        Opens::Run(scene) if Scene::of(&scene) == Some(Scene::Hcc) => {
            Ok(Opening::Run(Box::new(run_panel())))
        }
        // (a study: the window opens it with the view)
        Opens::Run(_) => Ok(Opening::Start(None)),
        // (a study alone: the window opens it with the view)
        Opens::Nothing if form || link.view.builder.is_some() => Ok(Opening::Start(None)),
        Opens::Synthetic | Opens::Nothing => {
            let edge = link
                .option("synthetic")
                .and_then(|e| e.parse().ok())
                .unwrap_or(256);
            Ok(Opening::Dataset(Dataset::synthetic(edge, 3, 16)))
        }
    }
}

/// Whether the reader asked the system for reduced motion.
fn reduced_motion(window: &web_sys::Window) -> bool {
    window
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|m| m.matches())
}

/// Where Studio starts, and what it is given: by its own page ([`start`]) or by an
/// element ([`crate::element::start_element`]).
pub struct Embedding {
    /// The canvas egui draws on.
    pub canvas: web_sys::HtmlCanvasElement,
    /// The wasm module, compiled once: the workers start from it.
    pub module: JsValue,
    /// Where the workers' scripts are (no `/` at its end).
    pub base: String,
    /// The page Copy link opens.
    pub link_base: String,
    /// The view to show.
    pub link: PageLink,
    /// The token of the link's server (its store's), where the page has one: it is read with
    /// it, and nothing on another host is.
    pub token: Option<Credential>,
    /// Says how Studio opens, or why it cannot (empty: nothing to say).
    pub status: Box<dyn Fn(&str)>,
    /// The most decode workers to start.
    pub pool_cap: u32,
    /// Whether the page is cross-origin isolated, which a run's kernel workers need, and why
    /// not.
    pub isolation: voxstrata_studio::run_panel::Isolation,
    /// Whether a store which does not open leaves the form to open another, with the reason (a
    /// page of its own; an element says the reason in its place in its page).
    pub form: bool,
    /// Where the draft of a study is kept (none: nowhere, as in the page of another).
    pub drafts: Option<Rc<dyn voxstrata_studio::builder::draft::Drafts>>,
    /// What the page or the element gives the window as it starts: where its address,
    /// its view or a token typed goes, and what the page shows beside the views.
    pub hooks: Hooks,
}

/// What is given to the window as it starts ([`Embedding::hooks`]).
pub type Hooks = Box<dyn FnOnce(StudioApp, &eframe::CreationContext<'_>) -> StudioApp>;

/// Start Studio as `embedding` says: its store opened (a mesh's in the mesh worker), the
/// panels drawn in a render worker (or on the page's thread where none can draw), the
/// window started on its canvas showing the view.
pub async fn run(embedding: Embedding) -> Result<WebHandle, JsValue> {
    let Embedding {
        canvas,
        module,
        base,
        link_base,
        link: page,
        token,
        status,
        pool_cap,
        isolation,
        form,
        drafts,
        hooks,
    } = embedding;
    crate::errors::on_the_page();
    let window = web_sys::window().ok_or("no window")?;
    // a mesh store is read in the mesh worker, its pieces made there
    crate::mesh::start(&module, &format!("{base}/mesh-worker.js"));
    let studies_run = crate::run::study::page_runs(&base, isolation.clone(), threads(&window));
    // a run's panel, its runs in the run worker
    let run_panel = || {
        let live = crate::run::LiveRun::new(
            &format!("{base}/run-worker.js"),
            &format!("{base}/voxstrata"),
            isolation,
        );
        RunPanel::new(Box::new(live), &page, threads(&window).max(1.0) as u32)
    };
    let opened = match opening(&page, token.clone(), form, run_panel).await {
        Ok(d) => d,
        Err(e) => {
            let said = format!("The store could not be opened: {e}");
            status(&said);
            return Err(JsValue::from_str(&said));
        }
    };
    // the panels drawn in a render worker, or here where it cannot draw
    let size = pool::pool_size(threads(&window)).min(pool_cap);
    let on_main = page.option("render") == Some("main");
    let reduced = reduced_motion(&window);
    let link = if on_main || !has_offscreen_canvas() {
        None
    } else {
        let script = format!("{base}/render-worker.js");
        match WorkerLink::start(&script, &module, size).await {
            Ok(link) => {
                // the bricks of a mesh's volume go from the mesh worker to it directly
                crate::mesh::link_render_worker(link.worker().clone());
                Some(Rc::new(link))
            }
            Err(why) => {
                web_sys::console::warn_1(
                    &format!("The panels are drawn on the page: {why}").into(),
                );
                None
            }
        }
    };
    if link.is_none() {
        pool::start(&module, size, &format!("{base}/decode-worker.js"))?;
    }
    let ticks = link.as_ref().map(|l| l.ticks());
    let mut options = eframe::WebOptions::default();
    if let egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        setup.device_descriptor = Arc::new(Gpu::device_descriptor);
        setup.instance_descriptor.backends = wgpu::Backends::BROWSER_WEBGPU;
    }
    // the canvas sized by its device pixels as the ratio tells them
    crate::device_pixels::check().await;
    let browser_keys = crate::browser_keys::BrowserKeys::on(&canvas);
    let runner = eframe::WebRunner::new();
    let started = runner
        .start(
            canvas,
            options,
            Box::new(move |cc| {
                let view_token = token.clone();
                let app = match link {
                    Some(link) => {
                        link.attach(&cc.egui_ctx, cc.embedded_views().container().ok());
                        let link: Rc<dyn Link> = link;
                        match opened {
                            Opening::Run(panel) => StudioApp::run_with_link(cc, *panel, link)?,
                            Opening::Dataset(dataset) => StudioApp::with_link(cc, dataset, link)?,
                            // the token is the tab's: in its memory, never on disk
                            Opening::Server(url) => {
                                StudioApp::server_with_link(cc, url, token, link)?
                            }
                            Opening::Start(failed) => {
                                StudioApp::start_with_link(cc, said(&failed), link)?
                            }
                        }
                    }
                    None => match opened {
                        Opening::Run(panel) => StudioApp::run(cc, *panel)?,
                        Opening::Dataset(dataset) => StudioApp::new(cc, dataset)?,
                        Opening::Server(url) => StudioApp::server(cc, url, token)?,
                        Opening::Start(failed) => StudioApp::start(cc, said(&failed))?,
                    }
                    .with_render_note(crate::ON_THE_MAIN_THREAD),
                };
                // the page's or the element's hooks first: what the view says is told
                let app = app
                    .with_reduced_motion(reduced)
                    .with_link_base(&link_base)
                    .with_file_saver(Box::new(|name, bytes| {
                        let part = bytes.to_vec().into();
                        crate::download::save(name, "application/octet-stream", &[part])
                    }));
                let app = app.with_page_studies(crate::studies::studies(drafts));
                let app = hooks(app.with_page_runs(studies_run), cc);
                // the view of the link; its geometry and slide are read with the token only where
                // they are on the token's own server
                Ok(Box::new(app.with_view(page, view_token)))
            }),
        )
        .await;
    if let Err(e) = started {
        let said = format!("Studio could not start: {e:?}");
        status(&said);
        return Err(JsValue::from_str(&said));
    }
    status("");
    Ok(WebHandle {
        runner,
        ticks,
        _browser_keys: browser_keys,
    })
}

//! The web entry of Voxstrata Studio: wasm on WebGPU, reading result stores from
//! `voxstrata serve` (or any server that answers `Range` requests).
//!
//! The page's URL is the view (`docs/url.md`): `?store=<url of the store>&p1.var=<name>&time=<s>`
//! and the rest of Studio's link, the token of `voxstrata serve` in the fragment
//! (`#token=<token>`, never sent to a server, kept for the tab in `history.state`). A `store` that
//! is the address of the server itself (`?store=http://host:port/`, or `?server=`) lists its
//! stores and runs; a `geometry` without a store shows that geometry alone; without either it
//! shows the synthetic field (`synthetic=<edge>`). The page rewrites its address as the view
//! changes (`history.replaceState`, the token kept), so that a reload shows the same view.
//!
//! The panels are drawn in a render worker ([`worker`]) into canvases under egui's, and the
//! bricks are decoded in a pool of decode workers ([`pool`]); where the browser cannot draw in a
//! worker (no WebGPU or no OffscreenCanvas there), or with `?render=main`, the page draws them
//! itself, still decoding in the pool, and the status bar says so. A mesh store is held by a
//! mesh worker ([`mesh`]), which reads it and makes its pieces. The workers stop as the page
//! goes into the browser's back/forward cache ([`leaving`]).

#[cfg(target_arch = "wasm32")]
pub mod bridge;
#[cfg(target_arch = "wasm32")]
pub mod errors;
#[cfg(target_arch = "wasm32")]
pub mod leaving;
#[cfg(target_arch = "wasm32")]
pub mod mesh;
#[cfg(target_arch = "wasm32")]
pub mod mesh_port;
#[cfg(target_arch = "wasm32")]
pub mod pool;
#[cfg(target_arch = "wasm32")]
pub mod worker;

/// What the status bar says where the page draws the panels itself.
pub const ON_THE_MAIN_THREAD: &str = "rendering on the main thread";

#[cfg(target_arch = "wasm32")]
mod web {
    use std::rc::Rc;
    use std::sync::Arc;

    use voxstrata_render::Gpu;
    use voxstrata_studio::stage::Link;
    use voxstrata_studio::{Dataset, Opens, PageLink, StudioApp};
    use wasm_bindgen::prelude::*;

    use crate::bridge::{Ticks, WorkerLink, has_offscreen_canvas};
    use crate::pool;

    /// The running app, kept by the page.
    #[wasm_bindgen]
    pub struct WebHandle {
        runner: eframe::WebRunner,
        ticks: Option<Ticks>,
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

    /// The directory the page is served from.
    fn base_url(window: &web_sys::Window) -> String {
        let href = window.location().href().unwrap_or_default();
        let href = href.split(['?', '#']).next().unwrap_or_default();
        href.rsplit_once('/')
            .map_or(href.to_owned(), |(dir, _)| dir.to_owned())
    }

    /// The machine's hardware threads.
    fn threads(window: &web_sys::Window) -> f64 {
        window.navigator().hardware_concurrency()
    }

    fn show_error(message: &str) {
        if let Some(element) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("status"))
        {
            element.set_text_content(Some(message));
        }
    }

    /// What the page opens.
    enum Opening {
        /// A store, or the synthetic field.
        Dataset(Dataset),
        /// A server, its stores and runs.
        Server(voxstrata_studio::Url),
    }

    async fn opening(link: &PageLink, token: Option<String>) -> Result<Opening, String> {
        let server = |url: &str| {
            voxstrata_studio::Url::parse(url)
                .map(Opening::Server)
                .map_err(|e| format!("{url}: {e}"))
        };
        match link.opens() {
            // the server's list, then the store from it (the window opens it with the view)
            Opens::Server(url) | Opens::StoreOfServer(_, url) => server(&url),
            Opens::Store(url) => match Dataset::open_url(&url, token, None).await {
                Ok(dataset) => Ok(Opening::Dataset(dataset)),
                // never a page which does not start: the list of the store's host, which asks
                // for its token where it has one, and the store from it, which says why not
                Err(why) => {
                    web_sys::console::warn_1(&format!("{url}: {why}").into());
                    let mut root =
                        voxstrata_studio::Url::parse(&url).map_err(|e| format!("{url}: {e}"))?;
                    root.set_path("/");
                    root.set_query(None);
                    root.set_fragment(None);
                    Ok(Opening::Server(root))
                }
            },
            Opens::Synthetic => {
                let edge = link
                    .option("synthetic")
                    .and_then(|e| e.parse().ok())
                    .unwrap_or(256);
                Ok(Opening::Dataset(Dataset::synthetic(edge, 3, 16)))
            }
        }
    }

    /// Rewrite the page's address to the query `query` (the view's, then the page's options),
    /// in place of this entry of the tab's history: its state (the tab's token) kept.
    fn write_address(query: &str) {
        let Some(window) = web_sys::window() else {
            return;
        };
        let (Ok(history), Ok(path)) = (window.history(), window.location().pathname()) else {
            return;
        };
        let state = history
            .state()
            .ok()
            .filter(|s| s.is_object())
            .unwrap_or_else(|| js_sys::Object::new().into());
        let url = if query.is_empty() {
            path
        } else {
            format!("{path}?{query}")
        };
        if let Err(why) = history.replace_state_with_url(&state, "", Some(&url)) {
            web_sys::console::warn_1(&why);
        }
    }

    /// Keep `token` (typed by the reader, taken by its server) for the tab: in this page's entry
    /// of its history (`history.state.token`), never in its address, where a reload finds it.
    fn keep_token(token: &str) {
        let Some(window) = web_sys::window() else {
            return;
        };
        let Ok(history) = window.history() else {
            return;
        };
        let location = window.location();
        let state = history
            .state()
            .ok()
            .filter(|s| s.is_object())
            .unwrap_or_else(|| js_sys::Object::new().into());
        let kept = js_sys::Reflect::set(&state, &"token".into(), &token.into());
        let url = format!(
            "{}{}",
            location.pathname().unwrap_or_default(),
            location.search().unwrap_or_default()
        );
        if let Err(why) = kept.and_then(|_| history.replace_state_with_url(&state, "", Some(&url)))
        {
            web_sys::console::warn_1(&why);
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

    /// Measure the reader in this browser: every brick of `level` at time index `time` of field
    /// `field` of the store at `url`, read as the window reads; the bricks per second (each
    /// 1 MiB). From the console: `await window.studio_bench(url, token, "ged", 0, 60)`.
    #[wasm_bindgen]
    pub async fn bench_bricks(
        url: String,
        token: Option<String>,
        field: String,
        level: u8,
        time: u32,
    ) -> Result<f64, JsValue> {
        voxstrata_studio::bench_bricks(&url, token, &field, level, time)
            .await
            .map_err(|e| JsValue::from_str(&e))
    }

    /// The token of `voxstrata serve` the page reads with: from the fragment (`#token=`), which
    /// it then leaves (the address bar and the history are seen and kept: it is a password), to
    /// stay only with this page's entry of the tab's history (`history.state`), where a page
    /// loaded again (reloaded, or back from the back/forward cache, [`crate::leaving`]) finds it.
    fn page_token(window: &web_sys::Window) -> Result<Option<String>, JsValue> {
        let location = window.location();
        let history = window.history()?;
        let Some(token) = location
            .hash()
            .ok()
            .and_then(|h| h.strip_prefix("#token=").map(str::to_owned))
        else {
            let kept = history
                .state()
                .ok()
                .and_then(|state| js_sys::Reflect::get(&state, &"token".into()).ok())
                .and_then(|token| token.as_string());
            return Ok(kept);
        };
        let state = js_sys::Object::new();
        js_sys::Reflect::set(&state, &"token".into(), &token.as_str().into())?;
        let path = format!("{}{}", location.pathname()?, location.search()?);
        history.replace_state_with_url(&state, "", Some(&path))?;
        Ok(Some(token))
    }

    /// Start Studio on the canvas `canvas_id`; the wasm `module` (compiled once by the page)
    /// starts the workers.
    #[wasm_bindgen]
    pub async fn start(canvas_id: &str, module: JsValue) -> Result<WebHandle, JsValue> {
        crate::errors::on_the_page();
        let window = web_sys::window().ok_or("no window")?;
        crate::leaving::on_the_page(&window)?;
        let location = window.location();
        let token = page_token(&window)?;
        let page = PageLink::read(&location.search()?);
        // a mesh store is read in the mesh worker, its pieces made there
        let base = base_url(&window);
        crate::mesh::start(&module, &format!("{base}/mesh-worker.js"));
        let opened = match opening(&page, token.clone()).await {
            Ok(d) => d,
            Err(e) => {
                show_error(&format!("The store could not be opened: {e}"));
                return Err(JsValue::from_str(&e));
            }
        };
        let canvas = window
            .document()
            .and_then(|d| d.get_element_by_id(canvas_id))
            .ok_or("no canvas")?
            .dyn_into::<web_sys::HtmlCanvasElement>()?;
        // the panels drawn in a render worker, or here where it cannot draw
        let size = pool::pool_size(threads(&window));
        let on_main = page.option("render") == Some("main");
        let reduced = reduced_motion(&window);
        // a link of the view opens this page
        let link_base = format!("{}{}", location.origin()?, location.pathname()?);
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
                                Opening::Dataset(dataset) => {
                                    StudioApp::with_link(cc, dataset, link)?
                                }
                                // the token is the tab's: in its memory, never on disk
                                Opening::Server(url) => {
                                    StudioApp::server_with_link(cc, url, token, link)?
                                }
                            }
                        }
                        None => match opened {
                            Opening::Dataset(dataset) => StudioApp::new(cc, dataset)?,
                            Opening::Server(url) => StudioApp::server(cc, url, token)?,
                        }
                        .with_render_note(crate::ON_THE_MAIN_THREAD),
                    };
                    // the view of the link, its geometry and slide read with the tab's token; the
                    // address rewritten as the view changes, the page's options kept
                    Ok(Box::new(
                        app.with_reduced_motion(reduced)
                            .with_view(page.clone(), view_token)
                            .with_link_base(&link_base)
                            .with_token_keeper(Box::new(keep_token))
                            .with_address_writer(Box::new(move |query| {
                                write_address(&page.page_query(query))
                            })),
                    ))
                }),
            )
            .await;
        if let Err(e) = started {
            show_error(&format!("Studio could not start: {e:?}"));
            return Err(e);
        }
        show_error("");
        Ok(WebHandle { runner, ticks })
    }
}

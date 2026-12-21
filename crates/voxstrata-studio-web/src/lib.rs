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
//!
//! The `<voxstrata-studio>` element ([`element`], `element.js`) shows Studio in another page,
//! its attributes the link's names; it never touches that page's address.

#[cfg(target_arch = "wasm32")]
pub mod bridge;
#[cfg(target_arch = "wasm32")]
pub mod element;
#[cfg(target_arch = "wasm32")]
pub mod embed;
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
pub use web::start;

/// The full page of Studio: it owns its address (the view written to it as it changes) and the
/// tab's token (`#token=`, then `history.state`).
#[cfg(target_arch = "wasm32")]
mod web {
    use voxstrata_studio::PageLink;
    use wasm_bindgen::prelude::*;

    use crate::embed::{Embedding, WebHandle, run};

    /// The directory the page is served from.
    fn base_url(window: &web_sys::Window) -> String {
        let href = window.location().href().unwrap_or_default();
        let href = href.split(['?', '#']).next().unwrap_or_default();
        href.rsplit_once('/')
            .map_or(href.to_owned(), |(dir, _)| dir.to_owned())
    }

    /// Say `message` in the page's status (empty: nothing to say).
    fn page_status(message: &str) {
        if let Some(element) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id("status"))
        {
            element.set_text_content(Some(message));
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
    /// starts the workers. The page owns its address: the view is written to it as it changes
    /// (its token kept in the tab's history), and the workers stop as it goes into the
    /// browser's back/forward cache.
    #[wasm_bindgen]
    pub async fn start(canvas_id: &str, module: JsValue) -> Result<WebHandle, JsValue> {
        let window = web_sys::window().ok_or("no window")?;
        crate::leaving::on_the_page(&window)?;
        let location = window.location();
        let token = page_token(&window)?;
        let page = PageLink::read(&location.search()?);
        let canvas = window
            .document()
            .and_then(|d| d.get_element_by_id(canvas_id))
            .ok_or("no canvas")?
            .dyn_into::<web_sys::HtmlCanvasElement>()?;
        // a link of the view opens this page
        let link_base = format!("{}{}", location.origin()?, location.pathname()?);
        let options = page.clone();
        run(Embedding {
            canvas,
            module,
            base: base_url(&window),
            link_base,
            link: page,
            token,
            status: Box::new(page_status),
            pool_cap: u32::MAX,
            hooks: Box::new(move |app| {
                // the address rewritten as the view changes, the page's options kept
                app.with_token_keeper(Box::new(keep_token))
                    .with_address_writer(Box::new(move |query| {
                        write_address(&options.page_query(query))
                    }))
            }),
        })
        .await
    }
}

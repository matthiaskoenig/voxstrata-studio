//! The web entry of Voxstrata Studio: wasm on WebGPU, reading result stores from
//! `voxstrata serve` (or any server that answers `Range` requests).
//!
//! The page's URL says what to open: `?store=<url of the store>&field=<name>&time=<index>`, the
//! token of `voxstrata serve` in the fragment (`#token=<token>`, never sent to a server). A
//! `store` that is the address of the server itself (`?store=http://host:port/`) lists its stores
//! and runs. Without a store it shows the synthetic field.

#[cfg(target_arch = "wasm32")]
mod web {
    use std::sync::Arc;

    use voxstrata_render::Gpu;
    use voxstrata_studio::{Dataset, StudioApp};
    use wasm_bindgen::prelude::*;

    /// The running app, kept by the page.
    #[wasm_bindgen]
    pub struct WebHandle {
        _runner: eframe::WebRunner,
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

    async fn opening(
        params: &web_sys::UrlSearchParams,
        token: Option<String>,
    ) -> Result<Opening, String> {
        match params.get("store") {
            Some(url) if !voxstrata_studio::server_view::is_store_url(&url) => {
                voxstrata_studio::Url::parse(&url)
                    .map(Opening::Server)
                    .map_err(|e| format!("{url}: {e}"))
            }
            Some(url) => Dataset::open_url(&url, token, params.get("field"))
                .await
                .map(Opening::Dataset),
            None => {
                let edge = params
                    .get("synthetic")
                    .and_then(|e| e.parse().ok())
                    .unwrap_or(256);
                Ok(Opening::Dataset(Dataset::synthetic(edge, 3, 16)))
            }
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

    /// Start Studio on the canvas `canvas_id`.
    #[wasm_bindgen]
    pub async fn start(canvas_id: &str) -> Result<WebHandle, JsValue> {
        let window = web_sys::window().ok_or("no window")?;
        let location = window.location();
        let params = web_sys::UrlSearchParams::new_with_str(&location.search()?)?;
        let token = location
            .hash()
            .ok()
            .and_then(|h| h.strip_prefix("#token=").map(str::to_owned));
        if token.is_some() {
            // the token leaves the address bar and the history: it is a password
            let path = format!("{}{}", location.pathname()?, location.search()?);
            window
                .history()?
                .replace_state_with_url(&JsValue::NULL, "", Some(&path))?;
        }
        let time: usize = params.get("time").and_then(|t| t.parse().ok()).unwrap_or(0);
        let opened = match opening(&params, token.clone()).await {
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
                    let app = match opened {
                        Opening::Dataset(dataset) => StudioApp::new(cc, dataset)?,
                        // the token is the tab's: in its memory, never on disk
                        Opening::Server(url) => StudioApp::server(cc, url, token)?,
                    };
                    Ok(Box::new(app.with_time(time)))
                }),
            )
            .await;
        if let Err(e) = started {
            show_error(&format!("Studio could not start: {e:?}"));
            return Err(e);
        }
        show_error("");
        Ok(WebHandle { _runner: runner })
    }
}

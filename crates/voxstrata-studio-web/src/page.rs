//! The full page of Studio (`index.html`): it owns its address, the view written to it as it
//! changes, and the tab's token (`#token=`, then `history.state`); a page shown from the
//! browser's back/forward cache is loaded again. This is the one module of the crate that reads
//! or writes the page's address or history (`cargo xtask check-deps` holds every other one, and
//! `element.js`, to that).

use voxstrata_studio::Credential;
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

/// Keep `token` (typed by the reader, taken by its server) for the tab, with the server it is
/// for: in this page's entry of its history (`history.state.token` and `tokenFor`), never in
/// its address, where a reload finds it.
fn keep_token(token: &Credential) {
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
    let kept = js_sys::Reflect::set(&state, &"token".into(), &token.secret().into())
        .and_then(|_| js_sys::Reflect::set(&state, &"tokenFor".into(), &token.server().into()));
    let url = format!(
        "{}{}",
        location.pathname().unwrap_or_default(),
        location.search().unwrap_or_default()
    );
    if let Err(why) = kept.and_then(|_| history.replace_state_with_url(&state, "", Some(&url))) {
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
    let token = token.and_then(|t| voxstrata_studio::credential_of(&url, &t));
    voxstrata_studio::bench_bricks(&url, token, &field, level, time)
        .await
        .map_err(|e| JsValue::from_str(&e))
}

/// The token of `voxstrata serve` the page reads with, as that of the server it is for: from
/// the fragment (`#token=`), where it is the token of the server of `page` (its `server`, else
/// its store's), which it then leaves (the address bar and the history are seen and kept: it is
/// a password), to stay only with this page's entry of the tab's history (`history.state`,
/// with its server), where a page loaded again (reloaded, or back from the back/forward cache,
/// [`crate::leaving`]) finds it. A token kept is that of the server it was kept for, whatever
/// the page's address names by now.
fn page_token(window: &web_sys::Window, page: &PageLink) -> Result<Option<Credential>, JsValue> {
    let location = window.location();
    let history = window.history()?;
    let Some(token) = location
        .hash()
        .ok()
        .and_then(|h| h.strip_prefix("#token=").map(str::to_owned))
    else {
        let state = history.state().ok();
        let kept = |name: &str| {
            state
                .as_ref()
                .and_then(|state| js_sys::Reflect::get(state, &name.into()).ok())
                .and_then(|value| value.as_string())
        };
        return Ok(kept("token")
            .zip(kept("tokenFor"))
            .and_then(|(token, server)| Credential::new(&server, &token)));
    };
    let token = voxstrata_studio::credential_of_link(page, &token);
    let state = js_sys::Object::new();
    if let Some(token) = &token {
        js_sys::Reflect::set(&state, &"token".into(), &token.secret().into())?;
        js_sys::Reflect::set(&state, &"tokenFor".into(), &token.server().into())?;
    }
    let path = format!("{}{}", location.pathname()?, location.search()?);
    history.replace_state_with_url(&state, "", Some(&path))?;
    Ok(token)
}

/// Load the page again when it is shown from the browser's back/forward cache (its workers
/// stopped as it went there, [`crate::leaving`]).
fn load_again_from_the_cache(window: &web_sys::Window) -> Result<(), JsValue> {
    let show = Closure::<dyn FnMut(web_sys::PageTransitionEvent)>::new(
        |event: web_sys::PageTransitionEvent| {
            if event.persisted()
                && let Some(window) = web_sys::window()
            {
                let _ = window.location().reload();
            }
        },
    );
    window.add_event_listener_with_callback("pageshow", show.as_ref().unchecked_ref())?;
    show.forget();
    Ok(())
}

/// Keep the draft of a study as the page is hidden or left: it may not be shown again. What was
/// edited last is written down at once; where that cannot be, the browser asks whether to leave.
fn keep_the_draft_on_leaving(window: &web_sys::Window, handle: &WebHandle) -> Result<(), JsValue> {
    let runner = handle.runner.clone();
    let hide = Closure::<dyn FnMut()>::new(move || {
        let document = web_sys::window().and_then(|w| w.document());
        if document.is_some_and(|d| d.hidden())
            && let Some(mut app) = runner.app_mut::<voxstrata_studio::StudioApp>()
        {
            app.leave_page();
            app.keep_draft();
        }
    });
    let of = handle.runner.clone();
    let leave = Closure::<dyn FnMut()>::new(move || {
        if let Some(mut app) = of.app_mut::<voxstrata_studio::StudioApp>() {
            app.leave_page();
        }
    });
    window.add_event_listener_with_callback("pagehide", leave.as_ref().unchecked_ref())?;
    leave.forget();
    let of = handle.runner.clone();
    let ask = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        if let Some(mut app) = of.app_mut::<voxstrata_studio::StudioApp>()
            && !app.leave_page()
        {
            event.prevent_default();
        }
    });
    window.add_event_listener_with_callback("beforeunload", ask.as_ref().unchecked_ref())?;
    ask.forget();
    let document = window.document().ok_or("no document")?;
    // (a reload hides the page as well)
    document.add_event_listener_with_callback("visibilitychange", hide.as_ref().unchecked_ref())?;
    hide.forget();
    Ok(())
}

/// Start Studio on the canvas `canvas_id`; the wasm `module` (compiled once by the page)
/// starts the workers. The page owns its address: the view is written to it as it changes
/// (its token kept in the tab's history), and the workers stop as it goes into the
/// browser's back/forward cache. `isolation` is what the page found of its cross-origin
/// isolation for a run
/// ([`voxstrata_studio::run_panel::Isolation::found`]).
#[wasm_bindgen]
pub async fn start(
    canvas_id: &str,
    module: JsValue,
    isolation: Option<String>,
) -> Result<WebHandle, JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    crate::leaving::on_the_page(&window)?;
    load_again_from_the_cache(&window)?;
    let location = window.location();
    let mut page = PageLink::read(&location.search()?);
    let editor = page.take_editor(&location.href()?);
    let token = page_token(&window, &page)?;
    let canvas = window
        .document()
        .and_then(|d| d.get_element_by_id(canvas_id))
        .ok_or("no canvas")?
        .dyn_into::<web_sys::HtmlCanvasElement>()?;
    // a link of the view opens this page
    let link_base = format!("{}{}", location.origin()?, location.pathname()?);
    let options = page.clone();
    let under = canvas.clone();
    let handle = run(Embedding {
        canvas,
        module,
        base: base_url(&window),
        link_base,
        link: page,
        token,
        status: Box::new(page_status),
        pool_cap: u32::MAX,
        isolation: crate::run::isolation(
            crate::run::isolated(),
            isolation.as_deref().unwrap_or("failed"),
        ),
        form: true,
        // (another page of the origin keeps its own)
        drafts: Some(std::rc::Rc::new(crate::drafts::Browser::new(
            &location.pathname()?,
        ))),
        hooks: Box::new(move |app, cc| {
            let app = match editor {
                Some(Ok(address)) => match crate::editor::Frame::new(address.clone(), under, cc) {
                    Ok(frame) => app.with_editor_pane(address, Box::new(frame)),
                    Err(why) => {
                        web_sys::console::warn_1(&why);
                        app.with_warning(
                            "The model editor of the link is not shown: this browser made no frame \
                             for it. Its console says why."
                                .to_owned(),
                        )
                    }
                },
                Some(Err(why)) => app.with_warning(why),
                None => app,
            };
            let app = match crate::folder::picker() {
                Some(pick) => app.with_folder_picker(pick),
                None => app,
            };
            // the address rewritten as the view changes, the page's options kept
            app.with_token_keeper(Box::new(keep_token))
                .with_address_writer(Box::new(move |query| {
                    write_address(&options.page_query(query))
                }))
        }),
    })
    .await?;
    keep_the_draft_on_leaving(&window, &handle)?;
    Ok(handle)
}

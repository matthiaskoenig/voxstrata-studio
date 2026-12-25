//! The `<voxstrata-studio>` element (registered by `element.js`): Studio in a page that is not
//! its own, a docs page. Its attributes are a link's names and values, read by the link's
//! parser ([`PageLink::of_element`], `docs/url.md`); the element follows a change of those
//! alone ([`studio_attributes`]), the page's own (`class`, `style`, `hidden`, ...) leaving the
//! view as it is. It draws in an open shadow root, its canvas sized by the element's own width
//! (its height the page's CSS, else 16 by 10 of its width and at least 480 px, what Studio's
//! bars and a panel take); it shows the page's colour scheme where it names no theme
//! ([`page_scheme`]); it tells the page what it shows through its events ([`detail_of`]):
//! `change` (the view: `query`, `document`), `open` (a store: `store`, `name`, `format`) and
//! `error` (a warning or an error: `message`, `kind`).
//!
//! **The page's address is the page's.** Studio's code here never reads or writes it, nor its
//! history: the full page (`page.rs`, [`crate::start`]) owns them, and an element tells its
//! view in its `change` events instead. `cargo xtask check-deps` holds every module of this
//! crate but the full page's, and `element.js`, to that. (eframe, which runs the window, reads
//! `location` for its own `web_info` and listens to `hashchange` and `popstate`; it never
//! writes them.) A token for a locked store is given by the element's `token` property, which
//! is never an attribute, never in an event and never in the console.
//!
//! Each element runs in a wasm instance of its own on the page's thread, with its own workers
//! ([`let_go`]), so that one which fails leaves the others drawing.

use js_sys::{JSON, Object, Reflect};
use voxstrata_studio::{PageLink, StudioApp, Told};
use voxstrata_ui::{Theme, ThemeKind};
use wasm_bindgen::prelude::*;

use crate::embed::{Embedding, WebHandle, run};

/// The most decode workers an element starts: a docs page holds several elements, and each
/// wasm instance of a page reserves address space of its own (Chrome refuses more at about 70
/// a tab, [`crate::leaving`]); an element's panels are small.
pub const ELEMENT_POOL: u32 = 4;

/// The attributes of every HTML element, which are the page's (its id, class, style, slot,
/// tabindex, ...), not Studio's: never read as a link's names.
const HTML_ATTRIBUTES: &[&str] = &[
    "accesskey",
    "autocapitalize",
    "autocorrect",
    "autofocus",
    "class",
    "contenteditable",
    "dir",
    "draggable",
    "enterkeyhint",
    "exportparts",
    "hidden",
    "id",
    "inert",
    "inputmode",
    "is",
    "itemid",
    "itemprop",
    "itemref",
    "itemscope",
    "itemtype",
    "lang",
    "nonce",
    "part",
    "popover",
    "role",
    "slot",
    "spellcheck",
    "style",
    "tabindex",
    "title",
    "translate",
    "writingsuggestions",
];

/// Whether `name` is an attribute HTML gives every element (also `data-*`, `aria-*` and the
/// event handlers `on*`), which the page uses for itself.
fn is_html_attribute(name: &str) -> bool {
    HTML_ATTRIBUTES.contains(&name)
        || name.starts_with("data-")
        || name.starts_with("aria-")
        || name.starts_with("on")
}

/// The names of the element's attributes that are Studio's (the link's, the page's options and
/// `token`), which the element follows as they change: the one list of the link's parser.
#[wasm_bindgen]
pub fn studio_attributes() -> Vec<String> {
    voxstrata_studio::element_attributes()
        .into_iter()
        .filter(|name| !is_html_attribute(name))
        .collect()
}

/// The attributes of the element `host` that are Studio's, in their order: its names and
/// values, the page's own attributes left out.
pub fn attributes_of(host: &web_sys::Element) -> Vec<(String, String)> {
    let attributes = host.attributes();
    (0..attributes.length())
        .filter_map(|i| attributes.item(i))
        .map(|a| (a.name(), a.value()))
        .filter(|(name, _)| !is_html_attribute(name))
        .collect()
}

/// The colour scheme of the page where the element `host` is (its `color-scheme`, which the
/// page sets and its parts inherit): light or dark; none where the page offers both or says
/// none (`light dark`, `normal`), where the browser goes by the system's, as Studio then does.
pub fn page_scheme(host: &web_sys::Element) -> Option<egui::Theme> {
    let scheme = web_sys::window()?
        .get_computed_style(host)
        .ok()??
        .get_property_value("color-scheme")
        .ok()?;
    let words: Vec<&str> = scheme.split_whitespace().collect();
    match (words.contains(&"light"), words.contains(&"dark")) {
        (true, false) => Some(egui::Theme::Light),
        (false, true) => Some(egui::Theme::Dark),
        _ => None,
    }
}

/// Whether the reader's system prefers light (else Studio is dark, as without a preference).
fn system_light() -> bool {
    web_sys::window()
        .and_then(|w| {
            w.match_media("(prefers-color-scheme: light)")
                .ok()
                .flatten()
        })
        .is_some_and(|m| m.matches())
}

/// The theme the element `host` shows: its `theme` attribute's, else its page's colour
/// scheme, else the system's.
fn theme_of(host: &web_sys::Element) -> ThemeKind {
    match host.get_attribute("theme").as_deref().map(str::trim) {
        Some("light") => ThemeKind::GraphiteLight,
        Some("dark") => ThemeKind::GraphiteDark,
        Some("contrast") => ThemeKind::HighContrast,
        _ => match page_scheme(host) {
            Some(egui::Theme::Light) => ThemeKind::GraphiteLight,
            Some(egui::Theme::Dark) => ThemeKind::GraphiteDark,
            None if system_light() => ThemeKind::GraphiteLight,
            None => ThemeKind::GraphiteDark,
        },
    }
}

/// A colour of the theme as CSS (its alpha where it has one).
pub fn css(c: egui::Color32) -> String {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    if a == 255 {
        format!("rgb({r}, {g}, {b})")
    } else {
        format!("rgba({r}, {g}, {b}, {:.3})", f32::from(a) / 255.0)
    }
}

/// The colours of the element `host`'s own parts, those of the theme it shows, as CSS: its
/// status (what it says while it opens, or why it cannot: the background and the text), then
/// its hint over the view (how the wheel zooms: an overlay's background, hairline and text).
#[wasm_bindgen]
pub fn colours_of(host: &web_sys::Element) -> Vec<String> {
    let p = Theme::new(theme_of(host)).palette;
    // the overlay's fill as it is on the view, opaque: the hint reads over whatever it covers
    let hint = p.view.blend(p.overlay);
    [p.bg, p.muted, hint, p.overlay_line, p.overlay_text]
        .into_iter()
        .map(css)
        .collect()
}

/// The event the element fires of what the window told, and its detail.
pub fn detail_of(told: &Told) -> (&'static str, JsValue) {
    let detail = Object::new();
    let set = |name: &str, value: &JsValue| {
        let _ = Reflect::set(&detail, &name.into(), value);
    };
    let kind = match told {
        Told::View { query, document } => {
            set("query", &query.as_str().into());
            let shown = serde_json::to_string(document)
                .ok()
                .and_then(|text| JSON::parse(&text).ok())
                .unwrap_or(JsValue::NULL);
            set("document", &shown);
            "change"
        }
        Told::Opened {
            store,
            name,
            format,
        } => {
            set(
                "store",
                &store.as_deref().map_or(JsValue::NULL, JsValue::from_str),
            );
            set("name", &name.as_str().into());
            set("format", &format.as_str().into());
            "open"
        }
        Told::Said { error, text } => {
            set("message", &text.as_str().into());
            set("kind", &(if *error { "error" } else { "warning" }).into());
            "error"
        }
    };
    (kind, detail.into())
}

/// The link an element starts with: its last view (`view`, where it showed one before it was
/// let go), else its attributes.
fn link_of(host: &web_sys::Element, view: Option<String>) -> PageLink {
    match view {
        Some(view) => PageLink::resumed(&view, attributes_of(host)),
        None => PageLink::of_element(attributes_of(host)),
    }
}

/// The server the token of an element is bound to, by the `moments` `element.js` kept of it:
/// the one at which the page set the token and, while it was bound to none, each change after
/// it of an attribute which can name a server, in their order. Each moment is an array of
/// strings, the page's base address then (`document.baseURI`) and after it the names and values
/// then of the element's attributes which can name a server
/// ([`voxstrata_studio::TOKEN_ATTRIBUTES`]). It is the server of the first moment whose attributes name
/// one ([`voxstrata_studio::token_server_first_named`]: their `server`, else their store's; an
/// address relative to the page is the page's own), undefined where none does. The element as
/// it is now is no argument: `element.js` keeps the binding, and asks this only of what it
/// copied as the page set each.
#[wasm_bindgen]
pub fn token_server(moments: js_sys::Array) -> Option<String> {
    let text = |value: JsValue| value.as_string().unwrap_or_default();
    voxstrata_studio::token_server_first_named(moments.iter().map(|moment| {
        let moment = js_sys::Array::from(&moment);
        let base = moment.get(0).as_string();
        let attributes = (1..moment.length())
            .step_by(2)
            .map(|i| (text(moment.get(i)), text(moment.get(i + 1))))
            .filter(|(name, _)| !is_html_attribute(name))
            .collect();
        (attributes, base)
    }))
}

/// Start Studio in the element `host` on its `canvas`, saying how it opens in `status`; the
/// wasm `module` (compiled once by `element.js`) starts its workers from `base` (where
/// `element.js` is). It shows the view `view` (the query of its last `change`, where it was
/// started before), else its attributes; it reads with `token` (the element's `token`
/// property) the server `token_for` the token is bound to and no other host: the first server
/// the element's attributes named once the page had set the token ([`token_server`]), or the
/// server which took a token typed in the element. A token bound to no server is not used: what the element
/// shows (its view, a store its reader typed) never says where a token goes.
/// `tell(kind, detail)` is given what the window tells (the element's events),
/// `keep(token, server)` a token the reader typed at a server's prompt and that server.
#[allow(clippy::too_many_arguments)]
#[wasm_bindgen]
pub async fn start_element(
    host: web_sys::HtmlElement,
    canvas: web_sys::HtmlCanvasElement,
    status: web_sys::HtmlElement,
    module: JsValue,
    base: String,
    view: Option<String>,
    token: Option<String>,
    token_for: Option<String>,
    tell: js_sys::Function,
    keep: js_sys::Function,
) -> Result<WebHandle, JsValue> {
    let link = link_of(&host, view);
    let token = voxstrata_studio::credential_of_element(token.as_deref(), token_for.as_deref());
    let shown = status.clone();
    let base = base.trim_end_matches('/').to_owned();
    let hooks = move |app: StudioApp, _: &eframe::CreationContext<'_>| {
        app.with_teller(Box::new(move |told| {
            let (kind, detail) = detail_of(&told);
            if let Err(why) = tell.call2(&JsValue::NULL, &kind.into(), &detail) {
                web_sys::console::warn_1(&why);
            }
        }))
        .with_token_keeper(Box::new(move |token| {
            let _ = keep.call2(
                &JsValue::NULL,
                &token.secret().into(),
                &token.server().into(),
            );
        }))
    };
    let handle = run(Embedding {
        canvas,
        module,
        // Copy link opens the view in Studio's own page, beside element.js
        link_base: format!("{base}/"),
        base,
        link,
        token,
        status: Box::new(move |said| shown.set_text_content(Some(said))),
        pool_cap: ELEMENT_POOL,
        // a run of the element is on the cores its page's isolation allows: it never isolates
        // the page itself (that is the page's, coi.js)
        isolation: crate::run::isolation(crate::run::isolated(), "element"),
        form: false,
        // (the page is another's: nothing of a study is left in it)
        drafts: None,
        hooks: Box::new(hooks),
    })
    .await?;
    handle.set_page_theme_of(page_scheme(&host));
    Ok(handle)
}

/// Let the element's instance go (the element left its page, or the page went into the
/// browser's back/forward cache): its workers stopped, what waits for them failed, so that
/// nothing of it runs on and another element may start in it.
#[wasm_bindgen]
pub fn let_go() {
    crate::mesh::let_go();
    crate::pool::let_go();
    crate::leaving::stop_workers();
    crate::errors::forget();
}

/// The page's colour scheme where the element `host` is: "light", "dark", or "" (the
/// system's).
#[wasm_bindgen]
pub fn scheme_of(host: &web_sys::Element) -> String {
    match page_scheme(host) {
        Some(egui::Theme::Light) => "light",
        Some(egui::Theme::Dark) => "dark",
        None => "",
    }
    .to_owned()
}

#[wasm_bindgen]
impl WebHandle {
    /// Show the view of the element `host`'s attributes, changed: in place where it opens the
    /// store shown; false where it opens another, which the element starts anew for.
    pub fn show(&self, host: &web_sys::Element) -> bool {
        self.runner
            .app_mut::<StudioApp>()
            .is_some_and(|mut app| app.show_link(PageLink::of_element(attributes_of(host))))
    }

    /// Show the page's colour scheme where the element `host` is (it changed).
    pub fn follow_page(&self, host: &web_sys::Element) {
        self.set_page_theme_of(page_scheme(host));
    }

    /// Let the window go: its runner stopped, its device destroyed, its workers stopped.
    pub fn destroy(&self) {
        let device = self.runner.app_mut::<StudioApp>().map(|app| app.device());
        self.runner.destroy();
        let_go();
        if let Some(device) = device {
            device.destroy();
        }
    }

    /// Whether the window failed (a panic): its instance is not started again.
    pub fn has_panicked(&self) -> bool {
        self.runner.has_panicked()
    }
}

impl WebHandle {
    /// Show the page's colour scheme `scheme` (none: the system's).
    pub(crate) fn set_page_theme_of(&self, scheme: Option<egui::Theme>) {
        if let Some(mut app) = self.runner.app_mut::<StudioApp>() {
            app.set_page_theme(scheme);
        }
    }
}

//! The `<voxstrata-studio>` element's work in a browser's page (wasm-bindgen-test, headless
//! Chrome): its attributes read as a link's names, the page's own attributes left alone; the
//! page's colour scheme read where the element is, its theme over it; what the window tells
//! the element made its events' details, never with a token; and `element.js` itself, over the
//! markup of a page, binding a token to its server (with a stand-in for Studio's code, so that
//! no WebGPU is needed).
//!
//! Run with chromedriver (of the Chrome installed) and wasm-bindgen-test-runner (of the
//! wasm-bindgen of Cargo.lock):
//! `CHROMEDRIVER=<chromedriver> cargo test --target wasm32-unknown-unknown -p voxstrata-studio-web --test element`
//! (`.cargo/config.toml` runs wasm tests with wasm-bindgen-test-runner).

#![cfg(target_arch = "wasm32")]

use js_sys::{JSON, Reflect};
use voxstrata_studio::{PageLink, Told};
use voxstrata_studio_web::element::{
    attributes_of, colours_of, css, detail_of, page_scheme, studio_attributes, token_server,
};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_test::{wasm_bindgen_test, wasm_bindgen_test_configure};

wasm_bindgen_test_configure!(run_in_browser);

fn document() -> web_sys::Document {
    web_sys::window().unwrap().document().unwrap()
}

/// A `<voxstrata-studio>` (not defined here: an element of no class) in `parent`.
fn host_in(parent: &web_sys::Element) -> web_sys::HtmlElement {
    let host = document().create_element("voxstrata-studio").unwrap();
    parent.append_child(&host).unwrap();
    host.dyn_into().unwrap()
}

fn get(object: &JsValue, name: &str) -> JsValue {
    Reflect::get(object, &name.into()).unwrap()
}

/// The attributes the element follows (`element.js` observes these alone): the link's names,
/// the page's options and `token`; never the page's own, which leave the view as it is.
#[wasm_bindgen_test]
fn the_attributes_followed_are_the_links_names_never_the_pages_own() {
    let followed = studio_attributes();
    for name in [
        "store", "p1.var", "p16.map", "time", "theme", "render", "token",
    ] {
        assert!(followed.iter().any(|n| n == name), "{name}");
    }
    for name in [
        "class",
        "style",
        "hidden",
        "id",
        "data-chapter",
        "aria-label",
        "tabindex",
    ] {
        assert!(!followed.iter().any(|n| n == name), "{name}");
    }
    // each of them read as Studio's where the element holds it
    let host = host_in(&document().body().unwrap());
    for name in &followed {
        host.set_attribute(name, "1").unwrap();
    }
    assert_eq!(attributes_of(&host).len(), followed.len());
    host.remove();
}

#[wasm_bindgen_test]
fn the_attributes_are_the_links_names_and_the_pages_own_are_left_alone() {
    let host = host_in(&document().body().unwrap());
    for (name, value) in [
        ("id", "first"),
        ("p1.var", "oxygen"),
        ("class", "wide"),
        ("style", "height: 300px"),
        ("time", "2"),
        ("data-chapter", "3"),
        ("aria-label", "The lobule"),
        ("hidden", ""),
        ("slot", "figure"),
        ("onclick", "void 0"),
        ("tabindex", "0"),
        ("zoom", "2"),
    ] {
        host.set_attribute(name, value).unwrap();
    }
    assert_eq!(
        attributes_of(&host),
        [
            ("p1.var".to_owned(), "oxygen".to_owned()),
            ("time".to_owned(), "2".to_owned()),
            // not Studio's: said by the link, as a name Studio does not know
            ("zoom".to_owned(), "2".to_owned()),
        ]
    );
    host.remove();
}

#[wasm_bindgen_test]
fn the_pages_colour_scheme_is_read_where_the_element_is() {
    let root: web_sys::HtmlElement = document().document_element().unwrap().dyn_into().unwrap();
    let host = host_in(&document().body().unwrap());
    for (scheme, read) in [
        ("dark", Some(egui::Theme::Dark)),
        ("only light", Some(egui::Theme::Light)),
        ("light", Some(egui::Theme::Light)),
        // both: the browser picks by the system's preference, as Studio does
        ("light dark", None),
        ("normal", None),
    ] {
        root.style().set_property("color-scheme", scheme).unwrap();
        assert_eq!(page_scheme(&host), read, "{scheme}");
    }
    // a part of the page of its own scheme
    let part = document().create_element("div").unwrap();
    part.set_attribute("style", "color-scheme: dark").unwrap();
    document().body().unwrap().append_child(&part).unwrap();
    root.style().set_property("color-scheme", "light").unwrap();
    let inner = host_in(&part);
    assert_eq!(page_scheme(&inner), Some(egui::Theme::Dark));
    // the colours of the status and the hint: the theme shown, the element's own over the
    // page's
    let dark = voxstrata_ui::Theme::new(voxstrata_ui::ThemeKind::GraphiteDark).palette;
    let parts = |kind| {
        let p = voxstrata_ui::Theme::new(kind).palette;
        // (the hint's ground opaque: the overlay's fill as it is on the view)
        let hint = p.view.blend(p.overlay);
        assert_eq!(hint.a(), 255);
        [p.bg, p.muted, hint, p.overlay_line, p.overlay_text].map(css)
    };
    assert_eq!(
        colours_of(&inner),
        parts(voxstrata_ui::ThemeKind::GraphiteDark)
    );
    assert_eq!(
        css(dark.bg),
        format!("rgb({}, {}, {})", dark.bg.r(), dark.bg.g(), dark.bg.b())
    );
    // an overlay's colours keep their alpha
    assert!(
        css(dark.overlay).starts_with("rgba("),
        "{}",
        css(dark.overlay)
    );
    inner.set_attribute("theme", "light").unwrap();
    assert_eq!(
        colours_of(&inner),
        parts(voxstrata_ui::ThemeKind::GraphiteLight)
    );
    root.style().remove_property("color-scheme").unwrap();
    part.remove();
    host.remove();
}

#[wasm_bindgen_test]
fn what_the_window_tells_is_an_event_of_the_element_never_with_a_token() {
    let query = "store=http://h/a.zarr&p1.var=oxygen&time=2";
    let document = PageLink::read(&format!("{query}&token=secret")).view;
    let (kind, detail) = detail_of(&Told::View {
        query: query.to_owned(),
        document: Box::new(document),
    });
    assert_eq!(kind, "change");
    assert_eq!(get(&detail, "query"), query);
    let shown = get(&detail, "document");
    let panel = Reflect::get_u32(&get(&shown, "panels"), 0).unwrap();
    assert_eq!(get(&panel, "variable"), "oxygen");
    assert_eq!(get(&get(&shown, "shared"), "time"), 2.0);
    let text: String = JSON::stringify(&detail).unwrap().into();
    assert!(
        !text.contains("token") && !text.contains("secret"),
        "{text}"
    );

    let (kind, detail) = detail_of(&Told::Opened {
        store: Some("http://h/a.zarr".into()),
        name: "a.zarr".into(),
        format: "result/5".into(),
    });
    assert_eq!(kind, "open");
    assert_eq!(get(&detail, "store"), "http://h/a.zarr");
    assert_eq!(get(&detail, "name"), "a.zarr");
    assert_eq!(get(&detail, "format"), "result/5");
    let (_, detail) = detail_of(&Told::Opened {
        store: None,
        name: "synthetic".into(),
        format: "synthetic".into(),
    });
    assert!(get(&detail, "store").is_null());

    for (error, said) in [(true, "error"), (false, "warning")] {
        let (kind, detail) = detail_of(&Told::Said {
            error,
            text: "The element's zoom is not a setting Studio knows, so it is left out.".into(),
        });
        assert_eq!(kind, "error");
        assert_eq!(
            get(&detail, "message"),
            "The element's zoom is not a setting Studio knows, so it is left out."
        );
        assert_eq!(get(&detail, "kind"), said);
    }
}

#[wasm_bindgen_test]
async fn a_store_let_go_while_no_mesh_worker_runs_starts_none() {
    use voxstrata_studio_web::mesh;
    // a worker script of this page's origin, which answers nothing
    let parts = js_sys::Array::of1(&JsValue::from_str(""));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("text/javascript");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).unwrap();
    let script = web_sys::Url::create_object_url_with_blob(&blob).unwrap();
    mesh::start(&JsValue::NULL, &script);
    assert!(!mesh::worker_running(), "none before a message needs one");
    // a run's store let go: the mesh worker told, on the next turn of the page's loop
    voxstrata_studio::live_voxels::release(5);
    pause(50).await;
    let started = mesh::worker_running();
    mesh::let_go();
    let _ = web_sys::Url::revoke_object_url(&script);
    assert!(!started, "a store let go starts no mesh worker");
}

/// Two servers a page names (as the rule writes them), and a token.
const FIRST: &str = "http://first.example:8000/";
const OTHER: &str = "http://other.example:9000/";
const TOKEN: &str = "secret";

/// The page of [`Page`]: its element's `{attributes}`, and a script which sets the `{token}`
/// before `element.js` (a module, run after it) defines the element, with a stand-in for
/// Studio's code. The stand-in asks this crate's own `token_server` and `studio_attributes`,
/// and keeps in `given` what each start of Studio is given: the element's store, the token and
/// the server it is for. It shows no change in place, so that each change starts Studio anew.
/// It loads once `release()` is called.
const TOKEN_PAGE: &str = r#"<!DOCTYPE html>
<html lang="en">
<body>
  <voxstrata-studio {attributes}></voxstrata-studio>
  <script>
    const element = document.querySelector("voxstrata-studio");
    window.given = [];
    // (a headless browser may have no WebGPU: the element asks only whether there is an adapter)
    Object.defineProperty(Navigator.prototype, "gpu", {
      get: () => ({ requestAdapter: async () => ({}) }),
    });
    const { token_server, studio_attributes } = parent.studioTest;
    const glue = {
      token_server,
      studio_attributes,
      scheme_of: () => "",
      colours_of: () => ["", "", "", "", ""],
      let_go() {},
      start_element: async (host, _canvas, _status, _module, _base, _view, token, server) => {
        given.push([host.getAttribute("store"), token, server]);
        return {
          show: () => false,
          follow_page() {},
          stats: () => "null",
          has_panicked: () => false,
          destroy() {},
          free() {},
        };
      },
    };
    const released = new Promise((ok) => (window.release = ok));
    window.__voxstrataStudioCode = async () => {
      await released;
      return { glue, module: null };
    };
    element.token = "{token}";
    // the page's own module, as text: what it loads is resolved against the page's address
    const module = document.createElement("script");
    module.type = "module";
    module.textContent = parent.studioTest.script;
    document.body.append(module);
  </script>
</body>
</html>
"#;

/// A page in a frame of its own (its custom elements are its own), in which `element.js`
/// defines the element over its markup.
struct Page {
    frame: web_sys::Element,
    /// The starts of Studio seen so far.
    seen: u32,
}

impl Page {
    /// The page whose element has `attributes` and the token set early, once the element is
    /// defined; Studio's code is not loaded yet.
    async fn of(attributes: &str) -> Page {
        // this crate's rule, for the frame's stand-in
        let server = Closure::<dyn Fn(js_sys::Array) -> Option<String>>::new(token_server);
        let names = Closure::<dyn Fn() -> Vec<String>>::new(studio_attributes);
        let shared = js_sys::Object::new();
        Reflect::set(&shared, &"token_server".into(), &server.into_js_value()).unwrap();
        Reflect::set(&shared, &"studio_attributes".into(), &names.into_js_value()).unwrap();
        let script = include_str!("../web/element.js");
        Reflect::set(&shared, &"script".into(), &script.into()).unwrap();
        let window = web_sys::window().unwrap();
        Reflect::set(&window, &"studioTest".into(), &shared).unwrap();

        let frame = document().create_element("iframe").unwrap();
        let page = TOKEN_PAGE
            .replace("{attributes}", attributes)
            .replace("{token}", TOKEN);
        frame.set_attribute("srcdoc", &page).unwrap();
        document().body().unwrap().append_child(&frame).unwrap();
        let page = Page { frame, seen: 0 };
        page.wait(
            "element.js defines the element",
            "!!window.release && !!customElements.get('voxstrata-studio')",
        )
        .await;
        page
    }

    /// The value of the JavaScript `code` in the page.
    fn eval(&self, code: &str) -> JsValue {
        let window = get(&self.frame, "contentWindow");
        // (a function of the frame's realm, not of this page's `Function`)
        let eval: js_sys::Function = get(&window, "eval").unchecked_into();
        eval.call1(&window, &code.into()).unwrap()
    }

    /// Wait until `code` is true in the page (at most 5 s).
    async fn wait(&self, what: &str, code: &str) {
        for _ in 0..250 {
            if self.eval(code).is_truthy() {
                return;
            }
            pause(20).await;
        }
        panic!("{what}: not within 5 s");
    }

    /// Studio's code loads.
    fn load(&self) {
        self.eval("release()");
    }

    /// Set the attribute `name` of the element.
    fn set(&self, name: &str, value: &str) {
        self.eval(&format!("element.setAttribute('{name}', '{value}')"));
    }

    /// What the next start of Studio is given: the element's store, the token, its server.
    async fn next_given(&mut self) -> [Option<String>; 3] {
        let n = self.seen;
        self.wait("Studio starts", &format!("given.length > {n}"))
            .await;
        self.seen += 1;
        let given = self.eval(&format!("given[{n}]"));
        [0, 1, 2].map(|i| Reflect::get_u32(&given, i).unwrap().as_string())
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.frame.remove();
    }
}

async fn pause(ms: i32) {
    let done = js_sys::Promise::new(&mut |done, _| {
        let _ = web_sys::window()
            .unwrap()
            .set_timeout_with_callback_and_timeout_and_arguments_0(&done, ms);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(done).await;
}

/// The address of the store `name` of `host`.
fn store_of(host: &str, name: &str) -> String {
    format!("{host}stores/{name}.zarr")
}

/// What a start is given: the store shown, the token, bound to `server`.
fn given(store: &str, server: &str) -> [Option<String>; 3] {
    [store, TOKEN, server].map(|v| Some(v.to_owned()))
}

/// The first by the rule (`server`, else the store's), not the first written.
#[wasm_bindgen_test]
async fn an_early_token_is_bound_to_the_first_server_of_the_markup() {
    let store = store_of(FIRST, "a");
    let mut page = Page::of(&format!(r#"store="{store}""#)).await;
    page.load();
    assert_eq!(page.next_given().await, given(&store, FIRST));
    drop(page);

    let elsewhere = store_of(OTHER, "b");
    let mut page = Page::of(&format!(r#"store="{elsewhere}" server="{FIRST}""#)).await;
    page.load();
    assert_eq!(page.next_given().await, given(&elsewhere, FIRST));
}

#[wasm_bindgen_test]
async fn a_geometry_written_before_the_store_does_not_take_its_token() {
    let (geometry, store) = (store_of(OTHER, "geometry"), store_of(FIRST, "a"));
    let mut page = Page::of(&format!(r#"geometry="{geometry}" store="{store}""#)).await;
    page.load();
    assert_eq!(page.next_given().await, given(&store, FIRST));
}

#[wasm_bindgen_test]
async fn a_token_does_not_follow_a_store_set_to_another_host() {
    let (store, elsewhere) = (store_of(FIRST, "a"), store_of(OTHER, "b"));
    // once Studio runs
    let mut page = Page::of(&format!(r#"store="{store}""#)).await;
    page.load();
    assert_eq!(page.next_given().await, given(&store, FIRST));
    page.set("store", &elsewhere);
    assert_eq!(page.next_given().await, given(&elsewhere, FIRST));
    // (set again, it is the other host's: the page says so)
    page.eval("element.token = element.token");
    assert_eq!(page.next_given().await, given(&elsewhere, OTHER));
    drop(page);

    // before Studio's code has loaded: the store of the markup, and the first one set
    let mut page = Page::of(&format!(r#"store="{store}""#)).await;
    page.set("store", &elsewhere);
    page.load();
    assert_eq!(page.next_given().await, given(&elsewhere, FIRST));
    drop(page);
    let mut page = Page::of("").await;
    page.set("store", &store);
    page.set("store", &elsewhere);
    page.load();
    assert_eq!(page.next_given().await, given(&elsewhere, FIRST));
}

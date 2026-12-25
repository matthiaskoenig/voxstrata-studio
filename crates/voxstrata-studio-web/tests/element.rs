//! The `<voxstrata-studio>` element's work in a browser's page (wasm-bindgen-test, headless
//! Chrome): its attributes read as a link's names, the page's own attributes left alone; the
//! page's colour scheme read where the element is, its theme over it; what the window tells
//! the element made its events' details, never with a token.
//!
//! Run with chromedriver (of the Chrome installed) and wasm-bindgen-test-runner (of the
//! wasm-bindgen of Cargo.lock):
//! `CHROMEDRIVER=<chromedriver> cargo test --target wasm32-unknown-unknown -p voxstrata-studio-web --test element`
//! (`.cargo/config.toml` runs wasm tests with wasm-bindgen-test-runner).

#![cfg(target_arch = "wasm32")]

use js_sys::{JSON, Reflect};
use voxstrata_studio::{PageLink, Told};
use voxstrata_studio_web::element::{
    attributes_of, colours_of, css, detail_of, page_scheme, studio_attributes,
};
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
    let turn = js_sys::Promise::new(&mut |done, _| {
        let _ = web_sys::window()
            .unwrap()
            .set_timeout_with_callback_and_timeout_and_arguments_0(&done, 50);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(turn).await;
    let started = mesh::worker_running();
    mesh::let_go();
    let _ = web_sys::Url::revoke_object_url(&script);
    assert!(!started, "a store let go starts no mesh worker");
}

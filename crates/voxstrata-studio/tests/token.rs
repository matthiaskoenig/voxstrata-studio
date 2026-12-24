//! A server's token goes to the server it was given for and to no other host: not with a
//! geometry or a slide a link names, not with an address typed while the server is connected,
//! not with a store its list points to elsewhere, and not along a redirect.

mod common;

use std::time::{Duration, Instant};

use common::settle;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_compute::serve::testing::{self, FakeServe};
use voxstrata_devhost::{LOCKED_TOKEN, Served};
use voxstrata_io::testing::{Result5Builder, SlideBuilder};
use voxstrata_studio::StudioApp;

/// The token of the locked server of these tests.
const TOKEN: &str = "s3cret";

fn builder() -> Result5Builder {
    Result5Builder::new([16, 16, 8], 5.0, &[0.0, 1.0, 2.0])
        .field("glucose", "mM", |_, z, y, x| (8 + x + y + z) as f32 / 10.0)
}

fn launched(address: &str) -> Harness<'static, StudioApp> {
    let address = address.to_owned();
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::launch(cc, Some(&address), None).expect("the window opens")
        })
}

/// Step until `done` (or fail after 30 s).
fn until(
    h: &mut Harness<'static, StudioApp>,
    what: &str,
    mut done: impl FnMut(&StudioApp) -> bool,
) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "waited 30 s for {what}: {}",
            h.state().unsettled()
        );
        common::step(h);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The locked server (it asks for [`TOKEN`]) of the store `runs/a`, and the directory it
/// serves.
fn locked_server() -> (FakeServe, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    builder().write(&root.path().join("runs/a/result.zarr"));
    let fake =
        FakeServe::start(vec![testing::store("runs/a", 3, 3)], Some(TOKEN)).with_files(root.path());
    (fake, root)
}

/// Another host, which holds a slide (`slide.zarr`) and a store (`other/result.zarr`) and takes
/// any request; and the directory it serves.
fn other_host() -> (Served, tempfile::TempDir) {
    let root = tempfile::tempdir().unwrap();
    SlideBuilder::small().write(&root.path().join("slide.zarr"));
    builder().write(&root.path().join("other/result.zarr"));
    let host = voxstrata_devhost::serve(root.path().to_path_buf(), 0).unwrap();
    (host, root)
}

/// What `host` was asked since it started (each request: its line and headers), once it was
/// asked for something with each of `parts` in its path: without that the test would prove
/// nothing.
fn asked(h: &mut Harness<'static, StudioApp>, host: &Served, parts: &[&str]) -> Vec<String> {
    let mut requests: Vec<String> = Vec::new();
    let start = Instant::now();
    let first_line = |r: &String| r.lines().next().unwrap_or_default().to_owned();
    while !parts
        .iter()
        .all(|part| requests.iter().any(|r| first_line(r).contains(part)))
    {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the other host was never asked for {parts:?}: {:?}",
            requests.iter().map(first_line).collect::<Vec<_>>()
        );
        h.step();
        requests.extend(host.asked.try_iter());
        std::thread::sleep(Duration::from_millis(10));
    }
    // what still comes after the first of them
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    requests.extend(host.asked.try_iter());
    requests
}

/// No request of `requests` carries an `Authorization` header (nor any header with a token in
/// it).
fn assert_no_token(requests: &[String], tokens: &[&str]) {
    for request in requests {
        let lower = request.to_ascii_lowercase();
        assert!(
            !lower.contains("authorization") && !tokens.iter().any(|t| request.contains(t)),
            "another host was sent the token:\n{request}"
        );
    }
}

#[test]
fn a_links_geometry_and_slide_on_another_host_are_read_without_the_stores_token() {
    let (fake, _files) = locked_server();
    let (other, _others) = other_host();
    let link = format!(
        "?store={}g/{}/stores/runs/a/result.zarr&geometry={}&slide={}#token={TOKEN}",
        fake.base(),
        testing::GENERATION,
        other.url("/geometry.zarr"),
        other.url("/slide.zarr"),
    );
    let mut h = launched(&link);
    // the token is the server's: its store opens with it
    until(&mut h, "the locked store open", |a| {
        a.store_name().is_some()
    });
    let requests = asked(&mut h, &other, &["/geometry.zarr", "/slide.zarr"]);
    assert_no_token(&requests, &[TOKEN]);
}

#[test]
fn a_geometry_and_a_slide_added_from_another_host_are_read_without_the_stores_token() {
    let (fake, _files) = locked_server();
    let (other, _others) = other_host();
    let link = format!(
        "?store={}g/{}/stores/runs/a/result.zarr#token={TOKEN}",
        fake.base(),
        testing::GENERATION,
    );
    let mut h = launched(&link);
    until(&mut h, "the locked store open", |a| {
        a.store_name().is_some()
    });
    settle(&mut h);
    h.state_mut().add_geometry(&other.url("/geometry.zarr"));
    h.state_mut().add_slide(&other.url("/slide.zarr"));
    let requests = asked(&mut h, &other, &["/geometry.zarr", "/slide.zarr"]);
    assert_no_token(&requests, &[TOKEN]);
}

#[test]
fn an_address_typed_while_a_server_is_connected_is_read_without_that_servers_token() {
    let (other, _others) = other_host();
    // a store which is listed but not there: the list then offers the field for an address
    let fake = FakeServe::start(vec![testing::store("runs/missing", 3, 3)], Some(TOKEN));
    let mut h = launched(&format!("{}#token={TOKEN}", fake.base()));
    settle(&mut h);
    assert_eq!(h.state().server_view().unwrap().stores().len(), 1);
    h.get_by_role_and_label(Role::Link, "runs/missing").click();
    until(&mut h, "the answer", |a| a.opening_failed().is_some());
    settle(&mut h);
    // the field of the server's list: the address of a store on another host
    h.get_by_role_and_label(Role::TextInput, "Address").focus();
    h.step();
    h.get_by_role_and_label(Role::TextInput, "Address")
        .type_text(&other.url("/other/result.zarr"));
    h.step();
    h.key_press(egui::Key::Enter);
    until(&mut h, "the other host's store open", |a| {
        a.store_name().is_some()
    });
    let requests = asked(&mut h, &other, &["/other/result.zarr"]);
    assert_no_token(&requests, &[TOKEN]);
}

#[test]
fn a_store_a_servers_list_points_to_on_another_host_is_read_without_the_servers_token() {
    let (other, _others) = other_host();
    // a server whose list names a store by a whole address, on another host
    let mut elsewhere = testing::store("runs/elsewhere", 3, 3);
    elsewhere.href = other.url("/other/result.zarr");
    let fake = FakeServe::start(vec![elsewhere], Some(TOKEN));
    let mut h = launched(&format!("{}#token={TOKEN}", fake.base()));
    settle(&mut h);
    h.get_by_role_and_label(Role::Link, "runs/elsewhere")
        .click();
    let requests = asked(&mut h, &other, &["/other/result.zarr"]);
    assert_no_token(&requests, &[TOKEN]);
}

#[test]
fn a_redirect_to_another_host_does_not_take_the_token_along() {
    // a locked host which holds a store of its own, and sends the reader of another store and
    // of a slide on to another host
    let root = tempfile::tempdir().unwrap();
    builder().write(&root.path().join("own/result.zarr"));
    let locked = voxstrata_devhost::serve(root.path().to_path_buf(), 0).unwrap();
    let (other, _others) = other_host();
    let moved = |address: &str| locked.url(&format!("/locked/to/{}/{address}", other.port));
    for (address, link) in [
        (
            "other/result.zarr",
            format!("?store={}#token={LOCKED_TOKEN}", moved("other/result.zarr")),
        ),
        (
            "slide.zarr",
            format!(
                "?store={}&slide={}#token={LOCKED_TOKEN}",
                locked.url("/locked/own/result.zarr"),
                moved("slide.zarr")
            ),
        ),
    ] {
        let mut h = launched(&link);
        // the locked host took the token (it redirects only with it), the other never sees it
        let start = Instant::now();
        let mut redirected = false;
        while !redirected {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{address}: the locked host was not asked for it with its token"
            );
            h.step();
            redirected = locked.asked.try_iter().any(|r| {
                r.contains("/locked/to/") && r.to_ascii_lowercase().contains("authorization")
            });
            std::thread::sleep(Duration::from_millis(10));
        }
        let requests = asked(&mut h, &other, &[address]);
        assert_no_token(&requests, &[LOCKED_TOKEN]);
    }
}

/// The attributes of an element: names and values.
fn attributes(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn an_elements_token_is_bound_to_the_server_of_its_attributes_and_to_nothing_it_shows() {
    use voxstrata_studio::{credential_of_element, token_server_of_element};
    let a = "http://a.example:8000/runs/one/result.zarr";
    let b = "http://b.example:9000/runs/two/result.zarr";
    // the server of the store the attributes name, or the server they name
    let of_store = token_server_of_element(attributes(&[("store", a), ("height", "400")]), None)
        .expect("the store's server");
    assert!(of_store.starts_with("http://a.example:8000/"), "{of_store}");
    let of_server =
        token_server_of_element(attributes(&[("server", "http://a.example:8000/")]), None);
    assert_eq!(of_server.as_deref(), Some("http://a.example:8000/"));
    // attributes naming no server (nothing, a path with no page to be relative to, a synthetic
    // field, an empty store) bind to none
    let page = "http://page.example/docs/figure.html";
    for (none, base) in [
        (attributes(&[]), None),
        (attributes(&[]), Some(page)),
        (attributes(&[("store", "runs/one/result.zarr")]), None),
        (attributes(&[("synthetic", "64")]), Some(page)),
        (attributes(&[("store", " ")]), Some(page)),
        (attributes(&[("height", "runs/one")]), Some(page)),
        // (a page read from a file has no host to send a token to)
        (
            attributes(&[("store", "runs/one/result.zarr")]),
            Some("file:///home/reader/figure.html"),
        ),
    ] {
        assert_eq!(
            token_server_of_element(none.clone(), base),
            None,
            "{none:?} {base:?}"
        );
    }
    // the token bound opens its server and is said to no other address: not a store of another
    // host the element shows by now, whoever named it
    let bound = credential_of_element(Some("s3cret"), Some(&of_store)).expect("bound");
    assert_eq!(bound.bearer_for(a).as_deref(), Some("Bearer s3cret"));
    assert_eq!(bound.bearer_for(b), None);
    // a token bound to no server is no credential: nothing can send it
    assert!(credential_of_element(Some("s3cret"), None).is_none());
    assert!(credential_of_element(None, Some(&of_store)).is_none());
    assert!(credential_of_element(Some("s3cret"), Some("runs/one")).is_none());
    // the binding is of the attributes alone: a view on another host (what the reader typed,
    // which an element started anew shows) is no argument of it, and the link of such a start
    // would name the other host
    let resumed =
        voxstrata_studio::PageLink::resumed(&format!("store={b}"), attributes(&[("store", a)]));
    let by_view = voxstrata_studio::credential_of_link(&resumed, "s3cret").expect("a server");
    assert!(
        by_view.bearer_for(b).is_some(),
        "the hazard the binding avoids"
    );
    assert_eq!(
        token_server_of_element(attributes(&[("store", a)]), None).as_deref(),
        Some(of_store.as_str())
    );
}

#[test]
fn an_address_relative_to_the_page_binds_a_token_to_the_pages_own_host() {
    use voxstrata_studio::{credential_of_element, token_server_of_element};
    let page = "http://page.example:8080/docs/figure.html";
    let b = "http://b.example:9000/open/result.zarr";
    for store in ["/locked/result.zarr", "data/result.zarr", "../result.zarr"] {
        let server = token_server_of_element(attributes(&[("store", store)]), Some(page))
            .unwrap_or_else(|| panic!("{store} names the page's host"));
        assert_eq!(server, "http://page.example:8080/", "{store}");
        let bound = credential_of_element(Some("s3cret"), Some(&server)).expect("bound");
        assert_eq!(bound.bearer_for(b), None);
        assert!(
            bound
                .bearer_for("http://page.example:8080/locked/result.zarr/zarr.json")
                .is_some()
        );
    }
    // a relative server likewise, and it is asked before the store
    let server = token_server_of_element(
        attributes(&[("store", b), ("server", "/serve/")]),
        Some(page),
    );
    assert_eq!(server.as_deref(), Some("http://page.example:8080/serve/"));
    // a whole address is itself, whatever the page
    let whole = token_server_of_element(attributes(&[("store", b)]), Some(page));
    assert_eq!(whole.as_deref(), Some("http://b.example:9000/"));
}

#[test]
fn an_elements_token_is_bound_by_the_first_moment_which_names_a_server_and_by_none_after_it() {
    use voxstrata_studio::token_server_first_named;
    let page = Some("http://page.example/docs/figure.html".to_owned());
    let a = "http://a.example:8000/locked/result.zarr";
    let b = "http://b.example:9000/open/result.zarr";
    let moment = |pairs: &[(&str, &str)]| (attributes(pairs), page.clone());
    let of_a = Some("http://a.example:8000/");
    // the token set with its store: that moment, whatever the page sets next
    let set_with = [moment(&[("store", a)]), moment(&[("store", b)])];
    assert_eq!(token_server_first_named(set_with).as_deref(), of_a);
    // the token set before any attribute: the first change which names a server, and not the
    // one after it (the store the page sets next, before Studio's code has loaded)
    let set_before = [
        moment(&[]),
        moment(&[("store", a)]),
        moment(&[("store", b)]),
    ];
    assert_eq!(token_server_first_named(set_before).as_deref(), of_a);
    // a relative store is the page's host, set before the token or after it
    let of_page = Some("http://page.example/");
    let relative = ("store", "/locked/result.zarr");
    let relative_first = [moment(&[relative]), moment(&[("store", b)])];
    assert_eq!(token_server_first_named(relative_first).as_deref(), of_page);
    let relative_after = [moment(&[]), moment(&[relative]), moment(&[("store", b)])];
    assert_eq!(token_server_first_named(relative_after).as_deref(), of_page);
    // an element of a page's markup has all its attributes as it is defined: one moment, bound
    // by the rule's rank (the server, else the store, else the geometry), whatever their order
    let b_server = "http://b.example:9000/";
    let markup = [moment(&[("geometry", b), ("store", a)])];
    assert_eq!(token_server_first_named(markup).as_deref(), of_a);
    let markup = [moment(&[
        ("store", b),
        ("server", "http://a.example:8000/"),
    ])];
    assert_eq!(token_server_first_named(markup).as_deref(), of_a);
    // (set by script one after the other, each is a moment of its own: the first which names)
    let script = [
        moment(&[]),
        moment(&[("store", a)]),
        moment(&[("store", a), ("server", b_server)]),
    ];
    assert_eq!(token_server_first_named(script).as_deref(), of_a);
    // moments which name none bind to none
    let none = [moment(&[]), moment(&[("theme", "dark")])];
    assert_eq!(token_server_first_named(none), None);
    assert_eq!(token_server_first_named([]), None);
}

#[test]
fn the_element_hears_each_change_of_the_attributes_which_can_name_a_tokens_server() {
    let script = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../voxstrata-studio-web/web/element.js"),
    )
    .expect("element.js");
    let names: Vec<String> = voxstrata_studio::TOKEN_ATTRIBUTES
        .iter()
        .map(|name| format!("{name:?}"))
        .collect();
    let heard = format!("static observedAttributes = [{}];", names.join(", "));
    assert!(
        script.contains(&heard),
        "element.js should hear each of them as it is set: {heard}"
    );
    // each of them names a server, and no other attribute of a link does
    let address = "http://a.example:8000/runs/one/result.zarr";
    for name in voxstrata_studio::element_attributes() {
        let named = voxstrata_studio::token_server_of_element(
            attributes(&[(name.as_str(), address)]),
            None,
        );
        assert_eq!(
            named.is_some(),
            voxstrata_studio::TOKEN_ATTRIBUTES.contains(&name.as_str()),
            "{name}"
        );
    }
}

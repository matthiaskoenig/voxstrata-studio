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
        h.step();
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

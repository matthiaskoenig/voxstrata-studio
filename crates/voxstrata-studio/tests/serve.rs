//! A store still being written, followed; and a `voxstrata serve` (a fake one on
//! `127.0.0.1:0`): its stores and runs, a store opened from it and back, its token, an address
//! that is no server.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{assert_apart, settle};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use voxstrata_compute::serve::testing::{self, FakeServe};
use voxstrata_compute::serve::{RunState, ServeMessage, Url};
use voxstrata_doc::present::NOT_WRITTEN;
use voxstrata_io::testing::Result5Builder;
use voxstrata_studio::server_view::Connection;
use voxstrata_studio::{Dataset, StudioApp};

fn builder() -> Result5Builder {
    Result5Builder::new([16, 16, 8], 5.0, &[0.0, 1.0, 2.0]).field("glucose", "mM", |t, z, y, x| {
        (t * 8 + x + y + z) as f32 / 10.0
    })
}

fn store_of(b: &Result5Builder) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.zarr");
    b.write(&path);
    (dir, path)
}

fn harness_of(path: &Path, every: Duration) -> Harness<'static, StudioApp> {
    harness_sized(path, every, [1280.0, 800.0])
}

fn harness_sized(path: &Path, every: Duration, size: [f32; 2]) -> Harness<'static, StudioApp> {
    let path = path.to_owned();
    Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&path, Some("glucose")).expect("the store opens");
            StudioApp::new(cc, dataset)
                .expect("the window")
                .with_refresh_every(every)
        })
}

/// The window of the server at `base`, which it names `label`: the fake server answers at a
/// free port, another in each run, and the pictures show the name.
fn named_harness(base: &Url, label: &str) -> Harness<'static, StudioApp> {
    let mut h = server_harness(base);
    h.state_mut().show_server_as(label);
    h
}

fn server_harness(base: &Url) -> Harness<'static, StudioApp> {
    let base = base.clone();
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::server(cc, base, None).expect("the window"))
}

/// Step until `done` (or fail after `seconds`).
fn until(
    h: &mut Harness<'static, StudioApp>,
    seconds: u64,
    what: &str,
    done: impl Fn(&StudioApp) -> bool,
) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(seconds),
            "waited {seconds} s for {what}: {}",
            h.state().unsettled()
        );
        common::step(h);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The nodes whose text starts with `prefix`.
fn starting<'h>(
    h: &'h Harness<'static, StudioApp>,
    prefix: &'h str,
) -> impl Iterator<Item = egui_kittest::Node<'h>> + 'h {
    h.query_all_by(move |n| {
        n.label().is_some_and(|l| l.starts_with(prefix))
            || n.value().is_some_and(|v| v.starts_with(prefix))
    })
    .filter(|n| n.accesskit_node().role() != Role::TextRun)
}

/// Type `text` into the field `label`, replacing what it holds.
fn type_into(h: &mut Harness<'static, StudioApp>, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).focus();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.get_by_role_and_label(Role::TextInput, label)
        .type_text(text);
    h.step();
}

/// A picture of the window, resting, into `results`.
fn snapshot(h: &mut Harness<'static, StudioApp>, results: &mut SnapshotResults, name: &str) {
    h.event(egui::Event::PointerGone);
    settle(h);
    results.add(common::window_snapshot(h, name));
}

/// The pictures compared (not on a machine which renders them otherwise).
fn compare(results: SnapshotResults) {
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

#[test]
fn a_growing_store_is_followed_at_its_last_time() {
    let (_dir, path) = store_of(&builder().written(2));
    // (the window's clock: a test step is a quarter of a second)
    let mut h = harness_of(&path, voxstrata_studio::refresh::EVERY);
    settle(&mut h);
    // a store still being written opens at its last time written
    assert_eq!(h.state().time(), 1);
    assert!(!h.state().notes().iter().any(|n| n == NOT_WRITTEN));
    // the run writes its next time: the view at the last time follows it, its bricks read
    builder().write(&path);
    until(&mut h, 20, "the next time", |a| a.time() == 2);
    settle(&mut h);
    assert!(
        !h.state().notes().iter().any(|n| n == NOT_WRITTEN),
        "{:?}",
        h.state().notes()
    );
    assert!(h.state().refresh_failed().is_none());
}

#[test]
fn a_view_before_the_last_time_stays_where_it_is() {
    let (_dir, path) = store_of(&builder().written(2));
    let mut h = harness_of(&path, Duration::from_secs(60));
    settle(&mut h);
    h.state_mut().set_time(0);
    settle(&mut h);
    builder().write(&path);
    h.state_mut().refresh();
    until(&mut h, 20, "the refresh", |a| a.settled());
    settle(&mut h);
    assert_eq!(h.state().time(), 0);
}

#[test]
fn a_failed_refresh_shows_over_the_canvas() {
    let b = builder().written(1);
    let (_dir, path) = store_of(&b);
    let mut h = harness_of(&path, Duration::from_secs(60));
    settle(&mut h);
    assert_eq!(starting(&h, voxstrata_studio::refresh::FAILED).count(), 0);
    // the store's root damaged while it is written
    std::fs::write(path.join("zarr.json"), "{").unwrap();
    h.state_mut().refresh();
    until(&mut h, 20, "the failure", |a| a.refresh_failed().is_some());
    let mut results = SnapshotResults::new();
    snapshot(&mut h, &mut results, "studio_refresh_failed");
    assert_eq!(starting(&h, voxstrata_studio::refresh::FAILED).count(), 1);
    // mended: Retry reads it, and the failure goes
    builder().write(&path);
    h.get_by_role_and_label(Role::Button, "Retry").click();
    until(&mut h, 20, "the store read", |a| {
        a.refresh_failed().is_none()
    });
    settle(&mut h);
    assert_eq!(starting(&h, voxstrata_studio::refresh::FAILED).count(), 0);
    compare(results);
}

#[test]
fn the_server_lists_its_stores_and_opens_one() {
    let root = tempfile::tempdir().unwrap();
    builder().write(&root.path().join("runs/a/result.zarr"));
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], None);
    let fake = fake.with_files(root.path());
    let mut h = named_harness(fake.base(), "127.0.0.1:47811");
    settle(&mut h);
    assert!(h.state().showing_server());
    assert_eq!(
        h.state().server_view().map(|v| v.connection().clone()),
        Some(Connection::Open)
    );
    // another store appears while the list shows
    fake.event(&ServeMessage::Store(testing::store("runs/b", 1, 3)));
    until(&mut h, 10, "the store from the events", |a| {
        a.server_view().is_some_and(|v| v.stores().len() == 2)
    });
    let mut results = SnapshotResults::new();
    snapshot(&mut h, &mut results, "studio_server");
    // its name opens it, over the network
    // (a picture alone would not say what is missing)
    h.get_by_role_and_label(Role::Button, "Search commands");
    h.get_by_role_and_label(Role::Link, "runs/a").click();
    until(&mut h, 30, "the store open", |a| !a.showing_server());
    settle(&mut h);
    assert_eq!(h.state().store_name(), Some("a"));
    assert!(fake.file_requests() > 0);
    // Back returns to the list, and back again to the store
    let label = format!(
        "Back to the server {}",
        h.state().server_view().unwrap().label()
    );
    h.get_by_role_and_label(Role::Button, &label).click();
    settle(&mut h);
    assert!(h.state().showing_server());
    h.get_by_role_and_label(Role::Button, "Back to the store")
        .click();
    settle(&mut h);
    assert!(!h.state().showing_server());
    compare(results);
}

#[test]
fn a_server_needing_a_token_asks_for_it_once() {
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], Some("s3cret"));
    let mut h = named_harness(fake.base(), "127.0.0.1:47812");
    settle(&mut h);
    assert!(h.state().server_view().unwrap().asks_token());
    let label = h.state().server_view().unwrap().label().to_owned();
    assert_eq!(
        starting(&h, &format!("The server at {label} asks")).count(),
        1
    );
    let mut results = SnapshotResults::new();
    snapshot(&mut h, &mut results, "studio_token");
    // a wrong token: asked again, saying so
    type_into(&mut h, "Token", "nope");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert!(h.state().server_view().unwrap().asks_token());
    assert_eq!(starting(&h, voxstrata_studio::token::REFUSED).count(), 1);
    // the right one: the stores come, and nothing asks again
    type_into(&mut h, "Token", "s3cret");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    let view = h.state().server_view().unwrap();
    assert!(!view.asks_token());
    assert_eq!(view.connection(), &Connection::Open);
    assert_eq!(view.stores().len(), 1);
    // the token typed is this server's: it opens it and nothing else
    let taken = view.credential().expect("the token typed");
    assert_eq!(taken.secret(), "s3cret");
    assert_eq!(taken.server(), fake.base().as_str());
    compare(results);
}

#[test]
fn an_address_nothing_answers_at_says_so_once() {
    let base = Url::parse("http://127.0.0.1:1/").unwrap();
    let mut h = server_harness(&base);
    settle(&mut h);
    let said = "No answer from 127.0.0.1:1.";
    assert_eq!(starting(&h, said).count(), 1);
    // what to do, and the form to open another address
    assert_eq!(starting(&h, "Check the address").count(), 1);
    h.get_by_role_and_label(Role::TextInput, "Address");
    h.get_by_role_and_label(Role::Button, "Retry");
    for _ in 0..20 {
        h.step();
    }
    assert_eq!(starting(&h, said).count(), 1, "said once");
}

#[test]
fn an_address_that_is_no_server_says_so_once() {
    // a static host answers there
    let root = tempfile::tempdir().unwrap();
    let host = voxstrata_devhost::serve(root.path().to_path_buf(), 0).unwrap();
    let base = Url::parse(&host.url("/")).unwrap();
    let mut h = server_harness(&base);
    settle(&mut h);
    let said = format!(
        "What answers at {} {}.",
        h.state().server_view().unwrap().label(),
        voxstrata_studio::server_view::NO_SERVER
    );
    assert_eq!(starting(&h, &said).count(), 1);
    // the form to open another address
    h.get_by_role_and_label(Role::TextInput, "Address");
}

#[test]
fn a_run_starts_from_the_form_and_stop_says_so() {
    let fake = FakeServe::start(Vec::new(), None);
    let mut h = named_harness(fake.base(), "127.0.0.1:47813");
    settle(&mut h);
    // the button to start one stands at the window's right edge, as the title bar's search
    // over it does (not at the end of the lists' column, in the middle of a wide window)
    let button = h.get_by_role_and_label(Role::Button, "New run").rect();
    assert!(
        (button.right() - (1280.0 - 24.0)).abs() <= 1.0,
        "the New run button at {button:?} in a window 1280 wide"
    );
    h.get_by_role_and_label(Role::Button, "New run").click();
    settle(&mut h);
    // each field can be emptied and typed anew, a key at a time
    for (name, text) in [
        ("Study", "a.json"),
        ("Output", "runs/b"),
        ("Voxel edge (µm)", "20"),
        ("Threads", "4"),
    ] {
        type_into(&mut h, name, "old");
        for _ in 0.."old".len() {
            h.key_press(egui::Key::Backspace);
            h.step();
        }
        h.step();
        let mut typed = String::new();
        for key in text.chars() {
            h.event(egui::Event::Text(key.into()));
            h.step();
            typed.push(key);
            let field = h.get_by_role_and_label(Role::TextInput, name);
            assert_eq!(field.value().unwrap_or_default(), typed, "{name}");
        }
        for _ in text.chars() {
            h.key_press(egui::Key::Backspace);
            h.step();
        }
    }
    type_into(&mut h, "Study", "nope.json");
    type_into(&mut h, "Output", "out");
    let mut results = SnapshotResults::new();
    snapshot(&mut h, &mut results, "studio_new_run");
    // Enter starts; the server's refusal shows under the form
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert_eq!(starting(&h, "no study nope.json").count(), 1);
    // a study the server has: the run starts, the form closes, the run is listed
    type_into(&mut h, "Study", "study.json");
    h.get_by_role_and_label(Role::Button, "Start").click();
    settle(&mut h);
    let runs = h.state().server_view().unwrap().runs().to_vec();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].state, RunState::Running);
    assert_eq!(
        h.query_all_by_role_and_label(Role::TextInput, "Study")
            .count(),
        0,
        "the form closed"
    );
    // Stop says the run was stopped
    h.get_by_role_and_label(Role::Button, "Stop r1").click();
    until(&mut h, 10, "the run stopped", |a| {
        a.server_view().unwrap().runs()[0].state == RunState::Stopped
    });
    h.step();
    assert_eq!(starting(&h, "The run r1 was stopped.").count(), 1);
    assert_eq!(
        h.state().server_view().unwrap().runs()[0].state,
        RunState::Stopped
    );
    compare(results);
}

#[test]
fn a_followed_store_draws_its_new_times_as_a_store_opened_afresh() {
    // at first the values are 1 to 2; the run then writes a time of values up to 101, beyond
    // what the half floats of the first extent hold
    let grow = || {
        Result5Builder::new([16, 16, 8], 5.0, &[0.0, 1.0, 2.0]).field(
            "glucose",
            "mM",
            |t, _, _, x| {
                if t < 2 {
                    1.0 + x as f32 / 16.0
                } else {
                    1.0 + 100.0 * x as f32 / 16.0
                }
            },
        )
    };
    let (_dir, path) = store_of(&grow().written(2));
    let mut h = harness_of(&path, voxstrata_studio::refresh::EVERY);
    settle(&mut h);
    grow().write(&path);
    until(&mut h, 20, "the next time", |a| a.time() == 2);
    settle(&mut h);
    let followed = h.state_mut().capture_panel(0).expect("a picture");
    let mut fresh = harness_of(&path, Duration::from_secs(3600));
    fresh.state_mut().set_time(2);
    settle(&mut fresh);
    let afresh = fresh.state_mut().capture_panel(0).expect("a picture");
    let differ = followed
        .pixels()
        .zip(afresh.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0).any(|(x, y)| x.abs_diff(y) > 2))
        .count();
    assert_eq!(differ, 0, "pixels differ");
}

#[test]
fn a_note_leaves_the_fitted_slice_where_it_is() {
    let (_dir, path) = store_of(&builder().written(2));
    // a narrow window: the note does not fit beside the panel's title
    let mut h = harness_sized(&path, voxstrata_studio::refresh::EVERY, [400.0, 800.0]);
    settle(&mut h);
    let slice = |h: &Harness<'static, StudioApp>| {
        h.state()
            .panel_chrome(0)
            .and_then(|c| c.slice)
            .expect("a slice")
    };
    let before = slice(&h);
    assert!(!h.state().notes().iter().any(|n| n == NOT_WRITTEN));
    // the next time is not written yet: the panel says so, over the picture
    h.get_by_label("Next time").click();
    settle(&mut h);
    assert!(
        h.state().notes().iter().any(|n| n == NOT_WRITTEN),
        "{:?}",
        h.state().notes()
    );
    assert_eq!(slice(&h), before, "the slice moved for the note");
    assert_apart(&h, 0, "with the note");
}

/// The window of the link `link`, read with `token`, which tells `kept` the tokens it keeps.
fn link_harness(
    base: &Url,
    link: String,
    token: Option<String>,
    kept: std::sync::mpsc::Sender<String>,
) -> Harness<'static, StudioApp> {
    let base = base.clone();
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let token = token.and_then(|t| voxstrata_studio::credential_of(base.as_str(), &t));
            StudioApp::server(cc, base.clone(), token.clone())
                .expect("the window")
                .with_token_keeper(Box::new(move |t| {
                    assert_eq!(
                        t.server(),
                        base.as_str(),
                        "the token is kept for its server"
                    );
                    let _ = kept.send(t.secret().to_owned());
                }))
                .with_view(voxstrata_studio::PageLink::read(&link), token)
        })
}

#[test]
fn a_link_keeps_the_server_its_store_came_from_and_the_token_typed_for_it() {
    let root = tempfile::tempdir().unwrap();
    builder().write(&root.path().join("runs/a/result.zarr"));
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], Some("s3cret"));
    let fake = fake.with_files(root.path());
    let base = fake.base().to_string();
    let store = format!("{base}g/{}/stores/runs/a/result.zarr", testing::GENERATION);
    let link = format!("store={store}&server={base}&p1.view=3d");
    // no token: the server asks for it, the store waits, and nothing is said of it
    let (kept, keeps) = std::sync::mpsc::channel();
    let mut h = link_harness(fake.base(), link.clone(), None, kept);
    settle(&mut h);
    assert!(h.state().server_view().unwrap().asks_token());
    assert_eq!(h.state().store_name(), None);
    assert_eq!(starting(&h, "The store could not be opened").count(), 0);
    // typed: kept for the tab, and the link's store opens as the link holds it
    type_into(&mut h, "Token", "s3cret");
    h.key_press(egui::Key::Enter);
    until(&mut h, 30, "the link's store open", |a| {
        a.store_name().is_some()
    });
    settle(&mut h);
    assert_eq!(keeps.try_recv().ok().as_deref(), Some("s3cret"));
    assert_eq!(
        h.state().document().panels[0].settings.view,
        voxstrata_doc::ViewKind::ThreeD
    );
    assert_eq!(h.state().address(), link);
    // with the token (as a reload has it): the store, no prompt
    let (kept, _keeps) = std::sync::mpsc::channel();
    let mut h = link_harness(fake.base(), link.clone(), Some("s3cret".to_owned()), kept);
    until(&mut h, 30, "the link's store open", |a| {
        a.store_name().is_some()
    });
    settle(&mut h);
    assert!(!h.state().server_view().unwrap().asks_token());
    assert_eq!(h.state().address(), link);
    // Back goes to the server's list
    let label = format!(
        "Back to the server {}",
        h.state().server_view().unwrap().label()
    );
    h.get_by_role_and_label(Role::Button, &label).click();
    settle(&mut h);
    assert!(h.state().showing_server());
    assert_eq!(h.state().address(), format!("server={base}"));
}

#[test]
fn a_links_store_waits_for_its_server_through_an_outage_and_retry() {
    let root = tempfile::tempdir().unwrap();
    builder().write(&root.path().join("runs/a/result.zarr"));
    // the server is down, its port kept: no other test is given it
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], None).with_files(root.path());
    fake.set_down(true);
    let base = fake.base().clone();
    let store = format!("{base}g/{}/stores/runs/a/result.zarr", testing::GENERATION);
    let link = format!("store={store}&server={base}&p1.view=3d");
    let (kept, _keeps) = std::sync::mpsc::channel();
    let mut h = link_harness(&base, link.clone(), None, kept);
    settle(&mut h);
    // not an answer: the store is not asked for, nothing is said of it, the address is the link
    assert_eq!(h.state().store_name(), None);
    assert_eq!(starting(&h, "The store could not be opened").count(), 0);
    assert_eq!(h.state().address(), link);
    // the server back, Retry: the link's store opens as the link holds it
    fake.set_down(false);
    h.get_by_role_and_label(Role::Button, "Retry").click();
    until(&mut h, 30, "the link's store open", |a| {
        a.store_name().is_some()
    });
    settle(&mut h);
    assert_eq!(
        h.state().document().panels[0].settings.view,
        voxstrata_doc::ViewKind::ThreeD
    );
    assert_eq!(h.state().address(), link);
    assert!(fake.file_requests() > 0);
}

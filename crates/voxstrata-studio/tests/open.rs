//! Opening a store: by its address or from a folder, what is said of one which is not there,
//! cannot be reached or asks for its token, and a store made again while it is shown.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{in_a_link, settle};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use voxstrata_compute::serve::testing::{self, FakeServe};
use voxstrata_compute::serve::{RunState, ServeMessage};
use voxstrata_io::testing::{Result4Builder, Result5Builder};
use voxstrata_studio::{Dataset, StudioApp};

fn builder() -> Result5Builder {
    Result5Builder::new([16, 16, 8], 5.0, &[0.0, 1.0, 2.0])
        .field("glucose", "mM", |_, z, y, x| (8 + x + y + z) as f32 / 10.0)
        .field("lactate", "mM", |_, z, y, x| (4 + x + y + z) as f32 / 10.0)
}

/// `builder`'s store as the run started at `started` writes it.
fn run_of(started: &str) -> Result5Builder {
    builder().provenance(serde_json::json!({"run": {"started_utc": started}}))
}

fn harness(
    size: [f32; 2],
    build: impl FnOnce(&mut eframe::CreationContext<'_>) -> StudioApp + 'static,
) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(build)
}

/// The window `voxstrata-studio <address>` opens (none: without an argument).
fn launched(address: Option<&str>) -> Harness<'static, StudioApp> {
    launched_sized(address, [1280.0, 800.0])
}

fn launched_sized(address: Option<&str>, size: [f32; 2]) -> Harness<'static, StudioApp> {
    let address = address.map(str::to_owned);
    harness(size, move |cc| {
        StudioApp::launch(cc, address.as_deref(), None).expect("the window opens")
    })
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

/// Step until the window says `text` (a message goes again by itself).
fn until_said(h: &mut Harness<'static, StudioApp>, text: &str) {
    let start = Instant::now();
    while !says(h, text) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "nothing said {text:?}: {:?}",
            words(h)
        );
        common::step(h);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The words the window shows.
fn words(h: &Harness<'static, StudioApp>) -> Vec<String> {
    let mut out: Vec<String> = h
        .query_all_by(|_| true)
        .filter(|n| n.accesskit_node().role() != Role::TextRun)
        .flat_map(|n| {
            let n = n.accesskit_node();
            [n.label(), n.value()].into_iter().flatten()
        })
        .filter(|w| !w.is_empty())
        .collect();
    out.dedup();
    out
}

/// Whether the window shows words with `part` in them.
fn says(h: &Harness<'static, StudioApp>, part: &str) -> bool {
    words(h).iter().any(|w| w.contains(part))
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

/// The fake server on `port` (its pictures show its address), whether it is there.
fn fake_on(port: u16, stores: Vec<voxstrata_compute::serve::StoreEntry>) -> (FakeServe, bool) {
    match FakeServe::start_on(port, stores.clone(), None) {
        Ok(fake) => (fake, true),
        Err(_) => (FakeServe::start(stores, None), false),
    }
}

/// The address of store `path` on `fake`, of the generation `generation`.
fn store_url(fake: &FakeServe, generation: &str, path: &str) -> String {
    format!("{}g/{generation}/stores/{path}/result.zarr", fake.base())
}

#[test]
fn a_missing_store_says_so() {
    let root = tempfile::tempdir().unwrap();
    builder().write(&root.path().join("run.zarr"));
    let host = voxstrata_devhost::serve(root.path().to_path_buf(), 0).unwrap();
    let missing = host.url("/nothing.zarr");
    let mut h = launched(Some(&missing));
    settle(&mut h);
    assert!(
        says(
            &h,
            &format!("There is no store at {missing}: no zarr.json is there. Check the address.")
        ),
        "{:?}",
        words(&h)
    );
    // beside a field for another address, which opens it
    type_into(&mut h, "Address", &host.url("/run.zarr"));
    h.key_press(egui::Key::Enter);
    until(&mut h, 30, "the store open", |a| a.store_name().is_some());
    settle(&mut h);
    assert_eq!(h.state().store_name(), Some("run.zarr"));
    // a directory which is not there, and one which holds no store
    for directory in [root.path().join("gone.zarr"), root.path().to_path_buf()] {
        let directory = directory.display().to_string();
        let mut h = launched(Some(&directory));
        settle(&mut h);
        assert!(
            says(&h, &format!("There is no store at {directory}")),
            "{:?}",
            words(&h)
        );
        h.get_by_role_and_label(Role::TextInput, "Address");
    }
}

#[test]
fn without_a_store_the_window_offers_an_address_and_a_folder() {
    let mut results = SnapshotResults::new();
    let mut h = launched(None);
    settle(&mut h);
    assert_eq!(h.state().store_name(), None, "nothing is opened by itself");
    h.get_by_role_and_label(Role::TextInput, "Address");
    h.get_by_role_and_label(Role::Button, "Open");
    h.get_by_role_and_label(Role::Button, "Open folder");
    snapshot(&mut h, &mut results, "studio_start");
    // what is no address says so beside the field, which keeps it
    type_into(&mut h, "Address", "ftp://example.org/run.zarr");
    h.get_by_role_and_label(Role::Button, "Open").click();
    settle(&mut h);
    assert!(
        says(&h, "ftp://example.org/run.zarr is not an address"),
        "{:?}",
        words(&h)
    );
    // on a phone, in the light theme, a long reason
    let gone = "http://127.0.0.1:1/a/rather/long/path/to/the/store/of/a/run/result.zarr";
    let mut h = launched_sized(Some(gone), [360.0, 400.0]);
    h.state_mut().set_light();
    settle(&mut h);
    assert!(
        says(&h, "No server answers at 127.0.0.1:1"),
        "{:?}",
        words(&h)
    );
    snapshot(&mut h, &mut results, "studio_start_failed_phone");
    compare(results);
}

#[test]
fn a_store_opens_from_a_local_folder() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("liver/result.zarr");
    builder().write(&path);
    let folders = std::rc::Rc::new(std::cell::RefCell::new(vec![
        path.clone(),
        root.path().to_path_buf(),
    ]));
    let chosen = folders.clone();
    let mut h = harness([1280.0, 800.0], move |cc| {
        StudioApp::launch(cc, None, None)
            .expect("the window opens")
            .with_folder_picker(Box::new(move |_| {
                Box::pin(std::future::ready(chosen.borrow_mut().pop()))
            }))
    });
    settle(&mut h);
    // a folder which is no store says so
    h.get_by_role_and_label(Role::Button, "Open folder").click();
    settle(&mut h);
    until(&mut h, 10, "the refusal", StudioApp::settled);
    settle(&mut h);
    assert!(says(&h, "There is no store at"), "{:?}", words(&h));
    h.get_by_role_and_label(Role::Button, "Open folder").click();
    until(&mut h, 30, "the store open", |a| a.store_name().is_some());
    settle(&mut h);
    assert_eq!(h.state().store_name(), Some("liver"));
    // no folder chosen: nothing changes
    assert!(folders.borrow().is_empty());
}

#[test]
fn a_store_of_a_server_which_does_not_open_says_why_beside_the_address() {
    // listed, but its files are not there
    let root = tempfile::tempdir().unwrap();
    builder().write(&root.path().join("runs/b/result.zarr"));
    let fake = FakeServe::start(
        vec![
            testing::store("runs/a", 3, 3),
            testing::store("runs/b", 3, 3),
        ],
        None,
    )
    .with_files(root.path());
    let base = fake.base().to_string();
    let mut h = launched(Some(&base));
    settle(&mut h);
    h.get_by_role_and_label(Role::Link, "runs/a").click();
    settle(&mut h);
    until(&mut h, 10, "the answer", StudioApp::settled);
    // it stays, not a message which goes
    for _ in 0..60 {
        h.step();
    }
    assert!(says(&h, "There is no store at"), "{:?}", words(&h));
    h.get_by_role_and_label(Role::TextInput, "Address");
    // another one opens
    h.get_by_role_and_label(Role::Link, "runs/b").click();
    until(&mut h, 30, "the store open", |a| a.store_name().is_some());
}

#[test]
fn a_store_made_again_is_opened_again_with_its_view() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("run.zarr");
    run_of("2026-12-20T10:00:00Z").written(2).write(&path);
    let mut h = {
        let path = path.clone();
        harness([1280.0, 800.0], move |cc| {
            StudioApp::new(cc, Dataset::open(&path, Some("lactate")).unwrap())
                .unwrap()
                .with_refresh_every(Duration::from_secs(3600))
        })
    };
    h.state_mut().set_time(0);
    h.state_mut().document_mut().panels[0].settings.colormap = voxstrata_doc::Colormap::Magma;
    settle(&mut h);
    // the run started again in the same directory, of other values
    std::fs::remove_dir_all(&path).unwrap();
    Result5Builder::new([32, 16, 8], 5.0, &[0.0, 1.0, 2.0, 3.0])
        .field("glucose", "mM", |_, _, _, _| 1.0)
        .field("lactate", "mM", |_, _, _, x| x as f32)
        .provenance(serde_json::json!({"run": {"started_utc": "2026-12-21T10:00:00Z"}}))
        .written(2)
        .write(&path);
    h.state_mut().refresh();
    until(&mut h, 20, "the store as it is now", |a| {
        a.report()["times"] == 4
    });
    h.step();
    assert!(says(&h, "The store was made again"), "{:?}", words(&h));
    settle(&mut h);
    assert_eq!(h.state().refresh_failed(), None);
    assert_eq!(h.state().field(), "lactate");
    assert_eq!(h.state().time(), 0);
    assert_eq!(
        h.state().document().panels[0].settings.colormap,
        voxstrata_doc::Colormap::Magma
    );
}

#[test]
fn stores_opened_one_after_another_leave_no_pictures_of_their_panels() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("run.zarr");
    builder().write(&path);
    let geometry = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../voxstrata-io/tests/data/geometry-slide-field.zarr");
    let mut h = launched(Some(&path.display().to_string()));
    settle(&mut h);
    assert_eq!(h.state().pictures_held(), 1);
    for at in [&geometry, &path, &geometry] {
        let link = voxstrata_studio::PageLink::read("theme=dark");
        h.state_mut()
            .open_store(Dataset::open(at, None).unwrap(), Some(link));
        settle(&mut h);
        assert_eq!(h.state().pictures_held(), 1, "{}", at.display());
    }
}

#[test]
fn a_link_to_a_store_made_again_opens_it_at_its_new_address() {
    let root = tempfile::tempdir().unwrap();
    run_of("2026-12-20T10:00:00Z").write(&root.path().join("runs/a/result.zarr"));
    let old = testing::store("runs/a", 3, 3);
    let fake = FakeServe::start(vec![old.clone()], None).with_files(root.path());
    let before = store_url(&fake, testing::GENERATION, "runs/a");
    // made again on the server: the address of the generation before is gone (HTTP 410)
    let now = testing::made_again(old, "ba9876543210");
    fake.set_stores(vec![now.clone()]);
    let after = store_url(&fake, "ba9876543210", "runs/a");
    for link in [
        before.clone(),
        format!("?store={before}&p1.view=3d"),
        format!("?store={before}&server={}&p1.view=3d", fake.base()),
    ] {
        let mut h = launched(Some(&link));
        until(&mut h, 30, "the store open", |a| a.store_name().is_some());
        settle(&mut h);
        assert!(
            h.state().address().starts_with(&format!("store={after}")),
            "{link}: {}",
            h.state().address()
        );
        if link.contains("3d") {
            assert!(h.state().address().contains("p1.view=3d"));
        }
    }
    // and one shown while it is made again, told by the server's events
    let mut h = launched(Some(&format!("?store={after}&server={}", fake.base())));
    until(&mut h, 30, "the store open", |a| a.store_name().is_some());
    settle(&mut h);
    let next = testing::made_again(now, "aaaaaaaaaaaa");
    run_of("2026-12-22T10:00:00Z").write(&root.path().join("runs/a/result.zarr"));
    fake.set_stores(vec![next.clone()]);
    fake.event(&ServeMessage::Store(next));
    until(&mut h, 30, "the address of the store as it is now", |a| {
        a.address().contains("aaaaaaaaaaaa")
    });
    settle(&mut h);
    assert_eq!(h.state().refresh_failed(), None);
}

#[test]
fn a_store_made_again_behind_the_servers_list_keeps_its_view() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("runs/a/result.zarr");
    run_of("2026-12-20T10:00:00Z").write(&store);
    let old = testing::store("runs/a", 3, 3);
    let fake = FakeServe::start(vec![old.clone()], None).with_files(root.path());
    let link = format!(
        "?store={}&server={}&p1.view=3d&p1.map=magma&clip=0",
        store_url(&fake, testing::GENERATION, "runs/a"),
        fake.base()
    );
    let mut h = launched(Some(&link));
    until(&mut h, 30, "the store open", |a| a.store_name().is_some());
    settle(&mut h);
    let view = |h: &Harness<'static, StudioApp>| {
        let address = h.state().address();
        address
            .split_once("&server=")
            .map(|(_, rest)| rest.to_owned())
            .unwrap_or(address)
    };
    let before = view(&h);
    assert!(before.contains("p1.view=3d"), "{before}");
    // back in the server's list, where the run is started again
    let list = format!(
        "Back to the server {}",
        h.state().server_view().unwrap().label()
    );
    h.get_by_label(&list).click();
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Back to the store");
    run_of("2026-12-21T10:00:00Z").write(&store);
    let now = testing::made_again(old, "ba9876543210");
    fake.event(&ServeMessage::Store(now));
    until_said(&mut h, "The store was made again");
    // (the store behind the list is not drawn: it rests once it shows)
    for _ in 0..20 {
        h.step();
    }
    // the list still shows; the store behind it as it was
    h.get_by_role_and_label(Role::Button, "Back to the store")
        .click();
    settle(&mut h);
    assert!(h.state().address().contains("ba9876543210"));
    assert_eq!(view(&h), before);
}

#[test]
fn a_store_made_again_while_another_fails_to_open_is_opened_again_after_it() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("runs/a/result.zarr");
    run_of("2026-12-20T10:00:00Z").write(&store);
    let old = testing::store("runs/a", 3, 3);
    let other = testing::store("runs/b", 3, 3);
    let fake = FakeServe::start(vec![old.clone(), other], None).with_files(root.path());
    let mut h = launched(Some(&format!(
        "?store={}&server={}&p1.map=magma",
        store_url(&fake, testing::GENERATION, "runs/a"),
        fake.base()
    )));
    until(&mut h, 30, "the store open", |a| a.store_name().is_some());
    settle(&mut h);
    let list = format!(
        "Back to the server {}",
        h.state().server_view().unwrap().label()
    );
    h.get_by_label(&list).click();
    settle(&mut h);
    // another store of the list, which is slow to say that it is not there
    fake.hold(Some("runs/b/"));
    h.get_by_role_and_label(Role::Link, "runs/b").click();
    h.step();
    h.step();
    // meanwhile the store shown is made again, and the window finds it so
    run_of("2026-12-21T10:00:00Z").write(&store);
    fake.event(&ServeMessage::Store(testing::made_again(
        old,
        "ba9876543210",
    )));
    for _ in 0..100 {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!says(&h, "The store was made again"), "one opens at a time");
    fake.hold(None);
    until_said(&mut h, "The store was made again");
    // (the store behind the list is not drawn: it rests once it shows)
    for _ in 0..20 {
        h.step();
    }
    assert_eq!(h.state().refresh_failed(), None);
    // why the other did not open is said still
    assert!(says(&h, "There is no store at"), "{:?}", words(&h));
    h.get_by_role_and_label(Role::Button, "Back to the store")
        .click();
    settle(&mut h);
    assert!(h.state().address().contains("ba9876543210"));
    assert!(h.state().address().contains("p1.map=magma"));
}

#[test]
fn a_store_opened_before_its_server_answers_names_it_in_its_link() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("runs/a/result.zarr");
    builder().write(&path);
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], None).with_files(root.path());
    let url = store_url(&fake, testing::GENERATION, "runs/a");
    let server = fake.base().clone();
    // the server is slow to say what it is: the store is open first
    fake.set_down(true);
    let at = url.clone();
    let mut h = harness([1280.0, 800.0], move |cc| {
        StudioApp::server(cc, server, None).expect("the window")
    });
    h.state_mut()
        .open_store(Dataset::open(&path, None).unwrap().at(&at), None);
    settle(&mut h);
    assert_eq!(h.state().address(), format!("store={url}"));
    fake.set_down(false);
    h.state_mut().ask_server();
    until(&mut h, 20, "the server's name in the link", |a| {
        a.address() == format!("store={url}&server={}", fake.base())
    });
}

#[test]
fn a_store_below_a_path_like_a_servers_on_another_host_says_its_own_error() {
    // a static host whose path looks like serve-1's: what answers there is no voxstrata server
    let root = tempfile::tempdir().unwrap();
    let below = "g/0123456789ab/stores/runs/a/result.zarr";
    builder().write(&root.path().join(below));
    let host = voxstrata_devhost::serve(root.path().to_path_buf(), 0).unwrap();
    let base = host.url("/");
    let link = format!("?store={}&server={base}", host.url(&format!("/{below}")));
    let mut h = launched(Some(&link));
    until(&mut h, 30, "the store of the static host", |a| {
        a.store_name().is_some()
    });
    settle(&mut h);
    // one which is not there: its own error, not only that no server answers
    let gone = host.url("/g/0123456789ab/stores/runs/b/result.zarr");
    let mut h = launched(Some(&format!("?store={gone}&server={base}")));
    settle(&mut h);
    until(&mut h, 20, "the answer", StudioApp::settled);
    settle(&mut h);
    assert!(says(&h, "There is no store at"), "{:?}", words(&h));
}

#[test]
fn an_image_that_failed_to_open_is_read_again_on_retry() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("run.zarr");
    builder().write(&path);
    let group = path.join("fields/lactate/zarr.json");
    let whole = std::fs::read(&group).unwrap();
    let mut results = SnapshotResults::new();
    let mut h = {
        let path = path.clone();
        harness([1280.0, 800.0], move |cc| {
            StudioApp::new(cc, Dataset::open(&path, Some("glucose")).unwrap()).unwrap()
        })
    };
    settle(&mut h);
    std::fs::write(path.join("fields/lactate/0/zarr.json"), "{").unwrap();
    let level = path.join("fields/lactate/0/zarr.json");
    h.state_mut().show_variables(&["lactate"]);
    settle(&mut h);
    until(&mut h, 20, "the failure", StudioApp::settled);
    settle(&mut h);
    assert!(says(&h, "lactate could not be opened"), "{:?}", words(&h));
    snapshot(&mut h, &mut results, "studio_unopened");
    h.state_mut().set_light();
    settle(&mut h);
    // the view stays dark, and what lies on it is made for that
    let retry = h
        .get_by_role_and_label(Role::Button, "Read lactate again")
        .rect();
    let picture = h.render().expect("the picture");
    let fill = picture.get_pixel(retry.min.x as u32 + 5, retry.center().y as u32);
    assert!(fill[0] < 100, "a light button on the dark view: {fill:?}");
    snapshot(&mut h, &mut results, "studio_unopened_light");
    // mended: its Retry opens it
    std::fs::write(&group, whole).unwrap();
    builder().write(&path);
    assert!(level.exists());
    h.get_by_role_and_label(Role::Button, "Read lactate again")
        .click();
    settle(&mut h);
    until(&mut h, 20, "the image", StudioApp::settled);
    settle(&mut h);
    assert!(!says(&h, "lactate could not be opened"), "{:?}", words(&h));
    assert!(h.state_mut().capture_panel(0).is_some());
    compare(results);
}

#[test]
fn a_voxel_store_opens_at_the_time_its_first_variable_shows_the_most() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("run.zarr");
    // the largest value at the third of four times
    let most = |t: u32| [0.0, 2.0, 9.0, 4.0][t as usize];
    Result5Builder::new([16, 16, 8], 5.0, &[0.0, 60.0, 120.0, 180.0])
        .field("glucose", "mM", move |t, _, _, x| most(t) * x as f32 / 15.0)
        .field("lactate", "mM", |t, _, _, x| (9 - t) as f32 * x as f32)
        .write(&path);
    let mut h = launched(Some(&path.display().to_string()));
    settle(&mut h);
    assert_eq!(h.state().time(), 2);
    let store = in_a_link(&path);
    // what is shown by default is not in the link; a time chosen is, also the first
    assert_eq!(h.state().address(), format!("store={store}"));
    h.state_mut().set_time(0);
    settle(&mut h);
    assert_eq!(h.state().address(), format!("store={store}&time=0"));
    // a time named in the link is kept, 0 too
    let mut h = launched(Some(&format!("?store={store}&time=0")));
    settle(&mut h);
    assert_eq!(h.state().time(), 0);
}

/// A result/4 store: a mesh whose largest values are at its last time.
fn mesh(path: &Path) {
    Result4Builder::cubes([4, 4, 2], 10.0, &[0.0, 1.0, 2.0])
        .field("oxygen", |t, p| f64::from(t + 1) * p[0])
        .field("glucose", |_, p| p[1])
        .write(path);
}

#[test]
fn a_mesh_store_opens_at_its_first_time_on_its_first_variable() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("fem/result.zarr");
    mesh(&path);
    let mut h = launched(Some(&path.display().to_string()));
    settle(&mut h);
    assert_eq!(h.state().time(), 0);
    assert_eq!(h.state().document().panels.len(), 1);
    assert_eq!(h.state().document().panels[0].variable, "oxygen");
}

#[test]
fn the_token_field_keeps_its_place() {
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], Some("s3cret"));
    let mut h = launched(Some(fake.base().as_str()));
    settle(&mut h);
    let field =
        |h: &Harness<'static, StudioApp>| h.get_by_role_and_label(Role::TextInput, "Token").rect();
    let before = field(&h);
    type_into(&mut h, "Token", "nope");
    h.key_press(egui::Key::Enter);
    // while the server is asked, and once it refused: the same field in the same place, what
    // was typed in it, the cursor in it
    for _ in 0..40 {
        h.step();
        assert_eq!(field(&h), before, "the field moved");
        std::thread::sleep(Duration::from_millis(5));
    }
    settle(&mut h);
    assert!(says(&h, voxstrata_studio::token::REFUSED));
    assert_eq!(field(&h), before);
    assert!(
        h.get_by_role_and_label(Role::TextInput, "Token")
            .is_focused()
    );
    // typed over without a click
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.event(egui::Event::Text("s3cret".to_owned()));
    h.step();
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert!(!h.state().server_view().unwrap().asks_token());
    assert_eq!(h.state().server_view().unwrap().stores().len(), 1);
}

#[test]
fn a_server_is_connected_once_its_lists_are_there() {
    const NONE: &str = "No stores below the served directory yet.";
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], None);
    let listed = |h: &Harness<'static, StudioApp>| -> Vec<String> {
        let view = h.state().server_view().unwrap();
        view.stores().iter().map(|s| s.path.clone()).collect()
    };
    // the server says what it is, and is slow to list what it has
    for part in ["/api/stores", "/api/runs", "/api/events"] {
        fake.hold(Some(part));
        let mut h = launched(Some(fake.base().as_str()));
        until(&mut h, 20, "what the server is", |a| {
            a.server_view().is_some_and(|v| v.connected())
        });
        for _ in 0..20 {
            common::step(&mut h);
            assert!(!h.state().settled(), "{part} is waited for");
            assert!(!says(&h, NONE), "{part}: not known yet");
            std::thread::sleep(Duration::from_millis(5));
        }
        fake.hold(None);
        settle(&mut h);
        assert_eq!(listed(&h), ["runs/a"], "{part}");
    }
    // connected again after a drop, it shows what the server has now
    let mut h = launched(Some(fake.base().as_str()));
    settle(&mut h);
    fake.set_stores(vec![testing::store("runs/b", 3, 3)]);
    fake.drop_streams();
    let state = |a: &StudioApp| a.server_view().unwrap().connection().clone();
    until(&mut h, 20, "the drop", |a| {
        matches!(state(a), voxstrata_studio::server_view::Connection::Lost(_))
    });
    until(&mut h, 20, "the connection again", |a| {
        state(a) == voxstrata_studio::server_view::Connection::Open
    });
    assert_eq!(listed(&h), ["runs/b"]);
}

#[test]
fn a_token_prompt_cancelled_leaves_a_neutral_note() {
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], Some("s3cret"));
    let mut h = launched(Some(fake.base().as_str()));
    settle(&mut h);
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(!h.state().server_view().unwrap().asks_token());
    let label = h.state().server_view().unwrap().label().to_owned();
    assert!(says(
        &h,
        &format!("The server at {label} asks for its token.")
    ));
    // no error: nothing went wrong
    assert_eq!(h.state().messages_shown(), 0);
    assert!(!says(&h, voxstrata_studio::token::REFUSED));
    h.get_by_role_and_label(Role::Button, "Give the token")
        .click();
    settle(&mut h);
    h.get_by_role_and_label(Role::TextInput, "Token");
}

#[test]
fn a_token_prompt_cancelled_while_the_server_is_asked_stays_closed() {
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], Some("s3cret"));
    for typed in ["nope", "s3cret"] {
        let mut h = launched(Some(fake.base().as_str()));
        settle(&mut h);
        type_into(&mut h, "Token", typed);
        fake.hold(Some(""));
        h.key_press(egui::Key::Enter);
        until_said(&mut h, "Asking the server");
        h.key_press(egui::Key::Escape);
        h.step();
        h.step();
        assert!(!h.state().server_view().unwrap().asks_token());
        // the answer comes after: nothing opens by itself, and nobody is signed in
        fake.hold(None);
        for _ in 0..60 {
            h.step();
            std::thread::sleep(Duration::from_millis(10));
        }
        settle(&mut h);
        let view = h.state().server_view().unwrap();
        assert!(!view.asks_token(), "{typed}: the prompt opened again");
        assert!(!view.connected(), "{typed}: given up");
        assert!(says(&h, "asks for its token."), "{:?}", words(&h));
        h.get_by_role_and_label(Role::Button, "Give the token");
    }
}

#[test]
fn the_new_run_dialog_by_keyboard_and_its_refusals() {
    let fake = FakeServe::start(Vec::new(), Some("s3cret"));
    let base = format!("{}#token=s3cret", fake.base());
    let mut h = launched(Some(&base));
    settle(&mut h);
    let open = |h: &mut Harness<'static, StudioApp>| {
        h.get_by_role_and_label(Role::Button, "New run").click();
        settle(h);
    };
    let shown = |h: &Harness<'static, StudioApp>| {
        h.query_by_role_and_label(Role::TextInput, "Study")
            .is_some()
    };
    open(&mut h);
    assert!(shown(&h));
    // its fields end where its buttons do, on a phone too
    for width in [1280.0, 320.0] {
        h.set_size(egui::vec2(width, 640.0));
        settle(&mut h);
        let right = |h: &Harness<'static, StudioApp>, role: Role, label: &str| {
            h.get_by_role_and_label(role, label).rect().max.x
        };
        let start = right(&h, Role::Button, "Start");
        assert!(
            start <= width - 8.0,
            "within the window: {start} of {width}"
        );
        for (role, label) in [(Role::TextInput, "Study"), (Role::ComboBox, "Engine")] {
            let field = right(&h, role, label);
            assert!((field - start).abs() <= 1.0, "{label}: {field} of {start}");
        }
    }
    h.set_size(egui::vec2(1280.0, 800.0));
    settle(&mut h);
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(!shown(&h), "Escape closes it");
    open(&mut h);
    type_into(&mut h, "Study", "study.json");
    type_into(&mut h, "Output", "out");
    for (status, why) in [
        (400, "the output out lies outside the served directory"),
        (409, "1 run is running, and this server runs 1 at once"),
        (
            403,
            "the origin http://h is not one this server takes runs from",
        ),
    ] {
        fake.refuse_runs(Some((status, why)));
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        assert!(says(&h, why), "{status}: {:?}", words(&h));
        assert!(shown(&h), "{status}: the form stays");
        assert_eq!(h.state().messages_shown(), 0, "{status}: under the form");
        h.get_by_role_and_label(Role::TextInput, "Output").focus();
        h.step();
    }
    // the server's token changed: said, asked for, and the run then starts
    fake.refuse_runs(None);
    fake.set_token(Some("other"));
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert!(
        says(&h, "The server did not take the token."),
        "{:?}",
        words(&h)
    );
    type_into(&mut h, "Token", "other");
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert!(!says(&h, "The server did not take the token."));
    h.get_by_role_and_label(Role::TextInput, "Output").focus();
    h.step();
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    assert!(!shown(&h), "it started: {:?}", words(&h));
    let runs = h.state().server_view().unwrap().runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].state, RunState::Running);
}

#[test]
fn a_lost_server_counts_down_to_its_next_try() {
    let (fake, _) = fake_on(0, vec![testing::store("runs/a", 3, 3)]);
    let mut h = launched(Some(fake.base().as_str()));
    settle(&mut h);
    fake.set_down(true);
    let said = |h: &Harness<'static, StudioApp>| {
        words(h)
            .into_iter()
            .find(|w| w.starts_with("Connecting again in "))
    };
    let start = Instant::now();
    let mut seen = std::collections::BTreeSet::new();
    while seen.len() < 3 {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "seen {seen:?}: {:?}",
            words(&h)
        );
        seen.extend(said(&h));
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    // its stores stay listed; back, it is connected
    assert!(says(&h, "runs/a"));
    fake.set_down(false);
    until(&mut h, 40, "the server again", |a| {
        a.server_view().unwrap().connection() == &voxstrata_studio::server_view::Connection::Open
    });
}

#[test]
fn the_command_palette_works_in_server_mode() {
    let root = tempfile::tempdir().unwrap();
    builder().write(&root.path().join("runs/a/result.zarr"));
    let fake = FakeServe::start(vec![testing::store("runs/a", 3, 3)], None).with_files(root.path());
    let mut h = launched(Some(fake.base().as_str()));
    settle(&mut h);
    let run = |h: &mut Harness<'static, StudioApp>, text: &str| {
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
        settle(h);
        h.query_all_by_role(Role::TextInput)
            .next()
            .expect("the palette's field")
            .type_text(text);
        settle(h);
        h.key_press(egui::Key::Enter);
        settle(h);
    };
    run(&mut h, "Theme Graphite light");
    assert_eq!(
        h.state().theme(),
        voxstrata_ui::ThemeKind::GraphiteLight,
        "{:?}",
        words(&h)
    );
    // (the theme's style blinks the cursor again, which the harness had stopped)
    h.ctx
        .all_styles_mut(|s| s.visuals.text_cursor.blink = false);
    run(&mut h, "New run");
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Study")
            .is_some(),
        "{:?}",
        words(&h)
    );
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    run(&mut h, "Open runs/a");
    until(&mut h, 30, "the store open", |a| a.store_name().is_some());
}

#[test]
fn an_export_goes_to_the_folder_chosen() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("run.zarr");
    builder().write(&store);
    let to: PathBuf = root.path().join("figures");
    std::fs::create_dir(&to).unwrap();
    let answers = std::cell::RefCell::new(vec![Some(to.clone()), Some(to.clone()), None]);
    let mut h = harness([1280.0, 800.0], move |cc| {
        StudioApp::launch(cc, Some(&store.display().to_string()), None)
            .expect("the window opens")
            .with_folder_picker(Box::new(move |_| {
                Box::pin(std::future::ready(answers.borrow_mut().pop().flatten()))
            }))
    });
    settle(&mut h);
    let export = |h: &mut Harness<'static, StudioApp>| {
        h.get_by_role_and_label(Role::Button, "Search commands")
            .click();
        settle(h);
        h.get_by_role(Role::TextInput).type_text("Export picture");
        settle(h);
        h.key_press(egui::Key::Enter);
        for _ in 0..3 {
            h.step();
        }
    };
    // no folder chosen: nothing is exported, nothing is said
    export(&mut h);
    assert_eq!(h.state().messages_shown(), 0, "{:?}", words(&h));
    export(&mut h);
    let first = to.join("run-t0.png");
    until_said(&mut h, &format!("Saved {}.", first.display()));
    let picture = std::fs::read(&first).unwrap();
    // another picture of the same time: the first stays as it is
    settle(&mut h);
    h.state_mut().document_mut().panels[0].settings.colormap = voxstrata_doc::Colormap::Magma;
    export(&mut h);
    let next = to.join("run-t0-1.png");
    until_said(
        &mut h,
        &format!("Saved {}: run-t0.png was there already.", next.display()),
    );
    assert_eq!(std::fs::read(&first).unwrap(), picture);
    assert_ne!(std::fs::read(&next).unwrap(), picture);
}

#[test]
fn two_exports_started_at_once_are_two_files() {
    let root = tempfile::tempdir().unwrap();
    // (a mesh store: its export is made and drawn on the export's own thread)
    let store = root.path().join("run.zarr");
    mesh(&store);
    let to: PathBuf = root.path().join("figures");
    std::fs::create_dir(&to).unwrap();
    let mut h = harness([1280.0, 800.0], move |cc| {
        StudioApp::launch(cc, Some(&store.display().to_string()), None).expect("the window opens")
    });
    settle(&mut h);
    // the second is asked for before the first is drawn: each has a name of its own
    h.state_mut().export_to(false, to.clone());
    h.state_mut().export_to(false, to.clone());
    assert!(!h.state().settled(), "the exports are waited for");
    let (first, next) = (to.join("run-t0.png"), to.join("run-t0-1.png"));
    let start = Instant::now();
    let both = |h: &Harness<'static, StudioApp>| {
        says(h, &format!("Saved {}.", first.display()))
            && says(
                h,
                &format!("Saved {}: run-t0.png was there already.", next.display()),
            )
    };
    while !both(&h) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "both exports should be said, each with its own file: {:?}",
            words(&h)
        );
        // (while an export runs the clock stands nearly still: the first message stays)
        common::step(&mut h);
        std::thread::sleep(Duration::from_millis(10));
    }
    for file in [&first, &next] {
        let picture = image::open(file).expect("the picture written");
        assert!(picture.width() > 400, "{}", file.display());
    }
}

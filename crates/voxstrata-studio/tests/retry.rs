//! Reading again what failed: a mesh panel whose values could not be read (here by a mesh
//! worker of the test's which fails them until it is told otherwise) is read again, and drawn,
//! when the user asks the window to read what failed again; not before (its pieces are asked
//! for a few times only).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_doc::present::MeshWant;
use voxstrata_io::result4::Result4Store;
use voxstrata_io::testing::Result4Builder;
use voxstrata_io::zarr3::FsStore;
use voxstrata_studio::bridge::{decode, encode};
use voxstrata_studio::mesh_worker::{Answered, FromMesh, MeshServer, RemoteMesh, ToMesh};
use voxstrata_studio::{Dataset, StudioApp};

/// A message to the worker and where its answer goes.
type Call = (Vec<u8>, Sender<Result<Vec<u8>, String>>);

/// The worker's inbox.
static WORKER: OnceLock<Mutex<Sender<Call>>> = OnceLock::new();

/// Whether the worker fails the oxygen's values.
static FAILING: AtomicBool = AtomicBool::new(true);

/// The window's link to the worker.
fn ask(request: Vec<u8>) -> Answered {
    let (reply, answer) = channel();
    if let Some(worker) = WORKER.get() {
        let _ = worker.lock().unwrap().send((request, reply));
    }
    Box::pin(async move { answer.recv().map_err(|_| "no mesh worker".to_owned())? })
}

/// A worker holding the store at `path` which fails the oxygen's values, as a stopped worker
/// does, while [`FAILING`].
fn start_worker(path: PathBuf) {
    let (inbox, calls) = channel::<Call>();
    assert!(WORKER.set(Mutex::new(inbox)).is_ok(), "one worker");
    std::thread::spawn(move || {
        let mut server: Option<MeshServer> = None;
        for (bytes, reply) in calls {
            let answer = match decode::<ToMesh>(&bytes).unwrap() {
                ToMesh::Open { .. } => {
                    let store = Arc::new(
                        pollster::block_on(Result4Store::open(Arc::new(FsStore::new(&path))))
                            .unwrap(),
                    );
                    let held = pollster::block_on(MeshServer::new(store, None));
                    let state = held.state();
                    server = Some(held);
                    FromMesh::Opened(Ok(state))
                }
                ToMesh::Make(MeshWant::Values { var, .. } | MeshWant::OnGeometry { var, .. })
                    if var.contains("oxygen") && FAILING.load(Ordering::SeqCst) =>
                {
                    let _ = reply.send(Err("the mesh worker stopped".to_owned()));
                    continue;
                }
                request => pollster::block_on(server.as_ref().unwrap().answer(request)),
            };
            let _ = reply.send(Ok(encode(&answer)));
        }
    });
}

fn store(dir: &Path) -> PathBuf {
    let path = dir.join("cubes.zarr");
    Result4Builder::cubes([8, 6, 4], 10.0, &[0.0, 60.0])
        .field("glucose", |t, p| 1.0 + 0.01 * p[0] + f64::from(t))
        .field("oxygen", |t, p| 2.0 + 0.01 * p[1] + f64::from(t))
        .write(&path);
    path
}

/// Step `h` until `done`, a minute at most.
fn until(
    h: &mut Harness<'static, StudioApp>,
    what: &str,
    done: impl Fn(&Harness<'static, StudioApp>) -> bool,
) {
    let start = Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{what}: {}",
            h.state().report()
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn reading_again_what_failed_reads_a_mesh_panel_s_values_again() {
    let dir = tempfile::tempdir().unwrap();
    start_worker(store(dir.path()));
    let remote = pollster::block_on(RemoteMesh::open("cubes.zarr", None, ask)).unwrap();
    let dataset =
        Dataset::of_remote_mesh("cubes".to_owned(), Arc::new(remote), Some("glucose")).unwrap();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset).expect("the window"));
    h.state_mut().show_variables(&["glucose", "oxygen"]);
    until(&mut h, "the oxygen's panel says why", |h| {
        !h.state().notes().is_empty()
    });
    // the worker answers again, but what failed is not asked for again by itself
    for _ in 0..60 {
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    FAILING.store(false, Ordering::SeqCst);
    for _ in 0..60 {
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!h.state().notes().is_empty(), "not read again by itself");
    // asked to read what failed again: read, and drawn
    h.get_by_role_and_label(Role::Button, "Search commands")
        .click();
    until(&mut h, "the palette opens", |h| {
        h.query_by_role(Role::TextInput).is_some()
    });
    h.get_by_role(Role::TextInput).type_text("failed again");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    until(&mut h, "the oxygen's panel is drawn", |h| {
        h.state().notes().is_empty() && h.state().report()["mesh_failed"] == 0
    });
}

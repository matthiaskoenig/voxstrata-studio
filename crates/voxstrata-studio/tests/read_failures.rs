//! What the window says when a read fails, by its cause: a mesh worker which stopped answering
//! (here a thread of the test's which answers the reads of values with the page's words for a
//! message past its cap) says so once with the one thing to do, reload the page, in the probe's
//! readout and in the panels alike.

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_doc::present::MeshWant;
use voxstrata_io::result4::Result4Store;
use voxstrata_io::testing::{Result4Builder, kept_dir};
use voxstrata_io::zarr3::FsStore;
use voxstrata_studio::bridge::{decode, encode};
use voxstrata_studio::mesh_worker::{
    Answered, FromMesh, MeshServer, RemoteMesh, ToMesh, Unanswered,
};
use voxstrata_studio::{Dataset, StudioApp};

/// A message to the worker and where its answer goes.
type Call = (Vec<u8>, Sender<Result<Vec<u8>, String>>);

/// The worker's inbox.
static WORKER: OnceLock<Mutex<Sender<Call>>> = OnceLock::new();

/// The window's link to the worker.
fn ask(request: Vec<u8>) -> Answered {
    let (reply, answer) = channel();
    if let Some(worker) = WORKER.get() {
        let _ = worker.lock().unwrap().send((request, reply));
    }
    Box::pin(async move { answer.recv().map_err(|_| "no mesh worker".to_owned())? })
}

/// Why the page fails a message the worker did not answer (a cap of 20 s).
fn capped() -> String {
    Unanswered::new(2000.0).capped_why()
}

/// A worker holding the store at `path` which makes the mesh's geometry and the glucose's values
/// but answers the oxygen's, and every read at points, as the page does a message past its cap.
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
                ToMesh::Points(_) => {
                    let _ = reply.send(Err(capped()));
                    continue;
                }
                ToMesh::Make(MeshWant::Values { var, .. } | MeshWant::OnGeometry { var, .. })
                    if var.contains("oxygen") =>
                {
                    let _ = reply.send(Err(capped()));
                    continue;
                }
                request => pollster::block_on(server.as_ref().unwrap().answer(request)),
            };
            let _ = reply.send(Ok(encode(&answer)));
        }
    });
}

/// The window's link to the worker (one for the tests, started once), holding the store.
fn remote() -> Arc<RemoteMesh> {
    static STARTED: std::sync::Once = std::sync::Once::new();
    // the worker holds the store until the process ends: no test can remove it
    STARTED.call_once(|| start_worker(store(&kept_dir("read-failures"))));
    Arc::new(pollster::block_on(RemoteMesh::open("cubes.zarr", None, ask)).unwrap())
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
        common::step(h);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_worker_which_stopped_answering_says_to_reload_the_page_once() {
    let dataset = Dataset::of_remote_mesh("cubes".to_owned(), remote(), Some("glucose")).unwrap();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset).expect("the window"));
    h.state_mut().show_variables(&["glucose", "oxygen"]);
    // stepped until the oxygen's panel says why it has no values (it draws its shape bare)
    until(&mut h, "the panel says why", |h| {
        !h.state().notes().is_empty()
    });
    // the oxygen's panel: its values could not be read, and the one thing to do
    assert_eq!(
        h.state().notes(),
        [format!(
            "The values of oxygen could not be read: {}.",
            capped()
        )]
    );
    // the probe over the glucose's panel: the same cause, said once, with the same one thing
    // to do
    let said = format!("The values here could not be read: {}.", capped());
    let rect = h.state().panel_chrome(0).expect("the panel").panel;
    h.hover_at(rect.center());
    until(&mut h, "the probe's read fails", |h| {
        h.state().report()["probe"]["unread"]
            .as_array()
            .is_some_and(|u| !u.is_empty())
    });
    h.run_steps(2);
    let probe = h.state().report()["probe"].clone();
    let unread = probe["unread"].as_array().unwrap();
    assert_eq!(unread.len(), 2, "{probe}");
    for row in unread {
        assert_eq!(row[1], said.as_str(), "{probe}");
    }
    assert_eq!(said.matches("reload the page").count(), 1, "{said}");
    assert!(!said.contains("Move the pointer"), "{said}");
    // said once below the rows
    assert_eq!(
        h.query_all_by_label(&said).count(),
        1,
        "the readout says why once"
    );
}

#[test]
fn a_panel_whose_values_fail_draws_its_shape_bare_and_settles() {
    let dataset = Dataset::of_remote_mesh("cubes".to_owned(), remote(), Some("oxygen")).unwrap();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset).expect("the window"));
    // it rests: no redrawing every frame
    until(&mut h, "the window settles", |h| {
        h.state().settled() && !h.ctx.has_requested_repaint()
    });
    assert_eq!(
        h.state().notes(),
        [format!(
            "The values of oxygen could not be read: {}.",
            capped()
        )]
    );
    // the cut through the mesh drawn bare, beside the note
    let picture = h.state_mut().capture_panel(0).expect("the panel");
    let corner = *picture.get_pixel(0, 0);
    let drawn = picture.pixels().filter(|p| **p != corner).count();
    assert!(
        drawn > picture.pixels().len() / 10,
        "the shape is drawn: {drawn} of {} pixels",
        picture.pixels().len()
    );
}

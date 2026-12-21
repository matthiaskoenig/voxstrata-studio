//! What crosses between the page and its mesh worker as the time steps: the page names the
//! pieces it wants and gets back what it draws, never a geometry it holds or values the
//! worker read (here the worker is a thread of the test's, its link counted).

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use common::settle;
use egui_kittest::Harness;
use voxstrata_doc::present::MeshMade;
use voxstrata_io::result4::Result4Store;
use voxstrata_io::testing::Result4Builder;
use voxstrata_io::zarr3::FsStore;
use voxstrata_studio::bridge::{decode, encode};
use voxstrata_studio::mesh_worker::{Answered, FromMesh, MeshServer, RemoteMesh, ToMesh};
use voxstrata_studio::{Dataset, StudioApp};

/// Cubes along each side of the store.
const N: u32 = 16;

/// A store of N^3 cubes of 10 um: a field `ramp` along x, at three times.
fn store(dir: &Path) -> PathBuf {
    let path = dir.join("cubes.zarr");
    Result4Builder::cubes([N, N, N], 10.0, &[0.0, 60.0, 120.0])
        .field("ramp", |t, p| p[0] / 160.0 + f64::from(t))
        .write(&path);
    path
}

/// A message to the worker and where its answer goes.
type Call = (Vec<u8>, Sender<Result<Vec<u8>, String>>);

/// The worker's inbox.
static WORKER: OnceLock<Mutex<Sender<Call>>> = OnceLock::new();

/// What crossed the link: per message, the bytes the page encoded, the bytes it got back and
/// what the answer held.
static CROSSED: Mutex<Vec<Crossed>> = Mutex::new(Vec::new());

#[derive(Clone, Debug)]
struct Crossed {
    sent: usize,
    received: usize,
    /// The values an answer held, the positions of a geometry it held.
    values: usize,
    positions: usize,
}

/// The page's link to the worker, counted.
fn ask(request: Vec<u8>) -> Answered {
    let (reply, answer) = channel();
    let sent = request.len();
    if let Some(worker) = WORKER.get() {
        let _ = worker.lock().unwrap().send((request, reply));
    }
    Box::pin(async move {
        let answer = answer.recv().map_err(|_| "no mesh worker".to_owned())??;
        let (mut values, mut positions) = (0, 0);
        if let Ok(FromMesh::Made { made: Ok(made), .. }) = decode::<FromMesh>(&answer) {
            match made {
                MeshMade::Values { values: v, .. } => values = v.len(),
                MeshMade::Geometry(shape) => positions = shape.geometry.positions.len(),
                MeshMade::Iso(_) | MeshMade::Lines(_) | MeshMade::Arrows(_) => {}
            }
        }
        CROSSED.lock().unwrap().push(Crossed {
            sent,
            received: answer.len(),
            values,
            positions,
        });
        Ok(answer)
    })
}

/// A worker on a thread of its own holding the store at `path` once the page opens it.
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
                request => pollster::block_on(server.as_ref().unwrap().answer(request)),
            };
            let _ = reply.send(Ok(encode(&answer)));
        }
    });
}

/// Step to time `time` and return what crossed for it.
fn step_to(h: &mut Harness<'static, StudioApp>, time: usize) -> Vec<Crossed> {
    CROSSED.lock().unwrap().clear();
    h.state_mut().set_time(time);
    settle(h);
    CROSSED.lock().unwrap().clone()
}

#[test]
fn a_time_step_sends_the_worker_names_and_brings_back_the_values_drawn() {
    let dir = tempfile::tempdir().unwrap();
    start_worker(store(dir.path()));
    let remote = pollster::block_on(RemoteMesh::open("cubes.zarr", None, ask)).unwrap();
    let vertices = {
        use voxstrata_data::mesh::MeshSource;
        remote.summary().vertices
    };
    let dataset =
        Dataset::of_remote_mesh("cubes".to_owned(), Arc::new(remote), Some("ramp")).unwrap();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset).expect("the window"));
    settle(&mut h);
    // the geometries made at the opening: the cut's positions
    let geometries: Vec<Crossed> = CROSSED
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.positions > 0)
        .cloned()
        .collect();
    let cut = geometries.iter().map(|c| c.positions).max().expect("a cut");
    let geometry_bytes = geometries.iter().map(|c| c.received).max().unwrap();
    let check = |crossed: &[Crossed], drawn: usize, what: &str| {
        assert!(!crossed.is_empty(), "{what}: the step asks for its values");
        for c in crossed {
            assert_eq!(c.positions, 0, "{what}: no geometry made again: {c:?}");
            assert!(
                c.sent < 256,
                "{what}: a job names its pieces ({} bytes sent, a geometry is {geometry_bytes})",
                c.sent
            );
            assert!(
                c.received <= 4 * c.values + 128,
                "{what}: an answer holds its values and little else: {c:?}"
            );
        }
        let values: usize = crossed.iter().map(|c| c.values).sum();
        assert!(
            values <= drawn,
            "{what}: {values} values came back, {drawn} are drawn"
        );
    };
    // a slice: the values on its cut only
    let crossed = step_to(&mut h, 1);
    check(&crossed, cut, "a slice");
    // a cutaway: the values at the vertices for its surface and those on its cut face
    h.state_mut().set_all_3d();
    settle(&mut h);
    let face = CROSSED
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.positions)
        .filter(|&p| p > 0 && p != vertices as usize)
        .max()
        .unwrap_or(cut);
    let crossed = step_to(&mut h, 2);
    check(&crossed, vertices as usize + face, "a cutaway");
    // iso-surfaces: each level named, the values they are of never sent
    for panel in &mut h.state_mut().document_mut().panels {
        panel.settings.mode = voxstrata_doc::Mode3d::Iso;
    }
    settle(&mut h);
    let crossed = step_to(&mut h, 1);
    let isos = crossed.iter().filter(|c| c.values == 0).count();
    assert!(isos > 0, "iso-surfaces made for the step");
    for c in &crossed {
        assert!(c.sent < 256, "iso-surfaces: a job names its pieces: {c:?}");
    }
}

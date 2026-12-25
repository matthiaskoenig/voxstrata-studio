//! A mesh store held by a mesh worker (the browser's, here a thread of the test's): the window
//! shows it from what the worker tells of it, with no work on the mesh on its own thread, and
//! the worker makes its pieces again on a new device once its device is lost.

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};

use common::settle;
use egui_kittest::Harness;
use voxstrata_doc::present::{GeometryKey, MeshWant};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::testing::Result4Builder;
use voxstrata_io::zarr3::FsStore;
use voxstrata_render::{Axis, Gpu};
use voxstrata_studio::bridge::{decode, encode};
use voxstrata_studio::mesh_worker::{Answered, FromMesh, MeshServer, NewGpu, RemoteMesh, ToMesh};
use voxstrata_studio::{Dataset, StudioApp};

/// A store of 4^3 cubes of 10 um: a field `ramp` along x.
fn store(dir: &Path) -> PathBuf {
    let path = dir.join("cubes.zarr");
    Result4Builder::cubes([4, 4, 4], 10.0, &[0.0, 60.0])
        .field("ramp", |t, p| p[0] / 40.0 + f64::from(t))
        .write(&path);
    path
}

fn open(path: &Path) -> Arc<Result4Store> {
    Arc::new(pollster::block_on(Result4Store::open(Arc::new(FsStore::new(path)))).unwrap())
}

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

/// A worker on a thread of its own holding the store at `path` once the window opens it.
fn start_worker(path: PathBuf) {
    let (inbox, calls) = channel::<Call>();
    assert!(WORKER.set(Mutex::new(inbox)).is_ok(), "one worker");
    std::thread::spawn(move || {
        let mut server: Option<MeshServer> = None;
        for (bytes, reply) in calls {
            let answer = match decode::<ToMesh>(&bytes).unwrap() {
                ToMesh::Open { .. } => {
                    let held = pollster::block_on(MeshServer::new(open(&path), None));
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

#[test]
fn a_mesh_held_by_its_worker_is_drawn_with_no_work_on_the_window_thread() {
    let dir = tempfile::tempdir().unwrap();
    start_worker(store(dir.path()));
    let work = voxstrata_pipeline::mesh::mesh_work_here();
    let decoded = voxstrata_io::zarr3::chunks_decoded_here();
    let remote = pollster::block_on(RemoteMesh::open("cubes.zarr", None, ask)).unwrap();
    let dataset =
        Dataset::of_remote_mesh("cubes".to_owned(), Arc::new(remote), Some("ramp")).unwrap();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset).expect("the window"));
    settle(&mut h);
    // the cut at mid height, coloured by the ramp: many colours across the panel
    let picture = h.state_mut().capture_panel(0).expect("the panel");
    let corner = *picture.get_pixel(0, 0);
    let drawn = picture.pixels().filter(|p| **p != corner).count();
    assert!(
        drawn > (picture.width() * picture.height() / 8) as usize,
        "the mesh is drawn: {drawn} pixels"
    );
    let colours: std::collections::HashSet<_> = picture.pixels().map(|p| p.0).collect();
    assert!(colours.len() > 20, "the ramp's colours: {}", colours.len());
    // its volume: the bricks resampled by the worker too
    h.state_mut().set_all_3d();
    h.state_mut().document_mut().panels[0].settings.mode = voxstrata_doc::Mode3d::Volume;
    settle(&mut h);
    let volume = h.state_mut().capture_panel(0).expect("the panel");
    let corner = *volume.get_pixel(0, 0);
    let drawn = volume.pixels().filter(|p| **p != corner).count();
    assert!(drawn > 1000, "the volume is drawn: {drawn} pixels");
    assert_eq!(
        voxstrata_pipeline::mesh::mesh_work_here(),
        work,
        "no work on the mesh (nor its bricks) on the window's thread"
    );
    assert_eq!(
        voxstrata_io::zarr3::chunks_decoded_here(),
        decoded,
        "nothing decoded on the window's thread"
    );
    // what the window knows of the store is the worker's
    let mesh = h.state().remote_mesh().expect("the worker's store");
    use voxstrata_data::mesh::MeshSource;
    assert_eq!(mesh.summary().cells, 4 * 4 * 4 * 6);
    assert_eq!(mesh.times(), vec![0.0, 60.0]);
    assert_eq!(mesh.extent("fields/ramp", Some(1)), Some([1.0, 2.0]));
}

/// A device of this machine's.
fn new_gpu() -> NewGpu {
    Box::pin(async { Gpu::headless().await.ok() })
}

#[test]
fn the_worker_makes_its_pieces_again_on_a_new_device_once_its_device_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&store(dir.path()));
    let server = pollster::block_on(MeshServer::new(store.clone(), Some(new_gpu)));
    let on_cpu = pollster::block_on(MeshServer::new(store, None));
    let cut = |z: f32| {
        MeshWant::Geometry(GeometryKey::Cut {
            axis: Axis::Z,
            at: z.to_bits(),
            keeps_plane: false,
        })
    };
    let iso = |level: f32| MeshWant::Iso {
        var: "fields/ramp".to_owned(),
        time: 1,
        level: level.to_bits(),
    };
    for want in [
        MeshWant::Geometry(GeometryKey::Surface),
        cut(15.0),
        iso(1.5),
    ] {
        pollster::block_on(server.make(&want)).expect("made on the device");
    }
    assert!(matches!(
        pollster::block_on(server.answer(ToMesh::LoseDevice)),
        FromMesh::Done
    ));
    // pieces it did not make before, made on a new device as on the CPU
    for want in [cut(25.0), iso(1.25)] {
        let again = pollster::block_on(server.make(&want)).expect("made on a new device");
        let cpu = pollster::block_on(on_cpu.make(&want)).expect("made on the CPU");
        assert_eq!(again, cpu, "{want:?}");
    }
}

#[test]
fn an_opening_is_told_from_its_first_byte() {
    let open = ToMesh::Open {
        url: "http://127.0.0.1/s/result.zarr".to_owned(),
        token: voxstrata_studio::Credential::new("http://127.0.0.1/", "t"),
    };
    assert!(ToMesh::is_open(&encode(&open)));
    // the opening of the page's run's store too: a worker started again holds it first
    assert!(ToMesh::is_open(&encode(&ToMesh::OpenLive { run: 3 })));
    for other in [
        ToMesh::Make(MeshWant::Geometry(GeometryKey::Surface)),
        ToMesh::Refresh,
        ToMesh::LoseDevice,
    ] {
        assert!(!ToMesh::is_open(&encode(&other)), "{other:?}");
    }
}

#[test]
fn a_worker_which_does_not_answer_is_started_again_given_the_store_and_asked_again() {
    use voxstrata_studio::mesh_worker::{Restart, Unanswered};
    let open = encode(&ToMesh::Open {
        url: "http://127.0.0.1/s/result.zarr".to_owned(),
        token: None,
    });
    let piece = |z: f32| {
        encode(&ToMesh::Make(MeshWant::Geometry(GeometryKey::Cut {
            axis: Axis::Z,
            at: z.to_bits(),
            keeps_plane: false,
        })))
    };
    let mut book = Unanswered::new(1000.0);
    let opened = book.send(open.clone(), 0.0);
    assert!(book.answered(opened));
    let a = book.send(piece(1.0), 10.0);
    let b = book.send(piece(2.0), 20.0);
    assert!(!book.overdue(900.0), "in time");
    assert!(book.overdue(1011.0), "a message waited past the deadline");
    // the worker started again holds the store first, then is asked again
    assert_eq!(
        book.restart(1011.0),
        Restart {
            post: vec![(0, open.clone()), (a, piece(1.0)), (b, piece(2.0))],
            failed: vec![],
        }
    );
    assert!(
        !book.overdue(1500.0),
        "the deadline from the second sending"
    );
    assert!(book.answered(a));
    // a message not answered by a worker started again fails
    assert!(book.overdue(2100.0));
    assert_eq!(
        book.restart(2100.0),
        Restart {
            post: vec![(0, open.clone())],
            failed: vec![b],
        }
    );
    assert!(!book.waiting());
    // a worker which stops while it opens the store is sent the opening once
    let mut book = Unanswered::new(1000.0);
    let opened = book.send(open.clone(), 0.0);
    assert_eq!(
        book.restart(5.0),
        Restart {
            post: vec![(opened, open)],
            failed: vec![],
        }
    );
}

#[test]
fn a_worker_busy_but_alive_is_waited_for_and_a_silent_one_is_not() {
    use voxstrata_studio::mesh_worker::Unanswered;
    let piece = encode(&ToMesh::Refresh);
    let mut book = Unanswered::new(1000.0);
    book.send(piece, 0.0);
    // busy for five deadlines, saying all the while that it is alive
    for t in (500..5000).step_by(500) {
        book.alive(f64::from(t));
        assert!(!book.overdue(f64::from(t) + 900.0), "alive at {t}");
    }
    // then silent: taken for stopped a deadline after its last sign of life
    assert!(!book.overdue(5400.0));
    assert!(book.overdue(5600.0), "silent since 4500");
}

#[test]
fn a_worker_silent_to_the_render_worker_is_started_again() {
    use voxstrata_studio::mesh_worker::Unanswered;
    // the page waits for nothing; the render worker has waited for a brick since 0
    let mut book = Unanswered::new(1000.0);
    book.port_waiting(Some(0.0));
    assert!(book.port_waits());
    assert!(!book.overdue(900.0));
    // alive while it makes the brick
    book.alive(800.0);
    assert!(!book.overdue(1700.0), "alive at 800");
    assert!(book.overdue(1900.0), "silent since 800");
    // a worker started again: the render worker's asks failed, it asks anew
    let restart = book.restart(1900.0);
    assert!(restart.post.is_empty() && restart.failed.is_empty());
    assert!(!book.port_waits() && !book.overdue(5000.0));
    // the render worker waits for nothing again
    book.port_waiting(Some(6000.0));
    book.port_waiting(None);
    assert!(!book.port_waits() && !book.overdue(9000.0));
}

#[test]
fn a_worker_started_after_one_stopped_idle_is_given_the_store_first() {
    use voxstrata_studio::mesh_worker::{Restart, Unanswered};
    let open = encode(&ToMesh::Open {
        url: "http://127.0.0.1/s/result.zarr".to_owned(),
        token: None,
    });
    let mut book = Unanswered::new(1000.0);
    let opened = book.send(open.clone(), 0.0);
    assert!(book.answered(opened));
    // the worker stopped while nothing waited: the next message starts another, which is
    // given the store first
    assert!(!book.waiting());
    assert_eq!(
        book.restart(50.0),
        Restart {
            post: vec![(0, open)],
            failed: vec![],
        }
    );
}

#[test]
fn a_message_a_worker_alive_never_answers_is_sent_again_then_fails() {
    use voxstrata_studio::mesh_worker::{ANSWER_CAP, Capped, Unanswered};
    let piece = encode(&ToMesh::Refresh);
    let mut book = Unanswered::new(1000.0);
    let cap = ANSWER_CAP * 1000.0;
    let id = book.send(piece.clone(), 0.0);
    let mut t = 0.0;
    // busy and alive all the while: never taken for stopped
    let mut said = Vec::new();
    while t < 3.0 * cap {
        t += 500.0;
        book.alive(t);
        assert!(!book.overdue(t + 900.0), "alive at {t}");
        let capped = book.capped(t);
        if capped != Capped::default() {
            said.push((t, capped));
        }
    }
    // past the cap it is sent again, to the worker running; past it again, it fails
    assert_eq!(
        said,
        vec![
            (
                cap + 500.0,
                Capped {
                    again: vec![(id, piece.clone())],
                    failed: vec![],
                }
            ),
            (
                2.0 * cap + 1000.0,
                Capped {
                    again: vec![],
                    failed: vec![id],
                }
            ),
        ],
        "sent again past the cap, then failed"
    );
    assert!(!book.waiting());
    // a message answered in time is not capped
    let other = book.send(piece, t);
    assert_eq!(book.capped(t + cap - 1.0), Capped::default());
    assert!(book.answered(other));
    assert_eq!(book.capped(t + 5.0 * cap), Capped::default());
}

#[test]
fn a_message_capped_says_what_happened_and_what_to_do() {
    use voxstrata_studio::mesh_worker::Unanswered;
    assert_eq!(
        Unanswered::new(2000.0).capped_why(),
        "the mesh worker is running but did not answer in 20 s, asked twice; reload the page \
         to start it again"
    );
    assert_eq!(
        Unanswered::default().capped_why(),
        "the mesh worker is running but did not answer in 10 min, asked twice; reload the page \
         to start it again"
    );
}

#[test]
fn a_cap_set_for_a_test_fails_a_message_past_it() {
    use voxstrata_studio::mesh_worker::{ANSWER_CAP, Capped, Unanswered};
    let piece = encode(&ToMesh::Refresh);
    // the deadline past the worker's pulse, and a cap of 3 s rather than ANSWER_CAP deadlines
    let mut book = Unanswered::new(2000.0);
    assert_eq!(book.cap_ms(), ANSWER_CAP * 2000.0);
    book.set_cap(Some(3000.0));
    assert_eq!(book.cap_ms(), 3000.0);
    let id = book.send(piece.clone(), 0.0);
    book.alive(2900.0);
    assert_eq!(book.capped(2900.0), Capped::default());
    assert_eq!(
        book.capped(3100.0),
        Capped {
            again: vec![(id, piece)],
            failed: vec![],
        }
    );
    assert_eq!(
        book.capped(6200.0),
        Capped {
            again: vec![],
            failed: vec![id],
        }
    );
    assert!(
        book.capped_why()
            .contains("did not answer in 3 s, asked twice")
    );
    // and back to ANSWER_CAP deadlines
    book.set_cap(None);
    assert_eq!(book.cap_ms(), ANSWER_CAP * 2000.0);
}

#[test]
fn a_message_whose_workers_stopped_says_so_in_plain_words_and_how_often_it_was_asked() {
    use voxstrata_studio::mesh_worker::{NOT_STARTED, SENDS, Stopped, Unanswered};
    let piece = encode(&ToMesh::Refresh);
    // sent to a worker which stopped, then to the next, which stopped too: failed, asked twice
    let mut book = Unanswered::new(2000.0);
    let id = book.send(piece, 0.0);
    assert!(book.restart(10.0).failed.is_empty());
    assert_eq!(book.restart(20.0).failed, vec![id]);
    assert_eq!(SENDS, 2, "the words say twice");
    assert_eq!(
        Stopped::Ended.failed_why(),
        "the mesh worker stopped while it worked on this, asked twice; reload the page to \
         start it again"
    );
    assert_eq!(
        Stopped::Silent.failed_why(),
        "the mesh worker stopped answering, asked twice; reload the page to start it again"
    );
    // one whose worker stopped and none could be started to ask it again: asked once
    assert_eq!(
        NOT_STARTED,
        "the mesh worker stopped and another could not be started to ask again; reload the \
         page to try again"
    );
}

#[test]
fn each_message_which_fails_as_a_worker_is_started_again_is_told_what_happened_to_it() {
    use voxstrata_studio::mesh_worker::{NOT_STARTED, NOT_TAKEN, Spawned, Stopped};
    // three messages failed as one worker was started in another's place: 3 was asked of two
    // workers which stopped, 5 waited for a worker which could not be started, and 7 was not
    // taken by the one started; the store's opening (0), which nothing waits for, is not told
    let spawned = Spawned {
        asked_out: vec![3, 0],
        not_started: vec![0, 5],
        not_taken: vec![7],
    };
    for how in [Stopped::Ended, Stopped::Silent] {
        assert_eq!(
            spawned.failed(how),
            vec![
                (3, how.failed_why()),
                (5, NOT_STARTED.to_owned()),
                (7, NOT_TAKEN.to_owned()),
            ]
        );
    }
    // each says what happened to it, and only that
    assert!(Stopped::Ended.failed_why().contains("asked twice"));
    assert!(NOT_STARTED.contains("could not be started") && !NOT_STARTED.contains("twice"));
    assert_eq!(
        NOT_TAKEN,
        "the mesh worker stopped, and the one started in its place did not take this to work \
         on it again; reload the page to try again"
    );
    assert_eq!(Spawned::default().failed(Stopped::Ended), Vec::new());
}

/// The page's answer to a read of the mesh worker's, at once (a test's page).
fn read_here(
    ask: voxstrata_studio::mesh_worker::LiveAsk,
) -> voxstrata_studio::mesh_worker::LiveReading {
    Box::pin(std::future::ready(
        voxstrata_studio::mesh_worker::answer_live(&ask),
    ))
}

#[test]
fn the_store_of_a_run_in_the_page_is_read_by_the_mesh_worker_through_the_page() {
    use voxstrata_data::mesh::MeshSource;
    use voxstrata_io::zarr3::MemoryStore;
    use voxstrata_studio::mesh_worker::{
        LiveAsk, LiveRange, LiveRead, answer_live, set_live_store,
    };
    // the page's store, written as the run goes: its mesh and the first time
    let dir = tempfile::tempdir().unwrap();
    let write = |written: u32| {
        let at = dir.path().join(format!("w{written}"));
        Result4Builder::cubes([2, 2, 2], 10.0, &[0.0, 60.0])
            .field("ramp", |t, p| p[0] / 20.0 + f64::from(t))
            .written(written)
            .write(&at);
        at
    };
    let page = MemoryStore::new();
    let copy = |from: &Path| {
        for entry in walk(from) {
            let key = entry
                .strip_prefix(from)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            page.insert(&key, std::fs::read(&entry).unwrap());
        }
    };
    copy(&write(1));
    set_live_store(7, page.clone());
    let server = pollster::block_on(MeshServer::open_live(7, read_here, None)).unwrap();
    assert_eq!(server.store().written(), 1);
    // the run goes on: the worker reads what the page holds now
    copy(&write(2));
    let refreshed = pollster::block_on(server.answer(ToMesh::Refresh));
    assert!(
        matches!(refreshed, FromMesh::Refreshed(Ok((true, _)))),
        "{refreshed:?}"
    );
    assert_eq!(server.store().written(), 2);
    // what the page answers: bytes, a range, when a key was set, none, a run gone
    let ask = |run: u32, key: &str, range: LiveRange| LiveAsk {
        run,
        key: key.to_owned(),
        range,
    };
    let root = page.bytes("zarr.json").unwrap();
    assert_eq!(
        answer_live(&ask(7, "zarr.json", LiveRange::At { start: 1, len: 4 })),
        LiveRead::Bytes(root[1..5].to_vec())
    );
    assert!(matches!(
        answer_live(&ask(7, "zarr.json", LiveRange::Modified)),
        LiveRead::At(_)
    ));
    assert_eq!(
        answer_live(&ask(7, "nothing/zarr.json", LiveRange::All)),
        LiveRead::Missing
    );
    assert_eq!(
        answer_live(&ask(6, "zarr.json", LiveRange::All)),
        LiveRead::Failed("the run's store is gone: run it again".to_owned())
    );
}

/// The files under `dir`.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn a_store_closed_while_no_mesh_worker_runs_starts_none() {
    // a worker started for it would hold nothing to close: answered at once
    assert!(ToMesh::is_idle_close(&encode(&ToMesh::CloseLive {
        run: 3
    })));
    for other in [
        ToMesh::OpenLive { run: 3 },
        ToMesh::Refresh,
        ToMesh::Make(MeshWant::Geometry(GeometryKey::Surface)),
    ] {
        assert!(!ToMesh::is_idle_close(&encode(&other)), "{other:?}");
    }
}

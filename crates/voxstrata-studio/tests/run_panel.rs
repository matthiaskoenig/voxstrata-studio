//! The run panel of a page that runs in the browser (`?scene=`), over a fake run: the messages a
//! run's worker posts are given by the test, the chunks those of a small result/4 store written
//! as a run writes it, an output time after the other.

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use voxstrata_io::testing::{Result4Builder, TotalSpec};
use voxstrata_studio::run_panel::{
    Isolation, KEEP_BYTES, Lobule, Meshed, Mode, Phase, Progress, RunMessage, RunPanel, RunRequest,
    Runner, Scene, worker_why,
};
use voxstrata_studio::{PageLink, StudioApp};

/// The output times of the fake run, s.
const TIMES: [f64; 4] = [0.0, 60.0, 120.0, 180.0];

/// What the fake run was asked, and what it posts next.
#[derive(Default)]
struct Script {
    started: Vec<RunRequest>,
    stops: u32,
    posted: VecDeque<RunMessage>,
}

/// A run whose worker's messages the test gives.
struct FakeRun(Arc<Mutex<Script>>);

impl Runner for FakeRun {
    fn start(&mut self, request: &RunRequest) {
        self.0.lock().unwrap().started.push(request.clone());
    }

    fn stop(&mut self) {
        let mut script = self.0.lock().unwrap();
        script.stops += 1;
        // a worker ended posts nothing more
        script.posted.clear();
    }

    fn take(&mut self) -> Vec<RunMessage> {
        self.0.lock().unwrap().posted.drain(..).collect()
    }
}

/// The files of a result/4 store as a run writes them: each a key and its bytes.
type Files = BTreeMap<String, Vec<u8>>;

fn files(dir: &Path) -> Files {
    let mut out = Files::new();
    let mut todo = vec![dir.to_owned()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let key = path.strip_prefix(dir).unwrap().to_string_lossy();
                out.insert(key.replace('\\', "/"), std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

/// The chunks a run with `states` states in the cells posts: the mesh (nothing written), then after each output time what it
/// wrote of it (its rows, the extents, the root with `written` raised).
fn chunks_of_the_run(states: usize) -> Vec<Vec<(String, Vec<u8>)>> {
    let dir = tempfile::tempdir().unwrap();
    let mut before = Files::new();
    let mut steps = Vec::new();
    for n in 0..=TIMES.len() as u32 {
        let at = dir.path().join(n.to_string());
        let mut store = Result4Builder::squares([4, 3], 10.0, &TIMES)
            .field("S", |t, p| f64::from(t) + p[0] / 40.0)
            .field("P", |t, p| f64::from(t) * p[1] / 30.0);
        for k in 0..states {
            store = store.field(&format!("cells.state{k}"), |t, _| f64::from(t));
        }
        store.totals(totals_written(n)).written(n).write(&at);
        let now = files(&at);
        let changed = now
            .iter()
            .filter(|(k, v)| before.get(*k) != Some(*v))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        steps.push(changed);
        before = now;
    }
    steps
}

/// The run's totals with `n` output times written (NaN past them), as voxstrata writes them:
/// the fields' amounts, what they received from the cells and what flows in of them through each
/// boundary tag.
fn totals_written(n: u32) -> Vec<TotalSpec> {
    let series = |name: &str, units: &str, at: fn(usize) -> f64| TotalSpec {
        name: name.to_owned(),
        long_name: None,
        units: units.to_owned(),
        values: (0..TIMES.len())
            .map(|k| if k < n as usize { at(k) } else { f64::NAN })
            .collect(),
    };
    vec![
        series("S.amount", "mM*um^2", |k| 900.0 + 5e4 * k as f64),
        // (a rate is a mean over the interval up to its output time: the first has none)
        series("S.inflow.portal_wall", "mM*um^2/s", |k| {
            if k == 0 { f64::NAN } else { 3e4 + k as f64 }
        }),
        series("S.inflow.central_wall", "mM*um^2/s", |k| {
            if k == 0 { f64::NAN } else { -2e4 - k as f64 }
        }),
        series("P.amount", "mM*um^2", |k| 130.0 * k as f64),
        series("S.from_cells", "mM*um^2", |k| -1e6 * k as f64),
        series("P.from_cells", "mM*um^2", |k| 1e5 * k as f64),
        series("P.inflow.portal_wall", "mM*um^2/s", |k| -0.2 * k as f64),
    ]
}

/// The fake run's worker, and the chunks of its steps.
struct Worker {
    script: Arc<Mutex<Script>>,
    chunks: Vec<Vec<(String, Vec<u8>)>>,
}

impl Worker {
    fn post(&self, message: RunMessage) {
        self.script.lock().unwrap().posted.push_back(message);
    }

    /// The cores the run is on: those asked for (a worker says nothing of why).
    fn mode(&self) -> Mode {
        let script = self.script.lock().unwrap();
        Mode {
            cores: script.started.last().map_or(1, |r| r.cores),
            why: None,
        }
    }

    /// The worker meshed the lobule: the store's mesh, nothing written yet.
    fn meshed(&self) {
        self.post(RunMessage::Meshing);
        self.post(RunMessage::Meshed(Meshed {
            elements: 24,
            dimension: 2,
            quality_deg: 30.0,
            seconds: 0.4,
            bytes_per_time: 2 * 20 * 8,
            times: TIMES.len() as u32,
            mode: self.mode(),
        }));
        self.post(RunMessage::Chunks(self.chunks[0].clone()));
        self.post(RunMessage::Written(0));
    }

    /// What the worker posts of output time `index`: its progress, its chunks, how far the
    /// store is written (`parts` of the three).
    fn frame(&self, index: usize, parts: usize) {
        let messages = [
            RunMessage::Progress(Progress {
                index: index as u32,
                time_s: TIMES[index],
                cells_s: 0.1 * (index + 1) as f64,
                transport_s: 0.2 * (index + 1) as f64,
                seconds: 0.5 + 0.4 * (index + 1) as f64,
                portal_inflow: Some(5950.0),
                mode: self.mode(),
            }),
            RunMessage::Chunks(self.chunks[index + 1].clone()),
            RunMessage::Written(index as u32 + 1),
        ];
        for m in messages.into_iter().take(parts) {
            self.post(m);
        }
    }
}

fn harness(link: &str, isolation: Isolation) -> (Harness<'static, StudioApp>, Worker) {
    let script = Arc::new(Mutex::new(Script::default()));
    script
        .lock()
        .unwrap()
        .posted
        .push_back(RunMessage::Settled(isolation));
    let fake = FakeRun(script.clone());
    let link = PageLink::read(link);
    let h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let panel = RunPanel::new(Box::new(fake), &link, 8);
            StudioApp::run(cc, panel)
                .expect("the window")
                .with_view(link, None)
        });
    (
        h,
        Worker {
            script,
            chunks: chunks_of_the_run(0),
        },
    )
}

fn isolated() -> Isolation {
    Isolation {
        isolated: true,
        why: None,
    }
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

fn panel<'h>(h: &'h Harness<'static, StudioApp>) -> &'h RunPanel {
    h.state().run_panel().expect("a run page")
}

fn written(h: &Harness<'static, StudioApp>) -> Option<u32> {
    h.state().times_written()
}

/// Whether a node of `h` reads `text`.
fn shows(h: &Harness<'static, StudioApp>, text: &str) -> bool {
    h.query_all_by_label(text).next().is_some()
}

#[test]
fn the_panel_runs_and_stops_a_fake_run_keeping_its_frames() {
    let (mut h, worker) = harness("scene=lobule2d", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    assert_eq!(panel(&h).mode_line(), "8 cores");
    assert!(shows(
        &h,
        "Ready: Run meshes the lobule and simulates it in this browser."
    ));
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    {
        let script = worker.script.lock().unwrap();
        assert_eq!(script.started.len(), 1);
        let asked = &script.started[0];
        assert_eq!(asked.scene, Scene::Lobule2d);
        assert_eq!(asked.minutes, 30);
        assert_eq!(asked.cores, 8);
        assert_eq!(asked.lobule.radius_um, 300.0);
        assert_eq!(asked.lobule.rings, 0);
    }
    assert_eq!(panel(&h).phase(), Phase::Loading);
    assert_eq!(panel(&h).status(), "Loading voxstrata…");

    worker.meshed();
    until(&mut h, 20, "the run's store opened", |a| {
        a.times_written() == Some(0)
    });
    assert_eq!(panel(&h).phase(), Phase::Running);
    assert_eq!(
        panel(&h).status(),
        "Meshed in 0.4 s: 24 triangles, the smallest angle 30.0°. Running…"
    );
    assert_eq!(panel(&h).progress(), Some((0, 4)));
    assert_eq!(h.state().store_name(), Some("2D lobule"));

    // the time bar fills and follows the newest frame
    worker.frame(0, 3);
    worker.frame(1, 3);
    until(&mut h, 20, "two frames", |a| a.times_written() == Some(2));
    until(&mut h, 20, "the newest frame shown", |a| a.time() == 1);
    assert_eq!(panel(&h).progress(), Some((2, 4)));
    assert_eq!(
        panel(&h).timings_line(),
        "Cells 0.2 s · Transport 0.4 s · Total 1.3 s"
    );
    // the blood which flows in through the portal veins, over the lobule's thickness in 2D
    assert_eq!(
        panel(&h).inflow_line(),
        "Portal inflow 5\u{202f}950\u{a0}µm²/s",
        "once an output time is there"
    );
    assert!(shows(&h, "Portal inflow 5\u{202f}950\u{a0}µm²/s"));
    assert_eq!(panel(&h).mode_line(), "8 cores");
    // scrubbed back, it stays where it was put
    h.state_mut().set_time(0);
    worker.frame(2, 3);
    until(&mut h, 20, "the third frame", |a| {
        a.times_written() == Some(3)
    });
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(h.state().time(), 0, "a view scrubbed back stays");

    // Stop ends the worker and keeps the computed times
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.step();
    assert_eq!(worker.script.lock().unwrap().stops, 1);
    assert_eq!(panel(&h).phase(), Phase::Stopped);
    assert_eq!(
        panel(&h).status(),
        "Stopped at 2 min: the 3 output times computed stay."
    );
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(written(&h), Some(3), "the frames of the run stay");
    assert_eq!(panel(&h).progress(), Some((3, 4)));
    assert_eq!(h.state().store_name(), Some("2D lobule"));
    // the run panel and its view are still there, and a new run may start
    assert!(
        !h.get_by_role_and_label(Role::Button, "Run")
            .accesskit_node()
            .is_disabled(),
        "Run is enabled after a stop"
    );
}

#[test]
fn a_run_stopped_between_messages_keeps_its_frames() {
    // stopped between an output time's chunks and how far the store is written: the store
    // holds that time, and the panel says so
    let (mut h, worker) = harness("scene=lobule2d", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.meshed();
    worker.frame(0, 3);
    worker.frame(1, 2);
    until(&mut h, 20, "the store open", |a| {
        a.times_written().is_some()
    });
    h.step();
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.step();
    until(&mut h, 20, "the store read again", |a| {
        a.times_written() == Some(2)
    });
    assert_eq!(panel(&h).phase(), Phase::Stopped);
    assert_eq!(panel(&h).progress(), Some((2, 4)));
    assert_eq!(
        panel(&h).status(),
        "Stopped at 1 min: the 2 output times computed stay."
    );

    // stopped between an output time's progress and its chunks: the store holds no more than
    // it had, and the panel claims no more
    let (mut h, worker) = harness("scene=lobule2d", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.meshed();
    worker.frame(0, 3);
    worker.frame(1, 1);
    until(&mut h, 20, "the first frame", |a| {
        a.times_written() == Some(1)
    });
    h.step();
    h.get_by_role_and_label(Role::Button, "Stop").click();
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(written(&h), Some(1));
    assert_eq!(panel(&h).progress(), Some((1, 4)));
    assert_eq!(
        panel(&h).status(),
        "Stopped at 0 s: the 1 output time computed stays."
    );

    // stopped while voxstrata loads: the run is cancelled, nothing opens
    let (mut h, worker) = harness("scene=lobule2d", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.step();
    assert_eq!(worker.script.lock().unwrap().stops, 1);
    assert_eq!(panel(&h).phase(), Phase::Stopped);
    assert_eq!(
        panel(&h).status(),
        "Stopped while voxstrata loaded: nothing was computed."
    );
    assert_eq!(panel(&h).progress(), None);
    assert_eq!(written(&h), None);
}

#[test]
fn an_error_of_the_engine_shows_and_a_new_run_works() {
    let (mut h, worker) = harness(
        "scene=lobule2d",
        Isolation {
            isolated: false,
            why: Some("the link turns cross-origin isolation off (coi=0)".to_owned()),
        },
    );
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    // without isolation the run is on one core, and says why
    assert_eq!(
        panel(&h).mode_line(),
        "1 core: the link turns cross-origin isolation off (coi=0)"
    );
    assert!(shows(
        &h,
        "1 core: the link turns cross-origin isolation off (coi=0)"
    ));
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    assert_eq!(worker.script.lock().unwrap().started[0].cores, 1);
    worker.post(RunMessage::Meshing);
    worker.post(RunMessage::Failed(
        "the central vein (radius 200 um) and the portal veins (radius 150 um) would touch"
            .to_owned(),
    ));
    until(&mut h, 10, "the run failed", |a| {
        a.run_panel().unwrap().phase() == Phase::Failed
    });
    let said = "The run failed: the central vein (radius 200 um) and the portal veins (radius \
                150 um) would touch. Change the lobule and run again.";
    assert_eq!(panel(&h).status(), said);
    h.step();
    assert!(shows(&h, said), "the engine's message shows in the panel");
    assert_eq!(written(&h), None, "nothing to show of a failed run");

    // a new run after the error works
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    assert_eq!(worker.script.lock().unwrap().started.len(), 2);
    worker.meshed();
    for i in 0..TIMES.len() {
        worker.frame(i, 3);
    }
    worker.post(RunMessage::Done { seconds: 2.1 });
    until(&mut h, 20, "the run done", |a| {
        a.run_panel().unwrap().phase() == Phase::Done
    });
    until(&mut h, 20, "every frame", |a| a.times_written() == Some(4));
    assert_eq!(panel(&h).status(), "Done: 30 min simulated in 2.1 s.");
    assert_eq!(panel(&h).progress(), Some((4, 4)));
    assert_eq!(h.state().time(), 3, "the newest frame shown");
    // the run on one core still says why
    assert_eq!(
        panel(&h).mode_line(),
        "1 core: the link turns cross-origin isolation off (coi=0)"
    );
}

#[test]
fn the_link_names_the_scene_and_the_workers_of_the_run() {
    let fake = || Box::new(FakeRun(Arc::new(Mutex::new(Script::default()))));
    // the scene and the pool the link names; the cores one more than its workers
    let panel = RunPanel::new(fake(), &PageLink::read("scene=slab3d&workers=3"), 8);
    assert_eq!(panel.scene(), Scene::Slab3d);
    assert_eq!(panel.mode_line(), "4 cores");
    assert_eq!(panel.workers(), Some(3));
    assert_eq!(panel.phase(), Phase::Settling);
    // more workers than the machine has threads are kept
    let panel = RunPanel::new(fake(), &PageLink::read("scene=slab3d150&workers=15"), 8);
    assert_eq!(panel.mode_line(), "16 cores");
    assert_eq!(panel.workers(), Some(15));
    // none: one core
    let panel = RunPanel::new(fake(), &PageLink::read("scene=lobule2d&workers=0"), 8);
    assert_eq!(panel.mode_line(), "1 core");
    assert_eq!(panel.workers(), Some(0));
    // none named: the machine's cores, which the link leaves out
    let panel = RunPanel::new(fake(), &PageLink::read("scene=lobule2d"), 8);
    assert_eq!(panel.mode_line(), "8 cores");
    assert_eq!(panel.workers(), None);
    // a scene Studio does not know: said, and the 2D lobule shown
    let mut panel = RunPanel::new(fake(), &PageLink::read("scene=liver"), 8);
    assert_eq!(panel.scene(), Scene::Lobule2d);
    assert_eq!(
        panel.take_notes(),
        [
            "The link's scene=liver is not lobule2d, slab3d, slab3d150 or hcc, so the 2D lobule is shown."
        ]
    );
}

#[test]
fn a_page_not_isolated_says_why_its_run_is_on_one_core() {
    let why = |found: &str| Isolation::found(false, found).why.unwrap();
    assert_eq!(
        why("off"),
        "the link turns cross-origin isolation off (coi=0)"
    );
    assert_eq!(
        why("unsupported"),
        "this browser cannot isolate the page (it has no service workers)"
    );
    assert_eq!(
        why("element"),
        "the page this view is in is not cross-origin isolated"
    );
    assert_eq!(
        why("failed"),
        "the page could not be isolated (its service worker did not start); reload to try again"
    );
    assert_eq!(Isolation::found(true, "isolated").why, None);
    // the mode line of a run on one core says it
    let script = Arc::new(Mutex::new(Script::default()));
    let mut panel = RunPanel::new(
        Box::new(FakeRun(script.clone())),
        &PageLink::read("scene=lobule2d"),
        8,
    );
    script
        .lock()
        .unwrap()
        .posted
        .push_back(RunMessage::Settled(Isolation::found(false, "unsupported")));
    panel.update();
    assert_eq!(
        panel.mode_line(),
        "1 core: this browser cannot isolate the page (it has no service workers)"
    );
}

/// Step until the views drew what they asked for (a run going on asks for frames all along).
fn drawn(h: &mut Harness<'static, StudioApp>) {
    until(h, 60, "the views drawn", |a| a.settled());
    for _ in 0..3 {
        common::step(h);
    }
    until(h, 60, "the views drawn", |a| a.settled());
}

/// A page ready to run `link` and its run started.
fn started(link: &str) -> (Harness<'static, StudioApp>, Worker) {
    let (mut h, worker) = harness(link, isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    (h, worker)
}

#[test]
fn a_run_done_or_failed_ends_its_worker() {
    // done: its worker, idle, would hold the memory of the run
    let (mut h, worker) = started("scene=lobule2d");
    worker.meshed();
    for i in 0..TIMES.len() {
        worker.frame(i, 3);
    }
    worker.post(RunMessage::Done { seconds: 1.0 });
    until(&mut h, 20, "the run done", |a| {
        a.run_panel().unwrap().phase() == Phase::Done
    });
    assert_eq!(
        worker.script.lock().unwrap().stops,
        1,
        "a run done ends its worker"
    );
    // failed: its worker and its kernel workers end too
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.post(RunMessage::Meshing);
    worker.post(RunMessage::Failed(
        "the scene could not be meshed".to_owned(),
    ));
    until(&mut h, 20, "the run failed", |a| {
        a.run_panel().unwrap().phase() == Phase::Failed
    });
    assert_eq!(
        worker.script.lock().unwrap().stops,
        2,
        "a run failed ends its worker"
    );
}

#[test]
fn a_run_which_would_keep_more_than_the_page_holds_is_refused() {
    let nbsp = '\u{a0}';
    let (mut h, worker) = harness("scene=lobule2d", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    // the run keeps 4 output times of 320 bytes: more than 1000 bytes
    h.state_mut().run_panel_mut().unwrap().keep_at_most(1000);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.meshed();
    until(&mut h, 20, "the run refused", |a| {
        a.run_panel().unwrap().phase() == Phase::Failed
    });
    assert_eq!(
        panel(&h).status(),
        format!(
            "The run would keep 1.25{nbsp}KiB of output times, more than the 1000{nbsp}B this \
             page keeps: choose fewer rings, coarser mesh sizes or a shorter duration."
        )
    );
    assert_eq!(worker.script.lock().unwrap().stops, 1, "its worker ends");
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(written(&h), None, "nothing of a run refused opens");
    // within what the page keeps, a new run works
    h.state_mut()
        .run_panel_mut()
        .unwrap()
        .keep_at_most(KEEP_BYTES);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.meshed();
    worker.frame(0, 3);
    until(&mut h, 20, "the new run's first frame", |a| {
        a.times_written() == Some(1)
    });
    assert_eq!(panel(&h).phase(), Phase::Running);

    // a slab's rings are fixed: it is told what it may change
    let (mut h, worker) = harness("scene=slab3d150", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    h.state_mut().run_panel_mut().unwrap().keep_at_most(1000);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.meshed();
    until(&mut h, 20, "the slab's run refused", |a| {
        a.run_panel().unwrap().phase() == Phase::Failed
    });
    assert!(
        panel(&h)
            .status()
            .ends_with("this page keeps: choose the 75 µm slab or a shorter duration."),
        "{}",
        panel(&h).status()
    );
}

#[test]
fn a_run_stopped_after_its_mesh_says_nothing_was_computed() {
    let (mut h, worker) = started("scene=lobule2d");
    worker.meshed();
    until(&mut h, 20, "the run's store open", |a| {
        a.times_written() == Some(0)
    });
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.step();
    assert_eq!(panel(&h).phase(), Phase::Stopped);
    assert_eq!(
        panel(&h).status(),
        "Stopped before the first output time: nothing was computed."
    );
    h.step();
    assert!(shows(
        &h,
        "Stopped before the first output time: nothing was computed."
    ));
}

#[test]
fn a_store_of_a_run_which_cannot_be_opened_is_said() {
    let (mut h, worker) = started("scene=lobule2d");
    worker.post(RunMessage::Meshing);
    worker.post(RunMessage::Chunks(vec![(
        "zarr.json".to_owned(),
        b"{ not a store".to_vec(),
    )]));
    worker.post(RunMessage::Written(0));
    // why the store cannot be opened, as the window is told it
    let store = voxstrata_io::zarr3::MemoryStore::new();
    store.insert("zarr.json", b"{ not a store".to_vec());
    let why = pollster::block_on(voxstrata_studio::Dataset::open_live(
        store,
        1,
        "2D lobule".to_owned(),
        false,
    ))
    .err()
    .expect("a store of no root");
    let said = format!(
        "The run's store could not be opened: {}. Run it again.",
        why.trim().trim_end_matches('.')
    );
    assert!(!said.contains(".."), "{said}");
    let start = Instant::now();
    while !shows(&h, &said) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the window should say: {said}"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_workers_reasons_for_one_core_say_what_to_do() {
    assert_eq!(
        worker_why("not-isolated").as_deref(),
        Some("the page is not cross-origin isolated")
    );
    assert_eq!(
        worker_why("pool-failed").as_deref(),
        Some("the kernel workers did not start; Run tries them again")
    );
    assert_eq!(worker_why(""), None);
    // the worker's reason shows in the mode line of its run
    let (mut h, worker) = started("scene=lobule2d");
    worker.post(RunMessage::Meshing);
    worker.post(RunMessage::Meshed(Meshed {
        elements: 24,
        dimension: 2,
        quality_deg: 30.0,
        seconds: 0.4,
        bytes_per_time: 320,
        times: TIMES.len() as u32,
        mode: Mode {
            cores: 1,
            why: worker_why("pool-failed"),
        },
    }));
    until(&mut h, 20, "the run meshed", |a| {
        a.run_panel().unwrap().phase() == Phase::Running
    });
    assert_eq!(
        panel(&h).mode_line(),
        "1 core: the kernel workers did not start; Run tries them again"
    );
    h.step();
    assert!(shows(
        &h,
        "1 core: the kernel workers did not start; Run tries them again"
    ));
}

#[test]
fn a_run_failing_after_its_frames_keeps_them_and_a_new_run_works() {
    let (mut h, worker) = started("scene=lobule2d");
    worker.meshed();
    worker.frame(0, 3);
    worker.frame(1, 3);
    worker.post(RunMessage::Failed(
        "the linear solve did not converge".to_owned(),
    ));
    until(&mut h, 20, "the run failed", |a| {
        a.run_panel().unwrap().phase() == Phase::Failed
    });
    assert_eq!(
        panel(&h).status(),
        "The run failed: the linear solve did not converge. Change the lobule and run again."
    );
    until(&mut h, 20, "the frames computed shown", |a| {
        a.times_written() == Some(2)
    });
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(written(&h), Some(2), "the frames computed stay");
    assert_eq!(panel(&h).progress(), Some((2, 4)));
    assert_eq!(h.state().store_name(), Some("2D lobule"));
    // a new run works, its store in place of the last
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.meshed();
    worker.frame(0, 3);
    worker.post(RunMessage::Done { seconds: 0.9 });
    until(&mut h, 20, "the new run done", |a| {
        a.run_panel().unwrap().phase() == Phase::Done
    });
    until(&mut h, 20, "the new run's store", |a| {
        a.times_written() == Some(1)
    });
    assert_eq!(panel(&h).progress(), Some((1, 4)));
}

#[test]
fn a_time_past_what_the_run_wrote_says_so_and_draws_no_value() {
    let (mut h, worker) = started("scene=lobule2d");
    worker.meshed();
    worker.frame(0, 3);
    until(&mut h, 20, "the first frame", |a| {
        a.times_written() == Some(1)
    });
    // while the run writes: the time written draws its values
    drawn(&mut h);
    let (shown, hidden) = with_and_without(&mut h);
    assert!(
        differ(&shown, &hidden) > 1000,
        "the values of the time written"
    );
    // a time not written yet: said, and nothing of it drawn (no NaN as a colour)
    h.state_mut().set_time(2);
    drawn(&mut h);
    let notes = h.state().notes();
    assert!(
        notes.iter().any(|n| n == "Not written at this time."),
        "{notes:?}"
    );
    let (shown, hidden) = with_and_without(&mut h);
    assert_eq!(differ(&shown, &hidden), 0, "nothing of a time not written");
    assert_eq!(panel(&h).phase(), Phase::Running);
    // written since, the same time draws its values
    worker.frame(1, 3);
    worker.frame(2, 3);
    until(&mut h, 20, "three frames", |a| a.times_written() == Some(3));
    h.state_mut().set_time(2);
    drawn(&mut h);
    assert!(
        !h.state()
            .notes()
            .iter()
            .any(|n| n == "Not written at this time."),
        "{:?}",
        h.state().notes()
    );
    let (shown, hidden) = with_and_without(&mut h);
    assert!(differ(&shown, &hidden) > 1000, "the values once written");
}

/// The panel's picture with its values shown and hidden (Show mesh).
fn with_and_without(h: &mut Harness<'static, StudioApp>) -> (image::RgbaImage, image::RgbaImage) {
    let shown = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_label("Show mesh").click();
    drawn(h);
    let hidden = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_label("Show mesh").click();
    drawn(h);
    (shown, hidden)
}

/// The pixels of `a` and `b` that differ.
fn differ(a: &image::RgbaImage, b: &image::RgbaImage) -> usize {
    assert_eq!(a.dimensions(), b.dimensions());
    a.pixels().zip(b.pixels()).filter(|(p, q)| p != q).count()
}

/// Where the window's totals pane is (the page's CSS pixels).
fn totals_pane(h: &Harness<'static, StudioApp>) -> serde_json::Value {
    h.state().report()["places"]["totals"].clone()
}

#[test]
fn a_runs_totals_show_amounts_and_inflow_and_keep_their_size() {
    let (mut h, worker) = started("scene=lobule2d");
    worker.meshed();
    until(&mut h, 20, "the run's store open", |a| {
        a.times_written() == Some(0)
    });
    drawn(&mut h);
    // before the first output time: the pane is there, at its size
    let before = totals_pane(&h);
    assert!(before.is_array(), "the totals pane: {before}");
    until(&mut h, 20, "the totals read", |a| {
        !a.totals_shown().is_empty()
    });
    drawn(&mut h);
    assert_eq!(
        totals_pane(&h),
        before,
        "the totals pane keeps its size as they are read"
    );
    assert!(
        shows(&h, "A S amount: –"),
        "a dash before the first output time"
    );
    worker.frame(0, 3);
    worker.frame(1, 3);
    until(&mut h, 20, "two frames", |a| a.times_written() == Some(2));
    until(&mut h, 20, "the totals read", |a| {
        !a.totals_shown().is_empty()
    });
    drawn(&mut h);
    assert_eq!(totals_pane(&h), before, "the totals pane keeps its size");
    // the fields' amounts, what they received from the cells, and what flows in of the first
    // through the portal veins
    let shown: Vec<String> = h
        .state()
        .totals_shown()
        .into_iter()
        .map(|(letter, name)| format!("{letter} {name}"))
        .collect();
    assert_eq!(
        shown,
        [
            "A S amount",
            "B P amount",
            "C S from the cells",
            "D P from the cells",
            "E S in through portal_wall"
        ]
    );
    // each curve readable up its lane, whatever the magnitude of the others: what the cells took
    // of S is thousands of times the amount of P
    let lanes = h.state().totals_drawn_lanes();
    for lane in &lanes {
        // (a rate has a single value yet, a point)
        for line in lane.lines.iter().filter(|line| line.len() > 1) {
            let up = line.iter().map(|at| at.y);
            let (top, bottom) = up.fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), y| {
                (a.min(y), b.max(y))
            });
            assert!(
                bottom - top > 0.1 * lane.height,
                "a curve {} pt high in a lane of {} pt ({}, {:?})",
                bottom - top,
                lane.height,
                lane.units,
                lane.bounds
            );
        }
    }
    assert_eq!(
        lanes.len(),
        4,
        "the amount of S with what the cells gave of P, that of P, what they took of S, the rate"
    );
    // where the pane is too low for all of them it ends on a whole lane and says how many follow
    for (size, hidden) in [
        ([1280.0, 800.0], 2),
        ([1400.0, 900.0], 0),
        ([390.0, 844.0], 3),
    ] {
        h.set_size(size.into());
        drawn(&mut h);
        let pane = h.state().totals_rect();
        let more: Vec<egui::Rect> = h
            .query_all_by_label_contains("more below")
            .map(|n| n.rect())
            .filter(|r| pane.contains_rect(*r))
            .collect();
        let end = more.first().map_or(pane.bottom(), |r| r.top());
        let lanes = h.state().totals_drawn_lanes();
        let whole = lanes
            .iter()
            .filter(|l| l.rect.bottom() <= end + 1.0)
            .count();
        assert_eq!(
            whole,
            lanes.len() - hidden,
            "at {size:?}: {lanes:?} in {pane:?}"
        );
        assert_eq!(more.len(), hidden.min(1), "at {size:?}");
        if hidden > 0 {
            let said = format!("{hidden} more below");
            assert!(h.query_all_by_label(&said).next().is_some(), "{said}");
        }
        // one time axis for all the lanes: a rate has no value at the first output time, and
        // its lane is over the same times as the others, edge to edge
        for lane in &lanes {
            assert_eq!(
                (lane.time, lane.frame.x_range()),
                (lanes[0].time, lanes[0].frame.x_range()),
                "at {size:?} the lane of {} is over the times of the first lane",
                lane.units
            );
        }
        // and it is in view, under the lanes shown, however many follow
        let axis = h.state().totals_drawn_axis().expect("the time axis");
        assert!(
            pane.contains_rect(axis) && axis.height() > 10.0 && axis.bottom() <= end + 1.0,
            "at {size:?} the time axis at {axis:?} is in view in {pane:?}, above {end}"
        );
        assert_eq!(
            axis.x_range(),
            lanes[0].frame.x_range(),
            "at {size:?} the time axis spans the lanes' frames"
        );
        // the first lane's unit over it is apart from the header's words: no second line of them
        let header = h
            .query_all_by_label_contains("Values at ")
            .map(|n| n.rect())
            .find(|r| pane.contains_rect(*r))
            .expect("the header");
        if !lanes[0].along && header.right() > lanes[0].frame.left() {
            let apart = lanes[0].rect.top() - header.bottom();
            // (but where that room is what all the lanes in view just lack)
            assert!(
                apart >= if hidden == 0 { 7.0 } else { 10.0 },
                "at {size:?} the first lane's unit is {apart} pt under the header"
            );
        }
        // the legend shows whole entries: none is cut by its end, and where some follow it
        // says how many
        let view = h.state().totals_drawn_legend().expect("the legend");
        assert!(
            pane.contains_rect(view),
            "at {size:?} the legend in {pane:?}"
        );
        let entries: Vec<egui::Rect> = h
            .state()
            .totals_shown()
            .iter()
            .map(|(letter, name)| {
                h.query_all_by_label_contains(&format!("{letter} {name}: "))
                    .find(|n| n.accesskit_node().role() == Role::ListItem)
                    .expect("the total's entry")
                    .rect()
            })
            .collect();
        let whole = entries
            .iter()
            .filter(|e| view.expand(0.5).contains_rect(**e))
            .count();
        let cut: Vec<&egui::Rect> = entries
            .iter()
            .filter(|e| e.intersects(view.shrink(0.5)) && !view.expand(0.5).contains_rect(**e))
            .collect();
        assert!(
            cut.is_empty(),
            "at {size:?} the legend at {view:?} cuts {cut:?}"
        );
        assert!(whole >= 3, "at {size:?} the legend shows {whole} entries");
        if whole < entries.len() {
            let said = format!("{} more below", entries.len() - whole);
            let under = h
                .query_all_by_label(&said)
                .map(|n| n.rect())
                .find(|r| r.top() >= view.bottom() - 0.5 && pane.contains_rect(*r));
            assert!(under.is_some(), "at {size:?} under the legend: {said}");
        }
    }
    h.set_size(egui::vec2(1280.0, 800.0));
    drawn(&mut h);
    // in mol with an SI prefix (2D: per um of the lobule's thickness)
    assert!(
        h.query_all_by_label_contains("fmol/µm").next().is_some(),
        "an amount in fmol/µm"
    );
    // taken up by the cells: less than nothing
    assert!(
        shows(&h, "C S from the cells: \u{2212}1.00\u{a0}pmol/µm"),
        "what the cells took up"
    );
}

#[test]
fn a_run_on_one_core_is_kept_in_the_link() {
    let (mut h, _worker) = harness("scene=lobule2d", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    h.state_mut().run_panel_mut().unwrap().choose_cores(1);
    h.step();
    assert_eq!(panel(&h).mode_line(), "1 core");
    let link = h.state().link();
    let query = link.split_once('?').map_or(link.as_str(), |(_, q)| q);
    assert!(query.contains("workers=0"), "one core in the link: {link}");
    // the page loaded again from its link runs on one core
    let (mut again, worker) = harness(query, isolated());
    until(&mut again, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    assert_eq!(panel(&again).mode_line(), "1 core");
    assert_eq!(panel(&again).workers(), Some(0));
    again.get_by_role_and_label(Role::Button, "Run").click();
    again.step();
    assert_eq!(worker.script.lock().unwrap().started[0].cores, 1);
}

#[test]
fn the_totals_legend_goes_under_the_lanes_where_the_pane_is_too_narrow_for_both() {
    let (mut h, worker) = started("scene=lobule2d");
    worker.meshed();
    worker.frame(0, 3);
    worker.frame(1, 3);
    until(&mut h, 20, "two frames", |a| a.times_written() == Some(2));
    until(&mut h, 20, "the totals read", |a| {
        !a.totals_shown().is_empty()
    });
    for (width, beside) in [(1280.0, true), (390.0, false)] {
        h.set_size(egui::vec2(width, 844.0));
        drawn(&mut h);
        let pane = totals_pane(&h);
        let pane: Vec<f32> = (0..4).map(|k| pane[k].as_f64().unwrap() as f32).collect();
        let entries: Vec<egui::Rect> = h
            .query_all_by(|n| {
                n.role() == Role::ListItem
                    && n.label().is_some_and(|l| {
                        [" amount: ", " from the cells: ", " in through "]
                            .iter()
                            .any(|part| l.contains(part))
                    })
            })
            .map(|n| n.rect())
            .collect();
        assert_eq!(entries.len(), 5, "at {width} pt");
        // all of them beside the lanes; under them as many as the lanes leave room for, the
        // others scrolled to
        let whole = if beside { 5 } else { 3 };
        for (k, e) in entries.iter().enumerate() {
            let what = format!("at {width} pt entry {k}, {e:?}, in the pane {pane:?}");
            assert!(e.left() >= pane[0] && e.right() <= pane[2], "{what}");
            assert!(e.top() >= pane[1], "{what}");
            assert!(k >= whole || e.bottom() <= pane[3], "{what}");
        }
        // beside the lanes, the legend is the pane's right part; under them, its whole width
        let left = entries
            .iter()
            .map(|e| e.left())
            .fold(f32::INFINITY, f32::min);
        assert_eq!(
            left > pane[0] + 200.0,
            beside,
            "at {width} pt: {entries:?} {pane:?}"
        );
        // Choose within the window: its groups in two columns, one where it is too narrow
        h.get_by_role_and_label(Role::Button, "Choose").click();
        h.step();
        h.step();
        let boxes: Vec<egui::Rect> = h
            .query_all_by(|n| n.role() == Role::CheckBox)
            .map(|n| n.rect())
            .collect();
        assert!(!boxes.is_empty(), "at {width} pt: Choose open");
        let mut columns: Vec<i32> = boxes.iter().map(|b| b.left().round() as i32).collect();
        columns.sort_unstable();
        columns.dedup();
        for b in &boxes {
            assert!(
                b.left() >= 0.0 && b.right() <= width,
                "at {width} pt: {b:?}"
            );
        }
        assert_eq!(
            columns.len(),
            if beside { 2 } else { 1 },
            "at {width} pt: {columns:?}"
        );
        h.key_press(egui::Key::Escape);
        h.step();
    }
}

#[test]
fn the_lobule_runs_inputs_are_in_the_address_and_a_reload_restores_them() {
    let query = "scene=lobule2d&lobule.radius=250&lobule.rings=2&lobule.jitter=0.15&\
                 lobule.seed=7&lobule.central=40&lobule.portal=20&lobule.wall=10&\
                 lobule.interior=40&lobule.minutes=60";
    let link = PageLink::read(query);
    assert!(link.notes.is_empty(), "{:?}", link.notes);
    let (mut h, worker) = harness(query, isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    // the address the page writes is the link's: a reload runs the same
    h.step();
    let address = h.state().link();
    assert!(address.ends_with(&format!("?{query}")), "{address}");
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    {
        let script = worker.script.lock().unwrap();
        let asked = &script.started[0];
        assert_eq!(asked.minutes, 60);
        let l = asked.lobule;
        assert_eq!(
            (l.radius_um, l.rings, l.jitter, l.seed),
            (250.0, 2, 0.15, 7)
        );
        assert_eq!(
            (l.central_um, l.portal_um, l.wall_um, l.interior_um),
            (40.0, 20.0, 10.0, 40.0)
        );
    }
    // a change in the form goes in the address
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.step();
    until(&mut h, 10, "the run stopped", |a| {
        a.run_panel().unwrap().phase() != Phase::Loading
    });
    h.get_by_role_and_label(Role::SpinButton, "Rings")
        .increment_accesskit();
    h.step();
    h.step();
    assert_eq!(
        h.get_by_role_and_label(Role::SpinButton, "Rings")
            .value()
            .as_deref(),
        Some("3"),
        "a screen reader's step is a whole ring"
    );
    let address = h.state().link();
    assert!(address.contains("lobule.rings=3"), "{address}");
    for _ in 0..2 {
        h.get_by_role_and_label(Role::SpinButton, "Rings")
            .decrement_accesskit();
        h.step();
    }
    h.step();
    assert_eq!(
        h.get_by_role_and_label(Role::SpinButton, "Rings")
            .value()
            .as_deref(),
        Some("1")
    );
    // a slab's lobule is fixed: its duration is kept, the 2D lobule's inputs left out
    let link = PageLink::read("scene=slab3d&lobule.radius=250&lobule.minutes=90");
    let notes: Vec<&str> = link.notes.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        notes,
        ["The link's lobule.radius is the 2D lobule's input (scene=lobule2d), so it is left out."]
    );
    let (mut h, worker) = harness(
        "scene=slab3d&lobule.radius=250&lobule.minutes=90",
        isolated(),
    );
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    h.step();
    let address = h.state().link();
    assert!(
        address.ends_with("?scene=slab3d&lobule.minutes=90"),
        "{address}"
    );
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    let script = worker.script.lock().unwrap();
    assert_eq!(script.started[0].minutes, 90);
    assert_eq!(script.started[0].lobule, Lobule::SLAB);
}

#[test]
fn an_elements_changed_lobule_attributes_are_the_next_runs() {
    let attributes = |pairs: &[(&str, &str)]| {
        PageLink::of_element(
            pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        )
    };
    let (mut h, worker) = harness("scene=lobule2d", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    // the element's attributes changed: the same scene, shown in place, its inputs taken
    let changed = attributes(&[
        ("scene", "lobule2d"),
        ("lobule.radius", "250"),
        ("lobule.minutes", "45"),
    ]);
    assert!(h.state_mut().show_link(changed));
    h.step();
    let asked = panel(&h).browser_run().lobule;
    assert_eq!((asked.radius_um, asked.minutes), (Some(250.0), Some(45)));
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    let script = worker.script.lock().unwrap();
    assert_eq!(script.started[0].lobule.radius_um, 250.0);
    assert_eq!(script.started[0].minutes, 45);
}

#[test]
fn the_arrow_keys_step_a_whole_input_only_while_it_may_change() {
    let (mut h, _worker) = harness("scene=lobule2d", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    let rings = |h: &Harness<'static, StudioApp>| {
        h.get_by_role_and_label(Role::SpinButton, "Rings")
            .value()
            .unwrap_or_default()
    };
    h.get_by_role_and_label(Role::SpinButton, "Rings").focus();
    // (as the window does: each frame asked for drawn)
    h.run();
    h.key_press(egui::Key::ArrowUp);
    h.step();
    h.key_press(egui::Key::ArrowUp);
    h.step();
    assert_eq!(rings(&h), "2", "two whole steps up");
    h.key_press(egui::Key::ArrowDown);
    h.step();
    assert_eq!(rings(&h), "1");
    // a run starts with the field focused: the form is held, the keys step nothing
    h.state_mut().run_panel_mut().unwrap().start();
    h.key_press(egui::Key::ArrowUp);
    h.step();
    h.step();
    assert_eq!(rings(&h), "1", "a held form takes no key");
    // nor a screen reader's step
    h.get_by_role_and_label(Role::SpinButton, "Rings")
        .increment_accesskit();
    h.step();
    h.step();
    assert_eq!(
        rings(&h),
        "1",
        "a held form takes no step of a screen reader"
    );
}

/// The element's attributes `pairs`, as its link.
fn attributes(pairs: &[(&str, &str)]) -> PageLink {
    PageLink::of_element(
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    )
}

#[test]
fn an_attribute_change_takes_only_the_inputs_it_changed_and_keeps_the_readers_edits() {
    let (mut h, _worker) = harness("scene=lobule2d&lobule.seed=7", isolated());
    until(&mut h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    // the reader's edit, not run yet
    h.get_by_role_and_label(Role::SpinButton, "Rings")
        .increment_accesskit();
    h.step();
    assert_eq!(panel(&h).browser_run().lobule.rings, Some(1));
    // another of Studio's attributes changed: the reader's edit is kept
    assert!(h.state_mut().show_link(attributes(&[
        ("scene", "lobule2d"),
        ("lobule.seed", "7"),
        ("theme", "dark"),
    ])));
    h.step();
    let asked = panel(&h).browser_run().lobule;
    assert_eq!((asked.rings, asked.seed), (Some(1), Some(7)));
    // the radius changed: taken, the reader's rings kept
    assert!(h.state_mut().show_link(attributes(&[
        ("scene", "lobule2d"),
        ("lobule.seed", "7"),
        ("lobule.radius", "250"),
        ("theme", "dark"),
    ])));
    h.step();
    let asked = panel(&h).browser_run().lobule;
    assert_eq!(
        (asked.radius_um, asked.rings, asked.seed),
        (Some(250.0), Some(1), Some(7))
    );
    // an attribute taken away: its input back at the demo's
    assert!(h.state_mut().show_link(attributes(&[
        ("scene", "lobule2d"),
        ("lobule.radius", "250"),
        ("theme", "dark"),
    ])));
    h.step();
    let asked = panel(&h).browser_run().lobule;
    assert_eq!(
        (asked.radius_um, asked.rings, asked.seed),
        (Some(250.0), Some(1), None)
    );
}

#[test]
fn an_attribute_changed_during_a_run_is_the_next_runs_input() {
    let (mut h, worker) = started("scene=lobule2d");
    // changed as the run goes: the run keeps its own
    assert!(h.state_mut().show_link(attributes(&[
        ("scene", "lobule2d"),
        ("lobule.radius", "250"),
    ])));
    h.step();
    assert_eq!(panel(&h).browser_run().lobule.radius_um, None);
    worker.meshed();
    for i in 0..TIMES.len() {
        worker.frame(i, 3);
    }
    worker.post(RunMessage::Done { seconds: 1.0 });
    until(&mut h, 20, "the run done", |a| {
        a.run_panel().unwrap().phase() == Phase::Done
    });
    // the next run's input, as the docs say
    assert_eq!(panel(&h).browser_run().lobule.radius_um, Some(250.0));
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    let script = worker.script.lock().unwrap();
    assert_eq!(script.started.len(), 2);
    assert_eq!(script.started[0].lobule.radius_um, 300.0);
    assert_eq!(script.started[1].lobule.radius_um, 250.0);
}

/// The variables' rows of the run's store in the panel: their names and where they are, from the
/// top.
fn variable_rows(h: &Harness<'static, StudioApp>, names: &[String]) -> Vec<(String, egui::Rect)> {
    let right = panel(h).inputs_rect().expect("the inputs").right();
    let mut rows: Vec<(String, egui::Rect)> = names
        .iter()
        .flat_map(|name| {
            h.query_all_by(move |n| n.label().is_some_and(|l| l == *name))
                .map(|n| (name.clone(), n.rect()))
        })
        .filter(|(_, at)| at.right() <= right && at.height() > 20.0)
        .collect();
    rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    rows
}

#[test]
fn the_runs_variables_end_on_a_whole_row_and_say_that_more_follow() {
    let (mut h, mut worker) = started("scene=lobule2d");
    worker.chunks = chunks_of_the_run(6);
    worker.meshed();
    until(&mut h, 20, "the run's store open", |a| {
        a.times_written() == Some(0)
    });
    let names: Vec<String> = ["S", "P"]
        .into_iter()
        .map(str::to_owned)
        .chain((0..6).map(|k| format!("cells.state{k}")))
        .collect();
    let mut seen = [false; 2];
    for height in (640..1150).step_by(9) {
        h.set_size(egui::vec2(1280.0, height as f32));
        for _ in 0..4 {
            h.step();
        }
        let area = panel(&h).inputs_rect().expect("the inputs");
        let rows = variable_rows(&h, &names);
        for (name, at) in &rows {
            assert!(
                at.bottom() <= area.bottom() + 0.5 || at.top() >= area.bottom() - 0.5,
                "at {height} pt: the row {name} at {at:?} cut by the end of {area:?}"
            );
        }
        let hidden = names.len()
            - rows
                .iter()
                .filter(|(_, at)| at.bottom() <= area.bottom() + 0.5)
                .count();
        let more: Vec<egui::Rect> = h
            .query_all_by_label(&format!("{hidden} more below"))
            .map(|n| n.rect())
            .collect();
        // said where the list is in view and goes on, and nowhere else
        let listed = hidden < names.len();
        if hidden > 0 && listed {
            seen[0] = true;
            assert_eq!(more.len(), 1, "at {height} pt: {hidden} more said");
            assert!(more[0].top() >= area.bottom() - 0.5, "under the last row");
        } else {
            seen[1] |= hidden == 0;
            assert!(
                h.query_all_by_label_contains("more below").next().is_none(),
                "at {height} pt: nothing more to say"
            );
        }
    }
    assert_eq!(seen, [true, true], "a list cut and one whole");
    // the list goes on to its last row as it is scrolled
    h.set_size(egui::vec2(1280.0, 800.0));
    h.step();
    let area = panel(&h).inputs_rect().expect("the inputs");
    h.hover_at(area.center());
    for _ in 0..30 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -60.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    for _ in 0..30 {
        h.step();
    }
    let area = panel(&h).inputs_rect().expect("the inputs");
    let rows = variable_rows(&h, &names);
    let last = rows.last().expect("rows");
    assert_eq!(last.0, "cells.state5");
    assert!(last.1.bottom() <= area.bottom() + 0.5, "{last:?} {area:?}");
    assert!(h.query_all_by_label_contains("more below").next().is_none());
}

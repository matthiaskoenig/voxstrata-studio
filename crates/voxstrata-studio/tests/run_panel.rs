//! The run panel of a page that runs in the browser (`?scene=`), over a fake run: the messages a
//! run's worker posts are given by the test, the chunks those of a small result/4 store written
//! as a run writes it, an output time after the other.

use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use voxstrata_io::testing::Result4Builder;
use voxstrata_studio::run_panel::{
    Isolation, Meshed, Mode, Phase, Progress, RunMessage, RunPanel, RunRequest, Runner, Scene,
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

/// The chunks a run posts: the mesh (nothing written), then after each output time what it
/// wrote of it (its rows, the extents, the root with `written` raised).
fn chunks_of_the_run() -> Vec<Vec<(String, Vec<u8>)>> {
    let dir = tempfile::tempdir().unwrap();
    let mut before = Files::new();
    let mut steps = Vec::new();
    for n in 0..=TIMES.len() as u32 {
        let at = dir.path().join(n.to_string());
        Result4Builder::squares([4, 3], 10.0, &TIMES)
            .field("S", |t, p| f64::from(t) + p[0] / 40.0)
            .field("P", |t, p| f64::from(t) * p[1] / 30.0)
            .written(n)
            .write(&at);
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
            chunks: chunks_of_the_run(),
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
        h.step();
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
    // none named: the machine's cores, which the link leaves out
    let panel = RunPanel::new(fake(), &PageLink::read("scene=lobule2d"), 8);
    assert_eq!(panel.mode_line(), "8 cores");
    assert_eq!(panel.workers(), None);
    // a scene Studio does not know: said, and the 2D lobule shown
    let mut panel = RunPanel::new(fake(), &PageLink::read("scene=liver"), 8);
    assert_eq!(panel.scene(), Scene::Lobule2d);
    assert_eq!(
        panel.take_notes(),
        ["The link's scene=liver is not lobule2d, slab3d or slab3d150, so the 2D lobule is shown."]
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

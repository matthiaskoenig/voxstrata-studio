//! The lobule demos of a page (`?scene=lobule2d`, `slab3d`, `slab3d150`): each opens as a study of
//! the builder with a form of its own, runs in the page's own engine, and has its inputs in the
//! page's address. The run is a fake: the messages of its worker are given by the test, the chunks
//! those of a small result/4 store written as a run writes it, an output time after the other.
//!
//! What M2 ran for a link is in `m2_runs/*.json`, recorded from its worker.

#[path = "common/browser.rs"]
mod browser;
#[path = "common/build.rs"]
mod build;
mod common;
#[path = "run_panel/m2.rs"]
mod m2;
#[path = "common/plain_store.rs"]
mod plain_store;
#[path = "common/archive.rs"]
mod zips;

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use browser::{Browser, Folder};
use build::{
    Window, assert_says, click, says, select, settle, type_into, unsaved, until, until_said,
};
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use voxstrata_compute::run::browser::{Isolation, KEEP_BYTES, Meshed, Mode, Progress};
use voxstrata_compute::run::{
    BrowserOptions, RunEnd, RunEvent, RunRequest, RunState, Runner, TargetOptions,
};
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_doc::lobule::LobuleRun;
use voxstrata_io::testing::{Result4Builder, TotalSpec};
use voxstrata_studio::builder::gather::{Entry, Room, Shelf, Unread};
use voxstrata_studio::builder::run::Phase;
use voxstrata_studio::zip::Part as Bytes;
use voxstrata_studio::{PageLink, PageRuns, PageStudies, StudioApp};

/// The output times of the fake run, s.
const TIMES: [f64; 4] = [0.0, 60.0, 120.0, 180.0];

// --- the page -----------------------------------------------------------------------------------

/// A run whose worker's messages the test gives.
#[derive(Clone, Default)]
struct Worker(Rc<RefCell<Script>>);

#[derive(Default)]
struct Script {
    started: Vec<RunRequest>,
    stops: usize,
    posted: VecDeque<RunEvent>,
    /// The chunks of its steps ([`chunks_of_the_run`]).
    chunks: Vec<Vec<(String, Vec<u8>)>>,
}

impl Runner for Worker {
    fn start(&mut self, request: RunRequest) {
        let mut script = self.0.borrow_mut();
        script.started.push(request);
        script.posted.push_back(RunEvent::State(RunState::Starting));
    }

    fn stop(&mut self) {
        let mut script = self.0.borrow_mut();
        script.stops += 1;
        // a worker that is ended posts nothing more; what it posted before is taken
        script.posted.push_back(RunEvent::Ended(RunEnd::Stopped));
    }

    fn take(&mut self) -> Vec<RunEvent> {
        self.0.borrow_mut().posted.drain(..).collect()
    }
}

impl Worker {
    fn post(&self, event: RunEvent) {
        self.0.borrow_mut().posted.push_back(event);
    }

    fn chunks(&self, step: usize) -> Vec<(String, Vec<u8>)> {
        self.0.borrow().chunks[step].clone()
    }

    fn started(&self) -> usize {
        self.0.borrow().started.len()
    }

    fn stops(&self) -> usize {
        self.0.borrow().stops
    }

    /// What the last run was sent.
    fn sent(&self) -> RunRequest {
        let script = self.0.borrow();
        script.started.last().expect("a run was started").clone()
    }

    /// The cores the last run was asked to be on.
    fn cores(&self) -> u32 {
        match self.sent().options {
            TargetOptions::Browser(BrowserOptions { workers, .. }) => workers + 1,
            other => panic!("{other:?}"),
        }
    }

    /// The cores the run is on: those asked for (a worker says nothing of why).
    fn mode(&self) -> Mode {
        Mode {
            cores: self.cores(),
            why: None,
        }
    }

    /// What it tells of its mesh of `dimension`.
    fn mesh(&self, dimension: u8) -> Meshed {
        let times = self.sent().study["time"]["outputs"]
            .as_array()
            .unwrap()
            .len();
        Meshed {
            elements: 24,
            dimension,
            quality_deg: 30.0,
            seconds: 0.4,
            bytes_per_time: 2 * 20 * 8,
            times: times as u32,
            mode: self.mode(),
        }
    }

    /// The worker meshed the lobule: the store's mesh, nothing written yet.
    fn meshed(&self) {
        self.post(RunEvent::State(RunState::Meshing));
        self.post(RunEvent::Meshed(self.mesh(2)));
        self.post(RunEvent::State(RunState::Running));
        self.post(RunEvent::Chunks(self.chunks(0)));
        self.post(RunEvent::Written(0));
    }

    /// What the worker posts of output time `index`: its progress, its chunks, how far the
    /// store is written (`parts` of the three).
    fn frame(&self, index: usize, parts: usize) {
        let messages = [
            RunEvent::Progress(Progress {
                index: index as u32,
                time_s: TIMES[index],
                cells_s: 0.1 * (index + 1) as f64,
                transport_s: 0.2 * (index + 1) as f64,
                seconds: 0.5 + 0.4 * (index + 1) as f64,
                portal_inflow: Some(5950.0),
                mode: self.mode(),
            }),
            RunEvent::Chunks(self.chunks(index + 1)),
            RunEvent::Written(index as u32 + 1),
        ];
        for message in messages.into_iter().take(parts) {
            self.post(message);
        }
    }

    /// The whole run, done in `seconds`.
    fn all(&self, seconds: f64) {
        self.meshed();
        for index in 0..TIMES.len() {
            self.frame(index, 3);
        }
        self.post(RunEvent::Ended(RunEnd::Done { seconds }));
    }
}

/// What M2 ran for a link: the link, the study and the scene.
fn recorded(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/m2_runs/{name}.json"));
    build::json_of(&path)
}

/// The cells of the demo in these tests: those of the channel, with the parameters its study sets.
fn cells() -> String {
    let cells = include_str!("../../voxstrata-compute/tests/channel/cell.xml");
    let more = ["pattern", "position", "protein_ext"].map(|id| {
        format!(r#"<parameter id="{id}" value="1" units="dimensionless" constant="true"/>"#)
    });
    let state = concat!(
        r#"<species id="protein" compartment="Vli" initialConcentration="0" "#,
        r#"hasOnlySubstanceUnits="false" boundaryCondition="false" constant="false"/>"#,
    );
    let [species, end] = ["</listOfSpecies>", "</listOfParameters>"];
    let turned = r#"<speciesReference species="P_ext" stoichiometry="1" constant="true"/>"#;
    cells
        .replace(species, &format!("{state}{species}"))
        .replace(end, &format!("{}{end}", more.concat()))
        .replace(
            turned,
            &format!("{turned}{}", turned.replace("P_ext", "protein")),
        )
}

/// A file of the live inputs of voxstrata's bundle, as it is in the bundle that is pinned: `cargo
/// xtask web-e2e run` compares the two.
fn of_the_bundle(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/live/{name}"));
    std::fs::read(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
}

/// The folder of voxstrata's live inputs: the study, and the scenes of the slabs; its cells are the
/// test's own.
struct Live(BTreeMap<String, Vec<u8>>);

impl Live {
    fn whole() -> Live {
        let names = ["demo.study.json", "slab_h75.scene.json", "slab.scene.json"];
        let files = names.map(|name| (name.to_owned(), of_the_bundle(name)));
        let mut files = BTreeMap::from(files);
        files.insert("spt_liver_cell.xml".into(), cells().into_bytes());
        Live(files)
    }
}

impl Shelf for Live {
    fn read<'a>(
        &'a self,
        path: &'a str,
        room: Room<'a>,
    ) -> voxstrata_data::BoxFuture<'a, Result<Bytes, Unread>> {
        let read = match self.0.get(path) {
            None => Err(Unread::Missing),
            Some(bytes) if !room(bytes.len() as u64) => Err(Unread::NoRoom),
            Some(bytes) => Ok(bytes.clone().into()),
        };
        Box::pin(std::future::ready(read))
    }

    fn list<'a>(
        &'a self,
        _: &'a str,
    ) -> voxstrata_data::BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>> {
        Box::pin(std::future::ready(Ok(None)))
    }
}

/// The channel's study with its scene, in an archive.
fn a_study() -> Vec<u8> {
    let scene = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../voxstrata-doc/tests/studies/channel/scene.json");
    zips::zip(&[
        zips::entry("scene.json", &std::fs::read(scene).unwrap()),
        zips::entry("study.json", build::study::study().as_bytes()),
    ])
}

/// The archives a page downloaded: their names.
type Saved = Arc<Mutex<Vec<String>>>;

struct Page {
    worker: Worker,
    live: Live,
    saved: Saved,
    isolation: Isolation,
    keep_bytes: u64,
    size: [f32; 2],
    /// The drafts the browser keeps.
    browser: Browser,
    /// The store the page's link names, opened before its window.
    store: Option<String>,
}

impl Default for Page {
    fn default() -> Page {
        let worker = Worker::default();
        worker.0.borrow_mut().chunks = chunks_of_the_run(0);
        Page {
            worker,
            live: Live::whole(),
            saved: Saved::default(),
            isolation: Isolation::found(true, "isolated"),
            keep_bytes: KEEP_BYTES,
            size: [1280.0, 800.0],
            browser: Browser::default(),
            store: None,
        }
    }
}

impl Page {
    /// The window of the page at `link`, once what it opens is there and checked.
    fn opens(self, link: &str) -> (Window, Worker, Saved) {
        let (mut h, worker, saved) = self.window(link);
        settle(&mut h);
        (h, worker, saved)
    }

    /// The window as it starts.
    fn window(self, link: &str) -> (Window, Worker, Saved) {
        let Page {
            worker,
            live,
            saved,
            isolation,
            keep_bytes,
            size,
            browser,
            store,
        } = self;
        worker.post(RunEvent::Settled(isolation));
        // (a store and a study at an address are read by the clock of the wall: the note of
        // their link, shown for six seconds of the window's clock, was gone on a slow machine
        // before the test looked)
        let waits = store.is_some() || link.contains("builder=http");
        let step = if waits { 1.0 / 60.0 } else { 0.25 };
        let link = PageLink::read(link);
        let (runner, archives) = (worker.clone(), saved.clone());
        let h = build::harness_stepping(size, step, move |cc| {
            let studies = PageStudies {
                pick_archive: Box::new(|| {
                    Box::pin(std::future::ready(Some(Ok((
                        "doses.zip".into(),
                        a_study(),
                    )))))
                }),
                folder: Box::new(|path| Arc::new(Folder(path))),
                save_archive: Arc::new(move |name, _| {
                    archives.lock().unwrap().push(name);
                    Box::pin(std::future::ready(Ok(())))
                }),
                drafts: Some(Rc::new(browser)),
                when: |_| "10:42".into(),
            };
            let runs = PageRuns {
                make: Box::new(move |_| Box::new(runner)),
                threads: 8,
                keep_bytes,
                pick_mesh: Box::new(|| Box::pin(std::future::ready(None))),
                demos: Some(Arc::new(live)),
            };
            let app = match store {
                Some(store) => {
                    let open = voxstrata_studio::Dataset::open_current(&store, None, None);
                    StudioApp::new(cc, pollster::block_on(open).expect("the store"))
                }
                None => StudioApp::start(cc, None),
            };
            let app = app.expect("the window").with_folder_picker(Box::new(|_| {
                let folder = concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../voxstrata-doc/tests/studies/channel"
                );
                Box::pin(std::future::ready(Some(folder.into())))
            }));
            app.with_page_studies(studies)
                .with_page_runs(runs)
                .with_view(link, None)
        });
        (h, worker, saved)
    }
}

/// The page at `link`, on 8 threads and isolated.
fn opens(link: &str) -> (Window, Worker) {
    let (h, worker, _) = Page::default().opens(link);
    (h, worker)
}

/// The same with its run started.
fn started(link: &str) -> (Window, Worker) {
    let (mut h, worker) = opens(link);
    run(&mut h);
    (h, worker)
}

/// Why Run is off; none where it is on.
fn off(h: &Window) -> Option<String> {
    let node = h.get_by_role_and_label(Role::Button, "Run");
    let node = node.accesskit_node();
    node.is_disabled()
        .then(|| node.description().unwrap_or_default())
}

/// Clicks Run, and steps until the run is started.
fn run(h: &mut Window) {
    until(h, "Run to be on", |h| off(h).is_none());
    click(h, "Run");
    until(h, "the run", goes);
}

fn state(h: &Window) -> Phase {
    h.state().study_run().expect("a page runs").state.clone()
}

fn goes(h: &Window) -> bool {
    matches!(state(h), Phase::Going(_))
}

fn ended(h: &mut Window) -> RunEnd {
    until(h, "the end of the run", |h| {
        matches!(state(h), Phase::Ended(_))
    });
    match state(h) {
        Phase::Ended(end) => end,
        other => panic!("{other:?}"),
    }
}

fn written(h: &mut Window, times: u32) {
    until(h, &format!("{times} times"), |h| {
        h.state().times_written() == Some(times)
    });
}

/// Steps until all the worker posted is taken.
fn taken(h: &mut Window, worker: &Worker) {
    until(h, "the worker's messages", |_| {
        worker.0.borrow().posted.is_empty()
    });
}

/// The query of the window's link.
fn query(h: &Window) -> String {
    let link = h.state().link();
    link.split_once('?').map_or("", |(_, query)| query).into()
}

/// The lobule's inputs the window's link names.
fn named(h: &Window) -> LobuleRun {
    PageLink::read(&query(h)).view.run.lobule
}

/// The value at `pointer` of a part of the study open.
fn at(h: &Window, part: Part, pointer: &str) -> Value {
    let builder = h.state().builder().expect("a study is open");
    let at = At::new(part, pointer);
    builder.doc.get(&at).cloned().unwrap_or_default()
}

/// What the number `name` of the form reads.
fn number(h: &Window, name: &str) -> String {
    let field = h.get_by_role_and_label(Role::SpinButton, name);
    field.value().unwrap_or_default()
}

/// Types `text` into the number `name` of the form as a user does: a key at a time, each drawn
/// before the next.
fn types(h: &mut Window, name: &str, text: &str) {
    focuses(h, name);
    type_keys(h, text);
    h.key_press(Key::Enter);
    h.step();
    settle(h);
}

/// Gives the number `name` of the form the focus, all it holds selected.
fn focuses(h: &mut Window, name: &str) {
    h.get_by_role_and_label(Role::SpinButton, name).focus();
    h.step();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.step();
}

/// Types the keys of `text` into what has the focus, each drawn before the next.
fn type_keys(h: &mut Window, text: &str) {
    for key in text.chars() {
        h.event(egui::Event::Text(key.into()));
        h.step();
        h.step();
    }
}

/// Whether `a` and `b` are the same values, whole numbers written as `300` or as `300.0`; else where
/// they differ.
fn same(at: &str, a: &Value, b: &Value) -> Result<(), String> {
    let differ = || Err(format!("{at}: {a} and {b}"));
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => Ok(()),
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            let mut both = x.iter().zip(y).enumerate();
            both.try_for_each(|(i, (x, y))| same(&format!("{at}/{i}"), x, y))
        }
        (Value::Object(x), Value::Object(y)) if x.len() == y.len() => {
            x.iter().try_for_each(|(key, x)| match y.get(key) {
                Some(y) => same(&format!("{at}/{key}"), x, y),
                None => Err(format!("{at}/{key} is in one alone")),
            })
        }
        _ if a == b => Ok(()),
        _ => differ(),
    }
}

/// A change of the value at `pointer` of `part`, as the forms of the builder make it.
fn change(part: Part, pointer: &str, value: Value) -> Command {
    Command {
        label: "Change it".into(),
        edits: vec![Edit::Set {
            at: At::new(part, pointer),
            value,
        }],
        merge: None,
    }
}

/// The chunks a run with `states` states in the cells posts: the mesh (nothing written), then after
/// each output time what it wrote of it (its rows, the extents, the root with `written` raised).
fn chunks_of_the_run(states: usize) -> Vec<Vec<(String, Vec<u8>)>> {
    let dir = tempfile::tempdir().unwrap();
    let mut before = BTreeMap::new();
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
        let now = plain_store::unpacked(&at);
        let is_new = |(key, bytes): &&(String, Vec<u8>)| before.get(key) != Some(bytes);
        steps.push(now.iter().filter(is_new).cloned().collect());
        before = now.into_iter().collect();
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

/// The lobule for as long as the fake run is.
const LOBULE: &str = "scene=lobule2d&lobule.minutes=3";

// --- the demos as studies -----------------------------------------------------------------------

#[test]
fn the_lobule_demo_opens_as_a_study() {
    for (scene, name) in [
        ("lobule2d", "2D lobule"),
        ("slab3d", "3D slab 75 µm"),
        ("slab3d150", "3D slab 150 µm"),
    ] {
        let (h, _) = opens(&format!("scene={scene}"));
        assert!(h.state().building());
        assert_eq!(h.state().builder().unwrap().name(), name);
        // what M2 ran, in a study which nothing is changed in yet
        let was = recorded(scene);
        same("study", &at(&h, Part::Study, ""), &was["study"]).unwrap();
        same("scene", &at(&h, Part::Scene, ""), &was["scene"]).unwrap();
        assert!(!unsaved(&h));
        assert_eq!(h.state().builder().unwrap().doc.can_undo(), None);
        assert_eq!(h.state().builder().unwrap().errors(), Some(0));
        assert_eq!(off(&h), None);
        // its form is what is shown first
        let slab = scene != "lobule2d";
        let radius = h.get_by_role_and_label(Role::SpinButton, "Radius (µm)");
        assert_eq!(radius.value().as_deref(), Some("300"));
        assert_eq!(radius.accesskit_node().is_disabled(), slab, "{scene}");
        assert_eq!(number(&h, "Duration (min)"), "30");
        assert_eq!(says(&h, "One lobule"), slab);
        assert_eq!(query(&h), format!("scene={scene}"));
    }
    // the forms of the builder show the same study
    let (mut h, _) = opens("scene=lobule2d");
    select(&mut h, "Scene");
    assert_eq!(build::field(&h, "lobule_radius_um"), "300");
    select(&mut h, "2D lobule");
    assert_eq!(number(&h, "Radius (µm)"), "300");
}

#[test]
fn a_radius_of_the_form_is_the_radius_of_the_scene_and_undoes() {
    const RADIUS: &str = "/mesh/lobule_radius_um";
    let (mut h, _) = opens("scene=lobule2d");
    types(&mut h, "Radius (µm)", "250");
    assert_eq!(at(&h, Part::Scene, RADIUS), json!(250));
    assert_eq!(query(&h), "scene=lobule2d&lobule.radius=250");
    assert!(unsaved(&h));
    // it undoes, and the form of the demo stays
    build::palette(&mut h, "Undo");
    settle(&mut h);
    assert_eq!(at(&h, Part::Scene, RADIUS), json!(300));
    assert_eq!(number(&h, "Radius (µm)"), "300");
    assert_eq!(query(&h), "scene=lobule2d");
    assert!(!unsaved(&h));
    build::palette(&mut h, "Redo");
    settle(&mut h);
    assert_eq!(number(&h, "Radius (µm)"), "250");

    // every other input is a value of the scene too
    for (name, text, pointer) in [
        ("Rings", "2", "/mesh/rings"),
        ("Jitter", "0.15", "/mesh/jitter"),
        ("Seed", "7", "/mesh/seed"),
        ("Central vein (µm)", "40", "/mesh/centre/radius_um"),
        ("Portal veins (µm)", "20", "/mesh/corner/radius_um"),
        ("Wall size (µm)", "10", "/mesh/size/wall_um"),
        ("Interior size (µm)", "40", "/mesh/size/interior_um"),
    ] {
        types(&mut h, name, text);
        assert_eq!(at(&h, Part::Scene, pointer).to_string(), text, "{name}");
    }
    // the duration is the end and an output each minute, in one step
    types(&mut h, "Duration (min)", "60");
    let was = recorded("lobule2d-changed");
    same("study", &at(&h, Part::Study, ""), &was["study"]).unwrap();
    same("scene", &at(&h, Part::Scene, ""), &was["scene"]).unwrap();
    assert_eq!(query(&h), was["link"]);
    build::palette(&mut h, "Undo");
    settle(&mut h);
    assert_eq!(number(&h, "Duration (min)"), "30");
    assert_eq!(at(&h, Part::Study, "/time/end"), json!(1800));

    // what is typed in a form of the builder is in the form of the demo
    select(&mut h, "Scene");
    type_into(&mut h, "lobule_radius_um", "400");
    select(&mut h, "2D lobule");
    assert_eq!(number(&h, "Radius (µm)"), "400");
    assert_eq!(named(&h).radius_um, Some(400.0));
}

/// Every number of the form keeps the focus while a line comes or goes above it: what the link does
/// not hold is told over them all, and what is wrong with one of them over those below.
#[test]
fn a_number_of_the_form_takes_every_key_that_is_typed() {
    for (name, text, pointer) in [
        ("Radius (µm)", "250", "/mesh/lobule_radius_um"),
        ("Rings", "12", "/mesh/rings"),
        ("Jitter", "0.125", "/mesh/jitter"),
        ("Seed", "123", "/mesh/seed"),
        ("Central vein (µm)", "145", "/mesh/centre/radius_um"),
        ("Portal veins (µm)", "145", "/mesh/corner/radius_um"),
        ("Wall size (µm)", "12.5", "/mesh/size/wall_um"),
        ("Interior size (µm)", "100", "/mesh/size/interior_um"),
        ("Duration (min)", "45", "/time/end"),
    ] {
        let (mut h, _) = opens("scene=lobule2d");
        types(&mut h, name, text);
        let (part, typed) = match pointer {
            "/time/end" => (Part::Study, 60.0 * text.parse::<f64>().unwrap()),
            _ => (Part::Scene, text.parse().unwrap()),
        };
        assert_eq!(at(&h, part, pointer).as_f64(), Some(typed), "{name}");
        // and an arrow steps it, the line still above
        focuses(&mut h, name);
        h.key_press(Key::ArrowDown);
        settle(&mut h);
        let now = at(&h, part, pointer).as_f64().unwrap();
        assert!(now < typed, "{name}: {now} after a step down");
        let field = h.get_by_role_and_label(Role::SpinButton, name);
        assert!(field.accesskit_node().is_focused(), "{name}");
    }
}

/// Each input is checked as the builder checks it, and says at its place what is wrong.
#[test]
fn the_lobules_form_says_what_is_wrong_at_its_input() {
    let (mut h, worker) = opens("scene=lobule2d");
    for (name, text, pointer) in [
        ("Radius (µm)", "0", "/mesh/lobule_radius_um"),
        ("Radius (µm)", "-5", "/mesh/lobule_radius_um"),
        ("Central vein (µm)", "0", "/mesh/centre/radius_um"),
        ("Wall size (µm)", "-1", "/mesh/size/wall_um"),
        ("Duration (min)", "0", "/time/end"),
    ] {
        types(&mut h, name, text);
        let part = match pointer {
            "/time/end" => Part::Study,
            _ => Part::Scene,
        };
        assert_eq!(at(&h, part, pointer).to_string(), text, "{name}");
        let builder = h.state().builder().unwrap();
        let found = builder.current().unwrap().messages.iter();
        let mut found = found.filter(|m| m.at.part == part && m.at.pointer == pointer);
        let said = found.next().map(|m| m.text.clone());
        let said = said.unwrap_or_else(|| panic!("{name} {text}: nothing is wrong"));
        assert_says(&h, &said);
        // under the input it is about
        let input = h.get_by_role_and_label(Role::SpinButton, name).rect();
        let lines = h.query_all_by_label(&said).map(|n| n.rect());
        let nearest = lines.map(|r| r.top() - input.bottom());
        let nearest = nearest.filter(|d| *d > -2.0).fold(f32::INFINITY, f32::min);
        assert!(nearest < 12.0, "{name}: {nearest} pt under it");
        assert!(off(&h).is_some(), "{name} {text}");
        build::palette(&mut h, "Undo");
        settle(&mut h);
        assert_eq!(off(&h), None, "{name}");
    }
    // what is no number changes nothing
    for text in ["nan", "inf", "-inf", "1e999", "a"] {
        focuses(&mut h, "Radius (µm)");
        // (pasted: of `1e999`, a key at a time, `1e99` is a number)
        h.event(egui::Event::Paste(text.into()));
        h.step();
        h.key_press(Key::Enter);
        settle(&mut h);
        assert_eq!(number(&h, "Radius (µm)"), "300", "{text}");
        assert!(!unsaved(&h), "{text}");
    }
    // a duration makes no list that nothing holds
    types(&mut h, "Duration (min)", "1e12");
    let outputs = at(&h, Part::Study, "/time/outputs");
    assert!(outputs.as_array().unwrap().len() <= 10_001);
    build::palette(&mut h, "Undo");
    settle(&mut h);
    // an end before the first output, by a form of the builder
    h.state_mut()
        .edit_study(change(Part::Study, "/time/outputs", json!([60])));
    h.state_mut()
        .edit_study(change(Part::Study, "/time/end", json!(30)));
    settle(&mut h);
    assert_eq!(number(&h, "Duration (min)"), "0.5");
    let builder = h.state().builder().unwrap();
    let said = builder.current().unwrap().messages.iter();
    let said = said.filter(|m| m.at.pointer.starts_with("/time/outputs"));
    let said: Vec<String> = said.map(|m| m.text.clone()).collect();
    assert!(!said.is_empty());
    assert_says(&h, &said[0]);
    assert!(off(&h).is_some());
    assert_eq!(worker.started(), 0);
}

#[test]
fn an_old_link_runs_the_same_study() {
    for name in ["lobule2d", "lobule2d-changed", "slab3d", "slab3d150"] {
        let was = recorded(name);
        let link = was["link"].as_str().unwrap();
        let (mut h, worker) = opens(link);
        assert_eq!(query(&h), link, "a reload opens the same");
        run(&mut h);
        let sent = worker.sent();
        same("study", &sent.study, &was["study"]).unwrap();
        same("scene", &sent.scene, &was["scene"]).unwrap();
        let files: Vec<_> = sent.files.iter().map(|f| (&*f.path, &*f.bytes)).collect();
        assert_eq!(files, [("spt_liver_cell.xml", cells().as_bytes())]);
        assert_eq!(worker.cores(), 8);
    }
}

#[test]
fn an_edit_the_link_cannot_hold_is_told() {
    const TOLD: &str = "The link does not hold every change made here.";
    let (mut h, _, saved) = Page::default().opens("scene=lobule2d&lobule.rings=1");
    assert!(!says(&h, TOLD));
    // one its names hold is in it, and is no work that is lost
    types(&mut h, "Radius (µm)", "250");
    assert!(!says(&h, TOLD));
    build::palette(&mut h, "Copy link of this view");
    until_said(&mut h, "The link of this view is copied.");
    assert!(!says(&h, "are not in it"));
    for (part, pointer, value) in [
        (Part::Study, "/fields/0/diffusion", json!(500)),
        (Part::Scene, "/mesh/lobule_radius_um", json!(250.5)),
        (Part::Scene, "/mesh/lobule_radius_um", json!(50)),
        (Part::Study, "/time/end", json!(1830)),
    ] {
        h.state_mut().edit_study(change(part, pointer, value));
        settle(&mut h);
        assert_says(&h, TOLD);
        // what they hold of it stays in it
        assert_eq!(named(&h).rings, Some(1), "{pointer}");
        build::palette(&mut h, "Copy link of this view");
        until_said(&mut h, "Not every change made to the study is in it");
        build::palette(&mut h, "Undo");
        settle(&mut h);
        select(&mut h, "2D lobule");
        assert!(!says(&h, TOLD), "{pointer}");
    }
    // Save there downloads the study
    h.state_mut()
        .edit_study(change(Part::Study, "/fields/0/diffusion", json!(500)));
    settle(&mut h);
    click(&mut h, "Save the study");
    until(&mut h, "the archive", |_| !saved.lock().unwrap().is_empty());
    settle(&mut h);
    assert_eq!(*saved.lock().unwrap(), ["2D lobule.zip"]);
    assert!(!unsaved(&h));
    // (it is still not in the link)
    assert_says(&h, TOLD);
}

/// Another scene of the demo is opened at once where its link holds the one left; the lobule in the
/// plane is as it was on the way back.
#[test]
fn the_scenes_of_the_demo_are_switched_in_its_form() {
    let (mut h, _) = opens("scene=lobule2d&lobule.radius=250&lobule.minutes=45");
    let pick = |h: &mut Window, name: &str| {
        h.get_by_label(name).click();
        settle(h);
    };
    pick(&mut h, "3D 75 µm");
    assert_eq!(h.state().builder().unwrap().name(), "3D slab 75 µm");
    assert_eq!(query(&h), "scene=slab3d&lobule.minutes=45");
    assert_eq!(number(&h, "Radius (µm)"), "300");
    pick(&mut h, "2D");
    assert_eq!(
        query(&h),
        "scene=lobule2d&lobule.radius=250&lobule.minutes=45"
    );
    assert_eq!(number(&h, "Radius (µm)"), "250");
    // an edit that is nowhere else is asked about
    h.state_mut()
        .edit_study(change(Part::Study, "/fields/0/diffusion", json!(500)));
    settle(&mut h);
    pick(&mut h, "3D 150 µm");
    assert_says(&h, "Save the changes to 2D lobule?");
    assert_says(&h, "3D slab 150 µm is opened in its place.");
    click(&mut h, "Discard");
    settle(&mut h);
    assert_eq!(query(&h), "scene=slab3d150&lobule.minutes=45");
}

/// What a link holds is not trusted: whatever it says, the study is one the builder checked.
#[test]
fn a_hostile_link_opens_a_study_that_is_checked() {
    let long = "9".repeat(400);
    for (values, radius, minutes) in [
        ("lobule.radius=NaN&lobule.minutes=NaN".to_owned(), 300, 30),
        ("lobule.radius=inf&lobule.minutes=-1".into(), 300, 30),
        (
            format!("lobule.radius={long}&lobule.minutes={long}&lobule.rings={long}"),
            300,
            30,
        ),
        (
            "lobule.radius=1e308&lobule.rings=4294967296".into(),
            300,
            30,
        ),
        (
            "lobule.radius=0&lobule.wall=0&lobule.minutes=0".into(),
            300,
            30,
        ),
        ("lobule.radius=200&lobule.radius=400".into(), 400, 30),
        (
            "lobule.radius=%00&lobule.nothing=1&lobule.=2&lobule=3&lobule.minutes=20".into(),
            300,
            20,
        ),
        ("workers=4294967295".into(), 300, 30),
    ] {
        let (h, _) = opens(&format!("scene=lobule2d&{values}"));
        let builder = h.state().builder().unwrap();
        assert_eq!(builder.errors(), Some(0), "{values}");
        assert_eq!(
            at(&h, Part::Scene, "/mesh/lobule_radius_um"),
            json!(radius),
            "{values}"
        );
        let end = at(&h, Part::Study, "/time/end");
        assert_eq!(end, json!(minutes * 60), "{values}");
        assert_eq!(off(&h), None, "{values}");
    }
}

#[test]
fn the_start_page_of_the_web_lists_the_demos() {
    let (mut h, _) = opens("");
    assert_says(&h, "Demos");
    for (name, scene) in [
        ("2D lobule", "lobule2d"),
        ("3D slab 75 µm", "slab3d"),
        ("3D slab 150 µm", "slab3d150"),
    ] {
        let (mut h, _) = opens("");
        click(&mut h, name);
        settle(&mut h);
        assert_eq!(h.state().builder().unwrap().name(), name);
        assert_eq!(query(&h), format!("scene={scene}"));
        // (the page's address is the link: its scene says already that a study is open)
        let address = format!("scene={scene}");
        until(&mut h, "the address", |h| h.state().address() == address);
    }
    click(&mut h, "New study");
    settle(&mut h);
    assert!(!query(&h).contains("scene"));
    // Studio on this machine has none
    let mut h = build::harness([1280.0, 800.0], |cc| StudioApp::start(cc, None).unwrap());
    settle(&mut h);
    assert_says(&h, "Build a study");
    assert!(!says(&h, "Demos"));
}

#[test]
fn a_narrow_window_shows_the_views_once_the_demo_has_a_result() {
    let page = Page {
        size: [480.0, 860.0],
        ..Page::default()
    };
    let (mut h, worker, _) = page.opens(LOBULE);
    run(&mut h);
    assert!(says(&h, "Radius (µm)"));
    // (the panel of the run is on another tab)
    assert!(!says(&h, "Target"));
    // (Stop is its icon in the room of Run, `stop_takes_the_room_of_run_in_a_narrow_window`)
    h.step();
    click(&mut h, "Stop");
    ended(&mut h);
    assert_eq!(worker.stops(), 1);
    settle(&mut h);
    run(&mut h);
    worker.all(2.0);
    ended(&mut h);
    settle(&mut h);
    assert!(!says(&h, "Radius (µm)"));
    assert_says(&h, "Totals over time");
}

#[test]
fn a_link_of_a_study_and_a_demo_opens_the_study_and_says_so() {
    let study = "builder=http://127.0.0.1:1/study.json";
    let (mut h, ..) = Page::default().window(&format!("scene=lobule2d&{study}"));
    until_said(
        &mut h,
        "The link's scene is left out: its builder names the study.",
    );
    // (there is none at that address)
    until_said(&mut h, "The study could not be opened");
    settle(&mut h);
    assert!(!says(&h, "Radius (µm)"));
    assert_eq!(query(&h), study);
}

/// With a store the store opens alone, as it did when the demos had a panel of their own.
#[test]
fn a_store_of_a_link_opens_alone_and_its_scene_is_said() {
    const LEFT: &str = "scene is left out: its store opens alone.";
    let root = tempfile::tempdir().unwrap();
    voxstrata_io::testing::Result5Builder::new([16, 8, 4], 1.0, &[0.0, 1.0])
        .field("c", "mM", |_, x, _, _| x as f32)
        .write(&root.path().join("result.zarr"));
    let host = voxstrata_devhost::serve(root.path().to_owned(), 0).unwrap();
    let store = host.url("/result.zarr");
    for scene in [
        "scene=lobule2d&lobule.radius=250",
        "scene=hcc",
        "scene=liver",
    ] {
        let page = Page {
            store: Some(store.clone()),
            ..Page::default()
        };
        let (mut h, worker, _) = page.window(&format!("store={store}&{scene}"));
        until_said(&mut h, &format!("The link's {LEFT}"));
        assert!(!says(&h, "so the 2D lobule is shown"), "{scene}");
        settle(&mut h);
        assert!(h.state().builder().is_none(), "{scene}");
        assert!(h.state().store_name().is_some(), "{scene}");
        // (a reload does not say it again)
        assert_eq!(PageLink::read(&query(&h)).view.run, Default::default());
        assert!(query(&h).contains("store=http"), "{}", query(&h));
        assert_eq!(worker.started(), 0);
    }
    // a store that is gone is still what the link opens
    let (h, ..) = Page::default().window(&format!("store={store}&scene=lobule2d"));
    assert!(h.state().builder().is_none());
    // a store that is opened beside the demo: its link is the store's, and says what is not in it
    let (mut h, _) = opens("scene=lobule2d&lobule.radius=250");
    let open = voxstrata_studio::Dataset::open_current(&store, None, None);
    let dataset = pollster::block_on(open).unwrap();
    h.state_mut().open_store(dataset, None);
    settle(&mut h);
    assert!(h.state().builder().is_some());
    assert_eq!(PageLink::read(&query(&h)).view.run, Default::default());
    build::palette(&mut h, "Copy link of this view");
    until_said(
        &mut h,
        "The demo is not in it: the link of a store opens the store alone.",
    );
}

/// The demo with its radius at 250, which its link holds, in a page of `browser`.
fn an_edited_demo(browser: &Browser) -> Window {
    let page = Page {
        browser: browser.clone(),
        ..Page::default()
    };
    let (mut h, ..) = page.opens("scene=lobule2d");
    types(&mut h, "Radius (µm)", "250");
    until(&mut h, "the draft", |_| browser.keeps());
    h
}

/// A demo that was edited is a study with changes that are not saved, whatever its link holds.
#[test]
fn an_edited_demo_is_asked_about_wherever_it_is_replaced() {
    type Replace = fn(&mut Window);
    let ways: [(&str, Replace); 6] = [
        ("A new study is begun in its place.", |h| {
            build::palette(h, "New study")
        }),
        ("other is opened in its place.", |h| {
            // (there is none at that address: the demo stays)
            h.state_mut()
                .open_study_at("http://127.0.0.1:1/other/study.json");
        }),
        ("3D slab 75 µm is opened in its place.", |h| {
            h.get_by_label("3D 75 µm").click()
        }),
        ("doses is opened in its place.", |h| {
            build::palette(h, "Open a study ZIP")
        }),
        ("channel is opened in its place.", |h| {
            build::palette(h, "Open a study folder")
        }),
        ("The draft of 2D lobule is opened in its place.", |h| {
            click(h, "Restore the study 2D lobule of 10:42")
        }),
    ];
    for (told, replace) in ways {
        let browser = Browser::default();
        if told.starts_with("The draft") {
            // (of a page before)
            drop(an_edited_demo(&browser));
        }
        let mut h = an_edited_demo(&browser);
        replace(&mut h);
        until_said(&mut h, "Save the changes to 2D lobule?");
        assert_says(&h, told);
        click(&mut h, "Cancel");
        settle(&mut h);
        assert_eq!(number(&h, "Radius (µm)"), "250", "{told}");
        assert!(browser.keeps(), "{told}");
        // given up, it is replaced, and its draft goes
        replace(&mut h);
        until_said(&mut h, "Save the changes to 2D lobule?");
        // (the bar that offers a draft has one of its own, above)
        let discards = h.query_all_by_role_and_label(Role::Button, "Discard");
        let of_question = discards.max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
        of_question.unwrap().click();
        h.step();
        settle(&mut h);
        let stays = told.starts_with("The draft") || told.starts_with("other");
        assert_eq!(browser.keeps(), stays, "{told}");
    }
    // one that was not edited is asked about nowhere, whatever its link names
    let (mut h, _) = opens("scene=lobule2d&lobule.radius=250");
    build::palette(&mut h, "New study");
    settle(&mut h);
    assert!(!says(&h, "Save the changes"));
    assert_eq!(h.state().builder().unwrap().name(), "New study");
}

/// A draft of a demo is the demo: its form, its link and its scenes.
#[test]
fn a_draft_of_a_demo_restores_as_the_demo() {
    let browser = Browser::default();
    let mut h = an_edited_demo(&browser);
    h.state_mut()
        .edit_study(change(Part::Study, "/fields/0/diffusion", json!(500)));
    settle(&mut h);
    h.state_mut().keep_draft();
    settle(&mut h);
    drop(h);
    let page = Page {
        browser: browser.clone(),
        ..Page::default()
    };
    // (Back, to the page as it was opened)
    let (mut h, worker, _) = page.opens("scene=lobule2d");
    assert_eq!(number(&h, "Radius (µm)"), "300");
    click(&mut h, "Restore the study 2D lobule of 10:42");
    settle(&mut h);
    assert_eq!(number(&h, "Radius (µm)"), "250");
    assert_eq!(at(&h, Part::Study, "/fields/0/diffusion"), json!(500));
    assert_eq!(query(&h), "scene=lobule2d&lobule.radius=250");
    assert_says(&h, "The link does not hold every change made here.");
    assert!(unsaved(&h));
    build::palette(&mut h, "Undo");
    settle(&mut h);
    assert_eq!(query(&h), "scene=lobule2d");
    assert!(!unsaved(&h) && !says(&h, "The link does not hold"));
    run(&mut h);
    assert_eq!(worker.started(), 1);
}

/// The study of a demo that cannot be read is said, and its link stays for a reload.
#[test]
fn a_demo_that_is_not_there_is_said() {
    let link = "scene=slab3d&lobule.minutes=90";
    let mut page = Page::default();
    page.live.0.remove("slab_h75.scene.json");
    let (h, ..) = page.opens(link);
    assert!(h.state().builder().is_none());
    assert_says(&h, "The demo could not be opened");
    assert_says(&h, "slab_h75.scene.json");
    assert_eq!(query(&h), link);
    // one that is larger than Studio reads is not held
    let mut page = Page::default();
    let large = vec![b' '; (32 << 20) + 1];
    page.live.0.insert("demo.study.json".into(), large);
    let (h, ..) = page.opens("scene=lobule2d");
    assert!(h.state().builder().is_none());
    assert_says(&h, "larger than 32 MiB");
}

#[test]
fn the_link_names_the_scene_and_the_cores_of_the_run() {
    // (the cores are one more than the workers)
    for (link, cores, kept) in [
        ("scene=slab3d&workers=3", 4, Some(3)),
        // more than the machine has threads are kept
        ("scene=slab3d150&workers=15", 16, Some(15)),
        ("scene=lobule2d&workers=0", 1, Some(0)),
        // as many as this machine has threads are kept as they were named: another has more
        ("scene=lobule2d&workers=7", 8, Some(7)),
        // none named: the machine's, which the link leaves out
        ("scene=lobule2d", 8, None),
    ] {
        let (h, worker) = started(link);
        assert_eq!(worker.cores(), cores, "{link}");
        assert_eq!(PageLink::read(&query(&h)).view.run.workers, kept, "{link}");
    }
    // a scene Studio does not know: said, and the 2D lobule shown
    let (mut h, ..) = Page::default().window("scene=liver");
    until_said(
        &mut h,
        "The link's scene=liver is not lobule2d, slab3d, slab3d150 or hcc, so the 2D lobule is \
         shown.",
    );
    settle(&mut h);
    assert_eq!(query(&h), "scene=lobule2d");
}

#[test]
fn a_run_on_one_core_is_kept_in_the_link() {
    let (mut h, _) = opens("scene=lobule2d");
    h.get_by_role_and_label(Role::ComboBox, "Cores").click();
    settle(&mut h);
    h.get_by_label("1").click();
    settle(&mut h);
    assert_eq!(query(&h), "scene=lobule2d&workers=0");
    // the page loaded again from its link runs on one core
    let (_, worker) = started(&query(&h));
    assert_eq!(worker.cores(), 1);
    // all the machine has is no choice, and the link says nothing of it
    h.get_by_role_and_label(Role::ComboBox, "Cores").click();
    settle(&mut h);
    h.get_by_label("8").click();
    settle(&mut h);
    assert_eq!(query(&h), "scene=lobule2d");
}

#[test]
fn the_lobule_runs_inputs_are_in_the_address_and_a_reload_restores_them() {
    let link = recorded("lobule2d-changed")["link"]
        .as_str()
        .unwrap()
        .to_owned();
    let (mut h, _) = opens(&link);
    assert_eq!(query(&h), link);
    // a step of a screen reader is a whole ring
    let step = |h: &mut Window, up: bool| {
        let rings = h.get_by_role_and_label(Role::SpinButton, "Rings");
        match up {
            true => rings.increment_accesskit(),
            false => rings.decrement_accesskit(),
        }
        h.step();
        settle(h);
        number(h, "Rings")
    };
    assert_eq!(step(&mut h, true), "3");
    assert_eq!(named(&h).rings, Some(3));
    step(&mut h, false);
    assert_eq!(step(&mut h, false), "1");
    // a slab's lobule is fixed: its duration is kept, the 2D lobule's inputs left out
    let link = "scene=slab3d&lobule.radius=250&lobule.minutes=90";
    let (mut h, ..) = Page::default().window(link);
    until_said(
        &mut h,
        "The link's lobule.radius is the 2D lobule's input (scene=lobule2d), so it is left out.",
    );
    settle(&mut h);
    assert_eq!(query(&h), "scene=slab3d&lobule.minutes=90");
    assert_eq!(number(&h, "Radius (µm)"), "300");
}

// --- an element's attributes --------------------------------------------------------------------

/// The element's attributes `pairs`, as its link.
fn attributes(pairs: &[(&str, &str)]) -> PageLink {
    let pairs = pairs.iter();
    PageLink::of_element(pairs.map(|(k, v)| ((*k).to_owned(), (*v).to_owned())))
}

#[test]
fn an_attribute_change_takes_only_the_inputs_it_changed_and_keeps_the_readers_edits() {
    let (mut h, _) = opens("scene=lobule2d&lobule.seed=7");
    // the reader's edits, not run yet: one the link holds, and one it does not
    types(&mut h, "Rings", "1");
    types(&mut h, "Interior size (µm)", "40.5");
    let mut shows = |pairs: &[(&str, &str)]| {
        assert!(h.state_mut().show_link(attributes(pairs)));
        settle(&mut h);
        assert_eq!(number(&h, "Interior size (µm)"), "40.5");
        let named = named(&h);
        (named.radius_um, named.rings, named.seed)
    };
    // another of Studio's attributes changed: the reader's edit is kept
    let same = [
        ("scene", "lobule2d"),
        ("lobule.seed", "7"),
        ("theme", "dark"),
    ];
    assert_eq!(shows(&same), (None, Some(1), Some(7)));
    // the radius changed: taken, the reader's rings kept
    let radius = [
        ("scene", "lobule2d"),
        ("lobule.seed", "7"),
        ("lobule.radius", "250"),
    ];
    assert_eq!(shows(&radius), (Some(250.0), Some(1), Some(7)));
    // an attribute taken away: its input back at the demo's
    let less = [("scene", "lobule2d"), ("lobule.radius", "250")];
    assert_eq!(shows(&less), (Some(250.0), Some(1), None));
}

#[test]
fn an_elements_changed_lobule_attributes_are_the_next_runs() {
    let (mut h, worker) = opens("scene=lobule2d");
    // the same scene, shown in place, its inputs taken
    let changed = attributes(&[
        ("scene", "lobule2d"),
        ("lobule.radius", "250"),
        ("lobule.minutes", "45"),
    ]);
    assert!(h.state_mut().show_link(changed));
    settle(&mut h);
    let asked = named(&h);
    assert_eq!((asked.radius_um, asked.minutes), (Some(250.0), Some(45)));
    run(&mut h);
    let sent = worker.sent();
    assert_eq!(sent.scene["mesh"]["lobule_radius_um"], 250);
    assert_eq!(sent.study["time"]["end"], 45 * 60);
}

#[test]
fn an_attribute_changed_during_a_run_is_the_next_runs_input() {
    let (mut h, worker) = started(LOBULE);
    // changed as the run goes: the run keeps its own, and so does the form
    assert!(h.state_mut().show_link(attributes(&[
        ("scene", "lobule2d"),
        ("lobule.minutes", "3"),
        ("lobule.radius", "250"),
    ])));
    h.step();
    h.step();
    assert_eq!(number(&h, "Radius (µm)"), "300");
    worker.all(1.0);
    assert_eq!(ended(&mut h), RunEnd::Done { seconds: 1.0 });
    settle(&mut h);
    assert_eq!(number(&h, "Radius (µm)"), "250");
    run(&mut h);
    assert_eq!(worker.started(), 2);
    assert_eq!(worker.sent().scene["mesh"]["lobule_radius_um"], 250);
}

#[test]
fn the_arrow_keys_step_a_whole_input_only_while_it_may_change() {
    let (mut h, _) = opens("scene=lobule2d");
    h.get_by_role_and_label(Role::SpinButton, "Rings").focus();
    settle(&mut h);
    for (key, rings) in [
        (Key::ArrowUp, "1"),
        (Key::ArrowUp, "2"),
        (Key::ArrowDown, "1"),
    ] {
        h.key_press(key);
        h.step();
        h.step();
        assert_eq!(number(&h, "Rings"), rings);
    }
    // a run starts with the field focused: the form is held, the keys step nothing
    settle(&mut h);
    build::palette(&mut h, "Run");
    until(&mut h, "the run", goes);
    h.key_press(Key::ArrowUp);
    h.step();
    h.step();
    assert_eq!(number(&h, "Rings"), "1", "a held form takes no key");
    // nor a screen reader's step
    h.get_by_role_and_label(Role::SpinButton, "Rings")
        .increment_accesskit();
    h.step();
    h.step();
    assert_eq!(number(&h, "Rings"), "1");
}

// --- the run ------------------------------------------------------------------------------------

#[test]
fn the_panel_runs_and_stops_a_fake_run_keeping_its_frames() {
    let (mut h, worker) = started(LOBULE);
    assert_says(&h, "Starting…");
    assert_eq!(worker.started(), 1);
    assert_eq!(worker.cores(), 8);
    worker.meshed();
    worker.frame(0, 3);
    written(&mut h, 1);
    assert_says(&h, "Running");
    assert_says(
        &h,
        "Meshed in 0.4 s: 24 triangles, the smallest angle 30.0°.",
    );
    assert_eq!(h.state().store_name(), Some("2D lobule"));

    // the time bar fills and follows the newest frame
    worker.frame(1, 3);
    written(&mut h, 2);
    until(&mut h, "the newest frame", |h| h.state().time() == 1);
    assert_says(&h, "2 of 4 times");
    assert_says(
        &h,
        "Cells\u{a0}0.2\u{a0}s · Transport\u{a0}0.4\u{a0}s · Total\u{a0}1.3\u{a0}s",
    );
    // the blood which flows in through the portal veins, over the lobule's thickness in 2D
    assert_says(&h, "Portal inflow 5\u{202f}950\u{a0}µm²/s");
    assert_says(&h, "8 cores");
    // scrubbed back, it stays where it was put
    h.state_mut().set_time(0);
    worker.frame(2, 3);
    written(&mut h, 3);
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(h.state().time(), 0, "a view scrubbed back stays");

    // Stop ends the worker and keeps the computed times
    click(&mut h, "Stop");
    assert_eq!(worker.stops(), 1);
    assert_eq!(ended(&mut h), RunEnd::Stopped);
    settle(&mut h);
    assert_says(&h, "Stopped at 120 of 180 s");
    assert_says(&h, "3 of 4 times");
    assert_eq!(h.state().times_written(), Some(3));
    assert_eq!(h.state().store_name(), Some("2D lobule"));
    // a new run may start
    assert_eq!(off(&h), None);
}

#[test]
fn a_run_stopped_between_messages_keeps_its_frames() {
    // stopped between an output time's progress and its chunks: the panel claims no more than the
    // store holds. Stopped between those and how far it is written: the store holds that time, and
    // the panel says so.
    let first = "Cells\u{a0}0.1\u{a0}s · Transport\u{a0}0.2\u{a0}s · Total\u{a0}0.9\u{a0}s";
    let second = "Cells\u{a0}0.2\u{a0}s · Transport\u{a0}0.4\u{a0}s · Total\u{a0}1.3\u{a0}s";
    for (parts, times, at, last) in [(1, 1, "0", first), (2, 2, "60", second)] {
        let (mut h, worker) = started(LOBULE);
        worker.meshed();
        worker.frame(0, 3);
        until_said(&mut h, first);
        worker.frame(1, parts);
        taken(&mut h, &worker);
        // (of an output time that is not told written nothing is said)
        assert_says(&h, first);
        click(&mut h, "Stop");
        ended(&mut h);
        settle(&mut h);
        assert_eq!(h.state().times_written(), Some(times));
        assert_says(&h, &format!("Stopped at {at} of 180 s"));
        assert_says(&h, &format!("{times} of 4 times"));
        assert_says(&h, last);
    }
    // stopped while voxstrata loads: the run is cancelled, nothing opens
    let (mut h, worker) = started(LOBULE);
    click(&mut h, "Stop");
    ended(&mut h);
    settle(&mut h);
    assert_eq!(worker.stops(), 1);
    assert_says(&h, "Stopped before its first time");
    assert_eq!(h.state().times_written(), None);
    // and once it is meshed, before the first time
    run(&mut h);
    worker.meshed();
    until_said(&mut h, "Meshed in 0.4 s");
    click(&mut h, "Stop");
    ended(&mut h);
    settle(&mut h);
    assert_says(&h, "Stopped before its first time");
    assert_eq!(h.state().times_written(), None);
}

#[test]
fn an_error_of_the_engine_shows_and_a_new_run_works() {
    const ALONE: &str = "1 core: the link turns cross-origin isolation off (coi=0)";
    let page = Page {
        isolation: Isolation::found(false, "off"),
        ..Page::default()
    };
    let (mut h, worker, _) = page.opens(LOBULE);
    // without isolation the run is on one core, and says why
    assert_says(&h, ALONE);
    run(&mut h);
    assert_eq!(worker.cores(), 1);
    let why = "the central vein (radius 200 um) and the portal veins (radius 150 um) would touch";
    let fails = || {
        worker.post(RunEvent::State(RunState::Meshing));
        let message = why.to_owned();
        worker.post(RunEvent::Ended(RunEnd::Failed { message, at: None }));
    };
    fails();
    ended(&mut h);
    settle(&mut h);
    assert_says(&h, "Failed");
    assert_says(&h, why);
    assert_eq!(h.state().times_written(), None);

    // a new run after the error works
    run(&mut h);
    worker.all(2.1);
    ended(&mut h);
    written(&mut h, 4);
    settle(&mut h);
    assert_says(&h, "Done in 2.1 s");
    assert_says(&h, "4 of 4 times");
    assert_eq!(h.state().time(), 3, "the newest frame shown");
    // the run on one core still says why
    assert_says(&h, ALONE);
}

#[test]
fn a_page_not_isolated_says_why_its_run_is_on_one_core() {
    for (found, why) in [
        ("off", "the link turns cross-origin isolation off (coi=0)"),
        (
            "unsupported",
            "this browser cannot isolate the page (it has no service workers)",
        ),
        (
            "element",
            "the page this view is in is not cross-origin isolated",
        ),
        (
            "failed",
            "the page could not be isolated (its service worker did not start); reload to try \
             again",
        ),
    ] {
        let isolation = Isolation::found(false, found);
        assert_eq!(isolation.why.as_deref(), Some(why));
        let page = Page {
            isolation,
            ..Page::default()
        };
        let (h, ..) = page.opens("scene=lobule2d");
        assert_says(&h, &format!("1 core: {why}"));
    }
    assert_eq!(Isolation::found(true, "isolated").why, None);
}

#[test]
fn a_run_which_would_keep_more_than_the_page_holds_is_refused() {
    let page = Page {
        keep_bytes: 1000,
        ..Page::default()
    };
    // the run keeps 4 output times of 320 bytes
    let (mut h, worker, _) = page.opens(LOBULE);
    run(&mut h);
    worker.meshed();
    let RunEnd::Failed { message, .. } = ended(&mut h) else {
        panic!("it is refused");
    };
    settle(&mut h);
    assert!(message.contains("The run would keep 1.2 KiB"), "{message}");
    let less = "Give a shorter duration, fewer rings or a coarser mesh.";
    assert!(message.contains(less), "{message}");
    assert_says(&h, &message);
    assert_eq!(worker.stops(), 1, "its worker ends");
    assert_eq!(h.state().times_written(), None, "nothing of it opens");
    // with less to keep, a new run works
    types(&mut h, "Duration (min)", "2");
    run(&mut h);
    worker.post(RunEvent::Meshed(worker.mesh(2)));
    until(&mut h, "its mesh", |h| says(h, "Meshed in 0.4 s"));
    assert!(goes(&h));
}

/// The form of a slab holds its lobule and its mesh: a refusal names what can be changed there.
#[test]
fn a_slab_which_would_keep_more_than_the_page_holds_says_what_to_change() {
    for (link, less) in [
        ("scene=slab3d", "of a run. Give a shorter duration."),
        (
            "scene=slab3d150",
            "of a run. Take the 75 µm slab, or give a shorter duration.",
        ),
    ] {
        let page = Page {
            keep_bytes: 1000,
            ..Page::default()
        };
        let (mut h, worker, _) = page.opens(link);
        run(&mut h);
        worker.post(RunEvent::Meshed(worker.mesh(3)));
        let RunEnd::Failed { message, .. } = ended(&mut h) else {
            panic!("{link}: it is refused");
        };
        settle(&mut h);
        assert!(message.contains(less), "{message}");
        assert!(!message.contains("coarser"), "{message}");
        assert_says(&h, &message);
        assert_eq!(worker.stops(), 1, "its worker ends");
        // and there it is changed
        types(&mut h, "Duration (min)", "1");
        run(&mut h);
        worker.post(RunEvent::Meshed(worker.mesh(3)));
        until_said(&mut h, "Meshed in 0.4 s");
        assert!(goes(&h), "{link}");
    }
}

/// Whatever ends a run that goes in the page ends its worker, once. A run that its worker ends (done,
/// failed, its worker gone) is ended by the page's runner, of which `cargo xtask web-e2e` counts the
/// workers.
#[test]
fn a_run_that_the_window_ends_ends_its_worker() {
    type End = fn(&mut Window, &Worker);
    type Is = fn(&RunEnd) -> bool;
    let ends: [(&str, End, Is); 3] = [
        (
            "stopped",
            |h, _| click(h, "Stop"),
            |end| matches!(end, RunEnd::Stopped),
        ),
        (
            "failed",
            |_, worker| {
                let bytes_per_time = u64::MAX;
                worker.post(RunEvent::Meshed(Meshed {
                    bytes_per_time,
                    ..worker.mesh(2)
                }));
            },
            |end| matches!(end, RunEnd::Failed { .. }),
        ),
        (
            "broken",
            |_, worker| {
                worker.meshed();
                worker.post(RunEvent::Written(3));
            },
            |end| matches!(end, RunEnd::Broken(_)),
        ),
    ];
    for (name, end, is_so) in ends {
        let (mut h, worker) = started(LOBULE);
        assert_eq!(worker.stops(), 0, "{name}");
        end(&mut h, &worker);
        let ended = ended(&mut h);
        assert!(is_so(&ended), "{name}: {ended:?}");
        settle(&mut h);
        assert_eq!(worker.stops(), 1, "{name}");
    }
}

#[test]
fn a_store_of_a_run_which_cannot_be_opened_is_said() {
    let (mut h, worker) = started(LOBULE);
    worker.post(RunEvent::Meshed(worker.mesh(2)));
    worker.post(RunEvent::Chunks(vec![(
        "zarr.json".to_owned(),
        b"{ not a store".to_vec(),
    )]));
    ended(&mut h);
    settle(&mut h);
    assert_says(&h, "it sent metadata that do not read");
    assert_says(&h, "Run it again");
    assert_eq!(worker.stops(), 1);
    assert_eq!(off(&h), None);
}

#[test]
fn a_worker_on_one_core_says_why() {
    let why = "the kernel workers did not start; Run tries them again";
    let (mut h, worker) = started(LOBULE);
    worker.post(RunEvent::Meshed(Meshed {
        mode: Mode {
            cores: 1,
            why: Some(why.to_owned()),
        },
        ..worker.mesh(2)
    }));
    until_said(&mut h, &format!("1 core: {why}"));
}

#[test]
fn a_run_failing_after_its_frames_keeps_them_and_a_new_run_works() {
    let (mut h, worker) = started(LOBULE);
    worker.meshed();
    worker.frame(0, 3);
    worker.frame(1, 3);
    let message = "the linear solve did not converge".to_owned();
    worker.post(RunEvent::Ended(RunEnd::Failed { message, at: None }));
    ended(&mut h);
    written(&mut h, 2);
    settle(&mut h);
    assert_says(&h, "the linear solve did not converge");
    assert_says(&h, "2 of 4 times");
    assert_eq!(h.state().times_written(), Some(2));
    assert_eq!(h.state().store_name(), Some("2D lobule"));
    // a new run works, its store in place of the last
    run(&mut h);
    worker.meshed();
    worker.frame(0, 3);
    written(&mut h, 1);
    assert_says(&h, "1 of 4 times");
}

/// A 3D run says so of its mesh and of what flows in.
#[test]
fn a_slab_tells_its_tetrahedra() {
    let (mut h, worker) = started("scene=slab3d&lobule.minutes=3");
    let mesh = Meshed {
        elements: 32_035,
        ..worker.mesh(3)
    };
    worker.post(RunEvent::Meshed(mesh));
    until_said(
        &mut h,
        "Meshed in 0.4 s: 32,035 tetrahedra, the smallest dihedral angle 30.0°.",
    );
    worker.post(RunEvent::Chunks(worker.chunks(0)));
    worker.frame(0, 3);
    until_said(&mut h, "Portal inflow 5\u{202f}950\u{a0}µm³/s");
    // (a page builds no mesh)
    written(&mut h, 1);
    until_said(&mut h, "Show the scene over the result");
    assert!(!says(&h, "Build the mesh to see them"));
}

/// The link's view is that of its first run; the next run opens in the view of the one before.
#[test]
fn a_runs_store_opens_in_the_view_of_the_link() {
    let link = format!("{LOBULE}&p1.var=P&p1.cmap=magma");
    let (mut h, worker) = opens(&link);
    assert!(query(&h).contains("p1.var=P"), "{}", query(&h));
    run(&mut h);
    worker.all(1.0);
    ended(&mut h);
    written(&mut h, 4);
    settle(&mut h);
    let shown = PageLink::read(&query(&h)).view;
    assert_eq!(shown.panels[0].variable, "P");
    let settings = shown.panels[0].settings.clone();
    assert_eq!(
        settings,
        PageLink::read(&link).view.panels[0].settings,
        "{}",
        query(&h)
    );
    run(&mut h);
    worker.all(1.0);
    ended(&mut h);
    written(&mut h, 4);
    settle(&mut h);
    let again = PageLink::read(&query(&h)).view;
    assert_eq!(again.panels[0].variable, "P");
    assert_eq!(again.panels[0].settings, settings);
    assert_eq!(named(&h).minutes, Some(3));
}

/// Goes from the study to the views of its result, over the whole window.
fn views(h: &mut Window) {
    h.get_by_role_and_label(Role::Tab, "View").click();
    settle_views(h);
}

/// Step until the views drew what they asked for (a run going on asks for frames all along).
fn settle_views(h: &mut Window) {
    common::arrive(h);
    common::arrive(h);
}

#[test]
fn a_time_past_what_the_run_wrote_says_so_and_draws_no_value() {
    let (mut h, worker) = started(LOBULE);
    worker.meshed();
    worker.frame(0, 3);
    written(&mut h, 1);
    // while the run writes: the time written draws its values
    views(&mut h);
    let (shown, hidden) = with_and_without(&mut h);
    assert!(
        differ(&shown, &hidden) > 1000,
        "the values of the time written"
    );
    // a time not written yet: said, and nothing of it drawn (no NaN as a colour)
    h.state_mut().set_time(2);
    settle_views(&mut h);
    let unwritten = |h: &Window| {
        let notes = h.state().notes();
        notes.iter().any(|n| n == "Not written at this time.")
    };
    assert!(unwritten(&h), "{:?}", h.state().notes());
    let (shown, hidden) = with_and_without(&mut h);
    assert_eq!(differ(&shown, &hidden), 0, "nothing of a time not written");
    assert!(goes(&h));
    // written since, the same time draws its values
    worker.frame(1, 3);
    worker.frame(2, 3);
    written(&mut h, 3);
    h.state_mut().set_time(2);
    settle_views(&mut h);
    assert!(!unwritten(&h), "{:?}", h.state().notes());
    let (shown, hidden) = with_and_without(&mut h);
    assert!(differ(&shown, &hidden) > 1000, "the values once written");
}

/// The panel's picture with its values shown and hidden (Show mesh).
fn with_and_without(h: &mut Window) -> (image::RgbaImage, image::RgbaImage) {
    let shown = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_label("Show mesh").click();
    settle_views(h);
    let hidden = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_label("Show mesh").click();
    settle_views(h);
    (shown, hidden)
}

/// The pixels of `a` and `b` that differ.
fn differ(a: &image::RgbaImage, b: &image::RgbaImage) -> usize {
    assert_eq!(a.dimensions(), b.dimensions());
    a.pixels().zip(b.pixels()).filter(|(p, q)| p != q).count()
}

/// Where the window's totals pane is (the page's CSS pixels).
fn totals_pane(h: &Window) -> serde_json::Value {
    h.state().report()["places"]["totals"].clone()
}

#[test]
fn a_runs_totals_show_amounts_and_inflow_and_keep_their_size() {
    let (mut h, worker) = started(LOBULE);
    worker.meshed();
    worker.frame(0, 3);
    written(&mut h, 1);
    views(&mut h);
    let before = totals_pane(&h);
    assert!(before.is_array(), "the totals pane: {before}");
    until(&mut h, "the totals read", |h| {
        !h.state().totals_shown().is_empty()
    });
    settle_views(&mut h);
    assert_eq!(
        totals_pane(&h),
        before,
        "the totals pane keeps its size as they are read"
    );
    assert!(
        says(&h, "E S in through portal_wall: –"),
        "a dash where a rate has no value yet"
    );
    worker.frame(1, 3);
    written(&mut h, 2);
    until(&mut h, "the totals read", |h| {
        !h.state().totals_shown().is_empty()
    });
    settle_views(&mut h);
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
        settle_views(&mut h);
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
        let [spans, frame] = [axis.x_range(), lanes[0].frame.x_range()];
        // (each is laid out on whole pixels of its own)
        let apart = (spans.min - frame.min)
            .abs()
            .max((spans.max - frame.max).abs());
        assert!(
            apart < 0.5,
            "at {size:?} the time axis spans the lanes' frames: {spans:?} {frame:?}"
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
    settle_views(&mut h);
    // in mol with an SI prefix (2D: per um of the lobule's thickness)
    assert!(
        h.query_all_by_label_contains("fmol/µm").next().is_some(),
        "an amount in fmol/µm"
    );
    // taken up by the cells: less than nothing
    assert!(
        says(&h, "C S from the cells: \u{2212}1.00\u{a0}pmol/µm"),
        "what the cells took up"
    );
}

#[test]
fn the_totals_legend_goes_under_the_lanes_where_the_pane_is_too_narrow_for_both() {
    let (mut h, worker) = started(LOBULE);
    worker.meshed();
    worker.frame(0, 3);
    worker.frame(1, 3);
    written(&mut h, 2);
    until(&mut h, "the totals read", |h| {
        !h.state().totals_shown().is_empty()
    });
    views(&mut h);
    for (width, beside) in [(1280.0, true), (390.0, false)] {
        h.set_size(egui::vec2(width, 844.0));
        settle_views(&mut h);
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

// --- pictures -----------------------------------------------------------------------------------

/// Each picture is of the state it is named after, which is asserted before it is taken.
#[test]
fn the_demo_in_pictures() {
    const TOLD: &str = "The link does not hold every change made here.";
    let mut results = SnapshotResults::new();
    let mut picture = |h: &mut Window, name: &str, theme: &str, shows: &[&str]| {
        settle(h);
        for part in shows {
            assert_says(h, part);
        }
        build::snapshot(h, &mut results, &format!("lobule_{name}{theme}"));
    };
    for theme in ["dark", "light"] {
        let link = format!("{LOBULE}&theme={theme}");
        let (mut h, worker) = opens(&link);
        let rest = ["Radius (µm)", "Nothing was run yet", "No errors"];
        picture(&mut h, "", theme, &rest);
        assert!(!says(&h, TOLD));
        run(&mut h);
        worker.all(2.0);
        ended(&mut h);
        written(&mut h, 4);
        let total = "Total\u{a0}2.1\u{a0}s";
        picture(
            &mut h,
            "done_",
            theme,
            &["Done in", total, "Totals over time"],
        );
        // the notice and what is wrong with an input
        h.state_mut()
            .edit_study(change(Part::Study, "/fields/0/diffusion", json!(500)));
        types(&mut h, "Wall size (µm)", "0");
        assert_eq!(number(&h, "Wall size (µm)"), "0");
        let builder = h.state().builder().unwrap();
        let wrong = &builder.current().unwrap().messages;
        let wrong = wrong.iter().find(|m| m.at.pointer == "/mesh/size/wall_um");
        let wrong = wrong.expect("the size of nothing is wrong").text.clone();
        let of_run = "The result is of the study as it was at Run.";
        picture(&mut h, "told_", theme, &[TOLD, &wrong, "1 error", of_run]);
        let (mut h, _) = opens(&format!("scene=slab3d&theme={theme}"));
        picture(&mut h, "slab_", theme, &["32,035 tetrahedra", "No errors"]);
        let (mut h, _) = opens(&format!("theme={theme}"));
        picture(&mut h, "start_", theme, &["Demos", "3D slab 75 µm"]);
        let page = Page {
            size: [480.0, 860.0],
            ..Page::default()
        };
        let (mut h, worker, _) = page.opens(&format!("scene=lobule2d&theme={theme}"));
        picture(&mut h, "narrow_", theme, &["Radius (µm)"]);
        // (as it goes, with Stop in the bar)
        run(&mut h);
        worker.meshed();
        worker.frame(0, 3);
        written(&mut h, 1);
        settle_views(&mut h);
        assert!(goes(&h));
        picture(
            &mut h,
            "narrow_going_",
            theme,
            &["Stop", "Totals over time"],
        );
    }
    build::compare(results);
}

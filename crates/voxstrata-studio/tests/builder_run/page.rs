//! A study run in the page's own engine: what the window lets through, what it sends, and what it
//! takes from a worker that may tell anything. The runner is a fake; the engine itself runs in
//! `cargo xtask web-e2e`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use egui_kittest::kittest::Queryable;
use serde_json::json;
use voxstrata_compute::run::browser::{
    Broken, Isolation, KEEP_BYTES, Meshed, Mode, VoxelFrame, VoxelPlan, VoxelSetup, voxel_plan,
};
use voxstrata_compute::run::{BrowserOptions, StoreAt};
use voxstrata_devhost::{Served, serve};
use voxstrata_io::testing::Result4Builder;
use voxstrata_studio::builder::draft::{Draft, Drafts, Unfit};
use voxstrata_studio::builder::gather::{Entry, Room, Shelf, Unread};
use voxstrata_studio::{PageRuns, PageStudies};

use super::*;

/// Folders of a page that has none.
struct Nowhere;

impl Shelf for Nowhere {
    fn read<'a>(
        &'a self,
        _: &'a str,
        _: Room<'a>,
    ) -> voxstrata_data::BoxFuture<'a, Result<voxstrata_studio::zip::Part, Unread>> {
        Box::pin(std::future::ready(Err(Unread::Missing)))
    }

    fn list<'a>(
        &'a self,
        _: &'a str,
    ) -> voxstrata_data::BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>> {
        Box::pin(std::future::ready(Err(Unread::Missing)))
    }
}

type Files = Arc<Mutex<VecDeque<(String, Vec<u8>)>>>;

/// A draft: its number and its bytes.
type Drafted = (u64, Vec<u8>);

/// The one draft a page keeps.
#[derive(Clone, Default)]
struct OneDraft(Arc<Mutex<Option<Drafted>>>);

impl Drafts for OneDraft {
    fn put(&self, draft: Draft) -> voxstrata_data::BoxFuture<'static, Result<(), String>> {
        assert!(draft.is_whole());
        *self.0.lock().unwrap() = Some((draft.id, draft.parts().concat()));
        Box::pin(std::future::ready(Ok(())))
    }

    fn newest(
        &self,
        skip: Vec<u64>,
    ) -> voxstrata_data::BoxFuture<'static, Result<Option<Draft>, Unfit>> {
        let kept = self.0.lock().unwrap().clone();
        let kept = kept.filter(|(id, _)| !skip.contains(id));
        let kept = kept.map(|(_, bytes)| Draft::read(&bytes).unwrap());
        Box::pin(std::future::ready(Ok(kept)))
    }

    fn clear(&self, id: u64) -> voxstrata_data::BoxFuture<'static, Result<(), String>> {
        self.0.lock().unwrap().take_if(|(of, _)| *of == id);
        Box::pin(std::future::ready(Ok(())))
    }

    fn note(&self, _: &Draft) -> bool {
        false
    }
}

/// A page whose studies are those of the cases of the browser, served.
struct Page {
    host: Served,
    _root: tempfile::TempDir,
    kept: Kept,
    /// The files that are chosen, one after another.
    picks: Files,
    /// Held while the file chosen is being read.
    reads: Arc<Mutex<()>>,
    /// The archives that are chosen, and those that were saved.
    archives: Files,
    saved: Files,
    draft: OneDraft,
    keep_bytes: u64,
    size: [f32; 2],
}

fn cases() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../voxstrata-compute/tests/browser_cases")
}

fn page() -> Page {
    let root = tempfile::tempdir().unwrap();
    for case in std::fs::read_dir(cases()).unwrap() {
        let case = case.unwrap();
        let to = root.path().join(case.file_name());
        std::fs::create_dir(&to).unwrap();
        for file in std::fs::read_dir(case.path()).unwrap() {
            let file = file.unwrap();
            std::fs::copy(file.path(), to.join(file.file_name())).unwrap();
        }
    }
    Page {
        host: serve(root.path().to_owned(), 0).unwrap(),
        _root: root,
        kept: Kept::default(),
        picks: Files::default(),
        reads: Arc::default(),
        archives: Files::default(),
        saved: Files::default(),
        draft: OneDraft::default(),
        keep_bytes: KEEP_BYTES,
        size: [1440.0, 900.0],
    }
}

impl Page {
    /// The window of the case `name`, checked.
    fn opens(&self, name: &str) -> Window {
        let mut h = self.window();
        self.open(&mut h, name);
        h
    }

    /// The window, with no study.
    fn window(&self) -> Window {
        let (archives, saved) = (self.archives.clone(), self.saved.clone());
        let draft = self.draft.clone();
        let (kept, picks) = (self.kept.clone(), self.picks.clone());
        let reads = self.reads.clone();
        let keep_bytes = self.keep_bytes;
        let mut h = harness(self.size, move |cc| {
            let studies = PageStudies {
                pick_archive: Box::new(move || {
                    let picked = archives.lock().unwrap().pop_front().map(Ok);
                    Box::pin(std::future::ready(picked))
                }),
                folder: Box::new(|_| Arc::new(Nowhere)),
                save_archive: Arc::new(move |name, parts| {
                    saved.lock().unwrap().push_back((name, parts.concat()));
                    Box::pin(std::future::ready(Ok(())))
                }),
                drafts: Some(Rc::new(draft)),
                when: |_| String::new(),
            };
            let runs = PageRuns {
                make: Box::new(move |_| Box::new(kept)),
                threads: 8,
                keep_bytes,
                pick_mesh: Box::new(move || {
                    let picked = picks.lock().unwrap().pop_front().map(Ok);
                    let reads = reads.clone();
                    Box::pin(async move {
                        drop(reads.lock());
                        picked
                    })
                }),
            };
            let app = StudioApp::start(cc, None).unwrap();
            app.with_page_studies(studies).with_page_runs(runs)
        });
        settle(&mut h);
        h
    }

    fn open(&self, h: &mut Window, name: &str) {
        let address = self.host.url(&format!("/{name}/study.json"));
        h.state_mut().open_study_at(&address);
        until(h, "the study", |h| {
            let open = h.state().builder();
            open.is_some_and(
                |b| matches!(&b.place, Place::Memory { address: Some(at), .. } if *at == address),
            )
        });
        until(h, "its check", |h| checked(h).is_some());
        settle(h);
    }

    fn supplies(&self, name: &str, bytes: &[u8]) {
        let mut picks = self.picks.lock().unwrap();
        picks.push_back((name.to_owned(), bytes.to_vec()));
    }

    /// What the last run was sent.
    fn sent(&self) -> RunRequest {
        self.kept.started().pop().expect("a run was started")
    }
}

fn told(h: &mut Window, page: &Page, events: impl IntoIterator<Item = RunEvent>) {
    events.into_iter().for_each(|event| page.kept.tell(event));
    settle(h);
}

fn state(h: &Window) -> Phase {
    h.state().study_run().unwrap().state.clone()
}

/// How the run ended, in words, once the runner said that it did.
fn broke(h: &mut Window, page: &Page) -> String {
    assert_eq!(page.kept.0.borrow().stops, 1, "it is stopped");
    told(h, page, [RunEvent::Ended(RunEnd::Stopped)]);
    match state(h) {
        Phase::Ended(RunEnd::Broken(Broken::Worker(why))) => why,
        other => panic!("{other:?}"),
    }
}

fn mode(cores: u32) -> Mode {
    Mode { cores, why: None }
}

fn setup(plan: &Arc<VoxelPlan>) -> RunEvent {
    RunEvent::VoxelSetup(Box::new(VoxelSetup {
        plan: plan.clone(),
        times: plan.times.clone(),
        memory_bytes: 1 << 24,
        grouped_cells: 7,
        engine: json!({}),
        resolved: json!({"time": {}}),
        loaded_s: 0.1,
        seconds: 0.2,
        mode: mode(8),
    }))
}

fn frame(plan: &VoxelPlan, index: u32, voxels: usize) -> VoxelFrame {
    VoxelFrame {
        index,
        time_s: plan.times[index as usize],
        images: vec![vec![index as f32 + 0.5; voxels]; plan.images.len()],
        lineage: vec![vec![3; voxels]; plan.lineage.len()],
        events: json!([]),
        balance: json!(null),
        memory_bytes: 1 << 24,
        simulation_s: 0.5,
        seconds: 0.6,
        mode: mode(8),
    }
}

fn a_frame(frame: VoxelFrame) -> RunEvent {
    RunEvent::VoxelFrame(Box::new(frame))
}

/// The voxels of the scene of `request`.
fn voxels(request: &RunRequest) -> usize {
    let grid = voxstrata_compute::run::browser::grid(&request.scene).unwrap();
    grid.dims.iter().product()
}

/// The case `avascular` started and planned: its plan.
fn planned(h: &mut Window, page: &Page) -> Arc<VoxelPlan> {
    run(h);
    settle(h);
    let plan = Arc::new(voxel_plan(&page.sent()).unwrap());
    told(h, page, [RunEvent::Planned(plan.clone())]);
    plan
}

/// The keys of a store of triangles with its first `written` times of `times`.
fn triangles(times: &[f64], written: u32) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let key = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned();
                out.push((key, std::fs::read(&path).unwrap()));
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    Result4Builder::squares([6, 4], 10.0, times)
        .field("D", |t, [x, ..]| f64::from(t) + x / 60.0)
        .written(written)
        .write(dir.path());
    let mut out = Vec::new();
    walk(dir.path(), dir.path(), &mut out);
    // (the worker packs nothing)
    for (key, bytes) in &mut out {
        if key.contains("/c/") {
            let mut from = ruzstd::decoding::StreamingDecoder::new(&bytes[..]).unwrap();
            let mut plain = Vec::new();
            std::io::Read::read_to_end(&mut from, &mut plain).unwrap();
            *bytes = plain;
        } else {
            let mut meta: Value = serde_json::from_slice(bytes).unwrap();
            if let Some(codecs) = meta["codecs"].as_array_mut() {
                codecs.truncate(1);
            }
            *bytes = meta.to_string().into_bytes();
        }
    }
    // (the metadata come first)
    out.sort_by_key(|(key, _)| key.contains("/c/"));
    out
}

fn meshed(times: u32, bytes_per_time: u64) -> RunEvent {
    RunEvent::Meshed(Meshed {
        elements: 48,
        dimension: 2,
        quality_deg: 45.0,
        seconds: 0.1,
        bytes_per_time,
        times,
        mode: mode(8),
    })
}

#[test]
fn a_planned_run_waits_until_it_may_proceed() {
    let page = page();
    let mut h = page.opens("avascular");
    run(&mut h);
    settle(&mut h);
    // what is sent is what the page holds
    let sent = page.sent();
    assert_eq!(sent.study["scene"], "scene.json");
    assert_eq!(sent.study["voxel"]["cell_outputs"], json!(["alive"]));
    let cells = std::fs::read(cases().join("avascular/cells.xml")).unwrap();
    let files: Vec<_> = sent.files.iter().map(|f| (&*f.path, &*f.bytes)).collect();
    assert_eq!(files, [("cells.xml", &*cells)]);
    let TargetOptions::Browser(options) = sent.options else {
        panic!("{:?}", sent.options);
    };
    assert_eq!(
        options,
        BrowserOptions {
            workers: 7,
            memory_pages: None
        }
    );
    wait(&mut h);
    assert_eq!(page.kept.proceeds(), 0, "it told no plan yet");

    // it goes on once it told its plan, and once only
    let plan = Arc::new(voxel_plan(&sent).unwrap());
    told(&mut h, &page, [RunEvent::Planned(plan.clone())]);
    wait(&mut h);
    assert_eq!(page.kept.proceeds(), 1);
    let n = voxels(&sent);
    let last = plan.times.len() as u32;
    told(
        &mut h,
        &page,
        [
            RunEvent::State(RunState::SettingUp),
            setup(&plan),
            RunEvent::State(RunState::Running),
        ],
    );
    assert_says(&h, "8 cores");
    told(&mut h, &page, [a_frame(frame(&plan, 0, n))]);
    until(&mut h, "its store", |h| {
        h.state().times_written() == Some(1)
    });
    assert_says(&h, "1 of 3 times");
    let run_of = h.state().study_run().unwrap();
    assert!(
        matches!(run_of.store, Some(StoreAt::Page(_))),
        "{:?}",
        run_of.store
    );
    told(
        &mut h,
        &page,
        (1..last).map(|t| a_frame(frame(&plan, t, n))),
    );
    until(&mut h, "all times", |h| {
        h.state().times_written() == Some(last)
    });
    told(
        &mut h,
        &page,
        [RunEvent::Ended(RunEnd::Done { seconds: 2.0 })],
    );
    assert_says(&h, "Done in 2 s");

    // one whose study is closed as it told its plan is stopped, and never goes on
    run(&mut h);
    settle(&mut h);
    assert_eq!(page.kept.started().len(), 2);
    let address = page.host.url("/lobule/study.json");
    h.state_mut().open_study_at(&address);
    until(&mut h, "another study", |h| {
        h.state().builder().unwrap().doc.value(Part::Scene)["mesh"]["format"] == "lobules"
    });
    told(&mut h, &page, [RunEvent::Planned(plan)]);
    wait(&mut h);
    let runs = page.kept.0.borrow();
    assert_eq!((runs.proceeds, runs.stops), (1, 1));
}

#[test]
fn a_study_the_browser_does_not_run_is_refused_with_every_reason() {
    let page = page();
    let mut h = page.opens("two_species");
    let why = run_is_on(&h).unwrap_err();
    assert!(
        why.contains("in the browser") || why.contains("The browser"),
        "{why}"
    );
    let refused = [
        "The browser runs one field in a box without vessels, and this study has 2: keep one.",
        "The browser runs one species linked to a field",
    ];
    for reason in refused {
        assert_says(&h, reason);
    }
    assert_says(&h, "Studio on this machine runs it.");
    // a reason leads to its field
    click_reason(&mut h, refused[1]);
    let selected = h.state().builder().unwrap().selected.clone();
    assert_eq!(selected, At::new(Part::Study, "/cells"));
    assert!(page.kept.started().is_empty());
}

fn click_reason(h: &mut Window, part: &str) {
    h.get_by(|node| node.label().is_some_and(|l| l.contains(part)))
        .click();
    settle(h);
}

#[test]
fn a_run_past_what_the_page_keeps_is_not_started_or_stopped_at_its_mesh() {
    let mut page = page();
    page.keep_bytes = 4096;
    let h = page.opens("avascular");
    let why = run_is_on(&h).unwrap_err();
    assert!(why.contains("Give fewer output times"), "{why}");
    drop(h);

    // the size of a mesh is known once it is made
    let mut h = page.opens("lobule");
    run(&mut h);
    settle(&mut h);
    told(
        &mut h,
        &page,
        [RunEvent::State(RunState::Meshing), meshed(4, 1025)],
    );
    assert_eq!(page.kept.0.borrow().stops, 1);
    told(&mut h, &page, [RunEvent::Ended(RunEnd::Stopped)]);
    let Phase::Ended(RunEnd::Failed { message, at }) = state(&h) else {
        panic!("{:?}", state(&h));
    };
    assert!(
        message.contains("4.0 KiB") && message.contains("fewer output times"),
        "{message}"
    );
    assert_eq!(at, Some(At::new(Part::Study, "/time/outputs")));
    // a number no memory holds is no small one
    run(&mut h);
    settle(&mut h);
    told(&mut h, &page, [meshed(4, u64::MAX / 2)]);
    assert_eq!(page.kept.0.borrow().stops, 2);
}

#[test]
fn a_lobule_fills_as_its_times_come() {
    let page = page();
    let mut h = page.opens("lobule");
    run(&mut h);
    settle(&mut h);
    assert!(page.sent().files.iter().any(|f| f.path == "cells.xml"));
    let times = [0.0, 10.0, 20.0, 30.0];
    told(
        &mut h,
        &page,
        [
            meshed(4, 1000),
            RunEvent::Chunks(triangles(&times, 0)),
            RunEvent::Written(0),
        ],
    );
    assert_eq!(h.state().times_written(), None, "it holds no time yet");
    told(
        &mut h,
        &page,
        [RunEvent::Chunks(triangles(&times, 1)), RunEvent::Written(1)],
    );
    until(&mut h, "its store", |h| {
        h.state().times_written() == Some(1)
    });
    for written in 2..=4 {
        told(
            &mut h,
            &page,
            [
                RunEvent::Chunks(triangles(&times, written)),
                RunEvent::Written(written),
            ],
        );
        until(&mut h, "the next time", |h| {
            h.state().times_written() == Some(written)
        });
    }
    // a stop keeps what is there
    click(&mut h, "Stop");
    told(&mut h, &page, [RunEvent::Ended(RunEnd::Stopped)]);
    assert_says(&h, "Stopped at 30 of 30 s");
    assert_eq!(h.state().times_written(), Some(4));
    // and it is downloaded as a store
    click(&mut h, "Download the result");
    let saved = page.kept.0.borrow().saved.clone();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].0, "lobule-result.zip");
    let names = String::from_utf8_lossy(&saved[0].1).contains("result.zarr/zarr.json");
    assert!(names);
}

#[test]
fn what_a_worker_tells_is_held_against_the_plan() {
    type Bad = fn(&Arc<VoxelPlan>, usize) -> Vec<RunEvent>;
    let bad: [(&str, Bad); 8] = [
        ("a frame before the setup", |plan, n| {
            vec![a_frame(frame(plan, 0, n))]
        }),
        ("other times", |plan, _| {
            let mut other = VoxelPlan::clone(plan);
            other.times.pop();
            let RunEvent::VoxelSetup(mut setup) = setup(plan) else {
                unreachable!()
            };
            setup.times = other.times;
            vec![RunEvent::VoxelSetup(setup)]
        }),
        ("a short image", |plan, n| {
            vec![setup(plan), a_frame(frame(plan, 0, n - 1))]
        }),
        ("a long image", |plan, n| {
            vec![setup(plan), a_frame(frame(plan, 0, n + 1))]
        }),
        ("a time left out", |plan, n| {
            vec![setup(plan), a_frame(frame(plan, 1, n))]
        }),
        ("an image too few", |plan, n| {
            let mut frame = frame(plan, 0, n);
            frame.images.pop();
            vec![setup(plan), a_frame(frame)]
        }),
        ("a mesh, in a box of voxels", |plan, _| {
            let times = plan.times.len() as u32;
            let chunks = triangles(&plan.times, 1);
            vec![
                meshed(times, 1000),
                RunEvent::Chunks(chunks),
                RunEvent::Written(1),
            ]
        }),
        ("chunks of another run", |_, _| {
            vec![RunEvent::Chunks(vec![("zarr.json".into(), b"{".to_vec())])]
        }),
    ];
    for (what, events) in bad {
        let page = page();
        let mut h = page.opens("avascular");
        let plan = planned(&mut h, &page);
        let n = voxels(&page.sent());
        told(&mut h, &page, events(&plan, n));
        let why = broke(&mut h, &page);
        assert!(!why.is_empty(), "{what}");
        assert_says(&h, "Run it again; if it fails again, reload the page.");
        assert_eq!(h.state().times_written(), None, "{what}");
    }

    // and those of a mesh
    let times = [0.0, 10.0, 20.0, 30.0];
    let longer = |change: fn(&mut Vec<u8>)| {
        let mut chunks = triangles(&times, 1);
        let at = chunks
            .iter()
            .position(|(key, _)| key.contains("fields/D/c/"));
        change(&mut chunks[at.unwrap()].1);
        vec![
            meshed(4, 1000),
            RunEvent::Chunks(chunks),
            RunEvent::Written(1),
        ]
    };
    let jumps = vec![
        meshed(4, 1000),
        RunEvent::Chunks(triangles(&times, 0)),
        RunEvent::Written(3),
    ];
    let bad = [
        (
            "a short chunk",
            longer(|bytes| bytes.truncate(bytes.len() - 1)),
        ),
        ("a long chunk", longer(|bytes| bytes.push(0))),
        ("times left out", jumps),
        ("too many times", vec![meshed(5, 1000)]),
        ("no mesh", vec![RunEvent::Written(1)]),
    ];
    for (what, events) in bad {
        let page = page();
        let mut h = page.opens("lobule");
        run(&mut h);
        settle(&mut h);
        told(&mut h, &page, events);
        assert!(!broke(&mut h, &page).is_empty(), "{what}");
    }
}

#[test]
fn a_run_that_breaks_says_what_to_do() {
    let page = page();
    let mut h = page.opens("lobule");
    for (broken, said) in [
        (
            Broken::Bundle("voxstrata.wasm could not be read (404)".into()),
            "Reload the page to read the files of the engine again.",
        ),
        (
            Broken::Worker("the run's worker stopped".into()),
            "Run it again; if it fails again, reload the page.",
        ),
    ] {
        run(&mut h);
        settle(&mut h);
        told(&mut h, &page, [RunEvent::Ended(RunEnd::Broken(broken))]);
        assert_says(&h, said);
    }
    // the engine's own word leads to the field it names
    run(&mut h);
    settle(&mut h);
    let at = Some(At::new(Part::Study, "/fields/0/decay"));
    let message = "fields[0] 'D': decay is negative".to_owned();
    told(
        &mut h,
        &page,
        [RunEvent::Ended(RunEnd::Failed { message, at })],
    );
    click_reason(&mut h, "decay is negative");
    let selected = h.state().builder().unwrap().selected.clone();
    assert_eq!(selected, At::new(Part::Study, "/fields/0"));
}

#[test]
fn a_scene_meshed_elsewhere_is_given_its_mesh_json() {
    let page = page();
    let mut h = page.opens("mesh_missing");
    assert!(run_is_on(&h).is_err());
    assert_says(&h, "Supply its mesh.json, which voxstrata mesh writes.");
    // (no page builds one)
    assert_says(&h, "Supply its mesh.json to see it.");
    assert!(!says(&h, "Build the mesh"), "{:#?}", words(&h));
    let mesh = std::fs::read(cases().join("mesh_supplied/mesh.json")).unwrap();
    // what is none is said, and may be chosen again
    page.supplies("notes.json", b"{\"tags\": 3}");
    click(&mut h, "Supply its mesh.json");
    settle(&mut h);
    assert_says(&h, "notes.json");
    assert!(run_is_on(&h).is_err());
    page.supplies("mesh.json", &mesh);
    click(&mut h, "Supply its mesh.json");
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    // its tags are those of the scene, and it is drawn
    let tags = h
        .state()
        .builder()
        .unwrap()
        .facts
        .mesh_tags
        .clone()
        .unwrap();
    assert!(tags.iter().any(|tag| tag.name == "portal"), "{tags:?}");
    assert!(
        h.state()
            .scene_seen()
            .is_some_and(|seen| !seen.layers.is_empty())
    );
    click(&mut h, "Run");
    settle(&mut h);
    let sent = page.sent();
    let path = sent.scene["mesh"]["path"].as_str().unwrap();
    let file = sent.files.iter().find(|f| f.path == path).unwrap();
    assert_eq!(&*file.bytes, &*mesh);
    told(&mut h, &page, [RunEvent::Ended(RunEnd::Stopped)]);

    // it is of the scene as it was given for: of another one it is not
    let of_scene = |pointer: &str, value| {
        let mut command = set(pointer, value);
        for edit in &mut command.edits {
            let (Edit::Set { at, .. } | Edit::Insert { at, .. } | Edit::Remove { at }) = edit;
            at.part = Part::Scene;
        }
        command
    };
    h.state_mut()
        .edit_study(of_scene("/mesh/path", json!("other.msh")));
    settle(&mut h);
    until(&mut h, "Run to be off", |h| run_is_on(h).is_err());
    assert_says(&h, "The scene changed");
}

#[test]
fn the_cores_and_the_memory_are_chosen() {
    let page = page();
    let mut h = page.opens("avascular");
    let pick = |h: &mut Window, name: &str, choice: &str| {
        h.get_by_role_and_label(Role::ComboBox, name).click();
        settle(h);
        h.get_by_label(choice).click();
        settle(h);
    };
    pick(&mut h, "Cores", "3");
    pick(&mut h, "Memory", "512 MiB");
    run(&mut h);
    settle(&mut h);
    let options = |page: &Page| match page.sent().options {
        TargetOptions::Browser(options) => options,
        other => panic!("{other:?}"),
    };
    let chosen = BrowserOptions {
        workers: 2,
        memory_pages: Some(8192),
    };
    assert_eq!(options(&page), chosen);
    told(&mut h, &page, [RunEvent::Ended(RunEnd::Stopped)]);
    // a page that is not isolated has one core
    told(
        &mut h,
        &page,
        [RunEvent::Settled(Isolation::found(false, "off"))],
    );
    assert_says(&h, "1 core: the link turns cross-origin isolation off");
    run(&mut h);
    settle(&mut h);
    assert_eq!(options(&page).workers, 0);
}

/// What the engine holds a mesh against is held against it as it is supplied, not once it runs.
#[test]
fn a_mesh_the_engine_refuses_is_refused_as_it_is_supplied() {
    let page = page();
    for name in [
        "mesh_flat_for_space",
        "mesh_space_for_flat",
        "mesh_no_cells",
        "mesh_units",
        "mesh_tag_reserved",
        "mesh_clockwise",
    ] {
        let mut h = page.opens(name);
        let bytes = |file: &str| std::fs::read(cases().join(name).join(file)).unwrap();
        let expect: Value = serde_json::from_slice(&bytes("expect.json")).unwrap();
        page.supplies("mesh.json", &bytes("mesh.json"));
        click(&mut h, "Supply its mesh.json");
        settle(&mut h);
        let why = expect["mesh_refused"]["studio"].as_str().unwrap();
        assert_says(&h, "mesh.json is not used.");
        assert_says(&h, why);
        assert!(run_is_on(&h).is_err(), "{name}");
    }
    // tags that the study names and the mesh lacks are said at the study's fields
    let mut h = page.opens("mesh_tag_missing");
    let mesh = std::fs::read(cases().join("mesh_tag_missing/mesh.json")).unwrap();
    page.supplies("mesh.json", &mesh);
    click(&mut h, "Supply its mesh.json");
    settle(&mut h);
    let why = run_is_on(&h).unwrap_err();
    assert!(why.contains("portal"), "{why}");
}

#[test]
fn the_window_waits_for_the_mesh_that_is_chosen() {
    let page = page();
    let mut h = page.opens("mesh_supplied");
    page.supplies("notes.json", b"{\"tags\": 3}");
    let reading = page.reads.lock().unwrap();
    click(&mut h, "Supply its mesh.json");
    for _ in 0..5 {
        h.step();
        assert!(!h.state().settled());
    }
    let waits = h.state().unsettled();
    assert!(waits.contains("a run or a mesh asked for"), "{waits}");
    drop(reading);
    settle(&mut h);
    assert_says(&h, "notes.json");
}

/// The mesh is of the work that is not saved: it is there after a reload and in what is saved.
#[test]
fn a_supplied_mesh_outlives_a_reload_and_a_save() {
    let page = page();
    let mesh = std::fs::read(cases().join("mesh_supplied/mesh.json")).unwrap();
    let mut h = page.opens("mesh_supplied");
    assert!(!unsaved(&h));
    page.supplies("lobule.json", &mesh);
    click(&mut h, "Supply its mesh.json");
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    assert!(unsaved(&h), "nothing has it but the page");
    let is_kept = |page: &Page| page.draft.0.lock().unwrap().is_some();
    until(&mut h, "the draft", |_| is_kept(&page));
    drop(h);

    // the page is loaded again
    let mut h = page.window();
    h.get_by(|node| {
        node.label()
            .is_some_and(|l| l.starts_with("Restore the study"))
    })
    .click();
    settle(&mut h);
    until(&mut h, "Run to be on again", |h| {
        h.state().builder().is_some() && run_is_on(h).is_ok()
    });
    assert!(unsaved(&h));

    // and saved
    click(&mut h, "Save");
    until(&mut h, "the save", |h| !unsaved(h));
    until(&mut h, "no draft", |_| !is_kept(&page));
    let (name, archive) = page.saved.lock().unwrap().pop_front().unwrap();
    let there = String::from_utf8_lossy(&archive).contains("supplied-mesh/mesh.json");
    assert!(there, "the archive has it");
    drop(h);
    page.archives.lock().unwrap().push_back((name, archive));
    let mut h = page.window();
    click(&mut h, "Open study ZIP");
    until(&mut h, "Run to be on from the archive", |h| {
        h.state().builder().is_some() && run_is_on(h).is_ok()
    });
    assert!(!unsaved(&h), "the archive has it");
    run(&mut h);
    settle(&mut h);
    let sent = page.sent();
    assert!(sent.files.iter().any(|f| *f.bytes == *mesh));
}

/// A mesh in an archive is of no use without the scene it was given for: that is said, once.
#[test]
fn a_mesh_whose_scene_does_not_read_is_said_to_be_left_out() {
    let page = page();
    let of = |name: &str| std::fs::read(cases().join("mesh_supplied").join(name)).unwrap();
    let large = [of("scene.json"), vec![b' '; 32 << 20]].concat();
    let long = "x".repeat(300);
    for (scene, why) in [
        (None, "it is not there."),
        (
            Some(b"{\"dimension\": 2".to_vec()),
            "it is not the JSON of a scene.",
        ),
        (Some(b"[[], []]".to_vec()), "it is not the JSON of a scene."),
        (Some(long.into_bytes()), "it is not the JSON of a scene."),
        (
            Some(large),
            "it is larger than 32 MiB, the most Studio reads of a scene.",
        ),
    ] {
        let mut files = vec![
            ("supplied-mesh/mesh.json".to_owned(), of("mesh.json").into()),
            ("lobule.msh".to_owned(), b"$".to_vec().into()),
        ];
        for name in ["study.json", "scene.json", "cells.xml"] {
            files.push((name.into(), of(name).into()));
        }
        if let Some(scene) = scene {
            files.push(("supplied-mesh/scene.json".into(), scene.into()));
        }
        let archive = voxstrata_studio::zip::archive(&files, 0.0).unwrap();
        let archive = ("a.zip".to_owned(), archive.concat());
        page.archives.lock().unwrap().push_back(archive);
        let mut h = page.window();
        click(&mut h, "Open study ZIP");
        until(&mut h, "the study", |h| h.state().builder().is_some());
        settle(&mut h);
        let said = "mesh.json is not used, as its supplied-mesh/scene.json is not: ";
        assert_says(&h, &format!("{said}{why}"));
        assert!(run_is_on(&h).is_err());
        assert!(!unsaved(&h), "nothing was done yet");
        // it is supplied again as any
        page.supplies("mesh.json", &of("mesh.json"));
        click(&mut h, "Supply its mesh.json");
        until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
        assert!(!says(&h, "is not used"));
    }
}

/// What does not fit is left out of the draft and said, and the study is kept without it.
#[test]
fn a_mesh_past_the_room_of_a_draft_is_said_and_the_study_is_kept() {
    let page = page();
    let mut mesh = std::fs::read(cases().join("mesh_supplied/mesh.json")).unwrap();
    // (blanks after it are JSON too)
    mesh.resize((64 << 20) - 1024, b' ');
    let mut h = page.opens("mesh_supplied");
    page.supplies("large.json", &mesh);
    click(&mut h, "Supply its mesh.json");
    until(&mut h, "Run to be on", |h| run_is_on(h).is_ok());
    until(&mut h, "what is left out", |h| {
        says(h, "without its mesh.json")
    });
    until(&mut h, "the draft", |_| {
        page.draft.0.lock().unwrap().is_some()
    });
    let (_, bytes) = page.draft.0.lock().unwrap().clone().unwrap();
    assert!(bytes.len() < 1 << 20, "{}", bytes.len());
}

/// A store that cannot be opened at its first time is opened at a later one.
#[test]
fn a_result_that_does_not_open_at_first_is_opened_as_it_grows() {
    let page = page();
    let mut h = page.opens("lobule");
    let times = [0.0, 10.0, 20.0, 30.0];
    let unread = |written| {
        let mut chunks = triangles(&times, written);
        let root = chunks.iter_mut().find(|(key, _)| key == "zarr.json");
        root.unwrap().1 = br#"{"node_type": "group", "zarr_format": 3}"#.to_vec();
        [RunEvent::Chunks(chunks), RunEvent::Written(written)]
    };
    run(&mut h);
    settle(&mut h);
    told(&mut h, &page, [meshed(4, 1000)]);
    told(&mut h, &page, unread(1));
    wait(&mut h);
    assert_eq!(h.state().times_written(), None);
    assert!(!says(&h, "could not be opened"), "it is tried again");
    told(
        &mut h,
        &page,
        [RunEvent::Chunks(triangles(&times, 2)), RunEvent::Written(2)],
    );
    until(&mut h, "its store", |h| {
        h.state().times_written() == Some(2)
    });
    told(&mut h, &page, [RunEvent::Ended(RunEnd::Stopped)]);

    // one that never opens is said once, and not tried for ever
    run(&mut h);
    settle(&mut h);
    told(&mut h, &page, [meshed(4, 1000)]);
    for written in 1..=4 {
        told(&mut h, &page, unread(written));
        assert!(!says(&h, "could not be opened"), "it is tried again");
    }
    // (looked for at once: a message goes after a while)
    let done = RunEvent::Ended(RunEnd::Done { seconds: 1.0 });
    page.kept.tell(done);
    until(&mut h, "why", |h| {
        says(h, "The result could not be opened.")
    });
    until(&mut h, "it to rest", |h| h.state().settled());
}

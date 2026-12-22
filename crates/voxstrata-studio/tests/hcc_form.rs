//! The HCC demo's page (`?scene=hcc`) over a fake run: its form and its bounds, the dose's
//! slider as a reader of the screen and the keyboard use it, the run's `result/5` store as the
//! panel writes it of the frames the worker posts, and its archive.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use voxstrata_doc::hcc::{HccFlow, HccModel, HccRun};
use voxstrata_studio::hcc_form::{HccPlan, HccSettings, ImageRead};
use voxstrata_studio::hcc_store::tumour_region;
use voxstrata_studio::run_panel::{
    Isolation, Mode, Phase, RunMessage, RunPanel, RunRequest, Runner, Scene, VoxelFrame, VoxelSetup,
};
use voxstrata_studio::{PageLink, StudioApp};

/// What the fake run was asked, what it posts next and what it saved.
#[derive(Default)]
struct Script {
    started: Vec<RunRequest>,
    stops: u32,
    posted: VecDeque<RunMessage>,
    saved: Vec<(String, Vec<u8>)>,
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
        script.posted.clear();
    }

    fn take(&mut self) -> Vec<RunMessage> {
        self.0.lock().unwrap().posted.drain(..).collect()
    }

    fn save(&mut self, name: &str, parts: &[voxstrata_studio::zip::Part]) -> Result<(), String> {
        let bytes = voxstrata_studio::zip::joined(parts);
        self.0.lock().unwrap().saved.push((name.to_owned(), bytes));
        Ok(())
    }
}

/// The bundle's exclusive study, as far as the form changes it.
fn exclusive_study() -> Value {
    json!({
        "version": "study/1",
        "scene": "scene.json",
        "fields": [{
            "id": "lenvatinib",
            "porosity": 0.2,
            "boundaries": [
                {"tag": "x_min", "dirichlet": 4e-6},
                {"tag": "x_max", "dirichlet": 0.0},
            ],
        }],
        "cells": {"model": "hcc_exclusive.xml", "split_step": 3600},
        "voxel": {
            "cell_outputs": ["is_sensitive", "I_lvn"],
            "fluxes": ["lenvatinib"],
            "exclusive": {
                "version": "exclusive/1",
                "seed": 42,
                "step_s": 3600,
                "tumor_fraction": 0.2,
                "center_um": [1500, 1500, 1500],
                "semiaxes_um": [600, 400, 500],
                "rotation_deg": [0, 0, 30],
            },
        },
        "time": {"end": 2_419_200, "dt": 1800.0, "outputs": [0, 21600, 86400]},
        "perfusion": {"boundaries": [
            {"tag": "x_min", "pressure": 60.0},
            {"tag": "x_max", "pressure": 0.0},
        ]},
    })
}

/// The bundle's scene: the box of 3 mm.
fn scene() -> Value {
    json!({
        "version": "scene/1",
        "dimension": 3,
        "units": {"length": "um"},
        "mesh": {"format": "avascular", "bounds_um": [[0, 0, 0], [3000, 3000, 3000]], "voxel_um": 150.0},
    })
}

/// The run of `settings`, of the bundle's files.
fn plan(settings: HccSettings) -> Arc<HccPlan> {
    Arc::new(
        HccPlan::configure(
            settings,
            &exclusive_study(),
            &scene(),
            "<sbml/>",
            "{\"composition\": 1}",
        )
        .expect("the plan"),
    )
}

/// The ids of the lineage of output time `t`: above 2^24, where float32 is not exact.
fn lineage_ids(id: &str, t: usize, n: usize) -> Vec<u32> {
    (0..n)
        .map(|i| match id {
            "cell_id" => 16_777_217 + i as u32 + 7 * t as u32,
            "clone" => 4_000_000_001 - i as u32,
            _ => (i as u32) % 3,
        })
        .collect()
}

/// The fake run's worker.
struct Worker {
    script: Arc<Mutex<Script>>,
}

impl Worker {
    fn post(&self, message: RunMessage) {
        self.script.lock().unwrap().posted.push_back(message);
    }

    fn asked(&self) -> RunRequest {
        self.script
            .lock()
            .unwrap()
            .started
            .last()
            .cloned()
            .expect("a run")
    }

    fn mode(&self) -> Mode {
        Mode {
            cores: self.asked().cores,
            why: None,
        }
    }

    /// The worker set the run up.
    fn set_up(&self) -> Arc<HccPlan> {
        let plan = plan(self.asked().hcc);
        self.post(RunMessage::SettingUp);
        self.post(RunMessage::VoxelSetup(Box::new(VoxelSetup {
            plan: plan.clone(),
            times: plan.times.clone(),
            memory_bytes: 300 << 20,
            grouped_cells: 37,
            engine: json!({
                "version": "0.3.0-rc.1",
                "commit": null,
                "dirty": null,
                "profile": "release",
                "rustc": "1.100.1",
                "cuda": false,
            }),
            resolved: plan.study.clone(),
            loaded_s: 0.5,
            seconds: 1.2,
            mode: self.mode(),
        })));
        plan
    }

    /// Output time `t` of `plan`, whole: the states those of the tumour's ellipsoid (its
    /// core resistant), its lineage above 2^24, `t + 1` events.
    fn frame(&self, plan: &HccPlan, t: usize) {
        let n = plan.grid();
        let h = plan.settings.voxel_um();
        let region = tumour_region(plan.settings.axes_um, plan.settings.rotation_deg);
        let state: Vec<f32> = (0..n * n * n)
            .map(|i| {
                let (x, y, z) = (i % n, (i / n) % n, i / (n * n));
                let r = region.normalized_radius([x, y, z].map(|c| (c as f64 + 0.5) * h));
                if r <= 0.5 {
                    2.0
                } else if r <= 1.0 {
                    if t > 0 && i % 5 == 0 { 3.0 } else { 1.0 }
                } else {
                    0.0
                }
            })
            .collect();
        let images = plan
            .images
            .iter()
            .map(|image| match &image.read {
                ImageRead::Cell(id) if id == "state" => state.clone(),
                _ => (0..n * n * n).map(|i| t as f32 + i as f32 / 1e4).collect(),
            })
            .collect();
        let lineage = plan
            .lineage
            .iter()
            .map(|id| lineage_ids(id, t, n * n * n))
            .collect();
        let events: Vec<Value> = (0..=t)
            .map(|k| json!({"time": plan.times[t], "source": k, "target": k + 1, "from": 1, "to": 3}))
            .collect();
        self.post(RunMessage::VoxelFrame(Box::new(VoxelFrame {
            index: t as u32,
            time_s: plan.times[t],
            images,
            lineage,
            events: Value::Array(events),
            balance: json!({"biomassAdded": 1.5 * t as f64}),
            memory_bytes: (310 + t as u64) << 20,
            simulation_s: 0.7 * (t + 1) as f64,
            seconds: 1.2 + 0.7 * (t + 1) as f64,
            mode: self.mode(),
        })));
    }
}

fn isolated() -> Isolation {
    Isolation {
        isolated: true,
        why: None,
    }
}

fn harness(link: &str) -> (Harness<'static, StudioApp>, Worker) {
    let script = Arc::new(Mutex::new(Script::default()));
    script
        .lock()
        .unwrap()
        .posted
        .push_back(RunMessage::Settled(isolated()));
    let fake = FakeRun(script.clone());
    let link = PageLink::read(link);
    let h = Harness::builder()
        .with_size([1280.0, 900.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let panel = RunPanel::new(Box::new(fake), &link, 8);
            StudioApp::run(cc, panel)
                .expect("the window")
                .with_view(link, None)
        });
    (h, Worker { script })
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

fn ready(h: &mut Harness<'static, StudioApp>) {
    until(h, 10, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
}

/// The files of a ZIP archive, read as the format says (stored entries alone), by name.
fn unzip(zip: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let u16_at = |at: usize| u16::from_le_bytes([zip[at], zip[at + 1]]) as usize;
    let u32_at = |at: usize| u32::from_le_bytes(zip[at..at + 4].try_into().unwrap()) as usize;
    let end = zip.len() - 22;
    assert_eq!(
        u32_at(end),
        0x0605_4b50,
        "the archive ends with its directory's end"
    );
    let (count, mut at) = (u16_at(end + 10), u32_at(end + 16));
    let mut files = BTreeMap::new();
    for _ in 0..count {
        assert_eq!(u32_at(at), 0x0201_4b50, "a directory entry");
        assert_eq!(u16_at(at + 10), 0, "stored");
        let crc = u32_at(at + 16) as u32;
        let size = u32_at(at + 24);
        let name_len = u16_at(at + 28);
        let (extra, comment) = (u16_at(at + 30), u16_at(at + 32));
        let local = u32_at(at + 42);
        let name = String::from_utf8(zip[at + 46..at + 46 + name_len].to_vec()).unwrap();
        assert_eq!(u32_at(local), 0x0403_4b50, "{name}: a local header");
        let start = local + 30 + u16_at(local + 26) + u16_at(local + 28);
        let bytes = zip[start..start + size].to_vec();
        assert_eq!(crc32(&bytes), crc, "{name}: its CRC");
        files.insert(name, bytes);
        at += 46 + name_len + extra + comment;
    }
    files
}

/// The CRC-32 of `bytes` (IEEE), bit by bit: the archive's own is checked against it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for b in bytes {
        crc ^= u32::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn json_of(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).expect("JSON")
}

#[test]
fn the_hcc_form_bounds_its_values() {
    // a link's values out of bounds are said and replaced
    let link = PageLink::read(
        "scene=hcc&hcc.dose=55&hcc.grid=33&hcc.model=voxel&hcc.days=0&hcc.axes=600,20,500",
    );
    let notes: Vec<&str> = link.notes.iter().map(|n| n.text.as_str()).collect();
    assert!(
        notes.contains(&"The link's hcc.dose=55 is not a dose from 0 to 40 nM, so 4 nM is given."),
        "{notes:?}"
    );
    assert!(notes.contains(
        &"The link's hcc.grid=33 is not a grid of 10, 15, 20, 25, 30, 40, 50 or 60 voxels a \
          side, so the grid of 20 runs."
    ));
    assert!(notes.contains(
        &"The link's hcc.model=voxel is not exclusive or continuous, so the exclusive model runs."
    ));
    assert!(notes.contains(
        &"The link's hcc.days=0 is not a whole number of days from 1 to 168, so 28 days run."
    ));
    assert!(notes.contains(
        &"The link's hcc.axes=600,20,500 is not three semi-axes from 50 to 1500 um, so the \
          tumour of 600, 400 and 500 um is used."
    ));
    assert_eq!(HccSettings::of(&link.view.run.hcc), HccSettings::DEMO);

    // what is in bounds is taken, and written back as it was given
    let link = PageLink::read(
        "scene=hcc&hcc.model=continuous&hcc.grid=40&hcc.dose=12.5&hcc.flow=diffusion&hcc.days=3",
    );
    assert!(link.notes.is_empty(), "{:?}", link.notes);
    let s = HccSettings::of(&link.view.run.hcc);
    assert_eq!(s.model, HccModel::Continuous);
    assert_eq!(
        (s.grid, s.dose_nm, s.flow, s.days),
        (40, 12.5, HccFlow::Diffusion, 3)
    );
    let written = HccSettings::of(&s.link());
    assert_eq!(written, s);
    assert_eq!(s.link().grid, Some(40));
    assert_eq!(
        HccSettings::DEMO.link(),
        HccRun::default(),
        "the demo's are not written"
    );

    // the form's values are held to their bounds: a choice to the nearest of its list
    let bounded = HccSettings {
        grid: 33,
        dose_nm: 41.26,
        axes_um: [10.0, 2000.0, 600.04],
        rotation_deg: [-400.0, 12.34, 180.0],
        pressure_pa: f64::NAN,
        days: 900,
        event_min: 50,
        engine_mib: 3000,
        keep_mib: 10,
        ..HccSettings::DEMO
    }
    .bounded();
    assert_eq!(bounded.grid, 30);
    assert_eq!(bounded.dose_nm, 40.0);
    assert_eq!(bounded.axes_um, [50.0, 1500.0, 600.0]);
    assert_eq!(bounded.rotation_deg, [-180.0, 12.3, 180.0]);
    assert_eq!(bounded.pressure_pa, 0.0);
    assert_eq!(bounded.days, 168);
    assert_eq!(bounded.event_min, 60);
    assert_eq!(bounded.engine_mib, 2048);
    assert_eq!(bounded.keep_mib, 64);

    // the run of the form: the box at the grid's voxels, the dose at the inlet, the times
    let p = plan(HccSettings {
        grid: 40,
        dose_nm: 12.5,
        days: 3,
        flow: HccFlow::Diffusion,
        ..HccSettings::DEMO
    });
    assert_eq!(p.scene["mesh"]["voxel_um"], json!(75.0));
    assert_eq!(
        p.study["fields"][0]["boundaries"][0]["dirichlet"],
        json!(12.5e-6)
    );
    assert_eq!(
        p.study["perfusion"]["boundaries"][0]["pressure"],
        json!(0.0)
    );
    assert_eq!(p.times, [0.0, 21_600.0, 86_400.0, 172_800.0, 259_200.0]);
    assert_eq!(p.study["time"]["end"], json!(259_200.0));
    assert_eq!(p.lineage, ["clone", "parent", "cell_id"]);

    // the page's form starts at the link's values, and the page's link holds the form's
    let (mut h, _worker) = harness("scene=hcc&hcc.dose=12.5&hcc.grid=40");
    ready(&mut h);
    assert_eq!(panel(&h).scene(), Scene::Hcc);
    assert_eq!(panel(&h).hcc().dose_nm, 12.5);
    assert_eq!(panel(&h).hcc().grid, 40);
    h.step();
    let address = h.state().link();
    assert!(address.contains("scene=hcc"), "{address}");
    assert!(address.contains("hcc.dose=12.5"), "{address}");
    assert!(address.contains("hcc.grid=40"), "{address}");
    assert!(
        !address.contains("hcc.days"),
        "the demo's duration is not written: {address}"
    );
}

#[test]
fn the_dose_slider_is_accessible() {
    let (mut h, _worker) = harness("scene=hcc");
    ready(&mut h);
    let value = |h: &Harness<'static, StudioApp>| {
        h.get_by_role_and_label(Role::Slider, "Dose (nM)")
            .accesskit_node()
            .numeric_value()
    };
    assert_eq!(value(&h), Some(4.0), "the slider reads its value");
    h.get_by_role_and_label(Role::Slider, "Dose (nM)").focus();
    h.run();
    h.key_press(egui::Key::ArrowRight);
    h.run();
    assert_eq!(panel(&h).hcc().dose_nm, 4.4, "an arrow moves a hundredth");
    h.key_press(egui::Key::PageUp);
    h.run();
    assert_eq!(panel(&h).hcc().dose_nm, 8.4, "Page Up moves a tenth");
    h.key_press(egui::Key::End);
    h.run();
    assert_eq!(panel(&h).hcc().dose_nm, 40.0, "End is the most");
    assert_eq!(value(&h), Some(40.0));
    h.key_press(egui::Key::Home);
    h.run();
    assert_eq!(panel(&h).hcc().dose_nm, 0.0, "Home is none: the control");
    // its value's box is named for it too
    assert!(
        h.query_by_label("Dose (nM) value").is_some(),
        "the dose's box is labelled"
    );
    h.step();
    assert!(
        h.state().link().contains("hcc.dose=0"),
        "{}",
        h.state().link()
    );
}

#[test]
fn the_zip_holds_exact_lineage_and_the_inputs() {
    let (mut h, worker) = harness("scene=hcc&hcc.days=1&hcc.grid=10");
    ready(&mut h);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    assert_eq!(worker.asked().hcc.grid, 10);
    let plan = worker.set_up();
    until(&mut h, 20, "the run's store opened", |a| {
        a.times_written() == Some(0)
    });
    assert_eq!(panel(&h).phase(), Phase::Running);
    assert_eq!(
        panel(&h).status(),
        "Set up in 1.2 s: 10³ voxels of 300 µm, 37 cell groups. Running…"
    );
    assert_eq!(
        panel(&h).runtime_line(),
        "300\u{a0}MiB of 1\u{a0}GiB engine memory · 37 cell groups"
    );
    for t in 0..plan.times.len() {
        worker.frame(&plan, t);
    }
    worker.post(RunMessage::Done { seconds: 4.0 });
    until(&mut h, 20, "the run done", |a| {
        a.run_panel().unwrap().phase() == Phase::Done
    });
    assert_eq!(panel(&h).status(), "Done: 1 day simulated in 4.0 s.");
    assert!(
        panel(&h).states_line().starts_with("Sensitive "),
        "{}",
        panel(&h).states_line()
    );
    h.get_by_role_and_label(Role::Button, "Download ZIP")
        .click();
    h.step();
    let (name, zip) = worker
        .script
        .lock()
        .unwrap()
        .saved
        .pop()
        .expect("an archive");
    assert_eq!(name, "hcc-exclusive-10.zip");
    assert_eq!(
        panel(&h).saved(),
        Some(&Ok("hcc-exclusive-10.zip".to_owned()))
    );
    let files = unzip(&zip);
    let n = 1000;
    // the lineage exact, as uint32, at each output time
    for t in 0..plan.times.len() {
        for id in ["clone", "parent", "cell_id"] {
            let key = format!("result.zarr/diagnostics/{id}/c/{t}/0/0/0");
            let bytes = files.get(&key).unwrap_or_else(|| panic!("{key}"));
            let (words, rest) = bytes.as_chunks::<4>();
            assert!(rest.is_empty(), "{key} is whole uint32");
            let ids: Vec<u32> = words.iter().map(|b| u32::from_le_bytes(*b)).collect();
            assert_eq!(ids, lineage_ids(id, t, n), "{key}");
        }
        // the state images, and the events of each output time
        assert!(files.contains_key(&format!("result.zarr/fields/cells.state/0/c/{t}/0/0/0")));
        let events = json_of(&files[&format!("result.zarr/diagnostics/events/{t}.json")]);
        assert_eq!(events["events"].as_array().unwrap().len(), t + 1);
        assert_eq!(events["time_s"], json!(plan.times[t]));
    }
    let meta = json_of(&files["result.zarr/diagnostics/cell_id/zarr.json"]);
    assert_eq!(meta["data_type"], "uint32");
    // the inputs: those read, the resources asked for, the runtime it took
    let resources = json_of(&files["result.zarr/inputs/resources.json"]);
    assert_eq!(resources["threads"], 8);
    assert_eq!(resources["engine_memory_mib"], 1024);
    assert_eq!(resources["result_memory_mib"], 1024);
    let runtime = json_of(&files["result.zarr/inputs/runtime.json"]);
    assert_eq!(runtime["status"], "done");
    assert_eq!(runtime["output_times"], 3);
    assert_eq!(runtime["engine_memory_bytes"], 312u64 << 20);
    for input in [
        "scene.json",
        "hcc.study.json",
        "hcc_exclusive.xml",
        "composition.json",
    ] {
        assert!(
            files.contains_key(&format!("result.zarr/inputs/{input}")),
            "{input}"
        );
    }
    let study = json_of(&files["result.zarr/inputs/hcc.study.json"]);
    assert_eq!(study["time"]["end"], json!(86_400.0));
    // the states' names beside their image
    let state = json_of(&files["result.zarr/fields/cells.state/zarr.json"]);
    assert_eq!(state["attributes"]["categories"][2], "Resistant tumour");

    // the archive's store opens as a result/5 store, every time written
    let store = voxstrata_io::zarr3::MemoryStore::new();
    for (k, v) in &files {
        store.insert(k.strip_prefix("result.zarr/").unwrap(), v.clone());
    }
    let opened =
        pollster::block_on(voxstrata_io::result5::ResultStore::open(Arc::new(store))).unwrap();
    assert_eq!(opened.written(), 3);
    let info = opened
        .images()
        .iter()
        .find(|i| i.name == "cells.state")
        .expect("the states")
        .clone();
    assert_eq!(info.categories[0], "Liver");
    assert!(opened.images().iter().any(|i| i.name == "velocity_x"));
}

/// Whether a node of `h` reads `text`.
fn shows(h: &Harness<'static, StudioApp>, text: &str) -> bool {
    h.query_all_by_label(text).next().is_some()
}

/// The page of `link` run and set up: the plan the worker runs.
fn running(link: &str) -> (Harness<'static, StudioApp>, Worker, Arc<HccPlan>) {
    let (mut h, worker) = harness(link);
    ready(&mut h);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    let plan = worker.set_up();
    until(&mut h, 20, "the run's store opened", |a| {
        a.times_written() == Some(0)
    });
    (h, worker, plan)
}

#[test]
fn an_hcc_run_offers_vectors_and_draws_its_states_in_their_colours() {
    let (mut h, worker, plan) = running("scene=hcc&hcc.days=1&hcc.grid=10");
    worker.frame(&plan, 0);
    until(&mut h, 20, "the first output time", |a| {
        a.times_written() == Some(1)
    });
    let report = h.state().report();
    assert_eq!(
        report["panel_views"][0], "3d",
        "a voxel run opens in 3D: {report}"
    );
    let vectors: Vec<&str> = report["vectors"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        vectors.len() >= 3,
        "the velocity and the drug's flux: {vectors:?}"
    );
    // the states in their own colours, named in the key
    h.state_mut().document_mut().panels[0].variable = "cells.state".to_owned();
    until(&mut h, 20, "the states shown", |a| {
        a.report()["panel_maps"][0] == "categorical"
    });
    for _ in 0..5 {
        h.step();
    }
    assert!(shows(&h, "Resistant tumour"), "the key names the states");
    // a time past those written says so, and draws nothing as a value
    h.state_mut().set_time(2);
    for _ in 0..5 {
        h.step();
    }
    assert!(shows(&h, "Not written at this time."));
}

#[test]
fn the_initial_tumour_is_an_ellipsoid_with_a_resistant_core() {
    let (mut h, worker, plan) = running("scene=hcc&hcc.days=1");
    worker.frame(&plan, 0);
    until(&mut h, 20, "the first output time", |a| {
        a.times_written() == Some(1)
    });
    let initial = panel(&h)
        .initial_tumour()
        .expect("the tumour measured")
        .clone();
    assert!(initial.voxels > 0 && initial.resistant > 0, "{initial:?}");
    assert!(
        initial.outermost <= 1.0,
        "inside its ellipsoid: {initial:?}"
    );
    assert!(
        initial.resistant_radius < initial.sensitive_radius,
        "its core resistant: {initial:?}"
    );
}

#[test]
fn a_run_which_would_keep_more_than_the_page_holds_is_refused() {
    let (mut h, worker) = harness("scene=hcc&hcc.grid=60");
    ready(&mut h);
    h.state_mut()
        .run_panel_mut()
        .unwrap()
        .keep_at_most(64 << 20);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.set_up();
    until(&mut h, 20, "the run refused", |a| {
        a.run_panel().unwrap().phase() == Phase::Failed
    });
    let status = panel(&h).status().to_owned();
    assert!(
        status.ends_with(
            "more than the 64.0\u{a0}MiB this page keeps: choose a smaller grid or a shorter \
             duration."
        ),
        "{status}"
    );
    assert!(worker.script.lock().unwrap().stops >= 1, "its worker ends");
}

#[test]
fn a_stop_while_loading_cancels_and_a_zero_dose_control_runs_after() {
    let (mut h, worker) = harness("scene=hcc&hcc.days=1");
    ready(&mut h);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    assert_eq!(panel(&h).phase(), Phase::Loading);
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.step();
    assert_eq!(panel(&h).phase(), Phase::Stopped);
    assert_eq!(
        panel(&h).status(),
        "Stopped while voxstrata loaded: nothing was computed."
    );
    // the control: no drug, run after the stop
    let mut control = *panel(&h).hcc();
    control.dose_nm = 0.0;
    h.state_mut().run_panel_mut().unwrap().set_hcc(control);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    let script = worker.script.lock().unwrap();
    assert_eq!(script.started.len(), 2);
    assert_eq!(script.started[1].hcc.dose_nm, 0.0);
    drop(script);
    let plan = worker.set_up();
    assert_eq!(
        plan.study["fields"][0]["boundaries"][0]["dirichlet"],
        json!(0.0)
    );
    until(&mut h, 20, "the control's store opened", |a| {
        a.times_written() == Some(0)
    });
    assert_eq!(panel(&h).phase(), Phase::Running);
}

#[test]
fn a_run_stopped_between_frames_keeps_them_and_says_so_in_its_archive() {
    let (mut h, worker, plan) = running("scene=hcc&hcc.days=2");
    worker.frame(&plan, 0);
    worker.frame(&plan, 1);
    until(&mut h, 20, "two output times", |a| {
        a.times_written() == Some(2)
    });
    h.get_by_role_and_label(Role::Button, "Stop").click();
    h.step();
    assert_eq!(
        panel(&h).status(),
        "Stopped at 6 h: the 2 output times computed stay."
    );
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(h.state().times_written(), Some(2), "the frames stay");
    h.get_by_role_and_label(Role::Button, "Download ZIP")
        .click();
    h.step();
    let (_, zip) = worker
        .script
        .lock()
        .unwrap()
        .saved
        .pop()
        .expect("an archive");
    let files = unzip(&zip);
    let runtime = json_of(&files["result.zarr/inputs/runtime.json"]);
    assert_eq!(runtime["status"], "stopped");
    assert_eq!(runtime["output_times"], 2);
    let root = json_of(&files["result.zarr/zarr.json"]);
    assert_eq!(root["attributes"]["voxstrata"]["written"], 2);
}

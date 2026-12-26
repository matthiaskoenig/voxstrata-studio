//! The HCC demo's page (`?scene=hcc`) over a fake run: its form and its bounds, the dose's
//! slider as a reader of the screen and the keyboard use it, the run's `result/5` store as the
//! panel writes it of the frames the worker posts, and its archive.

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::arrive;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use voxstrata_doc::hcc::{HccFlow, HccModel, HccRun};
use voxstrata_studio::hcc_plan::{HccPlan, HccSettings, ImageRead};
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
    /// How many runs planned were let start their worker.
    proceeded: u32,
    /// Why a save fails, where it is to.
    refuse_save: Option<String>,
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

    fn proceed(&mut self) {
        self.0.lock().unwrap().proceeded += 1;
    }

    fn save(&mut self, name: &str, parts: &[voxstrata_studio::zip::Part]) -> Result<(), String> {
        let mut script = self.0.lock().unwrap();
        if let Some(why) = script.refuse_save.clone() {
            return Err(why);
        }
        let bytes = voxstrata_studio::zip::joined(parts);
        script.saved.push((name.to_owned(), bytes));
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

/// The bundle's continuous study, as far as the form changes it: its tumour three spheres
/// (the shares of its populations), its output times every 6 h and each day.
fn continuous_study() -> Value {
    let sphere = |id: &str, inside: f64| {
        json!({"id": id, "center_um": [1500, 1500, 1500], "radius_um": 500.0,
               "inside": inside, "outside": 0.0})
    };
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
        "cells": {"model": "hcc_lenvatinib.xml", "split_step": 21600},
        "voxel": {
            "cell_outputs": ["f_voxel_ext", "f_voxel_sensitive", "f_voxel_resistant"],
            "fluxes": ["lenvatinib"],
            "initial_states": [
                sphere("f_sensitive", 0.13),
                sphere("f_resistant", 0.07),
                sphere("f_dead", 0.0),
            ],
        },
        "time": {"end": 14_515_200, "dt": 10800.0,
                 "outputs": [0, 21600, 43200, 64800, 86400, 172800, 259200]},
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

/// The run of `settings`, of the bundle's files (the study of its model).
fn plan(settings: HccSettings) -> Arc<HccPlan> {
    let study = if settings.exclusive() {
        exclusive_study()
    } else {
        continuous_study()
    };
    Arc::new(
        HccPlan::configure(
            settings,
            &study,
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

    /// The page planned the run (of the bundle's files), before its worker.
    fn planned(&self) -> Arc<HccPlan> {
        let plan = plan(self.asked().hcc);
        self.post(RunMessage::Planned(plan.clone()));
        plan
    }

    /// The page planned the run and the worker set it up.
    fn set_up(&self) -> Arc<HccPlan> {
        let plan = self.planned();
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

    /// Output time `t` of `plan`, whole: the states those of the tumour's ellipsoid as the
    /// study run says it (an engine's, not the form's; its core resistant), its lineage above
    /// 2^24, `t + 1` events.
    fn frame(&self, plan: &HccPlan, t: usize) {
        let n = plan.grid();
        let h = plan.settings.voxel_um();
        let of = |key: &str| -> [f64; 3] {
            serde_json::from_value(plan.study["voxel"]["exclusive"][key].clone())
                .unwrap_or([f64::NAN; 3])
        };
        let region = tumour_region(of("semiaxes_um"), of("rotation_deg"));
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
        common::step(h);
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
#[test]
fn the_workers_a_link_names_stay_in_it() {
    // (the page has 8 threads: 7 workers are all of them, and are kept as they were named, since
    // another machine has more)
    for (link, kept) in [
        ("scene=hcc&workers=3", Some(3)),
        ("scene=hcc&workers=7", Some(7)),
        ("scene=hcc", None),
    ] {
        let (mut h, _) = harness(link);
        ready(&mut h);
        assert_eq!(panel(&h).browser_run().workers, kept, "{link}");
        let query = h.state().link();
        let query = query.split_once('?').map_or("", |(_, query)| query);
        assert_eq!(PageLink::read(query).view.run.workers, kept, "{link}");
    }
}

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
    arrive(&mut h);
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
    // the time written draws its states
    drawn(&mut h);
    let (shown, hidden) = with_and_without(&mut h);
    assert!(
        differ(&shown, &hidden) > 1000,
        "the states of the time written"
    );
    // a time past those written says so, and draws nothing as a value: the picture with the
    // volume shown is the picture without it
    h.state_mut().set_time(2);
    drawn(&mut h);
    assert!(shows(&h, "Not written at this time."));
    let (shown, hidden) = with_and_without(&mut h);
    assert_eq!(differ(&shown, &hidden), 0, "nothing of a time not written");
}

/// Step until the views drew what they asked for.
fn drawn(h: &mut Harness<'static, StudioApp>) {
    until(h, 60, "the views drawn", |a| a.settled());
    for _ in 0..3 {
        common::step(h);
    }
    until(h, 60, "the views drawn", |a| a.settled());
}

/// The first panel's picture with its volume shown, and without.
fn with_and_without(h: &mut Harness<'static, StudioApp>) -> (image::RgbaImage, image::RgbaImage) {
    let shown = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_label("Show volume").click();
    drawn(h);
    let hidden = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_label("Show volume").click();
    drawn(h);
    (shown, hidden)
}

/// The pixels of `a` and `b` that differ.
fn differ(a: &image::RgbaImage, b: &image::RgbaImage) -> usize {
    assert_eq!(a.dimensions(), b.dimensions());
    a.pixels().zip(b.pixels()).filter(|(p, q)| p != q).count()
}

#[test]
fn the_initial_tumour_is_an_ellipsoid_with_a_resistant_core() {
    // an ellipsoid away from the bundle's study's: the run's study is the form's
    let (mut h, worker, plan) =
        running("scene=hcc&hcc.days=1&hcc.axes=900,250,400&hcc.rotation=0,15,-60");
    let exclusive = &plan.study["voxel"]["exclusive"];
    assert_eq!(exclusive["semiaxes_um"], json!([900.0, 250.0, 400.0]));
    assert_eq!(exclusive["rotation_deg"], json!([0.0, 15.0, -60.0]));
    assert_eq!(exclusive["center_um"], json!([1500, 1500, 1500]));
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
fn a_run_which_would_keep_more_than_the_page_holds_is_refused_before_its_worker() {
    // the page's own budget: refused once planned, its worker never started
    let (mut h, worker) = harness("scene=hcc&hcc.grid=60");
    ready(&mut h);
    h.state_mut()
        .run_panel_mut()
        .unwrap()
        .keep_at_most(64 << 20);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.planned();
    until(&mut h, 20, "the run refused", |a| {
        a.run_panel().unwrap().phase() == Phase::Failed
    });
    assert_eq!(
        worker.script.lock().unwrap().proceeded,
        0,
        "refused before its worker starts"
    );
    let status = panel(&h).status().to_owned();
    assert!(
        status.starts_with("The run would keep ")
            && status.ends_with(
                "more than the 64.0\u{a0}MiB this page keeps: choose a smaller grid or a \
                 shorter duration."
            ),
        "{status}"
    );
    assert!(worker.script.lock().unwrap().stops >= 1, "its run ends");
    // the result's own limit, lower than the page's: raise it, or keep less
    let (mut h, worker) = harness("scene=hcc&hcc.grid=60&hcc.keep=64");
    ready(&mut h);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.planned();
    until(&mut h, 20, "the run refused", |a| {
        a.run_panel().unwrap().phase() == Phase::Failed
    });
    assert_eq!(worker.script.lock().unwrap().proceeded, 0);
    let status = panel(&h).status().to_owned();
    assert!(
        status.ends_with(
            "more than its result limit of 64.0\u{a0}MiB: raise the limit (up to \
             1.00\u{a0}GiB), or choose a smaller grid or a shorter duration."
        ),
        "{status}"
    );
    // within both, the run goes on to its worker
    let (mut h, worker) = harness("scene=hcc&hcc.grid=10&hcc.days=1");
    ready(&mut h);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.planned();
    until(&mut h, 20, "the run let go on", |_| {
        worker.script.lock().unwrap().proceeded == 1
    });
    assert_eq!(panel(&h).phase(), Phase::Loading);
}

#[test]
fn a_run_stopped_with_its_plan_on_the_way_never_starts_its_worker() {
    // the plan came in the frame before Stop: the stop takes it, and the run is not let go on
    let (mut h, worker) = harness("scene=hcc&hcc.grid=10&hcc.days=1");
    ready(&mut h);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.planned();
    h.state_mut().run_panel_mut().unwrap().stop();
    h.step();
    assert_eq!(panel(&h).phase(), Phase::Stopped);
    assert_eq!(
        worker.script.lock().unwrap().proceeded,
        0,
        "a stopped run never starts its worker"
    );
}

#[test]
fn each_failure_says_what_to_do_about_it() {
    use voxstrata_studio::run_panel::Broken;
    let failed = |link: &str, message: RunMessage| {
        let (mut h, worker) = harness(link);
        ready(&mut h);
        h.get_by_role_and_label(Role::Button, "Run").click();
        h.step();
        worker.post(message);
        until(&mut h, 20, "the run failed", |a| {
            a.run_panel().unwrap().phase() == Phase::Failed
        });
        panel(&h).status().to_owned()
    };
    // the demo's files: not the inputs' doing
    assert_eq!(
        failed(
            "scene=hcc",
            RunMessage::Broken(Broken::Bundle(
                "voxstrata/live/hcc/exclusive/scene.json could not be read (404)".into()
            ))
        ),
        "The run could not start: voxstrata/live/hcc/exclusive/scene.json could not be read \
         (404). Reload the page to read the demo's files again."
    );
    // the worker
    assert_eq!(
        failed(
            "scene=hcc",
            RunMessage::Broken(Broken::Worker("the run's worker stopped".into()))
        ),
        "The run failed: the run's worker stopped. Run it again; if it fails again, reload the \
         page."
    );
    // voxstrata out of the engine's memory: raise it, or a smaller grid
    assert_eq!(
        failed(
            "scene=hcc&hcc.memory=256",
            RunMessage::Failed(
                "voxstrata.wasm needs more memory than its maximum of 4096 wasm pages (256 MiB, \
                 memory.maximumPages): an allocation failed with 250 MiB in use"
                    .into()
            )
        ),
        "The run failed: voxstrata.wasm needs more memory than its maximum of 4096 wasm pages \
         (256 MiB, memory.maximumPages): an allocation failed with 250 MiB in use. Raise the \
         engine memory (up to 1\u{a0}GiB), or choose a smaller grid."
    );
    // already at the most the page allows: a smaller grid alone helps
    assert_eq!(
        failed(
            "scene=hcc&hcc.grid=60",
            RunMessage::Failed(
                "voxstrata.wasm needs more memory than its maximum of 16384 wasm pages (1024 \
                 MiB, memory.maximumPages)"
                    .into()
            )
        ),
        "The run failed: voxstrata.wasm needs more memory than its maximum of 16384 wasm pages \
         (1024 MiB, memory.maximumPages). Its engine memory is the most this page allows \
         (1\u{a0}GiB): choose a smaller grid."
    );
    // another error of voxstrata's: of the inputs
    assert_eq!(
        failed(
            "scene=hcc",
            RunMessage::Failed("the study's time step is not positive".into())
        ),
        "The run failed: the study's time step is not positive. Change the inputs and run again."
    );
}

#[test]
fn the_panels_messages_are_its_own() {
    // setting up
    let (mut h, worker) = harness("scene=hcc&hcc.grid=10&hcc.days=1");
    ready(&mut h);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    worker.planned();
    worker.post(RunMessage::SettingUp);
    until(&mut h, 20, "setting up", |a| {
        a.run_panel().unwrap().phase() == Phase::SettingUp
    });
    assert_eq!(
        panel(&h).status(),
        "Setting up the simulation of 10³ voxels…"
    );
    // a save which fails says so, and what to do
    let plan = plan(worker.asked().hcc);
    worker.post(RunMessage::VoxelSetup(Box::new(VoxelSetup {
        plan: plan.clone(),
        times: plan.times.clone(),
        memory_bytes: 1 << 20,
        grouped_cells: 1,
        engine: json!({"version": "0.3.0-rc.1"}),
        resolved: plan.study.clone(),
        loaded_s: 0.1,
        seconds: 0.2,
        mode: Mode {
            cores: 8,
            why: None,
        },
    })));
    worker.frame(&plan, 0);
    worker.post(RunMessage::Done { seconds: 1.0 });
    until(&mut h, 20, "done", |a| {
        a.run_panel().unwrap().phase() == Phase::Done
    });
    worker.script.lock().unwrap().refuse_save = Some("the browser refused the file".into());
    h.get_by_role_and_label(Role::Button, "Download ZIP")
        .click();
    h.step();
    assert_eq!(
        panel(&h).saved(),
        Some(&Err(
            "The archive could not be saved: the browser refused the file. Try again.".to_owned()
        ))
    );
    h.step();
    assert!(shows(
        &h,
        "The archive could not be saved: the browser refused the file. Try again."
    ));
    // the link's notes of the HCC demo's inputs out of bounds
    let notes = |q: &str| -> Vec<String> {
        PageLink::read(q)
            .notes
            .iter()
            .map(|n| n.text.clone())
            .collect()
    };
    for (q, said) in [
        (
            "hcc.rotation=0,0,200",
            "The link's hcc.rotation=0,0,200 is not three angles from -180 to 180 degrees, so the tumour is turned 30 degrees about z.",
        ),
        (
            "hcc.flow=pumped",
            "The link's hcc.flow=pumped is not convection or diffusion, so the drug comes by convection.",
        ),
        (
            "hcc.pressure=500",
            "The link's hcc.pressure=500 is not a pressure from 0 to 200 Pa, so 60 Pa is used.",
        ),
        (
            "hcc.seed=-1",
            "The link's hcc.seed=-1 is not a whole number from 0 to 4294967295, so the seed 42 is used.",
        ),
        (
            "hcc.events=45",
            "The link's hcc.events=45 is not an interval of 15, 30, 60, 120, 180 or 360 min, so events come every 60 min.",
        ),
        (
            "hcc.init=sparse",
            "The link's hcc.init=sparse is not burden or dense, so the study's burden is seeded.",
        ),
        (
            "hcc.memory=3000",
            "The link's hcc.memory=3000 is not an engine memory of 128, 256, 512, 1024, 2048 or 4096 MiB, so the engine may use 1024 MiB.",
        ),
        (
            "hcc.keep=2048",
            "The link's hcc.keep=2048 is not a result limit of 64, 128, 256, 512 or 1024 MiB, so the result may take 1024 MiB.",
        ),
    ] {
        let got = notes(&format!("scene=hcc&{q}"));
        assert_eq!(got, [said], "{q}");
    }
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

#[test]
fn the_continuous_model_plans_its_ellipsoid_and_stores_its_flow_once() {
    // the plan: the form's ellipsoid in place of each of the study's spheres, the flow fixed
    // (the continuous model's material does not move the fluid), the study's times to the end
    let settings = HccSettings {
        model: HccModel::Continuous,
        grid: 10,
        days: 1,
        axes_um: [700.0, 300.0, 450.0],
        rotation_deg: [10.0, -20.0, 45.0],
        ..HccSettings::DEMO
    };
    let p = plan(settings);
    let states = p.study["voxel"]["initial_states"].as_array().unwrap();
    assert_eq!(states.len(), 3);
    for state in states {
        assert_eq!(
            state["semiaxes_um"],
            json!([700.0, 300.0, 450.0]),
            "{state}"
        );
        assert_eq!(state["rotation_deg"], json!([10.0, -20.0, 45.0]), "{state}");
        assert!(state.get("radius_um").is_none(), "the sphere goes: {state}");
        assert_eq!(state["center_um"], json!([1500, 1500, 1500]));
    }
    assert!(p.study["voxel"].get("exclusive").is_none());
    assert_eq!(p.times, [0.0, 21_600.0, 43_200.0, 64_800.0, 86_400.0]);
    assert_eq!(p.study["time"]["end"], json!(86_400.0));
    assert!(p.lineage.is_empty(), "no lineage in the continuous model");
    assert_eq!(p.inputs.model.name, "hcc_lenvatinib.xml");
    let fixed: Vec<&str> = p
        .images
        .iter()
        .filter(|i| !i.timed)
        .map(|i| i.name.as_str())
        .collect();
    assert_eq!(
        fixed,
        ["pressure", "velocity_x", "velocity_y", "velocity_z"]
    );
    assert!(p.images.iter().all(|i| i.categories.is_empty()));
    assert!(p.images.iter().any(|i| i.name == "cells.f_voxel_sensitive"));

    // the run: its store opens in 3D in a map of measures, each time written as it comes
    let (mut h, worker, plan) = running(
        "scene=hcc&hcc.model=continuous&hcc.days=1&hcc.grid=10&hcc.axes=700,300,450&hcc.rotation=10,-20,45",
    );
    assert_eq!(*plan, *p, "the page runs the plan of its link");
    for t in 0..plan.times.len() {
        worker.frame(&plan, t);
    }
    worker.post(RunMessage::Done { seconds: 2.0 });
    until(&mut h, 20, "the run done", |a| {
        a.run_panel().unwrap().phase() == Phase::Done && a.times_written() == Some(5)
    });
    for _ in 0..10 {
        h.step();
    }
    let report = h.state().report();
    assert_eq!(report["panel_views"][0], "3d", "{report}");
    assert_eq!(report["panel_variables"][0], "lenvatinib");
    assert_eq!(report["panel_maps"][0], "viridis");
    assert_eq!(report["times"], 5);
    assert!(
        panel(&h).states_line().is_empty(),
        "no states in the continuous model"
    );

    // its archive: the flow once, of the first time; the rest at each time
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
    assert_eq!(name, "hcc-continuous-10.zip");
    let files = unzip(&zip);
    let chunks = |image: &str| -> Vec<&String> {
        files
            .keys()
            .filter(|k| k.starts_with(&format!("result.zarr/{image}/0/c/")))
            .collect()
    };
    for image in ["properties/pressure", "properties/velocity_x"] {
        assert_eq!(
            chunks(image),
            [&format!("result.zarr/{image}/0/c/0/0/0")],
            "{image}"
        );
    }
    let pressure = &files["result.zarr/properties/pressure/0/c/0/0/0"];
    let (values, _) = pressure.as_chunks::<4>();
    assert_eq!(
        f32::from_le_bytes(values[3]),
        3.0 / 1e4,
        "the first time's values"
    );
    assert_eq!(chunks("fields/cells.f_voxel_sensitive").len(), 5);
    assert!(!files.keys().any(|k| k.contains("/diagnostics/cell_id")));
    let store = voxstrata_io::zarr3::MemoryStore::new();
    for (k, v) in &files {
        store.insert(k.strip_prefix("result.zarr/").unwrap(), v.clone());
    }
    let opened =
        pollster::block_on(voxstrata_io::result5::ResultStore::open(Arc::new(store))).unwrap();
    assert_eq!(opened.written(), 5);
    let pressure = opened
        .images()
        .iter()
        .find(|i| i.name == "pressure")
        .expect("the pressure");
    assert_eq!(pressure.kind, voxstrata_data::ImageKind::Property);
    let field = pollster::block_on(opened.field("pressure")).expect("the pressure reads");
    assert_eq!(field.grid().dims, [10, 10, 10]);
}

/// A `result/5` store of `plan` set up, its first output time written, each image's voxels
/// `value`.
fn store_of_value(plan: &Arc<HccPlan>, value: f32) -> voxstrata_io::zarr3::MemoryStore {
    let store = voxstrata_io::zarr3::MemoryStore::new();
    let setup = VoxelSetup {
        plan: plan.clone(),
        times: plan.times.clone(),
        memory_bytes: 1 << 20,
        grouped_cells: 1,
        engine: json!({"version": "0.3.0-rc.1"}),
        resolved: plan.study.clone(),
        loaded_s: 0.1,
        seconds: 0.2,
        mode: Mode {
            cores: 1,
            why: None,
        },
    };
    let mut writer =
        voxstrata_studio::hcc_store::HccStore::create(store.clone(), &setup, &json!({}), 0.0)
            .expect("the store set up");
    let n = plan.grid().pow(3);
    writer
        .append(&VoxelFrame {
            index: 0,
            time_s: 0.0,
            images: plan.images.iter().map(|_| vec![value; n]).collect(),
            lineage: plan.lineage.iter().map(|_| vec![1; n]).collect(),
            events: json!([]),
            balance: json!({}),
            memory_bytes: 1 << 20,
            simulation_s: 0.1,
            seconds: 0.3,
            mode: Mode {
                cores: 1,
                why: None,
            },
        })
        .expect("the first time written");
    store
}

/// A read of the mesh worker's, answered by the page's run's store of this thread.
fn read_of_the_page(
    ask: voxstrata_studio::mesh_worker::LiveAsk,
) -> voxstrata_studio::mesh_worker::LiveReading {
    Box::pin(async move { voxstrata_studio::mesh_worker::answer_live(&ask) })
}

/// The first brick's first value of field `field` of run `run`'s store, read here (through
/// the page where `read`).
fn first_value(
    run: u32,
    field: &str,
    read: Option<voxstrata_studio::mesh_worker::ReadFn>,
) -> Result<f32, String> {
    let key = voxstrata_render::volume::BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    pollster::block_on(voxstrata_studio::live_voxels::brick(run, field, key, read))
        .map(|b| b.texels[0])
        .map_err(|e| e.to_string())
}

#[test]
fn two_runs_open_at_once_each_read_their_own_store() {
    // two elements' runs (or two panels'): each read by its run, neither evicting the other,
    // as the page holds them and as the mesh worker reads them through the page
    let plan = plan(HccSettings {
        grid: 10,
        days: 1,
        ..HccSettings::DEMO
    });
    let read: voxstrata_studio::mesh_worker::ReadFn = read_of_the_page;
    let (a, b) = (910_001, 910_002);
    voxstrata_studio::mesh_worker::set_live_store(a, store_of_value(&plan, 1.0));
    voxstrata_studio::live_voxels::set(a, store_of_value(&plan, 1.0));
    assert_eq!(first_value(a, "lenvatinib", Some(read)), Ok(1.0));
    assert_eq!(first_value(a, "lenvatinib", None), Ok(1.0));
    voxstrata_studio::mesh_worker::set_live_store(b, store_of_value(&plan, 2.0));
    voxstrata_studio::live_voxels::set(b, store_of_value(&plan, 2.0));
    assert_eq!(first_value(b, "lenvatinib", Some(read)), Ok(2.0));
    assert_eq!(first_value(b, "lenvatinib", None), Ok(2.0));
    // the first run still reads its own, through the page and here
    assert_eq!(
        first_value(a, "lenvatinib", Some(read)),
        Ok(1.0),
        "the first run's store, read through the page, after the second's opened"
    );
    assert_eq!(first_value(a, "lenvatinib", None), Ok(1.0));
    let open = voxstrata_studio::live_voxels::open_runs();
    assert!(open.contains(&a) && open.contains(&b), "{open:?}");
    // its owner lets the first go: it is gone, the second reads on
    voxstrata_studio::live_voxels::release(a);
    let open = voxstrata_studio::live_voxels::open_runs();
    assert!(!open.contains(&a) && open.contains(&b), "{open:?}");
    assert!(voxstrata_studio::live_voxels::store_of(a).is_none());
    assert!(voxstrata_studio::mesh_worker::live_store(a).is_none());
    assert!(first_value(a, "lenvatinib", Some(read)).is_err());
    assert_eq!(first_value(b, "lenvatinib", Some(read)), Ok(2.0));
    assert_eq!(first_value(b, "lenvatinib", None), Ok(2.0));
    voxstrata_studio::live_voxels::release(b);
    assert!(!voxstrata_studio::live_voxels::open_runs().contains(&b));
}

#[test]
fn a_new_run_lets_the_last_runs_store_go_as_it_takes_its_place() {
    let (mut h, worker, plan) = running("scene=hcc&hcc.days=1&hcc.grid=10");
    worker.frame(&plan, 0);
    until(&mut h, 20, "the first output time", |a| {
        a.times_written() == Some(1)
    });
    let first = panel(&h).run();
    assert!(voxstrata_studio::live_voxels::store_of(first).is_some());
    worker.post(RunMessage::Done { seconds: 1.0 });
    until(&mut h, 20, "done", |a| {
        a.run_panel().unwrap().phase() == Phase::Done
    });
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    let second = panel(&h).run();
    assert_ne!(first, second);
    // until the next store shows, the last one's is read
    assert!(voxstrata_studio::live_voxels::store_of(first).is_some());
    let plan = worker.set_up();
    worker.frame(&plan, 0);
    until(&mut h, 20, "the next store shown", |_| {
        voxstrata_studio::live_voxels::store_of(second).is_some()
            && voxstrata_studio::live_voxels::store_of(first).is_none()
    });
    assert!(voxstrata_studio::mesh_worker::live_store(first).is_none());
    // the page let go: its run's store with it
    drop(h);
    assert!(voxstrata_studio::live_voxels::store_of(second).is_none());
}

#[test]
fn the_memory_limits_are_clamped_to_the_pages_budget_and_wasm32() {
    // a link may name any of the lists; wasm32 holds at most 65536 pages of 64 KiB (4 GiB)
    let fake = || Box::new(FakeRun(Arc::new(Mutex::new(Script::default()))));
    let four = HccSettings {
        engine_mib: 4096,
        ..HccSettings::DEMO
    };
    assert_eq!(
        four.engine_pages(),
        65_536,
        "4 GiB is wasm32's whole memory"
    );
    let past = HccSettings {
        engine_mib: 1 << 20,
        ..HccSettings::DEMO
    }
    .bounded();
    assert!(past.engine_pages() <= 65_536, "{past:?}");
    // the form shows what the page runs (its 1 GiB), and says so
    let mut panel = RunPanel::new(
        fake(),
        &PageLink::read("scene=hcc&hcc.memory=4096&hcc.keep=1024"),
        8,
    );
    let held = *panel.hcc();
    assert_eq!((held.engine_mib, held.keep_mib), (1024, 1024));
    assert_eq!(
        panel.take_notes(),
        [
            "The link's hcc.memory=4096 is more than the 1024 MiB this page holds, so the engine \
          may use 1024 MiB."
        ]
    );
    let (mut h, _worker) = harness("scene=hcc&hcc.memory=4096");
    ready(&mut h);
    assert_eq!(
        h.state().messages_shown(),
        1,
        "the note said once (as the panel is made, not again as its view is shown)"
    );
    assert_eq!(
        h.get_by_role_and_label(Role::ComboBox, "Engine memory")
            .value()
            .as_deref(),
        Some("1\u{a0}GiB"),
        "the form shows the limit run"
    );
    assert!(
        !h.state().link().contains("hcc.memory"),
        "the address is the run's: {}",
        h.state().link()
    );
    // a run asks at most what the page keeps, of the engine's memory and of the result's
    let (mut h, worker) = harness("scene=hcc&hcc.memory=1024&hcc.keep=1024&hcc.grid=10");
    ready(&mut h);
    h.state_mut()
        .run_panel_mut()
        .unwrap()
        .keep_at_most(256 << 20);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    let asked = worker.asked().hcc;
    assert_eq!(
        (asked.engine_mib, asked.keep_mib),
        (256, 256),
        "the limits within the page's 256 MiB"
    );
    assert_eq!(asked.engine_pages(), 256 * 16);
}

#[test]
fn the_categorical_map_is_offered_for_states_alone() {
    let (mut h, worker, plan) = running("scene=hcc&hcc.days=1&hcc.grid=10");
    worker.frame(&plan, 0);
    until(&mut h, 20, "the first output time", |a| {
        a.times_written() == Some(1)
    });
    // a measure (the drug): its maps are of measures, no categories among them
    h.get_by_role_and_label(Role::ComboBox, "Colour map")
        .click();
    arrive(&mut h);
    for map in ["viridis", "magma", "grey"] {
        assert!(h.query_by_label(map).is_some(), "{map} is offered");
    }
    assert!(
        h.query_by_label("categorical").is_none(),
        "a measure is not binned into categories"
    );
    h.key_press(egui::Key::Escape);
    arrive(&mut h);
    // the states: drawn in their categories, their key in place of the list of maps
    h.state_mut().document_mut().panels[0].variable = "cells.state".to_owned();
    until(&mut h, 20, "the states shown", |a| {
        a.report()["panel_maps"][0] == "categorical"
    });
    arrive(&mut h);
    assert!(
        h.query_by_role_and_label(Role::ComboBox, "Colour map")
            .is_none()
    );
    assert!(shows(&h, "Sensitive tumour"));
    // nor does a link name it
    let link = PageLink::read("scene=hcc&p1.map=categorical");
    let notes: Vec<&str> = link.notes.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        notes,
        [
            "The link's p1.map=categorical is not viridis, cividis, magma, diverging or grey, so \
          viridis is shown."
        ]
    );
}

#[test]
fn a_run_stopped_and_run_again_while_its_store_opens_leaves_only_the_new_runs_store() {
    let (mut h, worker) = harness("scene=hcc&hcc.days=1&hcc.grid=10");
    ready(&mut h);
    h.get_by_role_and_label(Role::Button, "Run").click();
    h.step();
    // the first run's store is made, and its open asked, as the reader stops and runs again:
    // both opens asked in one frame, the first replaced before it opened
    worker.set_up();
    h.state_mut().run_panel_mut().unwrap().update();
    let first = h.state_mut().run_panel_mut().unwrap().run();
    h.state_mut().run_panel_mut().unwrap().stop();
    h.state_mut().run_panel_mut().unwrap().start();
    let second = h.state_mut().run_panel_mut().unwrap().run();
    assert_ne!(first, second);
    let plan = worker.set_up();
    h.state_mut().run_panel_mut().unwrap().update();
    worker.frame(&plan, 0);
    until(&mut h, 20, "the new run's store shown", |a| {
        a.times_written() == Some(1)
    });
    // the replaced open's store is let go (natively the mesh worker's link to it is the opening
    // thread's, gone with it; on the web the same hold keeps the link from being made)
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(
        (
            voxstrata_studio::live_voxels::store_of(first).is_some(),
            voxstrata_studio::live_voxels::store_of(second).is_some()
        ),
        (false, true),
        "only the current run's store is held"
    );
    drop(h);
    assert!(voxstrata_studio::live_voxels::store_of(second).is_none());
}

#[test]
fn an_open_whose_run_was_let_go_meanwhile_keeps_nothing() {
    let plan = plan(HccSettings {
        grid: 10,
        ..HccSettings::DEMO
    });
    let run = 910_101;
    voxstrata_studio::live_voxels::hold(run);
    let opening = voxstrata_studio::Dataset::open_live(
        store_of_value(&plan, 1.0),
        run,
        "HCC tumour".to_owned(),
        true,
    );
    // let go before the open got to keep it
    voxstrata_studio::live_voxels::release(run);
    let why = pollster::block_on(opening).err();
    assert_eq!(
        why.as_deref(),
        Some("the run was let go as its store opened")
    );
    assert!(voxstrata_studio::live_voxels::store_of(run).is_none());
}

#[test]
fn the_form_cut_by_its_actions_fades_out() {
    // at 1280 x 800 the inputs scroll under the actions: the row the edge cuts fades into the
    // panel, in both themes
    for dark in [true, false] {
        let (mut h, _worker) = harness("scene=hcc");
        if !dark {
            h.state_mut().set_light();
        }
        h.set_size(egui::vec2(1280.0, 800.0));
        ready(&mut h);
        for _ in 0..4 {
            h.step();
        }
        let rect = panel(&h).inputs_rect().expect("the inputs' scroll area");
        let image = h.render().expect("the picture");
        let ppp = h.ctx.pixels_per_point();
        let fill = voxstrata_ui::theme(&h.ctx).palette.panel;
        // the last row of pixels of the scroll area: the panel's colour all along
        let y = ((rect.bottom() - 1.0) * ppp).floor() as u32;
        let off: Vec<(u32, [u8; 4])> = ((rect.left() * ppp).ceil() as u32
            ..(rect.right() * ppp).floor() as u32)
            .map(|x| (x, image.get_pixel(x, y).0))
            .filter(|(_, p)| {
                p.iter()
                    .zip(fill.to_array())
                    .take(3)
                    .any(|(a, b)| a.abs_diff(b) > 3)
            })
            .collect();
        assert!(
            off.is_empty(),
            "dark {dark}: at y {y} of {rect:?}, {} pixels off the panel's colour: {:?}",
            off.len(),
            &off[..off.len().min(6)]
        );
    }
}

#[test]
fn the_form_cut_by_its_actions_keeps_each_heading_with_its_rows() {
    // at 1280 x 800 the inputs scroll under the actions: no heading ends the view alone, a row
    // of what it heads at least under it
    for dark in [true, false] {
        let (mut h, _worker) = harness("scene=hcc");
        if !dark {
            h.state_mut().set_light();
        }
        h.set_size(egui::vec2(1280.0, 800.0));
        ready(&mut h);
        for _ in 0..6 {
            h.step();
        }
        let rect = panel(&h).inputs_rect().expect("the inputs' scroll area");
        for name in ["Model", "Drug", "Time", "Tissue"] {
            for heading in h.query_all_by_role_and_label(Role::Label, name) {
                let at = heading.rect();
                if at.top() < rect.bottom() && at.bottom() > rect.top() {
                    assert!(
                        rect.bottom() - at.bottom() >= 28.0,
                        "dark {dark}: the heading {name} at {at:?} alone at the end of {rect:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_form_cut_by_its_actions_cuts_no_note_of_several_lines() {
    // at 1280 x 800 the inputs scroll under the actions: a note of several lines is whole in
    // view or not in it, never ended by the edge after its first line
    for dark in [true, false] {
        let (mut h, _worker) = harness("scene=hcc");
        if !dark {
            h.state_mut().set_light();
        }
        h.set_size(egui::vec2(1280.0, 800.0));
        ready(&mut h);
        for _ in 0..6 {
            h.step();
        }
        let rect = panel(&h).inputs_rect().expect("the inputs' scroll area");
        let mut notes = 0;
        for label in h.query_all_by_role(Role::Label) {
            let at = label.rect();
            if at.height() < 20.0 || !rect.x_range().contains(at.center().x) {
                continue;
            }
            notes += 1;
            assert!(
                at.bottom() <= rect.bottom() + 0.5 || at.top() >= rect.bottom() - 0.5,
                "dark {dark}: the note at {at:?} is cut by the end of {rect:?}"
            );
        }
        assert!(notes > 0, "the form has notes of several lines");
    }
}

#[test]
fn the_form_shows_that_more_of_it_follows() {
    // at 1280 x 800 the inputs end between two sections: their scroll bar shows, the pointer
    // elsewhere, that there are more
    for dark in [true, false] {
        let (mut h, _worker) = harness("scene=hcc");
        if !dark {
            h.state_mut().set_light();
        }
        h.set_size(egui::vec2(1280.0, 800.0));
        ready(&mut h);
        h.event(egui::Event::PointerGone);
        for _ in 0..30 {
            h.step();
        }
        let rect = panel(&h).inputs_rect().expect("the inputs' scroll area");
        let image = h.render().expect("the picture");
        let ppp = h.ctx.pixels_per_point();
        let fill = voxstrata_ui::theme(&h.ctx).palette.panel.to_array();
        let y = ((rect.top() + 20.0) * ppp) as u32;
        let most = (((rect.right() - 8.0) * ppp) as u32..(rect.right() * ppp) as u32)
            .map(|x| {
                let at = image.get_pixel(x, y).0;
                (0..3).map(|c| at[c].abs_diff(fill[c])).max().unwrap_or(0)
            })
            .max();
        assert!(
            most > Some(40),
            "dark {dark}: the scroll bar at the right of {rect:?}: {most:?}"
        );
    }
}

#[test]
fn the_progress_ends_with_the_inputs_and_its_empty_track_shows() {
    // the count at the progress' right end stands clear of the panel's edge, with the inputs'
    // fields, and the track of a run not begun reads on the panel in both themes
    for dark in [true, false] {
        let (mut h, _worker) = harness("scene=hcc");
        if !dark {
            h.state_mut().set_light();
        }
        h.set_size(egui::vec2(1280.0, 800.0));
        ready(&mut h);
        for _ in 0..4 {
            h.step();
        }
        let field = h
            .get_by_role_and_label(Role::SpinButton, "Inlet pressure (Pa)")
            .rect();
        let bar = h.get_by_role(Role::ProgressIndicator).rect();
        let image = h.render().expect("the picture");
        let ppp = h.ctx.pixels_per_point();
        let fill = voxstrata_ui::theme(&h.ctx).palette.panel.to_array();
        let at = image
            .get_pixel(
                ((bar.left() + 20.0) * ppp) as u32,
                (bar.center().y * ppp) as u32,
            )
            .0;
        let off = (0..3).map(|c| at[c].abs_diff(fill[c])).max();
        assert!(
            off >= Some(16),
            "dark {dark}: the empty track {at:?} on {fill:?}"
        );
        assert!(
            (bar.right() - field.right()).abs() <= 1.0,
            "dark {dark}: the progress {bar:?} ends with the fields {field:?}"
        );
    }
}

#[test]
fn the_form_takes_the_room_its_actions_leave() {
    // before a run the actions keep no room for what it will say: the inputs have it, down to
    // the time's section at 1280 x 800
    let (mut h, _worker) = harness("scene=hcc&hcc.days=1");
    h.set_size(egui::vec2(1280.0, 800.0));
    ready(&mut h);
    for _ in 0..6 {
        h.step();
    }
    let button = |h: &Harness<'static, StudioApp>, name: &str| {
        h.get_by_role_and_label(Role::Button, name).rect()
    };
    let parts = [
        h.get_by_label(panel(&h).status()).rect(),
        h.get_by_label(&panel(&h).mode_line()).rect(),
        h.get_by_role(Role::ProgressIndicator).rect(),
        button(&h, "Run"),
        button(&h, "Download ZIP"),
    ];
    let mut order = parts;
    order.sort_by(|a, b| a.top().total_cmp(&b.top()));
    for pair in order.windows(2) {
        assert!(
            pair[1].top() - pair[0].bottom() <= 24.0,
            "no empty room between {:?} and {:?}",
            pair[0],
            pair[1]
        );
    }
    let inputs = panel(&h).inputs_rect().expect("the inputs");
    let time = h.get_by_role_and_label(Role::Label, "Time").rect();
    assert!(
        inputs.contains_rect(time),
        "the time's section {time:?} in view in {inputs:?}"
    );
    // Run pressed, its lines take their room above the buttons: Stop stays under the pointer
    let stop = button(&h, "Stop");
    h.get_by_role_and_label(Role::Button, "Run").click();
    for _ in 0..6 {
        h.step();
    }
    assert_eq!(panel(&h).phase(), Phase::Loading);
    let now = button(&h, "Stop");
    assert!(
        (now.min - stop.min).length() <= 0.5,
        "Stop where it was: {stop:?} then {now:?}"
    );
}

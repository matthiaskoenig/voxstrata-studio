//! The builder where no disk is: a study in the link, from an address, a folder or a ZIP archive,
//! its draft, and its check in the page's worker.

mod common;

#[path = "common/build.rs"]
mod build;
#[path = "common/archive.rs"]
mod zips;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pollster::block_on;
use serde_json::{Value, json};
use voxstrata_devhost::{Served, serve};
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::{Checked, Checker};
use voxstrata_doc::builder::facts::{Facts, FileFact, MapFact, MapFault, MeshTag};
use voxstrata_doc::command::{At, Part};
use voxstrata_studio::bridge::{decode, encode};
use voxstrata_studio::builder::checks::{self, CheckAsk, CheckId, CheckSaid, Checks, WorkerChecks};
use voxstrata_studio::builder::draft::{Draft, Drafts, Unfit};
use voxstrata_studio::builder::files::Files as _;
use voxstrata_studio::builder::gather::{
    Entry, Room, Shelf, Unread, Web, Zipped, candidates, gather,
};
use voxstrata_studio::builder::{Files, Place};
use voxstrata_studio::mesh_worker::{Answered, FromMesh, ToMesh};
use voxstrata_studio::unzip::{Limits, unzip};
use voxstrata_studio::zip::{Part as Bytes, joined};
use voxstrata_studio::{PageLink, PageStudies, StudioApp};

// --- the check in the page's worker ---------------------------------------------------------------

fn id(revision: u64) -> CheckId {
    CheckId {
        document: 3,
        revision,
        facts: 7,
    }
}

/// The channel, with all that can be known of its files.
fn the_channel() -> (Value, Value, Facts) {
    let root = tempfile::tempdir().unwrap();
    let path = build::study::channel(root.path());
    let cell = std::fs::read(path.with_file_name("cell.xml")).unwrap();
    let model = voxstrata_io::sbml::read(&cell).unwrap();
    let scene = build::json_of(&path.with_file_name("scene.json"));
    let facts = Facts {
        files: [(At::new(Part::Study, "/cells/model"), FileFact::Found)].into(),
        model: Some(Arc::new(model)),
        ..Facts::default()
    };
    (build::json_of(&path), scene, facts)
}

/// A study as the HCC models are: vessels, terminal conductances, a tumour of exclusive voxels,
/// numbers that a text rounds, a map of which a value is infinite, and faults of every kind.
fn an_hcc_study() -> (Value, Value, Facts) {
    let study = json!({
        "version": "study/1",
        "scene": "scene.json",
        "fields": [{
            "id": "drug", "diffusion": 100.0, "source": 0.0, "decay": 0.0, "porosity": 0.2,
            "initial": 0.0, "advection": true,
            "boundaries": [{"tag": "A_root", "dirichlet": 4e-06}, {"tag": "P_root", "dirichlet": 4e-06}],
        }],
        "perfusion": {
            "viscosity": 0.0024, "k_across": 2000.0,
            "boundaries": [{"tag": "V_root", "pressure": 540.4}],
            "terminal_conductance_total_um3_per_s_pa": {"A": 77710000, "P": 4467000000u64, "V": 1.0 / 3.0},
        },
        "cells": {
            "model": "cell.xml", "time_unit_s": 60,
            "species": [{"species": "D_blood", "field": "drug"}],
            "volumes": {"blood": "V_blood", "cells": "V_cells", "voxel": "V_voxel"},
            "parameters": [
                {"id": "kg", "value": 1.995818057244304e-06}, {"id": "kd", "value": 0.00028651090647357444},
            ],
            "split_step": 3600, "rtol": 1e-08, "atol": 1e-12, "outputs": [],
        },
        "voxel": {
            "exclusive": {
                "version": "exclusive/1", "coupling": "fixed_vascular", "seed": 42, "step_s": 3600,
                "tumor_fraction": 1.0, "resistant_fraction": 0.35323324459385824,
                "center_um": [50000, 50000, 10000], "semiaxes_um": [10000, 8000, 6000],
                "rotation_deg": [0, 0, 0],
            },
            "precision": "double", "curve_dt": 3600,
        },
        "time": {"end": 2419200, "dt": 1800.0, "adaptive": false, "outputs": [0, 3600, 2419200]},
    });
    let scene = json!({
        "version": "scene/1", "dimension": 3, "units": {"length": "um"},
        "mesh": {"format": "avascular", "bounds_um": [[0, 0, 0], [3000.0, 3000.0, 300.0]], "voxel_um": 150.0},
    });
    let (_, _, channel) = the_channel();
    let mut model = channel.model.unwrap().as_ref().clone();
    model.compartments[0].size = Some(f64::INFINITY);
    model
        .parameters
        .iter_mut()
        .take(1)
        .for_each(|p| p.value = Some(0.1 + 0.2));
    let facts = Facts {
        files: [
            (At::new(Part::Study, "/cells/model"), FileFact::Found),
            (At::new(Part::Scene, "/vessels"), FileFact::Missing),
            (
                At::new(Part::Scene, "/maps/0/path"),
                FileFact::Unreadable("why".into()),
            ),
            (
                At::new(Part::Scene, "/maps/1/path"),
                FileFact::NotDrawn("why".into()),
            ),
            (At::new(Part::Scene, "/maps/2/path"), FileFact::Reading),
        ]
        .into(),
        model: Some(Arc::new(model)),
        mesh_tags: Some(vec![MeshTag {
            name: "wall".into(),
            dim: 2,
        }]),
        maps: [
            ("a".into(), MapFact::Range([f64::NEG_INFINITY, 1.0 / 3.0])),
            ("b".into(), MapFact::Range([-0.5, f64::INFINITY])),
            ("c".into(), MapFact::Reading),
            ("d".into(), MapFact::Empty),
            ("e".into(), MapFact::Failed),
        ]
        .into(),
        map_faults: [
            ("a".into(), MapFault::Broken("why".into())),
            ("b".into(), MapFault::NotDrawn("why".into())),
            ("d".into(), MapFault::Empty),
        ]
        .into(),
    };
    (study, scene, facts)
}

/// The page's worker: what it answers to the bytes of a message.
fn worker(request: &[u8]) -> Vec<u8> {
    match decode::<ToMesh>(request).unwrap() {
        ToMesh::Check(ask) => encode(&FromMesh::Checked(checks::answer(&ask))),
        other => panic!("{other:?}"),
    }
}

fn answered(request: Vec<u8>) -> Answered {
    Box::pin(async move { Ok(worker(&request)) })
}

/// The answer of `checks`, once there.
fn wait_for(checks: &mut dyn Checks) -> (CheckId, Checked) {
    let start = Instant::now();
    loop {
        if let Some(said) = checks.take() {
            return said;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no answer");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_check_crosses_to_the_worker_and_back_whole() {
    let checker = Checker::new();
    for (name, (study, scene, facts)) in [("channel", the_channel()), ("hcc", an_hcc_study())] {
        // the question whole, with what JSON has no number for
        let ask = CheckAsk {
            id: id(1),
            study: study.clone(),
            scene: scene.clone(),
            facts: facts.clone(),
        };
        let crossed: CheckAsk = serde_json::from_slice(&serde_json::to_vec(&ask).unwrap()).unwrap();
        assert_eq!(crossed.facts, facts, "{name}");
        assert_eq!(crossed.study.to_string(), study.to_string(), "{name}");
        assert_eq!(crossed.scene.to_string(), scene.to_string(), "{name}");

        // and the answer
        let expected = checker.check(&study, &scene, &facts);
        assert!(
            expected.study.is_some() && expected.scene.is_some(),
            "{name}: {expected:?}"
        );
        let mut checks = WorkerChecks::new(egui::Context::default(), answered);
        checks.ask(id(1), study, scene, facts);
        let (of, checked) = wait_for(&mut checks);
        assert_eq!(of, id(1));
        assert_eq!(checked, expected, "{name}");
        assert_eq!(checked.counts(), expected.counts(), "{name}");
        assert_eq!(checks.word(), None);
    }
}

#[test]
fn the_messages_a_check_does_not_list_cross_with_it() {
    let (mut study, scene, facts) = the_channel();
    let field = study["fields"][0].clone();
    let mut bad = field.clone();
    bad["diffusion"] = json!(-1);
    study["fields"] = Value::Array(vec![bad; 300]);
    let expected = Checker::new().check(&study, &scene, &facts);
    assert!(
        expected.errors() > expected.messages.len(),
        "{}",
        expected.errors()
    );
    let ask = CheckAsk {
        id: id(1),
        study,
        scene,
        facts,
    };
    let said = checks::answer(&serde_json::to_vec(&ask).unwrap());
    let said: CheckSaid = serde_json::from_slice(&said).unwrap();
    assert_eq!(said.checked.errors(), expected.errors());
    assert_eq!(said.checked, expected);
}

#[test]
fn one_check_is_in_the_worker_at_a_time_and_the_newest_waits() {
    static ASKED: Mutex<Vec<CheckId>> = Mutex::new(Vec::new());
    static GATE: AtomicUsize = AtomicUsize::new(0);
    fn held(request: Vec<u8>) -> Answered {
        let Ok(ToMesh::Check(ask)) = decode(&request) else {
            panic!()
        };
        let ask: CheckAsk = serde_json::from_slice(&ask).unwrap();
        let mut asked = ASKED.lock().unwrap();
        asked.push(ask.id);
        let of = asked.len();
        Box::pin(async move {
            while GATE.load(Ordering::SeqCst) < of {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(worker(&request))
        })
    }
    let (study, scene, facts) = the_channel();
    let mut checks = WorkerChecks::new(egui::Context::default(), held);
    for revision in 1..=4 {
        checks.ask(id(revision), study.clone(), scene.clone(), facts.clone());
    }
    // the first is in the worker, the next two were overtaken while it was
    let start = Instant::now();
    while ASKED.lock().unwrap().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(*ASKED.lock().unwrap(), [id(1)]);
    assert!(checks.take().is_none());
    GATE.store(1, Ordering::SeqCst);
    // the answer of the first is of a study that is no more: not handed over
    let start = Instant::now();
    while ASKED.lock().unwrap().len() < 2 {
        assert!(checks.take().is_none());
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(*ASKED.lock().unwrap(), [id(1), id(4)]);
    GATE.store(2, Ordering::SeqCst);
    assert_eq!(wait_for(&mut checks).0, id(4));
    assert!(checks.take().is_none());
}

#[test]
fn a_worker_that_is_gone_is_said_and_the_page_checks() {
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    fn gone(_: Vec<u8>) -> Answered {
        ASKED.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err("the mesh worker stopped answering".to_owned()) })
    }
    let (study, scene, facts) = the_channel();
    let expected = Checker::new().check(&study, &scene, &facts);
    let mut checks = WorkerChecks::new(egui::Context::default(), gone);
    for revision in 1..=2 {
        checks.ask(id(revision), study.clone(), scene.clone(), facts.clone());
        assert_eq!(wait_for(&mut checks), (id(revision), expected.clone()));
    }
    assert_eq!(ASKED.load(Ordering::SeqCst), 1, "it is not asked again");
    let word = checks.word().expect("it is said");
    assert!(
        word.contains("the mesh worker stopped answering") && word.contains("The page checks"),
        "{word}"
    );
    assert_eq!(checks.word(), None, "once");
}

#[test]
fn an_answer_that_does_not_read_is_checked_on_the_page() {
    fn garbled(_: Vec<u8>) -> Answered {
        Box::pin(async { Ok(encode(&FromMesh::Checked(b"{".to_vec()))) })
    }
    let (study, scene, facts) = the_channel();
    let expected = Checker::new().check(&study, &scene, &facts);
    let mut checks = WorkerChecks::new(egui::Context::default(), garbled);
    checks.ask(id(1), study, scene, facts);
    assert_eq!(wait_for(&mut checks), (id(1), expected));
    // and a question that does not read is answered with nothing, not with a panic
    assert!(checks::answer(b"{").is_empty());
}

// --- the files of a study, from an address, a ZIP archive or a folder ----------------------------

/// The channel's folder, served.
fn served() -> (tempfile::TempDir, Served) {
    let root = tempfile::tempdir().unwrap();
    build::study::channel(root.path());
    let host = serve(root.path().to_owned(), 0).unwrap();
    (root, host)
}

/// Changes the JSON of the file `path`.
fn change(path: &Path, change: impl FnOnce(&mut Value)) {
    let mut value = build::json_of(path);
    change(&mut value);
    std::fs::write(path, value.to_string()).unwrap();
}

fn from_address(address: &str) -> Result<(StudyDoc, Files), String> {
    let (web, study) = Web::new(address)?;
    block_on(gather(&web, &study))
}

/// What is known of each file `doc` names, by its path as it is written.
fn known(doc: &StudyDoc, files: &Files) -> Vec<(String, FileFact)> {
    let facts = block_on(files.facts(files.named(doc)));
    let fact = |at: &At| facts.files.get(at).cloned();
    let of = doc.side_files().into_iter();
    of.filter_map(|f| Some((f.path.clone(), fact(&f.at)?)))
        .collect()
}

fn unreadable(doc: &StudyDoc, files: &Files, path: &str) -> String {
    match known(doc, files).into_iter().find(|(of, _)| of == path) {
        Some((_, FileFact::Unreadable(why))) => why,
        other => panic!("{path}: {other:?}"),
    }
}

/// The requests a host got, each its first line and all of it in small letters.
fn asked(host: &Served) -> Vec<(String, String)> {
    let line = |text: &str| text.lines().next().unwrap_or_default().to_owned();
    let all = host.asked.try_iter();
    all.map(|text| (line(&text), text.to_ascii_lowercase()))
        .collect()
}

#[test]
fn a_study_from_an_address_is_read_without_a_token() {
    let (root, host) = served();
    let (doc, files) = from_address(&host.url("/channel/study.json?v=1")).unwrap();
    let there = |name: &str| std::fs::read(root.path().join("channel").join(name)).unwrap();
    assert_eq!(doc.on_disk(Part::Study).unwrap(), there("study.json"));
    assert_eq!(doc.on_disk(Part::Scene).unwrap(), there("scene.json"));
    assert_eq!(files.get("cell.xml").unwrap()[..], there("cell.xml"));
    assert_eq!(
        known(&doc, &files),
        [("cell.xml".to_owned(), FileFact::Found)]
    );

    let asked = asked(&host);
    let lines: Vec<&str> = asked.iter().map(|(line, _)| line.as_str()).collect();
    assert_eq!(
        lines,
        [
            "GET /channel/study.json?v=1 HTTP/1.1",
            "GET /channel/scene.json HTTP/1.1",
            "GET /channel/cell.xml HTTP/1.1",
        ]
    );
    for (_, text) in &asked {
        assert!(
            !text.contains("authorization") && !text.contains("cookie"),
            "{text}"
        );
    }
}

#[test]
fn a_side_file_of_another_origin_is_refused() {
    let (root, host) = served();
    let (_other_root, other) = served();
    let elsewhere = other.url("/channel/cell.xml");
    let study = root.path().join("channel/study.json");
    change(&study, |s| s["cells"]["model"] = json!(elsewhere));
    let (doc, files) = from_address(&host.url("/channel/study.json")).unwrap();
    let why = unreadable(&doc, &files, &elsewhere);
    assert!(why.contains(&other.url("")), "{why}");
    assert!(asked(&other).is_empty(), "it was asked for");

    // one that a redirect leads there
    let port = other.port;
    let away = format!("/to/{port}/channel/study.json");
    let why = from_address(&host.url(&away)).err().unwrap();
    assert!(why.contains("another address"), "{why}");

    // the scene of another host opens nothing
    change(&study, |s| {
        s["scene"] = json!(other.url("/channel/scene.json"))
    });
    let why = from_address(&host.url("/channel/study.json"))
        .err()
        .unwrap();
    assert!(why.contains(&other.url("")), "{why}");
    assert!(asked(&other).is_empty());
}

#[test]
fn a_redirect_leads_to_no_file() {
    let (root, host) = served();
    let (_other_root, other) = served();
    let cell = root.path().join("channel/cell.xml");
    std::fs::create_dir(root.path().join("secret")).unwrap();
    std::fs::rename(&cell, root.path().join("secret/cell.xml")).unwrap();
    // out of the folder of the study, and to another host
    for to in [host.url("/secret/cell.xml"), other.url("/channel/cell.xml")] {
        std::fs::write(root.path().join("channel/cell.xml.redirect"), &to).unwrap();
        asked(&host);
        let (doc, files) = from_address(&host.url("/channel/study.json")).unwrap();
        assert!(files.get("cell.xml").is_none(), "{to} was read");
        let why = unreadable(&doc, &files, "cell.xml");
        assert!(why.contains("sends the reader on"), "{why}");
        assert!(asked(&other).is_empty(), "the other host was asked");
        let own = asked(&host);
        assert!(
            !own.iter().any(|(line, _)| line.contains("secret")),
            "{own:?}"
        );
    }
}

#[test]
fn the_metadata_of_a_map_have_a_limit_of_their_own() {
    let (root, host) = served();
    let dir = root.path().join("channel");
    change(&dir.join("scene.json"), |s| {
        s["maps"] = json!([{"id": "m", "path": "map.zarr", "units": "1", "um_per_px": 1.0,
            "origin_um": [0, 0]}]);
    });
    let map = voxstrata_io::testing::MapBuilder::new([4, 4], |r, c| (r + c) as f64);
    map.write(&dir.join("map.zarr"));
    let mut meta = map.metadata().to_string().into_bytes();
    meta.resize((1 << 20) + 1, b' ');
    std::fs::write(dir.join("map.zarr/zarr.json"), &meta).unwrap();
    let (doc, files) = from_address(&host.url("/channel/study.json")).unwrap();
    let why = unreadable(&doc, &files, "map.zarr");
    assert!(why.contains("1 MiB"), "{why}");
}

#[test]
fn a_side_file_stays_in_the_folder_of_its_study() {
    let (root, host) = served();
    std::fs::write(root.path().join("secret.xml"), "x").unwrap();
    std::fs::create_dir(root.path().join("channel/models")).unwrap();
    std::fs::copy(
        root.path().join("channel/cell.xml"),
        root.path().join("channel/models/cell.xml"),
    )
    .unwrap();
    let study = root.path().join("channel/study.json");
    let own = host.url("/channel/models/cell.xml");
    for path in [
        "models/cell.xml",
        "./models//cell.xml",
        "models/../models/cell.xml",
        &own,
    ] {
        change(&study, |s| s["cells"]["model"] = json!(path));
        let (doc, files) = from_address(&host.url("/channel/study.json")).unwrap();
        assert_eq!(
            known(&doc, &files),
            [(path.to_owned(), FileFact::Found)],
            "{path}"
        );
        assert!(files.get("models/cell.xml").is_some(), "{path}");
    }
    asked(&host);
    for (path, says) in [
        ("../secret.xml", "out of the folder"),
        ("models/../../secret.xml", "out of the folder"),
        ("%2e%2e/secret.xml", ""),
        ("/etc/passwd", "absolute path"),
        ("C:\\cell.xml", "absolute path"),
        ("models\\cell.xml", "backslash"),
        ("file:///etc/passwd", "file:"),
        ("data:text/xml,x", "no name of a file"),
        ("a\u{0}b", "no name of a file"),
    ] {
        change(&study, |s| s["cells"]["model"] = json!(path));
        let (doc, files) = from_address(&host.url("/channel/study.json")).unwrap();
        if says.is_empty() {
            // (it is the name of a file, and no such file is there)
            assert_eq!(known(&doc, &files), [(path.to_owned(), FileFact::Missing)]);
        } else {
            let why = unreadable(&doc, &files, path);
            assert!(why.contains(says), "{path}: {why}");
        }
        for (line, _) in asked(&host) {
            assert!(
                !line.contains("secret.xml") || line.contains("%252e"),
                "{line}"
            );
            assert!(!line.contains("passwd"), "{line}");
        }
    }
}

#[test]
fn a_study_that_does_not_come_says_why() {
    let (root, host) = served();
    let why = |address: &str| from_address(address).err().unwrap();
    assert_eq!(
        why(&host.url("/locked/channel/study.json")),
        "The study needs a sign-in: download it and open it as a ZIP."
    );
    let gone = host.url("/channel/other.json");
    assert_eq!(why(&gone), format!("There is no file {gone}."));
    std::fs::remove_file(root.path().join("channel/scene.json")).unwrap();
    let no_scene = why(&host.url("/channel/study.json"));
    assert!(
        no_scene.contains("scene.json, which is not there"),
        "{no_scene}"
    );
    let silent = why("http://127.0.0.1:1/study.json");
    assert!(silent.contains("127.0.0.1:1"), "{silent}");
}

#[test]
fn a_study_that_is_too_large_is_refused_by_name() {
    let (root, host) = served();
    let path = root.path().join("channel/study.json");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len((32 << 20) + 1).unwrap();
    let why = from_address(&host.url("/channel/study.json"))
        .err()
        .unwrap();
    assert!(
        why.contains("study.json") && why.contains("32 MiB"),
        "{why}"
    );
}

/// The archive of the channel, the files called as `name` says.
fn zipped(name: impl Fn(&str) -> String) -> Vec<u8> {
    let root = tempfile::tempdir().unwrap();
    let dir = build::study::channel(root.path())
        .parent()
        .unwrap()
        .to_owned();
    let files = ["study.json", "scene.json", "cell.xml"];
    let entry = |of: &&str| zips::entry(&name(of), &std::fs::read(dir.join(of)).unwrap());
    zips::zip(&files.iter().map(entry).collect::<Vec<_>>())
}

fn unzipped(archive: Vec<u8>) -> Zipped {
    block_on(Zipped::open(archive.into())).unwrap()
}

#[test]
fn the_study_of_an_archive_is_at_its_root_or_is_chosen() {
    let root = unzipped(zipped(str::to_owned));
    assert_eq!(block_on(candidates(&root)).unwrap(), ["study.json"]);
    let (doc, files) = block_on(gather(&root, "study.json")).unwrap();
    assert_eq!(
        known(&doc, &files),
        [("cell.xml".to_owned(), FileFact::Found)]
    );

    // in a folder of it, as a folder is packed
    let below = unzipped(zipped(|name| format!("channel/{name}")));
    assert_eq!(
        block_on(candidates(&below)).unwrap(),
        ["channel/study.json"]
    );
    let (doc, files) = block_on(gather(&below, "channel/study.json")).unwrap();
    assert_eq!(
        known(&doc, &files),
        [("cell.xml".to_owned(), FileFact::Found)]
    );
    assert!(files.get("channel/cell.xml").is_some());

    // several: all of them, to choose from
    let study = build::study::study();
    let several = unzipped(zips::zip(&[
        zips::entry("b.study.json", study.as_bytes()),
        zips::entry("a.study.json", study.as_bytes()),
        zips::entry("scene.json", b"{}"),
    ]));
    let found = block_on(candidates(&several)).unwrap();
    assert_eq!(found, ["a.study.json", "b.study.json"]);

    // what a Mac packs beside the files, and what is hidden, is none
    let entry = |name: &str| zips::entry(name, study.as_bytes());
    let mac = unzipped(zips::zip(&[
        entry("doses/4nM.study.json"),
        entry("doses/.old.study.json"),
        entry("__MACOSX/doses/._4nM.study.json"),
        entry("__MACOSX/doses/4nM.study.json"),
    ]));
    let found = block_on(candidates(&mac)).unwrap();
    assert_eq!(found, ["doses/4nM.study.json"]);

    // one that is called otherwise is found by what it holds
    let other = unzipped(zipped(|name| name.replace("study.json", "liver.json")));
    assert_eq!(block_on(candidates(&other)).unwrap(), ["liver.json"]);
    let none = unzipped(zips::zip(&[zips::entry("scene.json", b"{}")]));
    let why = block_on(candidates(&none)).unwrap_err();
    assert!(why.contains("no study"), "{why}");
}

#[test]
fn a_study_holds_what_it_names_and_no_more() {
    let mut entries = vec![zips::entry("notes.txt", b"not named")];
    let root = tempfile::tempdir().unwrap();
    let dir = build::study::channel(root.path())
        .parent()
        .unwrap()
        .to_owned();
    change(&dir.join("scene.json"), |s| {
        s["maps"] = json!([{"id": "m", "path": "map.zarr", "units": "1", "um_per_px": 1.0,
            "origin_um": [0, 0]}]);
    });
    voxstrata_io::testing::MapBuilder::new([4, 4], |r, c| (r + c) as f64)
        .write(&dir.join("map.zarr"));
    let mut folders = vec![dir.clone()];
    while let Some(folder) = folders.pop() {
        for there in std::fs::read_dir(folder).unwrap() {
            let path = there.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(&dir).unwrap().to_str().unwrap();
            let name = name.replace('\\', "/");
            entries.push(zips::stored(&name, &std::fs::read(&path).unwrap()));
        }
    }
    let shelf = unzipped(zips::zip(&entries));
    let (doc, files) = block_on(gather(&shelf, "study.json")).unwrap();
    assert!(files.get("notes.txt").is_none());
    assert!(files.get("map.zarr/zarr.json").is_some());
    let of = known(&doc, &files);
    assert!(
        of.iter().all(|(_, fact)| *fact == FileFact::Found),
        "{of:?}"
    );
    assert_eq!(of.len(), 2);
    assert!(files.map("map.zarr".into()).is_some());

    // the same from a host, which lists no files: the chunks are told by the metadata
    let host = serve(root.path().to_owned(), 0).unwrap();
    let (_, there) = from_address(&host.url("/channel/study.json")).unwrap();
    assert_eq!(there.paths(), files.paths());
}

// --- the window of a page -------------------------------------------------------------------------

/// A draft that is kept: its number and its bytes.
type Kept = (u64, Vec<u8>);

/// A file: its name and its bytes.
type Named = (String, Vec<u8>);

/// The drafts a browser keeps, the newest last, by their bytes; its note, and what it refuses.
#[derive(Clone, Default)]
struct Browser {
    kept: Arc<Mutex<Vec<Kept>>>,
    note: Arc<Mutex<Option<Vec<u8>>>>,
    refuses: Arc<Mutex<Option<String>>>,
    puts: Arc<AtomicUsize>,
}

impl Drafts for Browser {
    fn put(&self, draft: Draft) -> voxstrata_data::BoxFuture<'static, Result<(), String>> {
        let it = self.clone();
        Box::pin(async move {
            if let Some(why) = it.refuses.lock().unwrap().clone() {
                return Err(why);
            }
            it.puts.fetch_add(1, Ordering::SeqCst);
            assert!(draft.is_whole());
            let mut kept = it.kept.lock().unwrap();
            kept.retain(|(id, _)| *id != draft.id);
            kept.push((draft.id, joined(&draft.parts())));
            Ok(())
        })
    }

    fn newest(
        &self,
        skip: Vec<u64>,
    ) -> voxstrata_data::BoxFuture<'static, Result<Option<Draft>, Unfit>> {
        let mut kept = self.kept.lock().unwrap();
        if let Some(note) = self.note.lock().unwrap().take() {
            let mut note = Draft::read(&note).unwrap();
            if let Some(at) = kept.iter().position(|(id, _)| *id == note.id) {
                note = note.joined(Draft::read(&kept.remove(at).1).unwrap());
            }
            assert!(note.is_whole());
            kept.push((note.id, joined(&note.parts())));
        }
        let newest = kept.iter().rev().find(|(id, _)| !skip.contains(id));
        let newest = newest.map(|(id, bytes)| {
            let id = Some(*id);
            Draft::read(bytes).map_err(|why| Unfit { id, why })
        });
        Box::pin(std::future::ready(newest.transpose()))
    }

    fn clear(&self, id: u64) -> voxstrata_data::BoxFuture<'static, Result<(), String>> {
        let kept = self.kept.clone();
        Box::pin(async move {
            kept.lock().unwrap().retain(|(of, _)| *of != id);
            Ok(())
        })
    }

    fn note(&self, draft: &Draft) -> bool {
        let refuses = self.refuses.lock().unwrap().is_some();
        if !refuses {
            *self.note.lock().unwrap() = Some(joined(&draft.parts()));
        }
        !refuses
    }
}

impl Browser {
    fn keeps(&self) -> bool {
        !self.kept.lock().unwrap().is_empty()
    }
}

/// The folders of this machine, as a browser gives one that was chosen.
struct Folder(std::path::PathBuf);

impl Shelf for Folder {
    fn read<'a>(
        &'a self,
        path: &'a str,
        room: Room<'a>,
    ) -> voxstrata_data::BoxFuture<'a, Result<Bytes, Unread>> {
        let read = match std::fs::read(self.0.join(path)) {
            Err(_) => Err(Unread::Missing),
            Ok(bytes) if !room(bytes.len() as u64) => Err(Unread::NoRoom),
            Ok(bytes) => Ok(bytes.into()),
        };
        Box::pin(std::future::ready(read))
    }

    fn list<'a>(
        &'a self,
        path: &'a str,
    ) -> voxstrata_data::BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>> {
        let entries = std::fs::read_dir(self.0.join(path)).map(|entries| {
            let entries = entries.map(|entry| entry.unwrap());
            let entry = |e: std::fs::DirEntry| Entry {
                name: e.file_name().into_string().unwrap(),
                folder: e.path().is_dir(),
            };
            entries.map(entry).collect()
        });
        Box::pin(std::future::ready(
            entries.map(Some).map_err(|_| Unread::Missing),
        ))
    }
}

/// What a page gives the window: the archives picked one after another, and those downloaded.
#[derive(Clone, Default)]
struct Page {
    picks: Arc<Mutex<Vec<Named>>>,
    folder: Option<std::path::PathBuf>,
    saved: Arc<Mutex<Vec<Named>>>,
    refuses: Arc<Mutex<Option<String>>>,
    /// How many questions for an archive get no answer.
    silent: Arc<AtomicUsize>,
    browser: Browser,
}

impl Page {
    fn studies(&self) -> PageStudies {
        let (picks, saved, refuses) =
            (self.picks.clone(), self.saved.clone(), self.refuses.clone());
        let silent = self.silent.clone();
        PageStudies {
            pick_archive: Box::new(move || {
                let less = |n: usize| n.checked_sub(1);
                if silent
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, less)
                    .is_ok()
                {
                    return Box::pin(std::future::pending());
                }
                let pick = picks.lock().unwrap().pop().map(Ok);
                Box::pin(std::future::ready(pick))
            }),
            folder: Box::new(|path| Arc::new(Folder(path))),
            save_archive: Arc::new(move |name, parts| {
                let done = match refuses.lock().unwrap().clone() {
                    Some(why) => Err(why),
                    None => {
                        saved.lock().unwrap().push((name, joined(&parts)));
                        Ok(())
                    }
                };
                Box::pin(std::future::ready(done))
            }),
            drafts: Some(std::rc::Rc::new(self.browser.clone())),
            when: |ms| {
                if ms > 1e12 {
                    "10:42".into()
                } else {
                    format!("{ms}")
                }
            },
        }
    }

    /// The window of a page whose address has the query `query`.
    fn opens(&self, query: &str) -> build::Window {
        self.opens_sized(query, [1440.0, 900.0])
    }

    fn opens_sized(&self, query: &str, size: [f32; 2]) -> build::Window {
        let (studies, link) = (self.studies(), PageLink::read(query));
        let folder = self.folder.clone();
        let mut h = build::harness(size, move |cc| {
            let app = StudioApp::start(cc, None)
                .unwrap()
                .with_page_studies(studies);
            let app = app.with_link_base("https://h/studio/");
            let picked = move |_| -> voxstrata_data::BoxFuture<'static, _> {
                Box::pin(std::future::ready(folder.clone()))
            };
            app.with_folder_picker(Box::new(picked))
                .with_view(link, None)
        });
        h.step();
        // (no longer than it takes: a message goes after a while)
        build::until(&mut h, "the window", |h| h.state().settled());
        h.step();
        h
    }

    fn picks(self, name: &str, archive: Vec<u8>) -> Page {
        self.picks.lock().unwrap().push((name.into(), archive));
        self
    }

    fn saved(&self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut *self.saved.lock().unwrap())
    }
}

fn bytes_of(h: &build::Window, part: Part) -> Vec<u8> {
    h.state().builder().unwrap().doc.bytes(part)
}

fn study_name(h: &build::Window) -> String {
    h.state().builder().expect("a study is open").name()
}

fn edit(h: &mut build::Window, end: f64) {
    // (its outputs end where it does)
    let mut command = build::set("/time/end", json!(end));
    command
        .edits
        .extend(build::set("/time/outputs", json!([0, end])).edits);
    h.state_mut().edit_study(command);
    h.step();
}

/// Lets `s` seconds of the window's clock go by.
fn wait(h: &mut build::Window, s: f64) {
    let start = h.ctx.input(|i| i.time);
    while h.ctx.input(|i| i.time) < start + s {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Steps until the browser keeps a draft, or keeps none any more.
fn until_kept(h: &mut build::Window, page: &Page, kept: bool) {
    build::until(h, "the draft", |_| page.browser.keeps() == kept);
}

fn the_files(archive: &[u8]) -> Vec<(String, Vec<u8>)> {
    unzip(archive, Limits::default()).unwrap()
}

#[test]
fn a_study_saved_as_zip_opens_again_as_the_same_bytes() {
    let (root, host) = served();
    let page = Page::default();
    let mut h = page.opens(&format!("builder={}", host.url("/channel/study.json")));
    assert_eq!(study_name(&h), "channel");
    assert!(!build::unsaved(&h));
    assert_eq!(
        build::value(&h, "/fields/0/id"),
        json!("S"),
        "{:?}",
        build::words(&h)
    );
    edit(&mut h, 77.0);
    assert!(build::unsaved(&h));
    let study = bytes_of(&h, Part::Study);
    build::save_keys(&mut h);
    build::until_said(&mut h, "Saved as channel.zip.");
    assert!(!build::unsaved(&h));

    let saved = page.saved();
    let [(name, archive)] = saved.as_slice() else {
        panic!("{}", saved.len())
    };
    assert_eq!(name, "channel.zip");
    let there = |name: &str| std::fs::read(root.path().join("channel").join(name)).unwrap();
    assert_eq!(
        the_files(archive),
        [
            ("cell.xml".to_owned(), there("cell.xml")),
            ("scene.json".to_owned(), there("scene.json")),
            ("study.json".to_owned(), study.clone()),
        ]
    );

    // the same study is the same archive
    build::palette(&mut h, "Download as ZIP");
    build::settle(&mut h);
    assert_eq!(page.saved(), saved);

    // and opened again it is the same study
    let again = Page::default().picks("channel.zip", archive.clone());
    let mut h = again.opens("");
    build::click(&mut h, "Open study ZIP");
    build::until(&mut h, "the study", |h| h.state().builder().is_some());
    build::settle(&mut h);
    assert_eq!(study_name(&h), "channel");
    assert_eq!(bytes_of(&h, Part::Study), study);
    assert_eq!(bytes_of(&h, Part::Scene), there("scene.json"));
    let builder = h.state().builder().unwrap();
    assert!(builder.facts.model.is_some());
    assert_eq!(builder.errors(), Some(0), "{:?}", builder.current());
    build::palette(&mut h, "Download as ZIP");
    build::settle(&mut h);
    assert_eq!(again.saved(), saved);
}

#[test]
fn an_absolute_path_is_written_as_its_file_in_the_archive() {
    let folder = tempfile::tempdir().unwrap();
    let path = build::study::channel(folder.path());
    change(&path, |s| {
        s["cells"]["model"] = json!("/home/a/models/cell.xml")
    });
    let page = Page {
        folder: Some(path.parent().unwrap().to_owned()),
        ..Page::default()
    };
    let mut h = page.opens("");
    build::click(&mut h, "Open study folder");
    build::until(&mut h, "the study", |h| h.state().builder().is_some());
    build::settle(&mut h);
    build::open_messages(&mut h);
    build::assert_says(&h, "absolute path");
    build::palette(&mut h, "Download as ZIP");
    build::until_said(&mut h, "/home/a/models/cell.xml holds on one machine alone");
    let (_, archive) = page.saved().remove(0);
    let files = the_files(&archive);
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["cell.xml", "scene.json", "study.json"]);
    let study: Value = serde_json::from_slice(&files[2].1).unwrap();
    assert_eq!(study["cells"]["model"], json!("cell.xml"));
    // it is an edit like another
    assert_eq!(build::value(&h, "/cells/model"), json!("cell.xml"));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    build::settle(&mut h);
    assert_eq!(
        build::value(&h, "/cells/model"),
        json!("/home/a/models/cell.xml")
    );
}

#[test]
fn a_file_that_is_not_there_is_said_of_the_archive() {
    let page = Page::default().picks(
        "a.zip",
        zips::zip(&[
            zips::entry("study.json", build::study::study().as_bytes()),
            zips::entry(
                "scene.json",
                &std::fs::read({
                    concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/../voxstrata-doc/tests/studies/channel/scene.json"
                    )
                })
                .unwrap(),
            ),
        ]),
    );
    let mut h = page.opens("");
    build::click(&mut h, "Open study ZIP");
    build::until(&mut h, "the study", |h| h.state().builder().is_some());
    build::settle(&mut h);
    build::palette(&mut h, "Download as ZIP");
    build::until_said(&mut h, "cell.xml is not in it");
    assert_eq!(the_files(&page.saved()[0].1).len(), 2);
}

#[test]
fn a_download_the_browser_refuses_leaves_the_study_unsaved() {
    let page = Page::default();
    let mut h = page.opens("");
    build::click(&mut h, "New study");
    build::settle(&mut h);
    *page.refuses.lock().unwrap() = Some("the browser refused the file".into());
    edit(&mut h, 5.0);
    build::save_keys(&mut h);
    build::until_said(&mut h, "the browser refused the file");
    assert!(build::unsaved(&h));
    *page.refuses.lock().unwrap() = None;
    build::save_keys(&mut h);
    build::until_said(&mut h, "Saved as New study.zip.");
    assert!(!build::unsaved(&h));
    // what was asked for with it follows: a new study, once this one is saved
    edit(&mut h, 6.0);
    build::palette(&mut h, "New study");
    build::settle(&mut h);
    build::assert_says(&h, "Save the changes to New study?");
    build::click(&mut h, "Cancel");
    build::settle(&mut h);
    build::palette(&mut h, "New study");
    build::settle(&mut h);
    // (the button of the question is drawn last)
    h.key_press(egui::Key::Enter);
    build::until(&mut h, "the new study", |h| {
        h.state().builder().unwrap().doc.revision() == 0
    });
    assert_eq!(page.saved().len(), 2, "each was downloaded");
}

#[test]
fn one_of_several_studies_is_chosen() {
    let study = build::study::study();
    let scene = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../voxstrata-doc/tests/studies/channel/scene.json"
    );
    let mut entries = vec![zips::entry("scene.json", &std::fs::read(scene).unwrap())];
    for name in ["0nM.study.json", "4nM.study.json"] {
        entries.push(zips::entry(name, study.as_bytes()));
    }
    let page = Page::default()
        .picks("doses.zip", zips::zip(&entries))
        .picks("doses.zip", zips::zip(&entries));
    let mut h = page.opens("");
    build::click(&mut h, "Open study ZIP");
    build::until_said(&mut h, "Which study?");
    build::click(&mut h, "Cancel");
    build::settle(&mut h);
    assert!(h.state().builder().is_none() && !build::says(&h, "Which study?"));
    build::click(&mut h, "Open study ZIP");
    build::until_said(&mut h, "Which study?");
    build::click(&mut h, "4nM.study.json");
    build::until(&mut h, "the study", |h| h.state().builder().is_some());
    assert_eq!(study_name(&h), "4nM");
}

#[test]
fn an_archive_is_asked_for_again_where_the_browser_told_no_answer() {
    let page = Page::default().picks("channel.zip", zipped(str::to_owned));
    // (a browser that does not tell that its dialog was closed)
    page.silent.store(1, Ordering::SeqCst);
    let mut h = page.opens("");
    build::click(&mut h, "Open study ZIP");
    h.step();
    assert!(h.state().builder().is_none());
    build::click(&mut h, "Open study ZIP");
    build::until(&mut h, "the study", |h| h.state().builder().is_some());
}

#[test]
fn an_archive_that_holds_no_study_says_so() {
    for (archive, says) in [
        (b"no archive".to_vec(), "This is no ZIP archive"),
        (
            zips::zip(&[zips::entry("a.txt", b"")]),
            "There is no study in it",
        ),
        (
            zips::zip(&[zips::entry("../study.json", b"{}")]),
            "leads out of the folder",
        ),
        (
            zips::zip(&[zips::entry("study.json", b"{}")]),
            "study.json gives no version",
        ),
    ] {
        let mut h = Page::default().picks("a.zip", archive).opens("");
        build::click(&mut h, "Open study ZIP");
        build::settle(&mut h);
        build::assert_says(&h, says);
        assert!(h.state().builder().is_none());
    }
}

#[test]
fn a_draft_is_offered_after_a_reload_and_cleared_by_a_save() {
    let (_root, host) = served();
    let page = Page::default();
    let query = format!("builder={}", host.url("/channel/study.json"));
    let mut h = page.opens(&query);
    edit(&mut h, 77.0);
    let scene = json!([[0, 0, 0], [900, 100, 100]]);
    let command = voxstrata_doc::command::Command {
        edits: vec![voxstrata_doc::command::Edit::Set {
            at: At::new(Part::Scene, "/mesh/bounds_um"),
            value: scene.clone(),
        }],
        ..build::set("", json!(0))
    };
    h.state_mut().edit_study(command);
    h.step();
    until_kept(&mut h, &page, true);
    wait(&mut h, 5.0);
    assert_eq!(
        page.browser.puts.load(Ordering::SeqCst),
        1,
        "once for an edit"
    );
    let study = bytes_of(&h, Part::Study);
    drop(h);

    // the page again: the study as its address has it, and the draft beside it
    let mut h = page.opens(&query);
    assert_eq!(
        build::value(&h, "/time/end"),
        json!(20),
        "{:?}",
        build::words(&h)
    );
    let restore = "Restore the study channel of 10:42";
    build::click(&mut h, restore);
    build::settle(&mut h);
    assert_eq!(bytes_of(&h, Part::Study), study);
    assert!(build::unsaved(&h) && !build::button(&h, restore));
    let builder = h.state().builder().unwrap();
    assert!(builder.facts.model.is_some(), "its files came with it");
    assert_eq!(builder.doc.can_undo(), Some("Restore the draft"));
    // (one step, back to the study as it was opened)
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    build::settle(&mut h);
    assert!(!build::unsaved(&h));
    assert_eq!(build::value(&h, "/time/end"), json!(20));
    assert!(!page.browser.keeps(), "there is nothing to keep");
    let shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
    h.key_press_modifiers(shift, egui::Key::Z);
    until_kept(&mut h, &page, true);

    build::save_keys(&mut h);
    build::until_said(&mut h, "Saved as channel.zip.");
    build::settle(&mut h);
    assert!(!page.browser.keeps(), "it is saved");
    let h = page.opens(&query);
    assert!(!build::says(&h, "Restore the study"));
}

#[test]
fn a_draft_is_kept_as_the_page_is_hidden_and_can_be_discarded() {
    let page = Page::default();
    let mut h = page.opens("");
    build::click(&mut h, "New study");
    build::settle(&mut h);
    wait(&mut h, 3.0);
    assert!(!page.browser.keeps(), "it was not touched");
    edit(&mut h, 5.0);
    h.state_mut().keep_draft();
    build::settle(&mut h);
    assert!(page.browser.keeps());
    drop(h);
    let mut h = page.opens("");
    build::assert_says(&h, "Restore the study New study of 10:42");
    // another window keeps its own in the meantime: it is not taken away
    let theirs = page.browser.kept.lock().unwrap().clone();
    build::click(&mut h, "Discard");
    build::settle(&mut h);
    assert!(!page.browser.keeps() && !build::says(&h, "Restore the study"));
    *page.browser.kept.lock().unwrap() = theirs.into_iter().map(|(id, b)| (id + 1, b)).collect();
    build::click(&mut h, "New study");
    build::settle(&mut h);
    edit(&mut h, 6.0);
    build::save(&mut h);
    build::settle(&mut h);
    assert!(page.browser.keeps(), "a study of another window was let go");
}

#[test]
fn a_browser_that_keeps_no_draft_is_said_once() {
    let page = Page::default();
    *page.browser.refuses.lock().unwrap() = Some("there is no room left".into());
    let mut h = page.opens("");
    build::click(&mut h, "New study");
    build::settle(&mut h);
    edit(&mut h, 5.0);
    h.state_mut().keep_draft();
    h.step();
    build::until_said(&mut h, "there is no room left");
    wait(&mut h, 20.0);
    assert!(!build::says(&h, "there is no room left"));
    edit(&mut h, 6.0);
    wait(&mut h, 3.0);
    assert!(!build::says(&h, "there is no room left"), "twice");
    assert_eq!(build::value(&h, "/time/end"), json!(6.0));
}

#[test]
fn a_study_that_is_too_large_for_a_draft_is_said_once() {
    let study = build::study::study();
    let scene = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../voxstrata-doc/tests/studies/channel/scene.json"
    );
    let large = vec![0; (64 << 20) + 1];
    let archive = zips::zip(&[
        zips::entry("study.json", study.as_bytes()),
        zips::entry("scene.json", &std::fs::read(scene).unwrap()),
        zips::entry("cell.xml", &large),
    ]);
    let page = Page::default().picks("large.zip", archive);
    let mut h = page.opens("");
    build::click(&mut h, "Open study ZIP");
    build::until(&mut h, "the study", |h| h.state().builder().is_some());
    // (past what is read of a cell model as well: it is not held)
    let held = h.state().builder().unwrap();
    let Place::Memory { files, .. } = &held.place else {
        panic!()
    };
    assert_eq!(files.paths(), Vec::<&str>::new());

    // a mesh has no limit of its own
    let mut scene: Value = serde_json::from_slice(&std::fs::read(scene).unwrap()).unwrap();
    scene["mesh"] = json!({"format": "gmsh", "path": "mesh.msh"});
    let archive = zips::zip(&[
        zips::entry("study.json", study.as_bytes()),
        zips::entry("scene.json", scene.to_string().as_bytes()),
        zips::entry("mesh.msh", &large),
    ]);
    let page = Page::default().picks("large.zip", archive);
    let mut h = page.opens("");
    build::click(&mut h, "Open study ZIP");
    build::until(&mut h, "the study", |h| h.state().builder().is_some());
    edit(&mut h, 5.0);
    h.state_mut().keep_draft();
    build::until_said(&mut h, "larger than 64 MiB");
    assert!(!page.browser.keeps());
    wait(&mut h, 20.0);
    edit(&mut h, 6.0);
    wait(&mut h, 3.0);
    assert!(!build::says(&h, "larger than 64 MiB"), "twice");
}

#[test]
fn a_draft_that_is_offered_stays_until_it_is_answered() {
    let (_root, host) = served();
    let page = Page::default();
    let mut h = page.opens("");
    build::click(&mut h, "New study");
    build::settle(&mut h);
    edit(&mut h, 5.0);
    h.state_mut().keep_draft();
    build::settle(&mut h);
    drop(h);

    // another study is edited beside the offer, which is not answered
    let mut h = page.opens(&format!("builder={}", host.url("/channel/study.json")));
    build::assert_says(&h, "Restore the study New study");
    edit(&mut h, 77.0);
    h.state_mut().keep_draft();
    build::settle(&mut h);
    build::assert_says(&h, "Restore the study New study");
    drop(h);

    // both are there, one after the other: the newest first
    let mut h = page.opens("");
    build::click(&mut h, "Discard");
    build::until_said(&mut h, "Restore the study New study");
    build::click(&mut h, "Restore the study New study of 10:42");
    build::settle(&mut h);
    assert_eq!(study_name(&h), "New study");
    assert_eq!(build::value(&h, "/time/end"), json!(5.0));
    assert!(!build::says(&h, "Restore the study"));
}

#[test]
fn a_damaged_draft_that_is_found_late_takes_no_other_with_it() {
    let page = Page::default();
    let mut damaged = a_draft();
    damaged.truncate(100);
    *page.browser.kept.lock().unwrap() = vec![(1, damaged)];
    let (_root, host) = served();
    let mut h = page.opens(&format!("builder={}", host.url("/channel/study.json")));
    edit(&mut h, 77.0);
    h.state_mut().keep_draft();
    build::settle(&mut h);
    let kept = page.browser.kept.lock().unwrap().clone();
    assert_eq!(kept.len(), 1);
    assert_ne!(kept[0].0, 1, "the damaged one is let go, and it alone");
}

#[test]
fn an_edit_is_written_down_as_the_page_is_left() {
    let (_root, host) = served();
    let page = Page::default();
    let query = format!("builder={}", host.url("/channel/study.json"));
    let mut h = page.opens(&query);
    assert!(h.state_mut().leave_page(), "there is nothing to lose");
    assert!(page.browser.note.lock().unwrap().is_none());
    // at once, before anything is drawn or waited for
    h.state_mut()
        .edit_study(build::set("/time/end", json!(77.0)));
    assert!(h.state_mut().leave_page());
    assert!(!page.browser.keeps());
    drop(h);
    let mut h = page.opens(&query);
    build::click(&mut h, "Restore the study channel of 10:42");
    build::settle(&mut h);
    assert_eq!(build::value(&h, "/time/end"), json!(77.0));
    assert!(h.state().builder().unwrap().facts.model.is_some());

    // where it cannot be written down the page says so
    *page.browser.refuses.lock().unwrap() = Some("there is no room left".into());
    h.state_mut()
        .edit_study(build::set("/time/end", json!(78.0)));
    assert!(!h.state_mut().leave_page());
}

#[test]
fn of_a_large_study_the_edits_alone_are_written_down() {
    let (root, host) = served();
    let cell = root.path().join("channel/cell.xml");
    let mut model = std::fs::read(&cell).unwrap();
    model.extend(b"<!--");
    model.resize(model.len() + (5 << 20), b'x');
    model.extend(b"-->");
    std::fs::write(&cell, model).unwrap();
    let page = Page::default();
    let query = format!("builder={}", host.url("/channel/study.json"));
    let mut h = page.opens(&query);
    edit(&mut h, 76.0);
    // (its files are not kept yet)
    assert!(!h.state_mut().leave_page());
    h.state_mut().keep_draft();
    build::settle(&mut h);
    assert!(h.state_mut().leave_page() && page.browser.note.lock().unwrap().is_none());
    h.state_mut()
        .edit_study(build::set("/time/end", json!(77.0)));
    assert!(h.state_mut().leave_page());
    let note = page.browser.note.lock().unwrap().clone().unwrap();
    assert!(note.len() < 1 << 20, "{}", note.len());
    drop(h);
    let mut h = page.opens(&query);
    build::click(&mut h, "Restore the study channel of 10:42");
    build::settle(&mut h);
    assert_eq!(build::value(&h, "/time/end"), json!(77.0));
    assert!(h.state().builder().unwrap().facts.model.is_some());
}

#[test]
fn a_file_past_a_limit_leaves_its_room_to_the_others() {
    use voxstrata_studio::builder::gather::{Most, Web, gather_within};
    let (root, host) = served();
    let dir = root.path().join("channel");
    change(&dir.join("scene.json"), |s| {
        s["mesh"] = json!({"format": "gmsh", "path": "mesh.msh"});
    });
    // (a cell model that is read in many pieces)
    let mut model = std::fs::read(dir.join("cell.xml")).unwrap();
    model.extend(b"<!--");
    model.resize(1 << 20, b'x');
    model.extend(b"-->");
    std::fs::write(dir.join("cell.xml"), &model).unwrap();
    let cell = model.len() as u64;
    let read = |most: Most, slow: &str| {
        let address = host.url(&format!("{slow}/channel/study.json"));
        let (web, study) = Web::new(&address).unwrap();
        block_on(gather_within(&web, &study, &most)).unwrap()
    };
    let mesh = |bytes: u64| std::fs::write(dir.join("mesh.msh"), vec![b' '; bytes as usize]);
    let all = Most {
        model: 1 << 30,
        mesh: 1 << 30,
        scene: 1 << 30,
        together: 4 << 20,
        files: 10,
    };
    // (from a server that says how long a file is, and from one that does not)
    for slow in ["", "/gzip"] {
        // all together: the mesh is too much, and the rest is held all the same
        mesh((4 << 20) + 1).unwrap();
        let (doc, files) = read(all, slow);
        assert_eq!(files.paths(), ["cell.xml"], "{slow}");
        let why = unreadable(&doc, &files, "mesh.msh");
        assert!(why.contains("more than 4 MiB"), "{why}");
        // to the last byte
        mesh((4 << 20) - cell).unwrap();
        assert_eq!(read(all, slow).1.paths(), ["cell.xml", "mesh.msh"]);
        // the cell model by its own limit, which leaves its room to the mesh
        mesh(4 << 20).unwrap();
        let small = Most {
            model: 1 << 19,
            ..all
        };
        let (doc, files) = read(small, slow);
        assert_eq!(files.paths(), ["mesh.msh"], "{slow}");
        let why = unreadable(&doc, &files, "cell.xml");
        assert!(why.contains("a cell model in a page"), "{why}");
    }
}

/// A folder that is read in pieces of 1000 bytes; what was taken of each file it was asked for.
struct Pieces(Folder, Mutex<Vec<(String, u64)>>);

impl Shelf for Pieces {
    fn read<'a>(
        &'a self,
        path: &'a str,
        room: Room<'a>,
    ) -> voxstrata_data::BoxFuture<'a, Result<Bytes, Unread>> {
        let length = std::fs::metadata(self.0.0.join(path)).map_or(0, |file| file.len());
        let mut taken = 0;
        while taken < length && room((length - taken).min(1000)) {
            taken += (length - taken).min(1000);
        }
        self.1.lock().unwrap().push((path.to_owned(), taken));
        match taken < length {
            true => Box::pin(std::future::ready(Err(Unread::NoRoom))),
            false => self.0.read(path, &|_| true),
        }
    }

    fn list<'a>(
        &'a self,
        path: &'a str,
    ) -> voxstrata_data::BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>> {
        self.0.list(path)
    }
}

/// The scene of a supplied mesh is looked for where a mesh needs it, and is bounded as a scene is.
#[test]
fn what_was_supplied_is_read_within_its_own_limits_and_where_it_is_needed() {
    use voxstrata_studio::builder::gather::{Most, gather_within};
    const MESH: &str = "supplied-mesh/mesh.json";
    const SCENE: &str = "supplied-mesh/scene.json";
    let (root, _host) = served();
    let dir = root.path().join("channel");
    std::fs::create_dir(dir.join("supplied-mesh")).unwrap();
    let most = Most {
        model: 1 << 20,
        mesh: 8000,
        scene: 5000,
        together: 4 << 20,
        files: 10,
    };
    let write = |path: &str, bytes: usize| std::fs::write(dir.join(path), vec![b' '; bytes]);
    let read = || {
        let shelf = Pieces(Folder(dir.clone()), Mutex::default());
        let (_, files) = block_on(gather_within(&shelf, "study.json", &most)).unwrap();
        let asked = shelf.1.into_inner().unwrap().into_iter();
        let asked = asked.filter(|(path, _)| path.starts_with("supplied-mesh/"));
        let held = [MESH, SCENE].map(|path| files.get(path).is_some());
        (asked.collect::<Vec<_>>(), held)
    };
    let of = |path: &str, taken| (path.to_owned(), taken);
    let own = std::fs::read(dir.join("scene.json")).unwrap();
    change(&dir.join("scene.json"), |s| {
        s["mesh"] = json!({"format": "gmsh", "path": "mesh.msh"});
    });
    write(MESH, 8000).unwrap();
    write(SCENE, 5000).unwrap();
    assert_eq!(read(), (vec![of(MESH, 8000), of(SCENE, 5000)], [true; 2]));
    // each past its limit: no more is taken, and the scene of no mesh is not looked for
    write(SCENE, 2 << 20).unwrap();
    let (asked, held) = read();
    assert_eq!(asked, [of(MESH, 8000), of(SCENE, 5000)]);
    assert!(!held[1], "{held:?}");
    write(MESH, 2 << 20).unwrap();
    assert_eq!(read(), (vec![of(MESH, 8000)], [false; 2]));
    std::fs::remove_file(dir.join(MESH)).unwrap();
    assert_eq!(read(), (vec![of(MESH, 0)], [false; 2]));
    // a scene that Studio meshes itself needs neither
    write(MESH, 8000).unwrap();
    write(SCENE, 5000).unwrap();
    std::fs::write(dir.join("scene.json"), own).unwrap();
    assert_eq!(read(), (vec![], [false; 2]));
}

/// The bytes of the draft of a study that was edited.
fn a_draft() -> Vec<u8> {
    let (_root, host) = served();
    let page = Page::default();
    let mut h = page.opens(&format!("builder={}", host.url("/channel/study.json")));
    edit(&mut h, 5.0);
    h.state_mut().keep_draft();
    build::settle(&mut h);
    page.browser.kept.lock().unwrap().pop().unwrap().1
}

#[test]
fn a_draft_of_another_version_is_let_go_with_a_sentence() {
    let mut old = a_draft();
    let magic = b"voxstrata-studio draft\n".len();
    old[magic] += 1;
    let page = Page::default();
    *page.browser.kept.lock().unwrap() = vec![(1, old)];
    let mut h = page.opens("");
    build::until_said(&mut h, "another version of Studio");
    build::settle(&mut h);
    assert!(!page.browser.keeps());
    assert!(!build::says(&h, "Restore the study"));
}

#[test]
fn a_damaged_draft_is_an_error_and_never_a_panic() {
    let whole = a_draft();
    let draft = Draft::read(&whole).unwrap();
    assert_eq!(joined(&draft.parts()), whole);
    for cut in (0..whole.len()).step_by(11) {
        assert!(Draft::read(&whole[..cut]).is_err(), "{cut}");
    }
    // (any byte of what it says of itself, and beyond)
    for at in 0..whole.len().min(600) {
        for with in [0, 0x7f, 0xff] {
            let mut changed = whole.clone();
            changed[at] = with;
            let _ = Draft::read(&changed);
        }
    }
    // one that reads and holds no study is offered, and says why it does not open
    let study = whole.windows(9).rposition(|w| w == b"\"version\"").unwrap();
    let mut changed = whole.clone();
    changed[study] = b'}';
    let page = Page::default();
    *page.browser.kept.lock().unwrap() = vec![(draft.id, changed)];
    let mut h = page.opens("");
    build::click(&mut h, "Restore the study channel of 10:42");
    build::settle(&mut h);
    build::assert_says(&h, "The draft of channel cannot be opened");
    assert!(h.state().builder().is_none());
}

#[test]
fn the_browsers_keys_with_shift_do_nothing_in_the_window() {
    let (_root, host) = served();
    let mut h = Page::default().opens(&format!("builder={}", host.url("/channel/study.json")));
    let shown = |h: &build::Window| h.state().report()["study"]["open"]["panels"].clone();
    let before = shown(&h);
    use egui::{Key, Modifiers};
    for more in [Modifiers::SHIFT, Modifiers::ALT] {
        for key in [Key::B, Key::I, Key::J, Key::K, Key::S] {
            h.key_press_modifiers(Modifiers::COMMAND | more, key);
            build::settle(&mut h);
            assert_eq!(shown(&h), before, "{more:?} {key:?}");
            assert!(!build::says(&h, "Open a study ZIP"), "{more:?} {key:?}");
        }
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::J);
    build::settle(&mut h);
    assert_ne!(shown(&h), before);
}

#[test]
fn a_link_of_a_study_in_memory_says_it_is_not_in_it() {
    let page = Page::default();
    let mut h = page.opens("");
    build::click(&mut h, "New study");
    build::settle(&mut h);
    build::palette(&mut h, "Copy link of this view");
    build::until_said(&mut h, "The study is not in it");
    assert!(
        !h.state().link().contains("builder"),
        "{}",
        h.state().link()
    );

    // one of an address is, without what was edited
    let (_root, host) = served();
    let address = host.url("/channel/study.json");
    let mut h = page.opens(&format!("builder={address}"));
    assert_eq!(
        h.state().link(),
        format!("https://h/studio/?builder={address}")
    );
    build::palette(&mut h, "Copy link of this view");
    build::until_said(&mut h, "The link of this view is copied.");
    assert!(!build::says(&h, "changes"));
    edit(&mut h, 5.0);
    build::palette(&mut h, "Copy link of this view");
    build::until_said(&mut h, "without the changes");
}

#[test]
fn an_address_on_the_web_may_not_be_a_path() {
    let (_root, path) = build::a_channel();
    let page = Page::default();
    for value in [
        path.display().to_string(),
        "study.json".into(),
        "file:///home/a/study.json".into(),
        "javascript:alert(1)".into(),
        "folder:1/a".into(),
        "https:".into(),
        "https://a:b@h/study.json".into(),
    ] {
        let mut h = page.opens(&format!("builder={value}&theme=light"));
        assert!(h.state().builder().is_none(), "{value}");
        build::assert_says(&h, "The link's builder");
        // left out, and the rest of the link stays
        assert_eq!(h.state().link(), "https://h/studio/?theme=light", "{value}");
        h.step();
    }
}

#[test]
fn an_address_that_does_not_open_says_why_and_stays_in_the_link() {
    let (_root, host) = served();
    let locked = host.url("/locked/channel/study.json");
    let h = Page::default().opens(&format!("builder={locked}"));
    build::assert_says(
        &h,
        "The study needs a sign-in: download it and open it as a ZIP.",
    );
    assert_eq!(
        h.state().link(),
        format!("https://h/studio/?builder={locked}")
    );
}

#[test]
fn a_study_opens_beside_the_store_of_its_link() {
    let (root, host) = served();
    let store = root.path().join("result.zarr");
    voxstrata_io::testing::Result5Builder::new([16, 8, 4], 1.0, &[0.0, 1.0])
        .field("c", "mM", |_, x, _, _| x as f32)
        .write(&store);
    let query = format!(
        "store={}&builder={}",
        host.url("/result.zarr"),
        host.url("/channel/study.json")
    );
    let page = Page::default();
    let (studies, link) = (page.studies(), PageLink::read(&query));
    let address = host.url("/result.zarr");
    let mut h = build::harness([1440.0, 900.0], move |cc| {
        let open = voxstrata_studio::Dataset::open_current(&address, None, None);
        let app = StudioApp::new(cc, block_on(open).unwrap()).unwrap();
        app.with_page_studies(studies).with_view(link, None)
    });
    build::settle(&mut h);
    assert_eq!(study_name(&h), "channel");
    assert!(h.state().store_name().is_some());
    let link = h.state().link();
    assert!(
        link.contains("store=http") && link.contains("&builder=http"),
        "{link}"
    );
}

#[test]
fn a_study_typed_as_an_address_is_opened() {
    let (_root, host) = served();
    let mut h = Page::default().opens("");
    let address = host.url("/channel/study.json");
    h.state_mut().open_study_at(&address);
    build::until(&mut h, "the study", |h| h.state().builder().is_some());
    assert_eq!(study_name(&h), "channel");
}

/// The window in both themes as `builder_web_<name>`.
fn pictures(h: &mut build::Window, results: &mut egui_kittest::SnapshotResults, name: &str) {
    for theme in ["dark", "light"] {
        if theme == "light" {
            build::palette(h, "Theme Graphite Light");
            // (the theme's style blinks the cursor again, which the harness had stopped)
            h.ctx
                .all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        }
        build::snapshot(h, results, &format!("builder_web_{name}_{theme}"));
    }
}

#[test]
fn the_studies_of_a_page_look_as_drawn() {
    let mut results = egui_kittest::SnapshotResults::new();
    // a draft is offered over the start
    let mut page = Page::default();
    *page.browser.kept.lock().unwrap() = vec![(1, a_draft())];
    page.folder = Some("/".into());
    let mut h = page.opens_sized("", [1000.0, 700.0]);
    pictures(&mut h, &mut results, "start");
    let mut h = page.opens_sized("", [480.0, 700.0]);
    build::snapshot(&mut h, &mut results, "builder_web_start_narrow");
    // and over a study
    let (_root, host) = served();
    let query = format!("builder={}", host.url("/channel/study.json"));
    let mut h = page.opens_sized(&query, [1000.0, 700.0]);
    pictures(&mut h, &mut results, "draft");
    // which study of an archive
    let study = build::study::study();
    let names = [
        "a/0nM.study.json",
        "a/4nM.study.json",
        "b/a_long_name_of_a_study_that_is_cut_short_somewhere.study.json",
    ];
    let entries = names.map(|name| zips::entry(name, study.as_bytes()));
    let page = Page::default().picks("doses.zip", zips::zip(&entries));
    let mut h = page.opens_sized("", [1000.0, 700.0]);
    build::click(&mut h, "Open study ZIP");
    build::until_said(&mut h, "Which study?");
    build::snapshot(&mut h, &mut results, "builder_web_choose_dark");
    build::compare(results);
}

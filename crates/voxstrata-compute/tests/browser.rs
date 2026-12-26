//! What a browser runs: the refusal of a study against what the engine itself says of it (the cases
//! in `browser_cases`, each of which web-e2e gives to `@voxstrata/wasm`), the plan of a voxel run
//! and what it keeps in memory.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use voxstrata_compute::run::browser::{
    ImageRead, KEEP_BYTES, VoxelPlan, browser_refusal, first_line, grid, keep_refusal, kept_bytes,
    named, voxel_plan,
};
use voxstrata_compute::run::{BrowserOptions, RunFile, RunRequest, TargetOptions};
use voxstrata_doc::builder::check::{Checked, Checker, Layer, Level, Message, engine};
use voxstrata_doc::builder::facts::{Facts, MeshTag};
use voxstrata_doc::command::{At, Part};

/// One folder of `browser_cases`.
struct Case {
    name: String,
    study: Value,
    scene: Value,
    model: Vec<u8>,
    expect: Value,
}

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/browser_cases")
}

fn case(name: &str) -> Case {
    let folder = folder().join(name);
    let bytes = |file: &str| std::fs::read(folder.join(file)).unwrap();
    let parsed = |file: &str| serde_json::from_slice(&bytes(file)).unwrap();
    Case {
        name: name.to_owned(),
        study: parsed("study.json"),
        scene: parsed("scene.json"),
        model: bytes("cells.xml"),
        expect: parsed("expect.json"),
    }
}

fn cases() -> Vec<Case> {
    let mut names: Vec<_> = std::fs::read_dir(folder())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names.iter().map(|name| case(name)).collect()
}

impl Case {
    fn facts(&self) -> Facts {
        Facts {
            model: Some(Arc::new(voxstrata_io::sbml::read(&self.model).unwrap())),
            // (of a mesh that is refused nothing is known)
            mesh_tags: self.expect["mesh_refused"]
                .is_null()
                .then(|| self.mesh_tags())
                .flatten(),
            ..Facts::default()
        }
    }

    /// The tags of its mesh, where it has one that is taken.
    fn mesh_tags(&self) -> Option<Vec<MeshTag>> {
        let dimension = self.scene["dimension"].as_u64().unwrap();
        let bytes = std::fs::read(folder().join(&self.name).join("mesh.json")).ok()?;
        let mesh = voxstrata_io::mesh_json::read_to_run(&bytes, dimension).ok()?;
        let tag = |name: &String, dim| MeshTag {
            name: name.clone(),
            dim,
        };
        let walls = mesh
            .facet_tags
            .iter()
            .map(|(name, _)| tag(name, mesh.dim - 1));
        let areas = mesh.cell_tags.iter().map(|(name, _)| tag(name, mesh.dim));
        Some(walls.chain(areas).collect())
    }

    fn checked(&self) -> Checked {
        Checker::new().check(&self.study, &self.scene, &self.facts())
    }

    fn refusal(&self) -> Vec<Message> {
        let mesh = !self.expect["mesh"].is_null();
        browser_refusal(
            &self.study,
            &self.scene,
            &self.checked(),
            &self.facts(),
            mesh,
        )
    }

    fn request(&self) -> RunRequest {
        RunRequest {
            name: self.name.clone(),
            study: self.study.clone(),
            scene: self.scene.clone(),
            files: vec![RunFile {
                path: "cells.xml".into(),
                bytes: self.model.clone().into(),
            }],
            options: TargetOptions::Browser(BrowserOptions {
                workers: 0,
                memory_pages: None,
            }),
        }
    }
}

fn place(at: &At) -> String {
    let part = match at.part {
        Part::Study => "study",
        Part::Scene => "scene",
    };
    format!("{part} {}", at.pointer)
}

fn places(messages: &[Message]) -> Vec<String> {
    messages.iter().map(|m| place(&m.at)).collect()
}

fn texts(messages: &[Message]) -> String {
    let lines = messages
        .iter()
        .map(|m| format!("{}: {}", place(&m.at), m.text));
    lines.collect::<Vec<_>>().join("\n")
}

#[test]
fn the_refusal_is_the_expected_one_for_every_case() {
    let cases = cases();
    assert!(cases.len() > 30, "{}", cases.len());
    for case in cases {
        let messages = case.refusal();
        let mut found = places(&messages);
        found.sort();
        let expected = |key: &str| {
            let places = case.expect[key].as_array().into_iter().flatten();
            let mut places: Vec<String> = places
                .map(|at| {
                    let [part, pointer] = ["part", "pointer"].map(|key| at[key].as_str().unwrap());
                    format!("{part} {pointer}")
                })
                .collect();
            places.sort();
            places
        };
        assert_eq!(
            found,
            expected("refused"),
            "{}: {}",
            case.name,
            texts(&messages)
        );
        // (what only the engine finds, what the check of every study says, and a mesh that is not
        // taken at all, are no reasons of the browser's)
        let elsewhere = ["late", "check", "mesh_refused"].map(|key| !case.expect[key].is_null());
        assert_eq!(
            case.expect["runs"] == true || elsewhere.contains(&true),
            found.is_empty(),
            "{}",
            case.name
        );
        if found.is_empty() {
            let checked = case.checked();
            let errors = checked.messages.iter().filter(|m| m.level == Level::Error);
            let mut errors: Vec<String> = errors.map(|m| place(&m.at)).collect();
            errors.sort();
            assert_eq!(
                errors,
                expected("check"),
                "{}: {}",
                case.name,
                texts(&checked.messages)
            );
        }
        for message in &messages {
            assert_eq!(
                (message.level, message.layer),
                (Level::Error, Layer::Target)
            );
            assert!(message.text.contains("browser"), "{}", message.text);
            assert!(message.text.ends_with('.'), "{}", message.text);
        }
    }
}

/// What only the browser refuses is not refused of a study the contracts have nothing against, so
/// each such reason says where the study does run.
#[test]
fn a_refusal_says_where_the_study_runs() {
    for case in cases() {
        let own = case.checked().errors() > 0 || case.name.starts_with("exclusive");
        for message in case.refusal() {
            let sent = message.text.contains("this machine");
            assert!(own || sent, "{}: {}", case.name, message.text);
            // (no other engine runs the exclusive model)
            let exclusive = case.name.starts_with("exclusive");
            assert!(!(exclusive && sent), "{}: {}", case.name, message.text);
        }
    }
    let mut exclusive = case("exclusive");
    exclusive.study["voxel"]["curve_dt"] = 60.into();
    let messages = exclusive.refusal();
    assert_eq!(places(&messages), ["study /voxel/curve_dt"]);
    assert!(!texts(&messages).contains("this machine"));
}

#[test]
fn the_channel_study_is_refused_with_all_its_reasons() {
    let parsed = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let mut study = parsed(include_str!(
        "../../voxstrata-doc/tests/studies/channel/study.json"
    ));
    let scene = parsed(include_str!(
        "../../voxstrata-doc/tests/studies/channel/scene.json"
    ));
    let model = include_bytes!("../../voxstrata-io/tests/sbml/channel.xml");
    let cells = &mut study["cells"];
    cells["species"][0]["species"] = "D_blood".into();
    cells["species"][1]["species"] = "M_blood".into();
    cells["volumes"] = json!({"blood": "V_blood", "cells": "V_cells", "voxel": "V_voxel"});
    let facts = Facts {
        model: Some(Arc::new(voxstrata_io::sbml::read(model).unwrap())),
        ..Facts::default()
    };
    let checked = Checker::new().check(&study, &scene, &facts);
    assert_eq!(checked.errors(), 0, "{}", texts(&checked.messages));
    let messages = browser_refusal(&study, &scene, &checked, &facts, false);
    let expected = [
        "study /fields/1",
        "study /voxel/curve_dt",
        "study /cells/species/1",
        "study /cells/species/0/species",
        "study /cells/species/1/species",
    ];
    assert_eq!(places(&messages), expected, "{}", texts(&messages));
    // while the cell model is read, nothing is said of its species
    let unread = browser_refusal(&study, &scene, &checked, &Facts::default(), false);
    assert_eq!(places(&unread), expected[..3]);
}

/// A study is refused by its values, whatever they are: nothing panics, and no list grows with it.
#[test]
fn a_study_of_any_shape_is_judged() {
    let odd = [
        Value::Null,
        json!([]),
        json!({}),
        json!("x"),
        json!(-1),
        json!(1e308),
        json!([[[]]]),
    ];
    let judge = |study: &Value, scene: &Value, facts: &Facts| {
        let mut checked = Checked::default();
        checked.engine = engine(study, scene);
        let messages = browser_refusal(study, scene, &checked, facts, false);
        assert!(messages.len() <= 200, "{}", messages.len());
        let _ = (grid(scene), kept_bytes(study, scene));
        let _ = keep_refusal(study, scene, KEEP_BYTES);
    };
    for name in ["avascular", "exclusive", "lobule"] {
        let base = case(name);
        let facts = base.facts();
        for value in &odd {
            judge(value, &base.scene, &facts);
            judge(&base.study, value, &facts);
            for (whole, of_study) in [(&base.study, true), (&base.scene, false)] {
                let mut pointers = Vec::new();
                pointers_of(whole, String::new(), &mut pointers);
                for pointer in pointers {
                    let mut changed = whole.clone();
                    *changed.pointer_mut(&pointer).unwrap() = value.clone();
                    match of_study {
                        true => judge(&changed, &base.scene, &facts),
                        false => judge(&base.study, &changed, &facts),
                    }
                }
            }
        }
    }
    let mut many = case("avascular");
    let map =
        json!({"id": "m", "path": "m.tif", "units": "1", "um_per_px": 1, "origin_um": [0, 0]});
    many.scene["maps"] = json!(vec![map; 5000]);
    judge(&many.study, &many.scene, &many.facts());
}

fn pointers_of(value: &Value, at: String, into: &mut Vec<String>) {
    match value {
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                pointers_of(item, format!("{at}/{i}"), into);
            }
        }
        Value::Object(keys) => {
            for (key, item) in keys {
                pointers_of(item, format!("{at}/{key}"), into);
            }
        }
        _ => {}
    }
    into.push(at);
}

fn names(plan: &VoxelPlan, timed: bool) -> Vec<&str> {
    let images = plan.images.iter().filter(|image| image.timed == timed);
    images.map(|image| image.name.as_str()).collect()
}

#[test]
fn the_plan_of_a_study_names_its_images_and_its_lineage() {
    let passive = case("avascular");
    let plan = voxel_plan(&passive.request()).unwrap();
    let flux = ["flux.D.x", "flux.D.y", "flux.D.z"];
    let flow = ["pressure", "velocity_x", "velocity_y", "velocity_z"];
    assert_eq!(
        names(&plan, true),
        [&["D", "cells.alive"][..], &flux].concat()
    );
    assert_eq!(names(&plan, false), flow);
    assert_eq!(plan.images[0].read, ImageRead::Field("D".into()));
    assert_eq!(plan.images[1].read, ImageRead::Cell("alive".into()));
    assert_eq!(plan.images[4].read, ImageRead::Flux("D".into(), 2));
    let read = plan.images.iter().find(|i| i.name == "velocity_x").unwrap();
    assert_eq!(read.read, ImageRead::Property("vx".into()));
    assert_eq!(plan.images[0].info.units, "mM");
    assert!(plan.lineage.is_empty());
    assert_eq!(plan.times, [0.0, 300.0, 600.0]);
    let inputs: Vec<&str> = plan.inputs.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(inputs, ["scene.json", "study.json", "cells.xml"]);
    assert_eq!(&*plan.inputs[2].1, &passive.model[..]);
    let study: Value = serde_json::from_slice(&plan.inputs[1].1).unwrap();
    assert_eq!(study, passive.study);

    // the exclusive model moves the fluid, and tells its cells
    let exclusive = case("exclusive");
    let plan = voxel_plan(&exclusive.request()).unwrap();
    assert_eq!(plan.lineage, ["clone", "parent", "cell_id"]);
    let timed = names(&plan, true);
    for name in [
        "D",
        "pressure",
        "velocity_z",
        "cells.is_tumor",
        "cells.state",
    ] {
        assert!(timed.contains(&name), "{name}: {timed:?}");
    }
    for id in &plan.lineage {
        assert!(timed.contains(&format!("cells.{id}").as_str()), "{id}");
    }
    assert!(names(&plan, false).is_empty());
    let state = plan
        .images
        .iter()
        .find(|i| i.name == "cells.state")
        .unwrap();
    assert_eq!(state.categories.len(), 5);

    // no image twice, whatever the study asks for
    let mut twice = case("exclusive");
    twice.study["voxel"]["cell_outputs"] = json!(["is_tumor", "state", "clone", "is_tumor"]);
    let plan = voxel_plan(&twice.request()).unwrap();
    let all: BTreeSet<_> = plan.images.iter().map(|image| &image.name).collect();
    assert_eq!(all.len(), plan.images.len());

    let error = voxel_plan(&case("lobule").request()).unwrap_err();
    assert!(error.contains("avascular"), "{error}");
    let mut without = passive.request();
    without.files.clear();
    let error = voxel_plan(&without).unwrap_err();
    assert!(error.contains("cells.xml"), "{error}");
}

#[test]
fn what_a_run_keeps_is_known_before_it_starts() {
    let passive = case("avascular");
    // 8 x 4 x 4 voxels: 5 images at 3 times and 4 that stay, float32
    let bytes = 4 * 128 * (5 * 3 + 4);
    assert_eq!(kept_bytes(&passive.study, &passive.scene), Some(bytes));
    assert_eq!(keep_refusal(&passive.study, &passive.scene, bytes), None);
    let refused = keep_refusal(&passive.study, &passive.scene, bytes - 1).unwrap();
    assert_eq!(place(&refused.at), "study /time/outputs");
    for part in ["fewer output times", "larger voxels", "this machine"] {
        assert!(refused.text.contains(part), "{part}: {}", refused.text);
    }
    let exclusive = case("exclusive");
    let plan = voxel_plan(&exclusive.request()).unwrap();
    let per_time = (plan.images.len() + plan.lineage.len()) as u64;
    let kept = kept_bytes(&exclusive.study, &exclusive.scene);
    assert_eq!(kept, Some(4 * 128 * 3 * per_time));

    // coarser levels are kept as well: 128 x 2 x 2 and 64 x 1 x 1
    let long = case("voxels_128");
    let kept = kept_bytes(&long.study, &long.scene);
    assert_eq!(kept, Some(4 * (512 + 64) * (5 * 3 + 4)));

    // a grid past any memory is refused, not computed with
    let mut huge = case("avascular");
    huge.scene["mesh"]["bounds_um"][1] = json!([1e9, 1e9, 1e9]);
    huge.scene["mesh"]["voxel_um"] = json!(1e-3);
    assert!(keep_refusal(&huge.study, &huge.scene, KEEP_BYTES).is_none_or(|m| !m.text.is_empty()));
    let mut wide = case("avascular");
    wide.scene["mesh"]["bounds_um"][1] = json!([12800, 12800, 12800]);
    let times: Vec<f64> = (0..200).map(f64::from).collect();
    wide.study["time"]["outputs"] = json!(times);
    assert!(keep_refusal(&wide.study, &wide.scene, KEEP_BYTES).is_some());
}

/// What is left to the run is refused by the engine in its own words (`late.says`, which web-e2e
/// holds against the engine itself), and these lead to the field they are about.
#[test]
fn what_only_the_engine_refuses_is_shown_at_its_field() {
    let mut wrong = Vec::new();
    let mut seen = 0;
    for case in cases() {
        let late = &case.expect["late"];
        let Some(says) = late["says"].as_str() else {
            continue;
        };
        seen += 1;
        assert_eq!(first_line(says), says, "{}", case.name);
        let found = place(&named(says, &case.study, &case.scene));
        let [part, pointer] = ["part", "pointer"].map(|key| late[key].as_str().unwrap());
        let expected = format!("{part} {pointer}");
        if found != expected {
            wrong.push(format!(
                "{}: \"{says}\" leads to \"{found}\", not \"{expected}\"",
                case.name
            ));
        }
        // (whatever the study is: no place of it is taken for granted)
        let _ = named(says, &json!({}), &json!([]));
    }
    assert!(seen > 15, "{seen}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What the engine says of a mesh that Studio would have refused leads to the mesh, or to the flow
/// that is worked out on it.
#[test]
fn what_the_engine_says_of_a_mesh_is_shown_there() {
    let mut seen = 0;
    for case in cases() {
        let Some(says) = case.expect["mesh_refused"]["says"].as_str() else {
            continue;
        };
        seen += 1;
        let at = place(&named(says, &case.study, &case.scene));
        let of_flow = says.contains("perfusion solve failed");
        let expected = if of_flow {
            "study /perfusion"
        } else {
            "scene /mesh"
        };
        assert_eq!(at, expected, "{}: {says}", case.name);
    }
    assert!(seen > 10, "{seen}");
}

#[test]
fn a_message_that_names_no_field_is_shown_at_the_study_as_a_whole() {
    let case = case("lobule");
    let named = |message: &str| place(&named(message, &case.study, &case.scene));
    for message in [
        "unreachable executed",
        "memory access out of bounds",
        "driving something is not supported (nobody)",
        "PETSc error 55: Out of memory",
        "",
    ] {
        assert_eq!(named(message), "study ", "{message}");
    }
    // the words of the contracts name their field, whatever stands before them
    assert_eq!(
        named("cannot load the study: field 'D': decay must be >= 0, got -1"),
        "study /fields/0/decay"
    );
    // (refused before the run by what the cell model says: the engine asks again as it runs)
    assert_eq!(
        named("browser channels require a passive extracellular solute without uptake or release"),
        "study /cells/species/0/species"
    );
    assert_eq!(first_line("\n  one \n two"), "one");
    assert_eq!(first_line(" \n"), "The engine stopped without a word.");
}

/// A supplied mesh is refused for what the engine holds it against, before a run is started.
#[test]
fn a_mesh_the_engine_refuses_is_not_taken() {
    let (mut taken, mut refused) = (0, 0);
    for case in cases() {
        let Some(file) = case.expect["mesh"].as_str() else {
            continue;
        };
        let bytes = std::fs::read(folder().join(&case.name).join(file)).unwrap();
        let dimension = case.scene["dimension"].as_u64().unwrap();
        let read = voxstrata_io::mesh_json::read_to_run(&bytes, dimension);
        match case.expect["mesh_refused"]["studio"].as_str() {
            None => {
                taken += 1;
                assert!(read.is_ok(), "{}: {:?}", case.name, read.err());
            }
            Some(why) => {
                refused += 1;
                let error = read.map(|_| ()).unwrap_err().to_string();
                assert!(error.ends_with(why), "{}: {error}", case.name);
            }
        }
    }
    assert!(taken >= 4 && refused > 10, "{taken} {refused}");
}

#[test]
fn a_page_that_is_not_isolated_says_why_and_what_helps() {
    use voxstrata_compute::run::browser::Isolation;
    // (a study opened on the page of a store: its address has `builder` since then, so the page is
    // isolated once it is loaded again; no link is needed, and none could be made of such a study)
    let why = Isolation::found(false, "none").why.unwrap();
    assert_eq!(
        why,
        "this page was not opened for a study and is not cross-origin isolated; save the study, \
         reload the page and open the study again for all cores"
    );
    // a page read over http from another machine: no service worker, and no Web Locks either, by
    // which the page hears that a run's worker is gone
    let why = Isolation::found(false, "insecure").why.unwrap();
    assert_eq!(
        why,
        "this page is not served safely (over https, or from this machine), so the browser does \
         not isolate it; it does not tell either when the run's worker dies: the run then says \
         that it is running until Stop"
    );
    let why = Isolation::found(false, "failed").why.unwrap();
    assert!(why.contains("reload to try again"), "{why}");
    assert_eq!(Isolation::found(true, "none").why, None);
}

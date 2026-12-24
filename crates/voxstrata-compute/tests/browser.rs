//! What a browser runs: the refusal of a study against what the engine itself says of it (the cases
//! in `browser_cases`, each of which web-e2e gives to `@voxstrata/wasm`), the plan of a voxel run
//! and what it keeps in memory.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use voxstrata_compute::run::browser::{
    ImageRead, KEEP_BYTES, VoxelPlan, browser_refusal, grid, keep_refusal, kept_bytes, named,
    voxel_plan,
};
use voxstrata_compute::run::{BrowserOptions, RunFile, RunRequest, TargetOptions};
use voxstrata_doc::builder::check::{Checked, Checker, Layer, Level, Message, engine};
use voxstrata_doc::builder::facts::Facts;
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
            ..Facts::default()
        }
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
        let mut expected: Vec<String> = case.expect["refused"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|at| {
                let [part, pointer] = ["part", "pointer"].map(|key| at[key].as_str().unwrap());
                format!("{part} {pointer}")
            })
            .collect();
        expected.sort();
        assert_eq!(found, expected, "{}: {}", case.name, texts(&messages));
        assert_eq!(
            case.expect["runs"] == true,
            found.is_empty(),
            "{}",
            case.name
        );
        if found.is_empty() {
            let checked = case.checked();
            assert_eq!(
                checked.errors(),
                0,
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

/// The engine's message leads to the field it names, and is one line.
#[test]
fn a_message_of_the_engine_is_shown_at_its_field() {
    let case = case("avascular");
    let named = |message: &str| named(message, &case.study, &case.scene).map(|at| place(&at));
    let at = |pointer: &str| Some(format!("study {pointer}"));
    assert_eq!(
        named("cannot load the study: field 'D': decay must be >= 0, got -1"),
        at("/fields/0/decay")
    );
    assert_eq!(
        named("cells.parameters: 'k_dead' must be a settable SBML parameter"),
        at("/cells/parameters/0")
    );
    assert_eq!(
        named("initial share of V_blood (0.3) disagrees with field porosity (0.2)"),
        at("/fields/0/porosity")
    );
    assert_eq!(
        named("browser channels require a passive extracellular solute without uptake or release"),
        at("/cells/species/0/species")
    );
    assert_eq!(
        named("no seeded tumor voxels at this grid resolution"),
        at("/voxel/exclusive")
    );
    assert_eq!(named("unreachable executed"), None);
}

#[test]
fn a_page_that_is_not_isolated_says_why_and_what_helps() {
    use voxstrata_compute::run::browser::Isolation;
    // a study begun or opened on Studio's first page, which nothing tried to isolate
    let why = Isolation::found(false, "none").why.unwrap();
    assert!(why.contains("opened by its link"), "{why}");
    assert!(!why.contains("reload"), "{why}");
    let why = Isolation::found(false, "failed").why.unwrap();
    assert!(why.contains("reload to try again"), "{why}");
    assert_eq!(Isolation::found(true, "none").why, None);
}

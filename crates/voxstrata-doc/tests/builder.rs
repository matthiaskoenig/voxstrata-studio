//! The builder document: a study and its scene as they were written, read, edited and saved.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use voxstrata_doc::builder::{ReadError, Role, Source, StudyDoc, scene_path};
use voxstrata_doc::command::{At, Command, Edit, EditError, Part};
use web_time::Instant;

fn studies() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/studies")
}

fn source(path: &Path) -> Source {
    Source {
        name: path.file_name().unwrap().to_str().unwrap().into(),
        bytes: std::fs::read(path).unwrap(),
    }
}

/// The study at `path` below the fixtures, with the scene it names.
fn sources(path: &str) -> (Source, Source) {
    let path = studies().join(path);
    let study = source(&path);
    let scene = source(&path.with_file_name(scene_path(&study).unwrap()));
    (study, scene)
}

fn open(path: &str) -> StudyDoc {
    let (study, scene) = sources(path);
    StudyDoc::read(study, scene).unwrap()
}

/// A document of two values, as files would give them.
fn document(study: &Value, scene: &Value) -> StudyDoc {
    let source = |name: &str, value: &Value| Source {
        name: name.into(),
        bytes: value.to_string().into_bytes(),
    };
    StudyDoc::read(source("study.json", study), source("scene.json", scene)).unwrap()
}

fn set(part: Part, pointer: &str, value: impl Into<Value>) -> Command {
    Command {
        label: "Set".into(),
        edits: vec![Edit::Set {
            at: At::new(part, pointer),
            value: value.into(),
        }],
        merge: None,
    }
}

#[test]
fn a_study_opened_and_saved_is_the_same_bytes() {
    let mut paths = vec!["channel/study.json".to_owned()];
    for entry in std::fs::read_dir(studies().join("contracts")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        // another version is not opened
        if name.starts_with("study-") && name != "study-bad-version.json" {
            paths.push(format!("contracts/{name}"));
        }
    }
    assert!(paths.len() > 15, "{paths:?}");
    for path in paths {
        let (study, scene) = sources(&path);
        let doc = StudyDoc::read(study.clone(), scene.clone()).unwrap();
        assert_eq!(doc.bytes(Part::Study), study.bytes, "{path}");
        assert_eq!(doc.bytes(Part::Scene), scene.bytes, "{path}");
        assert!(!doc.changed(Part::Study) && !doc.changed(Part::Scene));
        assert_eq!(doc.read_only(), path.ends_with("study-unknown-key.json"));
    }
}

#[test]
fn one_edit_changes_one_value_of_the_file() {
    let (study, scene) = sources("channel/study.json");
    let mut doc = StudyDoc::read(study.clone(), scene.clone()).unwrap();
    doc.apply(set(Part::Study, "/time/end", 40), Instant::now())
        .unwrap();
    assert!(doc.changed(Part::Study) && !doc.changed(Part::Scene));
    assert_eq!(doc.bytes(Part::Scene), scene.bytes);

    let (before, after) = (
        String::from_utf8(study.bytes.clone()).unwrap(),
        String::from_utf8(doc.bytes(Part::Study)).unwrap(),
    );
    assert!(after.ends_with("}\n"));
    assert_eq!(before.lines().count(), after.lines().count());
    // Lines are compared by what they say: the editor writes 1e-09 where Rust writes 1e-9.
    let differing: Vec<_> = before
        .lines()
        .zip(after.lines())
        .filter(|(a, b)| a.replace("1e-09", "1e-9") != **b)
        .collect();
    assert_eq!(differing, [("    \"end\": 20,", "    \"end\": 40,")]);

    // undone, the file is the one read
    doc.undo().unwrap();
    assert!(!doc.changed(Part::Study));
    assert_eq!(doc.bytes(Part::Study), study.bytes);
}

#[test]
fn a_saved_file_is_the_one_a_change_is_measured_from() {
    let mut doc = open("channel/study.json");
    doc.apply(set(Part::Study, "/time/end", 40), Instant::now())
        .unwrap();
    let written = doc.bytes(Part::Study);
    // edited on while the file was being written
    doc.apply(set(Part::Study, "/time/end", 50), Instant::now())
        .unwrap();
    doc.saved(Part::Study, written.clone());
    assert!(doc.changed(Part::Study));
    doc.undo().unwrap();
    assert!(!doc.changed(Part::Study));
    assert_eq!(doc.bytes(Part::Study), written);
    doc.undo().unwrap();
    assert!(doc.changed(Part::Study));
}

#[test]
fn each_change_is_a_new_revision() {
    let mut doc = open("channel/study.json");
    let first = doc.revision();
    doc.apply(set(Part::Study, "/time/end", 40), Instant::now())
        .unwrap();
    let edited = doc.revision();
    doc.apply(set(Part::Study, "/nothing", 40), Instant::now())
        .unwrap_err();
    assert_eq!(doc.revision(), edited);
    doc.undo().unwrap();
    let undone = doc.revision();
    doc.redo().unwrap();
    assert!(first < edited && edited < undone && undone < doc.revision());
}

#[test]
fn a_study_with_an_unknown_field_is_read_only_and_names_it() {
    let (study, scene) = sources("contracts/study-unknown-key.json");
    let mut doc = StudyDoc::read(study.clone(), scene).unwrap();
    assert_eq!(doc.unknown(), [At::new(Part::Study, "/bogus")]);
    let error = doc
        .apply(set(Part::Study, "/time/end", 40), Instant::now())
        .unwrap_err();
    assert_eq!(error, EditError::ReadOnly(doc.unknown().to_vec()));
    assert!(error.to_string().contains("/bogus of the study"), "{error}");
    assert_eq!(doc.bytes(Part::Study), study.bytes);
}

#[test]
fn unknown_fields_are_found_where_the_schema_nests() {
    let study = json!({
        "version": "study/1",
        "scene": "scene.json",
        "fields": [
            {"id": "a", "diffusion": {"map": "z", "points": [[0, 1], [1, 2]], "kind": "x"}},
            {"id": "b", "diffusion": 1, "boundaries": [{"tag": "t", "flux": 1, "a/b": 2}]},
        ],
        "perfusion": {
            "viscosity": 1,
            "k_across": 1,
            "terminal_conductance_total_um3_per_s_pa": {"A": 1, "Q": 1},
            "boundaries": [],
        },
        "voxel": {"initial_states": [
            {"id": "s", "center_um": [0, 0, 0], "radius_um": 1, "inside": 1, "outside": 0},
            {"id": "e", "center_um": [0, 0, 0], "semiaxes_um": [1, 1, 1], "inside": 1,
             "outside": 0, "tilt": 3},
        ]},
        "time": {"end": 1, "dt": 1, "outputs": [1]},
        "later": {"deeper": 1},
    });
    // `path` is a field of other formats than this one
    let scene = json!({
        "version": "scene/1",
        "dimension": 3,
        "units": {"length": "um"},
        "mesh": {
            "format": "avascular",
            "bounds_um": [[0, 0, 0], [1, 1, 1]],
            "voxel_um": 1,
            "path": "x",
        },
    });
    let doc = document(&study, &scene);
    let found: Vec<String> = doc.unknown().iter().map(At::to_string).collect();
    assert_eq!(
        found,
        [
            "/fields/0/diffusion/kind of the study",
            "/fields/1/boundaries/0/a~1b of the study",
            "/perfusion/terminal_conductance_total_um3_per_s_pa/Q of the study",
            "/voxel/initial_states/1/tilt of the study",
            "/later of the study",
            "/mesh/path of the scene",
        ]
    );
}

#[test]
fn half_made_input_is_an_error_to_fix_and_not_an_unknown_field() {
    let study = json!({
        "version": "study/1",
        "scene": "scene.json",
        "fields": [{"id": 3, "diffusion": null, "boundaries": [{"tag": ""}, 7]}],
        "time": "soon",
    });
    let scene = json!({"version": "scene/1", "mesh": {"format": "", "path": "", "size": {}}});
    assert_eq!(document(&study, &scene).unknown(), []);
    let scene = json!({"version": "scene/1", "mesh": {"path": "a.msh"}});
    assert_eq!(document(&study, &scene).unknown(), []);
}

#[test]
fn relative_paths_stay_as_written_and_resolve_beside_their_file() {
    let mut doc = open("contracts/study-perfusion.json");
    let files: Vec<_> = doc
        .side_files()
        .into_iter()
        .map(|f| (f.role, f.at.pointer, f.path, f.beside))
        .collect();
    let row = |role, pointer: &str, path: &str, beside| {
        (role, pointer.to_owned(), path.to_owned(), beside)
    };
    assert_eq!(
        files,
        [
            row(Role::Scene, "/scene", "scene-maps.json", Part::Study),
            row(Role::Mesh, "/mesh/path", "mesh.msh", Part::Scene),
            row(Role::Map, "/maps/0/path", "maps/zonation.tif", Part::Scene),
        ]
    );
    doc.apply(set(Part::Scene, "/dimension", 3), Instant::now())
        .unwrap();
    let saved = String::from_utf8(doc.bytes(Part::Scene)).unwrap();
    assert!(saved.contains("\"path\": \"mesh.msh\""), "{saved}");
    assert!(saved.contains("\"path\": \"maps/zonation.tif\""), "{saved}");

    let doc = open("channel/study.json");
    let model = &doc.side_files()[1];
    assert_eq!((model.role, model.beside), (Role::CellModel, Part::Study));
    assert_eq!(model.at, At::new(Part::Study, "/cells/model"));
    assert_eq!(model.path, "cell.xml");
}

#[test]
fn the_format_of_a_mesh_says_what_its_path_is() {
    for (scene, role) in [
        ("scene-polygons.json", Some(Role::Polygons)),
        ("scene-vessels.json", Some(Role::Vessels)),
        ("scene-lobules.json", None),
    ] {
        let study = source(&studies().join("contracts/study-minimal.json"));
        let scene = source(&studies().join("contracts").join(scene));
        let doc = StudyDoc::read(study, scene).unwrap();
        let mesh = doc.side_files().iter().skip(1).map(|f| f.role).next();
        assert_eq!(mesh, role);
    }
}

#[test]
fn the_copy_of_a_run_names_the_copied_scene_and_absolute_files() {
    let base = std::env::current_dir().unwrap();
    let (study_dir, scene_dir) = (base.join("s"), base.join("s/scenes"));
    let named = |dir: &Path, path: &str| json!(dir.join(path).to_str().unwrap());

    let doc = open("channel/study.json");
    let (study, scene) = doc.absolute(&study_dir, &scene_dir);
    assert_eq!(study["scene"], "scene.json");
    assert_eq!(study["cells"]["model"], named(&study_dir, "cell.xml"));
    assert_eq!(&scene, doc.value(Part::Scene));
    // nothing else is changed, and the document not at all
    let mut back = study.clone();
    back["cells"]["model"] = json!("cell.xml");
    assert_eq!(back.to_string(), doc.value(Part::Study).to_string());
    assert!(!doc.changed(Part::Study));

    // a folder given from the working directory is made absolute too
    let doc = open("contracts/study-perfusion.json");
    let (study, scene) = doc.absolute(Path::new("s"), Path::new("s/scenes"));
    assert_eq!(study["scene"], "scene.json");
    assert_eq!(scene["mesh"]["path"], named(&scene_dir, "mesh.msh"));
    assert_eq!(
        scene["maps"][0]["path"],
        named(&scene_dir, "maps/zonation.tif")
    );

    // an absolute path stays, one not written yet stays empty
    let elsewhere = base.join("elsewhere.xml");
    let mut doc = open("channel/study.json");
    let model = set(Part::Study, "/cells/model", elsewhere.to_str().unwrap());
    doc.apply(model, Instant::now()).unwrap();
    let (study, _) = doc.absolute(&study_dir, &scene_dir);
    assert_eq!(study["cells"]["model"], elsewhere.to_str().unwrap());
    doc.apply(set(Part::Study, "/cells/model", ""), Instant::now())
        .unwrap();
    let (study, _) = doc.absolute(&study_dir, &scene_dir);
    assert_eq!(study["cells"]["model"], "");
}

#[test]
fn a_blank_study_passes_the_contract() {
    let doc = StudyDoc::blank();
    let read = |part| serde_json::from_slice::<Value>(&doc.bytes(part)).unwrap();
    let origin = std::env::current_dir().unwrap().join("study.json");
    let study = contracts::Study::from_value(read(Part::Study), &origin).unwrap();
    let scene = contracts::Scene::from_value(read(Part::Scene), &origin).unwrap();
    contracts::check_voxels(&study, &scene).unwrap();
    contracts::check_maps(&study, &scene).unwrap();
    assert_eq!((study.fields.len(), study.time.end), (1, 60.0));
    let contracts::MeshSource::Avascular {
        bounds_um,
        voxel_um,
    } = scene.mesh
    else {
        panic!("{:?}", scene.mesh);
    };
    assert_eq!(bounds_um, [[0.0; 3], [800.0, 100.0, 100.0]]);
    assert_eq!(voxel_um, 100.0);
    // it is on no disk yet
    assert!(doc.changed(Part::Study) && doc.changed(Part::Scene));
    // saved, it opens as a study to edit
    let saved = |name: &str, part| Source {
        name: name.into(),
        bytes: doc.bytes(part),
    };
    let (study, scene) = (
        saved("study.json", Part::Study),
        saved("scene.json", Part::Scene),
    );
    assert_eq!(StudyDoc::read(study, scene).unwrap().unknown(), []);
}

#[test]
fn what_cannot_be_opened_names_its_file() {
    let (study, scene) = sources("channel/study.json");
    let broken = |name: &str| Source {
        name: name.into(),
        bytes: b"{\"version\": ".to_vec(),
    };
    let error = StudyDoc::read(broken("a.json"), scene.clone()).unwrap_err();
    assert!(matches!(&error, ReadError::Json { name, .. } if name == "a.json"));
    let error = StudyDoc::read(study.clone(), broken("b.json")).unwrap_err();
    assert!(matches!(&error, ReadError::Json { name, .. } if name == "b.json"));

    let other = source(&studies().join("contracts/study-bad-version.json"));
    let error = StudyDoc::read(other, scene.clone()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "study-bad-version.json is study/2, and Studio reads study/1"
    );
    // the files the wrong way round
    let error = StudyDoc::read(scene.clone(), study.clone()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "scene.json is scene/1, and Studio reads study/1"
    );
    let error = StudyDoc::read(
        study,
        Source {
            name: "list.json".into(),
            bytes: b"[]".to_vec(),
        },
    )
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "list.json gives no version, and Studio reads scene/1"
    );

    let alone = Source {
        name: "alone.json".into(),
        bytes: b"{\"version\": \"study/1\"}".to_vec(),
    };
    let error = StudyDoc::read(alone, scene).unwrap_err();
    assert_eq!(error.to_string(), "alone.json names no scene");
}

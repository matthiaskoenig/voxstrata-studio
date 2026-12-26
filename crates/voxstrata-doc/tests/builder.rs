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

/// One value of the file differs, and every other value and the order of all keys are as they were
/// read. The text of the others may differ: a changed file is written anew, so a number may be
/// spelled another way (the editor's `1e-09` is written `1e-9`) and a list on one line is spread
/// over several.
#[test]
fn one_edit_changes_one_value_of_the_file() {
    let (study, scene) = sources("channel/study.json");
    let mut doc = StudyDoc::read(study.clone(), scene.clone()).unwrap();
    doc.apply(set(Part::Study, "/time/end", 40), Instant::now())
        .unwrap();
    assert!(doc.changed(Part::Study) && !doc.changed(Part::Scene));
    assert_eq!(doc.bytes(Part::Scene), scene.bytes);
    // what the file on disk is compared with before it is written over
    assert_eq!(doc.on_disk(Part::Study), Some(&study.bytes[..]));

    let written = doc.bytes(Part::Study);
    assert!(written.ends_with(b"}\n"));
    let before: Value = serde_json::from_slice(&study.bytes).unwrap();
    let mut after: Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(after["time"]["end"], 40);
    after["time"]["end"] = json!(20);
    // as text, which shows the order of the keys
    assert_eq!(after.to_string(), before.to_string());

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
    assert_eq!(doc.on_disk(Part::Study), Some(&written[..]));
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
    let (study_dir, scene_dir) = (base.join("s"), base.join("s").join("scenes"));
    // (part by part: the paths are written with the system's own separator)
    let named = |dir: &Path, path: &str| {
        let whole = path
            .split('/')
            .fold(dir.to_owned(), |at, part| at.join(part));
        json!(whole.to_str().unwrap())
    };

    let doc = open("channel/study.json");
    let (study, scene) = doc.absolute(&study_dir, &scene_dir).unwrap();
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
    let (study, scene) = doc.absolute(Path::new("s"), Path::new("s/scenes")).unwrap();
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
    let (study, _) = doc.absolute(&study_dir, &scene_dir).unwrap();
    assert_eq!(study["cells"]["model"], elsewhere.to_str().unwrap());
    doc.apply(set(Part::Study, "/cells/model", ""), Instant::now())
        .unwrap();
    let (study, _) = doc.absolute(&study_dir, &scene_dir).unwrap();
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
    assert_eq!(
        (doc.on_disk(Part::Study), doc.on_disk(Part::Scene)),
        (None, None)
    );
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

#[test]
fn a_command_that_leaves_the_contract_is_refused() {
    let mut doc = open("contracts/study-perfusion.json");
    let before = (doc.bytes(Part::Study), doc.bytes(Part::Scene));
    let insert = |part, pointer: &str| Command {
        label: "Insert".into(),
        edits: vec![
            Edit::Set {
                at: At::new(Part::Study, "/time/end"),
                value: json!(20),
            },
            Edit::Insert {
                at: At::new(part, pointer),
                index: 0,
                value: json!(1),
            },
        ],
        merge: None,
    };
    for (command, want) in [
        (
            insert(Part::Study, "/bogus"),
            "Studio does not know /bogus of the study",
        ),
        (
            insert(Part::Scene, "/units/time"),
            "Studio does not know /units/time of the scene",
        ),
        // the keys of the old format are left
        (
            set(Part::Scene, "/mesh/format", "avascular"),
            "Studio does not know /mesh/path of the scene",
        ),
        (
            set(Part::Study, "/version", "study/2"),
            "the study would be study/2, and Studio writes study/1",
        ),
        (
            set(Part::Scene, "/version", 1),
            "the scene would have no version, and Studio writes scene/1",
        ),
        (
            set(Part::Study, "", json!([])),
            "the study would have no version, and Studio writes study/1",
        ),
        (
            set(
                Part::Scene,
                "",
                json!({"version": "scene/1", "a": 1, "b": 2}),
            ),
            "Studio does not know /a of the scene, /b of the scene",
        ),
    ] {
        let error = doc.apply(command, Instant::now());
        assert_eq!(error.map_err(|e| e.to_string()), Err(want.to_owned()));
        assert_eq!((doc.bytes(Part::Study), doc.bytes(Part::Scene)), before);
        assert_eq!((doc.revision(), doc.can_undo()), (0, None));
    }

    // the format with its keys, and a whole value of the contract
    let mesh = json!({"format": "avascular", "bounds_um": [[0, 0, 0], [1, 1, 1]], "voxel_um": 1});
    doc.apply(set(Part::Scene, "/mesh", mesh), Instant::now())
        .unwrap();
    let whole = json!({"version": "study/1", "scene": "scene.json", "fields": []});
    doc.apply(set(Part::Study, "", whole), Instant::now())
        .unwrap();
    assert!(!doc.read_only());
}

#[test]
fn an_edit_of_one_file_takes_no_time_for_the_other() {
    // (a study with long lists was copied, compared and written out for every digit typed into
    // its scene, on the thread that draws)
    let (mut study, scene) = (
        open("channel/study.json").value(Part::Study).clone(),
        open("channel/study.json").value(Part::Scene).clone(),
    );
    let outputs: Vec<f64> = (0..2_000_000).map(|i| f64::from(i) * 1e-5).collect();
    study["time"]["outputs"] = outputs.into();
    let mut doc = document(&study, &scene);
    let began = Instant::now();
    for step in 1..=50 {
        let size = 100 + step;
        doc.apply(set(Part::Scene, "/mesh/voxel_um", size), began)
            .unwrap();
        assert_eq!(doc.value(Part::Scene)["mesh"]["voxel_um"], size);
        assert!(doc.changed(Part::Scene) && !doc.changed(Part::Study));
    }
    for _ in 0..50 {
        doc.undo().unwrap();
    }
    assert!(!doc.changed(Part::Scene) && !doc.changed(Part::Study));
    let took = began.elapsed();
    assert!(took.as_secs_f64() < 1.0, "100 steps took {took:?}");
    // the study is whole after all of it
    assert_eq!(doc.value(Part::Study), &study);
    // an edit that is refused leaves both as they were
    let wrong = set(Part::Scene, "/version", "scene/0");
    assert!(doc.apply(wrong, Instant::now()).is_err());
    let missing = set(Part::Scene, "/none/there", 1);
    assert!(doc.apply(missing, Instant::now()).is_err());
    assert_eq!(
        (doc.value(Part::Study), doc.value(Part::Scene)),
        (&study, &scene)
    );
}

#[test]
fn a_command_that_changes_nothing_is_no_revision() {
    let mut doc = open("channel/study.json");
    doc.apply(set(Part::Study, "/time/end", 20), Instant::now())
        .unwrap();
    assert_eq!((doc.revision(), doc.can_undo()), (0, None));
    assert!(!doc.changed(Part::Study));
}

#[test]
fn the_copy_of_a_run_names_its_scene_whatever_the_study_says() {
    let dir = std::env::current_dir().unwrap();
    let remove = Command {
        label: "Remove".into(),
        edits: vec![Edit::Remove {
            at: At::new(Part::Study, "/scene"),
        }],
        merge: None,
    };
    for command in [set(Part::Study, "/scene", ""), remove] {
        let mut doc = open("channel/study.json");
        doc.apply(command, Instant::now()).unwrap();
        let (study, _) = doc.absolute(&dir, &dir).unwrap();
        assert_eq!(study.get("scene"), Some(&json!("scene.json")));
    }
}

/// JSON cannot hold such a path, and a changed one would name another file.
#[cfg(unix)]
#[test]
fn a_folder_that_is_not_text_is_an_error_that_names_it() {
    use std::os::unix::ffi::OsStrExt;

    let dir = Path::new("/data").join(std::ffi::OsStr::from_bytes(b"caf\xe9"));
    let doc = open("channel/study.json");
    let error = doc.absolute(&dir, Path::new("/data")).unwrap_err();
    assert_eq!(error.path, dir.join("cell.xml"));
    assert!(error.to_string().contains("/data/caf"), "{error}");
    // no file of the study is beside the scene, so its folder does not matter
    doc.absolute(Path::new("/data"), &dir).unwrap();
}

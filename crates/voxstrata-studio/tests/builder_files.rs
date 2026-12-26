//! The files of a study read, looked at and saved, and its check on a thread.

#[path = "common/study.rs"]
mod study;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pollster::block_on;
use serde_json::{Value, json};
use study::channel;
use voxstrata_doc::builder::facts::{Facts, FileFact};
use voxstrata_doc::builder::{Role, SideFile};
use voxstrata_doc::command::{At, Part};
use voxstrata_io::testing::MapBuilder;
use voxstrata_studio::builder::checks::{CheckId, Checks, ThreadChecks};
use voxstrata_studio::builder::files::{self, SaveError};

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

/// The names in a folder: a save leaves no file of its own behind.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn save(path: &Path, new: &str, read: &str) -> Result<(), SaveError> {
    block_on(files::save(
        vec![(path.to_owned(), new.into())],
        vec![read.into()],
    ))
}

#[test]
fn a_study_is_opened_with_its_scene() {
    let root = tempfile::tempdir().unwrap();
    let path = channel(root.path());
    let doc = block_on(files::open(path.clone())).unwrap();
    assert_eq!(doc.on_disk(Part::Study), Some(&*read(&path)));
    let scene = path.with_file_name("scene.json");
    assert_eq!(doc.on_disk(Part::Scene), Some(&*read(&scene)));
    assert!(!doc.changed(Part::Study) && !doc.changed(Part::Scene));
}

#[test]
fn a_study_that_does_not_open_says_why() {
    let root = tempfile::tempdir().unwrap();
    let path = channel(root.path());
    let why = |path: &Path| block_on(files::open(path.to_owned())).unwrap_err();
    let gone = root.path().join("gone.json");
    assert_eq!(why(&gone), format!("There is no file {}.", gone.display()));
    let scene = path.with_file_name("scene.json");
    assert_eq!(
        why(&scene),
        "scene.json is scene/1, and Studio reads study/1."
    );
    std::fs::remove_file(&scene).unwrap();
    assert_eq!(
        why(&path),
        "study.json names the scene scene.json, which is not there."
    );
    std::fs::write(&path, r#"{"version": "study/1"}"#).unwrap();
    assert_eq!(why(&path), "study.json names no scene.");
    std::fs::write(&path, "{").unwrap();
    assert!(why(&path).starts_with("study.json cannot be read as JSON: "));
}

#[test]
fn a_file_is_replaced_whole_and_leaves_nothing_beside_it() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("a.json");
    // (new, then over what was read)
    save(&path, "one", "").unwrap();
    assert_eq!(read(&path), b"one");
    save(&path, "two", "one").unwrap();
    assert_eq!(read(&path), b"two");
    assert_eq!(names(root.path()), ["a.json"]);
}

#[test]
fn a_file_that_holds_something_else_than_was_read_is_not_replaced() {
    let root = tempfile::tempdir().unwrap();
    let (a, b) = (root.path().join("a.json"), root.path().join("b.json"));
    std::fs::write(&a, "a").unwrap();
    std::fs::write(&b, "theirs").unwrap();
    let new = || {
        vec![
            (a.clone(), b"new a".to_vec()),
            (b.clone(), b"new b".to_vec()),
        ]
    };
    let refused = block_on(files::save(new(), vec![b"a".to_vec(), b"b".to_vec()]));
    let theirs = vec![(b.clone(), b"theirs".to_vec())];
    assert_eq!(refused, Err(SaveError::Changed(theirs)));
    // neither is written, also not the one that could be
    assert_eq!((read(&a), read(&b)), (b"a".to_vec(), b"theirs".to_vec()));
    // one that was never read is another's as well
    let refused = save(&b, "new b", "");
    assert!(matches!(refused, Err(SaveError::Changed(_))));
    // with the user's word: what is there is what was read
    block_on(files::save(new(), vec![b"a".to_vec(), b"theirs".to_vec()])).unwrap();
    assert_eq!((read(&a), read(&b)), (b"new a".to_vec(), b"new b".to_vec()));
}

#[test]
fn a_file_that_is_not_changed_here_is_only_written_where_it_is_gone() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("scene.json");
    std::fs::write(&path, "theirs, newer").unwrap();
    save(&path, "as read", "as read").unwrap();
    assert_eq!(read(&path), b"theirs, newer");
    std::fs::remove_file(&path).unwrap();
    save(&path, "as read", "as read").unwrap();
    assert_eq!(read(&path), b"as read");
    // what is there already is no question
    save(&path, "as read", "").unwrap();
}

#[test]
fn a_file_that_cannot_be_written_says_why_and_stays() {
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("no/such/folder/study.json");
    let folder = missing.parent().unwrap().display().to_string();
    match save(&missing, "new", "") {
        Err(SaveError::Failed { path, why, .. }) => {
            assert_eq!(path, missing);
            assert_eq!(why, format!("there is no folder {folder}"));
        }
        other => panic!("{other:?}"),
    }
    // one its owner protects is not replaced, though its folder would allow it
    let path = root.path().join("a.json");
    std::fs::write(&path, "a").unwrap();
    let mut rights = std::fs::metadata(&path).unwrap().permissions();
    rights.set_readonly(true);
    std::fs::set_permissions(&path, rights).unwrap();
    match save(&path, "new", "a") {
        Err(SaveError::Failed { why, .. }) => assert_eq!(why, "it is read only"),
        other => panic!("{other:?}"),
    }
    assert_eq!(read(&path), b"a");
    assert_eq!(names(root.path()), ["a.json"]);
}

#[test]
fn two_files_are_never_saved_as_one() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("study.json");
    std::fs::write(&path, "study").unwrap();
    let again = root.path().join("./study.json");
    let files = vec![
        (path.clone(), b"new study".to_vec()),
        (again, b"scene".to_vec()),
    ];
    match block_on(files::save(
        files,
        vec![b"study".to_vec(), b"study".to_vec()],
    )) {
        Err(SaveError::Failed { why, .. }) => {
            assert_eq!(why, "the study and its scene would be the same file");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(read(&path), b"study");
}

#[cfg(unix)]
#[test]
fn a_link_to_a_file_stays_a_link_and_its_rights_stay() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let (path, link) = (root.path().join("a.json"), root.path().join("link.json"));
    std::fs::write(&path, "a").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    std::os::unix::fs::symlink(&path, &link).unwrap();
    save(&link, "new", "a").unwrap();
    assert!(link.is_symlink());
    assert_eq!(read(&path), b"new");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
}

#[test]
fn the_facts_of_the_files_a_study_names() {
    let root = tempfile::tempdir().unwrap();
    let dir = channel(root.path()).parent().unwrap().to_owned();
    let file = |role, pointer: &str, path: &str| {
        let beside = Part::Study;
        let at = At::new(beside, pointer);
        let path_written = path.to_owned();
        let side = SideFile {
            role,
            at,
            path: path_written,
            beside,
        };
        (side, dir.join(path))
    };
    let look = |files: Vec<(SideFile, PathBuf)>| block_on(files::facts(files));
    let facts = look(vec![file(Role::CellModel, "/cells/model", "cell.xml")]);
    let of = |facts: &Facts, at: &str| facts.files[&At::new(Part::Study, at)].clone();
    let unreadable = |why: &str| FileFact::Unreadable(why.into());
    assert_eq!(of(&facts, "/cells/model"), FileFact::Found);
    assert!(
        facts
            .model
            .unwrap()
            .species
            .iter()
            .any(|s| s.id == "D_blood")
    );
    assert_eq!(look(vec![]), Facts::default());
    let facts = look(vec![
        file(Role::Mesh, "/a", "gone.msh"),
        file(Role::Mesh, "/b", "."),
        file(Role::Vessels, "/c", "."),
        file(Role::Vessels, "/d", "cell.xml"),
        file(Role::Map, "/e", "."),
        file(Role::Polygons, "/f", "scene.json"),
        file(Role::CellModel, "/g", "scene.json"),
    ]);
    assert_eq!(of(&facts, "/a"), FileFact::Missing);
    assert_eq!(of(&facts, "/b"), unreadable("it is a folder, not a file."));
    assert_eq!(of(&facts, "/c"), FileFact::Found);
    assert_eq!(of(&facts, "/d"), unreadable("it is a file, not a folder."));
    assert_eq!(
        of(&facts, "/e"),
        unreadable("it is no Zarr v3 array: there is no zarr.json in it.")
    );
    assert_eq!(of(&facts, "/f"), FileFact::Found);
    assert!(matches!(of(&facts, "/g"), FileFact::Unreadable(_)));
    assert_eq!(facts.model, None);
    // a map is an array of two dimensions that the simulator reads
    let map = |name: &str, map: &MapBuilder| map.write(&dir.join(name));
    let small = || MapBuilder::new([4, 5], |r, c| (r + c) as f64);
    map("map.zarr", &small());
    map("bytes.zarr", &small().data_type("uint8").fill(0.into()));
    let mut large = small().metadata();
    large["shape"] = [5000, 5000].into();
    large["chunk_grid"]["configuration"]["chunk_shape"] = [5000, 5000].into();
    std::fs::create_dir(dir.join("whole.zarr")).unwrap();
    std::fs::write(dir.join("whole.zarr/zarr.json"), large.to_string()).unwrap();
    let facts = look(vec![
        file(Role::Map, "/a", "map.zarr"),
        file(Role::Map, "/b", "gone.zarr"),
        file(Role::Map, "/c", "scene.json"),
        file(Role::Map, "/d", "bytes.zarr"),
        file(Role::Map, "/e", "whole.zarr"),
    ]);
    // what only Studio does not do is told apart
    let whole = "its chunks are of 5000 x 5000 pixels, more than the 4096 x 4096 that Studio reads \
                 at once.";
    assert_eq!(of(&facts, "/e"), FileFact::NotDrawn(whole.into()));
    assert_eq!(of(&facts, "/a"), FileFact::Found);
    assert_eq!(of(&facts, "/b"), FileFact::Missing);
    let file = "it is a file, and a map is the folder of a Zarr array.";
    assert_eq!(of(&facts, "/c"), unreadable(file));
    let bytes = "its values are uint8, and a run takes maps of float32 or float64.";
    assert_eq!(of(&facts, "/d"), unreadable(bytes));
}

#[test]
fn of_the_checks_that_wait_only_the_newest_is_done() {
    let mut checks = ThreadChecks::new(egui::Context::default());
    let id = |revision| CheckId {
        document: 1,
        revision,
        facts: 0,
    };
    let study =
        |dt: i32| json!({"version": "study/1", "scene": "s", "fields": [], "time": {"dt": dt}});
    for revision in 0..5 {
        checks.ask(
            id(revision),
            study(revision as i32),
            Value::Null,
            Facts::default(),
        );
    }
    let mut done = Vec::new();
    let start = Instant::now();
    while done.len() < 2 {
        assert!(start.elapsed() < Duration::from_secs(20), "{done:?}");
        if let Some((id, checked)) = checks.take() {
            assert!(checked.errors() > 0);
            done.push(id.revision);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(done, [0, 4]);
    std::thread::sleep(Duration::from_millis(50));
    assert!(checks.take().is_none());
}

#[test]
fn a_file_past_the_limit_is_compared_with_what_was_written() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("study.json");
    let large = |c: &str| c.repeat(33 << 20);
    save(&path, &large("a"), "").unwrap();
    save(&path, &large("b"), &large("a")).unwrap();
    // also where it is small again, and where another program made it as large
    save(&path, "c", &large("b")).unwrap();
    std::fs::write(&path, large("d")).unwrap();
    let there = vec![(path.clone(), large("d").into_bytes())];
    assert_eq!(
        save(&path, &large("e"), "c"),
        Err(SaveError::Changed(there))
    );
}

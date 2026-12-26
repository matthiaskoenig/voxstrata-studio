//! The studies opened last, which the window offers after a restart.

mod common;

#[path = "common/build.rs"]
mod build;

use egui_kittest::kittest::Queryable;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use voxstrata_studio::StudioApp;

/// The window with its settings in `folder`, as the program opens it.
fn window(folder: &Path) -> build::Window {
    window_of(folder, None)
}

fn window_of(folder: &Path, study: Option<&Path>) -> build::Window {
    let folder = folder.to_owned();
    let study = study.map(|path| path.display().to_string());
    let mut h = build::harness([1440.0, 900.0], move |cc| {
        let app = StudioApp::launch(cc, study.as_deref(), None).unwrap();
        app.with_settings(folder)
    });
    build::settle(&mut h);
    h
}

/// A folder of its own for a test, by the path it has on the disk: studies are kept by that one,
/// and the system's folder for such is behind a link on macOS.
fn folder() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dunce::canonicalize(dir.path()).unwrap();
    (dir, path)
}

/// Another channel, in the folder `name` of `root`.
fn a_study(root: &Path, name: &str) -> PathBuf {
    std::fs::create_dir_all(root.join(name)).unwrap();
    build::study::channel(&root.join(name))
}

fn kept(folder: &Path) -> Vec<PathBuf> {
    let text = std::fs::read(folder.join("settings.json")).unwrap_or(b"{}".into());
    let value: Value = serde_json::from_slice(&text).unwrap();
    serde_json::from_value(value["recent"].clone()).unwrap_or_default()
}

#[test]
fn the_studies_opened_last_are_offered_after_a_restart() {
    let ((_dir, root), settings) = (folder(), tempfile::tempdir().unwrap());
    let studies: Vec<PathBuf> = (0..6)
        .map(|i| {
            let path = a_study(&root, &format!("in{i}"));
            let to = root.join(format!("study{i}"));
            std::fs::rename(path.parent().unwrap(), &to).unwrap();
            to.join("study.json")
        })
        .collect();
    let mut h = window(settings.path());
    assert!(!build::says(&h, "Continue with"));
    for path in &studies {
        h.state_mut().open_study(path.clone());
        build::settle(&mut h);
    }
    // the same by another way is the same
    let again = root.join("study0/../study4/study.json");
    h.state_mut().open_study(again);
    build::settle(&mut h);
    drop(h);
    let order = [4, 5, 3, 2, 1].map(|i| studies[i].clone());
    assert_eq!(kept(settings.path()), order);

    let mut h = window(settings.path());
    assert!(h.state().builder().is_none(), "nothing starts by itself");
    assert!(build::button(&h, "Continue with study4"));
    for name in ["study5", "study3", "study2", "study1"] {
        assert!(build::button(&h, name), "{name}: {:?}", build::words(&h));
    }
    build::click(&mut h, "Continue with study4");
    build::settle(&mut h);
    assert_eq!(h.state().builder().unwrap().name(), "study4");
    assert!(!build::says(&h, "Stop"), "it starts nothing");
}

#[test]
fn a_study_is_kept_by_the_path_it_has_on_the_disk() {
    let ((_dir, root), settings) = (folder(), tempfile::tempdir().unwrap());
    let study = a_study(&root, "in");
    std::fs::create_dir(root.join("other")).unwrap();
    let ways = vec![
        root.join("other/../in/channel/study.json"),
        // (a link to a folder: Windows makes one only for an administrator or a developer)
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("in"), root.join("link")).unwrap();
            root.join("link/channel/study.json")
        },
    ];
    for way in &ways {
        let settings = tempfile::tempdir().unwrap();
        let mut h = window(settings.path());
        h.state_mut().open_study(way.clone());
        build::settle(&mut h);
        let list = kept(settings.path());
        assert_eq!(list, std::slice::from_ref(&study), "{}", way.display());
    }
    // those a list has already are one, and one that is gone stays as it is written
    let gone = root.join("other/../lost/study.json");
    let mut list = ways;
    list.insert(0, gone.clone());
    let text = json!({ "recent": list }).to_string();
    std::fs::write(settings.path().join("settings.json"), text).unwrap();
    let mut h = window(settings.path());
    h.state_mut().open_study(study.clone());
    build::settle(&mut h);
    assert_eq!(kept(settings.path()), [study, gone]);
}

#[test]
fn a_study_that_is_gone_is_shown_as_gone_and_can_be_removed() {
    let (root, settings) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let there = build::study::channel(root.path());
    let gone = root.path().join("lost/study.json");
    let text = json!({"recent": [gone, there], "other": 1}).to_string();
    std::fs::write(settings.path().join("settings.json"), text).unwrap();
    let mut h = window(settings.path());
    // (the newest that is there is the one to go on with)
    assert!(build::button(&h, "Continue with channel"));
    assert!(!build::button(&h, "lost") && build::says(&h, "lost"));
    build::assert_says(&h, "gone");
    build::click(&mut h, "Remove lost from the list");
    build::settle(&mut h);
    assert!(!build::says(&h, "lost"));
    assert_eq!(kept(settings.path()), [there]);
    let text = std::fs::read_to_string(settings.path().join("settings.json")).unwrap();
    assert!(text.contains("\"other\": 1"), "{text}");
}

#[test]
fn a_list_written_by_hand_is_cut_to_what_it_may_hold() {
    let settings = tempfile::tempdir().unwrap();
    let mut paths: Vec<String> = (0..50)
        .map(|i| build::nowhere(&format!("{i}/study.json")))
        .collect();
    paths.insert(0, "relative/study.json".into());
    let text = json!({ "recent": paths }).to_string();
    std::fs::write(settings.path().join("settings.json"), text).unwrap();
    let h = window(settings.path());
    assert_eq!(h.state().settings().recent.len(), 5);
    assert!(!build::says(&h, "relative") && !build::says(&h, "Continue with"));
}

#[test]
fn a_study_is_remembered_where_it_is_saved() {
    let ((_dir, root), settings) = (folder(), tempfile::tempdir().unwrap());
    let to = root.join("new");
    std::fs::create_dir(&to).unwrap();
    let (folder, there) = (settings.path().to_owned(), to.clone());
    let mut h = build::harness([1440.0, 900.0], move |cc| {
        let app = StudioApp::launch(cc, None, None)
            .unwrap()
            .with_settings(folder);
        app.with_folder_picker(Box::new(build::picks(&[&there])))
    });
    build::settle(&mut h);
    build::click(&mut h, "New study");
    build::settle(&mut h);
    assert_eq!(kept(settings.path()), Vec::<PathBuf>::new());
    build::save(&mut h);
    assert_eq!(kept(settings.path()), [to.join("study.json")]);
}

#[test]
fn two_windows_keep_the_studies_of_both() {
    let ((_dir, root), settings) = (folder(), tempfile::tempdir().unwrap());
    let (a, b) = (a_study(&root, "a"), a_study(&root, "b"));
    let (mut one, mut two) = (window(settings.path()), window(settings.path()));
    one.state_mut().open_study(a.clone());
    build::settle(&mut one);
    two.state_mut().open_study(b.clone());
    build::settle(&mut two);
    assert_eq!(kept(settings.path()), [b, a]);
}

#[test]
fn the_recent_studies_look_as_drawn() {
    let (_dir, root) = folder();
    let mut paths = Vec::new();
    for name in [
        "lobule",
        "channel",
        "a_study_whose_name_is_longer_than_its_button_may_ever_be",
    ] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        let path = root.join(name).join("study.json");
        std::fs::write(&path, "{}").unwrap();
        paths.push(path);
    }
    paths.insert(0, root.join("lost/4nM.study.json"));
    let settings = tempfile::tempdir().unwrap();
    let text = json!({ "recent": paths }).to_string();
    std::fs::write(settings.path().join("settings.json"), text).unwrap();
    let folder = settings.path().to_owned();
    let mut h = build::harness([1000.0, 700.0], move |cc| {
        let app = StudioApp::launch(cc, None, None).unwrap();
        app.with_settings(folder)
    });
    let mut results = egui_kittest::SnapshotResults::new();
    let mut picture = |h: &mut build::Window, name: &str| {
        h.event(egui::Event::PointerGone);
        build::settle(h);
        // (the folders are of this machine: they are covered, over the frame drawn last)
        let folders: Vec<_> = h
            .query_all_by_label_contains(root.to_str().unwrap())
            .map(|folder| folder.rect())
            .collect();
        assert_eq!(folders.len(), 4);
        for folder in folders {
            h.mask(folder.with_max_x(700.0));
        }
        results.add(common::try_snapshot(h, name));
    };
    picture(&mut h, "recent_dark");
    build::palette(&mut h, "Theme Graphite Light");
    h.ctx
        .all_styles_mut(|s| s.visuals.text_cursor.blink = false);
    picture(&mut h, "recent_light");
    build::compare(results);
}

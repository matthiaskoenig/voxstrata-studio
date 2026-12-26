//! The settings: kept in a file, changed in their dialog, checked as they are typed; a program
//! named there is started only once it is meant. Every window here has a folder of its own for them
//! and an environment of the test's own, so none sees those of the user of this machine.
#![cfg(not(target_arch = "wasm32"))]

#[path = "common/build.rs"]
mod build;
mod common;
#[path = "../../voxstrata-compute/tests/supervised/mod.rs"]
mod supervised;

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use build::{
    Window, a_channel, assert_says, click, compare, field, harness, json_of, palette, says, settle,
    snapshot, until, until_said, wait,
};
use eframe::App as _;
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use tempfile::TempDir;
use voxstrata_compute::find::{CONTRACTS_VERSION, VERSION_WITHIN};
use voxstrata_devhost::fakes;
use voxstrata_studio::StudioApp;
use voxstrata_studio::settings::{
    self, Asked, Check, ComposeSettings, FILE, Finding, Grade, Item, Settings,
};

const SIZE: [f32; 2] = [1280.0, 800.0];

type Vars = Vec<(&'static str, OsString)>;

/// The window whose settings are in `folder`, in an environment of `vars` alone.
fn window(
    folder: &Path,
    vars: Vars,
    with: impl FnOnce(StudioApp) -> StudioApp + 'static,
) -> Window {
    let folder = folder.to_owned();
    harness(SIZE, move |cc| {
        let vars: HashMap<_, _> = vars.into_iter().collect();
        let app = StudioApp::launch(cc, None, None)
            .expect("the window opens")
            .with_settings(folder)
            .with_environment(Arc::new(move |name| vars.get(name).cloned()));
        with(app)
    })
}

fn settled(folder: &Path, vars: Vars) -> Window {
    let mut h = window(folder, vars, |app| app);
    settle(&mut h);
    h
}

fn open_dialog(h: &mut Window) {
    palette(h, "settings");
    settle(h);
}

/// The part of the dialog's field `name` that is typed in; that of the command has several lines.
fn role(name: &str) -> Role {
    match name {
        "Command" => Role::MultilineTextInput,
        _ => Role::TextInput,
    }
}

/// Types `text` into the setting `name`, in place of what it holds.
fn type_into(h: &mut Window, name: &str, text: &str) {
    h.get_by_role_and_label(role(name), name).focus();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.step();
    if text.is_empty() {
        h.key_press(Key::Delete);
    } else {
        h.event(egui::Event::Text(text.into()));
    }
    h.step();
    h.step();
}

fn kept(folder: &Path) -> Value {
    json_of(&folder.join(FILE))
}

/// The names of the files in `folder`, sorted.
fn files(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// A fake simulator in a folder of its own, which notes the processes it was.
fn simulator(mut script: Value) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    script["pids"] = "pids.txt".into();
    let program = fakes::simulator(&script, dir.path());
    (dir, program)
}

/// How often the simulator in `dir` was started; nothing of it is left.
fn starts(dir: &TempDir) -> usize {
    let pids = std::fs::read_to_string(dir.path().join("pids.txt")).unwrap_or_default();
    #[cfg(unix)]
    pids.lines()
        .for_each(|pid| supervised::nothing_is_left_of(pid.parse().unwrap()));
    pids.lines().count()
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

// --- the file -----------------------------------------------------------------------------------

#[test]
fn settings_are_kept_over_a_restart() {
    let root = tempfile::tempdir().unwrap();
    // (nothing is made before something is changed)
    let folder = root.path().join("not/yet");
    let runs = root.path().join("runs");
    std::fs::create_dir(&runs).unwrap();
    let mut h = settled(&folder, vec![]);
    assert_eq!(*h.state().settings(), Settings::default());
    assert!(!folder.exists());
    open_dialog(&mut h);
    type_into(&mut h, "Folder of runs", &text(&runs));
    type_into(
        &mut h,
        "Command",
        "/opt/python\n-m\nmodels.compose  serve\n\n",
    );
    type_into(&mut h, "Service address", "http://127.0.0.1:9000");
    settle(&mut h);
    let changed = Settings {
        simulator: None,
        runs: Some(runs.clone()),
        compose: ComposeSettings {
            command: ["/opt/python", "-m", "models.compose  serve"]
                .map(Into::into)
                .into(),
            address: Some("http://127.0.0.1:9000".into()),
            ..ComposeSettings::default()
        },
        recent: Vec::new(),
    };
    assert_eq!(*h.state().settings(), changed);
    drop(h);
    assert_eq!(files(&folder), [FILE]);
    assert_eq!(
        kept(&folder),
        json!({
            "runs": text(&runs),
            "compose": {
                "command": ["/opt/python", "-m", "models.compose  serve"],
                "address": "http://127.0.0.1:9000",
            },
        })
    );
    let mut h = settled(&folder, vec![]);
    assert_eq!(*h.state().settings(), changed);
    open_dialog(&mut h);
    assert_eq!(field(&h, "Folder of runs"), text(&runs));
    // what is emptied is no setting any more
    for name in ["Folder of runs", "Service address", "Command"] {
        type_into(&mut h, name, "");
    }
    settle(&mut h);
    assert_eq!(*h.state().settings(), Settings::default());
    assert_eq!(kept(&folder), json!({}));
}

#[test]
fn the_default_command_starts_the_service_of_the_models() {
    let command = ComposeSettings::default().command;
    assert_eq!(
        command,
        ["python", "-m", "voxstrata_models.compose", "serve"]
    );
}

#[test]
fn a_change_is_written_when_the_window_is_saved() {
    struct Nowhere;
    impl eframe::Storage for Nowhere {
        fn get_string(&self, _: &str) -> Option<String> {
            None
        }
        fn set_string(&mut self, _: &str, _: String) {}
        fn remove_string(&mut self, _: &str) {}
        fn flush(&mut self) {}
    }
    let root = tempfile::tempdir().unwrap();
    let mut h = settled(root.path(), vec![]);
    let runs = PathBuf::from("/somewhere");
    h.state_mut().set_settings(Settings {
        runs: Some(runs.clone()),
        ..Settings::default()
    });
    // (no frame is drawn any more as the window closes)
    h.state_mut().save(&mut Nowhere);
    let file = root.path().join(FILE);
    supervised::appears(&file);
    assert_eq!(kept(root.path()), json!({"runs": "/somewhere"}));
}

#[test]
fn settings_that_cannot_be_read_start_from_the_defaults_and_say_so() {
    let whole = br#"{"runs": "/a", "simulator": 5}"#.as_slice();
    for (bytes, why) in [
        (b"{\"runs\": \"/a\"".as_slice(), "EOF while parsing"),
        (whole, "invalid type"),
        (b"[]", "invalid type"),
        (b"\xff\xfe", "expected value"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join(FILE);
        std::fs::write(&file, bytes).unwrap();
        let mut h = window(root.path(), vec![], |app| app);
        until_said(&mut h, "The settings could not be read");
        assert_says(&h, why);
        assert_eq!(*h.state().settings(), Settings::default());
        // nothing is done to it by looking at the settings
        open_dialog(&mut h);
        assert_says(&h, "Studio uses the defaults");
        click(&mut h, "Close");
        settle(&mut h);
        assert_eq!(files(root.path()), [FILE]);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        // once something is changed it is kept beside the new one
        std::fs::write(
            root.path().join("settings.unreadable.json"),
            "an earlier one",
        )
        .unwrap();
        open_dialog(&mut h);
        type_into(&mut h, "Folder of runs", "/b");
        until_said(&mut h, "settings.unreadable-2.json");
        settle(&mut h);
        assert_eq!(kept(root.path()), json!({"runs": "/b"}));
        let aside = std::fs::read(root.path().join("settings.unreadable-2.json")).unwrap();
        assert_eq!(aside, bytes);
        assert_eq!(
            files(root.path()),
            [
                FILE,
                "settings.unreadable-2.json",
                "settings.unreadable.json"
            ]
        );
        // and it is told once
        assert!(!says(&h, "Studio uses the defaults"));
    }
}

#[test]
fn settings_that_are_no_file_are_not_waited_for() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join(FILE)).unwrap();
    let mut h = window(root.path(), vec![], |app| app);
    until_said(&mut h, "it is a folder, not a file");
    // a file of any size is not read whole
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join(FILE),
        vec![b' '; (settings::MAX_BYTES + 1) as usize],
    )
    .unwrap();
    let mut h = window(root.path(), vec![], |app| app);
    until_said(&mut h, "it is larger than 1 MiB");
}

#[test]
fn settings_that_cannot_be_written_say_so_and_are_used() {
    let root = tempfile::tempdir().unwrap();
    // (a file where the folder is to be)
    let folder = root.path().join("folder");
    std::fs::write(&folder, "").unwrap();
    let mut h = window(&folder, vec![], |app| app);
    settle(&mut h);
    open_dialog(&mut h);
    type_into(&mut h, "Folder of runs", "/b");
    until_said(&mut h, "The settings are not saved");
    settle(&mut h);
    assert_eq!(h.state().settings().runs, Some("/b".into()));
    assert_eq!(std::fs::read(&folder).unwrap(), b"");
}

/// Lets nothing be written into `folder` from now on; the permissions it had.
#[cfg(unix)]
fn no_writes(folder: &Path) -> std::fs::Permissions {
    use std::os::unix::fs::PermissionsExt;
    let before = std::fs::metadata(folder).unwrap().permissions();
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    before
}

/// A file that a Studio which was killed left on its way does not keep the settings from being
/// written: the next free name is taken.
#[test]
fn a_file_left_on_its_way_does_not_hold_up_the_settings() {
    let root = tempfile::tempdir().unwrap();
    let taken = format!(".{FILE}.{}.tmp", std::process::id());
    std::fs::write(root.path().join(&taken), "").unwrap();
    let mut h = settled(root.path(), vec![]);
    open_dialog(&mut h);
    type_into(&mut h, "Folder of runs", "/b");
    until(&mut h, "the settings", |_| root.path().join(FILE).exists());
    settle(&mut h);
    assert!(!says(&h, "The settings are not saved"));
    assert_eq!(kept(root.path()), json!({"runs": "/b"}));
    assert_eq!(files(root.path()), [taken.as_str(), FILE]);
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_stays_in_its_place_when_the_new_one_is_not_written() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(FILE);
    std::fs::write(&file, "{").unwrap();
    // (the new one is written beside it first, and nothing is written there)
    let writable = no_writes(root.path());
    let mut h = settled(root.path(), vec![]);
    open_dialog(&mut h);
    type_into(&mut h, "Folder of runs", "/b");
    until_said(&mut h, "The settings are not saved");
    settle(&mut h);
    assert_eq!(files(root.path()), [FILE]);
    assert_eq!(std::fs::read(&file).unwrap(), b"{");
    assert_says(
        &h,
        &format!("The file that could not be read is still {}", text(&file)),
    );
    // once it can be written it is, and the old one is beside it
    std::fs::set_permissions(root.path(), writable).unwrap();
    type_into(&mut h, "Folder of runs", "/c");
    until_said(&mut h, "settings.unreadable.json");
    settle(&mut h);
    assert_eq!(kept(root.path()), json!({"runs": "/c"}));
    assert_eq!(files(root.path()), [FILE, "settings.unreadable.json"]);
}

#[cfg(unix)]
#[test]
fn a_change_that_was_not_saved_and_is_taken_back_leaves_nothing_to_say() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join(FILE), r#"{"runs": "/a"}"#).unwrap();
    let writable = no_writes(root.path());
    let mut h = settled(root.path(), vec![]);
    open_dialog(&mut h);
    type_into(&mut h, "Folder of runs", "/b");
    until_said(&mut h, "The settings are not saved");
    std::fs::set_permissions(root.path(), writable).unwrap();
    // (what the toast said is gone with it)
    click(&mut h, "Close");
    settle(&mut h);
    open_dialog(&mut h);
    type_into(&mut h, "Folder of runs", "/a");
    settle(&mut h);
    for _ in 0..120 {
        h.step();
    }
    assert!(!says(&h, "The settings are not saved"));
}

#[test]
fn what_another_studio_wrote_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(FILE);
    let before = json!({"later": {"b": 1, "a": 2}, "simulator": "/s", "compose": {"new": true}});
    std::fs::write(&file, before.to_string()).unwrap();
    let mut h = settled(root.path(), vec![]);
    // another window, of a newer Studio too, wrote since
    let other = json!({
        "later": {"b": 1, "a": 2}, "simulator": "/other", "compose": {"new": true, "dir": "/d"},
    });
    std::fs::write(&file, other.to_string()).unwrap();
    let mut settings = h.state().settings().clone();
    settings.compose.root = Some("/r".into());
    h.state_mut().set_settings(settings);
    settle(&mut h);
    let mut expected = other;
    expected["compose"]["root"] = "/r".into();
    assert_eq!(kept(root.path()), expected);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(
        text.find("\"b\"") < text.find("\"a\""),
        "the order is theirs"
    );
    // the one changed here wins, and what is taken away here goes
    let settings = Settings::default();
    h.state_mut().set_settings(settings);
    settle(&mut h);
    expected["compose"] = json!({"new": true, "dir": "/d"});
    expected.as_object_mut().unwrap().shift_remove("simulator");
    assert_eq!(kept(root.path()), expected);
}

#[test]
fn a_window_for_a_picture_neither_reads_nor_writes_the_settings() {
    for bench in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("settings");
        std::fs::create_dir(&folder).unwrap();
        let bytes = br#"{"runs": "/kept"}"#;
        std::fs::write(folder.join(FILE), bytes).unwrap();
        // (in a folder that is not there, so that the window stays)
        let picture = root.path().join("none/picture.png");
        let mut h = window(&folder, vec![], move |app| {
            if bench {
                app.bench_when_settled(1e6, Instant::now())
            } else {
                app.screenshot_when_settled(picture)
            }
        });
        wait(&mut h);
        assert_eq!(*h.state().settings(), Settings::default());
        h.state_mut().set_settings(Settings {
            runs: Some("/other".into()),
            ..Settings::default()
        });
        wait(&mut h);
        assert_eq!(files(&folder), [FILE]);
        assert_eq!(std::fs::read(folder.join(FILE)).unwrap(), bytes);
    }
}

#[test]
fn a_window_that_was_given_no_folder_keeps_its_settings_to_itself() {
    let mut h = harness(SIZE, |cc| {
        StudioApp::launch(cc, None, None)
            .expect("the window opens")
            .with_environment(Arc::new(|_| None))
    });
    settle(&mut h);
    open_dialog(&mut h);
    assert_says(&h, "This window does not keep its settings");
    type_into(&mut h, "Folder of runs", "/b");
    settle(&mut h);
    assert_eq!(h.state().settings().runs, Some("/b".into()));
}

// --- the checks ---------------------------------------------------------------------------------

#[test]
fn the_simulator_found_is_shown_with_its_version_and_what_named_it() {
    let root = tempfile::tempdir().unwrap();
    let (of_setting, setting) = simulator(json!({"version": CONTRACTS_VERSION}));
    let (of_variable, variable) = simulator(json!({"version": "0.1.0"}));
    let vars = vec![("VOXSTRATA_BIN", variable.clone().into())];
    let mut h = settled(root.path(), vars);
    assert_eq!(
        starts(&of_variable),
        0,
        "nothing is started before it is asked for"
    );
    open_dialog(&mut h);
    assert_says(
        &h,
        &format!(
            "voxstrata 0.1.0, named by VOXSTRATA_BIN: {}",
            text(&variable)
        ),
    );
    assert_says(&h, &format!("Studio is built for {CONTRACTS_VERSION}"));
    // (Studio does not look at the folder again and again)
    wait(&mut h);
    assert_eq!(starts(&of_variable), 1);
    type_into(&mut h, "Simulator", &text(&setting));
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_says(&h, &format!("voxstrata {CONTRACTS_VERSION}"));
    assert!(!says(&h, "VOXSTRATA_BIN:") && !says(&h, "Studio is built for"));
    // a wrong one is an error, though the variable names another
    let gone = root.path().join("gone");
    type_into(&mut h, "Simulator", &text(&gone));
    settle(&mut h);
    assert_says(&h, &format!("There is no file {}.", text(&gone)));
    assert!(!says(&h, "voxstrata 0.1.0"));
    assert_eq!((starts(&of_setting), starts(&of_variable)), (1, 1));
    // the path is kept as it was written
    assert_eq!(h.state().settings().simulator, Some(gone));
}

#[test]
fn what_is_not_there_is_said_under_its_field() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("a file");
    std::fs::write(&file, "").unwrap();
    let mut h = settled(&root.path().join("settings"), vec![]);
    open_dialog(&mut h);
    // nothing named and nothing found: that is no fault of a setting
    assert_says(
        &h,
        "No voxstrata was found: VOXSTRATA_BIN is not set, and it is not on PATH.",
    );
    assert_says(&h, "python is not on PATH.");
    let gone = root.path().join("gone");
    for (name, typed, said) in [
        (
            "Folder of runs",
            text(&gone),
            format!("There is no folder {}.", text(&gone)),
        ),
        (
            "Working folder",
            text(&file),
            format!("{} is a file, not a folder.", text(&file)),
        ),
        (
            "Compositions",
            "models".into(),
            "models is not a full path. Write it from the root of the disk.".into(),
        ),
        // (the service makes it)
        (
            "Results",
            text(&gone),
            "It is made with the first result.".into(),
        ),
        (
            "Vessels",
            format!("{} ", text(root.path())),
            "It ends with a space.".into(),
        ),
        (
            "Service address",
            "127.0.0.1:8765".into(),
            "An address starts with http:// or https://".into(),
        ),
        (
            "Service address",
            "http://127.0.0.1:8765".into(),
            "Studio starts no service".into(),
        ),
        (
            "Command",
            "bin/python\n-m".into(),
            "bin/python is not a full path.".into(),
        ),
    ] {
        // (Windows takes a name with a space at its end for the name without it: the folder
        // is there)
        if cfg!(windows) && said == "It ends with a space." {
            continue;
        }
        type_into(&mut h, name, &typed);
        settle(&mut h);
        assert_says(&h, &said);
    }
}

type Answers = Arc<Mutex<Vec<(Item, String, Sender<Vec<Finding>>)>>>;

/// A check of the simulator that answers when the test does. The others are good at once.
fn held_check() -> (Check, Answers) {
    let answers = Answers::default();
    let asked = answers.clone();
    let check: Check = Arc::new(move |item, of: &Asked| {
        if item != Item::Simulator {
            return Vec::new();
        }
        let (answer, answered): (_, Receiver<Vec<Finding>>) = channel();
        asked
            .lock()
            .unwrap()
            .push((item, of.text.to_owned(), answer));
        let bound = Duration::from_secs(60);
        answered.recv_timeout(bound).unwrap_or_default()
    });
    (check, answers)
}

#[test]
fn one_check_of_a_field_runs_at_a_time_and_the_newest_text_wins() {
    let root = tempfile::tempdir().unwrap();
    let (check, answers) = held_check();
    let mut h = window(root.path(), vec![], |app| app.with_setting_check(check));
    h.step();
    palette(&mut h, "settings");
    let asked = |answers: &Answers| -> Vec<String> {
        let asked = answers.lock().unwrap();
        asked.iter().map(|(_, text, _)| text.clone()).collect()
    };
    let answer = |answers: &Answers, i: usize, said: &str| {
        let finding = Finding {
            grade: Grade::Error,
            text: said.into(),
        };
        answers.lock().unwrap()[i].2.send(vec![finding]).unwrap();
    };
    until(&mut h, "the first check", |_| asked(&answers) == [""]);
    // the window goes on while it is under way, and starts no other one of the field
    for typed in ["/a", "/a/b", "/a/b/c"] {
        type_into(&mut h, "Simulator", typed);
        wait(&mut h);
        assert_eq!(asked(&answers), [""]);
    }
    assert_says(&h, "Checking");
    // its answer is of another text
    answer(&answers, 0, "for nothing");
    until(&mut h, "the newest", |_| asked(&answers).len() == 2);
    wait(&mut h);
    assert_eq!(asked(&answers), ["", "/a/b/c"]);
    assert!(!says(&h, "for nothing"));
    // typed on, and back: the answer is of the text there
    type_into(&mut h, "Simulator", "/a/b");
    answer(&answers, 1, "for /a/b/c");
    until(&mut h, "the third", |_| asked(&answers).len() == 3);
    assert!(!says(&h, "for /a/b/c"));
    answer(&answers, 2, "for /a/b");
    until_said(&mut h, "for /a/b");
    // (nothing more is asked while nothing is typed)
    settle(&mut h);
    wait(&mut h);
    assert_eq!(asked(&answers).len(), 3);
}

#[test]
fn a_check_that_fails_says_so() {
    let root = tempfile::tempdir().unwrap();
    let check: Check = Arc::new(|item, _| match item {
        Item::Runs => panic!("the disk is gone"),
        _ => Vec::new(),
    });
    let mut h = window(root.path(), vec![], |app| app.with_setting_check(check));
    h.step();
    open_dialog(&mut h);
    assert_says(&h, "Studio failed while it checked this: the disk is gone.");
}

/// Types `text` at the end of the setting `name`, which has the keyboard then.
fn type_on(h: &mut Window, name: &str, text: &str) {
    h.get_by_role_and_label(role(name), name).focus();
    h.key_press(Key::End);
    h.step();
    h.event(egui::Event::Text(text.into()));
    h.step();
}

const ASKS: &str = "A program. Press Enter to ask for its version.";

#[test]
fn a_program_on_the_way_to_the_one_typed_is_never_started() {
    let root = tempfile::tempdir().unwrap();
    let (dir, on_the_way) = simulator(json!({}));
    // `/home/me/run` is a program, and what is typed is `/home/me/run-mine/voxstrata`
    let mine = PathBuf::from(format!("{}-mine", text(&on_the_way)));
    std::fs::create_dir(&mine).unwrap();
    let meant = fakes::simulator(&json!({"version": "9.9.9", "pids": "../mine.txt"}), &mine);
    let rest = text(&meant)[text(&on_the_way).len()..].to_owned();
    let mut h = settled(root.path(), vec![]);
    open_dialog(&mut h);
    type_into(&mut h, "Simulator", &text(&on_the_way));
    // (it settles once the check of the text is back: each pause is longer than the delay)
    settle(&mut h);
    assert_eq!(starts(&dir), 0, "started on the way");
    assert_says(&h, ASKS);
    for key in rest.chars() {
        type_on(&mut h, "Simulator", &key.to_string());
        settle(&mut h);
        assert_eq!(starts(&dir), 0, "started on the way");
    }
    assert_says(&h, ASKS);
    let started = dir.path().join("mine.txt");
    assert!(!started.exists(), "it is started before it is meant");
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_says(&h, "voxstrata 9.9.9");
    assert!(started.exists());
    assert_eq!(starts(&dir), 0);
}

#[test]
fn enter_asks_the_program_for_its_version() {
    let root = tempfile::tempdir().unwrap();
    let (dir, program) = simulator(json!({"version": "9.9.9"}));
    let mut h = settled(root.path(), vec![]);
    open_dialog(&mut h);
    // (at once, though the text is not checked yet)
    type_into(&mut h, "Simulator", &text(&program));
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_says(&h, "voxstrata 9.9.9");
    assert!(!says(&h, ASKS));
    assert_eq!(starts(&dir), 1);
    // the field keeps the keyboard; left later, there is nothing more to ask
    let node = h.get_by_role_and_label(Role::TextInput, "Simulator");
    assert!(node.accesskit_node().is_focused());
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(starts(&dir), 1);
    // Enter again asks again: it may have been mended
    h.get_by_role_and_label(Role::TextInput, "Simulator")
        .focus();
    h.step();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(starts(&dir), 2);
}

#[test]
fn a_field_that_is_left_asks_the_program_for_its_version() {
    let root = tempfile::tempdir().unwrap();
    let (dir, program) = simulator(json!({"version": "9.9.9"}));
    let mut h = settled(root.path(), vec![]);
    open_dialog(&mut h);
    type_into(&mut h, "Simulator", &text(&program));
    settle(&mut h);
    assert_says(&h, ASKS);
    assert_eq!(starts(&dir), 0);
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_says(&h, "voxstrata 9.9.9");
    assert_eq!(starts(&dir), 1);
}

/// Leaving the dialog is no way of meaning the program that was typed: nothing is started by
/// Escape or by Close.
#[test]
fn a_dialog_that_is_left_after_typing_starts_no_program() {
    for by_key in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let (dir, program) = simulator(json!({"version": "9.9.9"}));
        let mut h = settled(root.path(), vec![]);
        open_dialog(&mut h);
        type_into(&mut h, "Simulator", &text(&program));
        settle(&mut h);
        assert_says(&h, ASKS);
        let shown = |h: &Window| {
            let field = h.query_by_role_and_label(Role::TextInput, "Simulator");
            field.is_some()
        };
        while shown(&h) {
            match by_key {
                // (the first leaves the field)
                true => h.key_press(Key::Escape),
                false => click(&mut h, "Close"),
            }
            settle(&mut h);
        }
        // (longer than a check would wait)
        std::thread::sleep(std::time::Duration::from_millis(300));
        settle(&mut h);
        assert_eq!(starts(&dir), 0, "started by leaving, by the key: {by_key}");
        assert!(!says(&h, "voxstrata 9.9.9"));
    }
}

#[test]
fn the_dialog_asks_the_program_that_is_set_or_found_as_it_opens() {
    let (of_setting, setting) = simulator(json!({"version": "1.0.0"}));
    let (on_path, made) = simulator(json!({"version": "3.0.0"}));
    let name = format!("voxstrata{}", std::env::consts::EXE_SUFFIX);
    std::fs::rename(made, on_path.path().join(name)).unwrap();
    let path = || vec![("PATH", on_path.path().into())];
    let root = tempfile::tempdir().unwrap();
    let mut h = settled(root.path(), path());
    open_dialog(&mut h);
    assert_says(&h, "voxstrata 3.0.0, found on PATH");
    // left as it is, there is nothing more to ask
    h.key_press(Key::Tab);
    settle(&mut h);
    assert_eq!(starts(&on_path), 1);
    // emptied while something else is to be typed, it is only looked for
    type_into(&mut h, "Simulator", "/");
    settle(&mut h);
    type_into(&mut h, "Simulator", "");
    settle(&mut h);
    assert_says(&h, "A program, found on PATH: ");
    assert_says(&h, "Press Enter to ask for its version.");
    assert_eq!(starts(&on_path), 1);
    drop(h);
    let kept = json!({ "simulator": text(&setting) });
    std::fs::write(root.path().join(FILE), kept.to_string()).unwrap();
    let mut h = settled(root.path(), path());
    assert_eq!(starts(&of_setting), 0);
    open_dialog(&mut h);
    assert_says(&h, "voxstrata 1.0.0");
    assert_eq!((starts(&of_setting), starts(&on_path)), (1, 1));
}

#[test]
fn the_command_of_the_model_editor_is_looked_for_and_never_started() {
    let root = tempfile::tempdir().unwrap();
    let (dir, made) = simulator(json!({}));
    let python = format!("python{}", std::env::consts::EXE_SUFFIX);
    std::fs::rename(made, dir.path().join(&python)).unwrap();
    let mut h = settled(root.path(), vec![("PATH", dir.path().into())]);
    open_dialog(&mut h);
    // (Windows names the file with the ending as its list of endings writes it, which is the
    // same file there. An open item of the rulings)
    let python = if cfg!(windows) { "python.EXE" } else { &python };
    let found = format!("Starts {}", text(&dir.path().join(python)));
    assert_says(&h, &found);
    type_into(&mut h, "Command", "python\n-c\nprint()");
    settle(&mut h);
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_says(&h, &found);
    type_into(&mut h, "Folder of runs", "");
    settle(&mut h);
    click(&mut h, "Close");
    settle(&mut h);
    assert_eq!(starts(&dir), 0);
}

#[test]
fn a_program_whose_answer_is_not_wanted_any_more_is_stopped() {
    let root = tempfile::tempdir().unwrap();
    let (hangs, hanging) = simulator(json!({"version_ms": 90_000}));
    let (answers, answering) = simulator(json!({"version": "9.9.9"}));
    let started = hangs.path().join("pids.txt");
    let mut h = settled(root.path(), vec![]);
    open_dialog(&mut h);
    // another text is typed
    type_into(&mut h, "Simulator", &text(&hanging));
    h.key_press(Key::Enter);
    until(&mut h, "its start", |_| started.exists());
    let since = Instant::now();
    type_into(&mut h, "Simulator", &text(&answering));
    h.key_press(Key::Enter);
    until_said(&mut h, "voxstrata 9.9.9");
    assert_eq!((starts(&hangs), starts(&answers)), (1, 1));
    assert!(since.elapsed() < VERSION_WITHIN, "it was waited for");
    // the dialog is closed
    std::fs::remove_file(&started).unwrap();
    type_into(&mut h, "Simulator", &text(&hanging));
    h.key_press(Key::Enter);
    until(&mut h, "its start", |_| started.exists());
    let since = Instant::now();
    click(&mut h, "Close");
    settle(&mut h);
    assert_eq!(starts(&hangs), 1);
    assert!(since.elapsed() < VERSION_WITHIN, "it was waited for");
}

// --- the dialog ---------------------------------------------------------------------------------

#[test]
fn the_dialog_is_opened_from_every_window_and_left_by_escape() {
    let root = tempfile::tempdir().unwrap();
    let (_study, path) = a_channel();
    let mut h = settled(root.path(), vec![]);
    let shown = |h: &Window| {
        h.query_by_role_and_label(Role::TextInput, "Simulator")
            .is_some()
    };
    assert!(!shown(&h));
    open_dialog(&mut h);
    assert!(shown(&h));
    // the keyboard starts at its first field
    let first = h.get_by_role_and_label(Role::TextInput, "Simulator");
    assert!(first.accesskit_node().is_focused());
    h.key_press(Key::Escape);
    settle(&mut h);
    if shown(&h) {
        // (the first leaves the field)
        h.key_press(Key::Escape);
        settle(&mut h);
    }
    assert!(!shown(&h));
    // while a study is edited, and beside a store
    h.state_mut().open_study(path);
    settle(&mut h);
    open_dialog(&mut h);
    assert!(shown(&h));
    let mut h = harness(SIZE, |cc| {
        StudioApp::new(cc, voxstrata_studio::Dataset::synthetic(16, 1, 1))
            .expect("the window opens")
            .with_environment(Arc::new(|_| None))
    });
    settle(&mut h);
    open_dialog(&mut h);
    assert!(shown(&h));
}

/// What the picture shows: paths that are the same on every machine.
fn drawn_check() -> Check {
    let said = |grade, text: &str| Finding {
        grade,
        text: text.into(),
    };
    Arc::new(move |item, of| match (item, of.text) {
        (Item::Simulator, _) if !of.meant => vec![said(
            Grade::Note,
            "A program. Press Enter to ask for its version.",
        )],
        (Item::Simulator, "/home/ada/voxstrata/bin/voxstrata") => vec![
            said(Grade::Good, "voxstrata 0.2.9"),
            said(
                Grade::Warning,
                "This is version 0.2.9, and Studio is built for 0.3.0-rc.1. It may refuse a study \
                 made here, or write a result Studio does not read.",
            ),
        ],
        (Item::Simulator, _) => vec![said(
            Grade::Good,
            "voxstrata 0.3.0-rc.1, found on PATH: /usr/local/bin/voxstrata",
        )],
        (Item::Runs, "/data/run") => vec![said(Grade::Error, "There is no folder /data/run.")],
        (Item::Command, _) => vec![said(Grade::Good, "Starts /usr/bin/python")],
        _ => Vec::new(),
    })
}

/// The window of a small store, with the study at `path` beside it where one is given.
fn beside_a_store(folder: &Path, study: Option<PathBuf>) -> Window {
    let folder = folder.to_owned();
    let mut h = harness(SIZE, |cc| {
        StudioApp::new(cc, voxstrata_studio::Dataset::synthetic(16, 1, 1))
            .expect("the window opens")
            .with_settings(folder)
            .with_environment(Arc::new(|_| None))
    });
    settle(&mut h);
    if let Some(path) = study {
        h.state_mut().open_study(path);
        settle(&mut h);
        h.get_by_role_and_label(Role::Tab, "View").click();
        settle(&mut h);
    }
    h
}

#[test]
fn the_gear_leads_to_the_dialog() {
    let (_study, path) = a_channel();
    for study in [None, Some(path)] {
        let root = tempfile::tempdir().unwrap();
        let mut h = beside_a_store(root.path(), study);
        for size in [SIZE, [960.0, 600.0]] {
            h.set_size(size.into());
            settle(&mut h);
            click(&mut h, "Settings");
            settle(&mut h);
            // the theme is still chosen there
            assert!(h.query_by_label("Theme").is_some());
            click(&mut h, "Open settings");
            settle(&mut h);
            let first = h.get_by_role_and_label(Role::TextInput, "Simulator");
            assert!(first.accesskit_node().is_focused());
            // the menu is gone
            assert!(h.query_by_label("Theme").is_none());
            for _ in 0..2 {
                h.key_press(Key::Escape);
                settle(&mut h);
            }
            let simulator = h.query_by_role_and_label(Role::TextInput, "Simulator");
            assert!(simulator.is_none());
        }
    }
}

#[test]
fn settings_gear_menu() {
    let mut results = SnapshotResults::new();
    let root = tempfile::tempdir().unwrap();
    let mut h = beside_a_store(root.path(), None);
    for theme in ["dark", "light"] {
        palette(&mut h, &format!("Theme Graphite {theme}"));
        settle(&mut h);
        click(&mut h, "Settings");
        settle(&mut h);
        snapshot(&mut h, &mut results, &format!("settings_gear_{theme}"));
        h.key_press(Key::Escape);
        settle(&mut h);
    }
    compare(results);
}

#[test]
fn settings_dialog() {
    let mut results = SnapshotResults::new();
    let filled = Settings {
        simulator: Some("/home/ada/voxstrata/bin/voxstrata".into()),
        runs: Some("/data/run".into()),
        compose: ComposeSettings {
            root: Some("/home/ada/voxstrata-models/src/voxstrata_models/compose/library".into()),
            ..ComposeSettings::default()
        },
        recent: Vec::new(),
    };
    for (name, settings) in [
        ("settings_dialog", filled),
        ("settings_defaults", Settings::default()),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut h = window(root.path(), vec![], |app| {
            let mut app = app.with_setting_check(drawn_check());
            app.set_settings(settings);
            app
        });
        settle(&mut h);
        open_dialog(&mut h);
        snapshot(&mut h, &mut results, &format!("{name}_dark"));
        h.key_press(Key::Escape);
        settle(&mut h);
        h.key_press(Key::Escape);
        settle(&mut h);
        palette(&mut h, "Theme Graphite Light");
        settle(&mut h);
        // (the theme's style blinks the cursor again, which the harness had stopped)
        h.ctx
            .all_styles_mut(|s| s.visuals.text_cursor.blink = false);
        open_dialog(&mut h);
        snapshot(&mut h, &mut results, &format!("{name}_light"));
        if name == "settings_defaults" {
            // while a program is typed, it is not asked for its version
            type_into(&mut h, "Simulator", "/usr/bin/voxstrata");
            snapshot(&mut h, &mut results, "settings_typed_light");
        }
        if name == "settings_dialog" {
            // in the smallest window it scrolls
            h.set_size(egui::vec2(960.0, 600.0));
            snapshot(&mut h, &mut results, "settings_dialog_small");
        }
    }
    compare(results);
}

#[test]
fn the_keys_of_a_study_do_not_reach_it_through_the_dialog() {
    let root = tempfile::tempdir().unwrap();
    let (_study, path) = a_channel();
    let mut h = settled(root.path(), vec![]);
    h.state_mut().open_study(path);
    settle(&mut h);
    let edit = build::set("/time/end", json!(33));
    h.state_mut().edit_study(edit);
    settle(&mut h);
    open_dialog(&mut h);
    type_into(&mut h, "Simulator", "/a");
    for _ in 0..3 {
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Z);
        h.step();
    }
    settle(&mut h);
    assert_eq!(build::value(&h, "/time/end"), json!(33));
    assert_eq!(field(&h, "Simulator"), "", "the field's own undo works");
}

//! The service of the model editor in the window: started from what the settings name, how it is
//! said in the status bar and in its dialog, and stopped as the window closes. The service is a
//! fake; each test checks that nothing is left of what it started.
#![cfg(not(target_arch = "wasm32"))]

#[path = "common/bench.rs"]
mod bench;
#[path = "common/build.rs"]
mod build;
mod common;
#[path = "../../voxstrata-compute/tests/supervised/mod.rs"]
mod supervised;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bench::Bench;
use build::*;
use egui::accesskit::Role;
use egui::{Key, Modifiers, ViewportCommand, ViewportId};
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};
use voxstrata_compute::compose::service::ServiceState;
use voxstrata_devhost::compose::FakeCompose;
use voxstrata_devhost::fakes;

/// A bench whose settings name a fake service that follows a script.
struct Editor {
    bench: Bench,
    program: PathBuf,
}

impl Editor {
    fn new(script: Value) -> Editor {
        let bench = Bench::new(json!({}));
        let dir = bench.dir.path().join("service");
        std::fs::create_dir(&dir).unwrap();
        let editor = Editor {
            program: dir.join("none"),
            bench,
        };
        let program = editor.script(script);
        let editor = Editor { program, ..editor };
        editor.set(|compose| {
            compose["command"] = json!([editor.program.display().to_string(), "serve"]);
        });
        editor
    }

    /// Gives the service another script, for its next start.
    fn script(&self, mut script: Value) -> PathBuf {
        script["pids"] = "pids.txt".into();
        script["record"] = "args.txt".into();
        fakes::compose_binary(&script, self.program.parent().unwrap())
    }

    /// Changes the settings of the model editor before a window reads them.
    fn set(&self, change: impl FnOnce(&mut Value)) {
        self.bench.set(|settings| change(&mut settings["compose"]));
    }

    fn window(&self, path: Option<&Path>) -> Window {
        self.bench.window(path, self.bench.app())
    }

    fn lines(&self, file: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.program.with_file_name(file)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    /// Checks that the service was started `times`, and that nothing is left of it.
    fn nothing_is_left(&self, times: usize) {
        let pids = self.lines("pids.txt");
        assert_eq!(pids.len(), times, "{pids:?}");
        #[cfg(unix)]
        for pid in pids {
            supervised::nothing_is_left_of(pid.parse().unwrap());
        }
    }
}

/// Opens the dialog by its command, which starts a service where none runs.
fn open(h: &mut Window) {
    palette(h, "Model editor");
}

/// Waits until the status bar says that the service is `word`, and what is shown stands still.
fn is(h: &mut Window, word: &str) {
    let said = format!("Model editor: {word}");
    until(h, &said, |h| button(h, &said));
    settle(h);
}

/// Draws the window once, asked to close where it is; what it asks of its system.
fn step(h: &mut Window, closes: bool) -> Vec<ViewportCommand> {
    let root = ViewportId::ROOT;
    let events = |h: &mut Window, new: Vec<egui::ViewportEvent>| {
        h.input_mut().viewports.get_mut(&root).unwrap().events = new;
    };
    if closes {
        events(h, vec![egui::ViewportEvent::Close]);
    }
    h.step();
    events(h, Vec::new());
    h.output().viewport_output[&root].commands.clone()
}

/// The line of a service that listens at a port of the test's: nobody is there.
const SAYS: &str = "Serving /data/compositions on http://127.0.0.1:8123";

#[test]
fn the_service_is_started_from_the_settings_when_it_is_asked_for() {
    let editor = Editor::new(json!({}));
    let root = editor.bench.dir.path().join("compositions");
    std::fs::create_dir(&root).unwrap();
    editor.set(|compose| compose["root"] = root.display().to_string().into());
    let mut h = editor.window(None);
    wait(&mut h);
    // neither the window nor the settings start it
    palette(&mut h, "settings");
    settle(&mut h);
    click(&mut h, "Close");
    wait(&mut h);
    assert_eq!(h.state().model_editor(), None);
    assert!(!says(&h, "Model editor: "));
    editor.nothing_is_left(0);
    open(&mut h);
    is(&mut h, "running");
    let Some(ServiceState::Listening(address)) = h.state().model_editor() else {
        panic!("it does not listen");
    };
    assert_says(&h, &format!("The service runs at {address}"));
    let args: Vec<String> = serde_json::from_str(&editor.lines("args.txt")[0]).unwrap();
    let text = |path: &Path| path.display().to_string();
    let studio = text(&std::env::current_exe().unwrap());
    let simulator = text(&editor.bench.simulator);
    let expected = [
        ["serve", "--host", "127.0.0.1", "--port", "0", "--root"].as_slice(),
        &[&text(&root), "--studio", &studio, "--simulator", &simulator],
    ];
    assert_eq!(args, expected.concat());
    // asked for again it is shown, and no other is started
    click(&mut h, "Close");
    settle(&mut h);
    assert!(!says(&h, "The service runs"));
    open(&mut h);
    settle(&mut h);
    assert_says(&h, "The service runs");
    assert_eq!(editor.lines("pids.txt").len(), 1);
    // stopped, it is not spoken of any more
    settle(&mut h);
    click(&mut h, "Stop");
    until_said(&mut h, "The service does not run.");
    assert!(!says(&h, "Model editor: "));
    editor.nothing_is_left(1);
    settle(&mut h);
    click(&mut h, "Start");
    is(&mut h, "running");
    // one that runs is started again after its end
    click(&mut h, "Start again");
    until(&mut h, "the third", |_| editor.lines("pids.txt").len() == 3);
    is(&mut h, "running");
    drop(h);
    editor.nothing_is_left(3);
}

#[test]
fn a_service_that_ends_says_its_last_lines_and_starts_again() {
    let failing = json!({"stderr": "ModuleNotFoundError: No module named 'yaml'", "exit": 1});
    let editor = Editor::new(failing);
    let mut h = editor.window(None);
    open(&mut h);
    is(&mut h, "ended");
    assert_says(&h, "The model editor's service ended with code 1.");
    assert_says(&h, "Its last lines");
    assert_says(&h, "No module named 'yaml'");
    // it is not started again by itself
    wait(&mut h);
    editor.nothing_is_left(1);
    editor.script(json!({}));
    click(&mut h, "Start again");
    is(&mut h, "running");
    assert!(!says(&h, "No module named 'yaml'"), "a line of the last");
    drop(h);
    editor.nothing_is_left(2);
}

#[test]
fn an_end_is_told_where_the_dialog_is_closed() {
    let editor = Editor::new(json!({"exit": 4}));
    let mut h = editor.window(None);
    open(&mut h);
    h.key_press(Key::Escape);
    until_said(&mut h, "The model editor's service ended with code 4.");
    assert!(!button(&h, "Start again"));
    is(&mut h, "ended");
    // the status bar leads there, and starts nothing
    click(&mut h, "Model editor: ended");
    settle(&mut h);
    assert!(button(&h, "Start again"));
    editor.nothing_is_left(1);
}

#[test]
fn what_the_settings_name_wrongly_leads_to_them() {
    let editor = Editor::new(json!({}));
    let cases = [
        (
            "command",
            json!(["/nowhere/python", "-m"]),
            "There is no file /nowhere/python. Change \"Command\" in the Settings.",
        ),
        (
            "root",
            json!("/nowhere"),
            "There is no folder /nowhere. Change \"Compositions\" in the Settings.",
        ),
        (
            "address",
            json!("127.0.0.1"),
            "Change \"Service address\" in the Settings.",
        ),
    ];
    for (key, value, why) in cases {
        let kept = editor.bench.kept();
        editor.set(|compose| compose[key] = value);
        let mut h = editor.window(None);
        open(&mut h);
        is(&mut h, "ended");
        assert_says(&h, why);
        click(&mut h, "Settings");
        settle(&mut h);
        assert_says(&h, "Runs on this machine");
        assert!(!button(&h, "Start again"));
        drop(h);
        editor.bench.set(|settings| *settings = kept);
    }
    editor.nothing_is_left(0);
}

#[test]
fn a_command_that_is_typed_is_started_only_when_it_is_asked_for() {
    let editor = Editor::new(json!({}));
    let program = editor.program.display().to_string();
    editor.set(|compose| compose["command"] = json!(["/nowhere/python"]));
    let mut h = editor.window(None);
    open(&mut h);
    is(&mut h, "ended");
    click(&mut h, "Settings");
    settle(&mut h);
    h.get_by_role_and_label(Role::MultilineTextInput, "Command")
        .focus();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    for key in format!("{program}\nserve").chars() {
        match key {
            '\n' => h.key_press(Key::Enter),
            key => h.event(egui::Event::Text(key.into())),
        }
        h.step();
    }
    wait(&mut h);
    h.key_press(Key::Escape);
    h.step();
    h.key_press(Key::Escape);
    settle(&mut h);
    wait(&mut h);
    editor.nothing_is_left(0);
    click(&mut h, "Model editor: ended");
    settle(&mut h);
    click(&mut h, "Start again");
    is(&mut h, "running");
    drop(h);
    editor.nothing_is_left(1);
}

#[test]
fn without_a_simulator_the_dialog_says_what_is_missing() {
    let editor = Editor::new(json!({}));
    let gone = json!("/nowhere/voxstrata");
    editor.bench.set(|settings| settings["simulator"] = gone);
    let mut h = editor.window(None);
    open(&mut h);
    is(&mut h, "running");
    assert_says(&h, "The model editor cannot run a study.");
    assert_says(&h, "Name the simulator in the Settings.");
    let args = editor.lines("args.txt").pop().unwrap();
    assert!(!args.contains("--simulator"), "{args}");
    drop(h);
    editor.nothing_is_left(1);
}

#[test]
fn a_service_that_is_named_is_used_and_left_running() {
    let editor = Editor::new(json!({}));
    let named = FakeCompose::start(&json!({"results": {"composition.list": []}}));
    editor.set(|compose| compose["address"] = named.address.clone().into());
    let mut h = editor.window(None);
    open(&mut h);
    is(&mut h, "running");
    assert_says(&h, "Studio leaves it running");
    assert!(!button(&h, "Stop"));
    let heard = named.asked.recv_timeout(supervised::BOUND).unwrap();
    assert_eq!(heard.method(), "composition.list");
    // nothing is waited for as the window closes
    assert!(!step(&mut h, true).contains(&ViewportCommand::CancelClose));
    drop(h);
    let port = named.address.trim_start_matches("http://");
    assert!(std::net::TcpStream::connect(port).is_ok(), "it was stopped");
    editor.nothing_is_left(0);
}

#[cfg(unix)]
#[test]
fn closing_stops_the_service_while_the_window_draws() {
    let editor = Editor::new(json!({}));
    // it takes a second and a half over its end
    let script = format!(
        "echo $$ >> '{}'; trap 'sleep 1.5; exit' TERM; echo '{SAYS}'; while :; do sleep 0.05; done",
        editor.program.with_file_name("pids.txt").display()
    );
    editor.set(|compose| compose["command"] = json!(["/bin/sh", "-c", script]));
    let mut h = editor.window(Some(&editor.bench.study));
    open(&mut h);
    is(&mut h, "running");
    let asked = Instant::now();
    assert_eq!(step(&mut h, true), [ViewportCommand::CancelClose]);
    let (mut frames, mut slowest, mut told) = (0, Duration::ZERO, false);
    loop {
        let began = Instant::now();
        // it is asked again and again, which does not skip the wait
        let done = step(&mut h, frames % 10 == 5);
        slowest = slowest.max(began.elapsed());
        if done.contains(&ViewportCommand::Close) {
            break;
        }
        told |= says(&h, "Stopping the model editor");
        // it asks nothing
        assert!(!button(&h, "Cancel"));
        frames += 1;
        assert!(asked.elapsed() < Duration::from_secs(20), "it stays open");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(asked.elapsed() >= Duration::from_millis(1500));
    assert!(told && frames > 20, "{frames} frames");
    assert!(slowest < Duration::from_secs(1), "a frame took {slowest:?}");
    assert_eq!(h.state().model_editor(), Some(ServiceState::Stopped));
    editor.nothing_is_left(1);
}

#[test]
fn a_close_that_is_taken_back_leaves_the_service() {
    let editor = Editor::new(json!({}));
    let mut h = editor.window(Some(&editor.bench.study));
    open(&mut h);
    is(&mut h, "running");
    click(&mut h, "Close");
    settle(&mut h);
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    assert_eq!(step(&mut h, true), [ViewportCommand::CancelClose]);
    settle(&mut h);
    assert_says(&h, "Save the changes to channel?");
    click(&mut h, "Cancel");
    wait(&mut h);
    is(&mut h, "running");
    assert_eq!(step(&mut h, true), [ViewportCommand::CancelClose]);
    settle(&mut h);
    click(&mut h, "Discard");
    let started = Instant::now();
    while !step(&mut h, false).contains(&ViewportCommand::Close) {
        assert!(started.elapsed() < Duration::from_secs(20), "it stays open");
        std::thread::sleep(Duration::from_millis(5));
    }
    editor.nothing_is_left(1);
}

#[test]
fn the_keys_of_a_study_do_not_reach_it_through_the_dialog() {
    let editor = Editor::new(json!({}));
    let mut h = editor.window(Some(&editor.bench.study));
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    open(&mut h);
    is(&mut h, "running");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert_eq!(value(&h, "/time/dt"), json!(0.5));
    click(&mut h, "Close");
    settle(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert_ne!(value(&h, "/time/dt"), json!(0.5));
    drop(h);
    editor.nothing_is_left(1);
}

// --- pictures -----------------------------------------------------------------------------------

#[test]
fn model_editor_states() {
    let mut results = SnapshotResults::new();
    let editor = Editor::new(json!({}));
    let store = editor.bench.dir.path().join("store.zarr");
    editor.bench.write_store(&store, 4);
    let ends = "Traceback (most recent call last):\n  File \"/opt/models/compose/__main__.py\", \
                   line 12, in <module>\n    import yaml\nModuleNotFoundError: No module named 'yaml'";
    let mut starts = 0;
    for theme in ["dark", "light"] {
        let mut picture = |h: &mut Window, name: &str| {
            snapshot(h, &mut results, &format!("model_editor_{name}_{theme}"));
        };
        let window = |path: Option<&Path>| {
            let mut h = editor.window(path);
            if theme == "light" {
                h.state_mut().set_light();
            }
            settle(&mut h);
            h
        };
        let mut h = window(None);
        editor.script(json!({"silent": true}));
        open(&mut h);
        is(&mut h, "starting");
        assert_says(&h, "Starting the service");
        picture(&mut h, "starting");
        click(&mut h, "Stop");
        until_said(&mut h, "The service does not run.");
        editor.script(json!({"stderr": ends, "exit": 1}));
        click(&mut h, "Start");
        is(&mut h, "ended");
        assert_says(&h, "No module named 'yaml'");
        picture(&mut h, "ended");
        drop(h);
        let mut h = window(Some(&store));
        editor.script(json!({"lines": [SAYS], "silent": true}));
        open(&mut h);
        is(&mut h, "running");
        assert_says(&h, "The service runs at http://127.0.0.1:8123/");
        picture(&mut h, "running");
        click(&mut h, "Close");
        settle(&mut h);
        assert!(button(&h, "Model editor: running"));
        picture(&mut h, "beside_a_store");
        // the smallest window
        h.set_size(egui::vec2(960.0, 600.0));
        settle(&mut h);
        assert!(button(&h, "Model editor: running"));
        picture(&mut h, "small");
        drop(h);
        // no simulator, and more lines than are in sight
        let kept = editor.bench.kept();
        let gone = json!("/nowhere/voxstrata");
        editor.bench.set(|settings| settings["simulator"] = gone);
        let asked = (1..=20).map(|i| format!("request {i} answered with 200"));
        let lines: Vec<_> = [SAYS.to_owned()].into_iter().chain(asked).collect();
        editor.script(json!({"lines": lines, "silent": true}));
        let mut h = window(None);
        open(&mut h);
        is(&mut h, "running");
        until_said(&mut h, "request 20 answered");
        settle(&mut h);
        assert_says(
            &h,
            "cannot run a study. There is no file /nowhere/voxstrata.",
        );
        picture(&mut h, "no_simulator");
        drop(h);
        editor.bench.set(|settings| *settings = kept);
        starts += 4;
    }
    editor.nothing_is_left(starts);
    compare(results);
}

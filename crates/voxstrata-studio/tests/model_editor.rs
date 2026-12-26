//! The service of the model editor in the window: started from what the settings name, how it is
//! said in the status bar and in its dialog, and stopped as the window closes. The service is a
//! fake; each test checks that nothing is left of what it started. What the editor gives to the
//! window, and the way back to it, are in `model_editor/studio.rs`.
#![cfg(not(target_arch = "wasm32"))]

#[path = "common/archive.rs"]
mod archive;
#[path = "common/bench.rs"]
mod bench;
#[path = "common/build.rs"]
mod build;
mod common;
#[path = "model_editor/studio.rs"]
mod studio;
#[path = "../../voxstrata-compute/tests/supervised/mod.rs"]
mod supervised;

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bench::Bench;
use build::*;
use egui::accesskit::Role;
use egui::{Key, Modifiers, OutputCommand, ViewportCommand, ViewportId};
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
        Editor::of(Bench::new(json!({})), script)
    }

    fn of(bench: Bench, script: Value) -> Editor {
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

/// The addresses that `h` asked its system to open in the last frame.
fn opened(h: &Window) -> Vec<String> {
    let commands = &h.output().platform_output.commands;
    let of = commands.iter().filter_map(|command| match command {
        OutputCommand::OpenUrl(open) => {
            // (a browser with the editor in it goes on showing that)
            assert!(open.new_tab);
            Some(open.url.clone())
        }
        _ => None,
    });
    of.collect()
}

/// Steps until the window opens an address, which it does once; that address.
fn opens(h: &mut Window) -> String {
    let started = Instant::now();
    loop {
        // (the last frame may have asked it, and that is gone with the next)
        let mut all = opened(h);
        if let Some(address) = all.pop() {
            assert!(all.is_empty(), "it opens more than one");
            opens_nothing(h);
            return address;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "nothing is opened: {:#?}",
            words(h)
        );
        std::thread::sleep(Duration::from_millis(5));
        common::step(h);
    }
}

/// Presses the button `name`; the next frames do what it asks.
fn press(h: &mut Window, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
}

/// Steps for a while, in which no address is opened.
fn opens_nothing(h: &mut Window) {
    for _ in 0..20 {
        common::step(h);
        assert_eq!(opened(h), Vec::<String>::new());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The answer to `GET url`, with the cookie `cookie` where one is given.
fn get(url: &str, cookie: Option<&str>) -> std::io::Result<String> {
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let mut stream = TcpStream::connect(host)?;
    stream.set_read_timeout(Some(supervised::BOUND))?;
    let cookie = cookie.map(|cookie| format!("Cookie: {cookie}\r\n"));
    let cookie = cookie.unwrap_or_default();
    let path = if path.is_empty() { "/" } else { path };
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\n{cookie}\r\n"
    )?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

/// Opens `address` as a browser does; the origin of the host, and its cookie.
fn browse(address: &str) -> (String, String) {
    let answer = get(address, None).unwrap();
    assert!(answer.starts_with("HTTP/1.1 303"), "{answer}");
    let head = answer.lines().find_map(|line| {
        let (name, value) = line.split_once(": ")?;
        name.eq_ignore_ascii_case("set-cookie").then_some(value)
    });
    let cookie = head.unwrap().split(';').next().unwrap().to_owned();
    let (origin, _) = address.split_once("/open/").unwrap();
    (origin.to_owned(), cookie)
}

/// A script of a service that has a page.
fn with_page() -> Value {
    json!({
        "files": {"/": {"type": "text/html", "text": "the editor"}},
        "results": {"composition.list": []},
    })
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
    assert_tab_goes_from_the_left(&mut h, &["Stop", "Start again"]);
    click(&mut h, "Stop");
    until_said(&mut h, "The service does not run.");
    // (the bar is drawn before the dialog: a service that ends between the two is still in it)
    h.step();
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
    // (it ends once the dialog is closed: one that ends before that is said in the dialog)
    let editor = Editor::new(json!({"exit": 4, "exit_until": "go"}));
    let mut h = editor.window(None);
    open(&mut h);
    until(&mut h, "the dialog", |h| button(h, "Close"));
    h.key_press(Key::Escape);
    until(&mut h, "no dialog", |h| !button(h, "Close"));
    std::fs::write(editor.bench.dir.path().join("service/go"), "").unwrap();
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
    let (python, folder) = (nowhere("python"), nowhere(""));
    let cases = [
        (
            "command",
            json!([python, "-m"]),
            format!("There is no file {python}. Change \"Command\" in the Settings."),
        ),
        (
            "root",
            json!(folder),
            format!("There is no folder {folder}. Change \"Compositions\" in the Settings."),
        ),
        (
            "address",
            json!("127.0.0.1"),
            "Change \"Service address\" in the Settings.".to_owned(),
        ),
    ];
    for (key, value, why) in cases {
        let why = &why;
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
    // (a frame of the hosted macOS runner takes about 70 ms: 20 of them in the second and a half)
    let least = if cfg!(target_os = "macos") { 10 } else { 20 };
    assert!(told && frames > least, "{frames} frames");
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

#[test]
fn model_editor_opens_the_hosts_address() {
    let editor = Editor::new(with_page());
    let mut h = editor.window(None);
    wait(&mut h);
    // from the title bar; the service is started first, and nothing waits for it
    click(&mut h, "Model editor");
    let first = opens(&mut h);
    is(&mut h, "running");
    let Some(ServiceState::Listening(service)) = h.state().model_editor() else {
        panic!("it does not listen");
    };
    assert!(first.starts_with("http://127.0.0.1:"), "{first}");
    assert!(!first.starts_with(service.as_str()), "it is the service's");
    let (origin, cookie) = browse(&first);
    let page = get(&origin, Some(&cookie)).unwrap();
    assert!(page.ends_with("the editor"), "{page}");
    // it opens once, and the window shows neither its address nor what opens it
    assert!(get(&first, None).unwrap().starts_with("HTTP/1.1 403"));
    let ticket = first.rsplit('/').next().unwrap();
    let secret = cookie.split('=').nth(1).unwrap();
    for hidden in [ticket, secret, "/open/"] {
        assert!(!says(&h, hidden));
    }
    // the page can be opened again from the dialog, and by its command where that is closed
    press(&mut h, "Open in the browser");
    let second = opens(&mut h);
    click(&mut h, "Close");
    settle(&mut h);
    palette(&mut h, "Model editor");
    let third = opens(&mut h);
    let all = [&first, &second, &third];
    assert!(all.iter().all(|a| a.starts_with(&origin)), "another host");
    assert!(first != second && second != third && first != third);
    // the status bar shows the service and opens nothing
    settle(&mut h);
    click(&mut h, "Close");
    settle(&mut h);
    click(&mut h, "Model editor: running");
    opens_nothing(&mut h);
    assert_says(&h, "The service runs at");
    drop(h);
    editor.nothing_is_left(1);
    // the host went with the window
    let started = Instant::now();
    while get(&origin, Some(&cookie)).is_ok() {
        assert!(started.elapsed() < supervised::BOUND, "it still answers");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_address_is_copied_and_not_shown() {
    let editor = Editor::new(with_page());
    let mut h = editor.window(None);
    open(&mut h);
    let opened = opens(&mut h);
    is(&mut h, "running");
    let copy = |h: &mut Window| -> String {
        press(h, "Copy the address");
        // (the press comes with the first frame, what it does with the next)
        for _ in 0..5 {
            common::step(h);
            let commands = &h.output().platform_output.commands;
            if let Some(text) = commands.iter().find_map(|command| match command {
                OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            }) {
                return text;
            }
        }
        panic!("nothing is copied");
    };
    let (first, second) = (copy(&mut h), copy(&mut h));
    assert!(first != second && first != opened, "a ticket is used twice");
    until_said(&mut h, "The address is copied");
    assert!(!says(&h, "/open/"));
    let (origin, cookie) = browse(&second);
    assert!(get(&origin, Some(&cookie)).unwrap().ends_with("the editor"));
    browse(&first);
    drop(h);
    editor.nothing_is_left(1);
}

#[test]
fn a_service_started_again_gets_a_new_host() {
    let editor = Editor::new(with_page());
    let mut h = editor.window(None);
    open(&mut h);
    let (old, cookie) = browse(&opens(&mut h));
    is(&mut h, "running");
    assert_says(&h, "Changed settings reach it only with \"Start again\".");
    // another page, to see that it is the new service's
    let mut script = with_page();
    script["files"]["/"]["text"] = "another".into();
    editor.script(script);
    click(&mut h, "Start again");
    until(&mut h, "the second", |_| {
        editor.lines("pids.txt").len() == 2
    });
    is(&mut h, "running");
    // what was asked for was opened: nothing opens by itself
    opens_nothing(&mut h);
    assert!(get(&old, Some(&cookie)).is_err(), "the old host answers");
    press(&mut h, "Open in the browser");
    let (new, cookie) = browse(&opens(&mut h));
    assert_ne!(new, old);
    assert!(get(&new, Some(&cookie)).unwrap().ends_with("another"));
    // while its service is stopped, the page says what is wrong
    click(&mut h, "Stop");
    until_said(&mut h, "The service does not run.");
    assert!(!button(&h, "Open in the browser"));
    let answer = get(&new, Some(&cookie)).unwrap();
    assert!(answer.ends_with("does not answer. Restart it in Studio."));
    drop(h);
    editor.nothing_is_left(2);
}

#[test]
fn an_address_is_opened_only_where_it_is_still_wanted() {
    let editor = Editor::new(json!({"silent": true}));
    let mut h = editor.window(None);
    open(&mut h);
    is(&mut h, "starting");
    assert_says(&h, "The editor opens in your browser once it runs.");
    // (it is counted below by what it writes as it starts, which a stop at once would not
    // wait for)
    until(&mut h, "its start", |_| editor.lines("pids.txt").len() == 1);
    // the window goes on meanwhile; given up, nothing opens, also not with the next service
    click(&mut h, "Stop");
    until_said(&mut h, "The service does not run.");
    editor.script(json!({"exit": 1}));
    click(&mut h, "Start");
    is(&mut h, "ended");
    editor.script(with_page());
    click(&mut h, "Start again");
    is(&mut h, "running");
    opens_nothing(&mut h);
    click(&mut h, "Close");
    settle(&mut h);
    // asked for and ended, it opens once the service is there after all
    editor.script(json!({"exit": 1}));
    click(&mut h, "Model editor: running");
    settle(&mut h);
    click(&mut h, "Stop");
    until_said(&mut h, "The service does not run.");
    click(&mut h, "Close");
    settle(&mut h);
    open(&mut h);
    is(&mut h, "ended");
    click(&mut h, "Close");
    settle(&mut h);
    editor.script(with_page());
    // its command starts it, as it does not run
    open(&mut h);
    browse(&opens(&mut h));
    drop(h);
    editor.nothing_is_left(5);
}

#[test]
fn a_named_service_that_is_gone_is_seen_and_asked_again() {
    // one that ends when the test wants it to: a process of its own
    let editor = Editor::new(with_page());
    let start = |port: u16| {
        let program = editor.program.display().to_string();
        let port = port.to_string();
        let mut service =
            supervised::launch(program, &["serve", "--host", "127.0.0.1", "--port", &port]);
        service.dir = editor.program.parent().map(Path::to_owned);
        let mut service = supervised::Watched::start(service);
        service.until("its line", |events| {
            let lines = supervised::lines(events);
            lines.iter().any(|line| line.starts_with("Serving "))
        });
        let lines = supervised::lines(&service.events);
        let line = lines.iter().find(|line| line.starts_with("Serving "));
        let address = line.unwrap().rsplit(' ').next().unwrap().to_owned();
        (service, address)
    };
    let stop = |mut service: supervised::Watched| {
        service.process.stop();
        service.end();
    };
    let (service, address) = start(0);
    let port: u16 = address.rsplit(':').next().unwrap().parse().unwrap();
    editor.set(|compose| compose["address"] = address.clone().into());
    let mut h = editor.window(None);
    open(&mut h);
    let (origin, cookie) = browse(&opens(&mut h));
    is(&mut h, "running");
    assert_says(&h, "Changed settings count only with \"Ask again\".");
    click(&mut h, "Close");
    settle(&mut h);
    let page = |cookie: &str| get(&origin, Some(cookie)).unwrap();
    assert!(page(&cookie).ends_with("the editor"));
    // its end is seen by the next call that comes through the host
    stop(service);
    wait(&mut h);
    is(&mut h, "running");
    assert!(page(&cookie).starts_with("HTTP/1.1 502"));
    until_said(&mut h, &format!("No service answers at {address}/."));
    is(&mut h, "ended");
    // back again, it is found as its dialog is opened
    let (service, _) = start(port);
    click(&mut h, "Model editor: ended");
    is(&mut h, "running");
    opens_nothing(&mut h);
    click(&mut h, "Close");
    settle(&mut h);
    // and so is an end that no call saw: no page is opened that says no more than that
    stop(service);
    open(&mut h);
    is(&mut h, "ended");
    assert_says(&h, "No service answers at");
    opens_nothing(&mut h);
    drop(h);
    editor.nothing_is_left(2);
}

#[test]
fn every_title_bar_has_the_model_editor() {
    let editor = Editor::new(with_page());
    let store = editor.bench.dir.path().join("store.zarr");
    editor.bench.write_store(&store, 4);
    for path in [None, Some(&store), Some(&editor.bench.study)] {
        let mut h = editor.window(path.map(PathBuf::as_path));
        settle(&mut h);
        for size in [[1440.0, 900.0], [960.0, 600.0]] {
            h.set_size(size.into());
            settle(&mut h);
            let button = h.get_by_role_and_label(Role::Button, "Model editor").rect();
            assert!(h.ctx.content_rect().contains_rect(button), "{path:?}");
            // it lies on no other button of the bar
            for other in h.get_all_by_role(Role::Button) {
                let rect = other.rect();
                let same = rect == button;
                assert!(same || !rect.shrink(0.5).intersects(button), "{other:?}");
            }
        }
        // (a phone has no room for it: its command is in the palette)
        h.set_size(egui::vec2(480.0, 800.0));
        settle(&mut h);
        assert_eq!(button(&h, "Model editor"), path.is_none());
    }
    editor.nothing_is_left(0);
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
        assert_says(&h, "The editor opens in your browser once it runs.");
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
        assert!(button(&h, "Open in the browser") && button(&h, "Copy the address"));
        picture(&mut h, "running");
        click(&mut h, "Close");
        settle(&mut h);
        assert!(button(&h, "Model editor: running") && button(&h, "Model editor"));
        picture(&mut h, "beside_a_store");
        // the smallest window
        h.set_size(egui::vec2(960.0, 600.0));
        settle(&mut h);
        assert!(button(&h, "Model editor: running") && button(&h, "Model editor"));
        picture(&mut h, "small");
        drop(h);
        // no simulator, and more lines than are in sight
        let kept = editor.bench.kept();
        let gone = nowhere("voxstrata");
        editor
            .bench
            .set(|settings| settings["simulator"] = json!(gone));
        let asked = (1..=20).map(|i| format!("request {i} answered with 200"));
        let lines: Vec<_> = [SAYS.to_owned()].into_iter().chain(asked).collect();
        editor.script(json!({"lines": lines, "silent": true}));
        let mut h = window(None);
        open(&mut h);
        is(&mut h, "running");
        until_said(&mut h, "request 20 answered");
        settle(&mut h);
        assert_says(&h, &format!("cannot run a study. There is no file {gone}."));
        picture(&mut h, "no_simulator");
        drop(h);
        editor.bench.set(|settings| *settings = kept);
        starts += 4;
    }
    editor.nothing_is_left(starts);
    compare(results);
}

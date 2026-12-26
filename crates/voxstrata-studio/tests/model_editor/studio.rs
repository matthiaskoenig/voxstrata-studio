//! What the model editor gives to the window: a result that opens, a study that is offered and
//! taken in, the end of a simulation; and the way back from a study to its composition. The editor's
//! page is played by calls to the host, as its script sends them.

use std::cell::RefCell;
use std::sync::mpsc::{Receiver, channel};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use bench::run_until;
use egui::Vec2;
use egui_kittest::kittest::NodeT;
use voxstrata_compute::run::RunEnd;
use voxstrata_io::testing::Result5Builder;
use voxstrata_studio::builder::Place;
use voxstrata_studio::builder::run::Phase;

use super::*;

/// The composition of the scripts, below the service's root.
const CHANNEL: &str = "channel.composition.json";

const SAVED: &str = "Study from the model editor: channel";

// --- helpers ------------------------------------------------------------------------------------

/// The editor's page in a browser, which came in by an address of the host.
#[derive(Clone)]
struct Page {
    origin: String,
    cookie: String,
}

impl Page {
    /// The page that `h` opens for its command, once its dialog is closed.
    fn open(h: &mut Window) -> Page {
        super::open(h);
        let (origin, cookie) = browse(&opens(h));
        is(h, "running");
        click(h, "Close");
        settle(h);
        Page { origin, cookie }
    }

    /// The answer to the call of `method`. The window is not drawn meanwhile: a call does not wait
    /// for it.
    fn call(&self, method: &str, params: Value) -> Value {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let body = body.to_string();
        let host = self.origin.strip_prefix("http://").unwrap();
        let mut stream = TcpStream::connect(host).unwrap();
        stream.set_read_timeout(Some(supervised::BOUND)).unwrap();
        write!(
            stream,
            "POST /rpc HTTP/1.1\r\nHost: {host}\r\nOrigin: {}\r\nCookie: {}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.origin,
            self.cookie,
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        serde_json::from_str(answer.split_once("\r\n\r\n").unwrap().1).unwrap()
    }

    /// The editor's dialog for a study shows the composition `id`, saved at `path` or not.
    fn study(&self, id: &str, path: Option<&str>) {
        let mut params = json!({"composition": {"id": id}, "geometry": "channel"});
        if let Some(path) = path {
            params["path"] = path.into();
        }
        let answer = self.call("composition.domains", params);
        assert!(answer["result"]["archive"].is_string(), "{answer}");
    }

    /// "Open in Studio" of the run `run-1`.
    fn open_result(&self, field: &str, time: f64, depth: u32) -> Value {
        let params = json!({"id": "run-1", "field": field, "time": time, "depth": depth});
        self.call("runs.open", params)
    }

    /// Starts a simulation that goes until the file of its script is there; its answer.
    fn simulate(&self) -> Receiver<Value> {
        let (send, answer) = channel();
        let page = self.clone();
        std::thread::spawn(move || {
            let params = json!({"composition": {"id": "channel"}, "geometry": "channel"});
            let _ = send.send(page.call("composition.simulate", params));
        });
        answer
    }
}

/// A result of the fields S and P in `dir`: 4 x 3 x 5 voxels of 10 um from (10, 20, 30) um, at
/// 0, 5 and 20 s.
fn result(dir: &Path) -> PathBuf {
    let store = dir.join("result.zarr");
    std::fs::create_dir_all(&store).unwrap();
    Result5Builder::new([4, 3, 5], 10.0, &[0.0, 5.0, 20.0])
        .field("S", "mM", |_, _, _, x| 1.0 + x as f32)
        .field("P", "mM", |t, z, _, _| (t + z) as f32)
        .write(&store);
    store
}

/// The archive that the editor makes of the study at `study`.
fn archive_of(study: &Path) -> Vec<u8> {
    let of = |name: &str| std::fs::read(study.with_file_name(name)).unwrap();
    archive::zip(&[
        archive::entry("cell.xml", &of("cell.xml")),
        archive::entry("scene.json", &of("scene.json")),
        archive::entry("study.json", &of("study.json")),
        archive::entry("domains.json", b"{}"),
        archive::entry("tissue.composition.json", b"{}"),
    ])
}

impl Editor {
    /// One whose editor has the channel as its composition, the study of it, and the result of a
    /// run. A simulation waits for the file `go`.
    fn whole() -> Editor {
        Editor::whole_of(Bench::new(json!({})))
    }

    fn whole_of(bench: Bench) -> Editor {
        let editor = Editor::of(bench, json!({}));
        let root = editor.root();
        std::fs::create_dir(&root).unwrap();
        editor.set(|compose| compose["root"] = root.display().to_string().into());
        editor.script(editor.answers());
        editor
    }

    /// The folder of the compositions. (It is spoken of without a link in its path.)
    fn root(&self) -> PathBuf {
        let dir = dunce::canonicalize(self.bench.dir.path()).unwrap();
        dir.join("compositions")
    }

    fn answers(&self) -> Value {
        let store = result(self.bench.dir.path());
        let mut script = with_page();
        let archive = BASE64_STANDARD.encode(archive_of(&self.bench.study));
        let saved = json!({"id": "run-1", "store": store, "studio": false});
        script["results"] = json!({
            "composition.list": [{"path": CHANNEL, "id": "channel", "name": "Channel"}],
            "composition.domains": {"domains": {}, "runnable": true, "archive": archive},
            "runs.list": {"runs": [saved]},
            "composition.simulate": {"saved": saved},
        });
        script["held"] = json!({"composition.simulate": self.go()});
        script
    }

    fn go(&self) -> PathBuf {
        self.bench.dir.path().join("go")
    }

    fn folder(&self, name: &str) -> PathBuf {
        let folder = self.bench.dir.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        folder
    }

    /// The window of the study at `path`, which is given `folders` one after another.
    fn given(&self, path: Option<&Path>, folders: &[&Path]) -> Window {
        let (with, folders) = (self.bench.app(), picks(folders));
        self.bench
            .window(path, |app| with(app).with_folder_picker(Box::new(folders)))
    }

    /// The same, where a folder dialog may be cancelled: none.
    fn asked(&self, path: &Path, folders: &[Option<&Path>]) -> Window {
        let with = self.bench.app();
        let mut folders: Vec<_> = folders.iter().map(|f| f.map(Path::to_owned)).collect();
        folders.reverse();
        let folders = RefCell::new(folders);
        self.bench.window(Some(path), |app| {
            with(app).with_folder_picker(Box::new(move |_| {
                Box::pin(std::future::ready(folders.borrow_mut().pop().flatten()))
            }))
        })
    }

    /// Writes beside the study of the bench that it came from `composition` of `service`.
    fn came_from(&self, composition: Option<&str>, service: Value) {
        came_from(&self.bench.study, composition, service);
    }

    /// The same of its own service.
    fn came_from_here(&self, composition: Option<&str>) {
        self.came_from(composition, json!({"kind": "started", "root": self.root()}));
    }
}

/// Writes beside `study` that it came from `composition` of `service`.
fn came_from(study: &Path, composition: Option<&str>, service: Value) {
    let mut origin = json!({"version": "studio-origin/1", "service": service});
    if let Some(composition) = composition {
        origin["composition"] = composition.into();
    }
    let beside = study.with_file_name("voxstrata-studio.json");
    std::fs::write(beside, origin.to_string()).unwrap();
}

fn is_at(h: &Window, path: &Path) -> bool {
    let builder = h.state().builder();
    builder.is_some_and(|b| b.place == Place::Disk(path.to_owned()))
}

/// Makes the study open one that is not saved.
fn change(h: &mut Window) {
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(h);
    assert!(unsaved(h));
}

/// How many buttons are called `title`: the window may have one of a command's name.
fn buttons(h: &Window, title: &str) -> usize {
    h.query_all_by_role_and_label(Role::Button, title).count()
}

fn has_command(h: &mut Window, title: &str) -> bool {
    let before = buttons(h, title);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.step();
    h.event(egui::Event::Text(title.into()));
    h.step();
    // (its line, and not the words typed)
    let there = buttons(h, title) > before;
    h.key_press(Key::Escape);
    settle(h);
    there
}

/// Whether the palette has the command `title`. (Without waiting: a question may be on its way.)
fn lists(h: &mut Window, title: &str) -> bool {
    let before = buttons(h, title);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.step();
    h.event(egui::Event::Text(title.into()));
    h.step();
    let there = buttons(h, title) > before;
    h.key_press(Key::Escape);
    h.step();
    there
}

/// Steps until the window closes itself.
fn until_closed(h: &mut Window) {
    let started = Instant::now();
    while !step(h, false).contains(&ViewportCommand::Close) {
        assert!(started.elapsed() < Duration::from_secs(20), "it stays open");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Waits until the service has the call that the page sent: the window knows of it then.
fn until_simulating(h: &mut Window) {
    // (a close that is asked for before that is no close over a simulation)
    let started = Instant::now();
    while !h.state().model_editor_simulates() {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "none is started"
        );
        common::step(h);
        std::thread::sleep(Duration::from_millis(5));
    }
}

// --- results ------------------------------------------------------------------------------------

#[test]
fn open_in_studio_shows_the_field_time_and_slice() {
    let editor = Editor::whole();
    let mut h = editor.window(Some(&editor.bench.study));
    change(&mut h);
    let page = Page::open(&mut h);
    // the dialog of the service is open as it comes
    click(&mut h, "Model editor: running");
    settle(&mut h);
    assert_says(&h, "The service runs at");
    let answer = page.open_result("P", 5.0, 3);
    assert_eq!(answer["result"], json!({"launched": true}));
    let mut asked = Vec::new();
    let started = Instant::now();
    while h.state().store_name().is_none() {
        asked.extend(step(&mut h, false));
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "{:?}",
            words(&h)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    // the window asks for attention, and does not come before what the user types in
    let attention = |c: &&ViewportCommand| matches!(c, ViewportCommand::RequestUserAttention(_));
    assert_eq!(asked.iter().filter(attention).count(), 1, "{asked:?}");
    assert!(!asked.contains(&ViewportCommand::Focus));
    settle(&mut h);
    assert!(!says(&h, "The service runs at"), "the dialog is over it");
    let shown = h.state();
    assert_eq!((shown.field(), shown.time()), ("P", 1));
    assert_eq!(shown.slice_position(), Some(65.0));
    // in Build mode, beside the study, which stays as it is
    assert!(h.state().building() && unsaved(&h));
    assert_eq!(value(&h, "/time/dt"), json!(0.5));
    // the next one takes its place, at its own field, time and slice
    page.open_result("S", 20.0, 0);
    until(&mut h, "the next", |h| h.state().field() == "S");
    settle(&mut h);
    assert_eq!(h.state().time(), 2);
    assert_eq!(h.state().slice_position(), Some(35.0));
    drop(h);
    editor.nothing_is_left(1);
}

#[test]
fn the_newest_of_many_results_is_the_one_that_opens() {
    let editor = Editor::whole();
    let mut h = editor.window(None);
    let page = Page::open(&mut h);
    for (field, time, depth) in [("S", 0.0, 1), ("P", 0.0, 2), ("P", 20.0, 4)] {
        page.open_result(field, time, depth);
    }
    until(&mut h, "a store", |h| h.state().store_name().is_some());
    settle(&mut h);
    let shown = h.state();
    assert_eq!((shown.field(), shown.time()), ("P", 2));
    assert_eq!(shown.slice_position(), Some(75.0));
    drop(h);
    editor.nothing_is_left(1);
}

// --- the entry ----------------------------------------------------------------------------------

#[test]
fn the_next_study_replaces_the_entry_and_opens_nothing() {
    let editor = Editor::whole();
    let mut h = editor.window(None);
    let page = Page::open(&mut h);
    page.study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    settle(&mut h);
    assert!(button(&h, "Take into the builder") && button(&h, "Dismiss the study"));
    // neither a dialog nor a message, and nothing is opened
    assert_eq!(h.query_all_by_role(Role::Dialog).count(), 0);
    assert_eq!(h.state().messages_shown(), 0);
    assert!(h.state().builder().is_none() && h.state().store_name().is_none());
    page.study("basin", None);
    until_said(&mut h, "Study from the model editor: basin");
    settle(&mut h);
    assert!(!says(&h, SAVED));
    assert_eq!(h.query_all_by_label("Dismiss the study").count(), 1);
    click(&mut h, "Dismiss the study");
    settle(&mut h);
    assert!(!says(&h, "Study from the model editor"));
    assert!(!has_command(&mut h, "Take the study into the builder"));
    // the service goes on, and so does what the editor gives
    page.study("channel", None);
    until_said(&mut h, SAVED);
    // it stays without the service
    click(&mut h, "Model editor: running");
    settle(&mut h);
    click(&mut h, "Stop");
    until_said(&mut h, "The service does not run.");
    click(&mut h, "Close");
    settle(&mut h);
    assert_says(&h, SAVED);
    drop(h);
    editor.nothing_is_left(1);
}

#[test]
fn a_study_is_taken_from_the_entry_into_the_builder() {
    let editor = Editor::whole();
    let [first, second] = ["first", "second"].map(|name| editor.folder(name));
    let mut h = editor.given(None, &[&first, &second]);
    let page = Page::open(&mut h);
    page.study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    settle(&mut h);
    // with the keyboard alone
    let take = h.get_by_role_and_label(Role::Button, "Take into the builder");
    take.focus();
    h.step();
    h.key_press(Key::Enter);
    h.step();
    let study = first.join("study.json");
    until(&mut h, "the study", |h| is_at(h, &study));
    settle(&mut h);
    assert!(h.state().building() && !unsaved(&h));
    assert!(
        !says(&h, "Study from the model editor"),
        "it is still offered"
    );
    let origin = |folder: &Path| json_of(&folder.join("voxstrata-studio.json"));
    let service = json!({"kind": "started", "root": editor.root()});
    let expected = json!({
        "version": "studio-origin/1", "composition": CHANNEL, "service": service,
    });
    assert_eq!(origin(&first), expected);
    // one that was never saved says where it came from as well, by the command this time
    page.study("basin", None);
    until_said(&mut h, "Study from the model editor: basin");
    palette(&mut h, "Take the study into the builder");
    let study = second.join("study.json");
    until(&mut h, "the next study", |h| is_at(h, &study));
    let expected = json!({"version": "studio-origin/1", "service": service});
    assert_eq!(origin(&second), expected);
    drop(h);
    editor.nothing_is_left(1);
}

#[test]
fn an_archive_that_is_refused_stays_offered_and_writes_nothing() {
    let editor = Editor::whole();
    let folder = editor.folder("taken");
    let mut script = editor.answers();
    let hostile = archive::zip(&[archive::entry("../study.json", b"{}")]);
    script["results"]["composition.domains"]["archive"] = BASE64_STANDARD.encode(hostile).into();
    editor.script(script);
    let mut h = editor.given(None, &[&folder]);
    // (what an id holds is not followed: it is one line, however long)
    let id = format!("a\nb{}", "x".repeat(2000));
    Page::open(&mut h).study(&id, None);
    until_said(&mut h, "Study from the model editor: a bxx");
    settle(&mut h);
    let screen = h.ctx.content_rect();
    let take = h.get_by_role_and_label(Role::Button, "Take into the builder");
    assert!(screen.contains_rect(take.rect()));
    assert_eq!(folder.read_dir().unwrap().count(), 0);
    click(&mut h, "Take into the builder");
    until_said(&mut h, "leads out of the folder");
    settle(&mut h);
    assert!(h.state().builder().is_none());
    assert_says(&h, "Study from the model editor: a bxx");
    assert_eq!(folder.read_dir().unwrap().count(), 0);
    drop(h);
    editor.nothing_is_left(1);
}

#[test]
fn an_unsaved_study_is_not_lost_to_an_entry() {
    let editor = Editor::whole();
    let taken = editor.folder("taken");
    let own = editor.bench.study.clone();
    let none = Path::new("");
    let mut h = editor.given(Some(&own), &[&taken]);
    change(&mut h);
    Page::open(&mut h).study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    // the question comes before the folder
    let take = |h: &mut Window| {
        settle(h);
        click(h, "Take into the builder");
        settle(h);
        assert_says(h, "Save the changes to channel?");
        assert_says(h, "The study channel of the model editor is taken in");
    };
    take(&mut h);
    click(&mut h, "Cancel");
    wait(&mut h);
    assert!(is_at(&h, &own) && unsaved(&h));
    assert_eq!(taken.read_dir().unwrap().count(), 0);
    assert_says(&h, SAVED);
    drop(h);

    // given up, but the folder fails: it is there as before, and is asked about again
    let mut h = editor.given(Some(&own), &[none, &taken]);
    let page = Page::open(&mut h);
    change(&mut h);
    page.study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    // (the first folder is an empty path, which nothing can be written in)
    take(&mut h);
    click(&mut h, "Discard");
    until_said(&mut h, "The archive could not be taken in");
    settle(&mut h);
    assert!(is_at(&h, &own) && unsaved(&h));
    take(&mut h);
    click(&mut h, "Discard");
    // and once that is answered the study comes without a second question
    until(&mut h, "the study", |h| is_at(h, &taken.join("study.json")));
    settle(&mut h);
    assert!(!says(&h, "Save the changes"));
    assert_eq!(json_of(&own)["time"]["dt"], json!(0.25));
    drop(h);

    // saved first
    let next = editor.folder("next");
    let mut h = editor.given(Some(&own), &[&next]);
    let page = Page::open(&mut h);
    change(&mut h);
    page.study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    take(&mut h);
    // (the title bar has a button of that name as well: the dialog is drawn after it)
    let save = h.query_all_by_role_and_label(Role::Button, "Save").last();
    save.unwrap().click();
    h.step();
    until(&mut h, "the study", |h| is_at(h, &next.join("study.json")));
    assert_eq!(json_of(&own)["time"]["dt"], json!(0.5));
    drop(h);
    editor.nothing_is_left(3);
}

#[test]
fn an_unsaved_study_stays_where_the_folder_is_cancelled() {
    let editor = Editor::whole();
    let (full, taken) = (editor.folder("full"), editor.folder("taken"));
    std::fs::write(full.join("study.json"), "mine").unwrap();
    let own = editor.bench.study.clone();
    let mut h = editor.asked(&own, &[None, Some(&full), Some(&taken)]);
    let page = Page::open(&mut h);
    change(&mut h);
    page.study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    settle(&mut h);
    let give_up = |h: &mut Window| {
        click(h, "Take into the builder");
        settle(h);
        assert_says(h, "Save the changes to channel?");
        click(h, "Discard");
        h.step();
    };
    let stays = |h: &mut Window| {
        settle(h);
        assert!(is_at(h, &own) && unsaved(h));
        assert_eq!(value(h, "/time/dt"), json!(0.5));
        assert_says(h, SAVED);
        // closing asks about it still
        assert_eq!(step(h, true), [ViewportCommand::CancelClose]);
        settle(h);
        assert_says(h, "Save the changes to channel?");
        click(h, "Cancel");
        settle(h);
    };
    // the dialog for the folder is cancelled
    give_up(&mut h);
    wait(&mut h);
    stays(&mut h);
    // a folder that holds a study already is not written in without a yes
    give_up(&mut h);
    until_said(&mut h, "Replace the file?");
    settle(&mut h);
    click(&mut h, "Cancel");
    stays(&mut h);
    let held = std::fs::read_to_string(full.join("study.json")).unwrap();
    assert_eq!(
        (held.as_str(), full.read_dir().unwrap().count()),
        ("mine", 1)
    );
    // and the next one goes on as if nothing was
    give_up(&mut h);
    until(&mut h, "the study", |h| is_at(h, &taken.join("study.json")));
    drop(h);
    editor.nothing_is_left(1);
}

// --- simulations --------------------------------------------------------------------------------

#[test]
fn the_end_of_a_simulation_offers_its_result() {
    let editor = Editor::whole();
    let mut h = editor.window(None);
    let page = Page::open(&mut h);
    let answer = page.simulate();
    until_simulating(&mut h);
    wait(&mut h);
    assert!(!says(&h, "Simulation ended"));
    std::fs::write(editor.go(), "").unwrap();
    until_said(&mut h, "The simulation of the model editor ended.");
    assert!(answer.recv_timeout(supervised::BOUND).unwrap()["result"].is_object());
    settle(&mut h);
    assert_says(&h, "Simulation ended");
    assert!(h.state().store_name().is_none(), "it opens by itself");
    click(&mut h, "Open the result");
    until(&mut h, "the store", |h| h.state().store_name().is_some());
    settle(&mut h);
    assert!(!says(&h, "Simulation ended"), "it is still offered");
    drop(h);
    editor.nothing_is_left(1);
}

#[test]
fn a_result_that_is_not_here_is_said_and_not_opened() {
    let editor = Editor::whole();
    std::fs::write(editor.go(), "").unwrap();
    let no_store = editor.folder("no-store").display().to_string();
    let gone = editor.bench.dir.path().join("gone.zarr");
    let cases = [
        ("result.zarr", "no full path of a folder on this machine"),
        ("http://127.0.0.1:1/r.zarr", "no full path of a folder"),
        (gone.to_str().unwrap(), "there is no store at"),
        (&no_store, "there is no store at"),
    ];
    let count = cases.len();
    for (store, why) in cases {
        let mut script = editor.answers();
        script["results"]["composition.simulate"]["saved"]["store"] = store.into();
        editor.script(script);
        let mut h = editor.window(None);
        Page::open(&mut h).simulate();
        until_said(&mut h, "Simulation ended");
        settle(&mut h);
        click(&mut h, "Open the result");
        until_said(
            &mut h,
            "The result of the model editor could not be opened.",
        );
        assert_says(&h, why);
        assert!(h.state().store_name().is_none());
    }
    editor.nothing_is_left(count);
}

/// "Stop" and "Start again" end a simulation with the service: the dialog says that one runs, and
/// what becomes of it, as the question of a window that closes does.
#[test]
fn the_dialog_says_that_a_simulation_runs() {
    let editor = Editor::whole();
    let said = "A simulation of the model editor is running.";
    let mut h = editor.window(None);
    let page = Page::open(&mut h);
    super::open(&mut h);
    h.step();
    assert!(!says(&h, said));
    let _answer = page.simulate();
    until_simulating(&mut h);
    h.step();
    assert_says(
        &h,
        "A simulation of the model editor is running. \"Stop\" and \"Start again\" end it, and \
         nothing of its result is kept.",
    );
    std::fs::write(editor.go(), "").unwrap();
    until(&mut h, "its end", |h| !h.state().model_editor_simulates());
    h.step();
    assert!(!says(&h, said));
    drop(h);
    editor.nothing_is_left(1);
}

#[test]
fn closing_during_a_simulation_asks() {
    let editor = Editor::whole();
    let title = "Stop the simulation and close?";
    let mut h = editor.window(None);
    let page = Page::open(&mut h);
    let _answer = page.simulate();
    until_simulating(&mut h);
    assert_eq!(step(&mut h, true), [ViewportCommand::CancelClose]);
    settle(&mut h);
    assert_says(&h, title);
    // no: the service goes on
    click(&mut h, "Cancel");
    settle(&mut h);
    assert!(!says(&h, title));
    is(&mut h, "running");
    assert_eq!(step(&mut h, true), [ViewportCommand::CancelClose]);
    settle(&mut h);
    click(&mut h, "Stop and close");
    until_closed(&mut h);
    editor.nothing_is_left(1);
    drop(h);

    // one that ended while it was asked leaves nothing to ask
    let mut h = editor.window(None);
    let page = Page::open(&mut h);
    let _answer = page.simulate();
    until_simulating(&mut h);
    step(&mut h, true);
    settle(&mut h);
    assert_says(&h, title);
    std::fs::write(editor.go(), "").unwrap();
    until_said(&mut h, "The simulation of the model editor ended.");
    settle(&mut h);
    assert!(!says(&h, title) && says(&h, "Simulation ended"));
    drop(h);
    editor.nothing_is_left(2);
}

#[test]
fn a_run_and_a_simulation_are_asked_about_together() {
    let bench = Bench::new(json!({"lines": ["up"], "step_ms": 90_000}));
    let editor = Editor::whole_of(bench);
    let mut h = editor.window(Some(&editor.bench.study));
    let _answer = Page::open(&mut h).simulate();
    until_simulating(&mut h);
    until(&mut h, "Run to be on", |h| {
        let run = h.get_by_role_and_label(Role::Button, "Run");
        !run.accesskit_node().is_disabled()
    });
    click(&mut h, "Run");
    until_said(&mut h, "up");
    // (the run is counted below by what it writes as it starts: after who said its version)
    until(&mut h, "the run's start", |_| editor.bench.pids().len() > 1);
    assert_eq!(step(&mut h, true), [ViewportCommand::CancelClose]);
    settle(&mut h);
    assert_says(&h, "Stop the run and the simulation, and close?");
    assert_says(&h, "channel is running on this machine.");
    assert_says(&h, "A simulation of the model editor is running.");
    click(&mut h, "Stop and close");
    until_closed(&mut h);
    let run = &h.state().study_run().unwrap().state;
    assert!(matches!(run, Phase::Ended(RunEnd::Stopped)), "{run:?}");
    editor.nothing_is_left(1);
    editor.bench.nothing_is_left();
}

#[test]
fn a_simulation_of_a_named_service_is_not_asked_about() {
    let editor = Editor::whole();
    let named = FakeCompose::start(&editor.answers());
    editor.set(|compose| compose["address"] = named.address.clone().into());
    let mut h = editor.window(None);
    let answer = Page::open(&mut h).simulate();
    let started = Instant::now();
    while named
        .asked
        .recv_timeout(supervised::BOUND)
        .unwrap()
        .method()
        != "composition.simulate"
    {
        assert!(started.elapsed() < supervised::BOUND);
    }
    assert!(!step(&mut h, true).contains(&ViewportCommand::CancelClose));
    std::fs::write(editor.go(), "").unwrap();
    assert!(answer.recv_timeout(supervised::BOUND).is_ok());
    editor.nothing_is_left(0);
}

// --- the way back -------------------------------------------------------------------------------

/// The path that the page of `address` opens its editor with, as it is in the address.
fn composition_at(address: &str) -> Option<String> {
    let answer = get(address, None).unwrap();
    let to = answer.lines().find_map(|line| {
        let (name, value) = line.split_once(": ")?;
        name.eq_ignore_ascii_case("location").then_some(value)
    });
    to.unwrap().strip_prefix("/?path=").map(str::to_owned)
}

#[test]
fn edit_the_model_opens_its_composition() {
    let editor = Editor::whole();
    let taken = editor.folder("taken");
    let mut h = editor.given(None, &[&taken]);
    let page = Page::open(&mut h);
    assert!(!has_command(&mut h, "Edit the model"));
    page.study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    settle(&mut h);
    click(&mut h, "Take into the builder");
    let study = taken.join("study.json");
    until(&mut h, "the study", |h| is_at(h, &study));
    settle(&mut h);
    palette(&mut h, "Edit the model");
    let address = opens(&mut h);
    // by the host, which tells the path to its own page alone; the address says nothing of it
    assert!(address.starts_with(&page.origin) && !address.contains("channel"));
    assert_eq!(composition_at(&address).as_deref(), Some(CHANNEL));
    assert!(!says(&h, "The service runs at"), "a dialog is in the way");
    drop(h);
    // a window that has the study alone starts the service for it, and opens that one page: by the
    // button over the study's outline, which is in sight without a search
    let mut h = editor.window(Some(&study));
    settle(&mut h);
    let button_at = h
        .get_by_role_and_label(Role::Button, "Edit the model")
        .rect();
    let outline = h.get_by_role_and_label(Role::ListItem, "Time").rect();
    assert!(button_at.bottom() <= outline.top() && button_at.left() < outline.right());
    click(&mut h, "Edit the model");
    let address = opens(&mut h);
    assert_eq!(composition_at(&address).as_deref(), Some(CHANNEL));
    // in a narrow window it is on the tab of the outline
    h.set_size(Vec2::new(700.0, 800.0));
    settle(&mut h);
    assert!(button(&h, "Edit the model"));
    drop(h);
    // a study that says nothing of a composition has no such command, and no button
    let mut h = editor.window(Some(&editor.bench.study));
    settle(&mut h);
    assert!(!has_command(&mut h, "Edit the model"));
    assert!(!button(&h, "Edit the model"));
    drop(h);
    editor.nothing_is_left(2);
}

#[test]
fn a_composition_that_is_gone_is_said_and_not_opened() {
    let editor = Editor::whole();
    editor.came_from_here(Some("older/basin.composition.json"));
    let mut h = editor.window(Some(&editor.bench.study));
    settle(&mut h);
    palette(&mut h, "Edit the model");
    let root = editor.root();
    let said = format!(
        "older/basin.composition.json is not in {} any more.",
        root.display()
    );
    until_said(&mut h, &said);
    assert_says(&h, "take its study in anew");
    assert!(!says(&h, "The service runs at"), "the dialog is over it");
    opens_nothing(&mut h);
    drop(h);
    // one of a whole body is listed, and would not be opened by the editor
    let mut script = editor.answers();
    script["results"]["composition.list"][0]["pbpk"] = true.into();
    editor.script(script);
    editor.came_from_here(Some(CHANNEL));
    let mut h = editor.window(Some(&editor.bench.study));
    settle(&mut h);
    palette(&mut h, "Edit the model");
    until_said(&mut h, "is a model of a whole body now");
    opens_nothing(&mut h);
    drop(h);
    editor.nothing_is_left(2);
}

#[test]
fn a_composition_never_saved_is_said() {
    let editor = Editor::whole();
    editor.came_from_here(None);
    let mut h = editor.window(Some(&editor.bench.study));
    settle(&mut h);
    palette(&mut h, "Edit the model");
    until_said(&mut h, "The composition was never saved");
    opens_nothing(&mut h);
    drop(h);
    // what the file says is not trusted to be what Studio wrote
    let beside = editor.bench.study.with_file_name("voxstrata-studio.json");
    for text in ["{", "[]", "{\"version\": \"studio-origin/2\"}"] {
        std::fs::write(&beside, text).unwrap();
        let mut h = editor.window(Some(&editor.bench.study));
        settle(&mut h);
        palette(&mut h, "Edit the model");
        until_said(
            &mut h,
            "voxstrata-studio.json, which says where the study came",
        );
        opens_nothing(&mut h);
    }
    // no service was started for any of these
    editor.nothing_is_left(0);
}

#[cfg(unix)]
#[test]
fn a_service_started_again_with_the_same_root_is_the_same() {
    let editor = Editor::whole();
    editor.came_from_here(Some(CHANNEL));
    // the same folder by another path
    let link = editor.bench.dir.path().join("link");
    std::os::unix::fs::symlink(editor.root(), &link).unwrap();
    editor.set(|compose| compose["root"] = link.display().to_string().into());
    let mut h = editor.window(Some(&editor.bench.study));
    let first = Page::open(&mut h);
    palette(&mut h, "Edit the model");
    assert_eq!(composition_at(&opens(&mut h)).as_deref(), Some(CHANNEL));
    click(&mut h, "Model editor: running");
    settle(&mut h);
    click(&mut h, "Start again");
    until(&mut h, "the second", |_| {
        editor.lines("pids.txt").len() == 2
    });
    is(&mut h, "running");
    click(&mut h, "Close");
    settle(&mut h);
    palette(&mut h, "Edit the model");
    let address = opens(&mut h);
    assert!(!address.starts_with(&first.origin));
    assert_eq!(composition_at(&address).as_deref(), Some(CHANNEL));
    drop(h);
    editor.nothing_is_left(2);
}

#[test]
fn the_path_goes_to_no_other_service_than_its_own() {
    let editor = Editor::whole();
    let named = FakeCompose::start(&editor.answers());
    let elsewhere = dunce::canonicalize(editor.folder("elsewhere")).unwrap();
    let started = json!({"kind": "started", "root": elsewhere});
    let of_named = json!({"kind": "named", "address": named.address});
    let own = |compose: &mut Value| compose["address"] = Value::Null;
    let use_named = |compose: &mut Value| compose["address"] = named.address.clone().into();
    type Set<'a> = &'a dyn Fn(&mut Value);
    let cases: [(Value, Set, String); 3] = [
        (started.clone(), &own, elsewhere.display().to_string()),
        (of_named.clone(), &own, named.address.clone()),
        (started, &use_named, elsewhere.display().to_string()),
    ];
    let mut starts = 0;
    for (service, set, place) in cases {
        editor.came_from(Some("secret.composition.json"), service);
        editor.set(set);
        for runs in [false, true] {
            let mut h = editor.window(Some(&editor.bench.study));
            settle(&mut h);
            if runs {
                Page::open(&mut h);
                starts += usize::from(editor.bench.kept()["compose"]["address"].is_null());
            }
            palette(&mut h, "Edit the model");
            until_said(&mut h, "The model is somewhere else");
            assert_says(
                &h,
                &format!("The study came from a composition in {}", {
                    match place.starts_with("http") {
                        true => format!("the service at {place}"),
                        false => place.clone(),
                    }
                }),
            );
            assert_eq!(says(&h, "Then start the model editor again."), runs);
            opens_nothing(&mut h);
            settle(&mut h);
            click(&mut h, "Settings");
            settle(&mut h);
            assert_says(&h, "Runs on this machine");
        }
    }
    // the named one heard who it is asked by its name alone
    while let Ok(heard) = named.asked.try_recv() {
        assert!(!String::from_utf8_lossy(&heard.body).contains("secret"));
        assert!(!heard.head.contains("secret"), "{}", heard.head);
    }
    // to its own it goes
    editor.came_from(Some(CHANNEL), of_named);
    editor.set(use_named);
    let mut h = editor.window(Some(&editor.bench.study));
    settle(&mut h);
    palette(&mut h, "Edit the model");
    assert_eq!(composition_at(&opens(&mut h)).as_deref(), Some(CHANNEL));
    drop(h);
    editor.nothing_is_left(starts);
}

/// The list is asked for the first study, and answered when the second one is open: the path of that
/// is not opened by the answer for the first.
#[test]
fn a_path_is_opened_only_by_the_answer_to_its_own_question() {
    let elsewhere = json!({"kind": "started", "root": "/data/other/compositions"});
    for (service, said) in [
        (Some(elsewhere), "The model is somewhere else"),
        (None, "secret.composition.json is not in"),
    ] {
        let editor = Editor::whole();
        editor.came_from_here(Some(CHANNEL));
        let service = service.unwrap_or(json!({"kind": "started", "root": editor.root()}));
        let other = editor.folder("other").join("study.json");
        for name in ["study.json", "scene.json", "cell.xml"] {
            let from = editor.bench.study.with_file_name(name);
            std::fs::copy(from, other.with_file_name(name)).unwrap();
        }
        came_from(&other, Some("secret.composition.json"), service);
        let mut script = editor.answers();
        let go = editor.bench.dir.path().join("list");
        script["held"]["composition.list"] = json!(go);
        editor.script(script);
        let mut h = editor.window(Some(&editor.bench.study));
        Page::open(&mut h);
        palette(&mut h, "Edit the model");
        wait(&mut h);
        // that it is asked is shown, and it is not asked twice
        assert_says(&h, "Model editor: asking");
        assert!(!lists(&mut h, "Edit the model"));
        h.state_mut().open_study(other.clone());
        until(&mut h, "the other study", |h| is_at(h, &other));
        wait(&mut h);
        palette(&mut h, "Edit the model");
        wait(&mut h);
        std::fs::write(&go, "").unwrap();
        let started = Instant::now();
        while !says(&h, said) {
            assert_eq!(
                opened(&h),
                Vec::<String>::new(),
                "it opens what was not asked"
            );
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "{:?}",
                words(&h)
            );
            common::step(&mut h);
            std::thread::sleep(Duration::from_millis(5));
        }
        opens_nothing(&mut h);
        assert!(!says(&h, "Model editor: asking"));
        drop(h);
        editor.nothing_is_left(1);
    }
}

/// Without a root the compositions are those of the service itself: which these are goes by its
/// program, and by the folder it runs in where the settings name one.
#[test]
fn a_service_of_another_program_or_folder_is_another() {
    let editor = Editor::whole();
    let [here, there] = ["here", "there"].map(|name| {
        let folder = dunce::canonicalize(editor.folder(name)).unwrap();
        folder.display().to_string()
    });
    let taken = editor.folder("taken");
    let program = editor.program.display().to_string();
    let runs = |program: &str, more: &[&str], dir: &str| {
        let mut command = vec![program, "serve"];
        command.extend(more);
        editor.set(|compose| {
            compose["root"] = Value::Null;
            compose["dir"] = json!(dir);
            compose["command"] = json!(command);
        });
    };
    runs(&program, &["--host", "127.0.0.1"], &here);
    let mut h = editor.given(None, &[&taken]);
    Page::open(&mut h).study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    settle(&mut h);
    click(&mut h, "Take into the builder");
    let study = taken.join("study.json");
    until(&mut h, "the study", |h| is_at(h, &study));
    drop(h);
    // the arguments may hold what is not to lie beside a study, and nothing is made of them
    let expected = json!({
        "version": "studio-origin/1",
        "composition": CHANNEL,
        "service": {"kind": "started", "own": {"program": program, "dir": here}},
    });
    assert_eq!(json_of(&taken.join("voxstrata-studio.json")), expected);
    let edit = |h: &mut Window| {
        settle(h);
        palette(h, "Edit the model");
    };
    // other arguments leave it the same one
    runs(&program, &[], &here);
    let mut h = editor.window(Some(&study));
    edit(&mut h);
    assert_eq!(composition_at(&opens(&mut h)).as_deref(), Some(CHANNEL));
    drop(h);
    // in another folder
    runs(&program, &[], &there);
    let mut h = editor.window(Some(&study));
    edit(&mut h);
    until_said(&mut h, "The model is somewhere else");
    assert_says(&h, &format!("\"Working folder\" to {here}"));
    opens_nothing(&mut h);
    drop(h);
    // by another program: that is what is said, and not one place twice
    runs("/opt/other/python", &[], &here);
    let mut h = editor.window(Some(&study));
    edit(&mut h);
    until_said(&mut h, "The model is somewhere else");
    assert_says(
        &h,
        &format!(
            "The study came from a service of the program {program}. The model editor works with one of the program /opt/other/python."
        ),
    );
    assert!(!says(&h, "started in"), "{:?}", words(&h));
    opens_nothing(&mut h);
    drop(h);
    editor.nothing_is_left(2);
}

/// Whether this is the process of `test` alone. If it is not, it is started and waited for: the
/// folder a process works in is that of all its tests.
fn is_alone(test: &str) -> bool {
    const ALONE: &str = "VOXSTRATA_TEST_ALONE";
    if std::env::var_os(ALONE).is_some() {
        return true;
    }
    let name = format!("studio::{test}");
    let done = std::process::Command::new(std::env::current_exe().unwrap())
        .args([&name, "--exact", "--nocapture"])
        .env(ALONE, "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&done.stdout);
    let wrong = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{said}{wrong}");
    assert!(said.contains("1 passed"), "{said}");
    false
}

/// With the settings as they are at first, but for the program: neither a root nor a folder.
#[test]
fn the_model_is_edited_from_any_folder_studio_is_started_in() {
    if !is_alone("the_model_is_edited_from_any_folder_studio_is_started_in") {
        return;
    }
    let editor = Editor::whole();
    editor.set(|compose| compose["root"] = Value::Null);
    assert!(editor.bench.kept()["compose"]["dir"].is_null());
    let taken = editor.folder("taken");
    let mut h = editor.given(None, &[&taken]);
    Page::open(&mut h).study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    settle(&mut h);
    click(&mut h, "Take into the builder");
    let study = taken.join("study.json");
    until(&mut h, "the study", |h| is_at(h, &study));
    drop(h);
    let origin = json_of(&taken.join("voxstrata-studio.json"));
    let before = std::env::current_dir().unwrap();
    std::env::set_current_dir(editor.folder("elsewhere")).unwrap();
    let mut h = editor.window(Some(&study));
    settle(&mut h);
    palette(&mut h, "Edit the model");
    let address = opens(&mut h);
    assert_eq!(composition_at(&address).as_deref(), Some(CHANNEL));
    drop(h);
    std::env::set_current_dir(before).unwrap();
    // nothing of a folder is kept that the settings do not name
    let program = editor.program.display().to_string();
    let service = json!({"kind": "started", "own": {"program": program}});
    assert_eq!(origin["service"], service);
    editor.nothing_is_left(2);
}

// --- all of it ----------------------------------------------------------------------------------

#[test]
fn compose_take_in_edit_run_and_watch() {
    let editor = Editor::whole_of(Bench::gated(json!({"lines": ["voxel run: 8 voxels"]})));
    let taken = editor.folder("taken");
    let mut h = editor.given(None, &[&taken]);
    let page = Page::open(&mut h);
    // composed: the editor's dialog asks for the study at every change
    for _ in 0..3 {
        page.study("channel", Some(CHANNEL));
    }
    until_said(&mut h, SAVED);
    settle(&mut h);
    click(&mut h, "Take into the builder");
    let study = taken.join("study.json");
    until(&mut h, "the study", |h| is_at(h, &study));
    settle(&mut h);
    select(&mut h, "S");
    type_into(&mut h, "boundaries 1 fixed concentration", "2");
    settle(&mut h);
    assert!(unsaved(&h));
    until(&mut h, "Run to be on", |h| {
        let run = h.get_by_role_and_label(Role::Button, "Run");
        !run.accesskit_node().is_disabled()
    });
    click(&mut h, "Run");
    for gate in 0..=1 {
        editor.bench.open(gate);
    }
    until(&mut h, "the store", |h| h.state().store_name().is_some());
    for n in 2..=4 {
        editor.bench.open(n);
        until_said(&mut h, &format!("{n} of 4 times"));
        until(&mut h, "the time", |h| h.state().time() == n - 1);
    }
    editor.bench.open(5);
    editor.bench.open(6);
    run_until(&mut h, "the end", |run| {
        matches!(run.state, Phase::Ended(RunEnd::Done { .. }))
    });
    let ran = json_of(&editor.bench.sub("taken-001").join("study.json"));
    assert_eq!(ran["fields"][0]["boundaries"][0]["dirichlet"], 2);
    // and back to the model
    settle(&mut h);
    palette(&mut h, "Edit the model");
    assert_eq!(composition_at(&opens(&mut h)).as_deref(), Some(CHANNEL));
    drop(h);
    editor.nothing_is_left(1);
    editor.bench.nothing_is_left();
}

// --- the status bar -----------------------------------------------------------------------------

/// What the status bar holds, by the words that each begins with, where it is there.
fn in_the_bar(h: &Window) -> Vec<(String, egui::Rect)> {
    let screen = h.ctx.content_rect();
    let bar = screen.with_min_y(screen.bottom() - 24.0);
    let all = h.query_all_by(|_| true);
    let held = all.filter_map(|node| {
        let is = node.accesskit_node().role();
        let label = node
            .accesskit_node()
            .label()
            .or(node.accesskit_node().value());
        let is_words = matches!(is, Role::Label | Role::Button);
        let words = label.filter(|label| is_words && !label.is_empty())?;
        let rect = node.rect();
        bar.contains(rect.center()).then_some((words, rect))
    });
    held.collect()
}

#[test]
fn words_that_find_no_room_in_the_status_bar_are_left_out() {
    let editor = Editor::whole();
    std::fs::write(editor.go(), "").unwrap();
    let store = editor.bench.dir.path().join("store.zarr");
    editor.bench.write_store(&store, 4);
    let mut h = editor.window(Some(&store));
    settle(&mut h);
    let check = |h: &mut Window, width: f32| {
        h.set_size(Vec2::new(width, 700.0));
        settle(h);
        let bar = in_the_bar(h);
        for (i, (words, rect)) in bar.iter().enumerate() {
            assert!(
                h.ctx.content_rect().contains_rect(*rect),
                "{words} at {width}"
            );
            for (other, at) in &bar[..i] {
                // (with the room of a space at least)
                let apart = !rect.expand2(Vec2::new(5.0, 0.0)).intersects(*at);
                assert!(apart, "{words} is at {other} at {width}: {bar:#?}");
            }
        }
        bar.into_iter().map(|(words, _)| words).collect::<Vec<_>>()
    };
    let has = |bar: &[String], part: &str| bar.iter().any(|words| words.contains(part));
    let widths = [1440.0, 1100.0, 960.0, 800.0, 721.0, 480.0, 360.0];
    // the words on the store alone, all of them where there is room
    let all = check(&mut h, 1440.0);
    for words in ["ready", "atlas", "1 level", "100 \u{b5}m"] {
        assert!(has(&all, words), "{words}: {all:?}");
    }
    for width in widths {
        assert!(has(&check(&mut h, width), "ready"));
    }
    h.set_size(Vec2::new(1440.0, 900.0));
    settle(&mut h);
    let page = Page::open(&mut h);
    page.study("channel", Some(CHANNEL));
    page.simulate();
    until_said(&mut h, "Simulation ended");
    let wide = check(&mut h, 1440.0);
    for words in ["ready", "Model editor: running", SAVED, "Simulation ended"] {
        assert!(has(&wide, words), "{words}: {wide:?}");
    }
    for width in widths {
        // the study can be taken in at every width: what else there is gives way
        let bar = check(&mut h, width);
        for words in ["ready", SAVED, "Take into the builder", "Dismiss the study"] {
            assert!(has(&bar, words), "{words} at {width}: {bar:?}");
        }
    }
    let small = check(&mut h, 360.0);
    assert!(!has(&small, "Simulation ended") && !has(&small, "Model editor: running"));
    // what is left out there is still among the commands
    assert!(has_command(&mut h, "Open the result of the simulation"));
    drop(h);
    editor.nothing_is_left(1);
}

#[cfg(unix)]
#[test]
fn an_ended_service_does_not_give_way_to_a_study() {
    let editor = Editor::whole();
    let mut h = editor.window(None);
    Page::open(&mut h).study("channel", Some(CHANNEL));
    until_said(&mut h, SAVED);
    let pid = editor.lines("pids.txt").pop().unwrap();
    let killed = std::process::Command::new("kill")
        .args(["-KILL", &pid])
        .status();
    assert!(killed.unwrap().success());
    until_said(&mut h, "Model editor: ended");
    for width in [1440.0, 800.0, 480.0, 360.0] {
        h.set_size(Vec2::new(width, 700.0));
        settle(&mut h);
        let bar = in_the_bar(&h);
        for part in ["Model editor: ended", "Take into the builder"] {
            // (the study keeps its place beside it as long as its buttons find any)
            let there = bar.iter().any(|(words, _)| words.contains(part));
            let must = width >= 480.0 || part.starts_with("Model");
            assert!(there || !must, "{part} at {width}: {bar:?}");
        }
        let screen = h.ctx.content_rect();
        assert!(
            bar.iter().all(|(_, rect)| screen.contains_rect(*rect)),
            "{bar:?}"
        );
    }
    drop(h);
    editor.nothing_is_left(1);
}

/// The contrast ratio of two colours (WCAG).
fn contrast(a: [u8; 4], b: [u8; 4]) -> f32 {
    let of = |[r, g, b, _]: [u8; 4]| {
        let c = egui::Rgba::from(egui::Color32::from_rgb(r, g, b));
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    let (a, b) = (of(a), of(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn the_actions_of_an_entry_are_read_well_and_are_no_errors() {
    let editor = Editor::whole();
    std::fs::write(editor.go(), "").unwrap();
    let mut h = editor.window(None);
    let page = Page::open(&mut h);
    page.study("channel", Some(CHANNEL));
    page.simulate();
    until_said(&mut h, "Simulation ended");
    for light in [false, true] {
        if light {
            h.state_mut().set_light();
        }
        settle(&mut h);
        let picture = h.render().expect("the window is drawn");
        let ink = |name: &str| {
            let at = h.get_by_role_and_label(Role::Button, name).rect();
            let ys = at.top().ceil() as u32..at.bottom() as u32;
            let pixels =
                ys.flat_map(|y| (at.left().ceil() as u32..at.right() as u32).map(move |x| (x, y)));
            let pixels: Vec<_> = pixels.map(|(x, y)| picture.get_pixel(x, y).0).collect();
            // what there is most of is behind the words
            let count = |c: &[u8; 4]| pixels.iter().filter(|p| *p == c).count();
            let behind = *pixels.iter().max_by_key(|c| count(c)).unwrap();
            let of = |c: &[u8; 4]| contrast(*c, behind);
            let ink = pixels
                .iter()
                .max_by(|a, b| of(a).total_cmp(&of(b)))
                .unwrap();
            assert!(
                ink[0].abs_diff(ink[1]) < 40,
                "{name} is red: {ink:?}, light {light}"
            );
            of(ink)
        };
        for (main, less) in [
            ("Take into the builder", "Dismiss the study"),
            ("Open the result", "Dismiss the result"),
        ] {
            let (main_is, less_is) = (ink(main), ink(less));
            assert!(less_is >= 4.5, "{less}: {less_is}, light {light}");
            assert!(
                main_is > less_is,
                "{main}: {main_is} and {less_is}, light {light}"
            );
        }
    }
    drop(h);
    editor.nothing_is_left(1);
}

// --- pictures -----------------------------------------------------------------------------------

#[test]
fn model_editor_entry() {
    let mut results = SnapshotResults::new();
    let editor = Editor::whole();
    std::fs::write(editor.go(), "").unwrap();
    let store = editor.bench.dir.path().join("store.zarr");
    editor.bench.write_store(&store, 4);
    // the start screens come first: they name the studies opened before, by a folder of the test
    for (screen, theme) in [
        ("start", "dark"),
        ("start", "light"),
        ("others", "dark"),
        ("others", "light"),
    ] {
        let mut picture = |h: &mut Window, name: &str| {
            snapshot(h, &mut results, &format!("model_editor_{name}_{theme}"));
        };
        let window = |path: Option<&Path>| {
            let mut h = editor.window(path);
            if theme == "light" {
                h.state_mut().set_light();
            }
            settle(&mut h);
            let page = Page::open(&mut h);
            page.study("channel", Some(CHANNEL));
            until_said(&mut h, SAVED);
            settle(&mut h);
            assert!(button(&h, "Take into the builder"));
            (h, page)
        };
        if screen == "start" {
            let (mut h, _) = window(None);
            picture(&mut h, "entry_start");
            // in a narrow window, beside a service that ended
            #[cfg(unix)]
            {
                let pid = editor.lines("pids.txt").pop().unwrap();
                let killed = std::process::Command::new("kill")
                    .args(["-KILL", &pid])
                    .status();
                assert!(killed.unwrap().success());
                let gone = "The model editor's service";
                until_said(&mut h, "Model editor: ended");
                until(&mut h, "no message", |h| !says(h, gone));
                h.set_size(Vec2::new(480.0, 600.0));
                settle(&mut h);
                assert!(button(&h, "Take into the builder"));
                picture(&mut h, "entry_ended");
            }
            continue;
        }
        let (mut h, page) = window(Some(&store));
        picture(&mut h, "entry");
        page.simulate();
        until_said(&mut h, "Simulation ended");
        // (its message goes by itself)
        let gone = "The simulation of the model editor ended.";
        until(&mut h, "no message", |h| !says(h, gone));
        assert!(button(&h, "Open the result"));
        h.set_size(Vec2::new(960.0, 600.0));
        settle(&mut h);
        assert_says(&h, SAVED);
        picture(&mut h, "entry_small");
        drop(h);
        // another model editor than that of the study
        let service = json!({"kind": "started", "root": "/data/other/compositions"});
        editor.came_from(Some(CHANNEL), service);
        // (the folder of the test has another name each time)
        editor.set(|compose| compose["address"] = "http://127.0.0.1:8123/".into());
        let mut h = editor.window(Some(&editor.bench.study));
        if theme == "light" {
            h.state_mut().set_light();
        }
        settle(&mut h);
        palette(&mut h, "Edit the model");
        until_said(&mut h, "The model is somewhere else");
        settle(&mut h);
        picture(&mut h, "elsewhere");
        drop(h);
        // a message of more than a line
        editor.came_from_here(None);
        let mut h = editor.window(Some(&editor.bench.study));
        if theme == "light" {
            h.state_mut().set_light();
        }
        settle(&mut h);
        // the way back, over the outline of a study that came from the editor; and in a narrow
        // window
        picture(&mut h, "way_back");
        h.set_size(Vec2::new(390.0, 760.0));
        settle(&mut h);
        picture(&mut h, "way_back_narrow");
        h.set_size(Vec2::new(1440.0, 900.0));
        settle(&mut h);
        palette(&mut h, "Edit the model");
        until_said(&mut h, "The composition was never saved");
        // (shown in full, and not gone yet)
        for _ in 0..4 {
            h.step();
        }
        assert_says(&h, "The composition was never saved");
        let name = format!("model_editor_never_saved_{theme}");
        results.add(common::window_snapshot(&mut h, &name));
        drop(h);
        editor.set(|compose| compose["address"] = Value::Null);
    }
    editor.nothing_is_left(4);
    compare(results);
}

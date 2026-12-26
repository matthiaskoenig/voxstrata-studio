//! What the tests of Build mode share: the window of a study, what it says, and checks held.
#![allow(dead_code, reason = "not every test asks for all of it")]

#[path = "study.rs"]
pub mod study;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub use super::common::settle;
use super::common::step;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use serde_json::Value;
use study::channel;
use voxstrata_doc::builder::check::{Checked, Checker};
use voxstrata_doc::builder::facts::Facts;
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_studio::StudioApp;
use voxstrata_studio::builder::checks::{CheckId, Checks};

pub type Window = Harness<'static, StudioApp>;

/// The path of `name` in a folder that is not there, from the root of the disk as this system
/// writes one; the folder itself for no name.
pub fn nowhere(name: &str) -> String {
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    let path = Path::new(root).join("nowhere").join(name);
    // (no name leaves the separator after the folder)
    let path: PathBuf = path.components().collect();
    path.display().to_string()
}

pub fn harness(
    size: [f32; 2],
    build: impl FnOnce(&mut eframe::CreationContext<'_>) -> StudioApp + 'static,
) -> Window {
    harness_stepping(size, 0.25, build)
}

/// [`harness`], whose clock goes on by `step` seconds in each pass (a quarter of a second as a
/// rule). A window that waits for something read by the clock of the wall, as a store, draws
/// many passes meanwhile on a slow machine: with a small step what is shown for some seconds is
/// still there after them.
pub fn harness_stepping(
    size: [f32; 2],
    step: f32,
    build: impl FnOnce(&mut eframe::CreationContext<'_>) -> StudioApp + 'static,
) -> Window {
    Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .with_step_dt(step)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(build)
}

/// The window `voxstrata-studio <path>` opens.
pub fn opened(path: &Path) -> Window {
    opened_sized(path, [1440.0, 900.0])
}

pub fn opened_sized(path: &Path, size: [f32; 2]) -> Window {
    let mut h = launched(path, size, |app| app);
    settle(&mut h);
    h
}

pub fn launched(path: &Path, size: [f32; 2], with: fn(StudioApp) -> StudioApp) -> Window {
    let path = path.display().to_string();
    harness(size, move |cc| {
        with(StudioApp::launch(cc, Some(&path), None).expect("the window opens"))
    })
}

/// A folder with the channel in it, and the channel's study.json.
pub fn a_channel() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let path = channel(root.path());
    (root, path)
}

/// The channel, `change` made in its study.json.
pub fn changed_channel(change: impl FnOnce(&mut Value)) -> (tempfile::TempDir, PathBuf) {
    let (root, path) = a_channel();
    let mut value = json_of(&path);
    change(&mut value);
    std::fs::write(&path, value.to_string()).unwrap();
    (root, path)
}

pub fn json_of(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The value at `pointer` of the study open.
pub fn value(h: &Window, pointer: &str) -> Value {
    let builder = h.state().builder().expect("a study is open");
    let at = At::new(Part::Study, pointer);
    builder.doc.get(&at).cloned().unwrap_or_default()
}

pub fn unsaved(h: &Window) -> bool {
    h.query_by_label("Not saved").is_some()
}

/// Selects the row `name` of the outline.
pub fn select(h: &mut Window, name: &str) {
    h.get_by_role_and_label(Role::ListItem, name).click();
    settle(h);
}

pub fn button(h: &Window, name: &str) -> bool {
    h.query_by_role_and_label(Role::Button, name).is_some()
}

/// Asserts that Tab goes through the buttons `names` in the order in which they stand in their
/// row, from the left.
#[allow(dead_code, reason = "not every test asks")]
pub fn assert_tab_goes_from_the_left(h: &mut Window, names: &[&str]) {
    // (of two of a name the one drawn last: that of a question over the window)
    let last = |h: &Window, name: &str| {
        let all = h.query_all_by_role_and_label(Role::Button, name);
        all.last().map(|node| node.rect().left())
    };
    let left = |h: &Window, name: &str| last(h, name).unwrap_or_else(|| panic!("no {name}"));
    let mut row: Vec<&str> = names.to_vec();
    row.sort_by(|a, b| left(h, a).total_cmp(&left(h, b)));
    let first = h.query_all_by_role_and_label(Role::Button, row[0]).last();
    first.expect("the first").focus();
    h.step();
    let mut gone = vec![row[0].to_owned()];
    for _ in 1..row.len() {
        h.key_press(Key::Tab);
        h.step();
        let focused = h.query_all_by_role(Role::Button);
        let mut focused = focused.filter(|node| node.accesskit_node().is_focused());
        let label = focused
            .next()
            .and_then(|node| node.accesskit_node().label());
        gone.push(label.unwrap_or_default());
    }
    assert_eq!(gone, row, "Tab goes another way than the row reads");
}

pub fn click(h: &mut Window, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.step();
}

/// Types `text` into the field `name`, in place of what it holds: a key at a time, each drawn before
/// the next, for a line that comes above the field may take the focus from it.
pub fn type_into(h: &mut Window, name: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, name).focus();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    for key in text.chars() {
        h.event(egui::Event::Text(key.into()));
        h.step();
    }
    h.step();
}

pub fn field(h: &Window, name: &str) -> String {
    let field = h.get_by_role_and_label(Role::TextInput, name);
    field.value().unwrap_or_default()
}

/// The words the window shows.
pub fn words(h: &Window) -> Vec<String> {
    h.query_all_by(|_| true)
        .filter(|n| n.accesskit_node().role() != Role::TextRun)
        .flat_map(|n| {
            let n = n.accesskit_node();
            [n.label(), n.value(), n.description()]
        })
        .flatten()
        .filter(|w| !w.is_empty())
        .collect()
}

pub fn says(h: &Window, part: &str) -> bool {
    words(h).iter().any(|w| w.contains(part))
}

pub fn assert_says(h: &Window, part: &str) {
    assert!(says(h, part), "{part:?} is not said: {:#?}", words(h));
}

pub fn until(h: &mut Window, what: &str, done: impl Fn(&Window) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {what}: {:#?}",
            words(h)
        );
        step(h);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Steps until a message says `text`: it goes again by itself.
pub fn until_said(h: &mut Window, text: &str) {
    until(h, text, |h| says(h, text));
}

pub fn save_keys(h: &mut Window) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.step();
}

pub fn save(h: &mut Window) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.step();
    settle(h);
}

pub fn set(pointer: &str, value: Value) -> Command {
    Command {
        label: "edit".into(),
        edits: vec![Edit::Set {
            at: At::new(Part::Study, pointer),
            value,
        }],
        merge: None,
    }
}

pub fn remove(pointer: &str) -> Command {
    Command {
        label: "remove".into(),
        edits: vec![Edit::Remove {
            at: At::new(Part::Study, pointer),
        }],
        merge: None,
    }
}

/// Asks for no file and no folder but those given, one after another.
pub fn picks(
    paths: &[&Path],
) -> impl Fn(Option<PathBuf>) -> voxstrata_data::BoxFuture<'static, Option<PathBuf>> + 'static {
    let mut paths: Vec<PathBuf> = paths.iter().map(|p| p.to_path_buf()).collect();
    paths.reverse();
    let paths = RefCell::new(paths);
    move |_| Box::pin(std::future::ready(paths.borrow_mut().pop()))
}

/// Checks of which each waits, on a thread, until the test lets it go.
#[derive(Clone, Default)]
pub struct Held(pub Rc<RefCell<HeldChecks>>);

#[derive(Default)]
pub struct HeldChecks {
    asked: Vec<(CheckId, Facts)>,
    gates: Vec<mpsc::Sender<()>>,
    answers: Vec<mpsc::Receiver<(CheckId, Checked)>>,
}

impl Checks for Held {
    fn ask(&mut self, id: CheckId, study: Value, scene: Value, facts: Facts) {
        let mut held = self.0.borrow_mut();
        let (gate, open) = mpsc::channel();
        let (send, answer) = mpsc::channel();
        held.asked.push((id, facts.clone()));
        held.gates.push(gate);
        held.answers.push(answer);
        std::thread::spawn(move || {
            if open.recv().is_ok() {
                let checked = Checker::new().check(&study, &scene, &facts);
                let _ = send.send((id, checked));
            }
        });
    }

    fn take(&mut self) -> Option<(CheckId, Checked)> {
        let held = self.0.borrow();
        held.answers.iter().find_map(|a| a.try_recv().ok())
    }
}

impl Held {
    /// The checks asked for.
    pub fn asked(&self) -> Vec<CheckId> {
        self.0.borrow().asked.iter().map(|(id, _)| *id).collect()
    }

    pub fn last(&self) -> CheckId {
        *self.asked().last().expect("a check was asked for")
    }

    pub fn let_go(&self, id: CheckId) {
        let held = self.0.borrow();
        let i = held.asked.iter().position(|(of, _)| *of == id).unwrap();
        held.gates[i].send(()).unwrap();
    }
}

/// The channel's window whose checks are held, once its files are read.
pub fn held(path: &Path) -> (Window, Held) {
    let checks = Held::default();
    let (given, path) = (checks.clone(), path.display().to_string());
    let mut h = harness([1440.0, 900.0], move |cc| {
        StudioApp::launch(cc, Some(&path), None)
            .expect("the window opens")
            .with_checks(Box::new(given))
    });
    let read = |h: &Window| {
        let builder = h.state().builder();
        builder.is_some_and(|b| b.facts.model.is_some())
    };
    until(&mut h, "the facts", read);
    h.step();
    (h, checks)
}

pub fn checked(h: &Window) -> Option<CheckId> {
    let builder = h.state().builder().expect("a study is open");
    builder.checked.as_ref().map(|(id, _)| *id)
}

/// Opens the list of messages, which a window of full width keeps closed at first.
pub fn open_messages(h: &mut Window) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::J);
    settle(h);
}

/// What the outline says of the messages of the row `name`.
pub fn counted(h: &Window, name: &str) -> String {
    let row = h.get_by_role_and_label(Role::ListItem, name);
    row.accesskit_node().description().unwrap_or_default()
}

/// The window's own way to a command, by its title in the palette.
pub fn palette(h: &mut Window, title: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.step();
    h.event(egui::Event::Text(title.into()));
    h.step();
    h.key_press(Key::Enter);
    h.step();
}

/// Steps for a while: what should not happen has had its time.
pub fn wait(h: &mut Window) {
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn snapshot(h: &mut Window, results: &mut SnapshotResults, name: &str) {
    h.event(egui::Event::PointerGone);
    settle(h);
    results.add(super::common::window_snapshot(h, name));
}

/// The pictures compared (not on a machine which renders them otherwise).
pub fn compare(results: SnapshotResults) {
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

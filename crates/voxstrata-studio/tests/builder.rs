//! Build mode: a study opened, shown as an outline with forms, checked while it is edited, and
//! saved.

mod common;
#[path = "common/study.rs"]
mod study;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::settle;
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use serde_json::{Value, json};
use study::channel;
use voxstrata_doc::builder::check::{Checked, Checker};
use voxstrata_doc::builder::facts::{Facts, FileFact};
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_studio::builder::Place;
use voxstrata_studio::builder::checks::{CheckId, Checks};
use voxstrata_studio::{Dataset, StudioApp};

type Window = Harness<'static, StudioApp>;

fn harness(
    size: [f32; 2],
    build: impl FnOnce(&mut eframe::CreationContext<'_>) -> StudioApp + 'static,
) -> Window {
    Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(build)
}

/// The window `voxstrata-studio <path>` opens.
fn opened(path: &Path) -> Window {
    opened_sized(path, [1440.0, 900.0])
}

fn opened_sized(path: &Path, size: [f32; 2]) -> Window {
    let mut h = launched(path, size, |app| app);
    settle(&mut h);
    h
}

fn launched(path: &Path, size: [f32; 2], with: fn(StudioApp) -> StudioApp) -> Window {
    let path = path.display().to_string();
    harness(size, move |cc| {
        with(StudioApp::launch(cc, Some(&path), None).expect("the window opens"))
    })
}

/// A folder with the channel in it, and the channel's study.json.
fn a_channel() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let path = channel(root.path());
    (root, path)
}

/// The channel, `change` made in its study.json.
fn changed_channel(change: impl FnOnce(&mut Value)) -> (tempfile::TempDir, PathBuf) {
    let (root, path) = a_channel();
    let mut value = json_of(&path);
    change(&mut value);
    std::fs::write(&path, value.to_string()).unwrap();
    (root, path)
}

fn json_of(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The value at `pointer` of the study open.
fn value(h: &Window, pointer: &str) -> Value {
    let builder = h.state().builder().expect("a study is open");
    let at = At::new(Part::Study, pointer);
    builder.doc.get(&at).cloned().unwrap_or_default()
}

fn unsaved(h: &Window) -> bool {
    h.query_by_label("Not saved").is_some()
}

/// Selects the row `name` of the outline.
fn select(h: &mut Window, name: &str) {
    h.get_by_role_and_label(Role::ListItem, name).click();
    settle(h);
}

fn button(h: &Window, name: &str) -> bool {
    h.query_by_role_and_label(Role::Button, name).is_some()
}

fn click(h: &mut Window, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.step();
}

/// Types `text` into the field `name`, in place of what it holds.
fn type_into(h: &mut Window, name: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, name).focus();
    h.step();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.step();
    h.get_by_role_and_label(Role::TextInput, name)
        .type_text(text);
    h.step();
    h.step();
}

fn field(h: &Window, name: &str) -> String {
    let field = h.get_by_role_and_label(Role::TextInput, name);
    field.value().unwrap_or_default()
}

/// The words the window shows.
fn words(h: &Window) -> Vec<String> {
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

fn says(h: &Window, part: &str) -> bool {
    words(h).iter().any(|w| w.contains(part))
}

fn assert_says(h: &Window, part: &str) {
    assert!(says(h, part), "{part:?} is not said: {:#?}", words(h));
}

fn until(h: &mut Window, what: &str, done: impl Fn(&Window) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {what}: {:#?}",
            words(h)
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Steps until a message says `text`: it goes again by itself.
fn until_said(h: &mut Window, text: &str) {
    until(h, text, |h| says(h, text));
}

fn save_keys(h: &mut Window) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.step();
}

fn save(h: &mut Window) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.step();
    settle(h);
}

fn set(pointer: &str, value: Value) -> Command {
    Command {
        label: "edit".into(),
        edits: vec![Edit::Set {
            at: At::new(Part::Study, pointer),
            value,
        }],
        merge: None,
    }
}

/// Asks for no file and no folder but those given, one after another.
fn picks(
    paths: &[&Path],
) -> impl Fn(Option<PathBuf>) -> voxstrata_data::BoxFuture<'static, Option<PathBuf>> + 'static {
    let mut paths: Vec<PathBuf> = paths.iter().map(|p| p.to_path_buf()).collect();
    paths.reverse();
    let paths = RefCell::new(paths);
    move |_| Box::pin(std::future::ready(paths.borrow_mut().pop()))
}

/// Checks of which each waits, on a thread, until the test lets it go.
#[derive(Clone, Default)]
struct Held(Rc<RefCell<HeldChecks>>);

#[derive(Default)]
struct HeldChecks {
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
    fn asked(&self) -> Vec<CheckId> {
        self.0.borrow().asked.iter().map(|(id, _)| *id).collect()
    }

    fn last(&self) -> CheckId {
        *self.asked().last().expect("a check was asked for")
    }

    fn let_go(&self, id: CheckId) {
        let held = self.0.borrow();
        let i = held.asked.iter().position(|(of, _)| *of == id).unwrap();
        held.gates[i].send(()).unwrap();
    }
}

/// The channel's window whose checks are held, once its files are read.
fn held(path: &Path) -> (Window, Held) {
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

fn checked(h: &Window) -> Option<CheckId> {
    let builder = h.state().builder().expect("a study is open");
    builder.checked.as_ref().map(|(id, _)| *id)
}

/// Steps for a while: what should not happen has had its time.
fn wait(h: &mut Window) {
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

// --- opening ------------------------------------------------------------------------------------

#[test]
fn a_study_opens_with_its_outline_and_forms() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    assert!(h.state().building());
    let builder = h.state().builder().unwrap();
    assert_eq!(builder.place, Place::Disk(path.clone()));
    assert!(builder.facts.model.is_some());
    assert!(!unsaved(&h));
    assert_says(&h, "No errors");
    // the sections in their order, the fields a row each
    let names = [
        "Scene",
        "Fields",
        "S",
        "P",
        "Time",
        "Cells",
        "Perfusion",
        "Bile",
        "Voxel",
        "Mesh",
        "Solver",
        "Result",
    ];
    let tops: Vec<f32> = names
        .iter()
        .map(|n| h.get_by_role_and_label(Role::ListItem, n).rect().top())
        .collect();
    assert!(tops.windows(2).all(|w| w[0] < w[1]), "{tops:?}");
    // each leads to its form
    select(&mut h, "S");
    assert_eq!(field(&h, "id"), "S");
    assert_eq!(field(&h, "porosity"), "0.2");
    select(&mut h, "Cells");
    assert_eq!(field(&h, "model"), "cell.xml");
    select(&mut h, "Scene");
    assert_eq!(field(&h, "scene"), "scene.json");
    assert_eq!(field(&h, "voxel_um"), "100");
}

#[test]
fn a_study_that_does_not_open_says_why_in_the_window() {
    let (root, path) = a_channel();
    std::fs::remove_file(path.with_file_name("scene.json")).unwrap();
    let mut h = opened(&path);
    assert!(h.state().builder().is_none());
    let why = "study.json names the scene scene.json, which is not there.";
    assert_says(&h, why);
    assert_eq!(h.state().opening_failed(), Some(why));
    // beside the way to another one
    assert!(button(&h, "Open study") && button(&h, "New study"));
    let gone = root.path().join("gone.json");
    h.state_mut().open_study(gone.clone());
    settle(&mut h);
    assert_says(&h, &format!("There is no file {}.", gone.display()));
    assert!(!says(&h, why));
}

#[test]
fn a_study_is_opened_and_begun_from_the_start_and_from_the_palette() {
    let (_root, path) = a_channel();
    let pick = picks(&[&path]);
    let mut h = harness([1280.0, 800.0], move |cc| {
        let app = StudioApp::launch(cc, None, None).expect("the window opens");
        app.with_file_picker(Box::new(pick))
    });
    settle(&mut h);
    click(&mut h, "Open study");
    settle(&mut h);
    assert_eq!(h.state().builder().unwrap().place, Place::Disk(path));
    // (nothing is changed, so nothing is asked)
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.step();
    h.event(egui::Event::Text("new study".into()));
    h.step();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(h.state().builder().unwrap().place, Place::New);
    assert!(unsaved(&h));
    assert_says(&h, "New study");
}

#[test]
fn a_study_named_by_its_path_in_the_address_field_is_opened() {
    let (_root, path) = a_channel();
    let mut h = harness([1280.0, 800.0], |cc| {
        StudioApp::launch(cc, None, None).expect("the window opens")
    });
    settle(&mut h);
    type_into(&mut h, "Address", &path.display().to_string());
    h.key_press(Key::Enter);
    settle(&mut h);
    assert!(h.state().building());
}

// --- edits --------------------------------------------------------------------------------------

#[test]
fn an_edit_in_a_form_is_undone_by_ctrl_z() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    select(&mut h, "S");
    type_into(&mut h, "diffusion", "250");
    assert_eq!(value(&h, "/fields/0/diffusion"), json!(250));
    assert!(unsaved(&h));
    // while the field has the focus, and what is typed is one step
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert_eq!(value(&h, "/fields/0/diffusion"), json!(1));
    assert_eq!(field(&h, "diffusion"), "1");
    assert!(!unsaved(&h));
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    settle(&mut h);
    assert_eq!(value(&h, "/fields/0/diffusion"), json!(250));
    assert_eq!(field(&h, "diffusion"), "250");
    // by the buttons, from another section: it is shown what is undone
    select(&mut h, "Time");
    click(&mut h, "Undo");
    settle(&mut h);
    assert_eq!(field(&h, "diffusion"), "1");
    click(&mut h, "Redo");
    settle(&mut h);
    assert_eq!(value(&h, "/fields/0/diffusion"), json!(250));
}

#[test]
fn a_section_is_added_and_removed() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    assert!(!button(&h, "Add cells"), "it is there");
    click(&mut h, "Add bile");
    settle(&mut h);
    assert_eq!(value(&h, "/bile"), json!({}));
    assert_eq!(
        h.state().builder().unwrap().selected,
        At::new(Part::Study, "/bile")
    );
    click(&mut h, "Remove bile");
    settle(&mut h);
    assert_eq!(value(&h, "/bile"), Value::Null);
    // (in the outline, and in the form of what is not there)
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, "Add bile")
            .count(),
        2
    );
    // a required section is not taken away
    select(&mut h, "Time");
    assert!(!button(&h, "Remove time"));
    // a field is added after the others, and the one removed leaves its row
    click(&mut h, "Add a field");
    settle(&mut h);
    assert_eq!(value(&h, "/fields/2"), json!({}));
    assert_eq!(
        h.state().builder().unwrap().selected,
        At::new(Part::Study, "/fields/2")
    );
    h.get_by_role_and_label(Role::ListItem, "Field 3");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    assert_eq!(value(&h, "/fields/2"), Value::Null);
    assert_eq!(
        h.state().builder().unwrap().selected,
        At::new(Part::Study, "/fields"),
        "the field selected is gone"
    );
}

#[test]
fn an_edit_that_is_refused_says_why_and_changes_nothing() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let mut wrong = set("/time", json!({"dt": 1, "end": 1, "speed": 2}));
    wrong.label = "Change time".into();
    h.state_mut().edit_study(wrong);
    until_said(&mut h, "Studio does not know /time/speed of the study");
    assert_eq!(value(&h, "/time/end"), json!(20));
    assert!(!unsaved(&h));
}

// --- checks -------------------------------------------------------------------------------------

#[test]
fn typing_goes_on_while_a_check_is_slow() {
    let (_root, path) = a_channel();
    let (mut h, checks) = held(&path);
    h.get_by_role_and_label(Role::ListItem, "S").click();
    h.step();
    h.step();
    let start = Instant::now();
    type_into(&mut h, "diffusion", "250");
    type_into(&mut h, "initial", "0.3");
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(value(&h, "/fields/0/diffusion"), json!(250));
    assert_eq!(value(&h, "/fields/0/initial"), json!(0.3));
    assert_eq!(checked(&h), None, "no check is done yet");
    wait(&mut h);
    assert_says(&h, "Checking");
    assert!(!says(&h, "No errors"), "that is not known yet");
    let last = checks.last();
    checks.let_go(last);
    until(&mut h, "the answer", |h| checked(h) == Some(last));
    h.step();
    assert_says(&h, "No errors");
}

#[test]
fn an_answer_for_an_older_revision_is_let_go() {
    let (_root, path) = a_channel();
    let (mut h, checks) = held(&path);
    let older = checks.last();
    h.state_mut().edit_study(set("/time/dt", json!(0)));
    h.step();
    let newer = checks.last();
    assert_eq!(newer.revision, older.revision + 1);
    checks.let_go(older);
    wait(&mut h);
    assert_eq!(checked(&h), None);
    checks.let_go(newer);
    until(&mut h, "the answer", |h| checked(h) == Some(newer));
}

#[test]
fn an_answer_for_older_facts_is_let_go() {
    let (_root, path) = a_channel();
    let (mut h, checks) = held(&path);
    let older = checks.last();
    std::fs::remove_file(path.with_file_name("cell.xml")).unwrap();
    h.event(egui::Event::WindowFocused(true));
    until(&mut h, "the facts read again", |h| {
        h.state().builder().unwrap().facts.model.is_none()
    });
    h.step();
    let newer = checks.last();
    assert_eq!(newer.revision, older.revision, "nothing was edited");
    assert!(newer.facts > older.facts);
    checks.let_go(older);
    wait(&mut h);
    assert_eq!(checked(&h), None);
    checks.let_go(newer);
    until(&mut h, "the answer", |h| checked(h) == Some(newer));
    h.step();
    assert_says(&h, "cell.xml is not there: choose the cell model again.");
}

#[test]
fn an_answer_for_another_study_is_let_go() {
    let (root, path) = a_channel();
    let other = root.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let other = channel(&other);
    let (mut h, checks) = held(&path);
    let first = checks.last();
    h.state_mut().open_study(other.clone());
    until(&mut h, "the other study", |h| {
        let builder = h.state().builder().unwrap();
        builder.place == Place::Disk(other.clone()) && builder.facts.model.is_some()
    });
    h.step();
    let second = checks.last();
    assert_eq!((first.revision, second.revision), (0, 0));
    checks.let_go(first);
    wait(&mut h);
    assert_eq!(checked(&h), None);
}

#[test]
fn the_facts_are_read_again_when_a_path_changes() {
    let (_root, path) = a_channel();
    let model = path.with_file_name("cell.xml");
    std::fs::copy(&model, path.with_file_name("cell-2.xml")).unwrap();
    let mut h = opened(&path);
    let at = At::new(Part::Study, "/cells/model");
    let fact = |h: &Window| {
        let facts = &h.state().builder().unwrap().facts;
        (facts.files.get(&at).cloned(), facts.model.is_some())
    };
    let read = h.state().builder().unwrap().facts_read;
    // an edit of something else reads nothing
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    assert_eq!(h.state().builder().unwrap().facts_read, read);
    h.state_mut()
        .edit_study(set("/cells/model", json!("cell-3.xml")));
    settle(&mut h);
    assert_eq!(fact(&h), (Some(FileFact::Missing), false));
    assert_says(&h, "cell-3.xml is not there");
    h.state_mut()
        .edit_study(set("/cells/model", json!("cell-2.xml")));
    settle(&mut h);
    assert_eq!(fact(&h), (Some(FileFact::Found), true));
    assert_says(&h, "No errors");
}

#[test]
fn a_message_leads_to_its_field() {
    let (_root, path) = changed_channel(|study| {
        study["fields"][1]["diffusion"] = json!(-1);
        study["perfusion"]
            .as_object_mut()
            .unwrap()
            .remove("viscosity");
    });
    let mut h = opened(&path);
    assert_says(&h, "2 errors");
    let of = |h: &Window, name: &str| {
        let row = h.get_by_role_and_label(Role::ListItem, name);
        row.accesskit_node().description().unwrap_or_default()
    };
    assert_eq!(of(&h, "P"), "1 error");
    assert_eq!(of(&h, "Perfusion"), "1 error");
    assert_eq!(of(&h, "S"), "");
    let row = |h: &Window, part: &str| {
        let rows: Vec<_> = h
            .query_all_by_role(Role::Button)
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| l.contains(part))
            .collect();
        assert_eq!(rows.len(), 1, "{part}: {rows:?}");
        rows[0].clone()
    };
    let message = row(&h, "Field P \u{203a} diffusion");
    click(&mut h, &message);
    settle(&mut h);
    let focused = h.get_by_role_and_label(Role::TextInput, "diffusion");
    assert!(focused.is_focused());
    assert_eq!(focused.value().as_deref(), Some("-1"));
    // to one that has no value yet as well, by the keyboard
    let message = row(&h, "Perfusion \u{203a} viscosity");
    h.get_by_role_and_label(Role::Button, &message).focus();
    h.step();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(
        h.state().builder().unwrap().selected,
        At::new(Part::Study, "/perfusion")
    );
    assert!(
        h.get_by_role_and_label(Role::TextInput, "viscosity")
            .is_focused()
    );
}

#[test]
fn more_errors_than_are_listed_are_counted() {
    let (_root, path) = changed_channel(|study| {
        study["time"]["outputs"] = json!(vec!["x"; 300]);
    });
    let h = opened(&path);
    let errors = h.state().builder().unwrap().errors();
    assert!(errors.is_some_and(|n| n >= 300), "{errors:?}");
    assert_says(&h, &format!("{} errors", errors.unwrap()));
    assert_says(&h, "not all are listed");
}

// --- saving -------------------------------------------------------------------------------------

#[test]
fn a_study_is_saved_with_the_one_change_made() {
    let (_root, path) = a_channel();
    let scene = path.with_file_name("scene.json");
    let (before, scene_before) = (json_of(&path), std::fs::read(&scene).unwrap());
    let mut h = opened(&path);
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    click(&mut h, "Save");
    until_said(&mut h, "Saved.");
    settle(&mut h);
    assert!(!unsaved(&h));
    let mut after = json_of(&path);
    assert_eq!(after["time"]["dt"], json!(0.5));
    after["time"]["dt"] = before["time"]["dt"].clone();
    assert_eq!(after, before);
    assert_eq!(std::fs::read(&scene).unwrap(), scene_before);
    // an edit after it is saved over what was saved
    h.state_mut().edit_study(set("/time/dt", json!(0.25)));
    save(&mut h);
    assert!(!unsaved(&h));
    assert_eq!(json_of(&path), before);
}

#[test]
fn saving_with_errors_says_how_many() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    h.state_mut().edit_study(set("/time/dt", json!(0)));
    h.state_mut()
        .edit_study(set("/fields/0/diffusion", json!(-1)));
    // (saved before the check of the last edit is done)
    save_keys(&mut h);
    until_said(
        &mut h,
        "Saved with 2 errors: it cannot run until they are gone.",
    );
    assert_eq!(json_of(&path)["time"]["dt"], json!(0));
    h.state_mut().edit_study(set("/time/dt", json!(1)));
    save_keys(&mut h);
    until_said(
        &mut h,
        "Saved with 1 error: it cannot run until it is gone.",
    );
}

#[test]
fn a_file_changed_on_disk_is_not_overwritten_without_asking() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let theirs = study::study().replace("0.25", "0.125");
    std::fs::write(&path, &theirs).unwrap();
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    save(&mut h);
    assert_says(&h, "study.json was changed by another program");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    h.key_press(Key::Escape);
    settle(&mut h);
    assert!(!says(&h, "another program") && unsaved(&h));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), theirs);
    // with the user's word
    save(&mut h);
    click(&mut h, "Replace");
    settle(&mut h);
    assert!(!unsaved(&h));
    assert_eq!(json_of(&path)["time"]["dt"], json!(0.5));
}

#[test]
fn a_scene_named_anew_is_saved_there_and_replaces_none_without_asking() {
    let (_root, path) = a_channel();
    let of = |name: &str| path.with_file_name(name);
    let scene = std::fs::read(of("scene.json")).unwrap();
    std::fs::write(of("other.json"), "another scene").unwrap();
    let mut h = opened(&path);
    // to a name that is free
    h.state_mut().edit_study(set("/scene", json!("wide.json")));
    settle(&mut h);
    assert_says(&h, "No errors");
    save(&mut h);
    assert!(!unsaved(&h));
    assert_eq!(std::fs::read(of("wide.json")).unwrap(), scene);
    assert_eq!(std::fs::read(of("scene.json")).unwrap(), scene);
    // to one that is taken: what was read of the first says nothing of it
    h.state_mut().edit_study(set("/scene", json!("other.json")));
    save(&mut h);
    assert_says(&h, "other.json is there already");
    click(&mut h, "Cancel");
    settle(&mut h);
    assert!(unsaved(&h));
    assert_eq!(std::fs::read(of("other.json")).unwrap(), b"another scene");
    assert_eq!(json_of(&path)["scene"], json!("wide.json"));
    save(&mut h);
    click(&mut h, "Replace");
    settle(&mut h);
    assert_eq!(std::fs::read(of("other.json")).unwrap(), scene);
    assert_eq!(json_of(&path)["scene"], json!("other.json"));
    // a study that names no scene has no place for it
    h.state_mut().edit_study(set("/scene", json!("")));
    save_keys(&mut h);
    until_said(&mut h, "The study names no scene");
    assert!(unsaved(&h));
    assert_eq!(json_of(&path)["scene"], json!("other.json"));
}

#[test]
fn a_failed_save_keeps_the_study_unsaved() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let mut rights = std::fs::metadata(&path).unwrap().permissions();
    rights.set_readonly(true);
    std::fs::set_permissions(&path, rights).unwrap();
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    save_keys(&mut h);
    until_said(&mut h, "The study is not saved");
    assert_says(&h, "study.json: it is read only");
    assert!(unsaved(&h));
    assert_eq!(value(&h, "/time/dt"), json!(0.5));
}

#[test]
fn a_study_with_unknown_fields_cannot_be_saved() {
    let (_root, path) = changed_channel(|study| study["time"]["speed"] = json!(2));
    let before = std::fs::read(&path).unwrap();
    let mut h = opened(&path);
    assert_says(&h, "This study is read only");
    assert_says(&h, "/time/speed of the study");
    assert!(!button(&h, "Save"));
    assert!(!button(&h, "Add bile"));
    select(&mut h, "Cells");
    assert!(!button(&h, "Remove cells"));
    save(&mut h);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.step();
    h.event(egui::Event::Text("build".into()));
    settle(&mut h);
    assert_says(&h, "Open a study");
    assert!(!says(&h, "Save as"));
}

#[test]
fn a_new_study_asks_for_its_folder_at_its_first_save() {
    let root = tempfile::tempdir().unwrap();
    let (taken, free) = (root.path().join("taken"), root.path().join("free"));
    std::fs::create_dir(&taken).unwrap();
    std::fs::create_dir(&free).unwrap();
    std::fs::write(taken.join("study.json"), "theirs").unwrap();
    let pick = picks(&[&taken, &free]);
    let mut h = harness([1280.0, 800.0], move |cc| {
        let app = StudioApp::launch(cc, None, None).expect("the window opens");
        app.with_folder_picker(Box::new(pick))
    });
    settle(&mut h);
    click(&mut h, "New study");
    settle(&mut h);
    assert_says(&h, "No errors");
    // a folder with a study in it: that one is not replaced
    save(&mut h);
    assert_says(&h, "study.json is there already");
    click(&mut h, "Cancel");
    settle(&mut h);
    assert_eq!(h.state().builder().unwrap().place, Place::New);
    assert!(!taken.join("scene.json").exists());
    save(&mut h);
    let path = free.join("study.json");
    assert_eq!(
        h.state().builder().unwrap().place,
        Place::Disk(path.clone())
    );
    assert!(!unsaved(&h));
    assert_eq!(json_of(&path)["scene"], json!("scene.json"));
    assert_eq!(json_of(&free.join("scene.json"))["dimension"], json!(3));
    // the next goes there without a question, and one without a folder is given up
    h.state_mut().edit_study(set("/time/dt", json!(2)));
    save(&mut h);
    assert_eq!(json_of(&path)["time"]["dt"], json!(2));
}

#[test]
fn a_study_is_saved_as_another_in_another_folder() {
    let (root, path) = a_channel();
    let before = std::fs::read(&path).unwrap();
    let copy = root.path().join("copy");
    std::fs::create_dir(&copy).unwrap();
    let pick = picks(&[&copy]);
    let given = path.display().to_string();
    let mut h = harness([1280.0, 800.0], move |cc| {
        let app = StudioApp::launch(cc, Some(&given), None).expect("the window opens");
        app.with_folder_picker(Box::new(pick))
    });
    settle(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.step();
    h.event(egui::Event::Text("save as".into()));
    h.step();
    h.key_press(Key::Enter);
    h.step();
    settle(&mut h);
    let there = copy.join("study.json");
    assert_eq!(
        h.state().builder().unwrap().place,
        Place::Disk(there.clone())
    );
    assert_eq!(std::fs::read(&there).unwrap(), before);
    assert!(copy.join("scene.json").exists());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // its paths stay as they are written, so its cell model is missed there
    assert_says(&h, "cell.xml is not there");
}

// --- leaving ------------------------------------------------------------------------------------

#[test]
fn a_study_with_unsaved_changes_is_not_left_without_asking() {
    let (root, path) = a_channel();
    let other = root.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let other = channel(&other);
    let mut h = opened(&path);
    let edit = |h: &mut Window, dt: f64| {
        h.state_mut().edit_study(set("/time/dt", json!(dt)));
        settle(h);
        h.state_mut().open_study(other.clone());
        settle(h);
        assert_says(h, "Save the changes to channel?");
    };
    let place = |h: &Window| h.state().builder().unwrap().place.clone();
    edit(&mut h, 0.5);
    click(&mut h, "Cancel");
    settle(&mut h);
    assert_eq!(place(&h), Place::Disk(path.clone()));
    assert_eq!(value(&h, "/time/dt"), json!(0.5));
    // saved, then left: the keyboard is in the question, wherever it was before
    select(&mut h, "Cells");
    type_into(&mut h, "rtol", "0.001");
    edit(&mut h, 0.125);
    h.key_press(Key::Enter);
    h.step();
    settle(&mut h);
    assert_eq!(place(&h), Place::Disk(other.clone()));
    assert_eq!(json_of(&path)["time"]["dt"], json!(0.125));
    // given up
    h.state_mut().edit_study(set("/time/dt", json!(3)));
    h.state_mut().open_study(path.clone());
    settle(&mut h);
    click(&mut h, "Discard");
    settle(&mut h);
    assert_eq!(place(&h), Place::Disk(path.clone()));
    assert_eq!(json_of(&other)["time"]["dt"], json!(0.25));
}

#[test]
fn what_is_edited_while_the_study_is_saved_is_asked_about_again() {
    let (root, path) = a_channel();
    let other = root.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let other = channel(&other);
    let mut h = opened(&path);
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    h.state_mut().open_study(other.clone());
    settle(&mut h);
    // saved, to be left then; before the save is taken in there is another edit
    h.key_press(Key::Enter);
    h.step();
    h.state_mut().edit_study(set("/time/dt", json!(0.125)));
    settle(&mut h);
    let place = h.state().builder().unwrap().place.clone();
    assert_eq!(place, Place::Disk(path.clone()), "the edit is lost");
    assert_eq!(value(&h, "/time/dt"), json!(0.125));
    assert_eq!(json_of(&path)["time"]["dt"], json!(0.5));
    assert_says(&h, "Save the changes to channel?");
}

#[test]
fn the_window_is_not_closed_over_unsaved_changes() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let close = |h: &mut Window| -> Vec<egui::ViewportCommand> {
        let root = egui::ViewportId::ROOT;
        let events = &mut h.input_mut().viewports.get_mut(&root).unwrap().events;
        events.push(egui::ViewportEvent::Close);
        h.step();
        let root = &h.output().viewport_output[&root];
        root.commands.clone()
    };
    assert!(close(&mut h).is_empty(), "nothing holds it");
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    h.step();
    assert_eq!(close(&mut h), [egui::ViewportCommand::CancelClose]);
    h.input_mut()
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .clear();
    settle(&mut h);
    assert_says(&h, "Save the changes to channel?");
    h.get_by_role_and_label(Role::Button, "Discard").click();
    let mut commands = Vec::new();
    for _ in 0..4 {
        h.step();
        commands.extend(
            h.output().viewport_output[&egui::ViewportId::ROOT]
                .commands
                .clone(),
        );
    }
    assert!(commands.contains(&egui::ViewportCommand::Close));
    assert!(close(&mut h).is_empty(), "it is given up");
}

#[test]
fn view_goes_back_to_the_store_with_the_study_kept() {
    let (_root, path) = a_channel();
    let mut h = harness([1440.0, 900.0], |cc| {
        StudioApp::new(cc, Dataset::synthetic(32, 1, 2)).expect("the window")
    });
    settle(&mut h);
    assert!(h.query_by_role_and_label(Role::Tab, "Build").is_none());
    h.state_mut().open_study(path);
    settle(&mut h);
    assert!(h.state().building());
    // the store's views stay in sight, beside the outline
    assert!(h.state().panel_chrome(0).is_some());
    h.get_by_role_and_label(Role::ListItem, "Perfusion");
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "View").click();
    settle(&mut h);
    assert!(!h.state().building());
    assert!(
        h.query_by_role_and_label(Role::ListItem, "Perfusion")
            .is_none()
    );
    // (undo is Build mode's: what is not in sight is not changed)
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "Build").click();
    settle(&mut h);
    assert!(h.state().building() && unsaved(&h));
    assert_eq!(value(&h, "/time/dt"), json!(0.5));
}

// --- the keyboard, and small windows ------------------------------------------------------------

#[test]
fn the_outline_is_used_by_the_keyboard() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    h.get_by_role_and_label(Role::ListItem, "Scene").focus();
    h.step();
    h.key_press(Key::ArrowDown);
    h.step();
    h.step();
    assert!(
        h.get_by_role_and_label(Role::ListItem, "Fields")
            .is_focused()
    );
    h.key_press(Key::ArrowDown);
    h.step();
    h.step();
    h.key_press(Key::Enter);
    settle(&mut h);
    assert_eq!(
        h.state().builder().unwrap().selected,
        At::new(Part::Study, "/fields/0")
    );
    // Escape leaves a field and keeps what was typed
    type_into(&mut h, "diffusion", "7");
    h.key_press(Key::Escape);
    settle(&mut h);
    assert_eq!(value(&h, "/fields/0/diffusion"), json!(7));
    assert!(
        !h.get_by_role_and_label(Role::TextInput, "diffusion")
            .is_focused()
    );
}

#[test]
fn on_a_phone_the_parts_are_tabs() {
    let (_root, path) = changed_channel(|study| study["time"]["dt"] = json!(0));
    let mut h = opened_sized(&path, [390.0, 760.0]);
    let tab = |h: &mut Window, name: &str| {
        h.get_by_role_and_label(Role::Tab, name).click();
        settle(h);
    };
    h.get_by_role_and_label(Role::ListItem, "Cells");
    // a row leads to its form, a message to its field
    select(&mut h, "S");
    assert_eq!(field(&h, "id"), "S");
    assert!(h.query_by_role_and_label(Role::ListItem, "Cells").is_none());
    tab(&mut h, "Messages (1)");
    let message = h
        .query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.contains("Time \u{203a} dt"));
    click(&mut h, &message.expect("the message"));
    settle(&mut h);
    assert!(h.get_by_role_and_label(Role::TextInput, "dt").is_focused());
    tab(&mut h, "Outline");
    h.get_by_role_and_label(Role::ListItem, "Cells");
    // nothing reaches beyond the window
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(390.0, 760.0));
    for name in ["Undo", "Redo", "Save"] {
        let rect = h.get_by_role_and_label(Role::Button, name).rect();
        assert!(window.contains_rect(rect), "{name}: {rect:?}");
    }
}

#[test]
fn the_messages_are_walked_through_by_the_arrows() {
    let (_root, path) = changed_channel(|study| {
        study["fields"][1]["diffusion"] = json!(-1);
        study["fields"][0]["diffusion"] = json!(-1);
    });
    let mut h = opened(&path);
    let focused = |h: &Window| {
        let rows = h.query_all_by_role(Role::Button);
        let mut rows = rows.filter(|n| n.is_focused());
        rows.next().and_then(|n| n.accesskit_node().label())
    };
    let first = h
        .query_all_by_role(Role::Button)
        .find(|n| {
            let label = n.accesskit_node().label();
            label.is_some_and(|l| l.starts_with("Error, Field S"))
        })
        .expect("the message");
    first.focus();
    h.step();
    h.key_press(Key::ArrowDown);
    h.step();
    h.step();
    assert!(focused(&h).unwrap().starts_with("Error, Field P"));
    h.key_press(Key::ArrowUp);
    h.step();
    h.step();
    assert!(focused(&h).unwrap().starts_with("Error, Field S"));
}

#[test]
fn a_picture_of_a_study_that_does_not_open_is_given_up() {
    let root = tempfile::tempdir().unwrap();
    let picture = root.path().join("picture.png");
    let (gone, to) = (root.path().join("gone.json"), picture.clone());
    let mut h = harness([1280.0, 800.0], move |cc| {
        let address = gone.display().to_string();
        let app = StudioApp::launch(cc, Some(&address), None).expect("the window opens");
        app.screenshot_when_settled(to)
    });
    until(&mut h, "the reason", |h| h.state().gave_up().is_some());
    let why = h.state().gave_up().unwrap();
    assert!(why.contains("There is no file"), "{why}");
    wait(&mut h);
    assert!(!picture.exists());
}

// --- pictures -----------------------------------------------------------------------------------

fn snapshot(h: &mut Window, results: &mut SnapshotResults, name: &str) {
    h.event(egui::Event::PointerGone);
    settle(h);
    results.add(common::window_snapshot(h, name));
}

/// The pictures compared (not on a machine which renders them otherwise).
fn compare(results: SnapshotResults) {
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

#[test]
fn the_channel_in_both_themes() {
    let (_root, path) = a_channel();
    let mut results = SnapshotResults::new();
    let mut h = opened(&path);
    select(&mut h, "S");
    snapshot(&mut h, &mut results, "builder_channel_dark");
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "builder_channel_light");
    compare(results);
}

#[test]
fn a_study_with_errors_in_pictures() {
    let (_root, path) = changed_channel(|study| {
        study["fields"][1]["diffusion"] = json!(-1);
        study["fields"][0]["boundaries"][0]["tag"] = json!("inlet");
        study["cells"]["species"][1]["species"] = json!("P_ext");
        study["time"].as_object_mut().unwrap().remove("dt");
    });
    let mut results = SnapshotResults::new();
    let mut h = opened(&path);
    select(&mut h, "P");
    snapshot(&mut h, &mut results, "builder_messages");
    h.set_size(vec2(390.0, 760.0));
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "Messages (4)").click();
    snapshot(&mut h, &mut results, "builder_phone");
    compare(results);
}

#[test]
fn a_small_window_a_read_only_study_and_a_store_in_pictures() {
    let mut results = SnapshotResults::new();
    // many fields with long names, over the store open
    let (_root, path) = changed_channel(|study| {
        let field = study["fields"][0].clone();
        let fields = study["fields"].as_array_mut().unwrap();
        for i in 0..24 {
            let mut field = field.clone();
            field["id"] = json!(format!("metabolite_{i}_of_the_glucose_pathway"));
            fields.push(field);
        }
    });
    let mut h = harness([900.0, 600.0], |cc| {
        StudioApp::new(cc, Dataset::synthetic(64, 1, 3)).expect("the window")
    });
    settle(&mut h);
    h.state_mut().open_study(path);
    settle(&mut h);
    select(&mut h, "metabolite_1_of_the_glucose_pathway");
    snapshot(&mut h, &mut results, "builder_small_window");
    let (_root, path) = changed_channel(|study| {
        study["time"]["speed"] = json!(2);
        study["fields"][0]["charge"] = json!(-1);
    });
    h.state_mut().set_light();
    h.state_mut().open_study(path);
    settle(&mut h);
    select(&mut h, "S");
    snapshot(&mut h, &mut results, "builder_read_only");
    compare(results);
}

#[test]
fn the_question_before_a_study_is_left_in_a_picture() {
    let (_root, path) = a_channel();
    let mut results = SnapshotResults::new();
    let mut h = opened_sized(&path, [900.0, 600.0]);
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    h.state_mut().open_study(path);
    snapshot(&mut h, &mut results, "builder_unsaved");
    compare(results);
}

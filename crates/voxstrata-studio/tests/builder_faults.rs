//! Build mode where something is slow, large, broken or in the way: nothing the user did is lost,
//! no other file is changed without their word, and the window goes on.

#[path = "common/build.rs"]
mod build;
mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use build::*;
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use study::channel;
use voxstrata_data::BoxFuture;
use voxstrata_doc::builder::check::{Checked, Checker};
use voxstrata_doc::builder::facts::{Facts, FileFact};
use voxstrata_doc::builder::{SideFile, StudyDoc};
use voxstrata_doc::command::{At, Part};
use voxstrata_studio::StudioApp;
use voxstrata_studio::builder::Place;
use voxstrata_studio::builder::checks::{CheckId, Checks, ThreadChecks};
use voxstrata_studio::builder::files::{self, Files, SaveError};

/// The disk, with what a test does to it.
#[derive(Default)]
struct Tampered {
    /// Holds the next open until it is told to go on.
    hold: Mutex<Option<mpsc::Receiver<()>>>,
    /// Panics at the next save.
    panics: AtomicBool,
    /// Panics at the next look at the side files.
    look_panics: AtomicBool,
    /// Writes the first file of the next save, then fails.
    half: AtomicBool,
}

type Saved = BoxFuture<'static, Result<(), SaveError>>;

impl Files for Tampered {
    fn open(&self, path: PathBuf) -> BoxFuture<'static, Result<StudyDoc, String>> {
        let hold = self.hold.lock().unwrap().take();
        Box::pin(async move {
            if let Some(hold) = hold {
                let _ = hold.recv();
            }
            files::open(path).await
        })
    }

    fn save(&self, files: Vec<(PathBuf, Vec<u8>)>, read: Vec<Vec<u8>>) -> Saved {
        let panics = self.panics.swap(false, Ordering::SeqCst);
        let half = self.half.swap(false, Ordering::SeqCst);
        Box::pin(async move {
            assert!(!panics, "the disk is upside down");
            if half {
                let first = files[0].0.clone();
                files::save(files[..1].to_vec(), read[..1].to_vec()).await?;
                return Err(SaveError::Failed {
                    path: files[1].0.clone(),
                    why: "the disk is gone".into(),
                    written: vec![first],
                });
            }
            files::save(files, read).await
        })
    }

    fn facts(&self, files: Vec<(SideFile, PathBuf)>) -> BoxFuture<'static, Facts> {
        let panics = self.look_panics.swap(false, Ordering::SeqCst);
        Box::pin(async move {
            assert!(!panics, "the disk is upside down");
            files::facts(files).await
        })
    }
}

fn tampered(path: &Path) -> (Window, Arc<Tampered>) {
    let disk = Arc::new(Tampered::default());
    let (given, path) = (disk.clone(), path.display().to_string());
    let mut h = harness([1440.0, 900.0], move |cc| {
        let app = StudioApp::start(cc, None).expect("the window opens");
        let mut app = app.with_files(given);
        app.open_study(path.into());
        app
    });
    settle(&mut h);
    (h, disk)
}

/// The window of `path` whose folders are chosen from `folders`.
fn choosing(path: Option<&Path>, folders: &[&Path]) -> Window {
    let pick = picks(folders);
    let path = path.map(|p| p.display().to_string());
    let mut h = harness([1280.0, 800.0], move |cc| {
        let app = StudioApp::launch(cc, path.as_deref(), None).expect("the window opens");
        app.with_folder_picker(Box::new(pick))
    });
    settle(&mut h);
    h
}

fn place(h: &Window) -> Place {
    h.state().builder().expect("a study is open").place.clone()
}

fn other_channel(root: &Path) -> PathBuf {
    let other = root.join("other");
    std::fs::create_dir(&other).unwrap();
    channel(&other)
}

fn set_scene(pointer: &str, value: Value) -> voxstrata_doc::command::Command {
    let mut command = set(pointer, value.clone());
    command.edits = vec![voxstrata_doc::command::Edit::Set {
        at: At::new(Part::Scene, pointer),
        value,
    }];
    command
}

// --- what the user did is not lost --------------------------------------------------------------

#[test]
fn what_is_edited_while_another_study_is_read_is_asked_about() {
    let (root, path) = a_channel();
    let other = other_channel(root.path());
    let (mut h, disk) = tampered(&path);
    let hold = || {
        let (go, held) = mpsc::channel();
        *disk.hold.lock().unwrap() = Some(held);
        go
    };
    let go = hold();
    h.state_mut().open_study(other.clone());
    wait(&mut h);
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    wait(&mut h);
    go.send(()).unwrap();
    until_said(&mut h, "Save the changes to channel?");
    assert_eq!(place(&h), Place::Disk(path.clone()));
    // cancelled: the study stays as it is, and the other is let go
    click(&mut h, "Cancel");
    settle(&mut h);
    assert_eq!(place(&h), Place::Disk(path.clone()));
    assert_eq!(value(&h, "/time/dt"), json!(0.5));
    // discarded once is enough: it is not asked again when the other is read
    let go = hold();
    h.state_mut().open_study(other.clone());
    until_said(&mut h, "Save the changes to channel?");
    click(&mut h, "Discard");
    wait(&mut h);
    go.send(()).unwrap();
    settle(&mut h);
    assert_eq!(place(&h), Place::Disk(other.clone()));
    // but what is edited after that is asked about, and saved with its word
    let go = hold();
    h.state_mut().open_study(path.clone());
    wait(&mut h);
    h.state_mut().edit_study(set("/time/dt", json!(0.125)));
    go.send(()).unwrap();
    until_said(&mut h, "Save the changes to channel?");
    h.key_press(Key::Enter);
    h.step();
    settle(&mut h);
    assert_eq!(place(&h), Place::Disk(path));
    assert_eq!(json_of(&other)["time"]["dt"], json!(0.125));
}

/// "Save as" of a study whose scene both studies then use, and a plain save after it.
fn shared_scene(scene_is: impl Fn(&Path) -> String) {
    let (root, path) = a_channel();
    let scene = path.with_file_name("scene.json");
    let mut value = json_of(&path);
    value["scene"] = json!(scene_is(&scene));
    std::fs::write(&path, value.to_string()).unwrap();
    let before = std::fs::read(&scene).unwrap();
    let copy = root.path().join("copy");
    std::fs::create_dir(&copy).unwrap();
    let mut h = choosing(Some(&path), &[&copy, &copy]);
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(50)));
    settle(&mut h);
    palette(&mut h, "save as");
    settle(&mut h);
    assert_says(&h, "both studies use it");
    assert_eq!(std::fs::read(&scene).unwrap(), before);
    click(&mut h, "Cancel");
    settle(&mut h);
    assert_eq!(place(&h), Place::Disk(path.clone()));
    assert!(unsaved(&h));
    assert_eq!(std::fs::read(&scene).unwrap(), before);
    assert!(!copy.join("study.json").exists());
    // an unchanged scene is shared without a question, until it is changed
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    settle(&mut h);
    palette(&mut h, "save as");
    settle(&mut h);
    let there = copy.join("study.json");
    assert_eq!(place(&h), Place::Disk(there));
    assert!(!says(&h, "both studies use it"));
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(50)));
    save(&mut h);
    assert_says(&h, "both studies use it");
    assert_eq!(std::fs::read(&scene).unwrap(), before);
    // with the user's word
    click(&mut h, "Replace");
    settle(&mut h);
    assert!(!unsaved(&h));
    assert_eq!(json_of(&scene)["mesh"]["voxel_um"], json!(50));
}

#[test]
fn a_scene_named_by_its_whole_path_is_not_changed_for_the_original_unasked() {
    shared_scene(|scene| scene.display().to_string());
}

#[test]
fn a_scene_both_studies_lead_to_is_not_changed_for_the_original_unasked() {
    shared_scene(|_| "../channel/scene.json".into());
}

#[test]
fn a_scene_studio_wrote_in_a_failed_save_is_no_other_programs() {
    let (_root, path) = a_channel();
    let (mut h, disk) = tampered(&path);
    let scene = path.with_file_name("scene.json");
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(50)));
    settle(&mut h);
    disk.half.store(true, Ordering::SeqCst);
    save_keys(&mut h);
    until_said(&mut h, "The study is not saved");
    assert_says(
        &h,
        "study.json: the disk is gone. scene.json is written already",
    );
    assert!(unsaved(&h));
    assert_eq!(json_of(&scene)["mesh"]["voxel_um"], json!(50));
    // edited on, and saved: it is Studio's own file
    h.state_mut()
        .edit_study(set_scene("/mesh/voxel_um", json!(25)));
    save(&mut h);
    assert!(!says(&h, "another program"), "{:#?}", words(&h));
    assert!(!unsaved(&h));
    assert_eq!(json_of(&scene)["mesh"]["voxel_um"], json!(25));
    assert_eq!(json_of(&path)["time"]["dt"], json!(0.5));
}

#[test]
fn a_new_study_without_a_folder_is_not_saved_and_not_left() {
    let (root, path) = a_channel();
    let folder = root.path().join("free");
    std::fs::create_dir(&folder).unwrap();
    // (the picker gives none first)
    let pick = {
        let first = AtomicBool::new(true);
        let folder = folder.clone();
        move |_: Option<PathBuf>| -> BoxFuture<'static, Option<PathBuf>> {
            let none = first.swap(false, Ordering::SeqCst);
            Box::pin(std::future::ready((!none).then(|| folder.clone())))
        }
    };
    let mut h = harness([1280.0, 800.0], move |cc| {
        let app = StudioApp::launch(cc, None, None).expect("the window opens");
        app.with_folder_picker(Box::new(pick))
    });
    settle(&mut h);
    click(&mut h, "New study");
    h.state_mut().edit_study(set("/time/dt", json!(2)));
    settle(&mut h);
    h.state_mut().open_study(path);
    settle(&mut h);
    h.key_press(Key::Enter);
    h.step();
    settle(&mut h);
    assert_eq!(place(&h), Place::New);
    assert!(unsaved(&h));
    // a later save saves, and leaves nothing
    save(&mut h);
    assert_eq!(place(&h), Place::Disk(folder.join("study.json")));
}

/// A picker that waits until the test gives it a folder.
type Waiting = Box<dyn Fn(Option<PathBuf>) -> BoxFuture<'static, Option<PathBuf>>>;

fn waiting_picker() -> (Waiting, mpsc::Sender<PathBuf>) {
    let (give, given) = mpsc::channel();
    let given = Mutex::new(Some(given));
    let pick = move |_| -> BoxFuture<'static, Option<PathBuf>> {
        let given: Option<mpsc::Receiver<PathBuf>> = given.lock().unwrap().take();
        Box::pin(async move { given.and_then(|given| given.recv().ok()) })
    };
    (Box::new(pick), give)
}

#[test]
fn a_save_while_a_folder_is_being_chosen_says_so_and_leaves_nothing_behind() {
    let (root, path) = a_channel();
    let (pick, give) = waiting_picker();
    let folder = root.path().join("free");
    std::fs::create_dir(&folder).unwrap();
    let mut h = harness([1280.0, 800.0], move |cc| {
        let app = StudioApp::launch(cc, None, None).expect("the window opens");
        app.with_folder_picker(pick)
    });
    settle(&mut h);
    click(&mut h, "New study");
    h.state_mut().edit_study(set("/time/dt", json!(2)));
    h.step();
    save_keys(&mut h);
    // left with Save while the dialog is open
    h.state_mut().open_study(path);
    until_said(&mut h, "Save the changes to New study?");
    h.key_press(Key::Enter);
    h.step();
    until_said(&mut h, "a folder is being chosen already");
    give.send(folder.clone()).unwrap();
    until(&mut h, "the save", |h| place(h) != Place::New);
    settle(&mut h);
    assert_eq!(place(&h), Place::Disk(folder.join("study.json")));
}

#[test]
fn a_folder_goes_to_the_study_it_was_chosen_for() {
    let (root, path) = a_channel();
    let (pick, give) = waiting_picker();
    let folder = root.path().join("free");
    std::fs::create_dir(&folder).unwrap();
    let mut h = harness([1280.0, 800.0], move |cc| {
        let app = StudioApp::launch(cc, None, None).expect("the window opens");
        app.with_folder_picker(pick)
    });
    settle(&mut h);
    click(&mut h, "New study");
    h.step();
    save_keys(&mut h);
    // (a new study that was not touched is left without a question)
    h.state_mut().open_study(path.clone());
    until(&mut h, "the other", |h| {
        place(h) == Place::Disk(path.clone())
    });
    give.send(folder.clone()).unwrap();
    until_said(&mut h, "is not open any more");
    settle(&mut h);
    assert_eq!(place(&h), Place::Disk(path));
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
}

// --- files of any kind and size -----------------------------------------------------------------

fn sparse(path: &Path, size: u64) {
    std::fs::File::create(path).unwrap().set_len(size).unwrap();
}

/// What stands where a file is expected, and what is said of it.
fn odd_files(root: &Path, limit: u64) -> Vec<(PathBuf, String)> {
    let large = root.join("large");
    sparse(&large, limit + 1);
    let folder = root.join("folder");
    std::fs::create_dir(&folder).unwrap();
    let mut odd = vec![
        (large, format!("larger than {} MiB", limit >> 20)),
        (folder, "a folder".to_owned()),
    ];
    if cfg!(unix) {
        let pipe = root.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        odd.push((pipe, "a pipe or a device".into()));
        odd.push(("/dev/zero".into(), "a pipe or a device".into()));
    }
    odd
}

#[test]
fn a_cell_model_of_any_kind_is_refused_and_the_next_is_read() {
    let (root, path) = a_channel();
    let mut h = opened(&path);
    let at = At::new(Part::Study, "/cells/model");
    for (odd, why) in odd_files(root.path(), files::MAX_MODEL) {
        h.state_mut()
            .edit_study(set("/cells/model", json!(odd.display().to_string())));
        until(&mut h, &why, |h| {
            let facts = &h.state().builder().unwrap().facts;
            matches!(&facts.files[&at], FileFact::Unreadable(told) if told.contains(&why))
        });
        settle(&mut h);
        h.state_mut()
            .edit_study(set("/cells/model", json!("cell.xml")));
        settle(&mut h);
        assert!(h.state().builder().unwrap().facts.model.is_some());
    }
}

#[test]
fn a_study_or_a_scene_of_any_kind_is_refused_and_the_start_goes_on() {
    let (root, path) = a_channel();
    let mut h = harness([1280.0, 800.0], |cc| {
        StudioApp::launch(cc, None, None).expect("the window opens")
    });
    settle(&mut h);
    let failed = |h: &mut Window, path: &Path, why: &str| {
        h.state_mut().open_study(path.to_owned());
        until(h, why, |h| h.state().opening_failed().is_some());
        settle(h);
        assert_says(h, why);
        assert!(
            !h.get_by_role_and_label(Role::Button, "Open study")
                .accesskit_node()
                .is_disabled()
        );
    };
    for (odd, why) in odd_files(root.path(), files::MAX_STUDY) {
        failed(&mut h, &odd, &why);
        let mut value = json_of(&path);
        value["scene"] = json!(odd.display().to_string());
        let of_odd = path.with_file_name("odd.json");
        std::fs::write(&of_odd, value.to_string()).unwrap();
        failed(&mut h, &of_odd, &why);
    }
    h.state_mut().open_study(path);
    settle(&mut h);
    assert!(h.state().building());
}

#[test]
fn a_study_is_not_saved_over_what_is_no_file() {
    let (root, path) = a_channel();
    let mut h = opened(&path);
    for (odd, why) in odd_files(root.path(), files::MAX_SCENE) {
        h.state_mut()
            .edit_study(set("/scene", json!(odd.display().to_string())));
        save_keys(&mut h);
        until_said(&mut h, &why);
        settle(&mut h);
        assert!(unsaved(&h));
    }
}

// --- a fault of Studio's own --------------------------------------------------------------------

#[test]
fn a_check_that_panics_is_told_and_checks_go_on() {
    let (_root, path) = a_channel();
    let panics = Arc::new(AtomicBool::new(true));
    let (given, path) = (panics.clone(), path.display().to_string());
    let mut h = harness([1440.0, 900.0], move |cc| {
        let check = move |checker: &Checker, study: &Value, scene: &Value, facts: &Facts| {
            assert!(!given.load(Ordering::SeqCst), "the check fell over");
            checker.check(study, scene, facts)
        };
        let checks = ThreadChecks::with(cc.egui_ctx.clone(), Arc::new(check));
        let app = StudioApp::launch(cc, Some(&path), None).expect("the window opens");
        app.with_checks(Box::new(checks))
    });
    until_said(&mut h, "1 error");
    settle(&mut h);
    open_messages(&mut h);
    assert_says(&h, "The check failed: the check fell over");
    panics.store(false, Ordering::SeqCst);
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    assert_says(&h, "No errors");
}

#[test]
fn a_save_that_panics_is_told_and_save_comes_back() {
    let (_root, path) = a_channel();
    let (mut h, disk) = tampered(&path);
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    disk.panics.store(true, Ordering::SeqCst);
    save_keys(&mut h);
    until_said(&mut h, "The study is not saved");
    assert_says(&h, "the disk is upside down");
    assert!(unsaved(&h));
    save(&mut h);
    assert!(!unsaved(&h));
    assert_eq!(json_of(&path)["time"]["dt"], json!(0.5));
}

#[test]
fn a_look_at_the_files_that_panics_is_told_and_the_next_is_done() {
    let (_root, path) = a_channel();
    let (mut h, disk) = tampered(&path);
    let at = At::new(Part::Study, "/cells/model");
    disk.look_panics.store(true, Ordering::SeqCst);
    h.state_mut()
        .edit_study(set("/cells/model", json!("./cell.xml")));
    until(&mut h, "the fault", |h| {
        let facts = &h.state().builder().unwrap().facts;
        matches!(&facts.files[&at], FileFact::Unreadable(why) if why.contains("upside down"))
    });
    settle(&mut h);
    h.state_mut()
        .edit_study(set("/cells/model", json!("cell.xml")));
    settle(&mut h);
    assert!(h.state().builder().unwrap().facts.model.is_some());
}

// --- messages where they belong -----------------------------------------------------------------

#[test]
fn a_message_never_marks_the_field_that_moved_into_its_place() {
    let (_root, path) = changed_channel(|study| {
        study["fields"][0]["diffusion"] = json!(-1);
        study["time"]["dt"] = json!(0);
    });
    let (mut h, checks) = held(&path);
    let last = checks.last();
    checks.let_go(last);
    until(&mut h, "the answer", |h| checked(h) == Some(last));
    select_now(&mut h, "S");
    open_now(&mut h);
    assert_eq!(counted(&h, "S"), "1 error");
    let told = "It must be more than 0, not -1.";
    assert_says(&h, told);
    h.state_mut().edit_study(remove("/fields/0"));
    select_now(&mut h, "P");
    // P stands where S stood; no word of S is said of it, in the outline, the form or the list
    assert_eq!(counted(&h, "P"), "");
    assert!(!says(&h, told), "{:#?}", words(&h));
    // what did not move stays, and how many there are is not known
    assert_eq!(counted(&h, "Time"), "1 error");
    assert_says(&h, "Checking");
    // the same as the field comes back
    let last = checks.last();
    checks.let_go(last);
    until(&mut h, "the answer", |h| checked(h) == Some(last));
    h.state_mut()
        .edit_study(set("/fields/0/diffusion", json!(-2)));
    h.step();
    let last = checks.last();
    checks.let_go(last);
    until(&mut h, "the answer", |h| checked(h) == Some(last));
    h.step();
    assert_eq!(counted(&h, "P"), "1 error");
    for _ in 0..2 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.step();
    }
    h.step();
    assert_eq!(counted(&h, "S"), "");
    assert_eq!(counted(&h, "P"), "");
}

fn select_now(h: &mut Window, name: &str) {
    h.step();
    h.get_by_role_and_label(Role::ListItem, name).click();
    h.step();
    h.step();
}

fn open_now(h: &mut Window) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::J);
    h.step();
    h.step();
}

#[test]
fn a_section_past_the_messages_listed_is_counted() {
    let (_root, path) = changed_channel(|study| {
        study["fields"][0]["boundaries"] = json!(vec![json!({"tag": 1}); 300]);
        study["time"]["dt"] = json!(0);
    });
    let h = opened(&path);
    let listed = &h.state().builder().unwrap().checked.as_ref().unwrap().1;
    let time = At::new(Part::Study, "/time/dt");
    assert!(
        listed.messages.iter().all(|m| m.at != time),
        "past the list"
    );
    assert_eq!(counted(&h, "Time"), "1 error");
}

/// A check that finds nothing.
struct NoChecks(Option<CheckId>);

impl Checks for NoChecks {
    fn ask(&mut self, id: CheckId, _: Value, _: Value, _: Facts) {
        self.0 = Some(id);
    }

    fn take(&mut self) -> Option<(CheckId, Checked)> {
        Some((self.0.take()?, Checked::default()))
    }
}

#[test]
fn of_many_fields_only_those_in_sight_are_laid_out() {
    const MANY: usize = 100_000;
    let (_root, path) = changed_channel(|study| {
        let fields = (0..MANY).map(|i| json!({"id": format!("f{i}"), "diffusion": 1}));
        study["fields"] = fields.collect();
    });
    let path = path.display().to_string();
    let mut h = harness([1440.0, 900.0], move |cc| {
        let app = StudioApp::launch(cc, Some(&path), None).expect("the window opens");
        app.with_checks(Box::new(NoChecks(None)))
    });
    settle(&mut h);
    let rows = |h: &Window| h.query_all_by_role(Role::ListItem).count();
    assert!((30..60).contains(&rows(&h)), "{}", rows(&h));
    h.get_by_role_and_label(Role::ListItem, "f0");
    // the end of the list is reached as well
    let over = h
        .get_by_role_and_label(Role::ListItem, "f5")
        .rect()
        .center();
    h.event(egui::Event::PointerMoved(over));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -1e8),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    });
    for _ in 0..40 {
        h.step();
    }
    h.get_by_role_and_label(Role::ListItem, "Result");
    h.get_by_role_and_label(Role::ListItem, "f99999");
    assert!((30..60).contains(&rows(&h)), "{}", rows(&h));
}

#[test]
fn of_many_messages_only_those_in_sight_are_laid_out() {
    let (_root, path) = changed_channel(|study| {
        study["time"]["outputs"] = json!(vec!["x"; 300]);
    });
    let mut h = opened(&path);
    open_messages(&mut h);
    let rows = |h: &Window| {
        let rows = h.query_all_by_role(Role::Button);
        let labels = rows.filter_map(|n| n.accesskit_node().label());
        labels.filter(|l| l.starts_with("Error, ")).count()
    };
    assert!((3..20).contains(&rows(&h)), "{}", rows(&h));
}

// --- a study that is only read ------------------------------------------------------------------

#[test]
fn the_notice_of_a_read_only_study_is_short_and_in_the_words_of_the_messages() {
    let long = "k".repeat(20_000);
    let (_root, path) = changed_channel(|study| {
        study["fields"][0]["charge"] = json!(-1);
        study[&long] = json!(1);
        study["time"]["speed"] = json!(2);
        for i in 0..20 {
            study["voxel"][format!("{i}{long}")] = json!(1);
        }
    });
    for size in [[1440.0, 900.0], [390.0, 760.0]] {
        let mut h = opened_sized(&path, size);
        let notice = h.get_by(|n| {
            let said = n.value().or(n.label()).unwrap_or_default();
            n.role() == Role::Label && said.contains("This study is read only")
        });
        let height = notice.rect().height();
        assert!(height < 60.0, "{height} at {size:?}");
        if size[0] > 1000.0 {
            assert_says(&h, "Field S \u{203a} charge");
            assert_says(&h, "in a text editor");
            open_messages(&mut h);
            assert!(!says(&h, "charge of the study") && !says(&h, "here: remove it."));
        }
    }
}

// --- what the scene's name does -----------------------------------------------------------------

#[test]
fn it_is_said_that_another_scene_name_loads_no_scene() {
    let (_root, path) = a_channel();
    std::fs::write(path.with_file_name("other.json"), "theirs").unwrap();
    let mut h = opened(&path);
    select(&mut h, "Scene");
    assert_says(&h, "does not load that file");
    h.state_mut().edit_study(set("/scene", json!("other.json")));
    save(&mut h);
    assert_says(
        &h,
        "The scene open here is saved in its place; that file is not loaded.",
    );
}

// --- the bar of the messages, and the views -----------------------------------------------------

#[test]
fn the_views_stay_where_they_are_as_an_error_comes_and_goes() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let views = |h: &Window| h.get_by_label("Nothing is drawn yet").rect();
    let edge = |h: &Window| h.get_by_role_and_label(Role::Label, "Messages").rect();
    let before = (views(&h), edge(&h));
    // the line stands in the middle of its bar, which is 36 points high under a line of 1
    let middle = 900.0 - 18.0;
    assert!(
        (edge(&h).center().y - middle).abs() <= 1.0,
        "{:?}",
        edge(&h)
    );
    h.state_mut().edit_study(set("/time/dt", json!(0)));
    settle(&mut h);
    assert_eq!((views(&h), edge(&h)), before);
    assert!(!says(&h, "It must be more than 0"));
    // opened by a click on the count, and again closed by the key
    click(&mut h, "1 error");
    settle(&mut h);
    assert_says(&h, "It must be more than 0, not 0.");
    assert!(edge(&h).top() < before.1.top() - 50.0);
    let open = edge(&h);
    h.state_mut().edit_study(set("/time/dt", json!(1)));
    settle(&mut h);
    assert_eq!(edge(&h), open);
    open_messages(&mut h);
    assert_eq!((views(&h), edge(&h)), before);
}

#[test]
fn a_result_is_opened_from_the_empty_views() {
    let (root, path) = a_channel();
    let empty = root.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let mut h = choosing(Some(&path), &[&empty]);
    click(&mut h, "Open a result");
    // what does not open is told here as well: the start page is not in sight
    until_said(&mut h, "The result could not be opened");
    assert!(h.state().building());
}

// --- a benchmark --------------------------------------------------------------------------------

#[test]
fn a_benchmark_without_a_store_is_given_up() {
    let (_root, path) = a_channel();
    let path = path.display().to_string();
    let mut h = harness([1280.0, 800.0], move |cc| {
        let app = StudioApp::launch(cc, Some(&path), None).expect("the window opens");
        app.bench_when_settled(1.0, std::time::Instant::now())
    });
    until(&mut h, "the reason", |h| h.state().gave_up().is_some());
    let why = h.state().gave_up().unwrap();
    assert!(why.contains("There is no store to measure"), "{why}");
    assert!(h.state().bench_report().is_none());
}

// --- pictures -----------------------------------------------------------------------------------

#[test]
fn the_states_of_a_study_in_pictures() {
    let size = vec2(900.0, 600.0);
    let (_root, path) = a_channel();
    let mut results = SnapshotResults::new();
    let mut h = opened_sized(&path, size.into());
    select(&mut h, "Time");
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    snapshot(&mut h, &mut results, "builder_not_saved_dark");
    // the question before another program's file is replaced
    std::fs::write(&path, study::study().replace("0.25", "0.125")).unwrap();
    save(&mut h);
    snapshot(&mut h, &mut results, "builder_replace_dark");
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "builder_replace_light");
    click(&mut h, "Cancel");
    settle(&mut h);
    snapshot(&mut h, &mut results, "builder_not_saved_light");
    // an edit that is refused
    h.state_mut().edit_study(set("/time/gone", json!(1)));
    until_said(&mut h, "The edit was not made");
    // (shown in full, and not gone yet)
    for _ in 0..4 {
        h.step();
    }
    results.add(common::window_snapshot(&mut h, "builder_refused"));
    compare(results);
}

#[test]
fn a_check_under_way_in_a_picture() {
    let (_root, path) = a_channel();
    let mut results = SnapshotResults::new();
    let (mut h, _checks) = held(&path);
    h.set_size(vec2(900.0, 600.0));
    wait(&mut h);
    until_said(&mut h, "Checking");
    h.event(egui::Event::PointerGone);
    h.step();
    results.add(common::window_snapshot(&mut h, "builder_checking"));
    compare(results);
}

#[test]
fn a_study_that_does_not_open_in_a_picture() {
    let (_root, path) = a_channel();
    std::fs::remove_file(path.with_file_name("scene.json")).unwrap();
    let mut results = SnapshotResults::new();
    let mut h = opened_sized(&path, [900.0, 600.0]);
    snapshot(&mut h, &mut results, "studio_start_study_failed_dark");
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "studio_start_study_failed_light");
    compare(results);
}

#[test]
fn the_outline_and_the_form_on_a_phone_in_pictures() {
    let (_root, path) = changed_channel(|study| study["time"]["dt"] = json!(0));
    let mut results = SnapshotResults::new();
    let mut h = opened_sized(&path, [390.0, 760.0]);
    snapshot(&mut h, &mut results, "builder_phone_outline");
    select(&mut h, "Time");
    snapshot(&mut h, &mut results, "builder_phone_form");
    compare(results);
}

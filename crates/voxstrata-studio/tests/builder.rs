//! Build mode: a study opened, shown as an outline with forms, checked while it is edited, and
//! saved.

#[path = "common/build.rs"]
mod build;
mod common;

use std::time::{Duration, Instant};

use build::*;
use egui::accesskit::Role;
use egui::{Key, Modifiers, vec2};
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use study::channel;
use voxstrata_doc::builder::facts::FileFact;
use voxstrata_doc::command::{At, Part};
use voxstrata_studio::builder::Place;
use voxstrata_studio::{Dataset, StudioApp};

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
    until_said(
        &mut h,
        "The edit was not made. Studio does not know Time \u{203a} speed.",
    );
    // a place that has no words of its own keeps its pointer
    h.state_mut().edit_study(remove(""));
    until_said(&mut h, "The whole study cannot be removed.");
    h.state_mut().edit_study(set("/fields/7/charge", json!(1)));
    until_said(&mut h, "There is no place Field 8 \u{203a} charge.");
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
    h.key_press_modifiers(Modifiers::COMMAND, Key::J);
    h.step();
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
    open_messages(&mut h);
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
    assert_eq!(counted(&h, "P"), "1 error");
    assert_eq!(counted(&h, "Perfusion"), "1 error");
    assert_eq!(counted(&h, "S"), "");
    open_messages(&mut h);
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
    assert_says(&h, "does not know Time \u{203a} speed");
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
    // the next goes there without a question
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
    open_messages(&mut h);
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

/// A store opens by itself (that of a run, at its first time): a message said just before is not
/// cut off by it, and one of the store that is replaced is neither.
#[test]
fn a_message_stays_when_a_store_opens() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    save_keys(&mut h);
    until_said(&mut h, "Saved.");
    let before = h.state().messages_shown();
    for n in [2, 3] {
        let store = Dataset::synthetic(32, 1, n);
        h.state_mut().open_store(store, None);
        h.step();
        assert_says(&h, "Saved.");
        assert_eq!(h.state().messages_shown(), before, "it is the same message");
    }
}

/// The Run of the views is off, and says where a study is run: with one open, in Build.
#[test]
fn run_study_says_where_the_study_open_is_run() {
    let (_root, path) = a_channel();
    let mut h = harness([1440.0, 900.0], |cc| {
        StudioApp::new(cc, Dataset::synthetic(32, 1, 2)).expect("the window")
    });
    settle(&mut h);
    let why = |h: &Window| {
        // (its label begins with its icon)
        let run = h.get_by_label_contains("Run study");
        assert!(run.accesskit_node().is_disabled());
        run.accesskit_node().description().unwrap_or_default()
    };
    assert!(why(&h).contains("open one, or begin one"), "{}", why(&h));
    h.state_mut().open_study(path);
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "View").click();
    settle(&mut h);
    assert_eq!(
        why(&h),
        "A study is run where it is built: go to Build to run it"
    );
}

// --- the keyboard, and small windows ------------------------------------------------------------

/// Buttons are laid from the right in the bar and in a question: the keyboard still goes through
/// them as they read, from the left.
#[test]
fn tab_goes_through_buttons_as_they_read() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    h.state_mut().edit_study(set("/time/dt", json!(0.5)));
    settle(&mut h);
    // (those that are on: nothing is to redo, and no simulator is there to run with)
    let bar = ["Undo", "Save", "Model editor", "Search commands"];
    assert_tab_goes_from_the_left(&mut h, &bar);
    palette(&mut h, "New study");
    settle(&mut h);
    assert_says(&h, "Save the changes");
    assert_tab_goes_from_the_left(&mut h, &["Save", "Discard", "Cancel"]);
    drop(h);
    // and in the bar of the views
    let mut h = harness([1440.0, 900.0], |cc| {
        StudioApp::new(cc, Dataset::synthetic(32, 1, 2)).expect("the window")
    });
    settle(&mut h);
    assert_tab_goes_from_the_left(&mut h, &["Model editor", "Copy link", "Settings"]);
}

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
    open_messages(&mut h);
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
    open_messages(&mut h);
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

/// A check that drives the window by its keys waits for what the window says of them, and not for
/// a time: whether the palette is open and what was typed into it, whether a field has the
/// keyboard, and whether a field asked for is still on its way.
#[test]
fn the_window_tells_where_its_keys_go() {
    let (_root, path) = a_channel();
    let mut h = opened(&path);
    let keys = |h: &Window| h.state().report()["keys"].clone();
    let reveals = |h: &Window| h.state().report()["study"]["open"]["reveals"].clone();
    assert_eq!(keys(&h), json!({"palette": null, "field": false}));
    assert_eq!(reveals(&h), false);
    h.key_press_modifiers(Modifiers::COMMAND, Key::K);
    h.step();
    assert_eq!(keys(&h)["palette"], "");
    h.event(egui::Event::Text("Sav".into()));
    h.step();
    assert_eq!(keys(&h)["palette"], "Sav");
    h.key_press(Key::Escape);
    h.step();
    assert_eq!(keys(&h)["palette"], json!(null));
    // a field that is asked for
    h.state_mut().show_in_study_at("/time/end");
    assert_eq!(reveals(&h), true);
    settle(&mut h);
    assert_eq!(reveals(&h), false);
    assert_eq!(keys(&h)["field"], true);
}

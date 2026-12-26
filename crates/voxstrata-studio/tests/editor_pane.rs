//! The pane of a page that shows a model editor beside the views (`editor=`): where the page's frame
//! goes, when it is hidden, and what the pane says where there is no editor to show. The frame is a
//! stand-in here; the browser's own is checked by `cargo xtask web-e2e builder`.

mod common;

#[path = "common/build.rs"]
mod build;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::Value;
use voxstrata_studio::{
    Dataset, EditorFrame, EditorLoads, PageLink, PageStudies, StudioApp, builder::gather::Shelf,
};

const ADDRESS: &str = "http://models.example:8000/?path=a.json";

/// The page's frame, as the window treats it.
#[derive(Clone)]
struct Fake {
    loads: Rc<Cell<EditorLoads>>,
    /// The places it was asked to load in.
    asked: Rc<RefCell<Vec<[f32; 4]>>>,
    at: Rc<Cell<Option<[f32; 4]>>>,
    tabs: Rc<Cell<usize>>,
}

impl Fake {
    fn new(loads: EditorLoads) -> Fake {
        Fake {
            loads: Rc::new(Cell::new(loads)),
            asked: Rc::default(),
            at: Rc::default(),
            tabs: Rc::default(),
        }
    }
}

impl EditorFrame for Fake {
    fn load(&mut self, at: [f32; 4]) {
        self.asked.borrow_mut().push(at);
    }

    fn loads(&self) -> EditorLoads {
        self.loads.get()
    }

    fn place(&mut self, at: Option<[f32; 4]>) {
        self.at.set(at);
    }

    fn open_in_tab(&self) {
        self.tabs.set(self.tabs.get() + 1);
    }
}

/// How often an archive was asked for.
type Picks = Arc<AtomicUsize>;

fn studies(picks: Picks) -> PageStudies {
    struct Nothing;
    impl Shelf for Nothing {
        fn read<'a>(
            &'a self,
            _: &'a str,
            _: voxstrata_studio::builder::gather::Room<'a>,
        ) -> voxstrata_data::BoxFuture<
            'a,
            Result<voxstrata_studio::zip::Part, voxstrata_studio::builder::gather::Unread>,
        > {
            Box::pin(std::future::ready(Err(
                voxstrata_studio::builder::gather::Unread::Missing,
            )))
        }

        fn list<'a>(
            &'a self,
            _: &'a str,
        ) -> voxstrata_data::BoxFuture<
            'a,
            Result<
                Option<Vec<voxstrata_studio::builder::gather::Entry>>,
                voxstrata_studio::builder::gather::Unread,
            >,
        > {
            Box::pin(std::future::ready(Ok(None)))
        }
    }
    PageStudies {
        pick_archive: Box::new(move || {
            picks.fetch_add(1, Ordering::SeqCst);
            Box::pin(std::future::ready(None))
        }),
        folder: Box::new(|_| Arc::new(Nothing)),
        save_archive: Arc::new(|_, _| Box::pin(std::future::ready(Ok(())))),
        drafts: None,
        when: |ms| format!("{ms}"),
    }
}

/// What a page's window opens.
enum Opens {
    Start,
    Store,
    Study(String),
}

fn window(opens: Opens, size: [f32; 2], frame: &Fake) -> (build::Window, Picks) {
    let (frame, picks) = (Box::new(frame.clone()), Picks::default());
    let given = studies(picks.clone());
    let studied = matches!(opens, Opens::Study(_));
    let mut h = build::harness(size, move |cc| {
        let mut link = PageLink::read(&format!("editor={ADDRESS}"));
        let editor = link.take_editor("http://studio.example/").unwrap();
        let app = match &opens {
            Opens::Store => StudioApp::new(cc, Dataset::synthetic(32, 1, 2)),
            _ => StudioApp::start(cc, None),
        };
        let app = app.unwrap().with_page_studies(given);
        let app = app.with_editor_pane(editor.unwrap(), frame);
        let study = match opens {
            Opens::Study(address) => format!("builder={address}"),
            _ => String::new(),
        };
        app.with_view(PageLink::read(&study), None)
    });
    h.step();
    let has_study = |h: &build::Window| !studied || h.state().builder().is_some();
    build::until(&mut h, "the window", |h| {
        h.state().settled() && has_study(h)
    });
    h.step();
    (h, picks)
}

/// The channel, served to a page.
fn served() -> (tempfile::TempDir, String) {
    let root = tempfile::tempdir().unwrap();
    build::study::channel(root.path());
    let host = voxstrata_devhost::serve(root.path().to_owned(), 0).unwrap();
    let address = host.url("/channel/study.json");
    (root, address)
}

fn told(h: &build::Window) -> Value {
    h.state().report()["editor"].clone()
}

/// The frame is where the pane says, a part of the window.
fn placed(h: &build::Window, frame: &Fake) -> [f32; 4] {
    let at = frame.at.get().expect("the frame shows");
    let views = &h.output().platform_output.embedded_views;
    // (what lets it show through the window and have the pointer)
    let hole = views.iter().map(|v| v.visible);
    let of = egui::Rect::from_min_size(egui::pos2(at[0], at[1]), egui::vec2(at[2], at[3]));
    assert!(
        hole.clone()
            .any(|v| v.min.distance(of.min) < 0.01 && v.max.distance(of.max) < 0.01),
        "{of:?} is none of {:?}",
        hole.collect::<Vec<_>>()
    );
    at
}

/// Steps until the window's clock, which began with the window, is at `s` seconds.
fn until_clock(h: &mut build::Window, s: f64) {
    while h.ctx.input(|i| i.time) < s {
        h.step();
    }
}

#[test]
fn the_frame_goes_beside_what_the_window_shows() {
    let (_root, study) = served();
    for opens in [Opens::Start, Opens::Store, Opens::Study(study)] {
        let frame = Fake::new(EditorLoads::Loaded);
        let (mut h, picks) = window(opens, [1920.0, 900.0], &frame);
        let [x, y, w, height] = placed(&h, &frame);
        assert!(
            w > 430.0 && height > 400.0 && y > 60.0,
            "{x} {y} {w} {height}"
        );
        // it is named by its host, and how a study comes from it is said
        build::assert_says(&h, "models.example:8000");
        build::assert_says(
            &h,
            "A study made here comes into the builder as its Study ZIP",
        );
        assert_eq!(told(&h)["host"], "models.example:8000");
        build::click(&mut h, "Open a ZIP");
        assert_eq!(picks.load(Ordering::SeqCst), 1);
        assert_eq!(frame.asked.borrow().len(), 1);
    }
}

#[test]
fn a_dialog_a_menu_and_the_palette_hide_the_frame_and_it_stays_loaded() {
    let frame = Fake::new(EditorLoads::Loaded);
    let (mut h, _) = window(Opens::Store, [1920.0, 900.0], &frame);
    let at = placed(&h, &frame);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    build::until(&mut h, "the palette", |_| frame.at.get().is_none());
    h.key_press(egui::Key::Escape);
    build::until(&mut h, "the frame", |_| frame.at.get().is_some());
    assert_eq!(placed(&h, &frame), at);
    build::click(&mut h, "Settings");
    build::until(&mut h, "the menu", |_| frame.at.get().is_none());
    h.key_press(egui::Key::Escape);
    build::until(&mut h, "the frame", |_| frame.at.get().is_some());
    assert_eq!(placed(&h, &frame), at);
    assert_eq!(frame.asked.borrow().len(), 1, "it is loaded once");

    // a dialog: what is not saved is asked about
    let (_root, study) = served();
    let frame = Fake::new(EditorLoads::Loaded);
    let (mut h, _) = window(Opens::Study(study), [1920.0, 900.0], &frame);
    let at = placed(&h, &frame);
    h.state_mut()
        .edit_study(build::set("/time/end", 25.0.into()));
    h.run_steps(2);
    build::palette(&mut h, "New study");
    build::until_said(&mut h, "Save the changes to channel?");
    h.run_steps(2);
    assert_eq!(frame.at.get(), None);
    build::click(&mut h, "Cancel");
    build::until(&mut h, "the frame", |_| frame.at.get().is_some());
    assert_eq!(placed(&h, &frame), at);
    assert_eq!(frame.asked.borrow().len(), 1, "it is loaded once");
}

#[test]
fn an_editor_left_out_is_said_as_the_window_opens() {
    let mut link = PageLink::read("editor=http://ann:secret@models.example/");
    let why = link.take_editor("http://studio.example/").unwrap();
    let why = why.unwrap_err();
    let said = why.clone();
    let h = build::harness([1280.0, 800.0], move |cc| {
        StudioApp::start(cc, None)
            .unwrap()
            .with_warning(why.clone())
    });
    build::assert_says(&h, &said);
    assert_eq!(h.state().report()["messages"], serde_json::json!([said]));
}

#[test]
fn the_docks_panes_are_tabs_where_the_dragged_border_leaves_them_too_little() {
    let frame = Fake::new(EditorLoads::Loaded);
    let (mut h, _) = window(Opens::Store, [2000.0, 900.0], &frame);
    // (the panes of the dock beside one another have no tabs)
    let tabbed = |h: &build::Window| {
        told(h)["tabs"]
            .as_object()
            .unwrap()
            .contains_key("Performance")
    };
    assert!(!tabbed(&h), "{}", told(&h));
    let [x, y, w, _] = placed(&h, &frame);
    let from = egui::pos2(x - 4.0, y + 200.0);
    h.drag_at(from);
    h.step();
    for step in 1..=10 {
        h.hover_at(from - egui::vec2(30.0 * step as f32, 0.0));
        h.step();
        assert!(!tabbed(&h), "the tiles stay while the border is held");
    }
    h.drop_at(from - egui::vec2(300.0, 0.0));
    h.run_steps(3);
    assert!(tabbed(&h), "{}", told(&h));
    let [.., wider, _] = placed(&h, &frame);
    assert!((wider - w - 300.0).abs() < 4.0, "{w} {wider}");
    assert_eq!(frame.asked.borrow().len(), 1);
}

#[test]
fn a_message_of_studio_does_not_hide_the_frame() {
    let frame = Fake::new(EditorLoads::Loaded);
    let (mut h, _) = window(Opens::Store, [1920.0, 900.0], &frame);
    build::palette(&mut h, "Copy link of this view");
    build::until_said(&mut h, "is copied");
    build::until(&mut h, "the frame", |_| frame.at.get().is_some());
    build::assert_says(&h, "is copied");
}

#[test]
fn a_window_too_narrow_for_two_has_it_in_a_tab() {
    for (opens, size) in [
        (Opens::Start, [480.0, 700.0]),
        (Opens::Store, [1280.0, 800.0]),
        // (so low that the dock's panes are tabs as well)
        (Opens::Store, [1000.0, 420.0]),
    ] {
        let frame = Fake::new(EditorLoads::Loaded);
        let (mut h, _) = window(opens, size, &frame);
        // it is not even asked for before it is looked at
        assert_eq!(frame.at.get(), None);
        assert!(frame.asked.borrow().is_empty());
        assert_eq!(told(&h)["asked"], false);
        let tabs = told(&h)["tabs"].as_object().unwrap().clone();
        assert!(tabs.contains_key("Views"), "{tabs:?}");
        h.get_by_label("Model editor").click();
        h.run_steps(3);
        let first = placed(&h, &frame);
        assert!(first[2] > 440.0, "{first:?}");
        h.get_by_label("Views").click();
        h.run_steps(3);
        assert_eq!(frame.at.get(), None);
        h.get_by_label("Model editor").click();
        h.run_steps(3);
        assert_eq!(placed(&h, &frame), first);
        assert_eq!(*frame.asked.borrow(), [first]);
    }
}

#[test]
fn the_pane_stays_as_it_was_arranged_when_the_tiles_are_laid_again() {
    // the tab chosen, over a store that opens
    let frame = Fake::new(EditorLoads::Loaded);
    let (mut h, _) = window(Opens::Start, [1280.0, 800.0], &frame);
    // (1280 pt are enough beside a form without side panels)
    let [x, y, w, _] = placed(&h, &frame);
    // its border dragged to the left
    let from = egui::pos2(x - 3.0, y + 200.0);
    h.drag_at(from);
    h.step();
    for step in 1..=10 {
        h.hover_at(from - egui::vec2(10.0 * step as f32, 0.0));
        h.step();
    }
    h.drop_at(from - egui::vec2(100.0, 0.0));
    h.run_steps(3);
    let wider = placed(&h, &frame)[2];
    assert!((wider - w - 100.0).abs() < 3.0, "{w} {wider}");
    h.state_mut().open_store(Dataset::synthetic(32, 1, 2), None);
    h.run_steps(3);
    // the side panels of the store leave no room for two
    assert_eq!(frame.at.get(), None);
    h.get_by_label("Model editor").click();
    h.run_steps(3);
    placed(&h, &frame);
    // the same tab where the dock's panes come and go
    h.set_size(egui::vec2(1280.0, 420.0));
    h.run_steps(4);
    placed(&h, &frame);
    h.set_size(egui::vec2(1920.0, 900.0));
    h.run_steps(4);
    // beside the views again, with the part of the width it was given
    let [_, _, now, _] = placed(&h, &frame);
    let middle = now * w / wider;
    assert!(now > middle * 1.1, "{now} of {middle}");
    assert_eq!(frame.asked.borrow().len(), 1);
}

#[test]
fn an_editor_that_does_not_load_in_time_says_so_and_shows_once_it_did() {
    let frame = Fake::new(EditorLoads::Waiting);
    let (mut h, _) = window(Opens::Start, [1280.0, 800.0], &frame);
    build::assert_says(&h, "Loading the editor of models.example:8000");
    assert_eq!(frame.at.get(), None);
    // (the harness itself let some of the time go by)
    until_clock(&mut h, 19.0);
    build::assert_says(&h, "Loading the editor of models.example:8000");
    until_clock(&mut h, 22.0);
    build::assert_says(&h, "The model editor did not load");
    build::assert_says(&h, &format!("{ADDRESS} did not load within 20 seconds."));
    assert_eq!(frame.at.get(), None);
    build::click(&mut h, "Open in a new tab");
    assert_eq!(frame.tabs.get(), 1);
    // late, but there
    frame.loads.set(EditorLoads::Loaded);
    h.run_steps(2);
    placed(&h, &frame);
    assert!(!build::says(&h, "did not load"));
}

#[test]
fn the_way_to_a_tab_is_there_but_for_studios_own_page() {
    for (loads, said, tab) in [
        (EditorLoads::Waiting, "Loading the editor", true),
        // (a page of the browser which says that the service is down is one loaded, too)
        (EditorLoads::Loaded, "Model editor", true),
        (
            EditorLoads::Unsupported,
            "This browser does not show the model editor here",
            true,
        ),
        (
            EditorLoads::Elsewhere,
            "leads on to a page of another host or port",
            true,
        ),
        (EditorLoads::OwnOrigin, "a page of Studio's own host", false),
        // (not "did not load", which is said of a service that may not be running)
        (
            EditorLoads::Failed,
            "This browser made no frame for the model editor",
            true,
        ),
    ] {
        let shown = loads == EditorLoads::Loaded;
        for size in [[1280.0, 800.0], [390.0, 700.0]] {
            let frame = Fake::new(loads);
            let (mut h, _) = window(Opens::Start, size, &frame);
            if frame.asked.borrow().is_empty() {
                h.get_by_label("Model editor").click();
                h.run_steps(2);
            }
            build::assert_says(&h, said);
            assert_eq!(frame.at.get().is_some(), shown);
            assert_eq!(build::button(&h, "Open in a new tab"), tab);
            if tab {
                build::click(&mut h, "Open in a new tab");
                assert_eq!(frame.tabs.get(), 1);
            }
        }
    }
}

#[test]
fn a_window_without_an_editor_has_no_pane() {
    let h = build::harness([1920.0, 900.0], |cc| {
        StudioApp::new(cc, Dataset::synthetic(32, 1, 2)).unwrap()
    });
    assert_eq!(told(&h), Value::Null);
    assert!(
        h.query_by_role_and_label(Role::Button, "Open a ZIP")
            .is_none()
    );
}

#[test]
fn the_buttons_keep_their_order_at_any_width() {
    for size in [[1280.0, 800.0], [390.0, 700.0]] {
        let frame = Fake::new(EditorLoads::Loaded);
        let (mut h, _) = window(Opens::Start, size, &frame);
        if frame.asked.borrow().is_empty() {
            h.get_by_label("Model editor").click();
            h.run_steps(2);
        }
        let names = ["Open in a new tab", "Open a ZIP"];
        let [tab, zip] = names.map(|n| h.get_by_role_and_label(Role::Button, n).rect());
        assert!(tab.max.x < zip.min.x, "{tab:?} {zip:?}");
        assert!((tab.center().y - zip.center().y).abs() < 0.01);
        if size[0] > 1000.0 {
            // at the right edge, 12 pt within the pane
            let [x, _, w, _] = placed(&h, &frame);
            assert!((x + w + 1.0 - 12.0 - zip.max.x).abs() < 1.0, "{zip:?}");
        }
        // the keyboard goes from the one to the other as the eye does
        let mut focused = Vec::new();
        for _ in 0..40 {
            h.key_press(egui::Key::Tab);
            h.step();
            focused.extend(names.into_iter().filter(|n| {
                let button = h.get_by_role_and_label(Role::Button, n);
                button.accesskit_node().is_focused()
            }));
        }
        assert_eq!(focused.get(..2), Some(&names[..]), "at {size:?}");
    }
}

#[test]
fn the_pane_looks_as_drawn() {
    let mut results = egui_kittest::SnapshotResults::new();
    let (_root, study) = served();
    let late = |opens, size, theme: &str, results: &mut _, name: &str| {
        let frame = Fake::new(EditorLoads::Waiting);
        let (mut h, _) = window(opens, size, &frame);
        if frame.asked.borrow().is_empty() {
            h.get_by_label("Model editor").click();
            h.run_steps(2);
        }
        if theme == "light" {
            build::palette(&mut h, "Theme Graphite Light");
        }
        until_clock(&mut h, 60.0);
        build::assert_says(&h, "did not load");
        build::snapshot(&mut h, results, &format!("editor_pane_{name}_{theme}"));
    };
    for theme in ["dark", "light"] {
        let of = Opens::Study(study.clone());
        late(of, [1600.0, 900.0], theme, &mut results, "study");
        late(Opens::Start, [390.0, 700.0], theme, &mut results, "narrow");
        late(Opens::Store, [1600.0, 900.0], theme, &mut results, "store");
    }
    build::compare(results);
}

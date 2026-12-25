//! The window as the `<voxstrata-studio>` element holds it: its attributes read as a link is,
//! its notes naming the element; it tells the element of each view (the link's query and its
//! document), of each store it opens and of each warning and error it shows; it shows the
//! page's colour scheme unless the element names a theme; a view of the store it shows is
//! shown in place, another store's is not.

mod common;

use std::sync::{Arc, Mutex};

use common::{in_a_link, settle};
use egui_kittest::Harness;
use voxstrata_io::testing::Result5Builder;
use voxstrata_studio::{Dataset, PageLink, StudioApp, Told};
use voxstrata_ui::ThemeKind;

/// A store of two fields (glucose, oxygen) at four times.
fn store() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lobule.zarr");
    let mut builder = Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0, 2.0, 4.0]);
    for (i, name) in ["glucose", "oxygen"].iter().enumerate() {
        builder = builder.field(name, "mM", move |t, z, y, x| {
            ((i as u32) * 7 + t + x + y + z) as f32 / 10.0
        });
    }
    builder.write(&path);
    (dir, path)
}

fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// The window of the store at `path` as an element of the attributes `attributes` shows it,
/// what it tells the element kept in `told`.
fn element(
    path: &std::path::Path,
    attributes: Vec<(String, String)>,
    told: Arc<Mutex<Vec<Told>>>,
) -> Harness<'static, StudioApp> {
    let path = path.to_owned();
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&path, None).expect("the store");
            StudioApp::new(cc, dataset)
                .expect("the window")
                .with_teller(Box::new(move |t| told.lock().unwrap().push(t)))
                .with_view(PageLink::of_element(attributes), None)
        })
}

fn said(told: &[Told]) -> Vec<String> {
    told.iter()
        .filter_map(|t| match t {
            Told::Said { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn views(told: &[Told]) -> Vec<(String, voxstrata_doc::Document)> {
    told.iter()
        .filter_map(|t| match t {
            Told::View { query, document } => Some((query.clone(), (**document).clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn the_window_tells_its_element_of_the_view_the_store_and_what_it_says() {
    let (_dir, path) = store();
    let told = Arc::new(Mutex::new(Vec::new()));
    let attributes = pairs(&[
        ("p1.var", "oxygen"),
        ("p1.map", "rainbow"),
        ("p2.var", "nothing"),
        ("zoom", "2"),
        ("pins", "1000,1000,1000"),
    ]);
    let mut h = element(&path, attributes, told.clone());
    settle(&mut h);
    let t = told.lock().unwrap().clone();
    let store = path.display().to_string();
    assert!(
        t.iter().any(
            |t| matches!(t, Told::Opened { store: Some(s), name, format }
            if *s == store && name == "lobule.zarr" && format == "result/5")
        ),
        "{t:?}"
    );
    assert_eq!(
        said(&t),
        [
            "The element's p1.map=rainbow is not viridis, cividis, magma, diverging or grey, so \
             viridis is shown.",
            "The element's zoom is not a setting Studio knows, so it is left out.",
            "The element's p2.var=nothing is not a variable of this store, so its panel is left \
             out.",
            "The element's point 1000, 1000, 1000 was not pinned: it is off the grid.",
        ]
    );
    // the view once shown: its query, and its document
    let shown = views(&t);
    assert_eq!(shown.len(), 1, "{shown:?}");
    let (query, document) = &shown[0];
    let store = in_a_link(&path);
    assert_eq!(*query, format!("store={store}&p1.var=oxygen"));
    assert_eq!(document.panels.len(), 1);
    assert_eq!(document.panels[0].variable, "oxygen");
    // the view changed: told once more, the time in its query
    told.lock().unwrap().clear();
    h.state_mut().set_time(2);
    settle(&mut h);
    std::thread::sleep(std::time::Duration::from_millis(300));
    settle(&mut h);
    let shown = views(&told.lock().unwrap());
    assert_eq!(
        shown.iter().map(|(q, _)| q.as_str()).collect::<Vec<_>>(),
        [format!("store={store}&p1.var=oxygen&time=2")],
    );
    assert_eq!(shown[0].1.shared.time, Some(2.0));
    // nothing told twice
    assert!(said(&told.lock().unwrap()).is_empty());
}

#[test]
fn the_pages_scheme_is_the_theme_unless_the_element_names_one() {
    let (_dir, path) = store();
    let told = Arc::new(Mutex::new(Vec::new()));
    let mut h = element(&path, Vec::new(), told.clone());
    for (page, kind) in [
        (egui::Theme::Light, ThemeKind::GraphiteLight),
        (egui::Theme::Dark, ThemeKind::GraphiteDark),
    ] {
        h.state_mut().set_page_theme(Some(page));
        h.run_steps(2);
        assert_eq!(h.state().theme(), kind);
    }
    // the element's theme wins over the page's
    let mut h = element(&path, pairs(&[("theme", "dark")]), told);
    h.state_mut().set_page_theme(Some(egui::Theme::Light));
    h.run_steps(2);
    assert_eq!(h.state().theme(), ThemeKind::GraphiteDark);
}

#[test]
fn a_view_of_the_store_shown_is_shown_in_place_and_another_stores_is_not() {
    let (_dir, path) = store();
    let told = Arc::new(Mutex::new(Vec::new()));
    let mut h = element(&path, Vec::new(), told.clone());
    settle(&mut h);
    let store = path.display().to_string();
    let same = PageLink::of_element(pairs(&[
        ("store", &store),
        ("p1.var", "oxygen"),
        ("time", "2"),
        ("theme", "light"),
    ]));
    assert!(h.state_mut().show_link(same));
    // shown in the next frame, which it asks for: nothing else may (an attribute the page set)
    assert!(h.ctx.has_requested_repaint());
    settle(&mut h);
    assert_eq!(h.state().time(), 2);
    assert_eq!(h.state().document().panels[0].variable, "oxygen");
    assert_eq!(h.state().theme(), ThemeKind::GraphiteLight);
    assert!(said(&told.lock().unwrap()).is_empty());
    let bad = PageLink::of_element(pairs(&[("store", &store), ("p1.map", "nope")]));
    assert!(h.state_mut().show_link(bad));
    settle(&mut h);
    assert_eq!(
        said(&told.lock().unwrap()),
        [
            "The element's p1.map=nope is not viridis, cividis, magma, diverging or grey, so \
             viridis is shown."
        ]
    );
    let other = PageLink::of_element(pairs(&[("store", "http://127.0.0.1:9/other.zarr")]));
    assert!(!h.state_mut().show_link(other), "another store opens anew");
    assert_eq!(h.state().document().panels[0].variable, "glucose");
}

/// A pinch (or the wheel with Ctrl or Cmd held: an element's page scrolls with the wheel alone
/// until the reader clicks the element) zooms the 3D view, as the wheel does.
#[test]
fn a_pinch_zooms_the_3d_view() {
    use egui_kittest::kittest::Queryable;
    let (_dir, path) = store();
    let told = Arc::new(Mutex::new(Vec::new()));
    let mut h = element(&path, pairs(&[("p1.view", "3d")]), told);
    settle(&mut h);
    let distance = |h: &Harness<'static, StudioApp>| {
        h.state().report()["cameras"][0]["distance"]
            .as_f64()
            .unwrap()
    };
    let home = distance(&h);
    let canvas = h
        .get_by_role_and_label(egui::accesskit::Role::Canvas, "Panel 1: glucose")
        .rect();
    h.hover_at(egui::pos2(canvas.center().x, canvas.center().y));
    h.event(egui::Event::Zoom(2.0));
    settle(&mut h);
    let near = distance(&h) / home;
    assert!((0.45..0.55).contains(&near), "{near} of the home distance");
}

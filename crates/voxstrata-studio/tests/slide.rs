//! Slides in the window: an OME-Zarr slide under a result in its slide frame, its pixels where
//! the frame puts them under the mesh, which is drawn see-through over it; refused where it is
//! another slide's (naming both); a registered stain said as such; its tiles read again when it
//! is shown again after they failed; drawn again by a worker on a new device; its brightness,
//! contrast and opacity from the slide bar.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::settle;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use glam::Vec4;
use voxstrata_io::testing::{Result4Builder, SlideBuilder};
use voxstrata_render::{LayerKind, SlideLayer};
use voxstrata_studio::host::InProcess;
use voxstrata_studio::{Dataset, StudioApp};

/// The slide of the tests' results: 400 by 400 pixels of 0.5 um in tiles of 128, three levels;
/// light grey with red marks of 8 pixels at (row 40, col 40) and (row 40, col 160).
fn marks() -> SlideBuilder {
    SlideBuilder::small()
        .named("marks")
        .sized([400, 400], 0.5, 128, 3)
        .marks(vec![[40, 40], [40, 160]])
}

/// A result of 4 x 4 squares of 25 um from the origin in the frame of the slide `slide`
/// (`um_per_px` um a pixel), in `dir`.
fn result_on(dir: &Path, slide: &str, um_per_px: f64) -> PathBuf {
    let path = dir.join("run").join("result.zarr");
    Result4Builder::squares([4, 4], 25.0, &[0.0])
        .field("glucose", |_, p| p[0] / 100.0)
        .slide(contracts::Slide {
            name: slide.into(),
            um_per_px,
        })
        .write(&path);
    path
}

fn window(dataset: impl FnOnce() -> Dataset + 'static) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let mut app = StudioApp::new(cc, dataset()).expect("the window");
            app.keep_drawn();
            app
        })
}

fn of(path: PathBuf) -> Harness<'static, StudioApp> {
    window(move || Dataset::open(&path, None).expect("the store opens"))
}

fn until(
    h: &mut Harness<'static, StudioApp>,
    what: &str,
    done: impl Fn(&mut Harness<'static, StudioApp>) -> bool,
) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed() < Duration::from_secs(120), "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether the window shows a text (a label's, or a toast's) of which `said` holds.
fn says(h: &Harness<'static, StudioApp>, said: impl Fn(&str) -> bool) -> bool {
    h.query_all_by(|_| true).any(|n| {
        let node = n.accesskit_node();
        [node.label(), node.value()]
            .into_iter()
            .flatten()
            .any(|l| said(&l))
    })
}

/// Add the slide at `path` and wait until it is shown.
fn add(h: &mut Harness<'static, StudioApp>, path: &Path) {
    h.state_mut().add_slide(&path.display().to_string());
    until(h, "the slide shown", |h| h.state().slide_name().is_some());
    settle(h);
}

/// Panel 0's slide layer as drawn last.
fn slide_layer(h: &Harness<'static, StudioApp>) -> Option<SlideLayer> {
    h.state()
        .layers_drawn(0)
        .into_iter()
        .find_map(|l| match l.kind {
            LayerKind::Slide(s) if l.visible => {
                assert!(voxstrata_doc::present::is_slide_layer(l.id), "{}", l.id);
                Some(s)
            }
            _ => None,
        })
}

/// Panel 0's picture as it is drawn now.
fn picture(h: &mut Harness<'static, StudioApp>) -> image::RgbaImage {
    h.event(egui::Event::PointerGone);
    settle(h);
    h.state_mut().capture_panel(0).expect("the panel's picture")
}

/// The pixel of panel 0's picture `img` at the point (`x`, `y`, 0) um of the world.
fn pixel_of(h: &Harness<'static, StudioApp>, img: &image::RgbaImage, x: f32, y: f32) -> [u32; 2] {
    let (w, hgt) = img.dimensions();
    let camera = h.state().camera_drawn(0).expect("the panel's camera");
    let clip = camera.view_proj(w as f32 / hgt as f32) * Vec4::new(x, y, 0.0, 1.0);
    let ndc = clip.truncate() / clip.w;
    assert!(
        ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0,
        "({x}, {y}) um lies off the panel's picture"
    );
    [
        ((ndc.x + 1.0) / 2.0 * w as f32) as u32,
        ((1.0 - ndc.y) / 2.0 * hgt as f32) as u32,
    ]
}

/// How much redder pixel `at` of `img` is than grey (its red over the mean of its green and
/// blue): a red mark seen through the mesh stays redder than the paper beside it, whatever the
/// mesh's colour there.
fn red(img: &image::RgbaImage, [x, y]: [u32; 2]) -> i32 {
    let p = img.get_pixel(x, y).0;
    i32::from(p[0]) - (i32::from(p[1]) + i32::from(p[2])) / 2
}

#[test]
fn slide_under_mesh_aligned() {
    let dir = tempfile::tempdir().unwrap();
    marks().write(&dir.path().join("marks.zarr"));
    let mut h = of(result_on(dir.path(), "marks", 0.5));
    settle(&mut h);
    // the mesh opaque without a slide
    let mesh_opacity = |h: &Harness<'static, StudioApp>| {
        h.state()
            .layers_drawn(0)
            .into_iter()
            .find_map(|l| match l.kind {
                LayerKind::Fem(f) if l.visible => Some(f.opacity),
                _ => None,
            })
    };
    assert_eq!(mesh_opacity(&h), Some(1.0));
    assert!(slide_layer(&h).is_none());
    add(&mut h, &dir.path().join("marks.zarr"));
    assert_eq!(h.state().slide_name().as_deref(), Some("marks"));
    assert_eq!(h.state().slide_note(), None);
    // under the mesh, which is see-through over it
    let layer = slide_layer(&h).expect("the slide's layer");
    assert_eq!(
        (layer.brightness, layer.contrast, layer.opacity),
        (0.0, 1.0, 1.0)
    );
    assert_eq!(mesh_opacity(&h), Some(0.6));
    // its marks where the slide frame puts them: (col 40, row 40) at (20, 20) um, (col 160,
    // row 40) at (80, 20) um; the paper between them
    let img = picture(&mut h);
    for (x, y) in [(20.0, 20.0), (80.0, 20.0)] {
        let at = pixel_of(&h, &img, x + 1.75, y + 1.75);
        let paper = pixel_of(&h, &img, x + 1.75, y + 12.0);
        assert!(
            red(&img, at) > red(&img, paper) + 40,
            "the mark at ({x}, {y}) um: {:?} beside {:?}",
            img.get_pixel(at[0], at[1]),
            img.get_pixel(paper[0], paper[1])
        );
    }
    // the slide reaches past the mesh, and the panel's background past the slide
    let beside = pixel_of(&h, &img, 150.0, 50.0);
    let off = pixel_of(&h, &img, -10.0, 50.0);
    let p = img.get_pixel(beside[0], beside[1]).0;
    assert!(p[0] > 200 && p[1] > 200, "the paper beside the mesh: {p:?}");
    let p = img.get_pixel(off[0], off[1]).0;
    assert!(p[0] < 120, "the background past the slide: {p:?}");
    // only the tiles in view were read: of the level the panel shows (0: a pixel of the panel
    // is finer than one of the slide), and the coarsest's (2) under them, which stands in while
    // they come
    let tiles = h.state().slide_tiles();
    assert!(tiles.iter().any(|t| t.level == 0), "{tiles:?}");
    assert!(tiles.contains(&voxstrata_render::TileKey {
        level: 2,
        tile: [0, 0]
    }));
    assert!(tiles.iter().all(|t| t.level != 1), "{tiles:?}");
    let mut results = egui_kittest::SnapshotResults::new();
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    // (how many frames it took differs)
    h.state_mut().clear_frame_times();
    h.step();
    results.add(common::try_snapshot(&mut h, "studio_slide_under_mesh"));
    h.state_mut().set_light();
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    // (how many frames it took differs)
    h.state_mut().clear_frame_times();
    h.step();
    results.add(common::try_snapshot(
        &mut h,
        "studio_slide_under_mesh_light",
    ));
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

#[test]
fn a_slide_of_another_pixel_size_is_refused_naming_both() {
    let dir = tempfile::tempdir().unwrap();
    marks()
        .named("other")
        .sized([400, 400], 0.25, 128, 3)
        .write(&dir.path().join("other.zarr"));
    let mut h = of(result_on(dir.path(), "marks", 0.5));
    settle(&mut h);
    h.state_mut()
        .add_slide(&dir.path().join("other.zarr").display().to_string());
    // in Studio's number format, a no-break space before the units
    let said = "The slide other at 0.250\u{a0}µm a pixel is not shown: the store shown is in the \
                frame of the slide marks at 0.500\u{a0}µm a pixel. Open the slide marks, which \
                the store was made from.";
    until(&mut h, "the refusal", |h| h.query_by_label(said).is_some());
    settle(&mut h);
    assert!(h.state().slide_name().is_none());
    assert!(slide_layer(&h).is_none());
    // the store's own slide at a pixel size only a little off: the digits which tell the sizes
    // apart, and the copy to open said
    marks()
        .sized([400, 400], 0.5001, 128, 3)
        .write(&dir.path().join("copy").join("marks.zarr"));
    h.state_mut().add_slide(
        &dir.path()
            .join("copy")
            .join("marks.zarr")
            .display()
            .to_string(),
    );
    let said = "The slide marks at 0.5001\u{a0}µm a pixel is not shown: the store shown is in the \
                frame of this slide at 0.5000\u{a0}µm a pixel, where its pixels would not lie on \
                the store's. Open the copy of marks at 0.5000\u{a0}µm a pixel, which the store \
                was made from.";
    until(&mut h, "the refusal of the copy", |h| {
        h.query_by_label(said).is_some()
    });
    settle(&mut h);
    assert!(h.state().slide_name().is_none());
    // a store which is not a slide is said so
    let not = dir.path().join("run").join("result.zarr");
    h.state_mut().add_slide(&not.display().to_string());
    let opened = format!("The slide {} could not be opened.", not.display());
    until(&mut h, "the store refused", |h| {
        says(h, |l| {
            l.starts_with(&opened)
                && l.ends_with(
                    "Studio shows slides of OME-Zarr 0.4 (Zarr v2) and 0.5 (Zarr v3): images \
                     of axes y and x with one grey or three colour channels.",
                )
        })
    });
    assert!(h.state().slide_name().is_none());
}

#[test]
fn a_registered_slide_is_shown_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    SlideBuilder::fixture("sibling.zarr").write(&dir.path().join("sibling.zarr"));
    let mut h = of(result_on(dir.path(), "tissue", 0.5));
    settle(&mut h);
    add(&mut h, &dir.path().join("sibling.zarr"));
    // under its own name, said to be a stain registered onto the result's slide
    assert_eq!(h.state().slide_name().as_deref(), Some("sibling"));
    let note = "sibling is registered onto the slide tissue: the non-rigid step left a median \
                error of 23.3\u{a0}µm, 50.4\u{a0}µm at the 95th percentile.";
    assert_eq!(h.state().slide_note().as_deref(), Some(note));
    assert!(h.query_by_label(note).is_some(), "the slide bar says so");
    assert!(slide_layer(&h).is_some());
}

#[test]
fn a_failed_tile_loads_again_when_the_slide_is_shown_again() {
    let dir = tempfile::tempdir().unwrap();
    let slide = dir.path().join("marks.zarr");
    marks().write(&slide);
    // the chunk of the first mark at level 0 is damaged
    let chunk = slide.join("0/0/0/0/0/0/0");
    let good = std::fs::read(&chunk).expect("the chunk");
    std::fs::write(&chunk, b"not a blosc frame").unwrap();
    let mut h = of(result_on(dir.path(), "marks", 0.5));
    settle(&mut h);
    h.state_mut().add_slide(&slide.display().to_string());
    // read, retried, then failed for good, and said with what to do
    until(&mut h, "the failure said", |h| {
        says(h, |l| {
            l.starts_with("Tiles of the slide marks could not be read: ")
                && l.ends_with("Hide the slide and show it again to read them again.")
        })
    });
    settle(&mut h);
    assert_eq!(h.state().tiles_failed(), 1);
    // the panel shows level 0 (its pixel is finer than a slide pixel): the tile is not there
    let damaged = |h: &Harness<'static, StudioApp>| {
        h.state()
            .slide_tiles()
            .iter()
            .any(|t| t.level == 0 && t.tile == [0, 0])
    };
    assert!(!damaged(&h));
    // repaired, it loads once the slide is shown again (by its switch)
    std::fs::write(&chunk, good).unwrap();
    h.get_by_label("Show the slide").click();
    settle(&mut h);
    assert!(slide_layer(&h).is_none(), "hidden");
    h.get_by_label("Show the slide").click();
    settle(&mut h);
    assert_eq!(h.state().tiles_failed(), 0);
    assert!(slide_layer(&h).is_some());
    assert!(
        damaged(&h),
        "the tile read again: {:?}",
        h.state().slide_tiles()
    );
}

#[test]
fn a_lost_device_draws_the_slide_again() {
    let dir = tempfile::tempdir().unwrap();
    marks().write(&dir.path().join("marks.zarr"));
    let result = result_on(dir.path(), "marks", 0.5);
    let link = InProcess::new();
    let host = link.host();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&result, None).expect("the store opens");
            StudioApp::with_link(cc, dataset, std::rc::Rc::new(link)).expect("the window")
        });
    settle(&mut h);
    let without = host.borrow_mut().capture(0).expect("the worker's picture");
    add(&mut h, &dir.path().join("marks.zarr"));
    let before = host.borrow_mut().capture(0).expect("the worker's picture");
    assert!(before != without, "the worker draws the slide");
    let tiles = |h: &Harness<'static, StudioApp>| h.state().report()["slide"]["tiles"].as_u64();
    let drawn = tiles(&h);
    assert!(drawn.is_some_and(|n| n > 0), "the worker holds its tiles");
    h.state_mut().lose_worker_device();
    settle(&mut h);
    let after = host.borrow_mut().capture(0).expect("the worker's picture");
    assert!(before == after, "the slide's tiles come back");
    assert_eq!(tiles(&h), drawn);
}

#[test]
fn brightness_contrast_opacity() {
    let dir = tempfile::tempdir().unwrap();
    marks().write(&dir.path().join("marks.zarr"));
    let mut h = of(result_on(dir.path(), "marks", 0.5));
    settle(&mut h);
    add(&mut h, &dir.path().join("marks.zarr"));
    // each slider moves its own setting: an arrow a hundredth of its track
    for (name, expected) in [
        ("Slide brightness", [0.02, 1.0, 1.0]),
        ("Slide contrast", [0.02, 1.03, 1.0]),
        ("Slide opacity", [0.02, 1.03, 0.99]),
    ] {
        let slider = h.get_by_label(name);
        slider.focus();
        h.step();
        h.step();
        let up = if name == "Slide opacity" {
            egui::Key::ArrowLeft
        } else {
            egui::Key::ArrowRight
        };
        h.key_press(up);
        settle(&mut h);
        let layer = slide_layer(&h).expect("the slide's layer");
        let got = [layer.brightness, layer.contrast, layer.opacity];
        for (g, e) in got.iter().zip(expected) {
            assert!((g - e).abs() < 1e-4, "{name}: {got:?} not {expected:?}");
        }
    }
    // hidden, it is not drawn, and its settings stay
    h.get_by_label("Show the slide").click();
    settle(&mut h);
    assert!(slide_layer(&h).is_none());
    h.get_by_label("Show the slide").click();
    settle(&mut h);
    let layer = slide_layer(&h).expect("shown again");
    assert!((layer.contrast - 1.03).abs() < 1e-4);
}

/// The opacity of the data (the mesh's layer) panel 0 drew last.
fn data_opacity(h: &Harness<'static, StudioApp>) -> f32 {
    h.state()
        .layers_drawn(0)
        .into_iter()
        .find_map(|l| match l.kind {
            LayerKind::Fem(f) if l.visible => Some(f.opacity),
            _ => None,
        })
        .expect("the data's layer")
}

#[test]
fn the_data_is_see_through_only_while_the_slide_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    marks().write(&dir.path().join("marks.zarr"));
    let mut h = of(result_on(dir.path(), "marks", 0.5));
    settle(&mut h);
    // the data's own opacity, as the user set it
    h.state_mut().document_mut().shared.tissue_opacity = 0.9;
    settle(&mut h);
    assert!((data_opacity(&h) - 0.9).abs() < 1e-6);
    // over the slide, the data shows it through
    add(&mut h, &dir.path().join("marks.zarr"));
    assert!(
        (data_opacity(&h) - 0.6).abs() < 1e-6,
        "{}",
        data_opacity(&h)
    );
    // the slide bar sets it in every mode, the 2D panel's here: an arrow a hundredth
    let slider = h.get_by_label("Data opacity over the slide");
    slider.focus();
    h.step();
    h.step();
    h.key_press(egui::Key::ArrowLeft);
    settle(&mut h);
    assert!(
        (data_opacity(&h) - 0.59).abs() < 1e-4,
        "{}",
        data_opacity(&h)
    );
    // hidden, the data is drawn at the user's opacity again, and the document never changed
    h.get_by_label("Show the slide").click();
    settle(&mut h);
    assert!(
        (data_opacity(&h) - 0.9).abs() < 1e-6,
        "{}",
        data_opacity(&h)
    );
    assert_eq!(h.state().document().shared.tissue_opacity, 0.9);
    // shown again, over it at what the bar set
    h.get_by_label("Show the slide").click();
    settle(&mut h);
    assert!(
        (data_opacity(&h) - 0.59).abs() < 1e-4,
        "{}",
        data_opacity(&h)
    );
    assert_eq!(h.state().document().shared.tissue_opacity, 0.9);
}

#[test]
fn a_closed_panel_gives_back_its_share_of_the_slide_budget() {
    let dir = tempfile::tempdir().unwrap();
    marks().write(&dir.path().join("marks.zarr"));
    let mut h = of(result_on(dir.path(), "marks", 0.5));
    settle(&mut h);
    add(&mut h, &dir.path().join("marks.zarr"));
    assert_eq!(h.state().slide_views(), 1);
    // a second panel shares the budget
    let first = h.state().document().panels[0].clone();
    h.state_mut().document_mut().panels.push(first);
    settle(&mut h);
    assert_eq!(h.state().slide_views(), 2);
    // closed, it gives its share back
    h.state_mut().document_mut().panels.pop();
    settle(&mut h);
    assert_eq!(h.state().slide_views(), 1);
}

/// The names of the slide bar's sliders.
const LOOKS: [&str; 4] = [
    "Slide brightness",
    "Slide contrast",
    "Slide opacity",
    "Data opacity over the slide",
];

#[test]
fn the_slide_bar_takes_a_second_row_only_where_one_is_too_narrow() {
    let dir = tempfile::tempdir().unwrap();
    marks().write(&dir.path().join("marks.zarr"));
    let mut h = of(result_on(dir.path(), "marks", 0.5));
    settle(&mut h);
    add(&mut h, &dir.path().join("marks.zarr"));
    let middle =
        |h: &Harness<'static, StudioApp>, name: &str| h.get_by_label(name).rect().center().y;
    // narrow: the sliders under the switch, all on one row
    let (switch, data) = (
        middle(&h, "Show the slide"),
        middle(&h, "Data opacity over the slide"),
    );
    assert!(data > switch + 20.0, "{switch} {data}");
    assert!((middle(&h, "Slide brightness") - data).abs() < 0.5);
    // wide: all on the switch's row
    h.set_size(egui::vec2(1920.0, 800.0));
    settle(&mut h);
    for name in LOOKS {
        let (at, switch) = (middle(&h, name), middle(&h, "Show the slide"));
        assert!((at - switch).abs() < 0.5, "{name}: {at} {switch}");
    }
}

#[test]
fn a_frame_takes_at_most_a_few_tiles_so_that_a_burst_does_not_stall_it() {
    use voxstrata_studio::tiles::{TILE_UPLOADS_PER_FRAME, TileLoader};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("marks.zarr");
    marks().write(&path);
    let store: std::sync::Arc<dyn voxstrata_io::zarr3::Store> =
        std::sync::Arc::new(voxstrata_io::zarr3::FsStore::new(&path));
    let slide = pollster::block_on(voxstrata_io::slide::Slide::open(store)).expect("the slide");
    let mut tiles = TileLoader::new();
    tiles.add_slide(1, Some(std::sync::Arc::new(slide)), None);
    // the nine tiles of level 0 and the four of level 1 asked for at once
    let mut wished = Vec::new();
    for (level, n) in [(0u8, 3u32), (1, 2)] {
        for row in 0..n {
            for col in 0..n {
                wished.push((
                    1,
                    voxstrata_render::TileKey {
                        level,
                        tile: [row, col],
                    },
                ));
            }
        }
    }
    tiles.request(&wished);
    // all read before a frame takes any
    let start = Instant::now();
    while tiles.ready() < wished.len() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{} read",
            tiles.ready()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    // a frame takes a few, the next frame is due at once while some wait, and none is lost
    let mut taken = 0;
    while taken < wished.len() {
        let frame = tiles.poll();
        assert!(
            !frame.is_empty() && frame.len() <= TILE_UPLOADS_PER_FRAME,
            "{}",
            frame.len()
        );
        assert!(frame.iter().all(|(_, _, t)| t.is_ok()));
        taken += frame.len();
        assert_eq!(tiles.pending(), wished.len() - taken);
        if taken < wished.len() {
            assert_eq!(tiles.next_due(), Some(Duration::ZERO));
        }
    }
    assert!(tiles.poll().is_empty());
}

/// The slide `marks` opened from `dir`.
fn opened(dir: &Path) -> std::sync::Arc<voxstrata_io::slide::Slide> {
    let store: std::sync::Arc<dyn voxstrata_io::zarr3::Store> =
        std::sync::Arc::new(voxstrata_io::zarr3::FsStore::new(dir.join("marks.zarr")));
    std::sync::Arc::new(pollster::block_on(voxstrata_io::slide::Slide::open(store)).unwrap())
}

#[test]
fn a_slide_whose_tiles_do_not_fit_the_gpu_is_said_and_never_read() {
    use voxstrata_studio::bridge::{SlideRefusal, SlideSpec};
    use voxstrata_studio::stage::Stage;
    let dir = tempfile::tempdir().unwrap();
    marks().write(&dir.path().join("marks.zarr"));
    // a GPU of textures of 100 pixels a side: a tile of 128 and its apron do not fit
    let mut gpu = InProcess::gpu();
    gpu.caps.limits.max_texture_dimension_2d = 100;
    let too_large = SlideRefusal::TooLarge {
        tile: [128, 128],
        most: 98,
    };
    let spec = SlideSpec {
        url: dir.path().join("marks.zarr").display().to_string(),
        token: None,
    };
    // on the window's thread: refused as it is added, no tile asked for
    let mut stage = Stage::local(&gpu, 1);
    let refused = stage.add_slide(1, opened(dir.path()), Some(spec.clone()));
    assert_eq!(refused, Err(too_large.clone()));
    assert_eq!(stage.tiles_pending(), 0);
    assert_eq!(
        voxstrata_studio::slide::refused("marks", &spec.url, &too_large),
        "The slide marks is not shown: its tiles of 128 by 128 pixels are larger than the GPU \
         draws, at most 98 pixels a side. Write the slide again in smaller tiles to show it."
    );
    // in a worker: the window says so once and lets the slide go
    let result = result_on(dir.path(), "marks", 0.5);
    let link = InProcess::on(gpu);
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&result, None).expect("the store opens");
            StudioApp::with_link(cc, dataset, std::rc::Rc::new(link)).expect("the window")
        });
    settle(&mut h);
    h.state_mut()
        .add_slide(&dir.path().join("marks.zarr").display().to_string());
    until(&mut h, "the refusal", |h| {
        says(h, |l| {
            l.starts_with("The slide marks is not shown: its tiles of 128 by 128")
        })
    });
    settle(&mut h);
    assert!(h.state().slide_name().is_none());
    assert!(
        h.state().report()["slide"].is_null(),
        "{}",
        h.state().report()["slide"]
    );
}

#[test]
fn a_slide_the_worker_cannot_open_is_said() {
    use voxstrata_studio::bridge::{FromWorker, SlideRefusal, SlideSpec, ToWorker};
    use voxstrata_studio::stage::Link;
    let dir = tempfile::tempdir().unwrap();
    marks().write(&dir.path().join("marks.zarr"));
    let slide = opened(dir.path());
    // the window opened it; where the worker reads it, it is gone
    let gone = dir.path().join("gone.zarr").display().to_string();
    let link = InProcess::new();
    link.send(&ToWorker::Slide {
        id: 1,
        generation: 5,
        pyramid: slide.pyramid(),
        spec: SlideSpec {
            url: gone.clone(),
            token: None,
        },
    });
    let why = link
        .receive()
        .into_iter()
        .find_map(|m| match m {
            FromWorker::SlideRefused {
                id: 1,
                generation: 5,
                why,
            } => Some(why),
            _ => None,
        })
        .expect("the worker says it does not show the slide");
    let SlideRefusal::Unopened(reason) = &why else {
        panic!("{why:?}");
    };
    let said = voxstrata_studio::slide::refused("gone", &gone, &why);
    assert!(
        said.starts_with(&format!("The slide {gone} could not be opened"))
            && said.contains(reason.trim_end_matches('.')),
        "{said}"
    );
    // through the window's stage: the refusal names the add it refused, not one after it
    let mut stage = voxstrata_studio::stage::Stage::remote(
        &InProcess::gpu(),
        std::rc::Rc::new(InProcess::new()),
    );
    let at = |url: &str| SlideSpec {
        url: url.to_owned(),
        token: None,
    };
    let first = stage.add_slide(1, slide.clone(), Some(at(&gone))).unwrap();
    let path = dir.path().join("marks.zarr").display().to_string();
    let second = stage.add_slide(1, slide, Some(at(&path))).unwrap();
    assert!(second > first);
    stage.receive();
    let refusals: Vec<(u64, u64)> = stage
        .take_slide_refusals()
        .into_iter()
        .map(|(id, generation, _)| (id, generation))
        .collect();
    assert_eq!(refusals, vec![(1, first)]);
}

#[test]
fn a_tile_read_but_not_of_its_size_is_said_once_and_not_read_again() {
    use voxstrata_studio::tiles::{TileLoader, malformed};
    let dir = tempfile::tempdir().unwrap();
    marks().write(&dir.path().join("marks.zarr"));
    let mut tiles = TileLoader::new();
    tiles.add_slide(1, Some(opened(dir.path())), None);
    let key = voxstrata_render::TileKey {
        level: 0,
        tile: [0, 0],
    };
    tiles.request(&[(1, key)]);
    let start = Instant::now();
    while tiles.ready() < 1 {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the tile is read"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(tiles.poll().len(), 1);
    // the GPU took it not: it failed for good, with why
    tiles.refuse(1, key, malformed());
    let failed = tiles.failed();
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0].2.to_string(),
        "a tile read is not of the size the slide's levels give it"
    );
    // asked for again, it is not read again
    tiles.request(&[(1, key)]);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(tiles.ready(), 0);
    assert_eq!(tiles.pending(), 0);
}

#[test]
fn another_slide_at_the_same_pixel_size_is_refused_naming_the_one_to_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("other.zarr");
    marks().named("other").write(&path);
    let store: std::sync::Arc<dyn voxstrata_io::zarr3::Store> =
        std::sync::Arc::new(voxstrata_io::zarr3::FsStore::new(&path));
    let other = pollster::block_on(voxstrata_io::slide::Slide::open(store)).unwrap();
    assert_eq!(other.name, "other");
    let frame = contracts::Slide {
        name: "marks".to_owned(),
        um_per_px: 0.5,
    };
    // the sizes do not tell them apart: not said
    assert_eq!(
        voxstrata_studio::slide::accept(Some(&frame), &other),
        Err(
            "The slide other is not shown: the store shown is in the frame of the slide marks. \
             Open the slide marks, which the store was made from."
                .to_owned()
        )
    );
}

#[test]
fn the_slides_look_restores_from_the_link_and_follows_it() {
    let dir = tempfile::tempdir().unwrap();
    let result = result_on(dir.path(), "marks", 0.5);
    let slide = dir.path().join("marks.zarr");
    marks().write(&slide);
    let link = format!(
        "store={}&slide={}&slide.shown=0&slide.opacity=0.4",
        result.display(),
        slide.display()
    );
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::open_link(cc, &link).expect("the window"));
    until(&mut h, "the slide shown", |h| {
        h.state().slide_name().is_some()
    });
    settle(&mut h);
    assert_eq!(h.state().slide_look(), Some((false, 0.4)));
    let address = h.state().address();
    assert!(
        address.ends_with("&slide.shown=0&slide.opacity=0.4"),
        "{address}"
    );
    // shown again: its link says so no more
    h.state_mut().show_slide(true);
    settle(&mut h);
    assert!(
        !h.state().address().contains("slide.shown"),
        "{}",
        h.state().address()
    );
}

//! The window on result/4 stores: meshes drawn as slices of their cells, cutaways and
//! iso-surfaces, by the window and by the render worker; a large store opens without holding a
//! frame.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::settle;
use egui_kittest::Harness;
use image::RgbaImage;
use voxstrata_doc::{Mode3d, RangeMode, ViewKind};
use voxstrata_io::testing::Result4Builder;
use voxstrata_studio::host::InProcess;
use voxstrata_studio::{Dataset, StudioApp};

/// The vessel store of the examples (3D, 553k tetrahedra), when present.
const VESSELS: &str =
    "/datam2/workspaces/voxstrata-examples/example-vessels-ged-308f3c9/run/result.zarr";

/// The vertex (i, j, k) of a lattice of `n`^3 cubes.
fn vertex(n: u32, i: u32, j: u32, k: u32) -> u32 {
    i + (n + 1) * (j + (n + 1) * k)
}

/// The faces of the lattice plane x = `i` of `n`^3 cubes, as the cubes' tetrahedra split it.
fn plane_x(n: u32, i: u32) -> Vec<[u32; 3]> {
    let v = |j, k| vertex(n, i, j, k);
    let mut faces = Vec::new();
    for k in 0..n {
        for j in 0..n {
            faces.push([v(j, k), v(j + 1, k), v(j + 1, k + 1)]);
            faces.push([v(j, k), v(j, k + 1), v(j + 1, k + 1)]);
        }
    }
    faces.iter_mut().for_each(|f| f.sort_unstable());
    faces
}

/// A store of 4^3 cubes of 10 um in `dir`: a field `glucose` of 1 everywhere, a field `ramp`
/// along x, a cell value `ATP` of each cube's number, and a wall `septum` at x = 20 um.
fn store(dir: &Path) -> Dataset {
    let path = dir.join("cubes.zarr");
    Result4Builder::cubes([4, 4, 4], 10.0, &[0.0, 60.0])
        .field("glucose", |_, _| 1.0)
        .field("ramp", |t, p| p[0] / 40.0 + f64::from(t))
        .cell_elements((0..64).collect())
        .cell_value("ATP", |_, cell| cell as f64)
        .facet_tag("septum", plane_x(4, 2))
        .write(&path);
    Dataset::open(&path, Some("glucose")).expect("the store")
}

fn window(dataset: Dataset) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset).expect("the window"))
}

fn remote(dataset: Dataset, link: InProcess) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::with_link(cc, dataset, std::rc::Rc::new(link)).expect("the window")
        })
}

/// Panel 0 shows `variable`, its range fixed to [0, 2] (a uniform field of 1 is mid-map).
fn show(h: &mut Harness<'static, StudioApp>, variable: &str) {
    let panel = &mut h.state_mut().document_mut().panels[0];
    panel.variable = variable.to_owned();
    panel.settings.range = RangeMode::Fixed { lo: 0.0, hi: 2.0 };
}

/// Put the slice at `at` um along its axis.
fn slice_at(h: &mut Harness<'static, StudioApp>, at: f64) {
    let slice = &mut h.state_mut().document_mut().shared.slice;
    slice.position_um[slice.axis.index()] = Some(at);
}

/// The pixels of `picture` that are not its background (its corner), as a box: the mesh.
fn mesh_rect(picture: &RgbaImage) -> [u32; 4] {
    let corner = *picture.get_pixel(0, 0);
    let mut rect = [u32::MAX, u32::MAX, 0, 0];
    for (x, y, p) in picture.enumerate_pixels() {
        if *p != corner {
            rect = [
                rect[0].min(x),
                rect[1].min(y),
                rect[2].max(x),
                rect[3].max(y),
            ];
        }
    }
    assert!(rect[0] < rect[2] && rect[1] < rect[3], "the mesh is drawn");
    rect
}

/// The luminance of a pixel, 0 to 255.
fn luminance(p: &image::Rgba<u8>) -> f32 {
    0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
}

/// The darkest pixel inside the mesh (`inset` pixels in from its box).
fn darkest(picture: &RgbaImage, inset: u32) -> f32 {
    let [x0, y0, x1, y1] = mesh_rect(picture);
    let mut least = f32::MAX;
    for y in y0 + inset..y1 - inset {
        for x in x0 + inset..x1 - inset {
            least = least.min(luminance(picture.get_pixel(x, y)));
        }
    }
    least
}

/// The pixels inside the mesh darker than its field by an edge's share at least.
fn edge_pixels(picture: &RgbaImage) -> usize {
    let [x0, y0, x1, y1] = mesh_rect(picture);
    let field = luminance(picture.get_pixel((x0 + x1) / 2 + 7, (y0 + y1) / 2 + 13));
    let mut n = 0;
    for y in y0 + 3..y1 - 3 {
        for x in x0 + 3..x1 - 3 {
            if luminance(picture.get_pixel(x, y)) < field - 8.0 {
                n += 1;
            }
        }
    }
    n
}

/// The pixels of `picture` within `tolerance` of `colour` (each channel).
fn of_colour(picture: &RgbaImage, colour: [u8; 3], tolerance: u8) -> Vec<(u32, u32)> {
    picture
        .enumerate_pixels()
        .filter(|(_, _, p)| (0..3).all(|c| p[c].abs_diff(colour[c]) <= tolerance))
        .map(|(x, y, _)| (x, y))
        .collect()
}

#[test]
fn a_3d_mesh_opens_in_the_window_on_a_slice_at_mid_height() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(store(dir.path()));
    settle(&mut h);
    assert_eq!(h.state().slice_position(), Some(20.0));
    let picture = h.state_mut().capture_panel(0).expect("the panel");
    let [x0, y0, x1, y1] = mesh_rect(&picture);
    // the 40 um square of the cut, fitted to the panel
    let (w, ht) = (x1 - x0, y1 - y0);
    assert!(w.abs_diff(ht) <= 2, "a square: {w} x {ht}");
    assert!(ht > picture.height() / 2);
    // where the window says its slice is, clear of its overlays and its scale bar
    let chrome = h.state().panel_chrome(0).expect("the panel's chrome");
    let slice = chrome.slice.expect("a slice");
    let at = slice.translate(-chrome.panel.min.to_vec2());
    for (k, (drawn, said)) in [
        (x0, at.left()),
        (y0, at.top()),
        (x1, at.right()),
        (y1, at.bottom()),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(
            (drawn as f32 - said).abs() <= 2.0,
            "edge {k}: drawn at {drawn}, said {said}"
        );
    }
    for (corner, r) in &chrome.overlays {
        assert!(!r.intersects(slice), "the {corner} overlay over the slice");
    }
    let bar = chrome.scale_bar.expect("a scale bar");
    assert!(!bar.intersects(slice), "the scale bar over the slice");
}

#[test]
fn thin_cuts_draw_their_edges_as_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(store(dir.path()));
    show(&mut h, "glucose");
    // a plane amid the cells: its cuts are of the cells' full size
    slice_at(&mut h, 25.0);
    settle(&mut h);
    let wide = h.state_mut().capture_panel(0).expect("the panel");
    let edge = darkest(&wide, 3);
    let field = luminance(wide.get_pixel(wide.width() / 2 + 7, wide.height() / 2 + 13));
    assert!(edge < field - 8.0, "the edges draw: {edge} on {field}");
    // a plane 0.05 um above a plane of vertices: the cells with an edge on that plane are cut
    // in slivers far thinner than a pixel, their sides each once and as one line, no darker
    // than one edge
    slice_at(&mut h, 20.05);
    settle(&mut h);
    let thin = h.state_mut().capture_panel(0).expect("the panel");
    let darkest_thin = darkest(&thin, 3);
    assert!(
        darkest_thin >= edge - 3.0,
        "the sides of a thin cut darken as one edge: {darkest_thin} against {edge}"
    );
    assert!(edge_pixels(&thin) > 0);
}

/// A mesh in the cutaway in both themes: its cut face unlit, in the legend's own colours, its
/// walls tinted by their tags, and under the colour bar the line which says the log's rule.
#[test]
fn a_mesh_in_the_cutaway_is_unlit_on_its_cut_and_tinted_on_its_walls() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("walls.zarr");
    Result4Builder::cubes([4, 4, 4], 10.0, &[0.0, 60.0])
        .field("ramp", |t, p| p[0] / 40.0 + f64::from(t))
        .facet_tag("inlet", plane_x(4, 0))
        .facet_tag("outlet", plane_x(4, 4))
        .facet_tag("septum", plane_x(4, 2))
        .write(&path);
    let mut h = window(Dataset::open(&path, Some("ramp")).expect("the store"));
    {
        let document = h.state_mut().document_mut();
        document.panels[0].settings.view = ViewKind::ThreeD;
        document.panels[0].settings.mode = Mode3d::Cutaway;
        document.panels[0].settings.log = Some(true);
    }
    slice_at(&mut h, 25.0);
    settle(&mut h);
    let mut results = egui_kittest::SnapshotResults::new();
    results.add(common::window_snapshot(&mut h, "studio_mesh_cutaway"));
    h.state_mut().set_light();
    settle(&mut h);
    results.add(common::window_snapshot(&mut h, "studio_mesh_cutaway_light"));
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

#[test]
fn edges_and_tags_draw() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(store(dir.path()));
    show(&mut h, "glucose");
    slice_at(&mut h, 25.0);
    settle(&mut h);
    // a mesh's edges are on by default
    assert_eq!(h.state().document().panels[0].settings.edges, None);
    let on = h.state_mut().capture_panel(0).expect("the panel");
    let septum = voxstrata_ui::tokens::TAG_COLOURS[0].to_array();
    let outline = of_colour(&on, [septum[0], septum[1], septum[2]], 24);
    assert!(
        outline.len() > 100,
        "the wall's outline in its colour: {} pixels",
        outline.len()
    );
    // the wall at x = 20 um, the middle of the mesh: a line down its middle
    let [x0, y0, x1, y1] = mesh_rect(&on);
    let middle = (x0 + x1) / 2;
    assert!(outline.iter().all(|&(x, _)| x.abs_diff(middle) <= 3));
    let (top, bottom) = outline
        .iter()
        .fold((u32::MAX, 0), |(t, b), &(_, y)| (t.min(y), b.max(y)));
    assert!(bottom - top > (y1 - y0) * 9 / 10, "along the whole mesh");
    let edges_on = edge_pixels(&on);
    assert!(edges_on > 200, "the cells' edges: {edges_on} pixels");

    // the edges off
    h.state_mut().document_mut().panels[0].settings.edges = Some(false);
    settle(&mut h);
    let off = h.state_mut().capture_panel(0).expect("the panel");
    // (the outline's halo stays)
    assert!(
        edge_pixels(&off) < edges_on / 4,
        "{} edge pixels without the edges",
        edge_pixels(&off)
    );
    // no tag shown: no outline
    h.state_mut().document_mut().panels[0].settings.tags = Some(Vec::new());
    settle(&mut h);
    let untagged = h.state_mut().capture_panel(0).expect("the panel");
    assert!(of_colour(&untagged, [septum[0], septum[1], septum[2]], 24).is_empty());

    // the light theme keeps the views dark: the tag's bright colour stays
    h.state_mut().document_mut().panels[0].settings.tags = None;
    h.state_mut().set_light();
    settle(&mut h);
    let light = h.state_mut().capture_panel(0).expect("the panel");
    assert!(of_colour(&light, [septum[0], septum[1], septum[2]], 24).len() > 100);
}

#[test]
fn edges_and_tags_draw_on_voxels() {
    use voxstrata_data::TagKind;
    // 32 x 32 x 4 voxels of 1 um: the field's domain the left half (x < 16); a vein's wall
    // (outside) on the two columns right of it, the outer cut (inside) on the first column, a
    // bead (a region) in the middle of the domain
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.zarr");
    voxstrata_io::testing::Result5Builder::new([32, 32, 4], 1.0, &[0.0])
        .field(
            "glucose",
            "mM",
            |_, _, _, x| {
                if x < 16 { 1.0 } else { f32::NAN }
            },
        )
        .tags(
            &[
                ("vein", TagKind::BoundaryOutside),
                ("cut", TagKind::BoundaryInside),
                ("bead", TagKind::Region),
            ],
            |_, y, x| match x {
                0 => 2,
                16 | 17 => 1,
                6..10 if (12..20).contains(&y) => 4,
                _ => 0,
            },
        )
        .domain(|_, _, x| x < 16)
        .write(&path);
    let mut h = window(Dataset::open(&path, Some("glucose")).expect("the store"));
    show(&mut h, "glucose");
    settle(&mut h);
    let rgb = |k: usize| {
        let c = voxstrata_ui::tokens::TAG_COLOURS[k].to_array();
        [c[0], c[1], c[2]]
    };
    let on = h.state_mut().capture_panel(0).expect("the panel");
    let [x0, y0, x1, y1] = mesh_rect(&on);
    let (vein, cut, bead) = (
        of_colour(&on, rgb(0), 24),
        of_colour(&on, rgb(1), 24),
        of_colour(&on, rgb(2), 24),
    );
    // the drawn: the domain, 16 voxels wide; the outlines on its sides, their ends round its
    // corners (between the voxels' centres) within a voxel of them
    // (rounded up: the corners round within a voxel at any fitted size)
    let voxel = (x1 - x0 + 1).div_ceil(16);
    let span = |p: &[(u32, u32)]| {
        p.iter()
            .fold((u32::MAX, 0), |(t, b), &(_, y)| (t.min(y), b.max(y)))
    };
    assert!(
        vein.len() > 100,
        "the wall's outline: {} pixels",
        vein.len()
    );
    assert!(
        vein.iter().all(|&(x, _)| x.abs_diff(x1) <= voxel),
        "along the domain's right side"
    );
    let (top, bottom) = span(&vein);
    assert!(bottom - top > (y1 - y0) * 9 / 10, "along the whole side");
    assert!(cut.len() > 100, "the cut's outline: {} pixels", cut.len());
    assert!(
        cut.iter().all(|&(x, _)| x.abs_diff(x0) <= voxel),
        "along the left side"
    );
    let (top, bottom) = span(&cut);
    assert!(bottom - top > (y1 - y0) * 9 / 10, "along the whole side");
    assert!(bead.is_empty(), "a region tag has no outline");
    // a tag left out: no outline of it, the others stay
    h.state_mut().document_mut().panels[0].settings.tags = Some(vec!["cut".to_owned()]);
    settle(&mut h);
    let some = h.state_mut().capture_panel(0).expect("the panel");
    assert!(of_colour(&some, rgb(0), 24).is_empty());
    assert!(of_colour(&some, rgb(1), 24).len() > 100);
    // on the cut face of the 3D cutaway too
    h.state_mut().document_mut().panels[0].settings.tags = None;
    h.state_mut().set_all_3d();
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Cutaway;
    settle(&mut h);
    let cutaway = h.state_mut().capture_panel(0).expect("the panel");
    assert!(
        of_colour(&cutaway, rgb(0), 24).len() > 50,
        "the wall on the cut face"
    );
}

#[test]
fn the_tags_take_the_tokens_colours_outside_studio() {
    // voxstrata-batch and a presenter of no host draw with the tokens' tag colours, which the
    // presenter's default look mirrors (it does not depend on voxstrata-ui)
    let look = voxstrata_doc::present::Look::default();
    assert_eq!(look.tags, voxstrata_studio::mesh::tag_colours());
}

#[test]
fn iso_of_cell_values_says_so_in_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(store(dir.path()));
    h.state_mut().set_all_3d();
    {
        let doc = h.state_mut().document_mut();
        doc.panels[0].variable = "cells.ATP".to_owned();
        doc.panels[0].settings.mode = Mode3d::Iso;
    }
    settle(&mut h);
    assert_eq!(
        h.state().mesh_legend(0).as_deref(),
        Some("Iso-surfaces of the mean of the cells at the vertices.")
    );
    use egui_kittest::kittest::Queryable;
    assert!(
        h.query_by_label("Iso-surfaces of the mean of the cells at the vertices.")
            .is_some(),
        "the legend says so"
    );
    // a field's iso-surfaces say nothing of cells
    h.state_mut().document_mut().panels[0].variable = "ramp".to_owned();
    settle(&mut h);
    assert_eq!(h.state().mesh_legend(0), None);
}

#[test]
fn a_panel_drawn_by_the_worker_matches_the_window_on_a_mesh() {
    let dir = tempfile::tempdir().unwrap();
    for three_d in [false, true] {
        let mut h = window(store(dir.path()));
        show(&mut h, "ramp");
        if three_d {
            h.state_mut().set_all_3d();
        }
        settle(&mut h);
        let mine = h.state_mut().capture_panel(0).expect("the panel's picture");

        let link = InProcess::new();
        let host = link.host();
        let mut h = remote(store(dir.path()), link);
        show(&mut h, "ramp");
        if three_d {
            h.state_mut().set_all_3d();
        }
        settle(&mut h);
        let theirs = host.borrow_mut().capture(0).expect("the worker's picture");
        assert_eq!(mine.dimensions(), theirs.dimensions());
        let corner = *mine.get_pixel(0, 0);
        assert!(
            mine.pixels().any(|p| *p != corner),
            "the panel shows the mesh"
        );
        assert!(
            mine == theirs,
            "the worker draws the mesh as the window does (3D: {three_d})"
        );
    }
}

#[test]
fn the_worker_draws_its_surfaces_again_on_a_new_device() {
    let dir = tempfile::tempdir().unwrap();
    let link = InProcess::new();
    let host = link.host();
    let mut h = remote(store(dir.path()), link);
    show(&mut h, "ramp");
    settle(&mut h);
    let before = host.borrow_mut().capture(0).expect("the worker's picture");
    h.state_mut().lose_worker_device();
    settle(&mut h);
    let after = host.borrow_mut().capture(0).expect("the worker's picture");
    assert!(before == after, "the surfaces and their values come back");
}

/// Open `dataset` in the window and draw it in 2D, then in 3D, until it settles: the window's
/// thread neither decodes a chunk nor works on the mesh (its copy for the kernels, cuts,
/// surfaces, values, iso-surfaces) meanwhile, and no frame takes long.
fn opens_off_the_window_thread(dataset: Dataset) {
    let work = voxstrata_pipeline::mesh::mesh_work_here();
    let decoded = voxstrata_io::zarr3::chunks_decoded_here();
    let mut h = window(dataset);
    let mut longest = Duration::ZERO;
    let mut frames = 0;
    let start = Instant::now();
    let mut opened = |h: &mut Harness<'static, StudioApp>, view: ViewKind| {
        while start.elapsed() < Duration::from_secs(300) {
            let t = Instant::now();
            h.step();
            longest = longest.max(t.elapsed());
            frames += 1;
            if h.state().settled() && !h.ctx.has_requested_repaint() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let picture = h.state_mut().capture_panel(0).expect("the panel");
        let corner = *picture.get_pixel(0, 0);
        assert!(
            picture.pixels().filter(|p| **p != corner).count() > 1000,
            "{view:?}: the mesh is drawn"
        );
    };
    opened(&mut h, ViewKind::TwoD);
    h.state_mut().set_all_3d();
    opened(&mut h, ViewKind::ThreeD);
    assert_eq!(
        voxstrata_pipeline::mesh::mesh_work_here(),
        work,
        "no work on the mesh on the window's thread"
    );
    assert_eq!(
        voxstrata_io::zarr3::chunks_decoded_here(),
        decoded,
        "no chunk decoded on the window's thread"
    );
    // a sanity bound only (debug builds, a software adapter): the work is elsewhere
    assert!(
        longest < Duration::from_secs(2),
        "the longest of {frames} frames took {longest:?}"
    );
}

#[test]
fn a_mesh_store_opens_with_its_work_off_the_window_thread() {
    let dir = tempfile::tempdir().expect("a directory");
    opens_off_the_window_thread(store(dir.path()));
}

#[test]
fn the_vessel_store_opens_with_its_work_off_the_window_thread() {
    if !Path::new(VESSELS).exists() {
        eprintln!("skipped: {VESSELS} is not here");
        return;
    }
    opens_off_the_window_thread(Dataset::open(Path::new(VESSELS), None).expect("the vessel store"));
}

/// The store of `inner`, whose values of `ramp` cannot be read: reading them panics.
struct Panicking(std::sync::Arc<dyn voxstrata_data::mesh::MeshSource>);

impl voxstrata_data::mesh::MeshSource for Panicking {
    fn mesh(&self) -> std::sync::Arc<voxstrata_data::mesh::FemMesh> {
        self.0.mesh()
    }
    fn times(&self) -> Vec<f64> {
        self.0.times()
    }
    fn written(&self) -> u32 {
        self.0.written()
    }
    fn variables(&self) -> Vec<voxstrata_data::mesh::MeshVar> {
        self.0.variables()
    }
    fn values(
        &self,
        var: &str,
        time: u32,
    ) -> voxstrata_data::BoxFuture<'_, Result<std::sync::Arc<[f64]>, voxstrata_data::DataError>>
    {
        assert!(var != "fields/ramp", "a fault in the reader");
        self.0.values(var, time)
    }
    fn extent(&self, var: &str, time: Option<u32>) -> Option<[f64; 2]> {
        self.0.extent(var, time)
    }
    fn cell_of_value(&self) -> std::sync::Arc<[u32]> {
        self.0.cell_of_value()
    }
    fn refresh(&self) -> voxstrata_data::BoxFuture<'_, Result<bool, voxstrata_data::DataError>> {
        self.0.refresh()
    }
}

#[test]
fn a_piece_whose_making_panics_is_said_and_the_panel_settles() {
    use std::sync::Arc;
    use voxstrata_doc::present::{Presenter, Sources, ViewPort};
    let dir = tempfile::tempdir().expect("a directory");
    let dataset = store(dir.path());
    let source: Arc<dyn voxstrata_data::mesh::MeshSource> =
        Arc::new(Panicking(dataset.mesh().expect("a mesh")));
    let gpu = pollster::block_on(voxstrata_render::Gpu::headless()).expect("a GPU");
    let mut doc = voxstrata_doc::Document::new(None);
    doc.panels = vec![voxstrata_doc::Panel {
        variable: "ramp".into(),
        settings: Default::default(),
    }];
    doc.resolve_vars(&voxstrata_doc::present::mesh_images(&source.variables()));
    let mut presenter = Presenter::new(&doc, Sources::new());
    presenter.set_mesh(Some(source.clone()));
    let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let wake = {
        let woken = woken.clone();
        Arc::new(move || {
            woken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })
    };
    let mut jobs = voxstrata_studio::mesh::MeshJobs::new(source, None, &gpu, wake);
    let port = ViewPort {
        panel: 0,
        size: [400, 300],
        scale: 1.0,
        clear: ViewPort::CLEAR,
    };
    let start = Instant::now();
    let notes = loop {
        let (_, _, notes) = presenter.frame(&doc, &[port]);
        let _ = presenter.take_mesh_updates();
        let settled = !jobs.busy() && presenter.mesh_settled();
        jobs.update(&mut presenter);
        if settled {
            break notes;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the panel never settles"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let said: Vec<&str> = notes.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        said,
        ["Studio could not make the values: a fault in the reader."]
    );
    assert!(
        woken.load(std::sync::atomic::Ordering::SeqCst) > 0,
        "the window was woken"
    );
}

#[test]
fn a_mesh_is_exported_off_the_window_thread_from_the_pieces_it_made() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::Queryable;
    let dir = tempfile::tempdir().expect("a directory");
    let dataset = store(dir.path());
    let export_dir = dir.path().to_owned();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::new(cc, dataset)
                .expect("the window")
                .with_export_dir(export_dir)
        });
    h.state_mut().set_all_3d();
    settle(&mut h);
    let work = voxstrata_pipeline::mesh::mesh_work_here();
    let decoded = voxstrata_io::zarr3::chunks_decoded_here();
    h.get_by_role_and_label(Role::Button, "Search commands")
        .click();
    settle(&mut h);
    h.get_by_role(Role::TextInput).type_text("Export picture");
    settle(&mut h);
    h.key_press(egui::Key::Enter);
    let start = Instant::now();
    while h.query_by_label_contains("Saved ").is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "no export was said"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(voxstrata_pipeline::mesh::mesh_work_here(), work);
    assert_eq!(voxstrata_io::zarr3::chunks_decoded_here(), decoded);
    let png = dir.path().join("cubes-t0.png");
    let picture = image::open(&png).expect("the picture written").to_rgba8();
    let corner = *picture.get_pixel(0, 0);
    assert!(picture.pixels().filter(|p| **p != corner).count() > 1000);
}

#[test]
fn the_inspector_gives_a_mesh_variable_its_units_and_range() {
    use egui_kittest::kittest::Queryable;
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("flow.zarr");
    // the pressure from 0 to 4000 Pa along x
    Result4Builder::cubes([4, 4, 4], 10.0, &[0.0, 60.0])
        .field("glucose", |_, _| 1.0)
        .flow(|p| 100.0 * p[0], |_| [0.0; 3])
        .write(&path);
    let mut h = window(Dataset::open(&path, Some("glucose")).expect("the store"));
    h.state_mut().document_mut().panels[0].variable = "pressure".into();
    settle(&mut h);
    assert!(
        h.query_by_label("Pa").is_some(),
        "the unit line under Range"
    );
    // a drag of 40 points moves the end of the range by a tenth of the range's span a hundred
    let to = h.get_by_label("Range to").rect();
    let from = egui::pos2(to.center().x as f32, to.center().y as f32);
    h.hover_at(from);
    h.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    for dx in 1..=40 {
        h.hover_at(from + egui::vec2(dx as f32, 0.0));
        h.step();
    }
    let at = from + egui::vec2(40.0, 0.0);
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    settle(&mut h);
    let range = h.state_mut().document_mut().panels[0].settings.range;
    let RangeMode::Fixed { lo, hi } = range else {
        panic!("a fixed range: {range:?}");
    };
    assert_eq!(lo, 0.0);
    assert!((hi - 4400.0).abs() < 50.0, "dragged to {hi}");
}

#[test]
fn the_volume_mode_draws_a_3d_mesh() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    let dir = tempfile::tempdir().expect("a directory");
    let mut h = window(store(dir.path()));
    h.state_mut().set_all_3d();
    show(&mut h, "ramp");
    settle(&mut h);
    let volume = h.get_by_role_and_label(Role::Tab, "Volume");
    assert!(
        !volume.accesskit_node().is_disabled(),
        "the Volume tab is on"
    );
    volume.click();
    settle(&mut h);
    assert_eq!(h.state().document().panels[0].settings.mode, Mode3d::Volume);
    let notes = h.state().notes();
    assert!(notes.is_empty(), "nothing to say: {notes:?}");
    // the volume of the ramp: its colours, and nothing of the cutaway's surface
    let picture = h.state_mut().capture_panel(0).expect("the panel");
    let colours: std::collections::HashSet<_> = picture.pixels().map(|p| p.0).collect();
    assert!(colours.len() > 50, "the ramp's colours: {}", colours.len());
    assert_eq!(h.state().mesh_legend(0), None);
    // a cell value's volume is of the means at the vertices, and the legend says so
    show(&mut h, "cells.ATP");
    h.state_mut().document_mut().panels[0].settings.range = RangeMode::Fixed { lo: 0.0, hi: 64.0 };
    settle(&mut h);
    assert_eq!(
        h.state().mesh_legend(0).as_deref(),
        Some("The volume of the mean of the cells at the vertices.")
    );
    let atp = h.state_mut().capture_panel(0).expect("the panel");
    assert_ne!(atp, picture, "the cell value's volume, not the ramp's");
}

#[test]
fn a_document_in_the_volume_mode_opens_a_mesh_in_the_volume_mode() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, Queryable};
    let dir = tempfile::tempdir().expect("a directory");
    let mut h = window(store(dir.path()));
    // a document given (not clicked): its panels in 3D, in the volume mode
    h.state_mut().set_all_3d();
    for panel in &mut h.state_mut().document_mut().panels {
        panel.settings.mode = Mode3d::Volume;
    }
    settle(&mut h);
    assert_eq!(
        h.state().document().panels[0].settings.mode,
        Mode3d::Volume,
        "a mode the store has"
    );
    // egui says a chosen tab is toggled (in the slice bar and the panel's settings alike)
    let tabs: Vec<_> = h.query_all_by_role_and_label(Role::Tab, "Volume").collect();
    assert!(!tabs.is_empty(), "the Volume tabs are shown");
    for tab in tabs {
        let toggled = tab.accesskit_node().toggled();
        assert_eq!(toggled, Some(egui::accesskit::Toggled::True));
    }
}

#[test]
fn the_mesh_switch_hides_everything_of_the_mesh() {
    use egui_kittest::kittest::Queryable;
    let dir = tempfile::tempdir().expect("a directory");
    let mut h = window(store(dir.path()));
    show(&mut h, "ramp");
    slice_at(&mut h, 25.0);
    settle(&mut h);
    let septum = voxstrata_ui::tokens::TAG_COLOURS[0].to_array();
    let septum = [septum[0], septum[1], septum[2]];
    let drawn = |p: &RgbaImage| {
        let corner = *p.get_pixel(0, 0);
        p.pixels().filter(|q| **q != corner).count()
    };
    let on = h.state_mut().capture_panel(0).expect("the panel");
    assert!(of_colour(&on, septum, 24).len() > 100, "the outline drawn");
    h.get_by_label("Show mesh").click();
    settle(&mut h);
    let off = h.state_mut().capture_panel(0).expect("the panel");
    assert!(of_colour(&off, septum, 24).is_empty(), "no outline");
    assert!(
        drawn(&off) < drawn(&on) / 50,
        "nothing of the mesh: {}",
        drawn(&off)
    );
    // in 3D, its iso-surfaces too (the bounds stay)
    h.state_mut().set_all_3d();
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Iso;
    settle(&mut h);
    let iso_off = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_label("Show mesh").click();
    settle(&mut h);
    let iso_on = h.state_mut().capture_panel(0).expect("the panel");
    assert!(
        drawn(&iso_off) < drawn(&iso_on) / 10,
        "{} pixels drawn hidden, {} shown",
        drawn(&iso_off),
        drawn(&iso_on)
    );
}

#[test]
fn the_status_bar_says_what_the_device_holds_of_a_mesh() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let dir = tempfile::tempdir().expect("a directory");
    let said = |h: &Harness<'static, StudioApp>| {
        let surfaces = h
            .query_by_label_contains("surfaces ")
            .and_then(|n| {
                n.accesskit_node()
                    .label()
                    .or_else(|| n.accesskit_node().value())
            })
            .unwrap_or_default();
        (surfaces, h.query_by_label_contains("bricks").is_some())
    };
    let mut h = window(store(dir.path()));
    settle(&mut h);
    let (surfaces, bricks) = said(&h);
    assert!(surfaces.ends_with("KiB"), "{surfaces:?}");
    assert!(!bricks, "nothing of bricks");
    // the worker says it too
    let mut h = remote(store(dir.path()), InProcess::new());
    settle(&mut h);
    let (theirs, bricks) = said(&h);
    assert_eq!(theirs, surfaces);
    assert!(!bricks);
}

#[test]
fn a_mesh_of_triangles_offers_no_iso_surfaces() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("squares.zarr");
    Result4Builder::squares([4, 3], 10.0, &[0.0])
        .field("glucose", |_, p| p[0])
        .write(&path);
    let mut h = window(Dataset::open(&path, None).expect("the store"));
    h.state_mut().set_all_3d();
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Iso;
    settle(&mut h);
    use egui_kittest::kittest::Queryable;
    assert!(
        h.query_by_label("Iso-surfaces").is_none(),
        "a mesh of triangles draws no iso-surfaces"
    );
    // a 3D mesh does
    let dir = tempfile::tempdir().unwrap();
    let mut h = window(store(dir.path()));
    h.state_mut().set_all_3d();
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Iso;
    settle(&mut h);
    assert!(h.query_by_label("Iso-surfaces").is_some());
}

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
        .wgpu()
        .build_eframe(move |cc| StudioApp::new(cc, dataset).expect("the window"))
}

fn remote(dataset: Dataset, link: InProcess) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu()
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
    let septum = voxstrata_ui::tokens::TAG_COLOURS[0].1.to_array();
    let outline = of_colour(&on, [septum[0], septum[1], septum[2]], 24);
    assert!(
        outline.len() > 100,
        "the wall's outline in its colour of the dark theme: {} pixels",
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
fn the_tags_take_the_dark_themes_colours_outside_studio() {
    // voxstrata-batch and a presenter of no host draw with the dark theme's tag colours
    let look = voxstrata_doc::present::Look::default();
    assert_eq!(look.tags, voxstrata_studio::mesh::tag_colours(true));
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

#[test]
fn the_vessel_store_opens_without_holding_a_frame() {
    if !Path::new(VESSELS).exists() {
        eprintln!("skipped: {VESSELS} is not here");
        return;
    }
    let dataset = Dataset::open(Path::new(VESSELS), None).expect("the vessel store");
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
            picture.pixels().filter(|p| **p != corner).count() > 10_000,
            "{view:?}: the mesh is drawn"
        );
    };
    opened(&mut h, ViewKind::TwoD);
    h.state_mut().set_all_3d();
    opened(&mut h, ViewKind::ThreeD);
    assert!(
        longest < Duration::from_millis(50),
        "the longest of {frames} frames took {longest:?}"
    );
}

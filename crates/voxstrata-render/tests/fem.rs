//! FEM surfaces: triangles of a mesh's boundary or of a cut, coloured by P1 values interpolated
//! per pixel or by cell values flat, with edges from their barycentric coordinates, tinted walls,
//! the light at the camera, a clip, missing values and picks naming the cell.

mod common;

use glam::Vec3;
use voxstrata_render::volume::{BRICK, Brick, BrickKey, VolumeGrid};
use voxstrata_render::{
    Axis, Budgets, Camera, Clip, Colormap, EdgeStyle, FemError, FemGeometry, FemLayer, FemValues,
    Layer, LayerKind, Projection, RenderScene, Renderer, Scale, Side, SliceLayer, View,
};

const FEM: u64 = 5;
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const GREY: [f32; 4] = [0.5, 0.5, 0.5, 1.0];

/// A square of `n` x `n` squares over x, y in 0..`size` at height `z`, each split along its
/// diagonal into two triangles counterclockwise seen from above; the cell of each triangle is
/// its index; the edges given are the square's outline.
fn grid_mesh(n: u32, size: f32, z: f32) -> FemGeometry {
    let step = size / n as f32;
    let mut positions = Vec::new();
    for j in 0..=n {
        for i in 0..=n {
            positions.push([i as f32 * step, j as f32 * step, z]);
        }
    }
    let at = |i: u32, j: u32| j * (n + 1) + i;
    let mut triangles = Vec::new();
    for j in 0..n {
        for i in 0..n {
            triangles.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            triangles.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
    let mut edges = Vec::new();
    for k in 0..n {
        edges.push([at(k, 0), at(k + 1, 0)]);
        edges.push([at(k, n), at(k + 1, n)]);
        edges.push([at(0, k), at(0, k + 1)]);
        edges.push([at(n, k), at(n, k + 1)]);
    }
    let count = triangles.len() as u32;
    FemGeometry {
        positions,
        cell_of: (0..count).collect(),
        tags: vec![0; count as usize],
        boundary: count,
        triangles,
        edges,
    }
}

/// Looking down z at the middle of a 32 x 32 square from above, x right and y up.
fn from_above() -> Camera {
    Camera {
        eye: Vec3::new(16.0, 16.0, 300.0),
        target: Vec3::new(16.0, 16.0, 0.0),
        up: Vec3::Y,
        projection: Projection::Orthographic {
            height: 32.0,
            near: 1.0,
            far: 1000.0,
        },
    }
}

/// Looking up z at the same square from below, x right and y down.
fn from_below() -> Camera {
    Camera {
        eye: Vec3::new(16.0, 16.0, -300.0),
        target: Vec3::new(16.0, 16.0, 0.0),
        up: -Vec3::Y,
        projection: Projection::Orthographic {
            height: 32.0,
            near: 1.0,
            far: 1000.0,
        },
    }
}

fn scene(camera: Camera, layers: Vec<Layer>) -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera,
            background: BLACK,
            layers: layers.iter().map(|l| l.id).collect(),
            volume_scale: 1.0,
        }],
        layers,
    }
}

/// A layer of the surface FEM, unlit, without edges, tags or clip, on viridis over 0..1.
fn fem() -> FemLayer {
    FemLayer {
        fem: FEM,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Viridis,
        edges: EdgeStyle::Off,
        tags_shown: 0,
        tag_tint: false,
        tag_colours: Vec::new(),
        lit: false,
        opacity: 1.0,
        clip: None,
        missing: GREY,
        on_surface: false,
    }
}

fn layer(f: FemLayer) -> Layer {
    Layer {
        id: 2,
        visible: true,
        kind: LayerKind::Fem(f),
    }
}

fn shot(
    gpu: &voxstrata_render::Gpu,
    r: &mut Renderer,
    camera: Camera,
    layers: Vec<Layer>,
    size: u32,
) -> image::RgbaImage {
    pollster::block_on(r.capture(gpu, &scene(camera, layers), 1, (size, size)))
}

/// Surface [`FEM`] of a renderer, given as the tests give it: each must be taken.
trait Surface {
    fn add(&mut self, gpu: &voxstrata_render::Gpu, g: &FemGeometry);
    fn set(&mut self, gpu: &voxstrata_render::Gpu, values: FemValues<'_>);
}

impl Surface for Renderer {
    fn add(&mut self, gpu: &voxstrata_render::Gpu, g: &FemGeometry) {
        self.add_fem(gpu, FEM, g).expect("the surface is taken");
    }

    fn set(&mut self, gpu: &voxstrata_render::Gpu, values: FemValues<'_>) {
        self.set_fem_values(gpu, FEM, values)
            .expect("the values are taken");
    }
}

fn renderer(gpu: &voxstrata_render::Gpu) -> Renderer {
    Renderer::with_budgets(gpu, Budgets::for_caps(&gpu.caps, false))
}

fn rgb(img: &image::RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let p = img.get_pixel(x, y).0;
    [p[0], p[1], p[2]]
}

/// The 8-bit sRGB colour of place `t` of `map`.
fn colour(map: Colormap, t: f32) -> [u8; 3] {
    map.sample(t).map(|c| (c * 255.0).round() as u8)
}

fn close(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.abs_diff(*y) <= tolerance)
}

/// The pixel of world point (x, y) in a view from above of `size` px (32 world units tall).
fn pixel(x: f32, y: f32, size: u32) -> (u32, u32) {
    let s = size as f32 / 32.0;
    ((x * s) as u32, (size as f32 - y * s) as u32)
}

/// The P1 values of `g` at its positions: `f(x, y)`.
fn nodal(g: &FemGeometry, f: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    g.positions.iter().map(|p| f(p[0], p[1])).collect()
}

#[test]
fn renders_a_nodal_field() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid_mesh(4, 32.0, 0.0);
    r.add(&gpu, &g);
    // a field linear in x is its own P1 interpolant: each pixel shows its own place
    r.set(&gpu, FemValues::Nodal(&nodal(&g, |x, _| x / 32.0)));
    let img = shot(&gpu, &mut r, from_above(), vec![layer(fem())], 64);
    for px in (1..64).step_by(3) {
        let x = (px as f32 + 0.5) / 2.0;
        for py in [5, 30, 51] {
            let got = rgb(&img, px, py);
            let want = colour(Colormap::Viridis, x / 32.0);
            assert!(close(got, want, 2), "{got:?} against {want:?} at x {x}");
        }
    }
    // a field of x y bends inside the squares as the P1 interpolant of each triangle does
    let values = nodal(&g, |x, y| x * y / 1024.0);
    r.set(&gpu, FemValues::Nodal(&values));
    let edges = FemLayer {
        edges: EdgeStyle::All,
        ..fem()
    };
    let img = shot(&gpu, &mut r, from_above(), vec![layer(edges)], 64);
    // the centre of the lower right triangle of the square at (8..16, 8..16): the mean of its
    // corners (8, 8), (16, 8) and (16, 16)
    let t = (64.0 + 128.0 + 256.0) / 3.0 / 1024.0;
    let (px, py) = pixel(13.33, 10.67, 64);
    assert!(close(rgb(&img, px, py), colour(Colormap::Viridis, t), 3));
    common::assert_golden(&gpu, "fem_nodal", &img, 3, 0.01);
}

#[test]
fn renders_cell_values_flat() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid_mesh(4, 32.0, 0.0);
    r.add(&gpu, &g);
    // one value per cell: the cells are the triangles, each flat in the colour of its value
    let values: Vec<f32> = (0..32).map(|c| c as f32 / 31.0).collect();
    r.set(&gpu, FemValues::PerCell(&values));
    let edges = FemLayer {
        edges: EdgeStyle::All,
        ..fem()
    };
    let img = shot(&gpu, &mut r, from_above(), vec![layer(edges)], 64);
    for j in 0..4 {
        for i in 0..4 {
            let (x0, y0) = (i as f32 * 8.0, j as f32 * 8.0);
            // the centres of its lower right and upper left triangles, and points beside them
            for (k, (cx, cy)) in [(x0 + 5.33, y0 + 2.67), (x0 + 2.67, y0 + 5.33)]
                .into_iter()
                .enumerate()
            {
                let cell = 2 * (4 * j + i) + k;
                let want = colour(Colormap::Viridis, cell as f32 / 31.0);
                for (dx, dy) in [(0.0, 0.0), (0.7, -0.3), (-0.4, 0.5)] {
                    let (px, py) = pixel(cx + dx, cy + dy, 64);
                    let got = rgb(&img, px, py);
                    assert!(
                        close(got, want, 2),
                        "{got:?} against {want:?} in cell {cell}"
                    );
                }
            }
        }
    }
    common::assert_golden(&gpu, "fem_cells", &img, 3, 0.01);
    // a cell's value indexes by the triangle's cell: two triangles of one cell show one colour
    let mut shared = g.clone();
    shared.cell_of = (0..32).map(|t| t / 2).collect();
    r.add(&gpu, &shared);
    let values: Vec<f32> = (0..16).map(|c| c as f32 / 15.0).collect();
    r.set(&gpu, FemValues::PerCell(&values));
    let img = shot(&gpu, &mut r, from_above(), vec![layer(fem())], 64);
    let (a, b) = (pixel(13.3, 10.7, 64), pixel(10.7, 13.3, 64));
    assert_eq!(rgb(&img, a.0, a.1), rgb(&img, b.0, b.1));
    assert!(close(
        rgb(&img, a.0, a.1),
        colour(Colormap::Viridis, 5.0 / 15.0),
        2
    ));
}

#[test]
fn a_range_narrower_than_the_data_saturates_where_the_field_does() {
    let gpu = common::gpu();
    // the field x / 32 over a 32 x 32 square; at one pixel a unit, pixel x shows (x + 0.5) / 32,
    // on the mesh as in a voxel slice of the same field
    let narrow = Scale::Linear { lo: 0.25, hi: 0.75 };
    let mut r = common::resident(
        &gpu,
        4,
        VolumeGrid::new([32, 32, 1], 1, 1.0, Vec3::ZERO),
        0,
        &|v: [u32; 3]| (v[0] as f32 + 0.5) / 32.0,
    );
    let slice = Layer {
        id: 3,
        visible: true,
        kind: LayerKind::Slice(SliceLayer {
            volume: 4,
            time: 0,
            axis: Axis::Z,
            position: 0.5,
            level: 0,
            scale: narrow,
            colormap: Colormap::Magma,
            edges: false,
            opacity: 1.0,
        }),
    };
    let voxels = shot(&gpu, &mut r, from_above(), vec![slice], 32);
    let g = grid_mesh(4, 32.0, 0.5);
    r.add(&gpu, &g);
    r.set(&gpu, FemValues::Nodal(&nodal(&g, |x, _| x / 32.0)));
    let on_mesh = FemLayer {
        scale: narrow,
        colormap: Colormap::Magma,
        ..fem()
    };
    let mesh = shot(&gpu, &mut r, from_above(), vec![layer(on_mesh)], 32);
    let (first, last) = (colour(Colormap::Magma, 0.0), colour(Colormap::Magma, 1.0));
    for (name, img) in [("mesh", &mesh), ("voxels", &voxels)] {
        for px in 0..32u32 {
            let v = (px as f32 + 0.5) / 32.0;
            let got = rgb(img, px, 12);
            let want = colour(Colormap::Magma, narrow.map(v).expect("a value"));
            assert!(
                close(got, want, 2),
                "{name}: {got:?} against {want:?} at {v}"
            );
            // below the range the first colour, above it the last, exactly where the field is
            if v < 0.25 {
                assert!(close(got, first, 1), "{name} below at {v}: {got:?}");
            }
            if v > 0.75 {
                assert!(close(got, last, 1), "{name} above at {v}: {got:?}");
            }
        }
    }
    // a value takes the same colour on a mesh as in a voxel slice
    for px in 0..32u32 {
        let (a, b) = (rgb(&mesh, px, 20), rgb(&voxels, px, 20));
        assert!(close(a, b, 1), "{a:?} against {b:?} at pixel {px}");
    }
    // a constant field on a range of no width (an auto range of it) takes the middle colour, as
    // `Scale::map` says, on the mesh as on the voxels
    let flat = Scale::Linear { lo: 0.4, hi: 0.4 };
    let mut r = common::resident(
        &gpu,
        4,
        VolumeGrid::new([32, 32, 1], 1, 1.0, Vec3::ZERO),
        0,
        &|_| 0.4,
    );
    let flat_slice = |scale| Layer {
        id: 3,
        visible: true,
        kind: LayerKind::Slice(SliceLayer {
            volume: 4,
            time: 0,
            axis: Axis::Z,
            position: 0.5,
            level: 0,
            scale,
            colormap: Colormap::Magma,
            edges: false,
            opacity: 1.0,
        }),
    };
    r.add(&gpu, &g);
    r.set(&gpu, FemValues::Nodal(&vec![0.4; g.positions.len()]));
    let on_mesh = |scale| FemLayer {
        scale,
        colormap: Colormap::Magma,
        ..fem()
    };
    let middle = colour(Colormap::Magma, 0.5);
    // a log scale of no width as well
    for flat in [flat, Scale::Log { lo: 0.4, hi: 0.4 }] {
        assert_eq!(flat.map(0.4), Some(0.5), "{flat:?}");
        let voxels = shot(&gpu, &mut r, from_above(), vec![flat_slice(flat)], 32);
        let mesh = shot(&gpu, &mut r, from_above(), vec![layer(on_mesh(flat))], 32);
        for (name, img) in [("mesh", &mesh), ("voxels", &voxels)] {
            let got = rgb(img, 16, 16);
            assert!(
                close(got, middle, 1),
                "{name} {flat:?}: {got:?} against {middle:?}"
            );
        }
    }
}

#[test]
fn missing_values_on_the_surface_are_missing() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid_mesh(2, 32.0, 0.0);
    r.add(&gpu, &g);
    // no value at the corner (0, 0) (NaN) nor at (32, 32) (infinite): the triangles touching
    // them have no P1 field
    let mut values = nodal(&g, |_, _| 0.5);
    values[0] = f32::NAN;
    values[8] = f32::INFINITY;
    r.set(&gpu, FemValues::Nodal(&values));
    let img = shot(&gpu, &mut r, from_above(), vec![layer(fem())], 64);
    let grey = [common::srgb(0.5); 3];
    let (px, py) = pixel(4.0, 2.0, 64);
    assert!(
        close(rgb(&img, px, py), grey, 1),
        "drawn in the missing colour"
    );
    let (px, py) = pixel(29.0, 30.0, 64);
    assert!(close(rgb(&img, px, py), grey, 1), "infinite is missing");
    let (px, py) = pixel(28.0, 4.0, 64);
    assert!(close(rgb(&img, px, py), colour(Colormap::Viridis, 0.5), 2));
    // a missing colour of no opacity draws nothing there
    let clear = FemLayer {
        missing: [0.0; 4],
        ..fem()
    };
    let img = shot(&gpu, &mut r, from_above(), vec![layer(clear)], 64);
    let (px, py) = pixel(4.0, 2.0, 64);
    assert_eq!(rgb(&img, px, py), [0, 0, 0]);
    let (px, py) = pixel(28.0, 4.0, 64);
    assert!(close(rgb(&img, px, py), colour(Colormap::Viridis, 0.5), 2));
    // per cell: NaN, and a cell past the values given, are missing
    let mut cells = vec![0.5; 6];
    cells[1] = f32::NAN;
    r.set(&gpu, FemValues::PerCell(&cells));
    let img = shot(&gpu, &mut r, from_above(), vec![layer(fem())], 64);
    let at = |x: f32, y: f32| {
        let (px, py) = pixel(x, y, 64);
        rgb(&img, px, py)
    };
    assert!(close(at(4.0, 12.0), grey, 1), "cell 1 is NaN");
    assert!(close(at(12.0, 4.0), colour(Colormap::Viridis, 0.5), 2));
    assert!(close(at(28.0, 30.0), grey, 1), "cell 7 has no value");
    // before any values, everything is missing
    r.add(&gpu, &g);
    let img = shot(&gpu, &mut r, from_above(), vec![layer(fem())], 64);
    let (px, py) = pixel(16.5, 16.5, 64);
    assert!(close(rgb(&img, px, py), grey, 1));
}

/// A square over x, y in -8..8 about (16, 16, 0) turned by `angle` about the x axis: its normal
/// is (0, -sin, cos).
fn turned_square(angle: f32) -> FemGeometry {
    let (s, c) = angle.sin_cos();
    let corner = |x: f32, y: f32| [16.0 + x, 16.0 + y * c, y * s];
    FemGeometry {
        positions: vec![
            corner(-8.0, -8.0),
            corner(8.0, -8.0),
            corner(8.0, 8.0),
            corner(-8.0, 8.0),
        ],
        triangles: vec![[0, 1, 2], [0, 2, 3]],
        cell_of: vec![0, 1],
        tags: vec![0, 0],
        boundary: 2,
        edges: Vec::new(),
    }
}

#[test]
fn boundary_colours_match_the_colormap_under_the_headlight() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let lit = FemLayer { lit: true, ..fem() };
    let want = Colormap::Viridis.sample(0.6);
    for angle in [0.0f32, 0.5, 1.0, 1.3] {
        r.add(&gpu, &turned_square(angle));
        r.set(&gpu, FemValues::Nodal(&[0.6; 4]));
        let light = 0.4 + 0.6 * angle.cos();
        let expected = want.map(|c| (c * light * 255.0).round() as u8);
        // from either side: the light is at the camera
        for camera in [from_above(), from_below()] {
            let img = shot(&gpu, &mut r, camera, vec![layer(lit.clone())], 64);
            let got = rgb(&img, 32, 32);
            assert!(
                close(got, expected, 2),
                "{got:?} against {expected:?} at {angle}"
            );
        }
        // unlit, the colour map's colour whatever the angle
        let img = shot(&gpu, &mut r, from_above(), vec![layer(fem())], 64);
        assert!(close(rgb(&img, 32, 32), colour(Colormap::Viridis, 0.6), 2));
    }
    // a face turned to the camera of a perspective view shows the colour whole at its middle
    r.add(&gpu, &turned_square(0.0));
    r.set(&gpu, FemValues::Nodal(&[0.6; 4]));
    let eye = Camera {
        eye: Vec3::new(16.0, 16.0, 60.0),
        target: Vec3::new(16.0, 16.0, 0.0),
        up: Vec3::Y,
        projection: Projection::Perspective {
            fov_y: 0.8,
            near: 1.0,
            far: 1000.0,
        },
    };
    let img = shot(&gpu, &mut r, eye, vec![layer(lit.clone())], 64);
    assert!(close(rgb(&img, 32, 32), colour(Colormap::Viridis, 0.6), 2));
    // a cube in perspective, its faces lit by their angle, its twelve edges drawn
    let g = cube();
    r.add(&gpu, &g);
    r.set(&gpu, FemValues::Nodal(&nodal(&g, |x, _| x / 16.0)));
    let cube = FemLayer {
        edges: EdgeStyle::Boundary,
        ..lit
    };
    let img = shot(
        &gpu,
        &mut r,
        Camera::orbit(Vec3::splat(8.0), 48.0, 0.6, 0.5),
        vec![layer(cube)],
        96,
    );
    common::assert_golden(&gpu, "fem_cube", &img, 3, 0.01);
}

/// The boundary of the cube 0..16, each face two triangles wound outward; its edges are the
/// cube's twelve; the cells of the faces are their triangles'.
fn cube() -> FemGeometry {
    let corner = |i: u32| [i & 1, (i >> 1) & 1, (i >> 2) & 1].map(|b| 16.0 * b as f32);
    let quads = [
        [0, 1, 3, 2],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 3, 7, 6],
        [0, 2, 6, 4],
        [1, 3, 7, 5],
    ];
    let mut triangles = Vec::new();
    for q in quads {
        let [a, b, c] = [q[0], q[1], q[2]].map(|i| Vec3::from(corner(i)));
        let mid = (Vec3::from(corner(q[0])) + Vec3::from(corner(q[2]))) / 2.0;
        let outward = (b - a).cross(c - a).dot(mid - Vec3::splat(8.0)) > 0.0;
        let (t0, t1) = ([q[0], q[1], q[2]], [q[0], q[2], q[3]]);
        let flip = |t: [u32; 3]| if outward { t } else { [t[0], t[2], t[1]] };
        triangles.extend([flip(t0), flip(t1)]);
    }
    let mut edges = Vec::new();
    for i in 0..8u32 {
        for bit in [1, 2, 4] {
            if i & bit == 0 {
                edges.push([i, i | bit]);
            }
        }
    }
    FemGeometry {
        positions: (0..8).map(corner).collect(),
        cell_of: (0..12).collect(),
        tags: vec![0; 12],
        boundary: 12,
        triangles,
        edges,
    }
}

/// How much darker than `base` pixel `p` is, linear, 0 to 1.
fn darkening(p: [u8; 3], base: [u8; 3]) -> f32 {
    1.0 - common::linear(p[1]) / common::linear(base[1])
}

#[test]
fn edges_fade_with_size() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let with = |edges| FemLayer { edges, ..fem() };
    let base = colour(Colormap::Viridis, 0.5);
    // the most any pixel of the image is darkened by the edges
    let darkest = |r: &mut Renderer, n: u32, edges| {
        let g = grid_mesh(n, 32.0, 0.0);
        r.add(&gpu, &g);
        r.set(&gpu, FemValues::Nodal(&nodal(&g, |_, _| 0.5)));
        let img = shot(&gpu, r, from_above(), vec![layer(with(edges))], 64);
        let worst = img
            .pixels()
            .map(|p| darkening([p.0[0], p.0[1], p.0[2]], base))
            .fold(0.0f32, f32::max);
        (worst, img)
    };
    // squares of 32 px: lines of a pixel, 0.3 black over the field, inside the triangles
    // unchanged
    let (large, img) = darkest(&mut r, 2, EdgeStyle::All);
    assert!(large > 0.2, "large triangles draw their edges: {large}");
    assert!(close(rgb(&img, 16, 40), base, 1), "inside a triangle");
    common::assert_golden(&gpu, "fem_edges", &img, 3, 0.01);
    // squares of 6 px: fainter; of 2 px: none, so a dense mesh is not dark
    let (middle, _) = darkest(&mut r, 11, EdgeStyle::All);
    let (small, _) = darkest(&mut r, 32, EdgeStyle::All);
    assert!(
        middle > 0.02 && middle < large,
        "{middle} between 0 and {large}"
    );
    assert!(small < 0.01, "tiny triangles draw no edges: {small}");
    // the boundary style draws the edges given (the outline), not those inside
    let (_, outline) = darkest(&mut r, 2, EdgeStyle::Boundary);
    assert!(close(rgb(&outline, 32, 16), base, 1), "no edge inside");
    assert!(darkening(rgb(&outline, 0, 16), base) > 0.2, "the outline");
    let (off, _) = darkest(&mut r, 2, EdgeStyle::Off);
    assert!(off < 0.01);
}

/// The boundary: a square at z 0 (cells 0 and 1); a wall inside at z 5 of tag 3, each face
/// twice, wound out of the cell on each side: up out of cell 2, down out of cell 3.
fn walled() -> FemGeometry {
    let mut g = grid_mesh(1, 32.0, 0.0);
    let p = g.positions.len() as u32;
    g.positions.extend([
        [0.0, 0.0, 5.0],
        [32.0, 0.0, 5.0],
        [32.0, 32.0, 5.0],
        [0.0, 32.0, 5.0],
    ]);
    g.triangles.extend([
        [p, p + 1, p + 2],
        [p, p + 2, p + 3],
        [p, p + 2, p + 1],
        [p, p + 3, p + 2],
    ]);
    g.cell_of.extend([2, 2, 3, 3]);
    g.tags.extend([1 << 3; 4]);
    g
}

/// How much darker `p` is than `base`, by their linear sums, 0 to 1.
fn dimmer(p: [u8; 3], base: [u8; 3]) -> f32 {
    let sum = |c: [u8; 3]| c.iter().map(|&x| common::linear(x)).sum::<f32>();
    1.0 - sum(p) / sum(base).max(1e-6)
}

#[test]
fn an_edge_is_whole_where_the_other_side_is_not_drawn() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let base = colour(Colormap::Viridis, 0.5);
    let all = FemLayer {
        edges: EdgeStyle::All,
        ..fem()
    };
    // the side x = 16 of the 2 x 2 squares on 64 px lies between pixels 31 and 32: drawn by
    // both its triangles, half the line on each side (0.15 darker); with one side not drawn,
    // the other draws it whole (0.3 darker)
    let g = grid_mesh(2, 32.0, 0.0);
    r.add(&gpu, &g);
    r.set(&gpu, FemValues::Nodal(&nodal(&g, |_, _| 0.5)));
    let beside = |img: &image::RgbaImage, px| darkening(rgb(img, px, 48), base);
    let img = shot(&gpu, &mut r, from_above(), vec![layer(all.clone())], 64);
    let shared = beside(&img, 31);
    assert!(shared > 0.1 && shared < 0.2, "shared: {shared}");
    // the other side clipped away
    let clipped = FemLayer {
        clip: Some(Clip::across(Axis::X, 16.0, Side::Below)),
        ..all.clone()
    };
    let img = shot(&gpu, &mut r, from_above(), vec![layer(clipped)], 64);
    assert!(beside(&img, 31) > 0.25, "clipped: {}", beside(&img, 31));
    // the other side missing, drawn in no colour (cells 2 and 3: the square right of x = 16)
    let mut cells = vec![0.5; 8];
    cells[2] = f32::NAN;
    cells[3] = f32::NAN;
    r.set(&gpu, FemValues::PerCell(&cells));
    let clear = FemLayer {
        missing: [0.0; 4],
        ..all.clone()
    };
    let img = shot(&gpu, &mut r, from_above(), vec![layer(clear)], 64);
    assert!(beside(&img, 31) > 0.25, "missing: {}", beside(&img, 31));
    // the other side a hidden wall: the left squares are the boundary, the right ones a wall of
    // tag 0 (each face twice)
    let mut walled = g.clone();
    let left: Vec<usize> = (0..8).filter(|t| (t / 2) % 2 == 0).collect();
    let right: Vec<usize> = (0..8).filter(|t| (t / 2) % 2 == 1).collect();
    walled.triangles = left.iter().map(|&t| g.triangles[t]).collect();
    walled.boundary = left.len() as u32;
    for &t in &right {
        let [a, b, c] = g.triangles[t];
        walled.triangles.extend([[a, b, c], [a, c, b]]);
    }
    let n = walled.triangles.len();
    walled.cell_of = (0..n as u32).collect();
    walled.tags = (0..n).map(|t| u32::from(t >= left.len())).collect();
    r.add(&gpu, &walled);
    r.set(&gpu, FemValues::Nodal(&nodal(&walled, |_, _| 0.5)));
    let img = shot(&gpu, &mut r, from_above(), vec![layer(all.clone())], 64);
    assert!(beside(&img, 31) > 0.25, "hidden wall: {}", beside(&img, 31));
    let shown = FemLayer {
        tags_shown: 1,
        ..all
    };
    let img = shot(&gpu, &mut r, from_above(), vec![layer(shown)], 64);
    let half = beside(&img, 31);
    assert!(half > 0.1 && half < 0.2, "shown wall: {half}");
    // a silhouette: the cube's edges where its faces turn away show as much as those between
    // faces in view
    let cube_geometry = cube();
    r.add(&gpu, &cube_geometry);
    r.set(
        &gpu,
        FemValues::Nodal(&nodal(&cube_geometry, |x, _| x / 16.0)),
    );
    let camera = Camera::orbit(Vec3::splat(8.0), 48.0, 0.6, 0.5);
    let look = |edges| FemLayer {
        edges,
        lit: true,
        ..fem()
    };
    let with = shot(
        &gpu,
        &mut r,
        camera,
        vec![layer(look(EdgeStyle::Boundary))],
        96,
    );
    let without = shot(&gpu, &mut r, camera, vec![layer(look(EdgeStyle::Off))], 96);
    let background = |x: u32, y: u32| rgb(&without, x, y) == [0, 0, 0];
    let mut outline = Vec::new();
    for y in 1..95 {
        for x in 1..95 {
            let rim = [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                .iter()
                .any(|&(a, b)| background(a, b));
            if !background(x, y) && rim {
                outline.push(dimmer(rgb(&with, x, y), rgb(&without, x, y)));
            }
        }
    }
    let mean = outline.iter().sum::<f32>() / outline.len() as f32;
    assert!(
        mean > 0.18,
        "the silhouette is {mean} darker over {} px",
        outline.len()
    );
}

#[test]
fn a_wall_tints_its_faces() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    r.add(&gpu, &walled());
    let values = [0.2, 0.2, 0.6, 0.9];
    r.set(&gpu, FemValues::PerCell(&values));
    let red = [1.0, 0.0, 0.0, 1.0];
    let mut tag_colours = vec![[0.0, 0.0, 1.0, 1.0]; 4];
    tag_colours[3] = red;
    let walls = |tags_shown, tag_tint| FemLayer {
        tags_shown,
        tag_tint,
        tag_colours: tag_colours.clone(),
        ..fem()
    };
    let mut at = |camera, l: FemLayer| {
        let img = shot(&gpu, &mut r, camera, vec![layer(l)], 32);
        rgb(&img, 16, 16)
    };
    // hidden, the wall is not drawn: the boundary shows
    let boundary = colour(Colormap::Viridis, 0.2);
    assert!(close(at(from_above(), walls(0, true)), boundary, 2));
    assert!(close(at(from_above(), walls(1 << 2, true)), boundary, 2));
    // shown, its face turned to the camera: from above that of cell 2, from below (the boundary
    // clipped away) cell 3's
    assert!(close(
        at(from_above(), walls(1 << 3, false)),
        colour(Colormap::Viridis, 0.6),
        2
    ));
    let below = FemLayer {
        clip: Some(Clip::across(Axis::Z, 2.5, Side::Above)),
        ..walls(1 << 3, false)
    };
    assert!(close(
        at(from_below(), below),
        colour(Colormap::Viridis, 0.9),
        2
    ));
    // tinted: half the tag's colour over the field
    let field = Colormap::Viridis
        .sample(0.6)
        .map(|c| common::linear((c * 255.0).round() as u8));
    let want = [0, 1, 2].map(|k| common::srgb(0.5 * field[k] + 0.5 * red[k]));
    let got = at(from_above(), walls(1 << 3, true));
    assert!(close(got, want, 2), "{got:?} against {want:?}");
    // a tag without a colour given is not tinted
    let uncoloured = FemLayer {
        tag_colours: Vec::new(),
        ..walls(1 << 3, true)
    };
    let got = at(from_above(), uncoloured);
    let field = colour(Colormap::Viridis, 0.6);
    assert!(close(got, field, 2), "{got:?} against {field:?}");
}

#[test]
fn a_pick_lands_on_the_surface_and_names_its_cell() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let mut g = grid_mesh(4, 32.0, 3.0);
    g.cell_of = (0..32).map(|t| 1000 + 7 * t).collect();
    r.add(&gpu, &g);
    r.set(&gpu, FemValues::Nodal(&nodal(&g, |x, _| x / 32.0)));
    let pick = |r: &mut Renderer, l: FemLayer, pixel: [u32; 2]| {
        r.render_view(&gpu, &scene(from_above(), vec![layer(l)]), 1, (32, 32));
        pollster::block_on(r.pick(&gpu, 1, pixel, None))
    };
    // pixel (13, 21) is the point (13.5, 10.5) in the square (8..16, 8..16), below its
    // diagonal: triangle 2 (4 + 1) = 10
    let hit = pick(&mut r, fem(), [13, 21]).expect("the surface");
    assert_eq!(hit.layer, 2);
    assert_eq!(hit.item, 1000 + 7 * 10);
    assert!(
        (hit.position - Vec3::new(13.5, 10.5, 3.0))
            .abs()
            .max_element()
            < 0.05,
        "{:?}",
        hit.position
    );
    // above the diagonal, triangle 11; see-through all the same
    let faint = FemLayer {
        opacity: 0.3,
        ..fem()
    };
    let hit = pick(&mut r, faint, [10, 18]).expect("the surface");
    assert_eq!(hit.item, 1000 + 7 * 11);
    // where the clip cuts it away, nothing
    let clipped = FemLayer {
        clip: Some(Clip::across(Axis::X, 16.0, Side::Below)),
        ..fem()
    };
    assert!(pick(&mut r, clipped.clone(), [24, 16]).is_none());
    assert!(pick(&mut r, clipped, [8, 16]).is_some());
    // a hidden wall above the boundary is passed through; shown, it is picked
    r.add(&gpu, &walled());
    r.set(&gpu, FemValues::PerCell(&[0.2, 0.2, 0.6, 0.9]));
    let walls = |tags_shown| FemLayer {
        tags_shown,
        ..fem()
    };
    let cell = |r: &mut Renderer, l, pixel| pick(r, l, pixel).map(|h| h.item);
    // pixel (20, 16) is the point (20.5, 15.5), below the squares' diagonal: their triangle 0
    assert_eq!(cell(&mut r, walls(0), [20, 16]), Some(0));
    assert_eq!(cell(&mut r, walls(1 << 3), [20, 16]), Some(2));
    // a wall's face without a value, drawn in no colour, is passed through too
    r.set(&gpu, FemValues::PerCell(&[0.2, 0.2, f32::NAN, 0.9]));
    let clear = FemLayer {
        missing: [0.0; 4],
        ..walls(1 << 3)
    };
    assert_eq!(cell(&mut r, clear, [20, 16]), Some(0));
    assert_eq!(cell(&mut r, walls(1 << 3), [20, 16]), Some(2));
}

#[test]
fn the_log_switch_colours_decades_evenly_on_a_mesh() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let log = Scale::Log {
        lo: 1.0,
        hi: 1000.0,
    };
    let g = grid_mesh(2, 32.0, 0.0);
    r.add(&gpu, &g);
    // the cells of 1, 10, 100 and 1000 take the colours at 0, 1/3, 2/3 and 1
    let decades = [1.0, 1.0, 10.0, 10.0, 100.0, 100.0, 1000.0, 1000.0];
    r.set(&gpu, FemValues::PerCell(&decades));
    let on_log = FemLayer {
        scale: log,
        ..fem()
    };
    let img = shot(&gpu, &mut r, from_above(), vec![layer(on_log.clone())], 64);
    for (k, (x, y)) in [(10.7, 5.3), (26.7, 5.3), (10.7, 21.3), (26.7, 21.3)]
        .into_iter()
        .enumerate()
    {
        let (px, py) = pixel(x, y, 64);
        let want = colour(Colormap::Viridis, k as f32 / 3.0);
        assert!(close(rgb(&img, px, py), want, 2), "decade {k}");
    }
    // log is taken of each pixel's value, after the P1 field is interpolated
    let g = grid_mesh(1, 32.0, 0.0);
    r.add(&gpu, &g);
    r.set(
        &gpu,
        FemValues::Nodal(&nodal(&g, |x, _| 1.0 + 999.0 * x / 32.0)),
    );
    let img = shot(&gpu, &mut r, from_above(), vec![layer(on_log)], 64);
    for px in [1u32, 5, 17, 33, 47, 62] {
        let v = 1.0 + 999.0 * (px as f32 + 0.5) / 64.0;
        let want = colour(Colormap::Viridis, log.map(v).expect("a value"));
        let got = rgb(&img, px, 20);
        assert!(close(got, want, 2), "{got:?} against {want:?} at {v}");
    }
}

#[test]
fn a_clip_keeps_a_face_on_its_plane_above_it() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    // a square in the plane z = 4, as a cut there: a point on the plane counts as above it
    let g = grid_mesh(2, 32.0, 4.0);
    r.add(&gpu, &g);
    r.set(&gpu, FemValues::Nodal(&nodal(&g, |_, _| 0.5)));
    let clipped = |keep| FemLayer {
        clip: Some(Clip::across(Axis::Z, 4.0, keep)),
        ..fem()
    };
    let drawn = |r: &mut Renderer, keep| {
        let img = shot(&gpu, r, from_above(), vec![layer(clipped(keep))], 32);
        rgb(&img, 16, 16) != [0, 0, 0]
    };
    assert!(drawn(&mut r, Side::Above), "kept above");
    assert!(!drawn(&mut r, Side::Below), "not below");
    // across x, the half below 16 stays
    let img = shot(
        &gpu,
        &mut r,
        from_above(),
        vec![layer(FemLayer {
            clip: Some(Clip::across(Axis::X, 16.0, Side::Below)),
            ..fem()
        })],
        32,
    );
    assert_ne!(rgb(&img, 8, 16), [0, 0, 0]);
    assert_eq!(rgb(&img, 24, 16), [0, 0, 0]);
}

#[test]
fn a_wall_on_the_clip_plane_is_left_to_the_cut() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    // a wall (of tag 0, shown) in the plane z = 4: the cut there draws it, so the clip of the
    // surface drops it on either side, and draws it without a clip
    let mut g = grid_mesh(2, 32.0, 4.0);
    g.tags = vec![1; g.triangles.len()];
    g.boundary = 0;
    r.add(&gpu, &g);
    r.set(&gpu, FemValues::Nodal(&nodal(&g, |_, _| 0.5)));
    let drawn = |r: &mut Renderer, clip: Option<Clip>| {
        let wall = FemLayer {
            clip,
            tags_shown: 1,
            ..fem()
        };
        let img = shot(&gpu, r, from_above(), vec![layer(wall)], 32);
        rgb(&img, 16, 16) != [0, 0, 0]
    };
    assert!(drawn(&mut r, None), "the wall without a clip");
    for keep in [Side::Above, Side::Below] {
        assert!(
            !drawn(&mut r, Some(Clip::across(Axis::Z, 4.0, keep))),
            "{keep:?}: a wall on the plane is the cut's"
        );
    }
    // a wall crossing the plane keeps its part on the side kept
    assert!(drawn(
        &mut r,
        Some(Clip::across(Axis::X, 20.0, Side::Below))
    ));
}

#[test]
fn the_surfaces_count_against_the_atlas_budget() {
    let gpu = common::gpu();
    let brick = u64::from(BRICK).pow(3) * 2;
    let budget = 16 * brick;
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = budget;
    let mut r = Renderer::with_budgets(&gpu, budgets);
    assert_eq!(r.atlas_slots(), 16);
    assert_eq!(r.atlas_bytes(), budget);
    assert_eq!(r.fem_bytes(), 0);
    // a brick of a volume in the atlas before: x / 32 over 32 x 32 voxels
    let grid = VolumeGrid::new([32, 32, 1], 1, 1.0, Vec3::ZERO);
    r.add_volume(&gpu, 4, grid)
        .expect("a grid the device holds");
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    let ramp = |v: [u32; 3]| (v[0] as f32 + 0.5) / 32.0;
    assert!(r.upload_brick(
        &gpu,
        4,
        key,
        &Brick::new(common::brick_of(&grid, key, &ramp))
    ));
    // 128 x 128 squares: 16641 positions and 32768 triangles, about three bricks
    let g = grid_mesh(128, 32.0, 0.0);
    r.add(&gpu, &g);
    let geometry = r.fem_bytes();
    assert!(geometry >= 12 * 16641 + 16 * 32768, "{geometry}");
    let values = nodal(&g, |x, _| x);
    r.set(&gpu, FemValues::Nodal(&values));
    assert_eq!(r.fem_bytes(), geometry + 4 * 16641);
    // the atlas is made smaller: it and the surfaces fit the budget together, and never held
    // more at once while it was made again
    assert!(r.atlas_slots() < 16);
    assert_eq!(r.atlas_bytes(), u64::from(r.atlas_slots()) * brick);
    assert!(r.atlas_bytes() + r.fem_bytes() <= budget);
    assert!(r.peak_bytes() <= budget, "{} past {budget}", r.peak_bytes());
    let slice = Layer {
        id: 3,
        visible: true,
        kind: LayerKind::Slice(SliceLayer {
            volume: 4,
            time: 0,
            axis: Axis::Z,
            position: 0.5,
            level: 0,
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::Viridis,
            edges: false,
            opacity: 1.0,
        }),
    };
    // the bricks are dropped with the old atlas and come back as the host uploads them again
    // (as after a lost device); then the slice draws as before
    let back = |r: &mut Renderer| {
        assert!(!r.is_resident(4, key));
        assert!(r.upload_brick(
            &gpu,
            4,
            key,
            &Brick::new(common::brick_of(&grid, key, &ramp))
        ));
        let img = shot(&gpu, r, from_above(), vec![slice.clone()], 32);
        for px in [2u32, 15, 29] {
            let want = colour(Colormap::Viridis, (px as f32 + 0.5) / 32.0);
            assert!(close(rgb(&img, px, 10), want, 2), "pixel {px}");
        }
    };
    back(&mut r);
    // a surface which would leave the atlas less than a quarter of the budget is refused, and
    // nothing changes
    let before = (r.fem_bytes(), r.atlas_bytes());
    match r.add_fem(&gpu, FEM + 1, &grid_mesh(512, 32.0, 0.0)) {
        Err(FemError::OverBudget { .. }) => {}
        other => panic!("refused, not {other:?}"),
    }
    assert_eq!((r.fem_bytes(), r.atlas_bytes()), before);
    assert!(r.is_resident(4, key));
    // without surfaces the atlas is whole again, never past the budget on the way
    r.remove_fem(&gpu, FEM);
    assert_eq!(r.fem_bytes(), 0);
    assert_eq!(r.atlas_bytes(), budget);
    assert!(r.peak_bytes() <= budget, "{} past {budget}", r.peak_bytes());
    back(&mut r);
}

#[test]
fn a_closed_surface_is_seen_from_inside() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = cube();
    r.add(&gpu, &g);
    r.set(&gpu, FemValues::Nodal(&nodal(&g, |x, _| x / 16.0)));
    // from its middle, looking at its face x = 16 (value 1)
    let inside = Camera {
        eye: Vec3::splat(8.0),
        target: Vec3::new(16.0, 8.0, 8.0),
        up: Vec3::Z,
        projection: Projection::Perspective {
            fov_y: 0.8,
            near: 0.1,
            far: 100.0,
        },
    };
    let img = shot(&gpu, &mut r, inside, vec![layer(fem())], 32);
    assert!(close(rgb(&img, 16, 16), colour(Colormap::Viridis, 1.0), 2));
    // from outside, its far side is hidden by its near one
    let img = shot(&gpu, &mut r, from_above(), vec![layer(fem())], 64);
    assert_ne!(rgb(&img, 16, 48), [0, 0, 0]);
}

#[test]
fn a_surface_past_the_device_limits_is_refused() {
    let mut small = common::gpu();
    small.caps.limits.max_storage_buffer_binding_size = 1024;
    let mut r = renderer(&small);
    match r.add_fem(&small, FEM, &grid_mesh(16, 32.0, 0.0)) {
        Err(e @ FemError::TooLarge { .. }) => assert!(e.to_string().contains("1024"), "{e}"),
        other => panic!("refused, not {other:?}"),
    }
    assert_eq!(r.fem_bytes(), 0);
    // a small surface is taken; values past the limit are refused
    r.add(&small, &grid_mesh(2, 32.0, 0.0));
    match r.set_fem_values(&small, FEM, FemValues::PerCell(&[0.5; 1000])) {
        Err(FemError::TooLarge { .. }) => {}
        other => panic!("refused, not {other:?}"),
    }
    // a triangle past the positions, or cells not one per triangle, are refused
    let mut wrong = grid_mesh(2, 32.0, 0.0);
    wrong.triangles[3] = [0, 1, 9];
    assert!(matches!(
        r.add_fem(&small, FEM, &wrong),
        Err(FemError::Invalid(_))
    ));
    let mut wrong = grid_mesh(2, 32.0, 0.0);
    wrong.cell_of.pop();
    assert!(matches!(
        r.add_fem(&small, FEM, &wrong),
        Err(FemError::Invalid(_))
    ));
}

#[test]
fn without_vertex_storage_surfaces_are_refused_and_the_rest_draws() {
    // an adapter whose vertex shaders cannot read storage buffers (as some GL ones)
    let mut gl = common::gpu();
    gl.caps.vertex_storage = false;
    let mut r = common::resident(
        &gl,
        4,
        VolumeGrid::new([32, 32, 1], 1, 1.0, Vec3::ZERO),
        0,
        &|_| 0.5,
    );
    match r.add_fem(&gl, FEM, &grid_mesh(2, 32.0, 0.0)) {
        Err(e @ FemError::NoVertexStorage { .. }) => {
            assert!(e.to_string().contains("vertex shaders"), "{e}")
        }
        other => panic!("refused, not {other:?}"),
    }
    let slice = Layer {
        id: 3,
        visible: true,
        kind: LayerKind::Slice(SliceLayer {
            volume: 4,
            time: 0,
            axis: Axis::Z,
            position: 0.5,
            level: 0,
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::Viridis,
            edges: false,
            opacity: 1.0,
        }),
    };
    // a FEM layer of the surface refused draws nothing beside it
    let img = shot(&gl, &mut r, from_above(), vec![slice, layer(fem())], 32);
    assert!(close(rgb(&img, 16, 16), colour(Colormap::Viridis, 0.5), 2));
}

#[test]
fn a_see_through_surface_shows_its_far_side_under_its_near_one() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    // the cube from above: its top (cells 2 and 3, value 1) over its bottom (cells 0 and 1,
    // value 0), the top's triangles listed first
    let mut g = cube();
    g.triangles.reverse();
    g.cell_of.reverse();
    r.add(&gpu, &g);
    let mut values = vec![0.5; 12];
    values[..2].copy_from_slice(&[0.0, 0.0]);
    values[2..4].copy_from_slice(&[1.0, 1.0]);
    r.set(&gpu, FemValues::PerCell(&values));
    let half = FemLayer {
        opacity: 0.5,
        ..fem()
    };
    let camera = Camera {
        eye: Vec3::new(8.0, 8.0, 300.0),
        target: Vec3::new(8.0, 8.0, 0.0),
        ..from_above()
    };
    let img = shot(&gpu, &mut r, camera, vec![layer(half)], 32);
    let lin = |t: f32| colour(Colormap::Viridis, t).map(common::linear);
    let (top, bottom) = (lin(1.0), lin(0.0));
    // over black: half the top over half the bottom
    let want = [0, 1, 2].map(|k| common::srgb(0.5 * top[k] + 0.25 * bottom[k]));
    let got = rgb(&img, 10, 13);
    assert!(close(got, want, 2), "{got:?} against {want:?}");
}

/// A renderer of an atlas of 16 bricks holding brick 0 of volume 4, and the brick's key.
fn with_a_brick(gpu: &voxstrata_render::Gpu) -> (Renderer, BrickKey) {
    let brick = u64::from(BRICK).pow(3) * 2;
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 16 * brick;
    let mut r = Renderer::with_budgets(gpu, budgets);
    let grid = VolumeGrid::new([32, 32, 1], 1, 1.0, Vec3::ZERO);
    r.add_volume(gpu, 4, grid).expect("a grid the device holds");
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    let ramp = |v: [u32; 3]| (v[0] as f32 + 0.5) / 32.0;
    assert!(r.upload_brick(
        gpu,
        4,
        key,
        &Brick::new(common::brick_of(&grid, key, &ramp))
    ));
    (r, key)
}

#[test]
fn what_holds_no_bytes_leaves_the_atlas_and_its_bricks_alone() {
    let gpu = common::gpu();
    let (mut r, key) = with_a_brick(&gpu);
    let atlas = r.atlas_bytes();
    // values for a surface not there are dropped: the atlas keeps its size and its bricks
    r.set_fem_values(&gpu, FEM, FemValues::Nodal(&[0.5; 4096]))
        .expect("values for no surface are dropped, not refused");
    assert_eq!((r.fem_bytes(), r.atlas_bytes()), (0, atlas));
    assert!(r.is_resident(4, key), "no brick dropped for values dropped");
    // a geometry of no triangles holds nothing on the GPU either
    let empty = FemGeometry {
        positions: vec![[0.0; 3]; 4096],
        ..FemGeometry::default()
    };
    r.add_fem(&gpu, FEM, &empty).expect("an empty surface");
    assert_eq!((r.fem_bytes(), r.atlas_bytes()), (0, atlas));
    assert!(
        r.is_resident(4, key),
        "no brick dropped for an empty surface"
    );
}

#[test]
fn values_of_each_time_keep_the_bricks_resident() {
    let gpu = common::gpu();
    let (mut r, key) = with_a_brick(&gpu);
    let g = grid_mesh(16, 32.0, 0.0);
    r.add(&gpu, &g);
    r.set(&gpu, FemValues::Nodal(&nodal(&g, |x, _| x)));
    // the surface and its first values made the atlas smaller once: the brick comes back
    if !r.is_resident(4, key) {
        let grid = VolumeGrid::new([32, 32, 1], 1, 1.0, Vec3::ZERO);
        let ramp = |v: [u32; 3]| (v[0] as f32 + 0.5) / 32.0;
        assert!(r.upload_brick(
            &gpu,
            4,
            key,
            &Brick::new(common::brick_of(&grid, key, &ramp))
        ));
    }
    let (fem, atlas) = (r.fem_bytes(), r.atlas_bytes());
    // playback: the values of each time replace those of the last, as many of them
    for t in 0..4 {
        r.set(&gpu, FemValues::Nodal(&nodal(&g, |x, y| x * y + t as f32)));
        assert_eq!((r.fem_bytes(), r.atlas_bytes()), (fem, atlas));
        assert!(r.is_resident(4, key), "time {t} drops no brick");
    }
}

#[test]
fn a_surface_on_another_is_drawn_in_front_of_it_where_it_lies() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    // the surface under, a hair nearer the eye than the areas on it (float error of its plane)
    let under = grid_mesh(4, 32.0, 0.002);
    r.add(&gpu, &under);
    r.set(&gpu, FemValues::Nodal(&nodal(&under, |_, _| 0.0)));
    // the areas on it: no values, in their red, see-through
    const AREAS: u64 = 6;
    let areas = grid_mesh(7, 32.0, 0.0);
    r.add_fem(&gpu, AREAS, &areas).unwrap();
    r.set_fem_values(
        &gpu,
        AREAS,
        FemValues::Nodal(&vec![f32::NAN; areas.positions.len()]),
    )
    .unwrap();
    let fill = |on_surface| FemLayer {
        fem: AREAS,
        missing: [1.0, 0.0, 0.0, 1.0],
        opacity: 0.5,
        on_surface,
        ..fem()
    };
    let layers = |on_surface| {
        vec![
            layer(fem()),
            Layer {
                id: 3,
                visible: true,
                kind: LayerKind::Fem(fill(on_surface)),
            },
        ]
    };
    let bare = colour(Colormap::Viridis, 0.0);
    let (px, py) = pixel(16.3, 16.3, 64);
    let img = shot(&gpu, &mut r, from_above(), layers(true), 64);
    assert!(
        rgb(&img, px, py)[0] > bare[0] + 40,
        "the areas over the surface: {:?}",
        rgb(&img, px, py)
    );
    // (not lying on it, they are behind it)
    let img = shot(&gpu, &mut r, from_above(), layers(false), 64);
    assert!(close(rgb(&img, px, py), bare, 2), "{:?}", rgb(&img, px, py));
}

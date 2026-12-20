//! The mesh kernels on the CPU and the GPU: the boundary and its walls, plane cuts, marching
//! tetrahedra, contours on triangles, cell-to-vertex averaging and resampling into bricks.

use std::collections::{HashMap, HashSet};

use voxstrata_kernels::{
    CellBuckets, Cut, FEATURE_ANGLE, GpuMesh, Kernels, NO_INDEX, SURFACE_TAGS, boundary,
    cell_to_vertex, contours_on, cut, marching_tets, resample,
};
use voxstrata_render::volume::{BRICK, CORE, VolumeGrid};
use voxstrata_render::{Axis, Gpu};

fn gpu() -> Gpu {
    pollster::block_on(Gpu::headless()).expect("a GPU (llvmpipe in CI)")
}

/// A box of `n` unit cubes per axis, each cut into six tetrahedra about its main diagonal (Kuhn),
/// so that the cubes' faces match. The vertices inside the box move by up to `jitter` along each
/// axis (deterministically), its faces stay flat.
fn grid(n: [u32; 3], jitter: f32) -> (Vec<[f32; 3]>, Vec<[u32; 4]>) {
    let index = |i: u32, j: u32, k: u32| i + (n[0] + 1) * (j + (n[1] + 1) * k);
    let mut seed = 12345u32;
    let mut random = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
    };
    let mut vertices = Vec::new();
    for k in 0..=n[2] {
        for j in 0..=n[1] {
            for i in 0..=n[0] {
                let p = [i, j, k];
                vertices.push(std::array::from_fn(|a| {
                    let inside = p[a] > 0 && p[a] < n[a];
                    let d = random();
                    p[a] as f32 + if inside { jitter * d } else { 0.0 }
                }));
            }
        }
    }
    let mut cells = Vec::new();
    for k in 0..n[2] {
        for j in 0..n[1] {
            for i in 0..n[0] {
                let corner =
                    |bits: u32| index(i + (bits & 1), j + (bits >> 1 & 1), k + (bits >> 2));
                for p in [
                    [0, 1, 2],
                    [0, 2, 1],
                    [1, 0, 2],
                    [1, 2, 0],
                    [2, 0, 1],
                    [2, 1, 0],
                ] {
                    let (a, b) = (1 << p[0], 1 << p[0] | 1 << p[1]);
                    cells.push([corner(0), corner(a), corner(b), corner(7)]);
                }
            }
        }
    }
    (vertices, cells)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The normal of a triangle (twice its area long).
fn normal(points: &[[f32; 3]], t: [u32; 3]) -> [f32; 3] {
    let [a, b, c] = t.map(|v| points[v as usize]);
    cross(sub(b, a), sub(c, a))
}

/// A triangle as the set of its corners, for comparing triangles whatever their first corner.
fn corners(t: [u32; 3]) -> [u32; 3] {
    let mut s = t;
    s.sort_unstable();
    s
}

fn close(a: &[[f32; 3]], b: &[[f32; 3]], tolerance: f32) {
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(b) {
        for x in 0..3 {
            assert!((p[x] - q[x]).abs() <= tolerance, "{p:?} against {q:?}");
        }
    }
}

/// The GPU and the CPU give the same cut: the same topology exactly, the positions and weights
/// within float rounding.
fn same_cut(gpu: &Cut, cpu: &Cut) {
    assert_eq!(gpu.triangles, cpu.triangles);
    assert_eq!(gpu.cell_of, cpu.cell_of);
    assert_eq!(gpu.edge, cpu.edge);
    assert_eq!(gpu.outline, cpu.outline);
    assert_eq!(gpu.complete, cpu.complete);
    close(&gpu.points, &cpu.points, 1e-5);
    assert_eq!(gpu.weight.len(), cpu.weight.len());
    for (a, b) in gpu.weight.iter().zip(&cpu.weight) {
        assert!((a - b).abs() <= 1e-6, "weight {a} against {b}");
    }
}

#[test]
fn the_boundary_of_a_cube_of_tets_is_twelve_triangles_wound_outward() {
    let (vertices, cells) = grid([1, 1, 1], 0.0);
    let surface = boundary(&vertices, &cells, &[]);
    assert_eq!(surface.triangles.len(), 12);
    assert_eq!(surface.boundary, 12);
    assert_eq!(surface.cell_of.len(), 12);
    assert_eq!(surface.tags, vec![0; 12]);
    for (t, &tri) in surface.triangles.iter().enumerate() {
        let n = normal(&vertices, tri);
        let centre = tri
            .map(|v| vertices[v as usize])
            .iter()
            .fold([0.0; 3], |s, p| [s[0] + p[0], s[1] + p[1], s[2] + p[2]]);
        let out = sub(centre.map(|c| c / 3.0), [0.5; 3]);
        assert!(dot(n, out) > 0.0, "triangle {t} {tri:?} faces in");
        // on a face of the cube, and of its own tetrahedron
        assert!(
            (0..3).any(|a| tri.iter().all(|&v| vertices[v as usize][a] == 0.0)
                || tri.iter().all(|&v| vertices[v as usize][a] == 1.0))
        );
        let cell = cells[surface.cell_of[t] as usize];
        assert!(tri.iter().all(|v| cell.contains(v)));
    }
    // the edges: the cube's 12 and a diagonal per face, each once; the cube's are its features
    assert_eq!(surface.edges.len(), 18);
    assert_eq!(surface.feature.iter().filter(|&&f| f).count(), 12);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    assert_eq!(
        pollster::block_on(kernels.boundary(&gpu, &mesh, &[])),
        surface
    );
}

/// The faces of `cells` in the plane `x[axis] == at`, as their sorted vertices.
fn faces_at(vertices: &[[f32; 3]], cells: &[[u32; 4]], axis: usize, at: f32) -> Vec<[u32; 3]> {
    let mut out = HashSet::new();
    for c in cells {
        for skip in 0..4 {
            let f: Vec<u32> = (0..4).filter(|&k| k != skip).map(|k| c[k]).collect();
            if f.iter().all(|&v| vertices[v as usize][axis] == at) {
                out.insert(corners([f[0], f[1], f[2]]));
            }
        }
    }
    let mut out: Vec<[u32; 3]> = out.into_iter().collect();
    out.sort_unstable();
    out
}

#[test]
fn a_wall_inside_is_drawn_from_both_sides_with_its_tag_bit() {
    let (vertices, cells) = grid([2, 1, 1], 0.0);
    let inner = faces_at(&vertices, &cells, 0, 1.0);
    let left = faces_at(&vertices, &cells, 0, 0.0);
    assert_eq!((inner.len(), left.len()), (2, 2));
    let surface = boundary(&vertices, &cells, &[(3, &inner), (5, &left)]);
    // 4 faces of 2 triangles, 2 ends of 2; then the wall, twice
    assert_eq!(surface.boundary, 20);
    assert_eq!(surface.triangles.len(), 24);
    assert_eq!(surface.walls_left_out, 0);
    for t in 0..20 {
        let on_left = corners(surface.triangles[t])
            .iter()
            .all(|&v| vertices[v as usize][0] == 0.0);
        assert_eq!(surface.tags[t], if on_left { 1 << 5 } else { 0 });
    }
    for side in [20, 22] {
        let (a, b) = (surface.triangles[side], surface.triangles[side + 1]);
        assert_eq!(corners(a), corners(b), "one face from both sides");
        assert!(inner.contains(&corners(a)));
        assert!(dot(normal(&vertices, a), normal(&vertices, b)) < 0.0);
        assert_eq!(
            (surface.tags[side], surface.tags[side + 1]),
            (1 << 3, 1 << 3)
        );
        // each wound out of its own tetrahedron, one on each side
        let (ca, cb) = (surface.cell_of[side], surface.cell_of[side + 1]);
        assert_ne!(ca, cb);
        for (t, c) in [(a, ca), (b, cb)] {
            let cell = cells[c as usize];
            let apex = *cell.iter().find(|v| !t.contains(v)).expect("an apex");
            let n = normal(&vertices, t);
            assert!(dot(n, sub(vertices[apex as usize], vertices[t[0] as usize])) < 0.0);
        }
    }
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    let on_gpu = pollster::block_on(kernels.boundary(&gpu, &mesh, &[(3, &inner), (5, &left)]));
    assert_eq!(on_gpu, surface);
}

#[test]
fn a_tag_past_the_32nd_is_counted_not_drawn() {
    let (vertices, cells) = grid([2, 1, 1], 0.0);
    let inner = faces_at(&vertices, &cells, 0, 1.0);
    let last = (SURFACE_TAGS - 1) as u8;
    let past = SURFACE_TAGS as u8;
    let surface = boundary(&vertices, &cells, &[(past, &inner), (last, &inner)]);
    assert_eq!(surface.walls_left_out, 1);
    assert_eq!(surface.triangles.len(), 24, "the wall of the last tag only");
    assert!(surface.tags[20..].iter().all(|&t| t == 1 << last));
    let only_past = boundary(&vertices, &cells, &[(past, &inner)]);
    assert_eq!(only_past.walls_left_out, 1);
    assert_eq!(only_past.triangles.len(), 20, "no wall drawn");
    assert!(only_past.tags.iter().all(|&t| t == 0));
}

#[test]
fn feature_edges_are_creases_over_30_degrees() {
    // two cubes along x, the top of the second tilted up by `degrees` from the edge where they
    // meet: a crease of that angle along it
    let surface = |degrees: f32| {
        let (mut vertices, cells) = grid([2, 1, 1], 0.0);
        for v in &mut vertices {
            if v[0] == 2.0 && v[2] == 1.0 {
                v[2] += degrees.to_radians().tan();
            }
        }
        let crease = [0.0, 1.0].map(|y| {
            vertices
                .iter()
                .position(|v| *v == [1.0, y, 1.0])
                .expect("the crease's end") as u32
        });
        let s = boundary(&vertices, &cells, &[]);
        let e = s
            .edges
            .iter()
            .position(|e| *e == crease || *e == [crease[1], crease[0]])
            .expect("the crease is an edge");
        (s, e, vertices, cells)
    };
    assert_eq!(FEATURE_ANGLE, 30.0);
    let (gentle, e, _, _) = surface(20.0);
    assert!(!gentle.feature[e], "20 degrees is no feature");
    let (sharp, e, vertices, cells) = surface(40.0);
    assert!(sharp.feature[e], "40 degrees is a feature");
    // the box's 12 edges (16 segments: those along x end at x = 1) stay features; the flat
    // diagonals do not
    assert_eq!(gentle.feature.iter().filter(|&&f| f).count(), 16);
    assert_eq!(sharp.feature.iter().filter(|&&f| f).count(), 16 + 1);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    assert_eq!(
        pollster::block_on(kernels.boundary(&gpu, &mesh, &[])),
        sharp
    );
}

#[test]
fn the_gpu_boundary_equals_the_cpu_boundary() {
    let (vertices, cells) = grid([7, 5, 6], 0.35);
    let wall = faces_at(&vertices, &cells, 0, 0.0);
    // a wall inside: the faces of the tetrahedra of one cube which lie inside it
    let mut inner = Vec::new();
    for c in &cells[6 * 40..6 * 41] {
        for skip in 0..4 {
            let f: Vec<u32> = (0..4).filter(|&k| k != skip).map(|k| c[k]).collect();
            inner.push(corners([f[0], f[1], f[2]]));
        }
    }
    let walls: [(u8, &[[u32; 3]]); 2] = [(0, &wall), (7, &inner)];
    let cpu = boundary(&vertices, &cells, &walls);
    assert_eq!(cpu.boundary as usize, 2 * 2 * (7 * 5 + 5 * 6 + 7 * 6));
    assert!(cpu.triangles.len() > cpu.boundary as usize);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    assert_eq!(
        pollster::block_on(kernels.boundary(&gpu, &mesh, &walls)),
        cpu
    );
}

#[test]
fn the_gpu_cut_equals_the_cpu_cut() {
    let (vertices, cells) = grid([6, 5, 7], 0.3);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    for (axis, at) in [
        (Axis::X, 2.5),
        (Axis::Y, 1.0),
        (Axis::Z, 3.271_828),
        (Axis::Z, 7.0),
        (Axis::X, 0.1),
        (Axis::Y, 5.0 - 1e-9),
    ] {
        let cpu = cut(&vertices, &cells, axis, at);
        assert!(!cpu.triangles.is_empty(), "{axis:?} at {at}");
        assert!(cpu.complete);
        let on_gpu = pollster::block_on(kernels.cut(&gpu, &mesh, axis, at, u32::MAX));
        same_cut(&on_gpu, &cpu);
    }
    // a plane past the mesh cuts nothing
    let none = pollster::block_on(kernels.cut(&gpu, &mesh, Axis::X, 6.5, u32::MAX));
    assert!(none.triangles.is_empty() && none.points.is_empty() && none.complete);
}

/// The area of the cut's triangles, by their points.
fn area(cut: &Cut) -> f64 {
    cut.triangles
        .iter()
        .map(|&t| {
            let n = normal(&cut.points, t);
            f64::from(dot(n, n)).sqrt() / 2.0
        })
        .sum()
}

#[test]
fn a_plane_through_vertices_edges_and_faces_cuts_without_holes() {
    let n = [3, 4, 2];
    let (vertices, cells) = grid(n, 0.0);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    for axis in Axis::ALL {
        let a = axis.index();
        let [u, v] = axis.in_plane();
        let face = f64::from(n[u] * n[v]);
        let perimeter = 2.0 * f64::from(n[u] + n[v]);
        // every node plane: through vertices, edges and faces at once
        for plane in 0..=n[a] {
            let at = f64::from(plane);
            let c = cut(&vertices, &cells, axis, at);
            same_cut(
                &pollster::block_on(kernels.cut(&gpu, &mesh, axis, at, u32::MAX)),
                &c,
            );
            if plane == 0 {
                // the mesh lies above its lowest plane, which a vertex on it counts as below
                assert!(c.triangles.is_empty(), "{axis:?} at its lowest plane");
                continue;
            }
            assert!(
                (area(&c) - face).abs() < 1e-4,
                "{axis:?} at {at}: {}",
                area(&c)
            );
            assert!(
                c.weight.iter().all(|w| (0.0..=1.0).contains(w)),
                "no NaN weight"
            );
            for p in &c.points {
                assert_eq!(p[a], at as f32, "in the plane");
            }
            // each triangle once, each with an area, wound towards the side above
            let mut seen = HashSet::new();
            for &t in &c.triangles {
                assert!(seen.insert(corners(t)), "{t:?} twice");
                assert!(
                    normal(&c.points, t)[a] > 0.0,
                    "{t:?} has no area or faces down"
                );
            }
            // watertight: each side of a triangle is another's, but on the outline
            let mut sides: HashMap<(u32, u32), i32> = HashMap::new();
            for t in &c.triangles {
                for k in 0..3 {
                    *sides.entry((t[k], t[(k + 1) % 3])).or_default() += 1;
                }
            }
            let open: HashSet<(u32, u32)> = sides
                .iter()
                .filter(|&(&(p, q), _)| !sides.contains_key(&(q, p)))
                .map(|(&s, _)| s)
                .collect();
            let outline: HashSet<(u32, u32)> = c.outline.iter().map(|e| (e[0], e[1])).collect();
            assert_eq!(open, outline, "{axis:?} at {at}");
            let length: f64 = c
                .outline
                .iter()
                .map(|e| {
                    let d = sub(c.points[e[1] as usize], c.points[e[0] as usize]);
                    f64::from(dot(d, d)).sqrt()
                })
                .sum();
            assert!((length - perimeter).abs() < 1e-4, "outline {length}");
        }
    }
    // a sliver of no volume among its neighbours: no NaN, nothing doubled
    let mut vertices = vertices;
    let flat = vertices.len() as u32;
    vertices.extend([
        [0.5, 0.5, 0.0],
        [1.5, 0.5, 0.0],
        [0.5, 1.5, 0.0],
        [1.5, 1.5, 0.0],
    ]);
    let mut cells = cells;
    cells.push([flat, flat + 1, flat + 2, flat + 3]);
    let c = cut(&vertices, &cells, Axis::X, 1.0);
    assert!(c.weight.iter().all(|w| w.is_finite()));
    assert!(
        !c.cell_of.contains(&(cells.len() as u32 - 1)),
        "the sliver has no cut"
    );
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    same_cut(
        &pollster::block_on(kernels.cut(&gpu, &mesh, Axis::X, 1.0, u32::MAX)),
        &c,
    );
}

/// A field which is not linear: its iso-surfaces are curved.
fn radial(vertices: &[[f32; 3]]) -> Vec<f32> {
    vertices
        .iter()
        .map(|p| {
            let d = sub(*p, [3.1, 2.4, 2.9]);
            dot(d, d).sqrt() + 0.2 * (p[0] * 1.7).sin()
        })
        .collect()
}

#[test]
fn gpu_iso_equals_the_cpu_reference() {
    let (vertices, cells) = grid([6, 5, 6], 0.3);
    let mut values = radial(&vertices);
    values[100] = f32::NAN;
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    let iso = marching_tets(&vertices, &cells, &values, 2.0);
    assert!(iso.triangles.len() > 100);
    // on the level, and never in a tetrahedron with a NaN vertex
    for (p, (e, w)) in iso.points.iter().zip(iso.edge.iter().zip(&iso.weight)) {
        let value = (1.0 - w) * values[e[0] as usize] + w * values[e[1] as usize];
        assert!((value - 2.0).abs() < 1e-5, "{value} at {p:?}");
    }
    for &c in &iso.cell_of {
        assert!(!cells[c as usize].contains(&100));
    }
    let on_gpu = pollster::block_on(kernels.marching_tets(&gpu, &mesh, &values, 2.0, u32::MAX));
    same_cut(&on_gpu, &iso);
    // a level at a vertex's value: counted above, the surface passes through the vertex
    let at = values[200];
    let iso = marching_tets(&vertices, &cells, &values, at);
    assert!(iso.edge.contains(&[200, 200]));
    let on_gpu = pollster::block_on(kernels.marching_tets(&gpu, &mesh, &values, at, u32::MAX));
    same_cut(&on_gpu, &iso);
}

#[test]
fn the_gpu_vertex_average_equals_the_cpu_average() {
    let (vertices, cells) = grid([5, 4, 3], 0.2);
    // cell c has value c % 17 of 17 values; every seventh cell has none, nor have the six of the
    // first cube; value 3 is NaN
    let cell_of_value: Vec<u32> = (0..cells.len() as u32)
        .map(|c| {
            if c % 7 == 0 || c < 6 {
                NO_INDEX
            } else {
                c % 17
            }
        })
        .collect();
    let values: Vec<f32> = (0..17)
        .map(|v| {
            if v == 3 {
                f32::NAN
            } else {
                0.37 * v as f32 - 1.0
            }
        })
        .collect();
    let average = cell_to_vertex(&cells, &cell_of_value, &values, vertices.len());
    assert_eq!(average.len(), vertices.len());
    // by hand: the mean of the finite values of the cells around each vertex
    for (v, &a) in average.iter().enumerate() {
        let around: Vec<f32> = cells
            .iter()
            .zip(&cell_of_value)
            .filter(|(c, i)| c.contains(&(v as u32)) && **i != NO_INDEX)
            .map(|(_, &i)| values[i as usize])
            .filter(|x| x.is_finite())
            .collect();
        if around.is_empty() {
            assert!(a.is_nan());
        } else {
            let mean = around.iter().sum::<f32>() / around.len() as f32;
            assert!((a - mean).abs() < 1e-5, "vertex {v}: {a} against {mean}");
        }
    }
    // the corner of the box is in the six tetrahedra of the first cube only, which have no value
    assert!(average[0].is_nan());
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    let on_gpu = pollster::block_on(kernels.cell_to_vertex(&gpu, &mesh, &cell_of_value, &values));
    assert_eq!(on_gpu.len(), average.len());
    for (g, c) in on_gpu.iter().zip(&average) {
        assert!(
            (g.is_nan() && c.is_nan()) || (g - c).abs() <= 1e-6 * c.abs().max(1.0),
            "{g} against {c}"
        );
    }
}

#[test]
fn an_extraction_beyond_the_limit_is_cut_short_and_says_so() {
    let (vertices, cells) = grid([6, 5, 6], 0.3);
    let values = radial(&vertices);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    let whole = marching_tets(&vertices, &cells, &values, 2.0);
    let total = whole.triangles.len() as u32;
    let fits = pollster::block_on(kernels.marching_tets(&gpu, &mesh, &values, 2.0, total));
    assert!(fits.complete, "a limit it meets is no limit");
    same_cut(&fits, &whole);
    for limit in [0, 1, 25, total - 1] {
        let short = pollster::block_on(kernels.marching_tets(&gpu, &mesh, &values, 2.0, limit));
        assert!(!short.complete, "says it was cut short");
        assert!(short.triangles.len() as u32 <= limit);
        // the iso-surface of the cells up to where it stopped
        let cells_done = short.cell_of.last().map_or(0, |&c| c as usize + 1);
        let mut expected = marching_tets(&vertices, &cells[..cells_done], &values, 2.0);
        expected.complete = false;
        same_cut(&short, &expected);
        assert!(whole.triangles.starts_with(&short.triangles));
    }
    let short = pollster::block_on(kernels.cut(&gpu, &mesh, Axis::Z, 3.5, 40));
    assert!(!short.complete && short.triangles.len() <= 40 && !short.triangles.is_empty());
}

/// A grid of voxels of `voxel` um from `origin` with `dims` voxels, one level.
fn volume(dims: [u32; 3], voxel: f32, origin: [f32; 3]) -> VolumeGrid {
    VolumeGrid::new(dims, 1, voxel, origin.into())
}

/// The bucket grid of a mesh as the locator makes it: about one bucket per cell, each listing
/// the cells whose boxes meet it.
struct Buckets {
    bounds: [[f64; 3]; 2],
    size: [f64; 3],
    dims: [u32; 3],
    start: Vec<u32>,
    cells: Vec<u32>,
}

impl Buckets {
    fn new(vertices: &[[f32; 3]], cells: &[[u32; 4]], dims: [u32; 3]) -> Buckets {
        let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for v in vertices {
            for a in 0..3 {
                bounds[0][a] = bounds[0][a].min(f64::from(v[a]));
                bounds[1][a] = bounds[1][a].max(f64::from(v[a]));
            }
        }
        let size = [0, 1, 2].map(|a| (bounds[1][a] - bounds[0][a]) / f64::from(dims[a]));
        let axis =
            |a: usize, x: f64| (((x - bounds[0][a]) / size[a]).floor() as u32).min(dims[a] - 1);
        let mut lists = vec![Vec::new(); (dims[0] * dims[1] * dims[2]) as usize];
        for (c, cell) in cells.iter().enumerate() {
            let lo = [0, 1, 2].map(|a| {
                cell.iter()
                    .map(|&v| f64::from(vertices[v as usize][a]))
                    .fold(f64::INFINITY, f64::min)
            });
            let hi = [0, 1, 2].map(|a| {
                cell.iter()
                    .map(|&v| f64::from(vertices[v as usize][a]))
                    .fold(f64::NEG_INFINITY, f64::max)
            });
            for k in axis(2, lo[2])..=axis(2, hi[2]) {
                for j in axis(1, lo[1])..=axis(1, hi[1]) {
                    for i in axis(0, lo[0])..=axis(0, hi[0]) {
                        lists[(i + dims[0] * (j + dims[1] * k)) as usize].push(c as u32);
                    }
                }
            }
        }
        let mut start = vec![0];
        let mut all = Vec::new();
        for l in lists {
            all.extend(l);
            start.push(all.len() as u32);
        }
        Buckets {
            bounds,
            size,
            dims,
            start,
            cells: all,
        }
    }

    fn view(&self) -> CellBuckets<'_> {
        CellBuckets {
            bounds: self.bounds,
            size: self.size,
            dims: self.dims,
            start: &self.start,
            cells: &self.cells,
        }
    }
}

/// The position of texel `t` (per axis) of brick `brick` of level 0 of `grid`: the centre of its
/// voxel, the voxels at the grid's edge repeated in the apron.
fn sample(grid: &VolumeGrid, brick: [u32; 3], t: [u32; 3]) -> [f32; 3] {
    std::array::from_fn(|a| {
        let v = (i64::from(brick[a] * CORE) + i64::from(t[a]) - 1)
            .clamp(0, i64::from(grid.dims[a]) - 1);
        grid.origin[a] + (v as f32 + 0.5) * grid.voxel_size
    })
}

fn texel(t: [u32; 3]) -> usize {
    (t[0] + BRICK * (t[1] + BRICK * t[2])) as usize
}

#[test]
fn a_linear_field_resamples_to_its_values_at_the_samples() {
    let (vertices, cells) = grid([4, 3, 5], 0.3);
    let f = |p: [f32; 3]| 2.0 * p[0] - 0.5 * p[1] + 0.25 * p[2] + 7.0;
    let values: Vec<f32> = vertices.iter().map(|&p| f(p)).collect();
    let buckets = Buckets::new(&vertices, &cells, [4, 3, 5]);
    // voxels of 0.125 from the box's corner: centres on no node, 32 x 24 x 40 of them
    let grid = volume([32, 24, 40], 0.125, [0.0; 3]);
    let brick = [0, 0, 0];
    let texels = resample(&vertices, &cells, &values, &buckets.view(), &grid, 0, brick);
    assert_eq!(texels.len(), (BRICK * BRICK * BRICK) as usize);
    let mut checked = 0;
    for k in 0..BRICK {
        for j in 0..BRICK {
            for i in 0..BRICK {
                let p = sample(&grid, brick, [i, j, k]);
                let v = texels[texel([i, j, k])];
                assert!((v - f(p)).abs() < 1e-4, "{v} against {} at {p:?}", f(p));
                checked += 1;
            }
        }
    }
    assert_eq!(checked, BRICK * BRICK * BRICK);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    let on_gpu = pollster::block_on(kernels.resample(
        &gpu,
        &mesh,
        &values,
        &buckets.view(),
        &grid,
        0,
        brick,
    ));
    for (g, c) in on_gpu.iter().zip(&texels) {
        assert!((g - c).abs() < 1e-4, "{g} against {c}");
    }
}

#[test]
fn voxels_outside_the_mesh_are_nan() {
    // the mesh fills [0, 3] x [0, 2] x [0, 2]; the voxels of 0.5 from -1 reach 4.5, and their
    // centres at whole and half numbers fall on the mesh's nodes, edges and faces
    let (vertices, cells) = grid([3, 2, 2], 0.0);
    let values: Vec<f32> = vertices
        .iter()
        .map(|p| p[0] + 10.0 * p[1] + 100.0 * p[2])
        .collect();
    let buckets = Buckets::new(&vertices, &cells, [3, 2, 2]);
    let grid = volume([11, 7, 7], 0.5, [-1.25, -1.25, -1.25]);
    let texels = resample(
        &vertices,
        &cells,
        &values,
        &buckets.view(),
        &grid,
        0,
        [0, 0, 0],
    );
    let mut inside = 0;
    for k in 0..BRICK {
        for j in 0..BRICK {
            for i in 0..BRICK {
                let p = sample(&grid, [0, 0, 0], [i, j, k]);
                let v = texels[texel([i, j, k])];
                let within = p[0] >= 0.0
                    && p[0] <= 3.0
                    && p[1] >= 0.0
                    && p[1] <= 2.0
                    && p[2] >= 0.0
                    && p[2] <= 2.0;
                if within {
                    inside += 1;
                    let expected = p[0] + 10.0 * p[1] + 100.0 * p[2];
                    assert!(
                        (v - expected).abs() < 1e-4,
                        "{v} against {expected} at {p:?}"
                    );
                } else {
                    assert!(v.is_nan(), "{v} outside at {p:?}");
                }
            }
        }
    }
    assert!(inside > 0);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    let on_gpu = pollster::block_on(kernels.resample(
        &gpu,
        &mesh,
        &values,
        &buckets.view(),
        &grid,
        0,
        [0, 0, 0],
    ));
    for (g, c) in on_gpu.iter().zip(&texels) {
        assert!(
            (g.is_nan() && c.is_nan()) || (g - c).abs() < 1e-4,
            "{g} against {c}"
        );
    }
}

#[test]
fn the_gpu_resample_equals_the_cpu_resample() {
    // a jittered mesh, a curved field, two levels and a brick past the first
    let (vertices, cells) = grid([9, 7, 8], 0.3);
    let mut values = radial(&vertices);
    // a vertex without a value: the voxels of its cells have none
    values[333] = f32::NAN;
    let buckets = Buckets::new(&vertices, &cells, [9, 7, 8]);
    let grid = VolumeGrid::new([90, 70, 80], 2, 0.1, [0.0; 3].into());
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    for (level, brick) in [(0, [1, 0, 1]), (1, [0, 0, 0])] {
        let cpu = resample(
            &vertices,
            &cells,
            &values,
            &buckets.view(),
            &grid,
            level,
            brick,
        );
        let on_gpu = pollster::block_on(kernels.resample(
            &gpu,
            &mesh,
            &values,
            &buckets.view(),
            &grid,
            level,
            brick,
        ));
        assert!(cpu.iter().any(|v| v.is_finite()));
        for (g, c) in on_gpu.iter().zip(&cpu) {
            assert!(
                (g.is_nan() && c.is_nan()) || (g - c).abs() < 1e-4,
                "{g} against {c}"
            );
        }
    }
}

#[test]
fn contours_on_triangles_follow_the_level() {
    // the boundary of a box: a P1 field on its triangles, lines at three levels
    let (vertices, cells) = grid([4, 3, 2], 0.0);
    let surface = boundary(&vertices, &cells, &[]);
    let values: Vec<f32> = vertices.iter().map(|p| p[0] + 0.5 * p[2]).collect();
    let levels = [0.75, 2.0, 3.3];
    let lines = contours_on(&vertices, &surface.triangles, &values, &levels);
    assert!(!lines.is_empty());
    for s in &lines {
        let at = |p: [f32; 3]| p[0] + 0.5 * p[2];
        let l = at(s[0]);
        assert!(
            levels.iter().any(|&x| (x - l).abs() < 1e-5),
            "{s:?} on no level"
        );
        assert!((at(s[1]) - l).abs() < 1e-5);
        assert_ne!(s[0], s[1], "no line of no length");
    }
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let on_gpu = pollster::block_on(kernels.contours_on(
        &gpu,
        &vertices,
        &surface.triangles,
        &values,
        &levels,
    ));
    assert_eq!(on_gpu.len(), lines.len());
    for (g, c) in on_gpu.iter().zip(&lines) {
        close(g, c, 1e-5);
    }
}

#[test]
fn an_empty_mesh_gives_nothing() {
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &[], &[]);
    let surface = pollster::block_on(kernels.boundary(&gpu, &mesh, &[]));
    assert_eq!(surface, boundary(&[], &[], &[]));
    assert!(surface.triangles.is_empty() && surface.edges.is_empty());
    let c = pollster::block_on(kernels.cut(&gpu, &mesh, Axis::X, 0.5, u32::MAX));
    assert_eq!(c, cut(&[], &[], Axis::X, 0.5));
    assert!(c.complete && c.triangles.is_empty());
    assert!(pollster::block_on(kernels.cell_to_vertex(&gpu, &mesh, &[], &[])).is_empty());
    assert!(GpuMesh::fits(&gpu, 553_482));
}

#[test]
fn a_mesh_of_triangles_is_its_own_surface() {
    // a square of two triangles, the second wound clockwise, at z = 0
    let vertices = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let cells = [[0, 1, 2, NO_INDEX], [0, 3, 2, NO_INDEX]];
    let surface = boundary(&vertices, &cells, &[]);
    assert_eq!(
        surface.triangles,
        vec![[0, 1, 2], [0, 2, 3]],
        "both counterclockwise"
    );
    assert_eq!((surface.cell_of.clone(), surface.boundary), (vec![0, 1], 2));
    // the square's four sides are its features, the diagonal is none
    assert_eq!(surface.edges.len(), 5);
    let diagonal = surface
        .edges
        .iter()
        .position(|e| *e == [0, 2])
        .expect("the diagonal");
    assert_eq!(surface.feature.iter().filter(|&&f| f).count(), 4);
    assert!(!surface.feature[diagonal]);
    let gpu = gpu();
    let kernels = Kernels::new(&gpu);
    let mesh = GpuMesh::new(&gpu, &vertices, &cells);
    assert_eq!(
        pollster::block_on(kernels.boundary(&gpu, &mesh, &[])),
        surface
    );
    // a plane cuts no triangles, and they have no volume to resample
    assert!(cut(&vertices, &cells, Axis::X, 0.5).triangles.is_empty());
    let on_gpu = pollster::block_on(kernels.cut(&gpu, &mesh, Axis::X, 0.5, u32::MAX));
    assert!(on_gpu.triangles.is_empty() && on_gpu.complete);
}

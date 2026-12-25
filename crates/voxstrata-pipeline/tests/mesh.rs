//! Meshes made for drawing: the GPU paths of a maker (the browser's) make what its CPU paths
//! make (a native host's), so a picture does not depend on where its geometry was made.

use std::sync::Arc;

use voxstrata_kernels::Kernels;
use voxstrata_pipeline::mesh::{MeshInput, MeshMaker, MeshShape};
use voxstrata_render::{Axis, Gpu};

fn gpu() -> Gpu {
    pollster::block_on(Gpu::headless()).expect("a GPU (llvmpipe in CI)")
}

/// `n`^3 cubes of edge 1, six tetrahedra each, with a wall at x = 1 (the faces of the lattice
/// plane there).
fn cubes(n: u32) -> MeshInput {
    let index = |i: u32, j: u32, k: u32| i + (n + 1) * (j + (n + 1) * k);
    let mut vertices = Vec::new();
    for k in 0..=n {
        for j in 0..=n {
            for i in 0..=n {
                vertices.push([i as f32, j as f32, k as f32]);
            }
        }
    }
    let mut cells = Vec::new();
    for k in 0..n {
        for j in 0..n {
            for i in 0..n {
                for path in [
                    [0, 1, 2],
                    [0, 2, 1],
                    [1, 0, 2],
                    [1, 2, 0],
                    [2, 0, 1],
                    [2, 1, 0],
                ] {
                    let mut at = [i, j, k];
                    let mut cell = [index(i, j, k); 4];
                    for (s, axis) in path.into_iter().enumerate() {
                        at[axis] += 1;
                        cell[s + 1] = index(at[0], at[1], at[2]);
                    }
                    cells.push(cell);
                }
            }
        }
    }
    let mut wall = Vec::new();
    for k in 0..n {
        for j in 0..n {
            wall.push([index(1, j, k), index(1, j + 1, k), index(1, j + 1, k + 1)]);
            wall.push([index(1, j, k), index(1, j + 1, k + 1), index(1, j, k + 1)]);
        }
    }
    MeshInput {
        dim: 3,
        vertices,
        cells,
        facets: vec![wall],
    }
}

/// Whether `a` and `b` are the same shape: the same triangles, cells, tags and edges, the
/// positions within float32 rounding.
fn same(a: &MeshShape, b: &MeshShape) {
    let (ga, gb) = (&a.geometry, &b.geometry);
    assert_eq!(ga.triangles, gb.triangles);
    assert_eq!(ga.cell_of, gb.cell_of);
    assert_eq!(ga.tags, gb.tags);
    assert_eq!(ga.boundary, gb.boundary);
    assert_eq!(ga.edges, gb.edges);
    assert_eq!(a.edge, b.edge);
    assert_eq!(a.weight.len(), b.weight.len());
    for (w, v) in a.weight.iter().zip(&b.weight) {
        assert!((w - v).abs() <= 1e-5, "weights {w} {v}");
    }
    assert_eq!(ga.positions.len(), gb.positions.len());
    for (p, q) in ga.positions.iter().zip(&gb.positions) {
        for k in 0..3 {
            assert!((p[k] - q[k]).abs() <= 1e-5, "{p:?} {q:?}");
        }
    }
    assert_eq!(a.outlines.len(), b.outlines.len());
}

#[test]
fn the_gpu_makes_what_the_cpu_makes() {
    let gpu = gpu();
    let input = Arc::new(cubes(3));
    let cpu = MeshMaker::new(input.clone());
    let on_gpu = MeshMaker::with_gpu(input.clone(), gpu.clone(), Arc::new(Kernels::new(&gpu)));
    same(
        &pollster::block_on(cpu.surface()).expect("the surface"),
        &pollster::block_on(on_gpu.surface()).expect("the surface on the GPU"),
    );
    for (at, keeps_plane) in [(1.5, false), (1.0, false), (3.0, true), (3.0, false)] {
        let a = pollster::block_on(cpu.cut(Axis::Y, at, keeps_plane)).expect("a cut");
        let b = pollster::block_on(on_gpu.cut(Axis::Y, at, keeps_plane)).expect("a cut on the GPU");
        same(&a, &b);
        assert_eq!(a.outlines[0].len(), b.outlines[0].len());
    }
    let values: Vec<f32> = input.vertices.iter().map(|v| v[0] + v[2]).collect();
    let (a, b) = (
        pollster::block_on(cpu.iso(&values, 2.5)).expect("an iso-surface"),
        pollster::block_on(on_gpu.iso(&values, 2.5)).expect("an iso-surface on the GPU"),
    );
    assert_eq!(a.mesh.indices, b.mesh.indices);
    assert!(a.mesh.triangles() > 0);
    let per_cell: Vec<f32> = (0..input.cells.len()).map(|c| (c % 7) as f32).collect();
    let (a, b) = (
        pollster::block_on(cpu.averaged(&per_cell)).expect("the means"),
        pollster::block_on(on_gpu.averaged(&per_cell)).expect("the means on the GPU"),
    );
    for (x, y) in a.iter().zip(&b) {
        assert!((x - y).abs() <= 1e-5);
    }
}

#[test]
fn a_cut_of_a_wall_outlines_it_and_its_edges_are_the_cells_sides() {
    let maker = MeshMaker::new(Arc::new(cubes(3)));
    let cut = pollster::block_on(maker.cut(Axis::Z, 1.5, false)).expect("a cut");
    // the wall at x = 1 crosses z = 1.5 in a line along y, 3 um long, a segment per triangle
    // of the wall it crosses
    let wall = &cut.outlines[0];
    assert!(!wall.is_empty());
    for [a, b] in wall {
        assert_eq!((a[0], b[0], a[2], b[2]), (1.0, 1.0, 1.5, 1.5));
    }
    let length: f32 = wall.iter().map(|[a, b]| (b[1] - a[1]).abs()).sum();
    assert!((length - 3.0).abs() < 1e-5, "{length}");
    // no edge is a diagonal inside a cell's cut: each joins two points of different cells'
    // sides, and none is given twice
    let g = &cut.geometry;
    let mut edges = g.edges.clone();
    edges.sort_unstable();
    edges.dedup();
    assert_eq!(edges.len(), g.edges.len());
    let side = |a: u32, b: u32| if a < b { [a, b] } else { [b, a] };
    let sides = |t: &[u32; 3]| [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
    let mut diagonals = 0;
    for (t, tri) in g.triangles.iter().enumerate() {
        for s in sides(tri) {
            // a side shared with another triangle of the same cell is a diagonal: no edge; any
            // other side is a side of the cell's cut: an edge
            let diagonal = g.triangles.iter().enumerate().any(|(u, other)| {
                u != t && g.cell_of[u] == g.cell_of[t] && sides(other).contains(&s)
            });
            diagonals += usize::from(diagonal);
            assert_eq!(
                edges.binary_search(&s).is_ok(),
                !diagonal,
                "side {s:?} of triangle {t} (cell {})",
                g.cell_of[t]
            );
        }
    }
    assert!(diagonals > 0, "the cut has quads");
}

#[test]
fn the_gpu_resamples_what_the_cpu_resamples() {
    let gpu = gpu();
    let input = Arc::new(cubes(3));
    let mesh = voxstrata_data::mesh::FemMesh {
        dim: 3,
        vertices: input.vertices.iter().map(|v| v.map(f64::from)).collect(),
        cells: input.cells.clone(),
        ..Default::default()
    };
    let locator = voxstrata_data::mesh::Locator::new(&mesh);
    let cpu = MeshMaker::new(input.clone());
    let on_gpu = MeshMaker::with_gpu(input.clone(), gpu.clone(), Arc::new(Kernels::new(&gpu)));
    // voxels of a quarter, from beside the mesh, so that some voxels are off it
    let grid = voxstrata_render::volume::VolumeGrid::new([14; 3], 2, 0.25, [-0.3; 3].into());
    let values: Vec<f32> = input.vertices.iter().map(|v| v[0] - 2.0 * v[2]).collect();
    for level in [0, 1] {
        let a = pollster::block_on(cpu.resample(&values, locator.grid(), &grid, level, [0; 3]))
            .expect("a brick");
        let b = pollster::block_on(on_gpu.resample(&values, locator.grid(), &grid, level, [0; 3]))
            .expect("a brick on the GPU");
        assert_eq!(a.len(), b.len());
        assert!(a.iter().any(|v| v.is_nan()) && a.iter().any(|v| v.is_finite()));
        for (x, y) in a.iter().zip(&b) {
            assert!(
                (x.is_nan() && y.is_nan()) || (x - y).abs() <= 1e-4,
                "{x} against {y}"
            );
        }
    }
}

//! Kernels over finite element meshes of triangles or tetrahedra: the boundary with its walls and
//! feature edges, cuts by axis-aligned planes, marching tetrahedra, contour lines on triangles,
//! cell values averaged to the vertices and P1 fields resampled into the bricks of a volume.
//!
//! Each kernel is a CPU function over plain arrays and a GPU method of [`crate::Kernels`] over a
//! [`GpuMesh`] which gives the same result: the same topology exactly (the same triangles in the
//! same order), the positions, weights and values within float32 rounding. The GPU paths decide
//! nothing that float32 cannot decide exactly: the orientation of each cell is decided once,
//! exactly, on the host when the mesh is uploaded, a level is compared with the values in
//! float32 only where that comparison is exact, and a point which float32 cannot place in a cell
//! for certain is placed by the host with exact predicates. Only whether an edge is a feature is
//! a float32 decision, the same on both (a crease within rounding of the feature angle may fall
//! either way).
//!
//! The cells are `[u32; 4]`: four vertex indices of a tetrahedron, or three of a triangle and
//! [`NO_INDEX`]; a mesh is of one kind, which its first cell says. The vertices are float32 (the
//! GPU's) and are taken as exact: the CPU paths decide on them with exact predicates.

mod average;
mod boundary;
mod cut;
pub(crate) mod gpu;
mod resample;
mod tets;

use std::sync::OnceLock;

use robust::{Coord, Coord3D, orient2d, orient3d};
use voxstrata_render::Gpu;

pub use average::cell_to_vertex;
pub use boundary::{FEATURE_ANGLE, SURFACE_TAGS, Surface, boundary};
pub use cut::{Cut, IsoMesh, cut};
pub use resample::{CellBuckets, resample};
pub use tets::{contours_on, marching_tets};

/// The index that is not there: the fourth vertex of a triangle, the value of a cell without one.
pub const NO_INDEX: u32 = u32::MAX;

/// Whether `cells` are triangles: the first cell's fourth index is [`NO_INDEX`].
fn are_triangles(cells: &[[u32; 4]]) -> bool {
    cells.first().is_some_and(|c| c[3] == NO_INDEX)
}

/// The sign of `x`: -1, 0 or 1.
fn sign(x: f64) -> i8 {
    i8::from(x > 0.0) - i8::from(x < 0.0)
}

fn c2(p: [f64; 3], a: usize, b: usize) -> Coord<f64> {
    Coord { x: p[a], y: p[b] }
}

fn c3(p: [f64; 3]) -> Coord3D<f64> {
    Coord3D {
        x: p[0],
        y: p[1],
        z: p[2],
    }
}

fn wide(p: [f32; 3]) -> [f64; 3] {
    p.map(f64::from)
}

/// The orientation of a cell, exactly: for a tetrahedron the sign of the volume spanned by
/// `v1 - v0`, `v2 - v0`, `v3 - v0` (1 where they are right-handed), for a triangle the sign of
/// its area in the xy plane (1 counterclockwise); 0 for a cell without volume (or area).
fn orientation(vertices: &[[f32; 3]], cell: [u32; 4]) -> i8 {
    let v = |k: usize| wide(vertices[cell[k] as usize]);
    if cell[3] == NO_INDEX {
        sign(orient2d(c2(v(0), 0, 1), c2(v(1), 0, 1), c2(v(2), 0, 1)))
    } else {
        // orient3d(v0, v1, v2, v3) is det(v0 - v3, v1 - v3, v2 - v3), which is
        // -det(v1 - v0, v2 - v0, v3 - v0)
        -sign(orient3d(c3(v(0)), c3(v(1)), c3(v(2)), c3(v(3))))
    }
}

/// The orientation of each cell ([`orientation`]).
fn orientations(vertices: &[[f32; 3]], cells: &[[u32; 4]]) -> Vec<i8> {
    cells.iter().map(|&c| orientation(vertices, c)).collect()
}

/// The faces of a tetrahedron of positive orientation, wound counterclockwise seen from outside:
/// face `k` lies opposite vertex `k`. A tetrahedron of negative orientation swaps the last two
/// corners of each.
const OUTWARD: [[usize; 3]; 4] = [[1, 2, 3], [0, 3, 2], [0, 1, 3], [0, 2, 1]];

/// The corners (local indices) of face `k` of a cell of orientation `o`, wound outward (a cell
/// without volume is wound as a positive one).
fn outward(k: usize, o: i8) -> [usize; 3] {
    let f = OUTWARD[k];
    if o < 0 { [f[0], f[2], f[1]] } else { f }
}

/// The cut of a tetrahedron by a level: per case (bit `k` set: vertex `k` above the level) the
/// edges the level crosses, as (vertex below, vertex above), in order around the cut and
/// counterclockwise seen from above for a tetrahedron of positive orientation (reversed for a
/// negative one); three for a triangle, four for a quad, none where all four are on one side.
fn slice_table() -> &'static [Vec<[usize; 2]>; 16] {
    static TABLE: OnceLock<[Vec<[usize; 2]>; 16]> = OnceLock::new();
    TABLE.get_or_init(|| {
        std::array::from_fn(|case| {
            let above: Vec<usize> = (0..4).filter(|&k| case & (1 << k) != 0).collect();
            let below: Vec<usize> = (0..4).filter(|&k| case & (1 << k) == 0).collect();
            let mut ring: Vec<[usize; 2]> = match (below.len(), above.len()) {
                (0, _) | (_, 0) => return Vec::new(),
                (1, _) => above.iter().map(|&m| [below[0], m]).collect(),
                (_, 1) => below.iter().map(|&k| [k, above[0]]).collect(),
                // around the quad: consecutive points share a vertex, so a face
                _ => vec![
                    [below[0], above[0]],
                    [below[0], above[1]],
                    [below[1], above[1]],
                    [below[1], above[0]],
                ],
            };
            // the reference tetrahedron (origin and the unit vectors: positive) and a linear
            // function of value 1 above and -1 below: its zero set crosses each edge midway
            let corner = |k: usize| -> [f64; 3] { std::array::from_fn(|a| f64::from(k == a + 1)) };
            let f = |k: usize| if case & (1 << k) != 0 { 1.0 } else { -1.0 };
            let gradient = [f(1) - f(0), f(2) - f(0), f(3) - f(0)];
            let points: Vec<[f64; 3]> = ring
                .iter()
                .map(|&[k, m]| std::array::from_fn(|a| (corner(k)[a] + corner(m)[a]) / 2.0))
                .collect();
            let mut normal = [0.0; 3];
            for i in 0..points.len() {
                let (p, q) = (points[i], points[(i + 1) % points.len()]);
                normal[0] += p[1] * q[2] - p[2] * q[1];
                normal[1] += p[2] * q[0] - p[0] * q[2];
                normal[2] += p[0] * q[1] - p[1] * q[0];
            }
            let up: f64 = (0..3).map(|a| normal[a] * gradient[a]).sum();
            if up < 0.0 {
                ring.reverse();
            }
            ring
        })
    })
}

/// The programs of the mesh kernels on one device.
pub(crate) struct Programs {
    pub(crate) plumbing: gpu::Plumbing,
    pub(crate) boundary: gpu::Program,
    pub(crate) cut: gpu::Program,
    pub(crate) contours: gpu::Program,
    pub(crate) average: gpu::Program,
    pub(crate) resample: gpu::Program,
}

impl Programs {
    pub(crate) fn new(device: &wgpu::Device) -> Programs {
        let program =
            |label, source: &str, entries| gpu::Program::new(device, label, source, entries);
        Programs {
            plumbing: gpu::Plumbing::new(device),
            boundary: program("boundary", include_str!("boundary.wgsl"), boundary::ENTRIES),
            cut: program("cut", &cut::source(), cut::ENTRIES),
            contours: program("contours", include_str!("tets.wgsl"), tets::ENTRIES),
            average: program("average", include_str!("average.wgsl"), average::ENTRIES),
            resample: program("resample", include_str!("resample.wgsl"), resample::ENTRIES),
        }
    }
}

/// A mesh on the GPU, for the GPU paths of the kernels: its vertices, cells and their exact
/// orientations, with a copy on the host for what float32 cannot decide there.
pub struct GpuMesh {
    pub(crate) vertices: Vec<[f32; 3]>,
    pub(crate) cells: Vec<[u32; 4]>,
    pub(crate) vertex_buffer: wgpu::Buffer,
    pub(crate) cell_buffer: wgpu::Buffer,
    pub(crate) orientation_buffer: wgpu::Buffer,
    /// The cells around each vertex, ascending, made on first use ([`average`]).
    pub(crate) incidence: OnceLock<average::Incidence>,
}

impl GpuMesh {
    /// The mesh of `vertices` and `cells` (triangles or tetrahedra, see the module) uploaded to
    /// `gpu`; the orientation of each cell is decided here, exactly.
    pub fn new(gpu: &Gpu, vertices: &[[f32; 3]], cells: &[[u32; 4]]) -> GpuMesh {
        let orientation = orientations(vertices, cells);
        let flat: Vec<f32> = vertices.iter().flatten().copied().collect();
        let signs: Vec<i32> = orientation.iter().map(|&o| i32::from(o)).collect();
        GpuMesh {
            vertex_buffer: gpu::upload(&gpu.device, "mesh vertices", &flat),
            cell_buffer: gpu::upload(&gpu.device, "mesh cells", cells),
            orientation_buffer: gpu::upload(&gpu.device, "mesh orientation", &signs),
            vertices: vertices.to_vec(),
            cells: cells.to_vec(),
            incidence: OnceLock::new(),
        }
    }

    /// Whether the GPU paths can take a mesh of `cells` cells on `gpu`: their largest buffers
    /// hold 64 bytes per cell (the keys and groups of the faces), which must fit one storage
    /// binding of the device (128 MiB, about two million cells, where WebGPU's defaults hold).
    /// The CPU twins take any mesh.
    pub fn fits(gpu: &Gpu, cells: usize) -> bool {
        let limits = gpu.device.limits();
        let binding = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        64 * cells as u64 <= binding
    }

    /// The number of vertices.
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// The number of cells.
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// Whether the cells are triangles.
    pub fn triangles(&self) -> bool {
        are_triangles(&self.cells)
    }

    /// The bytes the mesh holds on the GPU.
    pub fn bytes(&self) -> u64 {
        let incidence = self.incidence.get().map_or(0, |i| i.bytes());
        self.vertex_buffer.size()
            + self.cell_buffer.size()
            + self.orientation_buffer.size()
            + incidence
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A few tetrahedra of both orientations, from a deterministic sequence.
    fn tetrahedra() -> Vec<[[f32; 3]; 4]> {
        let mut seed = 7u32;
        let mut next = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32 * 4.0 - 2.0
        };
        (0..200)
            .map(|_| std::array::from_fn(|_| std::array::from_fn(|_| next())))
            .collect()
    }

    fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }

    #[test]
    fn faces_wound_outward_look_away_from_the_opposite_vertex() {
        for t in tetrahedra() {
            let o = orientation(&t, [0, 1, 2, 3]);
            assert_ne!(o, 0);
            let v = t.map(wide);
            let volume = dot(cross(sub(v[1], v[0]), sub(v[2], v[0])), sub(v[3], v[0]));
            assert_eq!(o, sign(volume));
            for k in 0..4 {
                let [a, b, c] = outward(k, o).map(|i| v[i]);
                let n = cross(sub(b, a), sub(c, a));
                assert!(dot(n, sub(v[k], a)) < 0.0, "face {k} of {t:?}");
            }
        }
    }

    #[test]
    fn the_inner_side_of_face_k_alternates_with_the_orientation() {
        // the resample kernels take the side of face k's plane that vertex k is on from the
        // orientation: the orientation for even k, its opposite for odd k
        for t in tetrahedra() {
            let o = orientation(&t, [0, 1, 2, 3]);
            let v = t.map(wide);
            for k in 0..4 {
                let [a, b, c] = [1, 2, 3].map(|d| v[(k + d) % 4]);
                let inner = sign(orient3d(c3(a), c3(b), c3(c), c3(v[k])));
                assert_eq!(inner, if k % 2 == 0 { o } else { -o });
            }
        }
    }

    #[test]
    fn the_slice_table_winds_each_cut_counterclockwise_seen_from_above() {
        for t in tetrahedra() {
            let o = orientation(&t, [0, 1, 2, 3]);
            let v = t.map(wide);
            for case in 1..15usize {
                // a linear function of these signs at the vertices: its gradient is "up"
                let f: [f64; 4] =
                    std::array::from_fn(|k| if case & (1 << k) != 0 { 1.0 } else { -1.0 });
                let mut ring = slice_table()[case].clone();
                if o < 0 {
                    ring.reverse();
                }
                let points: Vec<[f64; 3]> = ring
                    .iter()
                    .map(|&[k, m]| std::array::from_fn(|a| (v[k][a] + v[m][a]) / 2.0))
                    .collect();
                let n = cross(sub(points[1], points[0]), sub(points[2], points[0]));
                // up: towards the vertices above, from the plane of the cut
                let above = (0..4).find(|&k| f[k] > 0.0).expect("a vertex above");
                assert!(
                    dot(n, sub(v[above], points[0])) > 0.0,
                    "case {case} of {t:?}"
                );
            }
        }
    }
}

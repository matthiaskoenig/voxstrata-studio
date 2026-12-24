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
//! for certain is placed by the host with exact predicates. Whether an edge is a feature is
//! decided on the host for both, in float32 (a crease within rounding of the feature angle may
//! fall either way, the same way for both).
//!
//! The cells are `[u32; 4]`: four vertex indices of a tetrahedron, or three of a triangle and
//! [`NO_INDEX`]; a mesh is of one kind, which its first cell says. The vertices are float32 (the
//! GPU's) and are taken as exact: the CPU paths decide on them with exact predicates. A value
//! which is NaN or infinite is missing: no interpolation takes it.
//!
//! Both twins check their inputs alike and say what does not agree with a [`MeshError`] (a
//! length, an index past what it indexes); a GPU path also says so where the device cannot hold
//! its work ([`MeshError::TooLarge`], see [`GpuMesh::fits`]). No invocation of a GPU path runs
//! long: each does at most a tile of points, or a pass over the items around one vertex (linear
//! in its valence, never more).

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

/// Why a mesh kernel did not run: its inputs do not agree, or the device cannot hold its work.
/// The CPU and the GPU twin of a kernel check their inputs alike.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MeshError {
    /// An input of the wrong length: `found` items where there must be `expected`.
    #[error("{found} {what} where there must be {expected}")]
    Length {
        /// What the input holds.
        what: &'static str,
        /// The items there must be.
        expected: usize,
        /// The items there are.
        found: usize,
    },
    /// An index past what it indexes: item `at` of `what` names `index`, of `bound` there are.
    #[error("{what} {at} names {index}, of {bound}")]
    Index {
        /// What the index is in.
        what: &'static str,
        /// The item which holds it.
        at: usize,
        /// The index.
        index: u32,
        /// How many there are to name.
        bound: usize,
    },
    /// A buffer the device cannot bind: `bytes` bytes, past the `limit` it binds.
    #[error("{what} needs {bytes} bytes, past the {limit} a storage binding of the device holds")]
    TooLarge {
        /// What the buffer holds.
        what: &'static str,
        /// Its size.
        bytes: u64,
        /// The device's limit.
        limit: u64,
    },
}

/// An input of `found` items where there must be `expected`.
fn check_length(what: &'static str, expected: usize, found: usize) -> Result<(), MeshError> {
    if expected == found {
        Ok(())
    } else {
        Err(MeshError::Length {
            what,
            expected,
            found,
        })
    }
}

/// Each index of `items` below `bound`.
fn check_indices<const N: usize>(
    what: &'static str,
    items: &[[u32; N]],
    corners: usize,
    bound: usize,
) -> Result<(), MeshError> {
    for (at, item) in items.iter().enumerate() {
        if let Some(&index) = item[..corners].iter().find(|&&i| i as usize >= bound) {
            return Err(MeshError::Index {
                what,
                at,
                index,
                bound,
            });
        }
    }
    Ok(())
}

/// The cells' vertices among the `vertices` there are (three of a triangle, four of a
/// tetrahedron).
fn check_cells(cells: &[[u32; 4]], vertices: usize) -> Result<(), MeshError> {
    let corners = if are_triangles(cells) { 3 } else { 4 };
    check_indices("cell", cells, corners, vertices)
}

/// Whether a value is missing: NaN or infinite, which no interpolation can take.
fn missing(value: f32) -> bool {
    !value.is_finite()
}

/// The most bytes a buffer of the kernels holds on `gpu`: a storage binding, and a buffer.
pub(crate) fn binding_limit(gpu: &Gpu) -> u64 {
    let limits = gpu.device.limits();
    limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size)
}

/// A GPU path of the mesh kernels, for the largest buffer it makes ([`GpuMesh::fits`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshKernel {
    /// [`crate::Kernels::boundary`], with walls of up to one face per cell.
    Boundary,
    /// [`crate::Kernels::cut`] and [`crate::Kernels::marching_tets`].
    Cut,
    /// [`crate::Kernels::cell_to_vertex`], with a value per cell.
    Average,
    /// [`crate::Kernels::resample`].
    Resample,
}

impl MeshKernel {
    /// The largest buffer the kernel makes for a mesh of `vertices` vertices and `cells`
    /// tetrahedra, at most (a mesh of triangles needs less); the mesh's own included.
    pub fn largest_buffer(self, vertices: usize, cells: usize) -> u64 {
        let (v, c) = (vertices as u64, cells as u64);
        let per_cell = match self {
            // per sheet triangle (at most four per cell) three edge entries of 16 bytes: keys,
            // their groups and the edges
            MeshKernel::Boundary => 4 * 3 * 16,
            // per cell four points of 24 bytes
            MeshKernel::Cut => 4 * 24,
            // per cell its cells' value index and value, the mesh's cells (16 bytes each)
            MeshKernel::Average => 16,
            // per cell, as a candidate, its span of samples
            MeshKernel::Resample => 16,
        };
        let fixed = match self {
            // a texel per sample
            MeshKernel::Resample => 4 * resample::TEXELS as u64,
            _ => 0,
        };
        (per_cell * c).max(16 * c).max(12 * v + 4).max(fixed)
    }
}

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

/// The mesh kernels' programs: name, WGSL (after the shared WGSL) and entry points.
fn programs() -> [(&'static str, String, &'static [&'static str]); 5] {
    [
        (
            "boundary",
            include_str!("boundary.wgsl").to_owned(),
            boundary::ENTRIES,
        ),
        ("cut", cut::source(), cut::ENTRIES),
        (
            "contours",
            include_str!("tets.wgsl").to_owned(),
            tets::ENTRIES,
        ),
        (
            "average",
            include_str!("average.wgsl").to_owned(),
            average::ENTRIES,
        ),
        ("resample", resample::source(), resample::ENTRIES),
    ]
}

/// The WGSL of the mesh kernels' shaders by name, whole.
pub(crate) fn shader_sources() -> Vec<(&'static str, String)> {
    programs()
        .into_iter()
        .map(|(name, source, _)| (name, source))
        .chain(gpu::Plumbing::sources())
        .map(|(name, source)| (name, gpu::whole(&source)))
        .collect()
}

impl Programs {
    pub(crate) fn new(device: &wgpu::Device) -> Programs {
        let [boundary, cut, contours, average, resample] = programs()
            .map(|(label, source, entries)| gpu::Program::new(device, label, &source, entries));
        Programs {
            plumbing: gpu::Plumbing::new(device),
            boundary,
            cut,
            contours,
            average,
            resample,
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
    /// The cells around each vertex, ascending, made on the host on first use ([`average`]).
    pub(crate) incidence: OnceLock<average::Incidence>,
}

impl GpuMesh {
    /// The mesh of `vertices` and `cells` (triangles or tetrahedra, see the module) uploaded to
    /// `gpu`; the orientation of each cell is decided here, exactly. An error where a cell names
    /// a vertex past them, or the device cannot hold the mesh.
    pub fn new(gpu: &Gpu, vertices: &[[f32; 3]], cells: &[[u32; 4]]) -> Result<GpuMesh, MeshError> {
        check_cells(cells, vertices.len())?;
        let orientation = orientations(vertices, cells);
        let flat: Vec<f32> = vertices.iter().flatten().copied().collect();
        let signs: Vec<i32> = orientation.iter().map(|&o| i32::from(o)).collect();
        Ok(GpuMesh {
            vertex_buffer: gpu::upload(gpu, "mesh vertices", &flat)?,
            cell_buffer: gpu::upload(gpu, "mesh cells", cells)?,
            orientation_buffer: gpu::upload(gpu, "mesh orientation", &signs)?,
            vertices: vertices.to_vec(),
            cells: cells.to_vec(),
            incidence: OnceLock::new(),
        })
    }

    /// Whether `kernel` can take a mesh of `vertices` vertices and `cells` cells on `gpu`: its
    /// largest buffer ([`MeshKernel::largest_buffer`]) fits one storage binding of the device
    /// (128 MiB where WebGPU's defaults hold: about 700 000 cells for the boundary, 1.4 million
    /// for a cut). Where it does not, the kernel may still run (its buffers are as large as the
    /// mesh needs, which is mostly less), or say it cannot with [`MeshError::TooLarge`]; it
    /// never fails otherwise. The CPU twins take any mesh.
    pub fn fits(gpu: &Gpu, kernel: MeshKernel, vertices: usize, cells: usize) -> bool {
        kernel.largest_buffer(vertices, cells) <= binding_limit(gpu)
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

    /// The pipelines of the program `name` alone, on a device of its own.
    fn make(name: &str) {
        let gpu = pollster::block_on(Gpu::headless()).expect("a GPU (llvmpipe in CI)");
        if name == "plumbing" {
            gpu::Plumbing::new(&gpu.device);
            return;
        }
        let (label, source, entries) = programs()
            .into_iter()
            .find(|p| p.0 == name)
            .expect("a program of the name");
        gpu::Program::new(&gpu.device, label, &source, entries);
    }

    // a test for each: where a driver dies making one, a run of each alone tells which
    // (ci/windows/crash.ps1)
    #[test]
    fn the_program_boundary_is_made() {
        make("boundary");
    }

    #[test]
    fn the_program_cut_is_made() {
        make("cut");
    }

    #[test]
    fn the_program_contours_is_made() {
        make("contours");
    }

    #[test]
    fn the_program_average_is_made() {
        make("average");
    }

    #[test]
    fn the_program_resample_is_made() {
        make("resample");
    }

    #[test]
    fn the_program_plumbing_is_made() {
        make("plumbing");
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

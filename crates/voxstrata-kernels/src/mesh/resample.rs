//! A P1 field on tetrahedra resampled into a brick of a volume: each texel is the field at the
//! centre of its voxel (the voxels at the grid's edge repeated in the brick's apron, as
//! `assemble_brick` of voxstrata-data does), interpolated in the cell which holds that point;
//! NaN where no cell holds it.
//!
//! The cell of a point follows the locator of voxstrata-data: a point on the faces, edges or
//! vertices that cells share belongs to the one cell which owns it when the point is moved by an
//! infinitesimal step along (1, d, d^2) (symbolic perturbation, decided with exact predicates),
//! so every voxel gets exactly one cell; a point on the outer boundary which the step moves out
//! of the mesh belongs to the least cell holding it. The least cell which owns the point wins
//! where (in a mesh which overlaps itself) several do.
//!
//! The cells that may hold the brick's points come from the locator's buckets. On the GPU each
//! of them tests the points in its box in float32 with an error bound: a point it holds for
//! certain is its own (the least such cell wins), and a point float32 cannot decide (on a face,
//! or near one) is decided by the host, exactly, as the CPU does.

use voxstrata_render::Gpu;
use voxstrata_render::volume::{BRICK, CORE, VolumeGrid};

use super::gpu::{NONE, Work};
use super::{GpuMesh, are_triangles, c2, c3, orientation, sign, wide};
use crate::Kernels;
use robust::{orient2d, orient3d};

/// The texels of a brick.
const TEXELS: usize = (BRICK * BRICK * BRICK) as usize;

/// The buckets of a mesh's cells, as voxstrata-data's `BucketGrid` holds them (its fields,
/// borrowed): a uniform grid over the mesh's box, each bucket listing the cells whose boxes meet
/// it.
#[derive(Clone, Copy, Debug)]
pub struct CellBuckets<'a> {
    /// The lower and the upper corner of the box the buckets cover.
    pub bounds: [[f64; 3]; 2],
    /// The edges of a bucket.
    pub size: [f64; 3],
    /// The buckets per axis.
    pub dims: [u32; 3],
    /// Where the cells of each bucket start in `cells` (x fastest), and after the last bucket
    /// where they end.
    pub start: &'a [u32],
    /// The cells of each bucket.
    pub cells: &'a [u32],
}

/// The positions of the samples of a brick: per axis, per texel, the coordinate of the centre
/// of its voxel (in float64, then the nearest float32), ascending.
fn samples(grid: &VolumeGrid, level: u8, brick: [u32; 3]) -> [[f32; BRICK as usize]; 3] {
    let dims = grid.level_dims(level.into());
    let size = f64::from(grid.voxel_size) * f64::from(1u32 << level);
    std::array::from_fn(|a| {
        std::array::from_fn(|t| {
            let v = (i64::from(brick[a] * CORE) + t as i64 - 1).clamp(0, i64::from(dims[a]) - 1);
            (f64::from(grid.origin[a]) + (v as f64 + 0.5) * size) as f32
        })
    })
}

/// The cells which may hold one of `samples`, ascending: those listed in the buckets that the
/// samples' box meets, one bucket wider each way, so that a cell whose box the buckets knew in
/// other (float64) coordinates is among them.
fn candidates(
    buckets: &CellBuckets,
    cells: usize,
    samples: &[[f32; BRICK as usize]; 3],
) -> Vec<u32> {
    let mut range = [[0u32; 2]; 3];
    for a in 0..3 {
        let (lo, hi) = (
            f64::from(samples[a][0]),
            f64::from(samples[a][BRICK as usize - 1]),
        );
        let (start, size, dims) = (buckets.bounds[0][a], buckets.size[a], buckets.dims[a]);
        if dims == 0 || hi < start - size || lo > buckets.bounds[1][a] + size {
            return Vec::new();
        }
        let bucket = |x: f64, step: f64| {
            (((x - start) / size).floor() + step).clamp(0.0, f64::from(dims - 1)) as u32
        };
        range[a] = [bucket(lo, -1.0), bucket(hi, 1.0)];
    }
    let mut marked = vec![0u64; cells.div_ceil(64)];
    let [nx, ny, _] = buckets.dims.map(|d| d as usize);
    for k in range[2][0]..=range[2][1] {
        for j in range[1][0]..=range[1][1] {
            for i in range[0][0]..=range[0][1] {
                let b = i as usize + nx * (j as usize + ny * k as usize);
                let (Some(&from), Some(&to)) = (buckets.start.get(b), buckets.start.get(b + 1))
                else {
                    continue;
                };
                for &c in buckets.cells.get(from as usize..to as usize).unwrap_or(&[]) {
                    if (c as usize) < cells {
                        marked[c as usize / 64] |= 1 << (c % 64);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for (w, &bits) in marked.iter().enumerate() {
        let mut bits = bits;
        while bits != 0 {
            out.push((w * 64) as u32 + bits.trailing_zeros());
            bits &= bits - 1;
        }
    }
    out
}

/// The side of the plane through `a`, `b`, `c` that `p` moved by the infinitesimal step along
/// (1, d, d^2) is on, for `p` on that plane, as voxstrata-data's locator decides it.
fn perturbed_side(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> i8 {
    for (u, v) in [(1, 2), (2, 0), (0, 1)] {
        let n = sign(orient2d(c2(a, u, v), c2(b, u, v), c2(c, u, v)));
        if n != 0 {
            return -n;
        }
    }
    0
}

/// Whether the tetrahedron `v` (of orientation `o`) holds `p` (on its inner side of each face
/// or on the face), and whether it owns it (where `p` is on a face: on the inner side after the
/// step), exactly.
fn decide(v: [[f64; 3]; 4], o: i8, p: [f64; 3]) -> (bool, bool) {
    if o == 0 {
        return (false, false);
    }
    let mut owns = true;
    for k in 0..4 {
        let [a, b, c] = [1, 2, 3].map(|d| v[(k + d) % 4]);
        // the side of face k's plane that vertex k is on
        let inner = if k % 2 == 0 { o } else { -o };
        let s = sign(orient3d(c3(a), c3(b), c3(c), c3(p)));
        if s == 0 {
            let moved = perturbed_side(a, b, c);
            owns &= moved == inner || moved == 0;
        } else if s != inner {
            return (false, false);
        }
    }
    (true, owns)
}

fn det3(u: [f64; 3], v: [f64; 3], w: [f64; 3]) -> f64 {
    u[0] * (v[1] * w[2] - v[2] * w[1]) - u[1] * (v[0] * w[2] - v[2] * w[0])
        + u[2] * (v[0] * w[1] - v[1] * w[0])
}

/// The P1 value of `values` at `p` in tetrahedron `cell`: by its barycentric weights.
fn interpolate(vertices: &[[f32; 3]], cell: [u32; 4], values: &[f32], p: [f64; 3]) -> f32 {
    let v = cell.map(|k| wide(vertices[k as usize]));
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let volume = |q: [[f64; 3]; 4]| det3(sub(q[1], q[0]), sub(q[2], q[0]), sub(q[3], q[0]));
    let total = volume(v);
    (0..4)
        .map(|k| {
            let mut q = v;
            q[k] = p;
            volume(q) / total * f64::from(values[cell[k] as usize])
        })
        .sum::<f64>() as f32
}

/// The box of a cell: its lower and upper corner.
fn cell_box(vertices: &[[f32; 3]], cell: [u32; 4]) -> [[f32; 3]; 2] {
    let p = cell.map(|v| vertices[v as usize]);
    [
        std::array::from_fn(|a| p[0][a].min(p[1][a]).min(p[2][a]).min(p[3][a])),
        std::array::from_fn(|a| p[0][a].max(p[1][a]).max(p[2][a]).max(p[3][a])),
    ]
}

/// The samples along each axis within a box: from the first at or past its lower corner to the
/// last at or before its upper one.
fn within(samples: &[[f32; BRICK as usize]; 3], b: [[f32; 3]; 2]) -> [std::ops::Range<usize>; 3] {
    std::array::from_fn(|a| {
        samples[a].partition_point(|&x| x < b[0][a])..samples[a].partition_point(|&x| x <= b[1][a])
    })
}

fn texel(i: usize, j: usize, k: usize) -> usize {
    i + BRICK as usize * (j + BRICK as usize * k)
}

/// The cell of texel `s` (at `p`) among `candidates`, exactly: the least which owns it, else the
/// least which holds it.
fn cell_of(
    vertices: &[[f32; 3]],
    cells: &[[u32; 4]],
    candidates: &[u32],
    p: [f32; 3],
) -> Option<u32> {
    let mut holder = None;
    for &c in candidates {
        let cell = cells[c as usize];
        let b = cell_box(vertices, cell);
        if (0..3).any(|a| p[a] < b[0][a] || p[a] > b[1][a]) {
            continue;
        }
        let v = cell.map(|k| wide(vertices[k as usize]));
        let (holds, owns) = decide(v, orientation(vertices, cell), wide(p));
        if owns {
            return Some(c);
        }
        if holds && holder.is_none() {
            holder = Some(c);
        }
    }
    holder
}

/// Brick `brick` of level `level` of `grid` ([`BRICK`]^3 texels, x fastest) of the P1 field
/// `values` (one per vertex) over `cells` (tetrahedra; a mesh of triangles has no volume, so
/// every texel is NaN), the cells found through `buckets`. A texel whose voxel's centre no cell
/// holds is NaN. The values are the field's own, not those `VolumeGrid::texel` makes of them.
pub fn resample(
    vertices: &[[f32; 3]],
    cells: &[[u32; 4]],
    values: &[f32],
    buckets: &CellBuckets,
    grid: &VolumeGrid,
    level: u8,
    brick: [u32; 3],
) -> Vec<f32> {
    let mut out = vec![f32::NAN; TEXELS];
    if are_triangles(cells) {
        return out;
    }
    let samples = samples(grid, level, brick);
    let mut owner = vec![NONE; TEXELS];
    let mut holder = vec![NONE; TEXELS];
    for c in candidates(buckets, cells.len(), &samples) {
        let cell = cells[c as usize];
        let o = orientation(vertices, cell);
        if o == 0 {
            continue;
        }
        let v = cell.map(|k| wide(vertices[k as usize]));
        let [ri, rj, rk] = within(&samples, cell_box(vertices, cell));
        for k in rk {
            for j in rj.clone() {
                for i in ri.clone() {
                    let s = texel(i, j, k);
                    if owner[s] != NONE {
                        continue;
                    }
                    let p = [samples[0][i], samples[1][j], samples[2][k]];
                    let (holds, owns) = decide(v, o, wide(p));
                    if owns {
                        owner[s] = c;
                    } else if holds && holder[s] == NONE {
                        holder[s] = c;
                    }
                }
            }
        }
    }
    for k in 0..BRICK as usize {
        for j in 0..BRICK as usize {
            for i in 0..BRICK as usize {
                let s = texel(i, j, k);
                let c = if owner[s] != NONE {
                    owner[s]
                } else {
                    holder[s]
                };
                if c != NONE {
                    let p = [samples[0][i], samples[1][j], samples[2][k]];
                    out[s] = interpolate(vertices, cells[c as usize], values, wide(p));
                }
            }
        }
    }
    out
}

/// The parameters of resample.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    candidates: u32,
    pad: [u32; 3],
}

/// The entry points of resample.wgsl.
pub(crate) const ENTRIES: &[&str] = &["cover", "finish"];

impl Kernels {
    /// Brick `brick` of level `level` of `grid` of the P1 field `values` over `mesh`, as
    /// [`resample`] gives it.
    #[allow(clippy::too_many_arguments)]
    pub async fn resample(
        &self,
        gpu: &Gpu,
        mesh: &GpuMesh,
        values: &[f32],
        buckets: &CellBuckets<'_>,
        grid: &VolumeGrid,
        level: u8,
        brick: [u32; 3],
    ) -> Vec<f32> {
        assert_eq!(values.len(), mesh.vertices.len(), "a value per vertex");
        let mut out = vec![f32::NAN; TEXELS];
        if mesh.triangles() {
            return out;
        }
        let samples = samples(grid, level, brick);
        let candidates = candidates(buckets, mesh.cells.len(), &samples);
        if candidates.is_empty() {
            return out;
        }
        let programs = self.mesh_programs(gpu);
        let program = &programs.resample;
        let mut work = Work::new(gpu);
        let uniform = work.uniform(&Params {
            candidates: candidates.len() as u32,
            pad: [0; 3],
        });
        let coordinates = work.upload("resample samples", samples.as_flattened());
        let candidate_buffer = work.upload("resample cells", &candidates);
        let value_buffer = work.upload("resample values", values);
        let none = vec![NONE; TEXELS];
        let owner = work.upload("resample owners", &none);
        let doubt = work.upload("resample doubts", &none);
        let (vertex, cell) = (&mesh.vertex_buffer, &mesh.cell_buffer);
        let bindings = [
            (0, &uniform),
            (1, vertex),
            (2, cell),
            (3, &mesh.orientation_buffer),
            (4, &coordinates),
            (5, &candidate_buffer),
            (6, &owner),
            (7, &doubt),
        ];
        work.run(program, "cover", &bindings, candidates.len() as u32);
        let texels = work.zeros("resample texels", TEXELS as u64, 4);
        let state = work.zeros("resample state", TEXELS as u64, 4);
        let bindings = [
            (1, vertex),
            (2, cell),
            (4, &coordinates),
            (6, &owner),
            (7, &doubt),
            (8, &value_buffer),
            (9, &texels),
            (10, &state),
        ];
        work.run(program, "finish", &bindings, TEXELS as u32);
        let read = work
            .read_all(&[(&texels, 0, TEXELS * 4), (&state, 0, TEXELS * 4)])
            .await;
        out = crate::readback::values(&read[0]);
        let state: Vec<u32> = crate::readback::values(&read[1]);
        // the points float32 could not place: placed here, exactly
        for (s, _) in state.iter().enumerate().filter(|&(_, &d)| d != 0) {
            let b = BRICK as usize;
            let (i, j, k) = (s % b, s / b % b, s / (b * b));
            let p = [samples[0][i], samples[1][j], samples[2][k]];
            out[s] = match cell_of(&mesh.vertices, &mesh.cells, &candidates, p) {
                Some(c) => interpolate(&mesh.vertices, mesh.cells[c as usize], values, wide(p)),
                None => f32::NAN,
            };
        }
        out
    }
}

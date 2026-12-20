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
//! A texel whose cell has a vertex without a value (NaN or infinite) is NaN.
//!
//! The cells that may hold the brick's points come from the locator's buckets. On the GPU they
//! test the points in their boxes in float32 with an error bound, in tiles of at most 64 points
//! each (so no invocation runs long, however large a cell): a point a cell holds for certain is
//! its own (the least such cell wins), and the points float32 cannot decide (on a face, or near
//! one) are decided by the host, exactly, as the CPU does: cell by cell (those the buckets list
//! around the doubtful points), the doubtful points in its box, so the host does no more than the
//! CPU however many points are doubtful.

use voxstrata_render::Gpu;
use voxstrata_render::volume::{BRICK, CORE, VolumeGrid};

use super::gpu::{NONE, Work};
use super::{
    GpuMesh, MeshError, are_triangles, c2, c3, check_cells, check_length, missing, orientation,
    sign, wide,
};
use crate::Kernels;
use robust::{orient2d, orient3d};

/// The texels of a brick.
pub(crate) const TEXELS: usize = (BRICK * BRICK * BRICK) as usize;

/// The most points an invocation of the GPU tests.
const TILE: u32 = 64;

/// The most tiles of one dispatch (and submission), so that none runs long.
const DISPATCH_TILES: u32 = 1 << 20;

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

/// The cells which may hold a point of the box from `lo` to `hi`, ascending: those listed in the
/// buckets that the box meets, one bucket wider each way, so that a cell whose box the buckets
/// knew in other (float64) coordinates is among them. Every cell whose box holds a point is
/// among them for any box which holds the point, so the cells of a point are found among the
/// candidates of any box around it.
fn candidates(buckets: &CellBuckets, cells: usize, lo: [f32; 3], hi: [f32; 3]) -> Vec<u32> {
    let mut range = [[0u32; 2]; 3];
    for a in 0..3 {
        let (lo, hi) = (f64::from(lo[a]), f64::from(hi[a]));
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
    tally();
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

/// The P1 value of `values` at `p` in tetrahedron `cell`: by its barycentric weights; NaN where a
/// vertex has no value.
fn interpolate(vertices: &[[f32; 3]], cell: [u32; 4], values: &[f32], p: [f64; 3]) -> f32 {
    if cell.iter().any(|&k| missing(values[k as usize])) {
        return f32::NAN;
    }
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

/// The bits of the samples `range` of a row of the brick.
fn row_bits(range: &std::ops::Range<usize>) -> u64 {
    let below = |n: usize| if n >= 64 { u64::MAX } else { (1u64 << n) - 1 };
    below(range.end) & !below(range.start)
}

/// The cells which may hold one of `samples` ([`candidates`] of their box).
fn brick_candidates(
    buckets: &CellBuckets,
    cells: usize,
    samples: &[[f32; BRICK as usize]; 3],
) -> Vec<u32> {
    let last = BRICK as usize - 1;
    let lo = std::array::from_fn(|a| samples[a][0]);
    let hi = std::array::from_fn(|a| samples[a][last]);
    candidates(buckets, cells, lo, hi)
}

/// The cells of the samples marked in `doubt` (per row of the brick, `j + BRICK k`, bit `i` for
/// texel `(i, j, k)`), exactly, as [`resample`] decides them: the least cell which owns each,
/// else the least which holds it, [`NONE`] where none does. Cell by cell, in ascending order,
/// among the candidates of the marked samples' box, the marked samples in its box which no cell
/// owns yet.
fn place_doubtful(
    vertices: &[[f32; 3]],
    cells: &[[u32; 4]],
    buckets: &CellBuckets,
    samples: &[[f32; BRICK as usize]; 3],
    mut doubt: Vec<u64>,
) -> Vec<(usize, u32)> {
    let b = BRICK as usize;
    let mut marked = Vec::new();
    for (w, &bits) in doubt.iter().enumerate() {
        let mut bits = bits;
        while bits != 0 {
            marked.push(64 * w + bits.trailing_zeros() as usize);
            bits &= bits - 1;
        }
    }
    let Some(&first) = marked.first() else {
        return Vec::new();
    };
    let at = |s: usize| [s % b, s / b % b, s / (b * b)];
    let (mut lo, mut hi) = (at(first), at(first));
    for &s in &marked {
        let p = at(s);
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    let around = candidates(
        buckets,
        cells.len(),
        std::array::from_fn(|a| samples[a][lo[a]]),
        std::array::from_fn(|a| samples[a][hi[a]]),
    );
    let mut owner = vec![NONE; TEXELS];
    let mut holder = vec![NONE; TEXELS];
    for c in around {
        let cell = cells[c as usize];
        let [ri, rj, rk] = within(samples, cell_box(vertices, cell));
        let mask = row_bits(&ri);
        let mut placed = None;
        for k in rk {
            for j in rj.clone() {
                let row = j + b * k;
                let mut bits = doubt[row] & mask;
                while bits != 0 {
                    let i = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    // decided once the cell has a doubtful sample in its box
                    let &mut (v, o) = placed.get_or_insert_with(|| {
                        let o = orientation(vertices, cell);
                        if o != 0 {
                            tally();
                        }
                        (cell.map(|k| wide(vertices[k as usize])), o)
                    });
                    if o == 0 {
                        break;
                    }
                    let s = texel(i, j, k);
                    let p = [samples[0][i], samples[1][j], samples[2][k]];
                    let (holds, owns) = decide(v, o, wide(p));
                    if owns {
                        owner[s] = c;
                        doubt[row] &= !(1 << i);
                    } else if holds && holder[s] == NONE {
                        holder[s] = c;
                    }
                }
            }
        }
    }
    marked
        .into_iter()
        .map(|s| {
            (
                s,
                if owner[s] != NONE {
                    owner[s]
                } else {
                    holder[s]
                },
            )
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    /// The exact tests this thread made: of a cell's box, or of a point in a cell.
    static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// One exact test more.
fn tally() {
    #[cfg(test)]
    WORK.with(|w| w.set(w.get() + 1));
}

/// Brick `brick` of level `level` of `grid` ([`BRICK`]^3 texels, x fastest) of the P1 field
/// `values` (one per vertex) over `cells` (tetrahedra; a mesh of triangles has no volume, so
/// every texel is NaN), the cells found through `buckets`. A texel whose voxel's centre no cell
/// holds is NaN. The values are the field's own, not those `VolumeGrid::texel` makes of them.
/// An error where `values` is not one per vertex, or a cell names a vertex past `vertices`.
pub fn resample(
    vertices: &[[f32; 3]],
    cells: &[[u32; 4]],
    values: &[f32],
    buckets: &CellBuckets,
    grid: &VolumeGrid,
    level: u8,
    brick: [u32; 3],
) -> Result<Vec<f32>, MeshError> {
    check_length("values", vertices.len(), values.len())?;
    check_cells(cells, vertices.len())?;
    let mut out = vec![f32::NAN; TEXELS];
    if are_triangles(cells) {
        return Ok(out);
    }
    let samples = samples(grid, level, brick);
    let mut owner = vec![NONE; TEXELS];
    let mut holder = vec![NONE; TEXELS];
    for c in brick_candidates(buckets, cells.len(), &samples) {
        let cell = cells[c as usize];
        let o = orientation(vertices, cell);
        if o == 0 {
            continue;
        }
        let v = cell.map(|k| wide(vertices[k as usize]));
        let [ri, rj, rk] = within(&samples, cell_box(vertices, cell));
        tally();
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
    Ok(out)
}

/// The parameters of resample.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    candidates: u32,
    tiles: u32,
    offset: u32,
    pad: u32,
}

/// The entry points of resample.wgsl.
pub(crate) const ENTRIES: &[&str] = &["measure", "cover", "finish"];

/// resample.wgsl after [`TILE`].
pub(crate) fn source() -> String {
    format!(
        "const TILE: u32 = {TILE}u;\n{}",
        include_str!("resample.wgsl")
    )
}

/// The boxes of samples of the cells which may hold some, on the GPU, for `cover`.
struct Boxes {
    /// Per candidate: the cell, its box's first sample along each axis and its samples along
    /// each axis (8 bits each, x lowest), 0.
    boxes: wgpu::Buffer,
    /// Per candidate its first tile; after the last the tiles of all.
    first: wgpu::Buffer,
    /// The tiles of all.
    tiles: u32,
}

impl Kernels {
    /// The boxes of the `n` cells of `candidates` in the brick's samples `coordinates`, cut into
    /// tiles of at most [`TILE`] samples.
    async fn boxes(
        &self,
        work: &mut Work<'_>,
        mesh: &GpuMesh,
        coordinates: &wgpu::Buffer,
        candidates: &wgpu::Buffer,
        n: u32,
    ) -> Result<Boxes, MeshError> {
        let programs = self.mesh_programs(work.gpu);
        let uniform = work.uniform(&Params {
            candidates: n,
            tiles: 0,
            offset: 0,
            pad: 0,
        });
        let boxes = work.zeros("resample boxes", u64::from(n), 16)?;
        let first = work.zeros("resample first tiles", u64::from(n) + 1, 4)?;
        let bindings = [
            (0, &uniform),
            (1, &mesh.vertex_buffer),
            (2, &mesh.cell_buffer),
            (3, &mesh.orientation_buffer),
            (4, coordinates),
            (5, candidates),
            (11, &boxes),
            (12, &first),
        ];
        work.run(&programs.resample, "measure", &bindings, n);
        // each sample lies in the boxes of a few cells, so the tiles of all fit a u32
        let (total, at) = work.scan(&programs.plumbing, &first, n + 1)?;
        let tiles = work.read(&total, at, 1).await[0];
        Ok(Boxes {
            boxes,
            first,
            tiles,
        })
    }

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
    ) -> Result<Vec<f32>, MeshError> {
        check_length("values", mesh.vertices.len(), values.len())?;
        if mesh.triangles() {
            return Ok(vec![f32::NAN; TEXELS]);
        }
        let samples = samples(grid, level, brick);
        let candidates = brick_candidates(buckets, mesh.cells.len(), &samples);
        if candidates.is_empty() {
            return Ok(vec![f32::NAN; TEXELS]);
        }
        let program = &self.mesh_programs(gpu).resample;
        let mut work = Work::new(gpu);
        let coordinates = work.upload("resample samples", samples.as_flattened())?;
        let candidate_buffer = work.upload("resample cells", &candidates)?;
        let n = candidates.len() as u32;
        let boxes = self
            .boxes(&mut work, mesh, &coordinates, &candidate_buffer, n)
            .await?;
        let value_buffer = work.upload("resample values", values)?;
        let none = vec![NONE; TEXELS];
        let owner = work.upload("resample owners", &none)?;
        let doubt = work.upload("resample doubts", &none)?;
        let (vertex, cell) = (&mesh.vertex_buffer, &mesh.cell_buffer);
        // the tiles in dispatches of at most DISPATCH_TILES, each submitted alone
        for offset in (0..boxes.tiles).step_by(DISPATCH_TILES as usize) {
            let uniform = work.uniform(&Params {
                candidates: n,
                tiles: boxes.tiles,
                offset,
                pad: 0,
            });
            let bindings = [
                (0, &uniform),
                (1, vertex),
                (2, cell),
                (3, &mesh.orientation_buffer),
                (4, &coordinates),
                (6, &owner),
                (7, &doubt),
                (11, &boxes.boxes),
                (12, &boxes.first),
            ];
            let items = (boxes.tiles - offset).min(DISPATCH_TILES);
            work.run(program, "cover", &bindings, items);
            work.submit();
        }
        let texels = work.zeros("resample texels", TEXELS as u64, 4)?;
        let state = work.zeros("resample state", TEXELS as u64, 4)?;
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
        let mut out: Vec<f32> = crate::readback::values(&read[0]);
        let state: Vec<u32> = crate::readback::values(&read[1]);
        // the points float32 could not place: placed here, exactly
        let mut doubtful = vec![0u64; TEXELS / 64];
        for (s, _) in state.iter().enumerate().filter(|&(_, &d)| d != 0) {
            doubtful[s / 64] |= 1 << (s % 64);
        }
        let b = BRICK as usize;
        for (s, c) in place_doubtful(&mesh.vertices, &mesh.cells, buckets, &samples, doubtful) {
            let p = [
                samples[0][s % b],
                samples[1][s / b % b],
                samples[2][s / (b * b)],
            ];
            out[s] = match c {
                NONE => f32::NAN,
                c => interpolate(&mesh.vertices, mesh.cells[c as usize], values, wide(p)),
            };
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The result of `f` and the exact tests it made.
    fn counted<T>(f: impl FnOnce() -> T) -> (T, u64) {
        WORK.with(|w| w.set(0));
        let out = f();
        (out, WORK.with(|w| w.get()))
    }

    /// `n` unit cubes per axis, each six tetrahedra about its main diagonal (Kuhn).
    fn kuhn(n: u32) -> (Vec<[f32; 3]>, Vec<[u32; 4]>) {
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

    #[test]
    fn the_host_places_the_doubtful_samples_with_no_more_work_than_the_cpu() {
        // voxel centres on the cubes' faces, on their diagonal planes, edges and corners: most
        // of them on a face of some cell, which float32 cannot place
        let n = 4;
        let (vertices, cells) = kuhn(n);
        let values: Vec<f32> = vertices
            .iter()
            .map(|p| p[0] - 2.0 * p[1] + 3.0 * p[2])
            .collect();
        let grid = VolumeGrid::new([4 * n + 1; 3], 1, 0.25, [-0.125; 3].into());
        let all: Vec<u32> = (0..cells.len() as u32).collect();
        let edge = f64::from(n);
        let buckets = CellBuckets {
            bounds: [[0.0; 3], [edge; 3]],
            size: [edge; 3],
            dims: [1; 3],
            start: &[0, cells.len() as u32],
            cells: &all,
        };
        let (cpu, cpu_work) =
            counted(|| resample(&vertices, &cells, &values, &buckets, &grid, 0, [0; 3]).unwrap());
        let gpu = pollster::block_on(Gpu::headless()).expect("a GPU");
        let kernels = Kernels::new(&gpu);
        let mesh = GpuMesh::new(&gpu, &vertices, &cells).unwrap();
        let (on_gpu, gpu_work) = counted(|| {
            pollster::block_on(kernels.resample(&gpu, &mesh, &values, &buckets, &grid, 0, [0; 3]))
                .unwrap()
        });
        for (g, c) in on_gpu.iter().zip(&cpu) {
            assert!(
                (g.is_nan() && c.is_nan()) || (g - c).abs() < 1e-4,
                "{g} against {c}"
            );
        }
        assert!(cpu.iter().all(|v| v.is_finite()));
        assert!(gpu_work > 0, "some samples are doubtful");
        assert!(
            gpu_work <= cpu_work,
            "the host made {gpu_work} tests, the CPU {cpu_work}"
        );
    }

    #[test]
    fn a_cell_with_a_vertex_not_finite_has_an_empty_box_and_no_tiles() {
        // the last cell's far corner is not a number (or infinite): its box is empty (whatever
        // a device's min and max make of a NaN), never wrapped past the brick, and it holds no
        // sample
        let (mut vertices, mut cells) = kuhn(2);
        let n = vertices.len() as u32;
        for far in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            vertices.truncate(n as usize);
            cells.truncate(48);
            vertices.extend([[0.5, 0.5, 0.5], [1.5, 0.5, 0.5], [0.5, 1.5, 0.5], [far; 3]]);
            cells.push([n, n + 1, n + 2, n + 3]);
            let grid = VolumeGrid::new([62; 3], 1, 2.0 / 62.0, [0.0; 3].into());
            let samples = samples(&grid, 0, [0; 3]);
            let candidates: Vec<u32> = (0..cells.len() as u32).collect();
            let gpu = pollster::block_on(Gpu::headless()).expect("a GPU");
            let kernels = Kernels::new(&gpu);
            let mesh = GpuMesh::new(&gpu, &vertices, &cells).unwrap();
            let mut work = Work::new(&gpu);
            let coordinates = work.upload("samples", samples.as_flattened()).unwrap();
            let listed = work.upload("candidates", &candidates).unwrap();
            let count = candidates.len() as u32;
            let read = pollster::block_on(async {
                let b = kernels
                    .boxes(&mut work, &mesh, &coordinates, &listed, count)
                    .await
                    .unwrap();
                let bytes = candidates.len();
                work.read_all(&[(&b.boxes, 0, bytes * 16), (&b.first, 0, bytes * 4 + 4)])
                    .await
            });
            let boxes: Vec<[u32; 4]> = crate::readback::values(&read[0]);
            let first: Vec<u32> = crate::readback::values(&read[1]);
            let last = cells.len() - 1;
            let [start, size] = [boxes[last][1], boxes[last][2]].map(|b| b.to_le_bytes());
            for a in 0..3 {
                assert!(
                    u32::from(start[a]) + u32::from(size[a]) <= 64,
                    "{far}: axis {a} from {} for {}",
                    start[a],
                    size[a]
                );
            }
            assert_eq!(size, [0; 4], "{far}: an empty box");
            assert_eq!(first[last + 1], first[last], "{far}: no tiles");
        }
    }

    #[test]
    fn the_gpu_tests_at_most_a_tile_of_points_per_invocation() {
        // a cell over the whole brick, and small ones
        let (mut vertices, mut cells) = kuhn(2);
        let n = vertices.len() as u32;
        vertices.extend([
            [-50.0, -50.0, -50.0],
            [150.0, -50.0, -50.0],
            [-50.0, 150.0, -50.0],
            [-50.0, -50.0, 150.0],
        ]);
        cells.push([n, n + 1, n + 2, n + 3]);
        let grid = VolumeGrid::new([62; 3], 1, 1.0 / 31.0, [0.0; 3].into());
        let samples = samples(&grid, 0, [0; 3]);
        let candidates: Vec<u32> = (0..cells.len() as u32).collect();
        let gpu = pollster::block_on(Gpu::headless()).expect("a GPU");
        let kernels = Kernels::new(&gpu);
        let mesh = GpuMesh::new(&gpu, &vertices, &cells).unwrap();
        let mut work = Work::new(&gpu);
        let coordinates = work.upload("samples", samples.as_flattened()).unwrap();
        let listed = work.upload("candidates", &candidates).unwrap();
        let count = candidates.len() as u32;
        let (read, tiles) = pollster::block_on(async {
            let b = kernels
                .boxes(&mut work, &mesh, &coordinates, &listed, count)
                .await
                .unwrap();
            let bytes = candidates.len();
            let read = work
                .read_all(&[(&b.boxes, 0, bytes * 16), (&b.first, 0, bytes * 4)])
                .await;
            (read, b.tiles)
        });
        let boxes: Vec<[u32; 4]> = crate::readback::values(&read[0]);
        let first: Vec<u32> = crate::readback::values(&read[1]);
        // each cell's box as the CPU has it, in tiles of at most TILE samples
        let mut expected = 0;
        for (c, &cell) in cells.iter().enumerate() {
            let r = within(&samples, cell_box(&vertices, cell));
            let pack = |x: [usize; 3]| (x[0] | x[1] << 8 | x[2] << 16) as u32;
            assert_eq!(boxes[c][0], c as u32);
            assert_eq!(boxes[c][1], pack(r.clone().map(|r| r.start)), "cell {c}");
            assert_eq!(boxes[c][2], pack(r.clone().map(|r| r.len())), "cell {c}");
            assert_eq!(first[c], expected);
            expected += (r.iter().map(|r| r.len() as u32).product::<u32>()).div_ceil(TILE);
        }
        assert_eq!(tiles, expected);
        assert_eq!(
            boxes[cells.len() - 1][2],
            64 | 64 << 8 | 64 << 16,
            "the whole brick"
        );
        assert!(tiles >= TEXELS as u32 / TILE);
    }
}

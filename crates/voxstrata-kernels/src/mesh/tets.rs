//! Marching tetrahedra (the cut at a level of a P1 field, cut.rs) and contour lines of a P1 field
//! on triangles (marching triangles), as pressure lines on a surface or a cut.
//!
//! A contour line follows the rule of the cuts: a vertex whose value is at least the level is
//! above it, and the point of an edge from below to above is the vertex above where that one is
//! exactly on the level. A triangle with a value which is missing (NaN or infinite) gives no
//! line, nor does one which touches the level at a vertex only. A line along an edge on the level is drawn by each of
//! its triangles which has a vertex below.

use voxstrata_render::Gpu;

use super::cut::{IsoMesh, Level, slice};
use super::gpu::Work;
use super::{GpuMesh, MeshError, check_indices, check_length, missing};
use crate::Kernels;

/// The iso-surface at `level` of `values` (one per vertex) over `cells` (tetrahedra; a mesh of
/// triangles has none): the cut where the values are `level`, its triangles wound
/// counterclockwise seen from the greater values. A tetrahedron with a value which is missing
/// (NaN or infinite) gives nothing. An error where `values` is not one per vertex, or a cell
/// names a vertex past `vertices`.
pub fn marching_tets(
    vertices: &[[f32; 3]],
    cells: &[[u32; 4]],
    values: &[f32],
    level: f32,
) -> Result<IsoMesh, MeshError> {
    slice(vertices, cells, values, Level::exactly(level), None)
}

/// The point where the level crosses the edge from `a` (below) to `b` (above), and whether it
/// is the vertex `b` (on the level); the float32 operations of tets.wgsl's `crossing`.
fn crossing(pa: [f32; 3], pb: [f32; 3], va: f32, vb: f32, level: f32) -> ([f32; 3], bool) {
    if vb == level {
        return (pb, true);
    }
    let w = (level - va) / (vb - va);
    (std::array::from_fn(|x| pa[x] + w * (pb[x] - pa[x])), false)
}

/// The segment of `levels[l]` across a triangle of corners `p` and values `v`, if any: from
/// the first edge it crosses to the second (edges in order 0-1, 1-2, 2-0).
fn segment(p: [[f32; 3]; 3], v: [f32; 3], level: f32) -> Option<[[f32; 3]; 2]> {
    let above = v.map(|x| x >= level);
    let mut ends = Vec::with_capacity(2);
    for k in 0..3 {
        let m = (k + 1) % 3;
        if above[k] != above[m] {
            let (lo, hi) = if above[k] { (m, k) } else { (k, m) };
            let (at, vertex) = crossing(p[lo], p[hi], v[lo], v[hi], level);
            ends.push((at, vertex.then_some(hi)));
        }
    }
    let [(a, va), (b, vb)] = ends[..] else {
        return None;
    };
    // both ends at the one vertex on the level: no line
    (va.is_none() || va != vb).then_some([a, b])
}

/// The contour lines at `levels` of `values` (one per point) on `triangles` over `points`, as
/// segments: triangle by triangle, at each level in turn. An error where `values` is not one
/// per point, or a triangle names a point past `points`.
pub fn contours_on(
    points: &[[f32; 3]],
    triangles: &[[u32; 3]],
    values: &[f32],
    levels: &[f32],
) -> Result<Vec<[[f32; 3]; 2]>, MeshError> {
    check_contours(points, triangles, values)?;
    let mut out = Vec::new();
    for t in triangles {
        let v = t.map(|i| values[i as usize]);
        if v.iter().any(|&x| missing(x)) {
            continue;
        }
        let p = t.map(|i| points[i as usize]);
        for &level in levels.iter().filter(|l| l.is_finite()) {
            out.extend(segment(p, v, level));
        }
    }
    Ok(out)
}

/// The inputs of [`contours_on`] agree: a value per point, the triangles' corners among them.
fn check_contours(
    points: &[[f32; 3]],
    triangles: &[[u32; 3]],
    values: &[f32],
) -> Result<(), MeshError> {
    check_length("values", points.len(), values.len())?;
    check_indices("triangle", triangles, 3, points.len())
}

/// The parameters of tets.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    triangles: u32,
    levels: u32,
    pad: [u32; 2],
}

/// The entry points of tets.wgsl.
pub(crate) const ENTRIES: &[&str] = &["count", "emit"];

impl Kernels {
    /// The iso-surface of `mesh` at `level` of `values`, as [`marching_tets`] gives it, of at
    /// most `limit` triangles: beyond them it holds the surface of the cells up to where they
    /// fit and says it is not complete.
    pub async fn marching_tets(
        &self,
        gpu: &Gpu,
        mesh: &GpuMesh,
        values: &[f32],
        level: f32,
        limit: u32,
    ) -> Result<IsoMesh, MeshError> {
        self.slice(gpu, mesh, values, Level::exactly(level), None, limit)
            .await
    }

    /// The contour lines at `levels` of `values` on `triangles` over `points`, as
    /// [`contours_on`] gives them.
    pub async fn contours_on(
        &self,
        gpu: &Gpu,
        points: &[[f32; 3]],
        triangles: &[[u32; 3]],
        values: &[f32],
        levels: &[f32],
    ) -> Result<Vec<[[f32; 3]; 2]>, MeshError> {
        check_contours(points, triangles, values)?;
        let levels: Vec<f32> = levels.iter().copied().filter(|l| l.is_finite()).collect();
        if triangles.is_empty() || levels.is_empty() {
            return Ok(Vec::new());
        }
        let programs = self.mesh_programs(gpu);
        let program = &programs.contours;
        let mut work = Work::new(gpu);
        let n = triangles.len() as u32;
        let uniform = work.uniform(&Params {
            triangles: n,
            levels: levels.len() as u32,
            pad: [0; 2],
        });
        let flat: Vec<f32> = points.iter().flatten().copied().collect();
        let point_buffer = work.upload("contour points", &flat)?;
        let corners: Vec<u32> = triangles.iter().flatten().copied().collect();
        let triangle_buffer = work.upload("contour triangles", &corners)?;
        let value_buffer = work.upload("contour values", values)?;
        let level_buffer = work.upload("contour levels", &levels)?;
        let count = work.zeros("contour counts", u64::from(n), 4)?;
        let bindings = [
            (0, &uniform),
            (1, &point_buffer),
            (2, &triangle_buffer),
            (3, &value_buffer),
            (4, &level_buffer),
            (5, &count),
        ];
        work.run(program, "count", &bindings, n);
        let (s, si) = work.scan(&programs.plumbing, &count, n)?;
        let segments: u32 = work.read(&s, si, 1).await[0];
        if segments == 0 {
            return Ok(Vec::new());
        }
        let out = work.zeros("contour segments", u64::from(segments), 24)?;
        let bindings = [
            (0, &uniform),
            (1, &point_buffer),
            (2, &triangle_buffer),
            (3, &value_buffer),
            (4, &level_buffer),
            (5, &count),
            (6, &out),
        ];
        work.run(program, "emit", &bindings, n);
        Ok(work.read(&out, 0, segments as usize).await)
    }
}

//! Cuts of a mesh of tetrahedra at a level of a P1 field: by an axis-aligned plane (the field is
//! the coordinate along the axis) or at an iso-value (marching tetrahedra, tets.rs).
//!
//! A vertex is above the level where its value is at least the level, so a vertex exactly on it
//! counts as above it: the cut is that of a level lowered by an infinitesimal step (symbolic
//! perturbation), with no tolerance. A tetrahedron with vertices on both sides is cut along the
//! edges from a vertex below to one above; the point of such an edge is the vertex above where
//! that one lies exactly on the level, so the points of the tetrahedra around it are one. Points
//! are shared by the tetrahedra which meet at them. A tetrahedron whose cut has fewer than three
//! distinct points (it touches the level at a vertex or an edge) gives nothing, nor does one
//! without volume or with a value which is NaN. So a level through vertices, edges or faces
//! gives neither holes nor doubled faces: a face in the level is cut once, by its tetrahedron
//! below, while the one above it has no vertex below. A plane at the lowest coordinate of a
//! mesh cuts nothing (the mesh lies above it); at the highest it cuts the faces there.
//!
//! The order of everything is the CPU's on the GPU too: the triangles by cell and around each
//! cut, the points in the order they are first met, the outline in the order of the triangles.

use std::collections::HashMap;

use voxstrata_render::{Axis, Gpu};

use super::gpu::{NONE, Work};
use super::{GpuMesh, are_triangles, orientations, slice_table};
use crate::Kernels;

/// The cut of a mesh at a level: triangles over points on its edges.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cut {
    /// The points in um.
    pub points: Vec<[f32; 3]>,
    /// The edge of each point, vertex indices `[a, b]` with `a` below the level and `b` above;
    /// `[b, b]` for a vertex exactly on the level.
    pub edge: Vec<[u32; 2]>,
    /// The weight of each point: a P1 field's value there is `(1 - w) v[a] + w v[b]`.
    pub weight: Vec<f32>,
    /// The triangles, point indices, wound counterclockwise seen from above the level (from the
    /// side of the greater coordinate, or of the greater values).
    pub triangles: Vec<[u32; 3]>,
    /// The tetrahedron of each triangle.
    pub cell_of: Vec<u32>,
    /// The sides of triangles which are no other triangle's, wound as their triangle: where the
    /// cut meets the boundary of the mesh.
    pub outline: Vec<[u32; 2]>,
    /// Whether the cut is whole: false when it had more triangles than asked for, so that it
    /// holds the cut of the cells up to where they fitted.
    pub complete: bool,
}

/// An iso-surface: the cut of a P1 field at a level.
pub type IsoMesh = Cut;

/// How the values are compared with a level, exactly in float32.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Level {
    /// A value is above where it is at least this.
    pub(crate) threshold: f32,
    /// Whether a value equal to the threshold lies exactly on the level.
    pub(crate) exact: bool,
    /// The level as near as float32 has it, where the points are.
    pub(crate) near: f32,
}

impl Level {
    /// The level `at` (f64) for float32 values: a value is at least `at` exactly where it is at
    /// least the least float32 which is; `None` for a level which is not finite in float32.
    pub(crate) fn of(at: f64) -> Option<Level> {
        let near = at as f32;
        if !near.is_finite() {
            return None;
        }
        let threshold = if f64::from(near) < at {
            near.next_up()
        } else {
            near
        };
        Some(Level {
            threshold,
            exact: f64::from(near) == at,
            near,
        })
    }

    /// The level `at` of float32 values.
    pub(crate) fn exactly(at: f32) -> Option<Level> {
        at.is_finite().then_some(Level {
            threshold: at,
            exact: true,
            near: at,
        })
    }
}

/// A tetrahedron's place about a level: bit `k` (`k` below 4) for vertex `k` above it, bit
/// `4 + k` for vertex `k` exactly on it, bit 8 for a negative orientation, bit 9 where it is cut
/// at all (as `classify` of cut.wgsl).
fn classify(values: [f32; 4], orientation: i8, level: Level) -> u32 {
    if orientation == 0 || values.iter().any(|v| v.is_nan()) {
        return 0;
    }
    let mut code = 0;
    for (k, &v) in values.iter().enumerate() {
        if v >= level.threshold {
            code |= 1 << k;
            if level.exact && v == level.threshold {
                code |= 1 << (4 + k);
            }
        }
    }
    if code & 15 == 0 || code & 15 == 15 {
        return 0;
    }
    if orientation < 0 {
        code |= 1 << 8;
    }
    code | 1 << 9
}

/// The edges a cut of `code` crosses, in order around it, wound counterclockwise seen from
/// above.
fn ring(code: u32) -> Vec<[usize; 2]> {
    let mut ring = slice_table()[(code & 15) as usize].clone();
    if code & 1 << 8 != 0 {
        ring.reverse();
    }
    ring
}

/// The key of the point on edge `[k, m]` (local, `k` below) of `cell`: the vertex above where it
/// is on the level.
fn point_key(code: u32, cell: [u32; 4], [k, m]: [usize; 2]) -> (u32, u32) {
    if code & 1 << (4 + m) != 0 {
        (cell[m], cell[m])
    } else {
        (cell[k], cell[m])
    }
}

/// The points of a ring which stay: each unless the next is the same point.
fn distinct(points: &[u32]) -> Vec<u32> {
    let n = points.len();
    (0..n)
        .filter(|&j| points[j] != points[(j + 1) % n])
        .map(|j| points[j])
        .collect()
}

/// The cut of `cells` at `level` of `values` (one per vertex); `axis`: the values are the
/// coordinates along this axis, so the points lie exactly in the plane.
pub(crate) fn slice(
    vertices: &[[f32; 3]],
    cells: &[[u32; 4]],
    values: &[f32],
    level: Option<Level>,
    axis: Option<usize>,
) -> Cut {
    let mut out = Cut {
        complete: true,
        ..Cut::default()
    };
    let Some(level) = level else {
        return out;
    };
    if are_triangles(cells) {
        return out;
    }
    let orientation = orientations(vertices, cells);
    let mut index: HashMap<(u32, u32), u32> = HashMap::new();
    // the sides of the triangles which are sides of their cut, not across it
    let mut sides: Vec<(u32, u32)> = Vec::new();
    for (t, &cell) in cells.iter().enumerate() {
        let code = classify(cell.map(|v| values[v as usize]), orientation[t], level);
        if code == 0 {
            continue;
        }
        let ring = ring(code);
        let keys: Vec<(u32, u32)> = ring.iter().map(|&e| point_key(code, cell, e)).collect();
        // a point stands for its key, so the ring's distinct keys are its distinct points
        let kept = (0..keys.len())
            .filter(|&j| keys[j] != keys[(j + 1) % keys.len()])
            .count();
        if kept < 3 {
            continue;
        }
        let points: Vec<u32> = keys
            .iter()
            .map(|&(a, b)| {
                *index.entry((a, b)).or_insert_with(|| {
                    let p = out.points.len() as u32;
                    if a == b {
                        out.points.push(vertices[b as usize]);
                        out.weight.push(0.0);
                    } else {
                        let (va, vb) = (values[a as usize], values[b as usize]);
                        let w = (level.near - va) / (vb - va);
                        let (pa, pb) = (vertices[a as usize], vertices[b as usize]);
                        let mut at: [f32; 3] = std::array::from_fn(|x| pa[x] + w * (pb[x] - pa[x]));
                        if let Some(axis) = axis {
                            at[axis] = level.near;
                        }
                        out.points.push(at);
                        out.weight.push(w);
                    }
                    out.edge.push([a, b]);
                    p
                })
            })
            .collect();
        let ring = distinct(&points);
        let d = ring.len();
        for i in 0..d - 2 {
            let tri = [ring[0], ring[i + 1], ring[i + 2]];
            out.triangles.push(tri);
            out.cell_of.push(t as u32);
            for s in 0..3 {
                let real = (s == 0 && i == 0) || s == 1 || (s == 2 && i == d - 3);
                sides.push(if real {
                    (tri[s], tri[(s + 1) % 3])
                } else {
                    (NONE, NONE)
                });
            }
        }
    }
    let key = |&(p, q): &(u32, u32)| (p.min(q), p.max(q));
    let mut count: HashMap<(u32, u32), u32> = HashMap::new();
    for s in sides.iter().filter(|s| s.0 != NONE) {
        *count.entry(key(s)).or_default() += 1;
    }
    out.outline = sides
        .iter()
        .filter(|s| s.0 != NONE && count[&key(s)] == 1)
        .map(|&(p, q)| [p, q])
        .collect();
    out
}

/// The cut of `cells` (tetrahedra; a mesh of triangles has none) by the plane where the
/// coordinate along `axis` is `at`.
pub fn cut(vertices: &[[f32; 3]], cells: &[[u32; 4]], axis: Axis, at: f64) -> Cut {
    let a = axis.index();
    let values: Vec<f32> = vertices.iter().map(|v| v[a]).collect();
    slice(vertices, cells, &values, Level::of(at), Some(a))
}

/// A point of a cut as the GPU writes it.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuPoint {
    at: [f32; 3],
    edge: [u32; 2],
    weight: f32,
}

/// The parameters of cut.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    cells: u32,
    threshold: f32,
    exact: u32,
    near: f32,
    axis: u32,
    limit: u32,
    slots: u32,
    sides: u32,
}

/// The entry points of cut.wgsl.
pub(crate) const ENTRIES: &[&str] = &[
    "classify",
    "stop",
    "point_keys",
    "point_flags",
    "point_emit",
    "triangle_emit",
    "outline_flags",
    "outline_emit",
];

/// cut.wgsl after the slice table it reads, made from [`slice_table`]: per case the number of
/// edges in bits 16 to 18 and edge `j` (below `k`, above `m`) as `k | m << 2` in bits `4 j`.
pub(crate) fn source() -> String {
    let cases: Vec<String> = slice_table()
        .iter()
        .map(|ring| {
            let bits = ring
                .iter()
                .enumerate()
                .fold((ring.len() as u32) << 16, |b, (j, &[k, m])| {
                    b | ((k | m << 2) as u32) << (4 * j)
                });
            format!("{bits}u")
        })
        .collect();
    format!(
        "const SLICES = array<u32, 16>({});\n{}",
        cases.join(", "),
        include_str!("cut.wgsl")
    )
}

impl Kernels {
    /// The cut of `mesh` by the plane where the coordinate along `axis` is `at`, as [`cut`]
    /// gives it, of at most `limit` triangles: beyond them it holds the cut of the cells up to
    /// where they fit and says it is not complete.
    pub async fn cut(&self, gpu: &Gpu, mesh: &GpuMesh, axis: Axis, at: f64, limit: u32) -> Cut {
        let a = axis.index();
        let values: Vec<f32> = mesh.vertices.iter().map(|v| v[a]).collect();
        self.slice(gpu, mesh, &values, Level::of(at), Some(a), limit)
            .await
    }

    /// The cut of `mesh` at `level` of `values`, as [`slice`] gives it, of at most `limit`
    /// triangles.
    pub(crate) async fn slice(
        &self,
        gpu: &Gpu,
        mesh: &GpuMesh,
        values: &[f32],
        level: Option<Level>,
        axis: Option<usize>,
        limit: u32,
    ) -> Cut {
        let mut out = Cut {
            complete: true,
            ..Cut::default()
        };
        let Some(level) = level else {
            return out;
        };
        if mesh.triangles() || mesh.cells.is_empty() {
            return out;
        }
        assert_eq!(values.len(), mesh.vertices.len(), "a value per vertex");
        let programs = self.mesh_programs(gpu);
        let (plumbing, program) = (&programs.plumbing, &programs.cut);
        // the most triangles the device holds in one binding
        let fits = gpu.device.limits().max_storage_buffer_binding_size / 48;
        let limit = u64::from(limit).min(fits) as u32;
        let mut work = Work::new(gpu);
        let cells = mesh.cells.len() as u32;
        let mut params = Params {
            cells,
            threshold: level.threshold,
            exact: u32::from(level.exact),
            near: level.near,
            axis: axis.map_or(3, |a| a as u32),
            limit,
            slots: 0,
            sides: 0,
        };
        let uniform = work.uniform(&params);
        let value_buffer = work.upload("cut values", values);
        let code = work.zeros("cut codes", u64::from(cells), 4);
        let ntri = work.zeros("cut triangles per cell", u64::from(cells), 4);
        let (cell, vertex) = (&mesh.cell_buffer, &mesh.vertex_buffer);
        let bindings = [
            (0, &uniform),
            (2, cell),
            (3, &mesh.orientation_buffer),
            (4, &value_buffer),
            (5, &code),
            (6, &ntri),
        ];
        work.run(program, "classify", &bindings, cells);
        let (t, ti) = work.scan(plumbing, &ntri, cells);
        let mut triangles: u32 = work.read(&t, ti, 1).await[0];
        let mut done = cells;
        if triangles > limit {
            // the cells whose triangles fit, and their triangles
            let stop = work.zeros("cut stop", 2, 4);
            let bindings = [(0, &uniform), (5, &code), (6, &ntri), (7, &stop)];
            work.run(program, "stop", &bindings, cells);
            let read: Vec<u32> = work.read(&stop, 0, 2).await;
            (done, triangles) = (read[0], read[1]);
            out.complete = false;
        }
        if triangles == 0 {
            return out;
        }
        // the points: keyed by their edge, numbered where first met
        let slots = 4 * done;
        params.cells = done;
        params.slots = slots;
        params.sides = 3 * triangles;
        let uniform = work.uniform(&params);
        let keys = work.zeros("cut point keys", u64::from(slots), 16);
        work.run(
            program,
            "point_keys",
            &[(0, &uniform), (2, cell), (5, &code), (8, &keys)],
            slots,
        );
        let vertices = mesh.vertices.len() as u32;
        let points = work.group(plumbing, &keys, slots, vertices);
        let pflag = work.zeros("cut point flags", u64::from(slots), 4);
        let bindings = [(0, &uniform), (9, &points.found), (10, &pflag)];
        work.run(program, "point_flags", &bindings, slots);
        let (p, pi) = work.scan(plumbing, &pflag, slots);
        let point_count: u32 = work.read(&p, pi, 1).await[0];
        let point_out = work.zeros("cut points", u64::from(point_count), 24);
        let bindings = [
            (0, &uniform),
            (1, vertex),
            (2, cell),
            (4, &value_buffer),
            (5, &code),
            (9, &points.found),
            (10, &pflag),
            (11, &point_out),
        ];
        work.run(program, "point_emit", &bindings, slots);
        // the triangles, and their sides along the cut's edges
        let triangle_out = work.zeros("cut triangles", u64::from(triangles), 16);
        let sides = work.zeros("cut sides", u64::from(params.sides), 16);
        let bindings = [
            (0, &uniform),
            (5, &code),
            (6, &ntri),
            (9, &points.found),
            (10, &pflag),
            (12, &triangle_out),
            (13, &sides),
        ];
        work.run(program, "triangle_emit", &bindings, done);
        let grouped = work.group(plumbing, &sides, params.sides, point_count);
        let oflag = work.zeros("cut outline flags", u64::from(params.sides), 4);
        let bindings = [
            (0, &uniform),
            (13, &sides),
            (14, &grouped.found),
            (15, &oflag),
        ];
        work.run(program, "outline_flags", &bindings, params.sides);
        let (o, oi) = work.scan(plumbing, &oflag, params.sides);
        let outline_count: u32 = work.read(&o, oi, 1).await[0];
        let outline = work.zeros("cut outline", u64::from(outline_count), 8);
        let bindings = [
            (0, &uniform),
            (13, &sides),
            (14, &grouped.found),
            (15, &oflag),
            (16, &outline),
        ];
        work.run(program, "outline_emit", &bindings, params.sides);
        let read = work
            .read_all(&[
                (&point_out, 0, point_count as usize * 24),
                (&triangle_out, 0, triangles as usize * 16),
                (&outline, 0, outline_count as usize * 8),
            ])
            .await;
        let points: Vec<GpuPoint> = crate::readback::values(&read[0]);
        let triangles: Vec<[u32; 4]> = crate::readback::values(&read[1]);
        out.points = points.iter().map(|p| p.at).collect();
        out.edge = points.iter().map(|p| p.edge).collect();
        out.weight = points.iter().map(|p| p.weight).collect();
        out.triangles = triangles.iter().map(|t| [t[0], t[1], t[2]]).collect();
        out.cell_of = triangles.iter().map(|t| t[3]).collect();
        out.outline = crate::readback::values(&read[2]);
        out
    }
}

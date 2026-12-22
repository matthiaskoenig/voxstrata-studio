//! Flow arrows on a slice and flow lines through the bricks.
//!
//! An arrow stands at each point of a square grid in um, [`ARROW_SPACING_UM`] apart and anchored
//! at the origin (the arrows stay where they are as the view moves), thinned by powers of two
//! where the view is zoomed out to keep them [`ARROW_MIN_PX`] apart on the screen. On a slice an
//! arrow is the velocity's projection on its plane: its direction and its length those of the
//! components in the plane, its colour that of the whole speed. Its length is
//! `a ln(1 + |v| / v0)`: `v0` a hundredth of the reference speed `vmax`, `a` such that an arrow of
//! `vmax` is 0.8 of the spacing (a faster one as long as `vmax`'s). The reference is the speed
//! in the plane as fast as [`FULL_PERCENTILE`] of the arrows of the slice (the nearest rank): a
//! few fast ones (at a vessel's mouth) do not shrink the others to dots. An arrow stays inside the
//! tissue: at most twice as long as the distance from its point to the border (the grid's, or a
//! voxel without a value) along it, forwards or backwards; a point on the grid's border has none,
//! nor has one of speed 0 or without a value. A point on a voxel's face takes the voxel above it,
//! as the slice does. On the faces of a 3D view ([`grid_on_faces`], [`grid_on_surface`]) the arrows
//! are those of a slice on each face, all of them of one reference.

use std::collections::HashMap;

use glam::Vec3;
use voxstrata_data::DataError;
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};
use voxstrata_render::{Axis, Clip, Segment};

use crate::slice::SliceValues3;
pub use crate::slice::VectorSource;
pub use voxstrata_render::Arrow;

/// The share of the arrows of a slice at most as fast as the speed of a full length arrow.
pub const FULL_PERCENTILE: f32 = 0.95;

/// The arrows of a slice, and the speed in its plane from which an arrow is full length (0:
/// no arrow).
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Arrows {
    /// The arrows.
    pub arrows: std::sync::Arc<[Arrow]>,
    /// The speed of a full length arrow, in the units of the field.
    pub full: f32,
}

/// The spacing of the arrows' grid at its finest (um).
pub const ARROW_SPACING_UM: f64 = 10.0;

/// The least distance of the arrows on the screen (CSS px).
pub const ARROW_MIN_PX: f32 = 24.0;

/// The seeds of the flow lines per axis of a slice.
pub const FLOW_SEEDS: u32 = 16;

/// The steps of a flow line, half of them each way from its seed.
pub const FLOW_STEPS: u32 = 256;

/// The most bricks of a component a flow line's tracing reads.
pub const FLOW_BRICKS: usize = 64;

/// The spacing of the arrows shown at `px_per_um`: `base` doubled until they are `min_px` apart.
pub fn spacing(px_per_um: f32, base: f64, min_px: f32) -> f64 {
    let mut s = base;
    let px = f64::from(px_per_um.max(1e-9));
    while s * px < f64::from(min_px) * (1.0 - 1e-9) {
        s *= 2.0;
    }
    s
}

/// What a vector field holds at a point: nothing (off the field), no value, or its vector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sample {
    /// Off the field: past its grid, off its mesh.
    Off,
    /// On the field, without a value there.
    Missing,
    /// Its vector there.
    At(Vec3),
}

/// The plane an arrows' grid lies on: its axes (unit vectors in the plane), the extent of the
/// field along each, and its point at 0 along both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArrowPlane {
    /// The axes in the plane.
    pub axes: [Vec3; 2],
    /// The extent of the field along the first axis (um).
    pub u: [f32; 2],
    /// The extent of the field along the second axis (um).
    pub v: [f32; 2],
    /// The point of the plane at 0 along both axes.
    pub origin: Vec3,
}

/// What reads a field at a point.
pub type Sampler<'a> = Box<dyn FnMut(Vec3) -> Sample + 'a>;

/// The triangles of a surface arrows stand on, with the field there.
pub struct ArrowSurface<'a> {
    /// The corners' places.
    pub positions: &'a [[f32; 3]],
    /// The triangles, by their corners, each wound counterclockwise seen from outside.
    pub triangles: &'a [[u32; 3]],
    /// The vector of each triangle (none: no value).
    pub vectors: &'a dyn Fn(usize) -> Option<Vec3>,
    /// How far below the surface the field is read for an arrow's reach (um).
    pub depth: f32,
}

/// A part of a plane or a surface arrows stand on: its points with an arrow, and what the field
/// holds around it, which their reach is sought in by steps of `step` um.
struct Stand<'a> {
    sample: Sampler<'a>,
    points: Vec<Point>,
    step: f32,
}

/// The arrows of `field` on its slice at the spacing [`spacing`] gives (`spacing_um` the finest).
pub fn grid(field: &SliceValues3, spacing_um: f64, px_per_um: f32, min_px: f32) -> Arrows {
    grid_on_faces(&[field], None, spacing(px_per_um, spacing_um, min_px))
}

/// The arrows of a field on each of `faces` (its slices), `s` um apart, those of all of one
/// scale; of the part `clip` keeps.
pub fn grid_on_faces(faces: &[&SliceValues3], clip: Option<Clip>, s: f64) -> Arrows {
    if s.is_nan() || s <= 0.0 {
        return Arrows::default();
    }
    let stands = faces
        .iter()
        .map(|field| {
            let plane = &field.x;
            let [eu, ev] = plane.axes();
            let [su, sv] = plane.steps();
            // the plane's extent along its axes: from the first voxel's faces to the last's
            let first = plane.point(-0.5, -0.5);
            let last = plane.point(f64::from(plane.width) - 0.5, f64::from(plane.height) - 0.5);
            let (u0, u1) = (eu.dot(first), eu.dot(last));
            let (v0, v1) = (ev.dot(first), ev.dot(last));
            let on = ArrowPlane {
                axes: [eu, ev],
                u: [u0, u1],
                v: [v0, v1],
                origin: first - eu * u0 - ev * v0,
            };
            // the face the clip cuts lies on the clip's own plane: all of it is there
            let across = clip.is_some_and(|c| c.plane.normal.dot(eu.cross(ev)).abs() < 0.5);
            let sample = move |p: Vec3| {
                if across && clip.is_some_and(|c| !c.keeps(p)) {
                    return Sample::Off;
                }
                match field.x.voxel_at(p) {
                    None => Sample::Off,
                    Some((i, j)) => {
                        let v = field.vector(i, j);
                        if v.is_finite() {
                            Sample::At(v)
                        } else {
                            Sample::Missing
                        }
                    }
                }
            };
            stand_on(Box::new(sample), &on, s, 0.25 * su.min(sv) as f32)
        })
        .collect();
    sized(stands, s)
}

/// The arrows of the field `sample` reads on `plane`, `s` um apart from its point at 0 (see the
/// module); an arrow's reach towards the border of the field is sought in steps of `step` um.
pub fn grid_on(
    sample: impl FnMut(Vec3) -> Sample,
    plane: &ArrowPlane,
    s: f64,
    step: f32,
) -> Arrows {
    if s.is_nan() || s <= 0.0 {
        return Arrows::default();
    }
    sized(vec![stand_on(Box::new(sample), plane, s, step)], s)
}

/// The points of `plane` with an arrow, `s` um apart.
fn stand_on<'a>(mut sample: Sampler<'a>, plane: &ArrowPlane, s: f64, step: f32) -> Stand<'a> {
    let [eu, ev] = plane.axes;
    let [u0, u1] = plane.u.map(f64::from);
    let [v0, v1] = plane.v.map(f64::from);
    let mut points = Vec::new();
    let mut j = (v0 / s).ceil() as i64;
    while (j as f64) * s <= v1 {
        let mut i = (u0 / s).ceil() as i64;
        while (i as f64) * s <= u1 {
            let at = plane.origin + eu * (i as f64 * s) as f32 + ev * (j as f64 * s) as f32;
            if let Some(point) = point_at(&mut sample, at, [eu, ev], step) {
                points.push(point);
            }
            i += 1;
        }
        j += 1;
    }
    Stand {
        sample,
        points,
        step,
    }
}

/// The arrows of a field on the plane `plane` (if any) and on the triangles of a surface, all of
/// one scale, `s` um apart: on a triangle at the points of the grid of the plane across the axis
/// its normal is nearest to, so that a flat face has those of a slice there. `inside` samples
/// the field below the surface, where an arrow's reach is sought in steps of `step` um.
pub fn grid_on_surface<'a>(
    plane: Option<(Sampler<'a>, ArrowPlane)>,
    surface: &ArrowSurface<'_>,
    mut inside: Sampler<'a>,
    s: f64,
    step: f32,
) -> Arrows {
    let ArrowSurface {
        positions,
        triangles,
        vectors,
        depth,
    } = *surface;
    if s.is_nan() || s <= 0.0 {
        return Arrows::default();
    }
    let mut points = Vec::new();
    // (a point on the side two triangles share is one)
    let mut taken = std::collections::HashSet::new();
    for (t, corners) in triangles.iter().enumerate() {
        let [a, b, c] = corners.map(|i| Vec3::from(positions[i as usize]));
        let normal = (b - a).cross(c - a).normalize_or_zero();
        if normal == Vec3::ZERO {
            continue;
        }
        let along = normal.abs();
        let k = if along.x >= along.y && along.x >= along.z {
            0
        } else if along.y >= along.z {
            1
        } else {
            2
        };
        let (u, v) = ((k + 1) % 3, (k + 2) % 3);
        let range = |axis: usize| {
            let (lo, hi) = (
                a[axis].min(b[axis]).min(c[axis]),
                a[axis].max(b[axis]).max(c[axis]),
            );
            (
                (f64::from(lo) / s - 1e-6).ceil() as i64,
                (f64::from(hi) / s + 1e-6).floor() as i64,
            )
        };
        let (iu, iv) = (range(u), range(v));
        for j in iv.0..=iv.1 {
            for i in iu.0..=iu.1 {
                let (pu, pv) = ((i as f64 * s) as f32, (j as f64 * s) as f32);
                // the point's weights on the triangle seen along the axis
                let area = (b[u] - a[u]) * (c[v] - a[v]) - (b[v] - a[v]) * (c[u] - a[u]);
                let wb = ((pu - a[u]) * (c[v] - a[v]) - (pv - a[v]) * (c[u] - a[u])) / area;
                let wc = ((b[u] - a[u]) * (pv - a[v]) - (b[v] - a[v]) * (pu - a[u])) / area;
                let e = -1e-5;
                if !(wb >= e && wc >= e && 1.0 - wb - wc >= e) {
                    continue;
                }
                let at = a + (b - a) * wb + (c - a) * wc;
                let Some(value) = vectors(t) else {
                    continue;
                };
                let speed = value.length();
                let tangent = value - normal * value.dot(normal);
                let length = tangent.length();
                if !(length > 1e-6 * speed && length > 0.0) {
                    continue;
                }
                let place = (f64::from(at[k]) / (1e-3 * s)).round() as i64;
                if !matches!(inside(at - normal * depth), Sample::At(_))
                    || !taken.insert((k, i, j, place))
                {
                    continue;
                }
                points.push(Point {
                    at,
                    dir: tangent / length,
                    along: length,
                    speed,
                    normal,
                    below: depth,
                });
            }
        }
    }
    let mut stands = vec![Stand {
        sample: inside,
        points,
        step,
    }];
    if let Some((sample, plane)) = plane {
        stands.push(stand_on(sample, &plane, s, step));
    }
    sized(stands, s)
}

/// The arrows at the points of `stands`, `s` um apart, full length from the speed in their planes
/// as fast as most of them.
fn sized(stands: Vec<Stand<'_>>, s: f64) -> Arrows {
    let mut along: Vec<f32> = stands
        .iter()
        .flat_map(|t| t.points.iter().map(|p| p.along))
        .collect();
    along.sort_by(f32::total_cmp);
    let n = along.len();
    if n == 0 {
        return Arrows::default();
    }
    let full = along[((FULL_PERCENTILE * n as f32).ceil() as usize).clamp(1, n) - 1];
    let speed0 = full / 100.0;
    let a = 0.8 * s as f32 / (1.0 + full / speed0).ln();
    let mut arrows = Vec::with_capacity(n);
    for Stand {
        mut sample,
        points,
        step,
    } in stands
    {
        arrows.extend(points.into_iter().filter_map(|p| {
            let length = a * (1.0 + p.along.min(full) / speed0).ln();
            arrow_of(&mut sample, p, length, step)
        }));
    }
    Arrows {
        arrows: arrows.into(),
        full,
    }
}

/// A point with an arrow: where, its direction, its speed in the plane and its whole speed, the
/// plane's normal, and how far below it the field is read (0: there).
struct Point {
    at: Vec3,
    dir: Vec3,
    along: f32,
    speed: f32,
    normal: Vec3,
    below: f32,
}

/// The point at `at` if it has an arrow (see [`grid`]).
fn point_at(
    sample: &mut impl FnMut(Vec3) -> Sample,
    at: Vec3,
    [eu, ev]: [Vec3; 2],
    step: f32,
) -> Option<Point> {
    let Sample::At(v) = sample(at) else {
        return None;
    };
    let speed = v.length();
    let in_plane = eu * v.dot(eu) + ev * v.dot(ev);
    let along = in_plane.length();
    if (speed.is_nan() || speed <= 0.0) || (along.is_nan() || along <= 0.0) {
        return None;
    }
    // a point on the field's border (an arrow from it would leave the field, or run along it)
    let e = 1e-3 * step;
    if [eu * e, -eu * e, ev * e, -ev * e]
        .iter()
        .any(|&d| sample(at + d) == Sample::Off)
    {
        return None;
    }
    Some(Point {
        at,
        dir: in_plane / along,
        along,
        speed,
        normal: eu.cross(ev),
        below: 0.0,
    })
}

/// The arrow of `point`, `length` long where it stays inside the field: at most twice the
/// distance to the border, either way.
fn arrow_of(
    sample: &mut impl FnMut(Vec3) -> Sample,
    point: Point,
    length: f32,
    step: f32,
) -> Option<Arrow> {
    let Point {
        at,
        dir,
        speed,
        normal,
        below,
        ..
    } = point;
    let read = at - normal * below;
    let mut reach = |sign: f32| {
        let mut d = 0.0;
        while d < 0.5 * length {
            let next = d + step;
            let p = read + dir * (sign * next.min(0.5 * length));
            if !matches!(sample(p), Sample::At(_)) {
                return d;
            }
            d = next;
        }
        0.5 * length
    };
    let length = length.min(2.0 * reach(1.0).min(reach(-1.0)));
    (length > 0.0).then_some(Arrow {
        at,
        dir,
        length,
        speed,
        normal,
    })
}

/// The seeds of the flow lines of a slice across `axis` at `position` of `grid`: `n` x `n` in the
/// middles of the cells of its box's face.
pub fn seeds(grid: &VolumeGrid, axis: Axis, position: f32, n: u32) -> Vec<Vec3> {
    let (lo, hi) = grid.bounds();
    let [u, v] = axis.in_plane();
    let mut out = Vec::with_capacity((n * n) as usize);
    for j in 0..n {
        for i in 0..n {
            let mut p = Vec3::ZERO;
            p[axis.index()] = position;
            p[u] = lo[u] + (hi[u] - lo[u]) * (i as f32 + 0.5) / n as f32;
            p[v] = lo[v] + (hi[v] - lo[v]) * (j as f32 + 0.5) / n as f32;
            out.push(p);
        }
    }
    out
}

/// The bricks of a vector field read so far, by component.
struct Bricks<'a> {
    field: &'a VectorSource,
    grid: VolumeGrid,
    time: u32,
    level: u8,
    read: [HashMap<[u32; 3], Vec<f32>>; 3],
}

impl Bricks<'_> {
    /// The vector at `p` (um), trilinear between the voxels' centres of the level; none off the
    /// grid, beside a voxel without a value, or past the bricks a line may read.
    async fn at(&mut self, p: Vec3) -> Result<Option<Vec3>, DataError> {
        let dims = self.grid.level_dims(self.level.into());
        let size = self.grid.voxel_size_at(self.level.into());
        let c = (p - self.grid.origin) / size - 0.5;
        let (lo, hi) = self.grid.bounds();
        if p.cmplt(lo).any() || p.cmpgt(hi).any() {
            return Ok(None);
        }
        let max = Vec3::from(dims.map(|d| (d - 1) as f32));
        let c = c.clamp(Vec3::ZERO, max);
        let base = c.floor().min((max - 1.0).max(Vec3::ZERO));
        let f = c - base;
        let base = [base.x as u32, base.y as u32, base.z as u32];
        let mut out = [0.0f32; 3];
        for (k, out) in out.iter_mut().enumerate() {
            let mut sum = 0.0;
            for corner in 0..8u32 {
                let o = [corner & 1, (corner >> 1) & 1, (corner >> 2) & 1];
                let voxel = [0, 1, 2].map(|a| (base[a] + o[a]).min(dims[a] - 1));
                let Some(v) = self.voxel(k, voxel).await? else {
                    return Ok(None);
                };
                let w = [0, 1, 2]
                    .map(|a| if o[a] == 1 { f[a] } else { 1.0 - f[a] })
                    .iter()
                    .product::<f32>();
                sum += w * v;
            }
            *out = sum;
        }
        let v = Vec3::from(out);
        Ok(v.is_finite().then_some(v))
    }

    /// The value of `voxel` of component `k`; none past the bricks a line may read.
    async fn voxel(&mut self, k: usize, voxel: [u32; 3]) -> Result<Option<f32>, DataError> {
        let brick = voxel.map(|v| v / CORE);
        if !self.read[k].contains_key(&brick) {
            if self.read[k].len() >= FLOW_BRICKS {
                return Ok(None);
            }
            let source = self.field.components()[k];
            let texels = source
                .brick_async(BrickKey {
                    time: self.time,
                    level: self.level,
                    brick,
                })
                .await?;
            self.read[k].insert(brick, texels);
        }
        let texels = &self.read[k][&brick];
        let t = [0, 1, 2].map(|a| voxel[a] - brick[a] * CORE + 1);
        Ok(Some(
            texels[(t[0] + BRICK * (t[1] + BRICK * t[2])) as usize],
        ))
    }
}

/// The flow lines of `field` at time index `time` from `seeds`, traced through the voxels of
/// `level` along its direction both ways, `steps` steps of half a voxel in all (second-order
/// Runge-Kutta), each step a segment valued by the speed at its start; a line stops off the grid,
/// beside a voxel without a value or where the speed is 0. `in_plane`: on the slice across that
/// axis, the vectors' components in its plane (a line in the 2D view stays on the slice).
pub async fn lines_from_slice(
    field: &VectorSource,
    time: u32,
    level: u8,
    seeds: &[Vec3],
    steps: u32,
    in_plane: Option<Axis>,
) -> Result<Vec<Segment>, DataError> {
    let grid = field.x.grid();
    let h = 0.5 * grid.voxel_size_at(level.into());
    let mut bricks = Bricks {
        field,
        grid,
        time,
        level,
        read: Default::default(),
    };
    let flat = |v: Vec3| match in_plane {
        Some(axis) => {
            let mut v = v;
            v[axis.index()] = 0.0;
            v
        }
        None => v,
    };
    let mut out = Vec::new();
    for &seed in seeds {
        for sign in [1.0f32, -1.0] {
            let mut p = seed;
            for _ in 0..steps / 2 {
                let Some(v1) = bricks.at(p).await?.map(flat) else {
                    break;
                };
                let speed = v1.length();
                if speed.is_nan() || speed <= 0.0 {
                    break;
                }
                let mid = p + v1 / speed * (0.5 * h * sign);
                let Some(v2) = bricks.at(mid).await?.map(flat) else {
                    break;
                };
                let s2 = v2.length();
                if s2.is_nan() || s2 <= 0.0 {
                    break;
                }
                let next = p + v2 / s2 * (h * sign);
                if bricks.at(next).await?.is_none() {
                    break;
                }
                out.push(Segment {
                    a: p,
                    b: next,
                    value: speed,
                    normal: Vec3::ZERO,
                });
                p = next;
            }
        }
    }
    Ok(out)
}

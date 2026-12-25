//! The flow of a mesh: the arrows of the steady velocity of its cells on a plane, and its flow
//! lines through the cells. The velocity is the mean over each cell (result/4 `flow/velocity`),
//! flat over it: a point takes the velocity of the cell [`Locator`] finds it in.
//!
//! The arrows stand on the grid of [`crate::arrows`], over the box of the mesh on the plane; an
//! arrow stays inside the mesh as one on a slice stays inside the voxels with a value. The flow
//! lines start from the seeds of [`crate::arrows::seeds`] over the box's face at the plane, as a
//! voxel store's do, and are traced by the classical Runge-Kutta method (fourth order) in steps
//! of half the median edge of the cells, `FLOW_STEPS` steps in all, half of them each way: a
//! line stops off the mesh, where the speed is 0, or where a step would leave the mesh.

use std::cell::Cell;

use glam::Vec3;
use voxstrata_data::mesh::Locator;
use voxstrata_render::{Axis, Clip, FemGeometry, Segment};

use crate::arrows::{
    ArrowPlane, ArrowSurface, Arrows, FLOW_SEEDS, FLOW_STEPS, Sample, Sampler, grid_on,
    grid_on_surface,
};

/// The velocity of the cells of a mesh at points: the velocity of the cell each lies in,
/// looked for first in the cell of the last point (a line or an arrow's reach moves within a
/// cell for several samples).
pub struct CellVelocity<'a> {
    locator: &'a Locator,
    velocity: &'a [[f64; 3]],
    last: Cell<Option<u32>>,
}

impl<'a> CellVelocity<'a> {
    /// The velocity `velocity` (one per cell, um/s) of the mesh `locator` finds cells in.
    pub fn new(locator: &'a Locator, velocity: &'a [[f64; 3]]) -> CellVelocity<'a> {
        CellVelocity {
            locator,
            velocity,
            last: Cell::new(None),
        }
    }

    /// The cell `p` lies in; none off the mesh.
    fn cell(&self, p: Vec3) -> Option<u32> {
        let at = p.to_array().map(f64::from);
        if let Some(c) = self.last.get()
            && self.locator.owns(c, at)
        {
            return Some(c);
        }
        let (c, _) = self.locator.locate(at)?;
        self.last.set(Some(c));
        Some(c)
    }

    /// What the field holds at `p`: off the mesh, no value (a velocity not finite), or the
    /// velocity of its cell.
    pub fn sample(&self, p: Vec3) -> Sample {
        let Some(cell) = self.cell(p) else {
            return Sample::Off;
        };
        match self.velocity.get(cell as usize) {
            Some(v) => {
                let v = Vec3::from(v.map(|x| x as f32));
                if v.is_finite() {
                    Sample::At(v)
                } else {
                    Sample::Missing
                }
            }
            None => Sample::Missing,
        }
    }

    /// The velocity at `p`; none off the mesh or without a value.
    pub fn at(&self, p: Vec3) -> Option<Vec3> {
        match self.sample(p) {
            Sample::At(v) => Some(v),
            _ => None,
        }
    }
}

/// The plane across `axis` at `at` (um) over the box `bounds` of a mesh.
fn plane_of(bounds: [[f64; 3]; 2], axis: Axis, at: f32) -> ArrowPlane {
    let [u, v] = axis.in_plane();
    let unit = |k: usize| {
        let mut e = Vec3::ZERO;
        e[k] = 1.0;
        e
    };
    let mut origin = Vec3::ZERO;
    origin[axis.index()] = at;
    ArrowPlane {
        axes: [unit(u), unit(v)],
        u: [bounds[0][u] as f32, bounds[1][u] as f32],
        v: [bounds[0][v] as f32, bounds[1][v] as f32],
        origin,
    }
}

/// The step an arrow's reach is sought in: a quarter of `edge` (the median edge of the cells,
/// um), at most 64 across the arrows' spacing `s`.
fn reach_step(s: f64, edge: f64) -> f32 {
    (0.25 * edge).max(s / 64.0) as f32
}

/// The arrows of `field` on the plane across `axis` at `at` (um) over the box `bounds` of its
/// mesh, `s` um apart.
pub fn mesh_arrows(
    field: &CellVelocity<'_>,
    bounds: [[f64; 3]; 2],
    axis: Axis,
    at: f32,
    s: f64,
    edge: f64,
) -> Arrows {
    crate::mesh::worked();
    let plane = plane_of(bounds, axis, at);
    grid_on(|p| field.sample(p), &plane, s, reach_step(s, edge))
}

/// The arrows of `field` on the faces a 3D view draws of its mesh: on the boundary `surface` of
/// what `cut` keeps, and on the face it cuts (its axis, its place in um and the clip); all of
/// one scale, `s` um apart.
pub fn mesh_face_arrows(
    field: &CellVelocity<'_>,
    surface: &FemGeometry,
    bounds: [[f64; 3]; 2],
    cut: Option<(Axis, f32, Clip)>,
    s: f64,
    edge: f64,
) -> Arrows {
    crate::mesh::worked();
    let plane = cut.map(|(axis, at, _)| {
        let sample: Sampler<'_> = Box::new(|p| field.sample(p));
        (sample, plane_of(bounds, axis, at))
    });
    let clip = cut.map(|(_, _, clip)| clip);
    let boundary = &surface.triangles[..surface.boundary as usize];
    let vectors = |t: usize| {
        let v = field.velocity.get(*surface.cell_of.get(t)? as usize)?;
        let v = Vec3::from(v.map(|x| x as f32));
        v.is_finite().then_some(v)
    };
    let on = ArrowSurface {
        positions: &surface.positions,
        triangles: boundary,
        vectors: &vectors,
        depth: (0.1 * s).min(0.25 * edge) as f32,
    };
    let inside = move |p| {
        if clip.is_some_and(|c| !c.keeps(p)) {
            return Sample::Off;
        }
        field.sample(p)
    };
    grid_on_surface(plane, &on, Box::new(inside), s, reach_step(s, edge))
}

/// The seeds of the flow lines of the plane across `axis` at `at` of the box `bounds`: `n` x `n`
/// in the middles of the cells of its face (as [`crate::arrows::seeds`] places them).
pub fn mesh_seeds(bounds: [[f64; 3]; 2], axis: Axis, at: f32, n: u32) -> Vec<Vec3> {
    let lo = Vec3::from(bounds[0].map(|x| x as f32));
    let hi = Vec3::from(bounds[1].map(|x| x as f32));
    let [u, v] = axis.in_plane();
    let mut out = Vec::with_capacity((n * n) as usize);
    for j in 0..n {
        for i in 0..n {
            let mut p = Vec3::ZERO;
            p[axis.index()] = at;
            p[u] = lo[u] + (hi[u] - lo[u]) * (i as f32 + 0.5) / n as f32;
            p[v] = lo[v] + (hi[v] - lo[v]) * (j as f32 + 0.5) / n as f32;
            out.push(p);
        }
    }
    out
}

/// The flow lines of `field` from `seeds`, both ways, `steps` steps of `h` um in all (half each
/// way, the classical Runge-Kutta method on the direction of the velocity), each step a segment
/// valued by the speed at its start. `in_plane`: on the plane across that axis, the velocity's
/// components in it (a line in the 2D view stays on the slice).
pub fn rk4_lines(
    field: &CellVelocity<'_>,
    seeds: &[Vec3],
    steps: u32,
    h: f32,
    in_plane: Option<Axis>,
) -> Vec<Segment> {
    let flat = |v: Vec3| match in_plane {
        Some(axis) => {
            let mut v = v;
            v[axis.index()] = 0.0;
            v
        }
        None => v,
    };
    // the direction of the flow at `p` and the speed there; none off the mesh or where still
    let direction = |p: Vec3| {
        let v = flat(field.at(p)?);
        let speed = v.length();
        (speed.is_finite() && speed > 0.0).then(|| (v / speed, speed))
    };
    let mut out = Vec::new();
    if !(h.is_finite() && h > 0.0) {
        return out;
    }
    for &seed in seeds {
        for sign in [1.0f32, -1.0] {
            let step = sign * h;
            let mut p = seed;
            for _ in 0..steps / 2 {
                let Some((k1, speed)) = direction(p) else {
                    break;
                };
                let Some((k2, _)) = direction(p + k1 * (0.5 * step)) else {
                    break;
                };
                let Some((k3, _)) = direction(p + k2 * (0.5 * step)) else {
                    break;
                };
                let Some((k4, _)) = direction(p + k3 * step) else {
                    break;
                };
                let next = p + (k1 + 2.0 * k2 + 2.0 * k3 + k4) * (step / 6.0);
                if field.at(next).is_none() || next == p {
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
    out
}

/// The flow lines of `field` from the seeds of the plane across `axis` at `at` over the box
/// `bounds` (as a voxel store's: [`FLOW_SEEDS`] x [`FLOW_SEEDS`], [`FLOW_STEPS`] steps), in
/// steps of half `edge` (the median edge of the cells, um); `in_plane`: on the plane.
pub fn mesh_lines(
    field: &CellVelocity<'_>,
    bounds: [[f64; 3]; 2],
    axis: Axis,
    at: f32,
    edge: f64,
    in_plane: bool,
) -> Vec<Segment> {
    crate::mesh::worked();
    let seeds = mesh_seeds(bounds, axis, at, FLOW_SEEDS);
    rk4_lines(
        field,
        &seeds,
        FLOW_STEPS,
        (0.5 * edge) as f32,
        in_plane.then_some(axis),
    )
}

#[cfg(test)]
mod tests {
    use voxstrata_data::mesh::FemMesh;

    use super::*;

    /// Two triangles over the unit square of 10 um: the lower right along x, the upper left
    /// along y.
    fn square() -> (Locator, Vec<[f64; 3]>) {
        let mesh = FemMesh {
            dim: 2,
            vertices: vec![
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, 0.0],
            ],
            cells: vec![[0, 1, 2, u32::MAX], [0, 2, 3, u32::MAX]],
            element: vec![0, 0],
            ..FemMesh::default()
        };
        (Locator::new(&mesh), vec![[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]])
    }

    #[test]
    fn a_point_takes_the_velocity_of_its_cell_and_none_off_the_mesh() {
        let (locator, velocity) = square();
        let field = CellVelocity::new(&locator, &velocity);
        assert_eq!(
            field.at(Vec3::new(8.0, 2.0, 0.0)),
            Some(Vec3::new(2.0, 0.0, 0.0))
        );
        assert_eq!(
            field.at(Vec3::new(2.0, 8.0, 0.0)),
            Some(Vec3::new(0.0, 2.0, 0.0))
        );
        assert_eq!(field.sample(Vec3::new(12.0, 2.0, 0.0)), Sample::Off);
        assert_eq!(voxstrata_data::mesh::peak_speed(&velocity), 2.0);
    }

    #[test]
    fn a_flow_line_follows_its_cells_and_stops_at_the_border() {
        let (locator, velocity) = square();
        let field = CellVelocity::new(&locator, &velocity);
        let seeds = [Vec3::new(8.0, 1.0, 0.0), Vec3::new(1.0, 8.0, 0.0)];
        let lines = rk4_lines(&field, &seeds, 64, 0.5, None);
        assert!(!lines.is_empty());
        for s in &lines {
            assert!(s.value == 2.0, "valued by the speed");
            for p in [s.a, s.b] {
                assert!(
                    p.min_element() >= 0.0 && p.max_element() <= 10.0,
                    "in the square"
                );
            }
        }
        // along x in the lower cell, along y in the upper one
        assert!(
            lines
                .iter()
                .any(|s| (s.b - s.a).normalize().dot(Vec3::Y) > 0.99)
        );
        assert!(
            lines
                .iter()
                .any(|s| (s.b - s.a).normalize().dot(Vec3::X) > 0.99)
        );
    }

    #[test]
    fn arrows_point_along_their_cells_and_stay_inside() {
        let (locator, velocity) = square();
        let field = CellVelocity::new(&locator, &velocity);
        let bounds = [[0.0; 3], [10.0, 10.0, 0.0]];
        let arrows = mesh_arrows(&field, bounds, Axis::Z, 0.0, 2.5, 10.0).arrows;
        // the inner points of the grid off the diagonal (on it, the cell which owns it)
        assert!(arrows.len() >= 6, "{}", arrows.len());
        for a in arrows.iter() {
            let along = if a.at.x > a.at.y { Vec3::X } else { Vec3::Y };
            if (a.at.x - a.at.y).abs() > 1e-3 {
                assert!(a.dir.dot(along) > 0.999, "{a:?}");
            }
            assert!(a.length > 0.0 && a.length <= 0.8 * 2.5 + 1e-4, "{a:?}");
        }
    }
}

//! The areas of a polygon set as triangles: each area's rings (its outer boundary and its holes)
//! the constraints of a constrained Delaunay triangulation, whose triangles inside the area
//! (an odd number of the rings' sides from outside, the even-odd rule) are kept. On the CPU
//! only: the triangulation runs once, where the polygons are read (O(n log n) in their points).

use spade::handles::{FixedFaceHandle, InnerTag};
use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};
use voxstrata_render::FemGeometry;

/// An area to triangulate: its rings, the first its outer boundary and the others its holes,
/// each its points in order (the last joined to the first).
#[derive(Clone, Copy, Debug)]
pub struct AreaRings<'a> {
    /// The rings.
    pub rings: &'a [Vec<[f64; 2]>],
    /// The tags of its triangles (bit `k` for tag `k`).
    pub tags: u32,
}

/// The areas `areas` triangulated as one surface on the plane `z`: each triangle's `cell_of` the
/// index of its area, its tags those of its area, wound counterclockwise seen from +z; the
/// rings' sides its `edges` (the areas' outlines). A side which crosses another of its area
/// (a ring that crosses itself or another) is left out of the constraints: the fill there is
/// what the sides left in make it. An area of no extent gives no triangles.
pub fn triangulate(areas: &[AreaRings<'_>], z: f32) -> FemGeometry {
    let mut out = FemGeometry::default();
    for (index, area) in areas.iter().enumerate() {
        add_area(&mut out, area, index as u32, z);
    }
    out.boundary = out.triangles.len() as u32;
    out
}

/// Area `area`, the `cell`th, appended to `out`.
fn add_area(out: &mut FemGeometry, area: &AreaRings<'_>, cell: u32, z: f32) {
    let mut cdt = ConstrainedDelaunayTriangulation::<Point2<f64>>::new();
    for ring in area.rings {
        let mut handles = Vec::with_capacity(ring.len());
        for p in ring {
            if !(p[0].is_finite() && p[1].is_finite()) {
                continue;
            }
            match cdt.insert(Point2::new(p[0], p[1])) {
                Ok(h) => handles.push(h),
                Err(_) => continue,
            }
        }
        if handles.len() < 3 {
            continue;
        }
        for k in 0..handles.len() {
            let (a, b) = (handles[k], handles[(k + 1) % handles.len()]);
            if a != b {
                // (a side crossing one added before is left out)
                let _ = cdt.try_add_constraint(a, b);
            }
        }
    }
    if cdt.num_inner_faces() == 0 {
        return;
    }
    let inside = inside_faces(&cdt);
    let first = out.positions.len() as u32;
    out.positions.extend(cdt.vertices().map(|v| {
        let p = v.position();
        [p.x as f32, p.y as f32, z]
    }));
    for face in cdt.inner_faces() {
        if !inside[face.fix().index()] {
            continue;
        }
        let [a, b, c] = face.vertices().map(|v| first + v.fix().index() as u32);
        out.triangles.push([a, b, c]);
        out.cell_of.push(cell);
        out.tags.push(area.tags);
    }
    for edge in cdt.undirected_edges() {
        if cdt.is_constraint_edge(edge.fix()) {
            let [a, b] = edge.vertices().map(|v| first + v.fix().index() as u32);
            out.edges.push([a, b]);
        }
    }
}

/// Per face of `cdt` (by its index), whether it lies inside the rings: reached from outside
/// across an odd number of constraints.
fn inside_faces(cdt: &ConstrainedDelaunayTriangulation<Point2<f64>>) -> Vec<bool> {
    let mut parity: Vec<Option<bool>> = vec![None; cdt.num_all_faces()];
    let mut stack: Vec<FixedFaceHandle<InnerTag>> = Vec::new();
    // the faces on the convex hull, across it from the outside
    for edge in cdt.convex_hull() {
        let across = edge.rev();
        if let Some(face) = across.face().as_inner() {
            let odd = cdt.is_constraint_edge(edge.as_undirected().fix());
            let i = face.fix().index();
            if parity[i].is_none() {
                parity[i] = Some(odd);
                stack.push(face.fix());
            }
        }
    }
    while let Some(face) = stack.pop() {
        let odd = parity[face.index()].unwrap_or(false);
        for edge in cdt.face(face).adjacent_edges() {
            let Some(next) = edge.rev().face().as_inner() else {
                continue;
            };
            let i = next.fix().index();
            if parity[i].is_some() {
                continue;
            }
            let crossed = cdt.is_constraint_edge(edge.as_undirected().fix());
            parity[i] = Some(odd ^ crossed);
            stack.push(next.fix());
        }
    }
    parity.into_iter().map(|p| p.unwrap_or(false)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area_of(g: &FemGeometry) -> f64 {
        g.triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| g.positions[i as usize]);
                0.5 * f64::from((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]))
            })
            .sum()
    }

    #[test]
    fn a_square_with_a_hole_keeps_the_ring_between() {
        let outer = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[3.0, 3.0], [7.0, 3.0], [7.0, 7.0], [3.0, 7.0]];
        let rings = [outer, hole];
        let g = triangulate(
            &[AreaRings {
                rings: &rings,
                tags: 1 << 2,
            }],
            0.0,
        );
        // counterclockwise seen from +z, so the signed area is the ring's: 100 - 16
        assert!((area_of(&g) - 84.0).abs() < 1e-4, "{}", area_of(&g));
        assert_eq!(g.boundary as usize, g.triangles.len());
        assert!(g.cell_of.iter().all(|&c| c == 0) && g.tags.iter().all(|&t| t == 4));
        // the outlines: the eight sides of the two rings
        assert_eq!(g.edges.len(), 8);
    }

    #[test]
    fn a_concave_area_is_filled_inside_only_and_areas_are_numbered() {
        // an L of area 3, and a unit square beside it
        let l = vec![
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 1.0],
            [1.0, 1.0],
            [1.0, 2.0],
            [0.0, 2.0],
        ];
        let square = vec![[5.0, 0.0], [6.0, 0.0], [6.0, 1.0], [5.0, 1.0]];
        let (a, b) = ([l], [square]);
        let g = triangulate(
            &[
                AreaRings { rings: &a, tags: 1 },
                AreaRings { rings: &b, tags: 2 },
            ],
            -1.0,
        );
        assert!((area_of(&g) - 4.0).abs() < 1e-5);
        let of = |cell: u32| g.cell_of.iter().filter(|&&c| c == cell).count();
        assert_eq!((of(0), of(1)), (4, 2));
        assert!(g.positions.iter().all(|p| p[2] == -1.0));
    }

    #[test]
    fn a_ring_that_crosses_itself_still_fills_and_a_flat_one_none() {
        let bow = vec![[0.0, 0.0], [2.0, 2.0], [2.0, 0.0], [0.0, 2.0]];
        let flat = vec![[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]];
        let (a, b) = ([bow], [flat]);
        let g = triangulate(
            &[
                AreaRings { rings: &a, tags: 0 },
                AreaRings { rings: &b, tags: 0 },
            ],
            0.0,
        );
        assert!(g.cell_of.contains(&0));
        assert!(!g.cell_of.contains(&1));
    }
}

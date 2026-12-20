//! Marching cubes over a brick: the cells of its core, the corners of a cell eight texels.
//!
//! The corners and edges are numbered as in the tables of Lorensen and Cline as Bourke lists
//! them (corner 0 at the cell's origin, 1 along x, 3 along y, 4 along z; edge 0 from corner 0 to
//! 1, ...). A corner is inside where its value is below the level. The triangle table is made
//! here rather than copied: each case's crossed edges are linked into loops face by face, and a
//! face with four crossings (ambiguous) cuts off its inside corners, the same on both sides of
//! the face, so neighbouring cells always meet (the classic table leaves holes there). Each loop
//! is a fan of triangles facing the inside (the lower values). The CPU path below and the GPU
//! path (shaders/mc.wgsl) read the same table.

use std::sync::OnceLock;

use voxstrata_render::volume::{BRICK, CORE};

/// The corners of a cell, offsets along x, y and z.
pub const CORNERS: [[u32; 3]; 8] = [
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [0, 0, 1],
    [1, 0, 1],
    [1, 1, 1],
    [0, 1, 1],
];

/// The edges of a cell, by their corners.
pub const EDGES: [[usize; 2]; 12] = [
    [0, 1],
    [1, 2],
    [2, 3],
    [3, 0],
    [4, 5],
    [5, 6],
    [6, 7],
    [7, 4],
    [0, 4],
    [1, 5],
    [2, 6],
    [3, 7],
];

/// The faces of a cell, their corners in order around them.
const FACES: [[usize; 4]; 6] = [
    [0, 1, 2, 3],
    [4, 5, 6, 7],
    [0, 1, 5, 4],
    [1, 2, 6, 5],
    [2, 3, 7, 6],
    [3, 0, 4, 7],
];

/// The entries of a case in the table: up to five triangles of three edges, then -1s.
pub const TRIANGLE_ENTRIES: usize = 16;

/// The edge between corners `a` and `b`.
fn edge(a: usize, b: usize) -> usize {
    EDGES
        .iter()
        .position(|e| (e[0] == a && e[1] == b) || (e[0] == b && e[1] == a))
        .expect("an edge of the cell")
}

fn centre(e: usize) -> [f32; 3] {
    let [a, b] = EDGES[e];
    [0, 1, 2].map(|x| (CORNERS[a][x] + CORNERS[b][x]) as f32 / 2.0)
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The triangles of case `case` (bit c set: corner c inside), as edges.
fn case_triangles(case: usize) -> Vec<[usize; 3]> {
    let inside = |c: usize| case & (1 << c) != 0;
    // the segments of the surface on each face
    let mut links: Vec<Vec<usize>> = vec![Vec::new(); 12];
    for face in FACES {
        let crossed: Vec<usize> = (0..4)
            .filter(|&k| inside(face[k]) != inside(face[(k + 1) % 4]))
            .collect();
        let mut link = |a: usize, b: usize| {
            links[a].push(b);
            links[b].push(a);
        };
        let side = |k: usize| edge(face[k], face[(k + 1) % 4]);
        match crossed.len() {
            0 => {}
            2 => link(side(crossed[0]), side(crossed[1])),
            _ => {
                // ambiguous: cut off each inside corner
                for k in (0..4).filter(|&k| inside(face[k])) {
                    link(side((k + 3) % 4), side(k));
                }
            }
        }
    }
    let mut seen = [false; 12];
    let mut triangles = Vec::new();
    for start in 0..12 {
        if seen[start] || links[start].is_empty() {
            continue;
        }
        // walk the loop through `start`
        let mut ring = vec![start];
        seen[start] = true;
        let mut at = start;
        while let Some(&next) = links[at].iter().find(|&&n| !seen[n]) {
            seen[next] = true;
            ring.push(next);
            at = next;
        }
        // face the inside: the loop's normal along from its outside corners to its inside ones
        let points: Vec<[f32; 3]> = ring.iter().map(|&e| centre(e)).collect();
        let mut normal = [0.0; 3];
        for i in 0..points.len() {
            let c = cross(points[i], points[(i + 1) % points.len()]);
            normal = [normal[0] + c[0], normal[1] + c[1], normal[2] + c[2]];
        }
        let mut towards = [0.0f32; 3];
        for &e in &ring {
            let [a, b] = EDGES[e];
            let (i, o) = if inside(a) { (a, b) } else { (b, a) };
            let d = sub(CORNERS[i].map(|v| v as f32), CORNERS[o].map(|v| v as f32));
            towards = [towards[0] + d[0], towards[1] + d[1], towards[2] + d[2]];
        }
        if dot(normal, towards) < 0.0 {
            ring.reverse();
        }
        for i in 1..ring.len() - 1 {
            triangles.push([ring[0], ring[i], ring[i + 1]]);
        }
    }
    triangles
}

/// The triangle table: per case [`TRIANGLE_ENTRIES`] edges, three per triangle, then -1s.
pub fn triangle_table() -> &'static [i32; 256 * TRIANGLE_ENTRIES] {
    static TABLE: OnceLock<[i32; 256 * TRIANGLE_ENTRIES]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [-1i32; 256 * TRIANGLE_ENTRIES];
        for case in 0..256 {
            let triangles = case_triangles(case);
            assert!(
                triangles.len() * 3 < TRIANGLE_ENTRIES,
                "case {case} has {} triangles",
                triangles.len()
            );
            for (i, e) in triangles.iter().flatten().enumerate() {
                table[case * TRIANGLE_ENTRIES + i] = *e as i32;
            }
        }
        table
    })
}

/// A mesh of triangles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TriMesh {
    /// The vertices' positions.
    pub positions: Vec<[f32; 3]>,
    /// Their normals, of length 1 (0 where there is none).
    pub normals: Vec<[f32; 3]>,
    /// Three vertices per triangle.
    pub indices: Vec<u32>,
}

/// The texel (i, j, k) of a brick.
fn at(brick: &[f32], i: u32, j: u32, k: u32) -> f32 {
    brick[(i + BRICK * (j + BRICK * k)) as usize]
}

/// The gradient at texel (i, j, k): central differences, one-sided at the brick's edge or beside
/// a texel without a finite value; 0 where neither neighbour has one.
fn gradient(brick: &[f32], p: [u32; 3]) -> [f32; 3] {
    let v = at(brick, p[0], p[1], p[2]);
    [0, 1, 2].map(|a| {
        let value = |d: i32| {
            let mut q = p;
            let c = p[a] as i32 + d;
            if c < 0 || c >= BRICK as i32 {
                return None;
            }
            q[a] = c as u32;
            Some(at(brick, q[0], q[1], q[2])).filter(|v| v.is_finite())
        };
        match (value(-1), value(1)) {
            (Some(lo), Some(hi)) => (hi - lo) / 2.0,
            (Some(lo), None) => v - lo,
            (None, Some(hi)) => hi - v,
            (None, None) => 0.0,
        }
    })
}

/// The iso-surface at `level` of the core of `brick` ([`BRICK`]^3 texels, x fastest): the cells
/// from texel 1 to [`CORE`] along each axis (their corners up to texel `CORE + 1`, the first of
/// the next brick), so that the bricks' surfaces meet without overlapping. A cell with a corner
/// without a finite value (NaN: no tissue) gives nothing. `origin` is the position of texel (0, 0, 0) and `voxel` the
/// edge of a texel, in world units.
pub fn marching_cubes(brick: &[f32], origin: [f32; 3], voxel: f32, level: f32) -> TriMesh {
    let table = triangle_table();
    let mut mesh = TriMesh::default();
    for k in 1..=CORE {
        for j in 1..=CORE {
            for i in 1..=CORE {
                let corner = |c: usize| {
                    let o = CORNERS[c];
                    [i + o[0], j + o[1], k + o[2]]
                };
                let values: [f32; 8] = std::array::from_fn(|c| {
                    let p = corner(c);
                    at(brick, p[0], p[1], p[2])
                });
                if values.iter().any(|v| !v.is_finite()) {
                    continue;
                }
                let case = (0..8)
                    .filter(|&c| values[c] < level)
                    .fold(0usize, |m, c| m | (1 << c));
                let entries = &table[case * TRIANGLE_ENTRIES..(case + 1) * TRIANGLE_ENTRIES];
                for &e in entries.iter().take_while(|&&e| e >= 0) {
                    let [a, b] = EDGES[e as usize];
                    let t = (level - values[a]) / (values[b] - values[a]);
                    let (pa, pb) = (corner(a), corner(b));
                    let position = [0, 1, 2].map(|x| {
                        let (ca, cb) = (pa[x] as f32, pb[x] as f32);
                        origin[x] + voxel * (ca + t * (cb - ca))
                    });
                    let (ga, gb) = (gradient(brick, pa), gradient(brick, pb));
                    let g = [0, 1, 2].map(|x| -(ga[x] + t * (gb[x] - ga[x])));
                    let length = dot(g, g).sqrt();
                    let normal = if length > 0.0 {
                        g.map(|v| v / length)
                    } else {
                        [0.0; 3]
                    };
                    mesh.indices.push(mesh.positions.len() as u32);
                    mesh.positions.push(position);
                    mesh.normals.push(normal);
                }
            }
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_the_classic_counts_of_triangles_where_no_face_is_ambiguous() {
        let table = triangle_table();
        let count = |case: usize| {
            table[case * TRIANGLE_ENTRIES..(case + 1) * TRIANGLE_ENTRIES]
                .iter()
                .take_while(|&&e| e >= 0)
                .count()
                / 3
        };
        assert_eq!((count(0), count(255)), (0, 0));
        assert_eq!((count(1), count(254)), (1, 1), "a corner");
        assert_eq!((count(3), count(252)), (2, 2), "an edge");
        assert_eq!(count(15), 2, "a face");
        assert_eq!(count(0b0100_0001), 2, "two opposite corners: apart");
        // every crossed edge is in the table exactly where it is crossed
        for case in 0..256usize {
            let used: std::collections::BTreeSet<i32> = table
                [case * TRIANGLE_ENTRIES..(case + 1) * TRIANGLE_ENTRIES]
                .iter()
                .copied()
                .filter(|&e| e >= 0)
                .collect();
            let crossed: std::collections::BTreeSet<i32> = (0..12)
                .filter(|&e| {
                    let [a, b] = EDGES[e as usize];
                    (case >> a & 1) != (case >> b & 1)
                })
                .collect();
            assert_eq!(used, crossed, "case {case}");
        }
    }
}

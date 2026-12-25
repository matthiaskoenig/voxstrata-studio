//! The surface of a mesh: the faces of its tetrahedra which belong to one of them only (the
//! boundary), wound outward, and the faces of its walls inside it, wound out of each of their two
//! tetrahedra; with the tags of each triangle and the edges of the surface, the feature edges
//! among them. A mesh of triangles is its own surface.
//!
//! The faces are grouped by their vertices (gpu.rs), so the GPU finds the same faces as the CPU
//! without sorting them: the boundary in the order of the faces (face `k` of cell `c` is face
//! `4 c + k`, opposite vertex `k`), then each wall face inside, in the order of its first face.
//! Whether an edge is a feature is decided on the host for both, from the triangles on its two
//! sides, so that the twins agree on every edge, a crease within rounding of the feature angle
//! too.

use voxstrata_render::Gpu;

use super::gpu::{Groups, NONE, Work};
use super::{GpuMesh, MeshError, are_triangles, check_cells, check_indices, orientations, outward};
use crate::Kernels;

/// The facet tags a triangle of a surface carries, as the bits of a u32.
pub const SURFACE_TAGS: u32 = 32;

/// The least angle in degrees between the triangles on the two sides of a feature edge.
pub const FEATURE_ANGLE: f32 = 30.0;

/// The square of the cosine of [`FEATURE_ANGLE`] (exactly 3/4).
const COS2: f32 = 0.75;

/// The surface of a mesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Surface {
    /// The triangles, vertex indices of the mesh: first the boundary, wound counterclockwise
    /// seen from outside (a mesh of triangles: each, counterclockwise in xy), then each face of
    /// a wall inside the mesh twice, wound out of each of its two tetrahedra.
    pub triangles: Vec<[u32; 3]>,
    /// The cell of each triangle.
    pub cell_of: Vec<u32>,
    /// The walls of each triangle: bit `k` for the wall of tag `k` (below [`SURFACE_TAGS`]).
    pub tags: Vec<u32>,
    /// The triangles of the boundary: the first of `triangles`; the walls inside follow.
    pub boundary: u32,
    /// The edges of the surface, each once (the smaller vertex first), in the order they are
    /// first met along the boundary's triangles and one side of each wall inside.
    pub edges: Vec<[u32; 2]>,
    /// Per edge, whether it is a feature: the triangles on its two sides meet at more than
    /// [`FEATURE_ANGLE`], or it has not two of them (a border, or where a wall meets the
    /// boundary). The angle is compared in float32, so one within its rounding of
    /// [`FEATURE_ANGLE`] may fall either way, the same way for the CPU and the GPU.
    pub feature: Vec<bool>,
    /// The walls whose tag is [`SURFACE_TAGS`] or more, which a triangle cannot carry: counted
    /// here, not drawn.
    pub walls_left_out: u32,
}

/// The vertices of face `k` of `cell`, ascending: the key of the face.
fn face_key(cell: [u32; 4], k: usize) -> [u32; 3] {
    let mut f = [cell[(k + 1) % 4], cell[(k + 2) % 4], cell[(k + 3) % 4]];
    f.sort_unstable();
    f
}

/// The walls a surface carries, as the keys of their faces with their tag bit; and how many it
/// leaves out. An error where a face names a vertex past the `vertices` there are.
fn wall_faces(
    walls: &[(u8, &[[u32; 3]])],
    vertices: usize,
) -> Result<(Vec<[u32; 4]>, u32), MeshError> {
    let mut faces = Vec::new();
    let mut left_out = 0;
    for &(tag, triangles) in walls {
        check_indices("wall face", triangles, 3, vertices)?;
        if u32::from(tag) >= SURFACE_TAGS {
            left_out += 1;
            continue;
        }
        for t in triangles {
            let mut key = *t;
            key.sort_unstable();
            faces.push([key[0], key[1], key[2], u32::from(tag)]);
        }
    }
    Ok((faces, left_out))
}

/// The surface of `cells` over `vertices`, with the walls `walls` (each a tag bit and its faces
/// as vertex triples of any order; a face which is no face of a tetrahedron is left out). The
/// walls of a mesh of triangles are edges, not faces: its surface carries no tags. An error
/// where a cell or a wall's face names a vertex past `vertices`.
pub fn boundary(
    vertices: &[[f32; 3]],
    cells: &[[u32; 4]],
    walls: &[(u8, &[[u32; 3]])],
) -> Result<Surface, MeshError> {
    check_cells(cells, vertices.len())?;
    let (wall_faces, walls_left_out) = wall_faces(walls, vertices.len())?;
    let orientation = orientations(vertices, cells);
    let mut surface = Surface {
        walls_left_out,
        ..Surface::default()
    };
    let wound = |f: usize| -> [u32; 3] {
        let c = cells[f / 4];
        outward(f % 4, orientation[f / 4]).map(|i| c[i])
    };
    if are_triangles(cells) {
        for (t, c) in cells.iter().enumerate() {
            let tri = if orientation[t] < 0 {
                [c[0], c[2], c[1]]
            } else {
                [c[0], c[1], c[2]]
            };
            surface.triangles.push(tri);
            surface.cell_of.push(t as u32);
            surface.tags.push(0);
        }
        surface.boundary = cells.len() as u32;
    } else {
        let keys: Vec<[u32; 3]> = (0..4 * cells.len())
            .map(|f| face_key(cells[f / 4], f % 4))
            .collect();
        let groups = Groups::new(&keys, vertices.len());
        let mut tags = vec![0u32; keys.len()];
        for w in &wall_faces {
            if let Some(hit) = groups.lookup(&keys, [w[0], w[1], w[2]]) {
                tags[groups.found[hit as usize][0] as usize] |= 1 << w[3];
            }
        }
        for (f, found) in groups.found.iter().enumerate() {
            if found[1] == 1 {
                surface.triangles.push(wound(f));
                surface.cell_of.push((f / 4) as u32);
                surface.tags.push(tags[f]);
            }
        }
        surface.boundary = surface.triangles.len() as u32;
        for (f, &[first, n, last]) in groups.found.iter().enumerate() {
            if first as usize == f && n == 2 && tags[f] != 0 {
                for side in [first, last] {
                    surface.triangles.push(wound(side as usize));
                    surface.cell_of.push(side / 4);
                    surface.tags.push(tags[f]);
                }
            }
        }
    }
    let (edges, feature) = edges(vertices, &surface.triangles, surface.boundary as usize);
    surface.edges = edges;
    surface.feature = feature;
    Ok(surface)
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

/// Whether the triangles `t` and `u` on the sides of an edge meet at more than
/// [`FEATURE_ANGLE`]; `same`: both run along the edge the same way (wound inconsistently), so
/// one's normal is turned.
fn crease(vertices: &[[f32; 3]], t: [u32; 3], u: [u32; 3], same: bool) -> bool {
    let normal = |t: [u32; 3]| {
        let [a, b, c] = t.map(|v| vertices[v as usize]);
        cross(sub(b, a), sub(c, a))
    };
    let n = normal(t);
    let mut m = normal(u);
    if same {
        m = m.map(|x| -x);
    }
    let d = dot(n, m);
    let lengths = dot(n, n) * dot(m, m);
    if d > 0.0 {
        d * d < COS2 * lengths
    } else {
        lengths > 0.0
    }
}

/// The triangle of the surface of triangle `s` of the sheet (whose edges are the surface's: the
/// `boundary` triangles of the boundary and the first of each wall's two).
fn sheet(boundary: usize, s: usize) -> usize {
    if s < boundary {
        s
    } else {
        boundary + 2 * (s - boundary)
    }
}

/// The edge of entry `e` of the sheet: from corner `e % 3` of its triangle `e / 3` to the next.
fn side(triangles: &[[u32; 3]], boundary: usize, e: usize) -> (u32, u32) {
    let t = triangles[sheet(boundary, e / 3)];
    (t[e % 3], t[(e % 3 + 1) % 3])
}

/// Whether the edge of entries `e` and `other` of the sheet of `triangles` is a feature:
/// `other` is [`NONE`] where the edge has not two triangles. Decided on the host for the CPU
/// and the GPU alike.
fn feature(
    vertices: &[[f32; 3]],
    triangles: &[[u32; 3]],
    boundary: usize,
    e: u32,
    other: u32,
) -> bool {
    if other == NONE {
        return true;
    }
    let (e, other) = (e as usize, other as usize);
    crease(
        vertices,
        triangles[sheet(boundary, e / 3)],
        triangles[sheet(boundary, other / 3)],
        side(triangles, boundary, e).0 == side(triangles, boundary, other).0,
    )
}

/// The edges of `triangles` (of which the first `boundary` are the boundary's) and their
/// features.
fn edges(
    vertices: &[[f32; 3]],
    triangles: &[[u32; 3]],
    boundary: usize,
) -> (Vec<[u32; 2]>, Vec<bool>) {
    let entries = 3 * (boundary + (triangles.len() - boundary) / 2);
    let keys: Vec<[u32; 3]> = (0..entries)
        .map(|e| {
            let (a, b) = side(triangles, boundary, e);
            [a.min(b), a.max(b), 0]
        })
        .collect();
    let groups = Groups::new(&keys, vertices.len());
    let mut edges = Vec::new();
    let mut features = Vec::new();
    for (e, &[first, n, last]) in groups.found.iter().enumerate() {
        if first as usize != e {
            continue;
        }
        edges.push([keys[e][0], keys[e][1]]);
        let other = if n == 2 { last } else { NONE };
        features.push(feature(vertices, triangles, boundary, first, other));
    }
    (edges, features)
}

/// A triangle of a surface as the GPU writes it.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuTriangle {
    corners: [u32; 3],
    cell: u32,
    tags: u32,
}

/// The parameters of boundary.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    cells: u32,
    faces: u32,
    walls: u32,
    boundary: u32,
    entries: u32,
    pad: [u32; 3],
}

/// The entry points of boundary.wgsl.
pub(crate) const ENTRIES: &[&str] = &[
    "face_keys",
    "tag_walls",
    "face_flags",
    "face_emit",
    "cell_emit",
    "edge_keys",
    "edge_flags",
    "edge_emit",
];

impl Kernels {
    /// The surface of `mesh` with the walls `walls`, as [`boundary`] gives it.
    pub async fn boundary(
        &self,
        gpu: &Gpu,
        mesh: &GpuMesh,
        walls: &[(u8, &[[u32; 3]])],
    ) -> Result<Surface, MeshError> {
        let (wall_faces, walls_left_out) = wall_faces(walls, mesh.vertices.len())?;
        let programs = self.mesh_programs(gpu);
        let (plumbing, program) = (&programs.plumbing, &programs.boundary);
        let mut work = Work::new(gpu);
        let cells = mesh.cells.len() as u32;
        let vertices = mesh.vertices.len() as u32;
        let mut params = Params {
            cells,
            faces: 4 * cells,
            walls: wall_faces.len() as u32,
            boundary: 0,
            entries: 0,
            pad: [0; 3],
        };
        let (cell, orientation) = (&mesh.cell_buffer, &mesh.orientation_buffer);
        let (triangles, boundary, total) = if mesh.triangles() {
            let uniform = work.uniform(&params);
            let triangles = work.zeros("surface triangles", u64::from(cells), 20)?;
            let bindings = [(0, &uniform), (1, cell), (2, orientation), (10, &triangles)];
            work.run(program, "cell_emit", &bindings, cells);
            (triangles, cells, cells)
        } else {
            let uniform = work.uniform(&params);
            let faces = params.faces;
            let keys = work.zeros("face keys", u64::from(faces), 16)?;
            work.run(
                program,
                "face_keys",
                &[(0, &uniform), (1, cell), (3, &keys)],
                faces,
            );
            let grouped = work.group(plumbing, &keys, faces, vertices)?;
            let found = &grouped.found;
            let tags = work.zeros("face tags", u64::from(faces), 4)?;
            if !wall_faces.is_empty() {
                let asked = work.upload("wall faces", &wall_faces)?;
                let n = wall_faces.len() as u32;
                let hits = work.lookup(plumbing, &grouped, &keys, &asked, n)?;
                let bindings = [
                    (0, &uniform),
                    (4, found),
                    (5, &tags),
                    (6, &asked),
                    (7, &hits),
                ];
                work.run(program, "tag_walls", &bindings, n);
            }
            let bflag = work.zeros("boundary faces", u64::from(faces), 4)?;
            let wflag = work.zeros("wall faces", u64::from(faces), 4)?;
            let flags = [
                (0, &uniform),
                (4, found),
                (5, &tags),
                (8, &bflag),
                (9, &wflag),
            ];
            work.run(program, "face_flags", &flags, faces);
            let (b, bi) = work.scan(plumbing, &bflag, faces)?;
            let (w, wi) = work.scan(plumbing, &wflag, faces)?;
            let totals = work.read_all(&[(&b, bi * 4, 4), (&w, wi * 4, 4)]).await;
            let boundary = u32::from_le_bytes(totals[0][..4].try_into().expect("4 bytes"));
            let pairs = u32::from_le_bytes(totals[1][..4].try_into().expect("4 bytes"));
            let total = boundary + 2 * pairs;
            params.boundary = boundary;
            let uniform = work.uniform(&params);
            let triangles = work.zeros("surface triangles", u64::from(total), 20)?;
            let bindings = [
                (0, &uniform),
                (1, cell),
                (2, orientation),
                (4, found),
                (5, &tags),
                (8, &bflag),
                (9, &wflag),
                (10, &triangles),
            ];
            work.run(program, "face_emit", &bindings, faces);
            (triangles, boundary, total)
        };
        // the edges, of the boundary and one side of each wall
        let entries = 3 * (boundary + (total - boundary) / 2);
        params.boundary = boundary;
        params.entries = entries;
        let uniform = work.uniform(&params);
        let keys = work.zeros("edge keys", u64::from(entries), 16)?;
        work.run(
            program,
            "edge_keys",
            &[(0, &uniform), (10, &triangles), (12, &keys)],
            entries,
        );
        let grouped = work.group(plumbing, &keys, entries, vertices)?;
        let eflag = work.zeros("edge flags", u64::from(entries), 4)?;
        let bindings = [(0, &uniform), (13, &grouped.found), (14, &eflag)];
        work.run(program, "edge_flags", &bindings, entries);
        let (e, ei) = work.scan(plumbing, &eflag, entries)?;
        let unique: u32 = work.read(&e, ei, 1).await[0];
        let edges = work.zeros("surface edges", u64::from(unique), 16)?;
        let bindings = [
            (0, &uniform),
            (12, &keys),
            (13, &grouped.found),
            (14, &eflag),
            (15, &edges),
        ];
        work.run(program, "edge_emit", &bindings, entries);
        let out = work
            .read_all(&[
                (&triangles, 0, total as usize * 20),
                (&edges, 0, unique as usize * 16),
            ])
            .await;
        let triangles: Vec<GpuTriangle> = crate::readback::values(&out[0]);
        let edges: Vec<[u32; 4]> = crate::readback::values(&out[1]);
        let corners: Vec<[u32; 3]> = triangles.iter().map(|t| t.corners).collect();
        let feature = edges
            .iter()
            .map(|e| feature(&mesh.vertices, &corners, boundary as usize, e[2], e[3]))
            .collect();
        Ok(Surface {
            cell_of: triangles.iter().map(|t| t.cell).collect(),
            tags: triangles.iter().map(|t| t.tags).collect(),
            triangles: corners,
            boundary,
            edges: edges.iter().map(|e| [e[0], e[1]]).collect(),
            feature,
            walls_left_out,
        })
    }
}

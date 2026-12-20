// The surface of a mesh (src/mesh/boundary.rs): the faces of the tetrahedra grouped by their
// vertices, those of one tetrahedron the boundary, the walls' faces found among them and tagged,
// and the triangles written in the CPU's order; then the edges of the surface grouped the same
// way, each written once with whether it is a feature.

struct Params {
    cells: u32,
    faces: u32,
    walls: u32,
    // the triangles of the boundary, the first of the surface's
    boundary: u32,
    // the edges of the triangles of the sheet: the boundary and one side of each wall
    entries: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}

struct Triangle {
    a: u32,
    b: u32,
    c: u32,
    cell: u32,
    tags: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read> orientation: array<i32>;
// per face: its vertices ascending
@group(0) @binding(3) var<storage, read_write> keys: array<vec4<u32>>;
@group(0) @binding(4) var<storage, read> found: array<vec4<u32>>;
// per face: the walls of its group, at the group's first face
@group(0) @binding(5) var<storage, read_write> tags: array<atomic<u32>>;
// the walls' faces: their vertices ascending and their tag bit
@group(0) @binding(6) var<storage, read> walls: array<vec4<u32>>;
@group(0) @binding(7) var<storage, read> hits: array<u32>;
// per face: 1 on the boundary, then where its triangle goes
@group(0) @binding(8) var<storage, read_write> bflag: array<u32>;
// per face: 1 for the first face of a wall inside, then where its pair of triangles goes
@group(0) @binding(9) var<storage, read_write> wflag: array<u32>;
@group(0) @binding(10) var<storage, read_write> triangles: array<Triangle>;
@group(0) @binding(11) var<storage, read> vertices: array<f32>;
@group(0) @binding(12) var<storage, read_write> ekeys: array<vec4<u32>>;
@group(0) @binding(13) var<storage, read> edge_found: array<vec4<u32>>;
// per edge entry: 1 for an edge's first, then where the edge goes
@group(0) @binding(14) var<storage, read_write> eflag: array<u32>;
// per edge: its vertices, whether it is a feature, 0
@group(0) @binding(15) var<storage, read_write> edges: array<vec4<u32>>;

// The local corners of the faces of a cell of positive orientation, wound outward (OUTWARD of
// src/mesh/mod.rs); a negative one swaps the last two.
const OUTWARD = array<vec3<u32>, 4>(
    vec3<u32>(1u, 2u, 3u),
    vec3<u32>(0u, 3u, 2u),
    vec3<u32>(0u, 1u, 3u),
    vec3<u32>(0u, 2u, 1u),
);

// Face f (face f % 4 of cell f / 4), wound outward, as a triangle of the surface.
fn wound(f: u32, t: u32) -> Triangle {
    let c = cells[f / 4u];
    var o = OUTWARD[f % 4u];
    if (orientation[f / 4u] < 0) {
        o = vec3<u32>(o.x, o.z, o.y);
    }
    return Triangle(corner(c, o.x), corner(c, o.y), corner(c, o.z), f / 4u, t);
}

@compute @workgroup_size(64)
fn face_keys(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let f = flat(gid, nwg);
    if (f >= params.faces) {
        return;
    }
    let c = cells[f / 4u];
    let k = f % 4u;
    var a = corner(c, (k + 1u) % 4u);
    var b = corner(c, (k + 2u) % 4u);
    var d = corner(c, (k + 3u) % 4u);
    let lo = min(a, min(b, d));
    let hi = max(a, max(b, d));
    let mid = a + b + d - lo - hi;
    keys[f] = vec4<u32>(lo, mid, hi, 0u);
}

@compute @workgroup_size(64)
fn tag_walls(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let w = flat(gid, nwg);
    if (w >= params.walls) {
        return;
    }
    let hit = hits[w];
    if (hit != NONE) {
        atomicOr(&tags[found[hit].x], 1u << walls[w].w);
    }
}

@compute @workgroup_size(64)
fn face_flags(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let f = flat(gid, nwg);
    if (f >= params.faces) {
        return;
    }
    let g = found[f];
    bflag[f] = u32(g.y == 1u);
    wflag[f] = u32(g.x == f && g.y == 2u && atomicLoad(&tags[f]) != 0u);
}

@compute @workgroup_size(64)
fn face_emit(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let f = flat(gid, nwg);
    if (f >= params.faces) {
        return;
    }
    let g = found[f];
    if (g.y == 1u) {
        triangles[bflag[f]] = wound(f, atomicLoad(&tags[f]));
    } else if (g.y == 2u) {
        let t = atomicLoad(&tags[g.x]);
        if (t != 0u) {
            triangles[params.boundary + 2u * wflag[g.x] + u32(f != g.x)] = wound(f, t);
        }
    }
}

// The cells of a mesh of triangles, each wound counterclockwise.
@compute @workgroup_size(64)
fn cell_emit(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = flat(gid, nwg);
    if (t >= params.cells) {
        return;
    }
    let c = cells[t];
    if (orientation[t] < 0) {
        triangles[t] = Triangle(c.x, c.z, c.y, t, 0u);
    } else {
        triangles[t] = Triangle(c.x, c.y, c.z, t, 0u);
    }
}

// The triangle of the surface of triangle s of the sheet.
fn sheet(s: u32) -> u32 {
    if (s < params.boundary) {
        return s;
    }
    return params.boundary + 2u * (s - params.boundary);
}

fn triangle_corner(t: Triangle, k: u32) -> u32 {
    switch (k) {
        case 0u: { return t.a; }
        case 1u: { return t.b; }
        default: { return t.c; }
    }
}

// The edge of entry e: from corner e % 3 of triangle e / 3 of the sheet to the next corner.
fn side(e: u32) -> vec2<u32> {
    let t = triangles[sheet(e / 3u)];
    return vec2<u32>(triangle_corner(t, e % 3u), triangle_corner(t, (e % 3u + 1u) % 3u));
}

@compute @workgroup_size(64)
fn edge_keys(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let e = flat(gid, nwg);
    if (e >= params.entries) {
        return;
    }
    let s = side(e);
    ekeys[e] = vec4<u32>(min(s.x, s.y), max(s.x, s.y), 0u, 0u);
}

@compute @workgroup_size(64)
fn edge_flags(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let e = flat(gid, nwg);
    if (e >= params.entries) {
        return;
    }
    eflag[e] = u32(edge_found[e].x == e);
}

fn vertex(i: u32) -> vec3<f32> {
    return vec3<f32>(vertices[3u * i], vertices[3u * i + 1u], vertices[3u * i + 2u]);
}

fn normal(t: Triangle) -> vec3<f32> {
    let a = vertex(t.a);
    let u = vertex(t.b) - a;
    let v = vertex(t.c) - a;
    return vec3<f32>(u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x);
}

// Whether the triangles of entries e and o meet at more than the feature angle (`crease` of
// src/mesh/boundary.rs, operation for operation).
fn crease(e: u32, o: u32) -> bool {
    let n = normal(triangles[sheet(e / 3u)]);
    var m = normal(triangles[sheet(o / 3u)]);
    if (side(e).x == side(o).x) {
        m = -m;
    }
    let d = n.x * m.x + n.y * m.y + n.z * m.z;
    let lengths = (n.x * n.x + n.y * n.y + n.z * n.z) * (m.x * m.x + m.y * m.y + m.z * m.z);
    if (d > 0.0) {
        return d * d < 0.75 * lengths;
    }
    return lengths > 0.0;
}

@compute @workgroup_size(64)
fn edge_emit(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let e = flat(gid, nwg);
    if (e >= params.entries) {
        return;
    }
    let g = edge_found[e];
    if (g.x != e) {
        return;
    }
    let feature = g.y != 2u || crease(e, g.z);
    let k = ekeys[e];
    edges[eflag[e]] = vec4<u32>(k.x, k.y, u32(feature), 0u);
}

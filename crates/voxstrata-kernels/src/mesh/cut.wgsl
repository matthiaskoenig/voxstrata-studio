// The cut of a mesh of tetrahedra at a level of a P1 field (src/mesh/cut.rs), after the slice
// table SLICES which src/mesh/cut.rs puts before it: `classify` places each cell about the
// level and counts its triangles and sides (summed by the host into where they go), `stop` finds
// the cells whose triangles fit a limit, `point_keys` keys the points of each cut by their edge
// (the host groups them), `point_flags` and `point_emit` number and write each point once,
// `ring_emit` writes the triangles and the sides around each cut (a cell without volume has
// sides only), which the host groups so that `outline_flags` and `outline_emit` write the sides
// of one cut only.

struct Params {
    cells: u32,
    // a value is above where it is at least this
    threshold: f32,
    // 1: a value equal to the threshold lies on the level
    exact: u32,
    // the level as near as float32 has it
    near: f32,
    // the axis the values are coordinates along (the points lie in its plane), 3: none
    axis: u32,
    limit: u32,
    // the slots of the points: 4 per cell
    slots: u32,
    // the sides of the cuts
    sides: u32,
}

struct Point {
    x: f32,
    y: f32,
    z: f32,
    a: u32,
    b: u32,
    w: f32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> vertices: array<f32>;
@group(0) @binding(2) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> orientation: array<i32>;
@group(0) @binding(4) var<storage, read> values: array<f32>;
// per cell: its place about the level (`classify` of src/mesh/cut.rs)
@group(0) @binding(5) var<storage, read_write> code: array<u32>;
// per cell: its triangles, then where they go
@group(0) @binding(6) var<storage, read_write> ntri: array<u32>;
// the cells up to where the triangles fit, their triangles and their sides
@group(0) @binding(7) var<storage, read_write> stopped: array<u32>;
@group(0) @binding(8) var<storage, read_write> keys: array<vec4<u32>>;
@group(0) @binding(9) var<storage, read> found: array<vec4<u32>>;
// per slot: 1 for a point's first, then its index
@group(0) @binding(10) var<storage, read_write> pflag: array<u32>;
@group(0) @binding(11) var<storage, read_write> points: array<Point>;
// the triangles: three points and the cell
@group(0) @binding(12) var<storage, read_write> triangles: array<vec4<u32>>;
// per side of a cut: its points ascending, 0, and 1 where it runs from the greater
@group(0) @binding(13) var<storage, read_write> sides: array<vec4<u32>>;
@group(0) @binding(14) var<storage, read> side_found: array<vec4<u32>>;
// per side: 1 for a side of the outline, then where it goes
@group(0) @binding(15) var<storage, read_write> oflag: array<u32>;
@group(0) @binding(16) var<storage, read_write> outline: array<vec2<u32>>;
// per cell: the sides of its cut, then where they go
@group(0) @binding(17) var<storage, read_write> nside: array<u32>;

// The bit of a cell's place for one without volume: its cut has sides, not triangles.
const FLAT: u32 = 1024u;

// The edges a cut of `c` crosses.
fn ring_length(c: u32) -> u32 {
    return (SLICES[c & 15u] >> 16u) & 7u;
}

// Edge j of the cut of `c` in order around it, wound counterclockwise seen from above: (below,
// above), local corners.
fn ring_edge(c: u32, j: u32) -> vec2<u32> {
    let n = ring_length(c);
    var i = j;
    if ((c & 256u) != 0u) {
        i = n - 1u - j;
    }
    let e = (SLICES[c & 15u] >> (4u * i)) & 15u;
    return vec2<u32>(e & 3u, e >> 2u);
}

// Whether the points of edges j and j + 1 of the cut of `c` are one: both the same vertex on
// the level.
fn same_point(c: u32, j: u32) -> bool {
    let n = ring_length(c);
    let a = ring_edge(c, j).y;
    let b = ring_edge(c, (j + 1u) % n).y;
    return a == b && (c & (16u << a)) != 0u;
}

// The sides of the cut of `c`: its distinct points, where there are three or more.
fn side_count(c: u32) -> u32 {
    if ((c & 512u) == 0u) {
        return 0u;
    }
    let n = ring_length(c);
    var kept = 0u;
    for (var j = 0u; j < n; j++) {
        kept += u32(!same_point(c, j));
    }
    return select(0u, kept, kept >= 3u);
}

// The triangles of the cut of `c`: its distinct points less two, none without volume.
fn triangle_count(c: u32) -> u32 {
    if ((c & FLAT) != 0u) {
        return 0u;
    }
    return max(side_count(c), 2u) - 2u;
}

@compute @workgroup_size(64)
fn classify(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = flat(gid, nwg);
    if (t >= params.cells) {
        return;
    }
    let cell = cells[t];
    let o = orientation[t];
    var c = 0u;
    var missing = false;
    for (var k = 0u; k < 4u; k++) {
        let v = values[corner(cell, k)];
        missing = missing || is_missing(v);
        if (v >= params.threshold) {
            c |= 1u << k;
            if (params.exact != 0u && v == params.threshold) {
                c |= 16u << k;
            }
        }
    }
    if (missing || (c & 15u) == 0u || (c & 15u) == 15u) {
        c = 0u;
    } else {
        c |= 512u;
        if (o < 0) {
            c |= 256u;
        }
        if (o == 0) {
            c |= FLAT;
        }
    }
    code[t] = c;
    ntri[t] = triangle_count(c);
    nside[t] = side_count(c);
}

@compute @workgroup_size(64)
fn stop(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = flat(gid, nwg);
    if (t >= params.cells) {
        return;
    }
    // the last cell whose triangles end within the limit (the ends rise with the cells)
    let end = ntri[t] + triangle_count(code[t]);
    if (end > params.limit) {
        return;
    }
    if (t + 1u == params.cells || ntri[t + 1u] + triangle_count(code[t + 1u]) > params.limit) {
        stopped[0] = t + 1u;
        stopped[1] = end;
        stopped[2] = nside[t] + side_count(code[t]);
    }
}

// The key of the point of edge j of the cut of cell t (`point_key` of src/mesh/cut.rs).
fn point_key(t: u32, j: u32) -> vec2<u32> {
    let c = code[t];
    let cell = cells[t];
    let e = ring_edge(c, j);
    let above = corner(cell, e.y);
    if ((c & (16u << e.y)) != 0u) {
        return vec2<u32>(above, above);
    }
    return vec2<u32>(corner(cell, e.x), above);
}

@compute @workgroup_size(64)
fn point_keys(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = flat(gid, nwg);
    if (i >= params.slots) {
        return;
    }
    let t = i / 4u;
    let j = i % 4u;
    let c = code[t];
    if (side_count(c) == 0u || j >= ring_length(c)) {
        keys[i] = vec4<u32>(NONE, 0u, 0u, 0u);
        return;
    }
    let k = point_key(t, j);
    keys[i] = vec4<u32>(k.x, k.y, 0u, 0u);
}

@compute @workgroup_size(64)
fn point_flags(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = flat(gid, nwg);
    if (i >= params.slots) {
        return;
    }
    pflag[i] = u32(found[i].x == i);
}

fn vertex(i: u32) -> vec3<f32> {
    return vec3<f32>(vertices[3u * i], vertices[3u * i + 1u], vertices[3u * i + 2u]);
}

@compute @workgroup_size(64)
fn point_emit(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = flat(gid, nwg);
    if (i >= params.slots || found[i].x != i) {
        return;
    }
    let t = i / 4u;
    let c = code[t];
    let cell = cells[t];
    let e = ring_edge(c, i % 4u);
    let b = corner(cell, e.y);
    if ((c & (16u << e.y)) != 0u) {
        let p = vertex(b);
        points[pflag[i]] = Point(p.x, p.y, p.z, b, b, 0.0);
        return;
    }
    let a = corner(cell, e.x);
    let va = values[a];
    let w = (params.near - va) / (values[b] - va);
    let pa = vertex(a);
    let pb = vertex(b);
    var p = vec3<f32>(pa.x + w * (pb.x - pa.x), pa.y + w * (pb.y - pa.y), pa.z + w * (pb.z - pa.z));
    if (params.axis == 0u) {
        p.x = params.near;
    } else if (params.axis == 1u) {
        p.y = params.near;
    } else if (params.axis == 2u) {
        p.z = params.near;
    }
    points[pflag[i]] = Point(p.x, p.y, p.z, a, b, w);
}

// The side from point p to point q, keyed by its points.
fn side_key(p: u32, q: u32) -> vec4<u32> {
    return vec4<u32>(min(p, q), max(p, q), 0u, u32(p > q));
}

@compute @workgroup_size(64)
fn ring_emit(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = flat(gid, nwg);
    if (t >= params.cells) {
        return;
    }
    let c = code[t];
    if (side_count(c) == 0u) {
        return;
    }
    // the ring's points, each unless the next is the same
    let n = ring_length(c);
    var ring: array<u32, 4>;
    var d = 0u;
    for (var j = 0u; j < n; j++) {
        if (!same_point(c, j)) {
            ring[d] = pflag[found[4u * t + j].x];
            d += 1u;
        }
    }
    if ((c & FLAT) == 0u) {
        var at = ntri[t];
        for (var i = 0u; i + 2u < d; i++) {
            triangles[at] = vec4<u32>(ring[0], ring[i + 1u], ring[i + 2u], t);
            at += 1u;
        }
    }
    let first = nside[t];
    for (var j = 0u; j < d; j++) {
        sides[first + j] = side_key(ring[j], ring[(j + 1u) % d]);
    }
}

@compute @workgroup_size(64)
fn outline_flags(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let e = flat(gid, nwg);
    if (e >= params.sides) {
        return;
    }
    oflag[e] = u32(side_found[e].y == 1u);
}

@compute @workgroup_size(64)
fn outline_emit(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let e = flat(gid, nwg);
    if (e >= params.sides) {
        return;
    }
    let s = sides[e];
    if (side_found[e].y != 1u) {
        return;
    }
    if (s.w == 0u) {
        outline[oflag[e]] = s.xy;
    } else {
        outline[oflag[e]] = s.yx;
    }
}

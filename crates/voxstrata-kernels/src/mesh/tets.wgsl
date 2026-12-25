// Contour lines of a P1 field on triangles (src/mesh/tets.rs): `count` counts the segments of
// each triangle over the levels (summed by the host into where they go), `emit` writes them in
// the CPU's order.

struct Params {
    triangles: u32,
    levels: u32,
    pad0: u32,
    pad1: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> points: array<f32>;
@group(0) @binding(2) var<storage, read> triangles: array<u32>;
@group(0) @binding(3) var<storage, read> values: array<f32>;
@group(0) @binding(4) var<storage, read> levels: array<f32>;
// per triangle: its segments, then where they go
@group(0) @binding(5) var<storage, read_write> counts: array<u32>;
// the segments: two points of three coordinates each
@group(0) @binding(6) var<storage, read_write> segments: array<f32>;

fn point(i: u32) -> vec3<f32> {
    return vec3<f32>(points[3u * i], points[3u * i + 1u], points[3u * i + 2u]);
}

// The crossing of the edge from a (below) to b (above): its point, and the vertex b where that
// is on the level (NONE otherwise). As `crossing` of src/mesh/tets.rs.
struct Crossing {
    at: vec3<f32>,
    vertex: u32,
}

fn crossing(t: u32, lo: u32, hi: u32, level: f32) -> Crossing {
    let a = triangles[3u * t + lo];
    let b = triangles[3u * t + hi];
    let va = values[a];
    let vb = values[b];
    let pb = point(b);
    if (vb == level) {
        return Crossing(pb, hi);
    }
    let w = (level - va) / (vb - va);
    let pa = point(a);
    return Crossing(vec3<f32>(pa.x + w * (pb.x - pa.x), pa.y + w * (pb.y - pa.y), pa.z + w * (pb.z - pa.z)), NONE);
}

// The segment of a level across triangle t, if it has one (`segment` of src/mesh/tets.rs).
struct Segment {
    some: bool,
    a: vec3<f32>,
    b: vec3<f32>,
}

fn segment(t: u32, level: f32) -> Segment {
    var ends: array<Crossing, 2>;
    var n = 0u;
    for (var k = 0u; k < 3u; k++) {
        let m = (k + 1u) % 3u;
        let ak = values[triangles[3u * t + k]] >= level;
        let am = values[triangles[3u * t + m]] >= level;
        if (ak != am) {
            var lo = k;
            var hi = m;
            if (ak) {
                lo = m;
                hi = k;
            }
            ends[n] = crossing(t, lo, hi, level);
            n += 1u;
        }
    }
    if (n != 2u || (ends[0].vertex != NONE && ends[0].vertex == ends[1].vertex)) {
        return Segment(false, vec3<f32>(0.0), vec3<f32>(0.0));
    }
    return Segment(true, ends[0].at, ends[1].at);
}

fn has_missing(t: u32) -> bool {
    var missing = false;
    for (var k = 0u; k < 3u; k++) {
        let v = values[triangles[3u * t + k]];
        missing = missing || is_missing(v);
    }
    return missing;
}

@compute @workgroup_size(64)
fn count(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = flat(gid, nwg);
    if (t >= params.triangles) {
        return;
    }
    var n = 0u;
    if (!has_missing(t)) {
        for (var l = 0u; l < params.levels; l++) {
            n += u32(segment(t, levels[l]).some);
        }
    }
    counts[t] = n;
}

@compute @workgroup_size(64)
fn emit(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = flat(gid, nwg);
    if (t >= params.triangles || has_missing(t)) {
        return;
    }
    var at = counts[t];
    for (var l = 0u; l < params.levels; l++) {
        let s = segment(t, levels[l]);
        if (s.some) {
            segments[6u * at] = s.a.x;
            segments[6u * at + 1u] = s.a.y;
            segments[6u * at + 2u] = s.a.z;
            segments[6u * at + 3u] = s.b.x;
            segments[6u * at + 4u] = s.b.y;
            segments[6u * at + 5u] = s.b.z;
            at += 1u;
        }
    }
}

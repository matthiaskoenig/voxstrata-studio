// Marching cubes over the core of a brick of 64^3 texels, in four passes: `count` gives each
// cell the number of its vertices, `scan_blocks` and `scan_sums` turn the counts into offsets
// (an exclusive prefix sum of 1024 cells per workgroup, then of the workgroups' sums), and
// `emit` writes each cell's vertices at its offset: the order of the CPU path. The triangle
// table is the one of src/mc.rs. Texels come as their bits (see stats.wgsl).

const BRICK: u32 = 64u;
const CORE: u32 = 62u;
const CELLS: u32 = 238328u; // CORE^3
const ENTRIES: u32 = 16u;

struct Params {
    // xyz: the position of texel (0, 0, 0); w: the edge of a texel
    origin: vec4<f32>,
    level: f32,
    pad0: f32,
    pad1: f32,
    pad2: f32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> texels: array<u32>;
@group(0) @binding(2) var<storage, read> table: array<i32>;
// the cells' counts, then their offsets within their 1024
@group(0) @binding(3) var<storage, read_write> offsets: array<u32>;
// the sums of 1024 cells, then their offsets; the last entry the total
@group(0) @binding(4) var<storage, read_write> sums: array<u32>;
@group(1) @binding(0) var<storage, read_write> positions: array<f32>;
@group(1) @binding(1) var<storage, read_write> normals: array<f32>;

const CORNERS = array<vec3<u32>, 8>(
    vec3<u32>(0u, 0u, 0u), vec3<u32>(1u, 0u, 0u), vec3<u32>(1u, 1u, 0u), vec3<u32>(0u, 1u, 0u),
    vec3<u32>(0u, 0u, 1u), vec3<u32>(1u, 0u, 1u), vec3<u32>(1u, 1u, 1u), vec3<u32>(0u, 1u, 1u),
);

const EDGES = array<vec2<u32>, 12>(
    vec2<u32>(0u, 1u), vec2<u32>(1u, 2u), vec2<u32>(2u, 3u), vec2<u32>(3u, 0u),
    vec2<u32>(4u, 5u), vec2<u32>(5u, 6u), vec2<u32>(6u, 7u), vec2<u32>(7u, 4u),
    vec2<u32>(0u, 4u), vec2<u32>(1u, 5u), vec2<u32>(2u, 6u), vec2<u32>(3u, 7u),
);

fn bits_at(p: vec3<u32>) -> u32 {
    return texels[p.x + BRICK * (p.y + BRICK * p.z)];
}

fn finite(bits: u32) -> bool {
    return (bits & 0x7f800000u) != 0x7f800000u;
}

fn cell_of(c: u32) -> vec3<u32> {
    return vec3<u32>(1u + c % CORE, 1u + (c / CORE) % CORE, 1u + c / (CORE * CORE));
}

// The case of cell `c`, or 256 where a corner has no finite value.
fn case_of(c: u32) -> u32 {
    let p = cell_of(c);
    var cube = 0u;
    for (var k = 0u; k < 8u; k++) {
        let bits = bits_at(p + CORNERS[k]);
        if (!finite(bits)) {
            return 256u;
        }
        if (bitcast<f32>(bits) < params.level) {
            cube = cube | (1u << k);
        }
    }
    return cube;
}

@compute @workgroup_size(64)
fn count(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if (c >= CELLS) {
        return;
    }
    let cube = case_of(c);
    var n = 0u;
    if (cube < 256u) {
        for (var e = 0u; e < ENTRIES; e++) {
            if (table[cube * ENTRIES + e] < 0) {
                break;
            }
            n += 1u;
        }
    }
    offsets[c] = n;
}

var<workgroup> scratch: array<u32, 256>;

// The exclusive prefix sum of `v`, the four values of each of 256 invocations, in place; the
// total in `scratch[255]` after the call.
fn scan4(li: u32, v: ptr<function, array<u32, 4>>) {
    let own = (*v)[0] + (*v)[1] + (*v)[2] + (*v)[3];
    scratch[li] = own;
    workgroupBarrier();
    // inclusive scan of the 256 sums (Hillis and Steele)
    for (var s = 1u; s < 256u; s = s * 2u) {
        var add = 0u;
        if (li >= s) {
            add = scratch[li - s];
        }
        workgroupBarrier();
        scratch[li] = scratch[li] + add;
        workgroupBarrier();
    }
    var at = scratch[li] - own;
    for (var k = 0u; k < 4u; k++) {
        let x = (*v)[k];
        (*v)[k] = at;
        at += x;
    }
}

@compute @workgroup_size(256)
fn scan_blocks(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let first = wg.x * 1024u + li * 4u;
    var v: array<u32, 4>;
    for (var k = 0u; k < 4u; k++) {
        v[k] = 0u;
        if (first + k < CELLS) {
            v[k] = offsets[first + k];
        }
    }
    scan4(li, &v);
    for (var k = 0u; k < 4u; k++) {
        if (first + k < CELLS) {
            offsets[first + k] = v[k];
        }
    }
    if (li == 255u) {
        sums[wg.x] = scratch[255];
    }
}

@compute @workgroup_size(256)
fn scan_sums(@builtin(local_invocation_index) li: u32) {
    let blocks = (CELLS + 1023u) / 1024u;
    var v: array<u32, 4>;
    for (var k = 0u; k < 4u; k++) {
        v[k] = 0u;
        if (li * 4u + k < blocks) {
            v[k] = sums[li * 4u + k];
        }
    }
    scan4(li, &v);
    for (var k = 0u; k < 4u; k++) {
        if (li * 4u + k < blocks) {
            sums[li * 4u + k] = v[k];
        }
    }
    if (li == 255u) {
        sums[blocks] = scratch[255];
    }
}

// The gradient at texel p: central differences, one-sided at the brick's edge or beside a texel
// without a finite value; 0 where neither neighbour has one (as src/mc.rs).
fn gradient(p: vec3<u32>) -> vec3<f32> {
    let v = bitcast<f32>(bits_at(p));
    var g = vec3<f32>(0.0);
    for (var a = 0u; a < 3u; a++) {
        // the step along the axis, not written by a dynamic index (FXC cannot)
        let d = vec3<u32>(u32(a == 0u), u32(a == 1u), u32(a == 2u));
        var lo_ok = p[a] > 0u;
        var lo = 0.0;
        if (lo_ok) {
            let bits = bits_at(p - d);
            lo_ok = finite(bits);
            lo = bitcast<f32>(bits);
        }
        var hi_ok = p[a] + 1u < BRICK;
        var hi = 0.0;
        if (hi_ok) {
            let bits = bits_at(p + d);
            hi_ok = finite(bits);
            hi = bitcast<f32>(bits);
        }
        var ga = 0.0;
        if (lo_ok && hi_ok) {
            ga = (hi - lo) / 2.0;
        } else if (lo_ok) {
            ga = v - lo;
        } else if (hi_ok) {
            ga = hi - v;
        }
        g = g + vec3<f32>(d) * ga;
    }
    return g;
}

@compute @workgroup_size(64)
fn emit(@builtin(global_invocation_id) gid: vec3<u32>) {
    let c = gid.x;
    if (c >= CELLS) {
        return;
    }
    let cube = case_of(c);
    if (cube >= 256u) {
        return;
    }
    let p = cell_of(c);
    var at = sums[c / 1024u] + offsets[c];
    for (var n = 0u; n < ENTRIES; n++) {
        let e = table[cube * ENTRIES + n];
        if (e < 0) {
            break;
        }
        let ab = EDGES[u32(e)];
        let pa = p + CORNERS[ab.x];
        let pb = p + CORNERS[ab.y];
        let va = bitcast<f32>(bits_at(pa));
        let vb = bitcast<f32>(bits_at(pb));
        let t = (params.level - va) / (vb - va);
        let fa = vec3<f32>(pa);
        let fb = vec3<f32>(pb);
        let position = params.origin.xyz + params.origin.w * (fa + t * (fb - fa));
        let ga = gradient(pa);
        let gb = gradient(pb);
        let g = -(ga + t * (gb - ga));
        let length = sqrt(dot(g, g));
        var normal = vec3<f32>(0.0);
        if (length > 0.0) {
            normal = g / length;
        }
        for (var x = 0u; x < 3u; x++) {
            positions[at * 3u + x] = position[x];
            normals[at * 3u + x] = normal[x];
        }
        at += 1u;
    }
}

// A P1 field resampled into a brick (src/mesh/resample.rs): `measure` finds the box of sample
// points of each cell which may hold some and its tiles of at most 64 points (summed by the host
// into where each cell's tiles start); `cover` tests, per tile, its points in float32 with an
// error bound, keeping per point the least cell which holds it for certain and the least which
// float32 cannot decide; `finish` interpolates each point in its cell, or leaves it to the host
// where a cell float32 cannot decide comes before it. src/mesh/resample.rs puts TILE, the most
// points of a tile, before it.

const SIDE: u32 = 64u;
const TEXELS: u32 = 262144u;
// Shewchuk's bound on the error of orient3d's float evaluation, (7 + 56 eps) eps with eps the
// half unit in the last place of float32 (2^-24), four times over: margin for contracted
// multiply-adds.
const ERRBOUND: f32 = 1.6689300e-6;
// Past any error of products flushed to zero below the least normal float32.
const TINY: f32 = 1e-30;

struct Params {
    candidates: u32,
    // the tiles of all cells
    tiles: u32,
    // the first tile of the dispatch
    offset: u32,
    pad: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> vertices: array<f32>;
@group(0) @binding(2) var<storage, read> cells: array<vec4<u32>>;
@group(0) @binding(3) var<storage, read> orientation: array<i32>;
// per axis the coordinates of the samples, ascending
@group(0) @binding(4) var<storage, read> samples: array<f32>;
@group(0) @binding(5) var<storage, read> candidates: array<u32>;
// per sample: the least cell which holds it for certain
@group(0) @binding(6) var<storage, read_write> owner: array<atomic<u32>>;
// per sample: the least cell which float32 cannot decide for it
@group(0) @binding(7) var<storage, read_write> doubt: array<atomic<u32>>;
@group(0) @binding(8) var<storage, read> values: array<f32>;
@group(0) @binding(9) var<storage, read_write> texels: array<f32>;
// per sample: 1 where the host decides
@group(0) @binding(10) var<storage, read_write> state: array<u32>;
// per candidate: the cell, the first sample of its box along each axis and its samples along
// each axis (8 bits each, x lowest), 0
@group(0) @binding(11) var<storage, read_write> boxes: array<vec4<u32>>;
// per candidate: its tiles, then (summed by the host) its first tile; after the last the tiles
// of all
@group(0) @binding(12) var<storage, read_write> first_tile: array<u32>;

fn vertex(i: u32) -> vec3<f32> {
    return vec3<f32>(vertices[3u * i], vertices[3u * i + 1u], vertices[3u * i + 2u]);
}

// orient3d(a, b, c, d) as float32 has it (Shewchuk's formula, robust's sign) and a bound on its
// error: its sign is certain where its size is past the bound.
fn orient(a: vec3<f32>, b: vec3<f32>, c: vec3<f32>, d: vec3<f32>) -> vec2<f32> {
    let ad = a - d;
    let bd = b - d;
    let cd = c - d;
    let bdxcdy = bd.x * cd.y;
    let cdxbdy = cd.x * bd.y;
    let cdxady = cd.x * ad.y;
    let adxcdy = ad.x * cd.y;
    let adxbdy = ad.x * bd.y;
    let bdxady = bd.x * ad.y;
    let det = ad.z * (bdxcdy - cdxbdy) + bd.z * (cdxady - adxcdy) + cd.z * (adxbdy - bdxady);
    let permanent = (abs(bdxcdy) + abs(cdxbdy)) * abs(ad.z)
        + (abs(cdxady) + abs(adxcdy)) * abs(bd.z)
        + (abs(adxbdy) + abs(bdxady)) * abs(cd.z);
    return vec2<f32>(det, ERRBOUND * permanent + TINY);
}

const OUTSIDE: u32 = 0u;
const INSIDE: u32 = 1u;
const UNSURE: u32 = 2u;

// Whether the tetrahedron v of orientation o holds p: on the inner side of each face for
// certain, outside one for certain, or not certain (on or near a face).
fn place(cell_corners: array<vec3<f32>, 4>, o: i32, p: vec3<f32>) -> u32 {
    // indexed at run time: a variable, not a value
    var v = cell_corners;
    var unsure = false;
    for (var k = 0u; k < 4u; k++) {
        let r = orient(v[(k + 1u) % 4u], v[(k + 2u) % 4u], v[(k + 3u) % 4u], p);
        // the side of face k's plane that vertex k is on
        var inner = o;
        if (k % 2u == 1u) {
            inner = -o;
        }
        if (abs(r.x) <= r.y) {
            unsure = true;
        } else if ((r.x > 0.0) != (inner > 0)) {
            return OUTSIDE;
        }
    }
    if (unsure) {
        return UNSURE;
    }
    return INSIDE;
}

// The first sample along axis a at or past x.
fn first_at(a: u32, x: f32) -> u32 {
    var lo = 0u;
    var hi = SIDE;
    while (lo < hi) {
        let mid = (lo + hi) / 2u;
        if (samples[a * SIDE + mid] < x) {
            lo = mid + 1u;
        } else {
            hi = mid;
        }
    }
    return lo;
}

// The first sample along axis a past x.
fn first_past(a: u32, x: f32) -> u32 {
    var lo = 0u;
    var hi = SIDE;
    while (lo < hi) {
        let mid = (lo + hi) / 2u;
        if (samples[a * SIDE + mid] <= x) {
            lo = mid + 1u;
        } else {
            hi = mid;
        }
    }
    return lo;
}

// Whether every coordinate of `p` is finite, told by its bits (a compiler may assume a float
// is finite, and fold a test of its value away).
fn finite(p: vec3<f32>) -> bool {
    let exponent = vec3<u32>(0x7f800000u);
    return all((bitcast<vec3<u32>>(p) & exponent) != exponent);
}

fn corners(cell: vec4<u32>) -> array<vec3<f32>, 4> {
    return array<vec3<f32>, 4>(vertex(cell.x), vertex(cell.y), vertex(cell.z), vertex(cell.w));
}

// The three bytes of `b`, lowest first.
fn bytes3(b: u32) -> vec3<u32> {
    return vec3<u32>(b & 255u, (b >> 8u) & 255u, b >> 16u);
}

@compute @workgroup_size(64)
fn measure(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = flat(gid, nwg);
    if (i >= params.candidates) {
        return;
    }
    let c = candidates[i];
    let v = corners(cells[c]);
    let lo = min(min(v[0], v[1]), min(v[2], v[3]));
    let hi = max(max(v[0], v[1]), max(v[2], v[3]));
    // a cell with a coordinate not finite has an empty box, whatever min and max make of it
    let whole = finite(v[0]) && finite(v[1]) && finite(v[2]) && finite(v[3]);
    let start = select(vec3<u32>(0u), vec3<u32>(first_at(0u, lo.x), first_at(1u, lo.y), first_at(2u, lo.z)), whole);
    // never an end before the start (the size would wrap)
    let past = max(vec3<u32>(first_past(0u, hi.x), first_past(1u, hi.y), first_past(2u, hi.z)), start);
    let size = select(vec3<u32>(0u), past - start, whole);
    boxes[i] = vec4<u32>(c, start.x | (start.y << 8u) | (start.z << 16u), size.x | (size.y << 8u) | (size.z << 16u), 0u);
    // a cell without volume holds no point
    let tiles = (size.x * size.y * size.z + TILE - 1u) / TILE;
    first_tile[i] = select(tiles, 0u, orientation[c] == 0);
}

@compute @workgroup_size(64)
fn cover(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let t = params.offset + flat(gid, nwg);
    if (t >= params.tiles) {
        return;
    }
    // the candidate of tile t: the last whose first tile is at most t (one with tiles, as
    // those without share their first tile with the next)
    var lo = 0u;
    var hi = params.candidates;
    while (hi - lo > 1u) {
        let mid = (lo + hi) / 2u;
        if (first_tile[mid] <= t) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let b = boxes[lo];
    let c = b.x;
    let o = orientation[c];
    let v = corners(cells[c]);
    let start = bytes3(b.y);
    let size = bytes3(b.z);
    let begin = (t - first_tile[lo]) * TILE;
    let end = min(begin + TILE, size.x * size.y * size.z);
    for (var i = begin; i < end; i++) {
        let x = start.x + i % size.x;
        let y = start.y + i / size.x % size.y;
        let z = start.z + i / (size.x * size.y);
        let p = vec3<f32>(samples[x], samples[SIDE + y], samples[2u * SIDE + z]);
        let s = x + SIDE * (y + SIDE * z);
        let r = place(v, o, p);
        if (r == INSIDE) {
            atomicMin(&owner[s], c);
        } else if (r == UNSURE) {
            atomicMin(&doubt[s], c);
        }
    }
}

@compute @workgroup_size(64)
fn finish(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let s = flat(gid, nwg);
    if (s >= TEXELS) {
        return;
    }
    let c = atomicLoad(&owner[s]);
    if (atomicLoad(&doubt[s]) < c) {
        state[s] = 1u;
        texels[s] = nan();
        return;
    }
    state[s] = 0u;
    if (c == NONE) {
        texels[s] = nan();
        return;
    }
    let p = vec3<f32>(samples[s % SIDE], samples[SIDE + s / SIDE % SIDE], samples[2u * SIDE + s / (SIDE * SIDE)]);
    let cell = cells[c];
    var v = corners(cell);
    // the weight of vertex k: the volume of the cell with p for it, by the determinant of the
    // opposite face with p, signed alike for the four (their ratios are the weights)
    var sum = 0.0;
    var total = 0.0;
    var missing = false;
    for (var k = 0u; k < 4u; k++) {
        var w = orient(v[(k + 1u) % 4u], v[(k + 2u) % 4u], v[(k + 3u) % 4u], p).x;
        if (k % 2u == 1u) {
            w = -w;
        }
        let value = values[corner(cell, k)];
        // a vertex without a value (NaN or infinite) leaves the point without one (said, not
        // left to the arithmetic of NaN and infinity, which WGSL need not keep)
        missing = missing || is_missing(value);
        total += w;
        sum += w * value;
    }
    if (missing) {
        texels[s] = nan();
    } else {
        texels[s] = sum / total;
    }
}

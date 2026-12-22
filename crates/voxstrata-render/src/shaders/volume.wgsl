// Ray marching a multiscale volume through its page table into the brick atlas.
//
// Each sample picks the level whose voxel is about one pixel at its distance, looks the brick up
// in the page table, and falls back to the coarser levels while it is missing; the missing bricks
// are marked in the feedback buffer so the host loads them (ray-guided residency). Bricks whose value
// range is transparent are skipped whole. A clip keeps the part of the grid on one side of a
// plane. The depth written is that of the first opacity along the ray (where the composited
// alpha reaches FIRST_OPACITY, or the peak of a maximum intensity projection), so that lines
// and surfaces drawn later in the view are hidden behind the opaque parts of the cloud.

struct Uniforms {
    inv_view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    // xyz: lower corner of the volume, w: edge of a level-0 voxel
    origin: vec4<f32>,
    // xyz: level-0 voxels, w: levels
    dims: vec4<u32>,
    // xyz: slots per atlas axis, w: pages
    atlas: vec4<u32>,
    // x, y: value range, z: density, w: pixels per world unit at distance 1
    params: vec4<f32>,
    // x, y: opacity ramp (normalized), z: step in voxels, w: colormap row
    shading: vec4<f32>,
    // x: levels added to the one whose voxel is a pixel (the host raises it when the bricks a view
    // needs outgrow the atlas); y: 0 composite, 1 maximum intensity projection; z: 1 perspective,
    // 0 orthographic (a voxel's size on screen does not depend on its distance); w: 1 clipped
    lod: vec4<f32>,
    // x: 1 log, 0 linear (params.xy the values of the ends of the colour map); y: the value
    // offset; z: 1 / the value scale (a texel holds (value - offset) * scale, in half floats);
    // w: the finest level held at the time shown
    scale: vec4<f32>,
    // the half-space a clip keeps: m . p <= c as (m, c)
    clip: vec4<f32>,
    view_proj: mat4x4<f32>,
    // a range of no width (x 1): lo's texel (y) and a half float's step there (z); w 1: the
    // values are categories, each voxel's own read and never a blend of two
    flat: vec4<f32>,
    // per level: bricks per axis (xyz) and the first page (w)
    levels: array<vec4<u32>, 16>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var atlas: texture_3d<f32>;
@group(0) @binding(2) var linear_clamp: sampler;
@group(0) @binding(3) var colormaps: texture_2d<f32>;
@group(0) @binding(4) var<storage, read> pages: array<u32>;
@group(0) @binding(5) var<storage, read> ranges: array<vec2<f32>>;
@group(0) @binding(6) var<storage, read_write> feedback: array<atomic<u32>>;
// per atlas slot, the guide through the missing values of its brick, four bits a block of
// BLOCK^3 texels. GUIDE_NECK or GUIDE_VALUE where a texel of the block or next to it has a
// value (GUIDE_NECK where two voxels which touch only along an edge are within two texels of
// the block). Else one more than the number of texels around the block within which no texel
// has a value.
@group(0) @binding(7) var<storage, read> guide: array<u32>;

const CORE: f32 = 62.0;
const BRICK: f32 = 64.0;
const COLORMAP_ROWS: f32 = 6.0;
// texels per axis of a block of a brick, and blocks per axis of a brick
const BLOCK: f32 = 2.0;
const BLOCKS: u32 = 32u;
const GUIDE_NECK: u32 = 0u;
const GUIDE_VALUE: u32 = 1u;
// feedback bits per page
const MISSING: u32 = 1u;
const USED: u32 = 2u;
// the composited alpha whose depth the volume writes
const FIRST_OPACITY: f32 = 0.05;
// the valid weight where a field with missing values ends: a hair under half, so that voxels
// which touch only along an edge are joined by a neck a fifth of a voxel wide, which no ray
// slips through, and not parted by a gap of no width (the edge lies a hundredth of a voxel out)
const EDGE: f32 = 0.49;
// how far inside its edge such a field fades in, in voxels
const EDGE_FADE: f32 = 0.5;
// the most a ray steps, in voxels, where values are missing, whatever its step elsewhere: a wall
// one voxel thick is met at every step
const PART_STEP: f32 = 1.0;
// and the most it steps near a neck, which is found by a place in its cell
const EDGE_STEP: f32 = 0.5;
// the same among voxels which touch only along an edge: the neck between them is met
const NECK_STEP: f32 = 0.125;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

struct FragmentOut {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// `colour` at the depth of point `p`, or at the far plane where the ray found no opacity.
fn fragment(colour: vec4<f32>, p: vec3<f32>, opaque: bool) -> FragmentOut {
    var out: FragmentOut;
    out.colour = colour;
    out.depth = 1.0;
    if opaque {
        let clip = u.view_proj * vec4<f32>(p, 1.0);
        out.depth = clamp(clip.z / clip.w, 0.0, 1.0);
    }
    return out;
}

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VertexOut {
    // one triangle covering the view
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    var out: VertexOut;
    out.position = vec4<f32>(xy, 0.0, 1.0);
    out.ndc = xy;
    return out;
}

// The place of value `v` in the colour map, as `Scale::map` puts it: on a range of no width,
// linear or log, 0, 0.5 or 1 below, at or above it. A log scale puts a value not above 0 at -1.
fn place(v: f32) -> f32 {
    let log_scale = u.scale.x > 0.5;
    if log_scale && v <= 0.0 {
        return -1.0;
    }
    if u.params.y == u.params.x {
        return select(select(0.5, 0.0, v < u.params.x), 1.0, v > u.params.x);
    }
    if log_scale {
        return log(v / u.params.x) / log(u.params.y / u.params.x);
    }
    return (v - u.params.x) / (u.params.y - u.params.x);
}

// The place of a stored texel: on a range of no width, 0, 0.5 or 1 where it lies below lo's
// texel, at it (within a half float's step) or above it, as `Scale::map` puts a value below,
// at or above lo; else the place of its value.
fn place_stored(stored: f32) -> f32 {
    if u.flat.x > 0.5 {
        let d = stored - u.flat.y;
        if abs(d) <= u.flat.z {
            return 0.5;
        }
        return select(0.0, 1.0, d > 0.0);
    }
    return place(stored * u.scale.z + u.scale.y);
}

// The colour of place `t` (clamped): entry k of a row at k / 255, between the texel centres.
fn colour(t: f32, row: f32) -> vec3<f32> {
    let x = (0.5 + 255.0 * clamp(t, 0.0, 1.0)) / 256.0;
    return textureSampleLevel(colormaps, linear_clamp, vec2<f32>(x, row), 0.0).rgb;
}

// Whether `x` is NaN, by its bits: WGSL lets a compiler assume no float is NaN, so `x != x`
// may be folded away.
fn is_nan(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u;
}

fn level_size(level: u32) -> f32 {
    return u.origin.w * f32(1u << level);
}

// The page of the brick holding `p` at `level`, or a value >= pages when outside the grid.
fn page_of(p: vec3<f32>, level: u32) -> u32 {
    let v = (p - u.origin.xyz) / level_size(level);
    let b = vec3<i32>(floor(v / CORE));
    let n = vec3<i32>(u.levels[level].xyz);
    if any(b < vec3<i32>(0)) || any(b >= n) {
        return 0xffffffffu;
    }
    let bu = vec3<u32>(b);
    return u.levels[level].w + bu.x + u.levels[level].x * (bu.y + u.levels[level].y * bu.z);
}

// Distance along the ray from `p` to the exit of the brick holding it at `level`.
fn brick_exit(p: vec3<f32>, rd: vec3<f32>, level: u32) -> f32 {
    let size = level_size(level) * CORE;
    let lo = u.origin.xyz + floor((p - u.origin.xyz) / size) * size;
    let hi = lo + size;
    let inv = 1.0 / rd;
    let t = max((lo - p) * inv, (hi - p) * inv);
    return min(t.x, min(t.y, t.z));
}

// The field at a place among texels where some have no value (NaN).
struct Mixed {
    // the mix of the texels which have a value, weighed again
    value: f32,
    // the weight those texels hold (0 to 1): the trilinear one, and no less than a neck holds
    weight: f32,
    // how that weight rises along each axis, per texel
    slope: vec3<f32>,
    // whether two of the texels with a value touch only along an edge: of the four around a
    // face of the cell just two across from each other have one, and the field has a neck
    // between them
    neck: bool,
};

// The eight texels around a place, the four lower in z and the four upper, x fastest.
struct Cell {
    lo: vec4<f32>,
    hi: vec4<f32>,
};

// The texels around atlas texel `texel` (texel units), as they are stored.
fn cell_at(texel: vec3<f32>) -> Cell {
    let top = vec3<i32>(textureDimensions(atlas)) - 1;
    let i0 = vec3<i32>(floor(texel - 0.5));
    let a = clamp(i0, vec3<i32>(0), top);
    let b = clamp(i0 + 1, vec3<i32>(0), top);
    return Cell(
        vec4<f32>(
            textureLoad(atlas, vec3<i32>(a.x, a.y, a.z), 0).r,
            textureLoad(atlas, vec3<i32>(b.x, a.y, a.z), 0).r,
            textureLoad(atlas, vec3<i32>(a.x, b.y, a.z), 0).r,
            textureLoad(atlas, vec3<i32>(b.x, b.y, a.z), 0).r,
        ),
        vec4<f32>(
            textureLoad(atlas, vec3<i32>(a.x, a.y, b.z), 0).r,
            textureLoad(atlas, vec3<i32>(b.x, a.y, b.z), 0).r,
            textureLoad(atlas, vec3<i32>(a.x, b.y, b.z), 0).r,
            textureLoad(atlas, vec3<i32>(b.x, b.y, b.z), 0).r,
        ),
    );
}

// 1 for each of `v` which is a value, 0 for each NaN (by its bits, as `is_nan`).
fn has_value(v: vec4<f32>) -> vec4<f32> {
    let nan = (bitcast<vec4<u32>>(v) & vec4<u32>(0x7fffffffu)) > vec4<u32>(0x7f800000u);
    return select(vec4<f32>(1.0), vec4<f32>(0.0), nan);
}

// For the faces of a cell across z, y and x, the lower ones and the upper ones: the texels
// with a value (`lo`, `hi`: 1 each) across one diagonal of the face less those across the
// other, 2 or -2 at a neck, where just two across a diagonal have one.
struct Faces {
    lower: vec3<f32>,
    upper: vec3<f32>,
};

fn faces_of(lo: vec4<f32>, hi: vec4<f32>) -> Faces {
    return Faces(
        vec3<f32>(lo.x + lo.w - lo.y - lo.z, lo.x + hi.y - lo.y - hi.x, lo.x + hi.z - lo.z - hi.x),
        vec3<f32>(hi.x + hi.w - hi.y - hi.z, lo.z + hi.w - lo.w - hi.z, lo.y + hi.w - lo.w - hi.y),
    );
}

// Whether a cell has a neck.
fn has_neck(faces: Faces) -> bool {
    return any(abs(faces.lower) > vec3<f32>(1.5)) || any(abs(faces.upper) > vec3<f32>(1.5));
}

// The weight the necks of a cell hold at `w` in it (0 to 1 along each axis). The two voxels of
// a neck, which touch along an edge, are joined along the whole of it: in the half of the cell
// on the side of the neck's face the weight is the one the two hold in that face, whatever the
// texels of the face across hold. (The weight of all eight falls off towards a face across
// with fewer values, and three voxels which meet at a corner, each touching the other two
// along an edge, would leave a hole around it.)
fn neck_weight(faces: Faces, w: vec3<f32>) -> f32 {
    // per face across z, y and x: the weight the two texels across its first diagonal hold
    let u = w.xxy;
    let v = w.yzz;
    let first = 1.0 - u - v + 2.0 * u * v;
    let near = select(faces.upper, faces.lower, w.zyx < vec3<f32>(0.5));
    let held = select(vec3<f32>(0.0), 0.5 + sign(near) * (first - 0.5), abs(near) > vec3<f32>(1.5));
    return max(held.x, max(held.y, held.z));
}

// The weight the texels with a value hold at atlas texel `texel`: the trilinear one, and no
// less than a neck holds there.
fn weight_at(texel: vec3<f32>) -> f32 {
    let cell = cell_at(texel);
    let lo = has_value(cell.lo);
    let hi = has_value(cell.hi);
    let w = fract(texel - 0.5);
    let h = mix(vec4<f32>(lo.xz, hi.xz), vec4<f32>(lo.yw, hi.yw), w.x);
    let hy = mix(h.xz, h.yw, w.y);
    var weight = mix(hy.x, hy.y, w.z);
    let faces = faces_of(lo, hi);
    if has_neck(faces) {
        weight = max(weight, neck_weight(faces, w));
    }
    return weight;
}

// The field at atlas texel `texel` (texel units) by its eight texels themselves, those with no
// value (NaN) left out. The field ends where the texels with a value hold half the weight: the
// edge of a field with missing values (a mesh's, a lumen's) lies halfway between a voxel with
// a value and one without, not a voxel in from it. (A NaN is not returned: WGSL lets a compiler
// assume there is none.)
fn mix_at(texel: vec3<f32>) -> Mixed {
    let cell = cell_at(texel);
    let lo = has_value(cell.lo);
    let hi = has_value(cell.hi);
    var out = Mixed(0.0, 0.0, vec3<f32>(0.0), false);
    if dot(lo + hi, vec4<f32>(1.0)) == 0.0 {
        return out;
    }
    let v_lo = select(vec4<f32>(0.0), cell.lo, lo > vec4<f32>(0.5));
    let v_hi = select(vec4<f32>(0.0), cell.hi, hi > vec4<f32>(0.5));
    let w = fract(texel - 0.5);
    // along x, then y, then z
    let h = mix(vec4<f32>(lo.xz, hi.xz), vec4<f32>(lo.yw, hi.yw), w.x);
    let v = mix(vec4<f32>(v_lo.xz, v_hi.xz), vec4<f32>(v_lo.yw, v_hi.yw), w.x);
    let dx = vec4<f32>(lo.yw, hi.yw) - vec4<f32>(lo.xz, hi.xz);
    let hy = mix(h.xz, h.yw, w.y);
    let vy = mix(v.xz, v.yw, w.y);
    let dxy = mix(dx.xz, dx.yw, w.y);
    let weight = mix(hy.x, hy.y, w.z);
    out.slope = vec3<f32>(mix(dxy.x, dxy.y, w.z), mix(h.y - h.x, h.w - h.z, w.z), hy.y - hy.x);
    out.value = mix(vy.x, vy.y, w.z) / max(weight, 1e-6);
    if u.flat.w > 0.5 {
        out.value = nearest_value(cell, lo, hi, w);
    }
    let faces = faces_of(lo, hi);
    out.neck = has_neck(faces);
    out.weight = weight;
    if out.neck {
        out.weight = max(weight, neck_weight(faces, w));
    }
    return out;
}

// Of the eight texels of `cell` (`lo`, `hi`: 1 where one has a value), the value of the one
// with a value nearest `w` (0 to 1 along each axis in the cell): categories read as they are.
fn nearest_value(cell: Cell, lo: vec4<f32>, hi: vec4<f32>, w: vec3<f32>) -> f32 {
    var best = -1.0;
    var value = 0.0;
    for (var i = 0u; i < 8u; i = i + 1u) {
        let x = f32(i & 1u);
        let y = f32((i >> 1u) & 1u);
        let z = f32(i >> 2u);
        let weight = mix(1.0 - w.x, w.x, x) * mix(1.0 - w.y, w.y, y) * mix(1.0 - w.z, w.z, z);
        let k = i & 3u;
        let has = select(lo[k], hi[k], i >= 4u);
        let v = select(cell.lo[k], cell.hi[k], i >= 4u);
        if has > 0.5 && weight > best {
            best = weight;
            value = v;
        }
    }
    return value;
}

// The guide of the block holding `cell` (texels from the corner of the brick in atlas slot
// `slot`).
fn guide_at(slot: u32, cell: vec3<f32>) -> u32 {
    let b = vec3<u32>(cell / BLOCK);
    let n = b.x + BLOCKS * (b.y + BLOCKS * b.z);
    let word = guide[slot * (BLOCKS * BLOCKS * BLOCKS / 8u) + (n >> 3u)];
    return (word >> ((n & 7u) * 4u)) & 15u;
}

// How far along `rd` the block holding `cell` ends, in texels.
fn block_exit(cell: vec3<f32>, rd: vec3<f32>) -> f32 {
    let lo = floor(cell / BLOCK) * BLOCK;
    let inv = 1.0 / rd;
    let t = max((lo - cell) * inv, (lo + BLOCK - cell) * inv);
    return min(t.x, min(t.y, t.z));
}

// How far the field `here` reaches to the side of a ray along `rd`, of EDGE_FADE, going by how
// its valid weight falls off across the ray there: 1 and more where the ray is clear of the edge
// of missing values.
fn clearance(here: Mixed, rd: vec3<f32>) -> f32 {
    if here.weight >= 0.999 {
        return 1.0;
    }
    let off = here.slope - rd * dot(here.slope, rd);
    return (here.weight - EDGE) / (EDGE_FADE * max(length(off), 1e-6));
}

// How much a ray along `rd` is covered by the field, 0 to 1, by the atlas texel `texel` where it
// was the deepest inside the edge of missing values without being clear of it. The ray's
// neighbour EDGE_FADE to the side where the field falls off is looked at, three voxels before
// and behind the place (first where it would meet the same weight, were the edge flat there): where
// it is in the field too the ray is not at the rim of what is seen and is covered in full, as a
// ray which crosses a wall one voxel thick is, askew or between two voxels of it which touch
// along an edge. Where the neighbour misses, the ray grazes the rim and is covered as far as
// the field reaches towards the neighbour, smooth inside the edge and never past it. (Once a
// ray, after its march, and from the texel alone: looked at within the march, or with more
// kept from it, every ray pays for it.)
fn rim_cover(texel: vec3<f32>, rd: vec3<f32>) -> f32 {
    let here = mix_at(texel);
    let along = dot(here.slope, rd);
    let off = here.slope - rd * along;
    let steep = max(length(off), 1e-6);
    // the texels of the place's brick, apron and all, which a place can be mixed from
    let brick = vec3<u32>(texel / BRICK);
    let lo = vec3<f32>(brick) * BRICK + 0.5;
    let hi = lo + (BRICK - 1.0 - 1e-3);
    let beside = texel - EDGE_FADE * off / steep;
    let slot = brick.x + u.atlas.x * (brick.y + u.atlas.y * brick.z);
    let necks = guide_at(slot, clamp(beside, lo, hi) - (lo - 0.5)) == GUIDE_NECK;
    let level = clamp(EDGE_FADE * steep * along / max(along * along, 1e-6), -2.0, 2.0);
    var most = 0.0;
    // then from beside the place a voxel behind it NECK_STEP apart and two more half a voxel
    // apart (the next voxel of a stair seen from above lies there), and as far before it
    for (var i = 0u; i < 26u; i = i + 1u) {
        var d = level;
        if i > 21u {
            d = -1.0 - f32(i - 21u) * 0.5;
        } else if i > 13u {
            d = -f32(i - 13u) * NECK_STEP;
        } else if i > 9u {
            d = 1.0 + f32(i - 9u) * 0.5;
        } else if i > 0u {
            d = f32(i - 1u) * NECK_STEP;
        }
        // (half a voxel apart throughout where no neck is near: nothing as thin is there)
        if !necks && i > 0u && fract(abs(d) * 2.0) > 0.0 {
            continue;
        }
        let weight = weight_at(clamp(beside + rd * d, lo, hi));
        if weight >= EDGE {
            return 1.0;
        }
        most = max(most, weight);
    }
    return clamp((here.weight - EDGE) / max(here.weight - most, 1e-6), 0.0, 1.0);
}

// What a ray gathered so far.
struct Ray {
    // the colour composited, premultiplied
    acc: vec4<f32>,
    // the largest place met (maximum intensity projection) and where
    peak: f32,
    t_peak: f32,
    // how far the field covers the ray. 1 once it met a place the field covers in full: one
    // where no value is missing, or one clear of the edge of missing values. Before, as far as
    // the brinks of the runs of places in the field which have ended cover it (0: none has)
    cover: f32,
    // where the composited alpha reached FIRST_OPACITY (-1: nowhere yet)
    t_first: f32,
    // once opaque the ray goes on to here, a voxel further, until it is fully covered (to know
    // whether it only grazed the edge of missing values, or crossed it)
    t_reach: f32,
};

// Whether the ray is done at `t`: opaque, and fully covered or past its reach.
fn done(ray: Ray, t: f32) -> bool {
    return ray.acc.a > 0.99 && (ray.cover >= 1.0 || t >= ray.t_reach);
}

// The stored value `stored` met at `t` taken into the ray: `k` its optical depth at full
// opacity, `size` the edge of a voxel of its level.
fn take(ray: ptr<function, Ray>, stored: f32, t: f32, k: f32, size: f32, ramp: f32, row: f32) {
    let norm = clamp(place_stored(stored), 0.0, 1.0);
    if u.lod.y > 0.5 {
        if norm > (*ray).peak {
            (*ray).peak = norm;
            (*ray).t_peak = t;
        }
        return;
    }
    let opacity = clamp((norm - u.shading.x) * ramp, 0.0, 1.0);
    if opacity <= 0.0 {
        return;
    }
    let alpha = 1.0 - exp(-k * opacity);
    let acc = (*ray).acc;
    (*ray).acc = vec4<f32>(acc.rgb + (1.0 - acc.a) * alpha * colour(norm, row), acc.a + (1.0 - acc.a) * alpha);
    if (*ray).t_first < 0.0 && (*ray).acc.a >= FIRST_OPACITY {
        (*ray).t_first = t;
    }
    if (*ray).t_reach < 0.0 && (*ray).acc.a > 0.99 {
        (*ray).t_reach = t + size;
    }
}

// The field `here` at `texel`, met at `t` by a ray along `rd` where values are missing: nothing
// outside the field; inside it the value is taken, and until the ray is covered in full the
// place is kept as its brink (`brink`: the texel, and its clearance in w) where it is clearer of
// the edge than any before.
fn meet(
    ray: ptr<function, Ray>,
    brink: ptr<function, vec4<f32>>,
    here: Mixed,
    texel: vec3<f32>,
    rd: vec3<f32>,
    t: f32,
    k: f32,
    size: f32,
    ramp: f32,
    row: f32,
) {
    if here.weight < EDGE {
        return;
    }
    if (*ray).cover < 1.0 {
        let clear = clearance(here, rd);
        if clear >= 1.0 {
            (*ray).cover = 1.0;
        } else if clear > (*brink).w {
            *brink = vec4<f32>(texel, clear);
        }
    }
    take(ray, here.value, t, k, size, ramp, row);
}

fn hash(p: vec2<f32>) -> f32 {
    // interleaved gradient noise: jitters the first sample per pixel
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_main(in: VertexOut) -> FragmentOut {
    let near = u.inv_view_proj * vec4<f32>(in.ndc, 0.0, 1.0);
    let far = u.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let ro = near.xyz / near.w;
    let rd = normalize(far.xyz / far.w - ro);

    let lo = u.origin.xyz;
    let hi = lo + vec3<f32>(u.dims.xyz) * u.origin.w;
    let inv = 1.0 / rd;
    let ta = (lo - ro) * inv;
    let tb = (hi - ro) * inv;
    var t_in = max(max(min(ta.x, tb.x), min(ta.y, tb.y)), min(ta.z, tb.z));
    var t_out = min(min(max(ta.x, tb.x), max(ta.y, tb.y)), max(ta.z, tb.z));
    if u.lod.w > 0.5 {
        // the part of the ray in the kept half-space
        let along = dot(u.clip.xyz, rd);
        let room = u.clip.w - dot(u.clip.xyz, ro);
        if abs(along) < 1e-30 {
            if room < 0.0 {
                t_out = t_in;
            }
        } else if along > 0.0 {
            t_out = min(t_out, room / along);
        } else {
            t_in = max(t_in, room / along);
        }
    }
    if t_out <= max(t_in, 0.0) {
        return fragment(vec4<f32>(0.0), ro, false);
    }

    let levels = u.dims.w;
    let ramp = 1.0 / max(u.shading.y - u.shading.x, 1e-6);
    let row = (u.shading.w + 0.5) / COLORMAP_ROWS;
    let n = u.atlas.xyz;
    let inv_atlas = 1.0 / (vec3<f32>(n) * BRICK);
    let mip = u.lod.y > 0.5;
    var ray = Ray(vec4<f32>(0.0), -1.0, 0.0, 0.0, -1.0, -1.0);
    // where the ray was the deepest inside the edge of missing values (w: -1 nowhere)
    var brink = vec4<f32>(0.0, 0.0, 0.0, -1.0);
    // whether the run of places in the field which the brink is of has ended
    var ended = false;
    // the parts a sample is read in where values are missing: PART_STEP long or less, and
    // near a neck EDGE_STEP long or less, with the pieces of such a part in a neck NECK_STEP
    // long or less. (The guide tells of a neck within two texels: with longer steps every part
    // is read as near one.)
    let narrow_parts = u32(clamp(ceil(u.shading.z / EDGE_STEP - 1e-3), 1.0, 8.0));
    let pieces = u32(clamp(ceil(u.shading.z / (f32(narrow_parts) * NECK_STEP) - 1e-3), 1.0, 4.0));
    let wide = select(narrow_parts, u32(ceil(u.shading.z / PART_STEP - 1e-3)), u.shading.z <= 2.0);
    let t_start = max(t_in, 0.0);
    // how far the ray has been read where values are missing, or is known to meet none
    var cleared = t_start;
    let jitter = hash(in.position.xy);
    var t = t_start;
    // brick by brick: the level is chosen where the ray enters a brick, and again where a run
    // of places in the field ends inside one (the march leaves the brick there and comes back
    // here mid-brick)
    for (var b = 0u; b < 1024u; b = b + 1u) {
        // where a run of places in the field ends, and where the ray does, it is covered as the
        // run's brink is, and no less than by a run before: a rim grazed in front of a wall
        // does not tell how far the wall covers the ray. (Here, between two bricks, and not
        // within the march: there every ray would pay for it.)
        let over = t >= t_out || done(ray, t);
        if (ended || over) && ray.cover < 1.0 && brink.w >= 0.0 {
            ray.cover = max(ray.cover, rim_cover(brink.xyz, rd));
            brink.w = -1.0;
        }
        ended = false;
        if over {
            break;
        }
        let p = ro + rd * t;
        let distance = select(1.0, max(length(p - u.eye.xyz), 1e-3), u.lod.z > 0.5);
        // the level whose voxel is about one pixel here
        // no finer than the finest level held at this time (scale.w)
        let ideal = max(log2(distance / (u.origin.w * u.params.w)) + u.lod.x, u.scale.w);
        let want = u32(clamp(ceil(ideal), 0.0, f32(levels - 1u)));
        // the finest resident level from the wanted one up
        var level = want;
        var slot = 0u;
        var page = 0xffffffffu;
        var found = false;
        loop {
            page = page_of(p, level);
            if page < u.atlas.w && pages[page] != 0u {
                slot = pages[page] - 1u;
                found = true;
                break;
            }
            if level + 1u >= levels {
                break;
            }
            level = level + 1u;
        }
        // the brick's largest stored texel, placed as its texels are
        let visible = found && place_stored(ranges[page].y) >= u.shading.x;
        if found {
            atomicOr(&feedback[page], USED);
        }
        // the next finer level is asked for, one level a round: the stand-in's value range tells
        // whether anything below it is visible before its children are loaded
        var missing = 0xffffffffu;
        if !found {
            missing = page_of(p, levels - 1u);
        } else if visible && level > want {
            missing = page_of(p, level - 1u);
        }
        if missing < u.atlas.w {
            atomicOr(&feedback[missing], MISSING);
        }
        let size = level_size(level);
        // to the exit of the wanted brick (a little past it, so the next brick is the one
        // entered): a coarser stand-in covers only that brick, and the rays ask for every brick
        // they cross
        let t_exit = min(t + brick_exit(p, rd, want) + size * 1e-3, t_out);
        if !visible {
            // nothing resident here, or nothing visible: on to the next brick
            t = t_exit;
            continue;
        }
        // texel = p / size + base, in the brick's slot of the atlas
        let inv_size = 1.0 / size;
        let brick = floor((p - u.origin.xyz) * inv_size / CORE);
        let s = vec3<f32>(f32(slot % n.x), f32((slot / n.x) % n.y), f32(slot / (n.x * n.y)));
        let base = s * BRICK + 1.0 - brick * CORE - u.origin.xyz * inv_size;
        let step = size * u.shading.z;
        // samples on a lattice of the level's step, jittered per pixel
        var ts = (floor(t / step) + jitter) * step;
        if ts < t {
            ts = ts + step;
        }
        let k = u.params.z * step / u.origin.w;
        loop {
            if ts >= t_exit || done(ray, ts) {
                break;
            }
            let texel = (ro + rd * ts) * inv_size + base;
            var stored: f32;
            if u.flat.w > 0.5 {
                // categories: the voxel's own value (a blend of two is a third, false state)
                stored = textureLoad(atlas, vec3<i32>(floor(texel)), 0).r;
            } else {
                stored = textureSampleLevel(atlas, linear_clamp, texel * inv_atlas, 0.0).r;
            }
            if !is_nan(stored) {
                // every voxel mixed here has a value
                ray.cover = 1.0;
                take(&ray, stored, ts, k, size, ramp, row);
            } else {
                // the stretch around the sample where no place is mixed from a value: to the
                // end of the sample's block, and as far as no texel around the block has one
                var free = vec2<f32>(ts);
                let cell = texel - s * BRICK;
                let told = guide_at(slot, cell);
                if told > GUIDE_VALUE {
                    // (a place this far from one in the block is mixed from no value either)
                    let around = f32(told) - 2.0;
                    free = vec2<f32>(
                        ts - around * size,
                        min(ts + max(block_exit(cell, rd), around) * size, t_exit),
                    );
                }
                // the parts, and the pieces of a part: finer where a neck is near
                let parts = select(wide, narrow_parts, told == GUIDE_NECK);
                let fine = select(1u, pieces, told == GUIDE_NECK);
                let first = max(cleared, ts - 0.5 * step);
                let last = ts + 0.5 * step;
                // the rest of the sample is read in parts over its step, each from its voxels
                // with a value, where they hold the field (nothing is, of a sample which lies
                // in the stretch whole)
                if first < free.x || last > free.y {
                    // (in pieces, `fine` to a part: a part is read as one, or piece by piece)
                    let piece = step / f32(parts * fine);
                    var j = 0u;
                    var narrow = false;
                    loop {
                        if j >= parts * fine {
                            break;
                        }
                        let n = select(fine, 1u, narrow);
                        let reach = f32(n) * piece;
                        let tp = ts - 0.5 * step + f32(j) * piece + 0.5 * reach;
                        let at = (ro + rd * tp) * inv_size + base;
                        // (a place outside the brick's texels, apron and all, cannot be mixed)
                        let in_slot = at - s * BRICK;
                        let read = tp >= t_start && tp < t_out && tp + 0.5 * reach > cleared && (tp < free.x || tp >= free.y) && all(in_slot >= vec3<f32>(0.5)) && all(in_slot < vec3<f32>(BRICK - 0.5));
                        if read {
                            let here = mix_at(at);
                            // a part in a neck which the ray is not clear in is read again,
                            // piece by piece
                            if !narrow && fine > 1u && here.neck && (here.weight < EDGE || clearance(here, rd) < 1.0) {
                                narrow = true;
                                continue;
                            }
                            // a place outside the field ends the run the brink is of: the
                            // march is left for the brink to be looked at, and taken up
                            // behind this place
                            if here.weight < EDGE && brink.w >= 0.0 && ray.cover < 1.0 {
                                ended = true;
                                cleared = tp + 0.5 * reach;
                                break;
                            }
                            meet(&ray, &brink, here, at, rd, tp, k * f32(n) / f32(parts * fine), size, ramp, row);
                        }
                        j = j + n;
                        narrow = narrow && j % fine != 0u;
                    }
                }
                if !ended {
                    // (so does a block no place of which is mixed from a value)
                    ended = told > GUIDE_VALUE && brink.w >= 0.0 && ray.cover < 1.0;
                    cleared = max(cleared, max(last, free.y));
                }
                if ended {
                    // (taken up with this sample: what is read of it is not read again)
                    t = max(t, ts - 0.5 * step);
                    break;
                }
                // on with the last sample which starts in the stretch, read from its end
                ts = ts + max(floor((free.y - ts) / step + 0.5), 1.0) * step;
                continue;
            }
            ts = ts + step;
        }
        if !ended {
            t = t_exit;
        }
    }
    let cover = ray.cover;
    if mip {
        if ray.peak < 0.0 {
            return fragment(vec4<f32>(0.0), ro, false);
        }
        // opaque where the peak clears the start of the opacity ramp
        let alpha = smoothstep(u.shading.x, u.shading.x + 0.1, ray.peak) * cover;
        let color = colour(ray.peak, row);
        return fragment(vec4<f32>(color * alpha, alpha), ro + rd * ray.t_peak, alpha >= FIRST_OPACITY);
    }
    // a ray grazing the edge of missing values fades with how near it comes
    let drawn = ray.acc * cover;
    return fragment(drawn, ro + rd * ray.t_first, ray.t_first >= 0.0 && drawn.a >= FIRST_OPACITY);
}

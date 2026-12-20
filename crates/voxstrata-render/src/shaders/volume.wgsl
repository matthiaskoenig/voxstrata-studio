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
    // a range of no width (x 1): lo's texel (y) and a half float's step there (z)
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

const CORE: f32 = 62.0;
const BRICK: f32 = 64.0;
const COLORMAP_ROWS: f32 = 5.0;
// feedback bits per page
const MISSING: u32 = 1u;
const USED: u32 = 2u;
// the composited alpha whose depth the volume writes
const FIRST_OPACITY: f32 = 0.05;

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

// The stored value at atlas texel `texel` (texel units), trilinear, and how much the field
// covers there (y, 0 to 1): where a voxel it would mix has no value (NaN), the mix of those that
// have one, weighed again, covering as much as their weight holds past half: none below half,
// all at `full` and more. The edge of a field with missing values (a mesh's, a lumen's)
// lies halfway between a voxel with a value and one without, not a voxel in from it. A ray is
// drawn as much as the most it met is covered: one which only grazes the edge fades with how
// near it comes, smooth inside the edge and never past it. (A NaN is not returned: WGSL lets a
// compiler assume there is none.)
fn sample_stored(texel: vec3<f32>, inv_atlas: vec3<f32>, full: f32) -> vec2<f32> {
    let stored = textureSampleLevel(atlas, linear_clamp, texel * inv_atlas, 0.0).r;
    if !is_nan(stored) {
        return vec2<f32>(stored, 1.0);
    }
    let f = texel - 0.5;
    let i0 = vec3<i32>(floor(f));
    let w = f - floor(f);
    let top = vec3<i32>(textureDimensions(atlas)) - 1;
    var sum = 0.0;
    var weight = 0.0;
    for (var c = 0u; c < 8u; c = c + 1u) {
        let o = vec3<u32>(c & 1u, (c >> 1u) & 1u, (c >> 2u) & 1u);
        let v = textureLoad(atlas, clamp(i0 + vec3<i32>(o), vec3<i32>(0), top), 0).r;
        let k = select(1.0 - w, w, vec3<bool>(o == vec3<u32>(1u)));
        let wk = k.x * k.y * k.z;
        if !is_nan(v) {
            sum = sum + wk * v;
            weight = weight + wk;
        }
    }
    if weight < 0.5 {
        return vec2<f32>(0.0, 0.0);
    }
    let fade = clamp((weight - 0.5) / max(full - 0.5, 1e-6), 0.0, 1.0);
    return vec2<f32>(sum / weight, select(fade, 1.0, weight >= full));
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
    var acc = vec4<f32>(0.0);
    let mip = u.lod.y > 0.5;
    var peak = -1.0;
    var t_peak = 0.0;
    // the most the ray met is covered by the field (less only along the edge of missing values)
    var ray_cover = 0.0;
    // full cover where the voxels with a value hold all the weight but what a step may miss: a
    // ray crossing a wall one voxel thick has a sample within half a step of its middle, where
    // they hold at least 1 - step / 2 (a wall is not dimmed; steps of a voxel and more: no fade)
    let full_cover = max(1.0 - 0.5 * u.shading.z, 0.5);
    // once opaque the ray goes on up to a voxel, until it is fully covered (to know whether it
    // only grazed the edge of missing values, or crossed it)
    var t_reach = -1.0;
    var t_first = -1.0;
    let jitter = hash(in.position.xy);
    var t = max(t_in, 0.0);
    // brick by brick: the level is chosen where the ray enters a brick and kept inside it
    for (var b = 0u; b < 1024u; b = b + 1u) {
        if t >= t_out || (acc.a > 0.99 && (ray_cover >= 1.0 || t >= t_reach)) {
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
            if ts >= t_exit || (acc.a > 0.99 && (ray_cover >= 1.0 || ts >= t_reach)) {
                break;
            }
            let texel = (ro + rd * ts) * inv_size + base;
            let sampled = sample_stored(texel, inv_atlas, full_cover);
            let stored = sampled.x;
            let cover = sampled.y;
            ray_cover = max(ray_cover, cover);
            if mip {
                if cover > 0.0 {
                    let norm = clamp(place_stored(stored), 0.0, 1.0);
                    if norm > peak {
                        peak = norm;
                        t_peak = ts;
                    }
                }
            } else if cover > 0.0 {
                let norm = clamp(place_stored(stored), 0.0, 1.0);
                let opacity = clamp((norm - u.shading.x) * ramp, 0.0, 1.0);
                if opacity > 0.0 {
                    let alpha = 1.0 - exp(-k * opacity);
                    let color = colour(norm, row);
                    acc = vec4<f32>(acc.rgb + (1.0 - acc.a) * alpha * color, acc.a + (1.0 - acc.a) * alpha);
                    if t_first < 0.0 && acc.a >= FIRST_OPACITY {
                        t_first = ts;
                    }
                    if t_reach < 0.0 && acc.a > 0.99 {
                        t_reach = ts + size;
                    }
                }
            }
            ts = ts + step;
        }
        t = t_exit;
    }
    if mip {
        if peak < 0.0 {
            return fragment(vec4<f32>(0.0), ro, false);
        }
        // opaque where the peak clears the start of the opacity ramp
        let alpha = smoothstep(u.shading.x, u.shading.x + 0.1, peak) * ray_cover;
        let color = colour(peak, row);
        return fragment(vec4<f32>(color * alpha, alpha), ro + rd * t_peak, alpha >= FIRST_OPACITY);
    }
    // a ray grazing the edge of missing values fades with how near it comes
    let drawn = acc * ray_cover;
    return fragment(drawn, ro + rd * t_first, t_first >= 0.0 && drawn.a >= FIRST_OPACITY);
}

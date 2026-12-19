// Ray marching a multiscale volume through its page table into the brick atlas.
//
// Each sample picks the level whose voxel is about one pixel at its distance, looks the brick up
// in the page table, and falls back to the coarser levels while it is missing; the missing bricks
// are marked in the feedback buffer so the host loads them (ray-guided residency). Bricks whose value
// range is transparent are skipped whole.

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
const COLORMAP_ROWS: f32 = 3.0;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VertexOut {
    // one triangle covering the view
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    var out: VertexOut;
    out.position = vec4<f32>(xy, 0.0, 1.0);
    out.ndc = xy;
    return out;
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

fn sample_brick(p: vec3<f32>, level: u32, slot: u32) -> f32 {
    let v = (p - u.origin.xyz) / level_size(level);
    let b = floor(v / CORE);
    let n = u.atlas.xyz;
    let s = vec3<f32>(f32(slot % n.x), f32((slot / n.x) % n.y), f32(slot / (n.x * n.y)));
    let texel = s * BRICK + (v - b * CORE) + 1.0;
    return textureSampleLevel(atlas, linear_clamp, texel / (vec3<f32>(n) * BRICK), 0.0).r;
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

fn hash(p: vec2<f32>) -> f32 {
    // interleaved gradient noise: jitters the first sample per pixel
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let near = u.inv_view_proj * vec4<f32>(in.ndc, 0.0, 1.0);
    let far = u.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let ro = near.xyz / near.w;
    let rd = normalize(far.xyz / far.w - ro);

    let lo = u.origin.xyz;
    let hi = lo + vec3<f32>(u.dims.xyz) * u.origin.w;
    let inv = 1.0 / rd;
    let ta = (lo - ro) * inv;
    let tb = (hi - ro) * inv;
    let t_in = max(max(min(ta.x, tb.x), min(ta.y, tb.y)), min(ta.z, tb.z));
    let t_out = min(min(max(ta.x, tb.x), max(ta.y, tb.y)), max(ta.z, tb.z));
    if t_out <= max(t_in, 0.0) {
        return vec4<f32>(0.0);
    }

    let levels = u.dims.w;
    let window = u.params.y - u.params.x;
    let transparent_below = u.params.x + u.shading.x * window;
    let row = (u.shading.w + 0.5) / COLORMAP_ROWS;
    var acc = vec4<f32>(0.0);
    var t = max(t_in, 0.0) + hash(in.position.xy) * u.origin.w * u.shading.z;
    for (var i = 0u; i < 8192u; i = i + 1u) {
        if t >= t_out || acc.a > 0.99 {
            break;
        }
        let p = ro + rd * t;
        let distance = max(length(p - u.eye.xyz), 1e-3);
        // the level whose voxel is about one pixel here
        let ideal = log2(distance / (u.origin.w * u.params.w));
        let want = u32(clamp(ceil(ideal), 0.0, f32(levels - 1u)));
        var level = want;
        var slot = 0u;
        var page = 0xffffffffu;
        loop {
            page = page_of(p, level);
            if page < u.atlas.w && pages[page] != 0u {
                slot = pages[page];
                break;
            }
            // every missing level on the way down is asked for: the host loads coarse first
            if page < u.atlas.w {
                atomicStore(&feedback[page], 1u);
            }
            if level + 1u >= levels {
                break;
            }
            level = level + 1u;
        }
        let step = level_size(level) * u.shading.z;
        if slot == 0u {
            // nothing resident here, not even the coarsest brick: move on by a coarse step
            t = t + level_size(levels - 1u) * 0.5;
            continue;
        }
        let range = ranges[page];
        if range.y < transparent_below {
            t = t + brick_exit(p, rd, level) + step * 0.01;
            continue;
        }
        let value = sample_brick(p, level, slot - 1u);
        if value == value {
            let norm = clamp((value - u.params.x) / window, 0.0, 1.0);
            let opacity = clamp((norm - u.shading.x) / max(u.shading.y - u.shading.x, 1e-6), 0.0, 1.0);
            let alpha = 1.0 - exp(-u.params.z * opacity * step / u.origin.w);
            let color = textureSampleLevel(colormaps, linear_clamp, vec2<f32>(norm, row), 0.0).rgb;
            acc = vec4<f32>(acc.rgb + (1.0 - acc.a) * alpha * color, acc.a + (1.0 - acc.a) * alpha);
        }
        t = t + step;
    }
    return acc;
}

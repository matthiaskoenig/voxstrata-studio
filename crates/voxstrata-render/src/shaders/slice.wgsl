// A plane across a multiscale volume: each pixel's point on the plane takes the value of its
// voxel (nearest, as stored) at the finest resident level from the wanted one up, looked up in
// the page table and read from the brick atlas. No value (NaN) and the outside of the grid draw
// nothing; the voxels' edges are darkened lines 1 px wide where a voxel is 4 px or more,
// each drawn once.

struct Uniforms {
    inv_view_proj: mat4x4<f32>,
    // xyz: lower corner of the volume, w: edge of a level-0 voxel
    origin: vec4<f32>,
    // xyz: level-0 voxels, w: levels
    dims: vec4<u32>,
    // xyz: slots per atlas axis, w: pages
    atlas: vec4<u32>,
    // x: the axis (0, 1, 2), y: the position along it, z: the finest level drawn, w: px per
    // world unit on the plane
    plane: vec4<f32>,
    // x, y: the values of the ends of the colour map, z: its row, w: opacity
    look: vec4<f32>,
    // x: 1 log, 0 linear; y: the value offset; z: 1 / the value scale; w: 1 draws the edges
    scale: vec4<f32>,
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

const CORE: u32 = 62u;
const BRICK: u32 = 64u;
const COLORMAP_ROWS: f32 = 6.0;
// the least width of a voxel whose edges are drawn, px (a whole 4 px draws them)
const EDGE_MIN_PX: f32 = 4.0;
// the edges' colour: black at this opacity (voxstrata-viewer's EDGE_STYLE)
const EDGE_ALPHA: f32 = 0.3;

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

// The unit vector along `axis` (0, 1 or 2). Vector components are written through it, not by a
// dynamic index: FXC (Direct3D) cannot write a vector's component by a variable index.
fn unit(axis: u32) -> vec3<f32> {
    return vec3<f32>(f32(axis == 0u), f32(axis == 1u), f32(axis == 2u));
}

// The place of value `v` in the colour map, as `Scale::map` puts it: on a range of no width,
// linear or log, 0, 0.5 or 1 below, at or above it. A log scale puts a value not above 0 at -1.
fn place(v: f32) -> f32 {
    let log_scale = u.scale.x > 0.5;
    if log_scale && v <= 0.0 {
        return -1.0;
    }
    if u.look.y == u.look.x {
        return select(select(0.5, 0.0, v < u.look.x), 1.0, v > u.look.x);
    }
    if log_scale {
        return log(v / u.look.x) / log(u.look.y / u.look.x);
    }
    return (v - u.look.x) / (u.look.y - u.look.x);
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

fn colour(t: f32) -> vec3<f32> {
    let x = (0.5 + 255.0 * clamp(t, 0.0, 1.0)) / 256.0;
    let row = (u.look.z + 0.5) / COLORMAP_ROWS;
    return textureSampleLevel(colormaps, linear_clamp, vec2<f32>(x, row), 0.0).rgb;
}

// Whether `x` is NaN, by its bits: WGSL lets a compiler assume no float is NaN, so `x != x`
// may be folded away.
fn is_nan(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u;
}

fn level_dims(level: u32) -> vec3<u32> {
    let s = (1u << level) - 1u;
    return max((u.dims.xyz + vec3<u32>(s)) >> vec3<u32>(level), vec3<u32>(1u));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let near = u.inv_view_proj * vec4<f32>(in.ndc, 0.0, 1.0);
    let far = u.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let ro = near.xyz / near.w;
    let rd = far.xyz / far.w - ro;
    let axis = u32(u.plane.x);
    if abs(rd[axis]) < 1e-20 {
        return vec4<f32>(0.0);
    }
    let p = ro + rd * ((u.plane.y - ro[axis]) / rd[axis]);
    // along the axis, the plane's own position: a plane on a voxels' border takes the voxel
    // above it, not one the ray's rounding picks
    let along = (u.plane.y - u.origin[axis]) / u.origin.w;
    let v0 = select((p - u.origin.xyz) / u.origin.w, vec3<f32>(along), unit(axis) > vec3<f32>(0.5));
    // the plane is clamped to the grid along its axis by the host; across it, the outside of
    // the grid draws nothing
    let size0 = vec3<f32>(u.dims.xyz);
    for (var a = 0u; a < 3u; a = a + 1u) {
        if a != axis && (v0[a] < 0.0 || v0[a] >= size0[a]) {
            return vec4<f32>(0.0);
        }
    }
    let levels = u.dims.w;
    let n = u.atlas.xyz;
    var level = min(u32(u.plane.z), levels - 1u);
    var found = false;
    var stored = 0.0;
    var v = v0;
    loop {
        v = v0 / f32(1u << level);
        let dims = level_dims(level);
        let voxel = min(vec3<u32>(max(floor(v), vec3<f32>(0.0))), dims - vec3<u32>(1u));
        let brick = voxel / CORE;
        let nb = u.levels[level].xyz;
        let page = u.levels[level].w + brick.x + nb.x * (brick.y + nb.y * brick.z);
        if page < u.atlas.w && pages[page] != 0u {
            let slot = pages[page] - 1u;
            let s = vec3<u32>(slot % n.x, (slot / n.x) % n.y, slot / (n.x * n.y));
            let texel = s * BRICK + vec3<u32>(1u) + voxel - brick * CORE;
            stored = textureLoad(atlas, vec3<i32>(texel), 0).r;
            found = true;
            break;
        }
        if level + 1u >= levels {
            break;
        }
        level = level + 1u;
    }
    if !found {
        return vec4<f32>(0.0);
    }
    if is_nan(stored) {
        return vec4<f32>(0.0);
    }
    var rgb = colour(place_stored(stored));
    let px = u.plane.w * u.origin.w * f32(1u << level);
    if u.scale.w > 0.5 && px >= EDGE_MIN_PX * 0.999 {
        // a line 1 px wide inside the lower border of the voxel along each axis of the plane,
        // so that each border is drawn once: the part of this pixel it covers
        var cover = 0.0;
        for (var a = 0u; a < 3u; a = a + 1u) {
            if a != axis {
                let d = fract(v[a]) * px;
                cover = max(cover, clamp(min(d + 0.5, 1.0) - max(d - 0.5, 0.0), 0.0, 1.0));
            }
        }
        rgb = mix(rgb, vec3<f32>(0.0), EDGE_ALPHA * cover);
    }
    let alpha = clamp(u.look.w, 0.0, 1.0);
    return vec4<f32>(rgb * alpha, alpha);
}

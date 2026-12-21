// A FEM surface: triangles pulled from storage buffers (three vertices each, no index buffer),
// coloured by P1 values interpolated per pixel or by cell values flat, the scale applied per
// pixel. A value which is not finite is missing: drawn in the missing colour, or not at all
// where its alpha is 0. Edges come from the barycentric coordinates in the same pass (no line
// pass, so they never z-fight with their faces): a pixel wide, half on each side of a side two
// triangles drawn share, whole inside a side where the other side is not drawn (no triangle
// there, a wall hidden, a value missing drawn in no colour, clipped away, or folded behind on a
// silhouette); their width fades out with their length on the screen. Walls inside the mesh are
// drawn from the side each face faces while a tag of theirs is shown; tags shown and given a
// colour tint their faces. The light at the camera scales the colour as shown (sRGB),
// as the cutaway's boundary and the meshes are lit. The clip keeps a point on its plane above it,
// as a cut of the mesh there does.

struct Uniforms {
    view_proj: mat4x4<f32>,
    // xyz: the eye (w 1, perspective) or the view's direction (w 0, orthographic)
    eye: vec4<f32>,
    // the clip's half-space as (m, c): a point is kept where m . p - c < 0, and where it is 0
    // if the clip keeps the side above its plane
    clip: vec4<f32>,
    // the colour of a missing value, linear, not premultiplied
    missing: vec4<f32>,
    // x, y: the values of the ends of the colour map, z: its row, w: the opacity
    look: vec4<f32>,
    // xy: the view's size, px
    viewport: vec4<f32>,
    // x: FLAG_* bits, y: the tags shown, z: the edges (0 none, 1 the geometry's, 2 all),
    // w: the number of values
    flags: vec4<u32>,
    // x: the tags given a colour
    coloured: vec4<u32>,
    // the tags' colours, linear
    tags: array<vec4<f32>, 32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var colormaps: texture_2d<f32>;
@group(0) @binding(2) var linear_clamp: sampler;
// x, y, z per position
@group(0) @binding(3) var<storage, read> positions: array<f32>;
// per triangle: its three positions and its cell
@group(0) @binding(4) var<storage, read> triangles: array<vec4<u32>>;
// per triangle, INFO words: its tags, its edge / WALL bits, and the triangles across its sides
// (NONE for none)
@group(0) @binding(5) var<storage, read> info: array<u32>;
@group(0) @binding(6) var<storage, read> values: array<f32>;

const FLAG_CLIP: u32 = 1u;
const FLAG_CLIP_KEEPS_PLANE: u32 = 2u;
const FLAG_LIT: u32 = 4u;
const FLAG_LOG: u32 = 8u;
const FLAG_TINT: u32 = 16u;
const FLAG_PER_CELL: u32 = 32u;
const FLAG_ON_SURFACE: u32 = 64u;
// How far a surface on another is drawn in front of it, of the clip's w: less than lines on a
// surface (glyphs.wgsl), which are drawn over it
const ON_SURFACE: f32 = 1e-5;

// bit k: side k (opposite corner k) is one of the geometry's edges; WALL: the triangle is a wall
// inside the mesh. The vertex stage adds bit 3 + k where the other side of side k is not drawn.
const WALL: u32 = 64u;
const INFO: u32 = 5u;
const NONE: u32 = 0xffffffffu;

const COLORMAP_ROWS: f32 = 5.0;
// the light at the camera (voxstrata-viewer's HEADLIGHT): ambient plus Lambert, adding up to 1
const AMBIENT: f32 = 0.4;
const DIFFUSE: f32 = 0.6;
// the edges: this wide, px, black at this opacity over the colours (as a slice's voxel edges)
const EDGE_WIDTH: f32 = 1.0;
const EDGE_ALPHA: f32 = 0.3;
// a side shorter than EDGE_FADE.x px draws no edge; its edge widens to EDGE_WIDTH over
// EDGE_FADE.y px more
const EDGE_FADE: vec2<f32> = vec2<f32>(3.0, 6.0);
// the share of a tag's colour over the field where it tints a face
const TINT: f32 = 0.5;
// a side's length when a corner lies behind the camera: its edge is drawn
const FAR_SIDE: f32 = 1e6;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) bary: vec3<f32>,
    // the P1 value (0 where the triangle is missing)
    @location(2) value: f32,
    // the clip's m . p - c
    @location(3) clip: f32,
    // the cell value, and whether the triangle's value is missing (1) or not (0)
    @location(4) @interpolate(flat) cell_value: f32,
    @location(5) @interpolate(flat) missing: u32,
    @location(6) @interpolate(flat) normal: vec3<f32>,
    // the length of each side on the screen, px
    @location(7) @interpolate(flat) sides: vec3<f32>,
    // tags, edge / alone / WALL bits, cell
    @location(8) @interpolate(flat) tri: vec3<u32>,
};

// Whether `v` is missing: NaN or infinite, by its bits (WGSL lets a compiler assume no float is
// NaN or infinite, so a comparison may be folded away).
fn is_missing(v: f32) -> bool {
    return (bitcast<u32>(v) & 0x7f800000u) == 0x7f800000u;
}

fn position(i: u32) -> vec3<f32> {
    return vec3<f32>(positions[3u * i], positions[3u * i + 1u], positions[3u * i + 2u]);
}

// The value `i`: missing (NaN) past those given.
fn value_at(i: u32) -> f32 {
    if i < u.flags.w {
        return values[i];
    }
    // made at run time: a constant expression of NaN is an error in WebGPU (Tint)
    var nan_bits = 0x7fc00000u;
    return bitcast<f32>(nan_bits);
}

// Whether a point at clip distance `d` (m . p - c) is kept.
fn kept_at(d: f32) -> bool {
    if (u.flags.x & FLAG_CLIP) == 0u {
        return true;
    }
    return d < 0.0 || (d == 0.0 && (u.flags.x & FLAG_CLIP_KEEPS_PLANE) != 0u);
}

// The z of the cross product of 2D vectors `a` and `b`.
fn cross2(a: vec2<f32>, b: vec2<f32>) -> f32 {
    return a.x * b.y - a.y * b.x;
}

// The pixel of clip-space point `c`.
fn to_px(c: vec4<f32>) -> vec2<f32> {
    return (c.xy / c.w) * 0.5 * u.viewport.xy;
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    let t = index / 3u;
    let k = index % 3u;
    let tri = triangles[t];
    // vars: indexed by a variable below
    var corners = array<u32, 3>(tri.x, tri.y, tri.z);
    var p = array<vec3<f32>, 3>(position(tri.x), position(tri.y), position(tri.z));
    var out: VertexOut;
    let here = p[k];
    out.position = u.view_proj * vec4<f32>(here, 1.0);
    if (u.flags.x & FLAG_ON_SURFACE) != 0u {
        out.position.z = out.position.z - ON_SURFACE * out.position.w;
    }
    out.world = here;
    out.bary = vec3<f32>(f32(k == 0u), f32(k == 1u), f32(k == 2u));
    out.clip = dot(u.clip.xyz, here) - u.clip.w;
    out.normal = cross(p[1] - p[0], p[2] - p[0]);
    let c0 = u.view_proj * vec4<f32>(p[0], 1.0);
    let c1 = u.view_proj * vec4<f32>(p[1], 1.0);
    let c2 = u.view_proj * vec4<f32>(p[2], 1.0);
    let on_screen = c0.w > 0.0 && c1.w > 0.0 && c2.w > 0.0;
    var s = array<vec2<f32>, 3>(to_px(c0), to_px(c1), to_px(c2));
    if on_screen {
        out.sides = vec3<f32>(distance(s[1], s[2]), distance(s[2], s[0]), distance(s[0], s[1]));
    } else {
        out.sides = vec3<f32>(FAR_SIDE);
    }
    let bits = info[INFO * t + 1u];
    var alone = 0u;
    let style = u.flags.z;
    for (var j = 0u; j < 3u && style != 0u; j = j + 1u) {
        if style == 1u && ((bits >> j) & 1u) == 0u {
            continue;
        }
        let n = info[INFO * t + 2u + j];
        if n == NONE {
            alone = alone | (1u << j);
            continue;
        }
        let a = (j + 1u) % 3u;
        let b = (j + 2u) % 3u;
        // the corner of the triangle across off the side
        let other = triangles[n];
        var o = other.x;
        if o == corners[a] || o == corners[b] {
            o = other.y;
            if o == corners[a] || o == corners[b] {
                o = other.z;
            }
        }
        let po = position(o);
        var hidden = false;
        // a wall none of whose tags is shown
        if (info[INFO * n + 1u] & WALL) != 0u && (info[INFO * n] & u.flags.y) == 0u {
            hidden = true;
        }
        // a missing value drawn in no colour (a P1 one is missing at the corner off the side,
        // as the side's own are not)
        if u.missing.a <= 0.0 {
            let v = select(value_at(o), value_at(other.w), (u.flags.x & FLAG_PER_CELL) != 0u);
            hidden = hidden || is_missing(v);
        }
        // clipped away up to the side (the side itself not inside the clip)
        let da = dot(u.clip.xyz, p[a]) - u.clip.w;
        let db = dot(u.clip.xyz, p[b]) - u.clip.w;
        if !kept_at(dot(u.clip.xyz, po) - u.clip.w) && !(da < 0.0 || db < 0.0) {
            hidden = true;
        }
        // folded behind or in front of this one on the screen: a silhouette
        let co = u.view_proj * vec4<f32>(po, 1.0);
        if on_screen && co.w > 0.0 {
            let along = s[b] - s[a];
            if cross2(along, s[j] - s[a]) * cross2(along, to_px(co) - s[a]) > 0.0 {
                hidden = true;
            }
        }
        if hidden {
            alone = alone | (1u << j);
        }
    }
    out.tri = vec3<u32>(info[INFO * t], bits | (alone << 3u), tri.w);
    var missing = false;
    out.value = 0.0;
    out.cell_value = 0.0;
    if (u.flags.x & FLAG_PER_CELL) != 0u {
        let v = value_at(tri.w);
        missing = is_missing(v);
        out.cell_value = select(v, 0.0, missing);
    } else {
        let v0 = value_at(corners[0]);
        let v1 = value_at(corners[1]);
        let v2 = value_at(corners[2]);
        missing = is_missing(v0) || is_missing(v1) || is_missing(v2);
        if !missing {
            out.value = value_at(corners[k]);
        }
    }
    out.missing = u32(missing);
    return out;
}

// Whether the fragment is drawn: inside the clip (a wall not on its plane), and of a wall only
// from its front while a tag of it is shown, and not of a missing value drawn in no colour.
fn kept(in: VertexOut, front: bool) -> bool {
    if !kept_at(in.clip) {
        return false;
    }
    // a wall on the clip's plane is the cut's there (the cut of the mesh holds that face)
    if (in.tri.y & WALL) != 0u && (u.flags.x & FLAG_CLIP) != 0u && in.clip == 0.0 {
        return false;
    }
    if (in.tri.y & WALL) != 0u && (!front || (in.tri.x & u.flags.y) == 0u) {
        return false;
    }
    return in.missing == 0u || u.missing.a > 0.0;
}

fn place(v: f32) -> f32 {
    let lo = u.look.x;
    let hi = u.look.y;
    // a range of no width, linear or log: 0, 0.5 or 1 below, at or above it (`Scale::map`)
    if hi == lo {
        return select(select(0.5, 0.0, v < lo), 1.0, v > lo);
    }
    if (u.flags.x & FLAG_LOG) != 0u {
        if v <= lo {
            return 0.0;
        }
        return log(v / lo) / log(hi / lo);
    }
    return (v - lo) / (hi - lo);
}

fn colour(t: f32) -> vec3<f32> {
    let x = (0.5 + 255.0 * clamp(t, 0.0, 1.0)) / 256.0;
    let row = (u.look.z + 0.5) / COLORMAP_ROWS;
    return textureSampleLevel(colormaps, linear_clamp, vec2<f32>(x, row), 0.0).rgb;
}

// Colour `rgb` (linear) under the light at the camera on a face of normal `normal` (any length)
// seen at `world`: the light scales the colour as shown (sRGB).
fn lit(rgb: vec3<f32>, normal: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let dir = select(u.eye.xyz, normalize(world - u.eye.xyz), u.eye.w > 0.5);
    let len = length(normal);
    var cosine = 0.0;
    if len > 0.0 {
        cosine = abs(dot(normal / len, dir));
    }
    let light = AMBIENT + DIFFUSE * cosine;
    let srgb = select(1.055 * pow(rgb, vec3<f32>(1.0 / 2.4)) - 0.055, rgb * 12.92, rgb <= vec3<f32>(0.0031308));
    let shown = srgb * light;
    return select(pow((shown + 0.055) / 1.055, vec3<f32>(2.4)), shown / 12.92, shown <= vec3<f32>(0.04045));
}

// The part of the pixel the edges cover: a band EDGE_WIDTH wide on each side drawn (half on
// either side of a side two triangles share, whole inside a side of this triangle alone), its
// width fading with the side's length on the screen; `dx` and `dy` are the barycentric
// coordinates' derivatives. The pixel is taken as a box as wide across the side as the square
// pixel is, so that a slanted edge is as even as a straight one.
fn edge_cover(bary: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>, sides: vec3<f32>, bits: u32) -> f32 {
    let style = u.flags.z;
    var cover = 0.0;
    for (var k = 0u; k < 3u; k = k + 1u) {
        if style == 1u && ((bits >> k) & 1u) == 0u {
            continue;
        }
        let g = vec2<f32>(dx[k], dy[k]);
        let gradient = length(g);
        if gradient <= 0.0 {
            continue;
        }
        // the distance of the pixel's centre from the side, and the pixel's extent across it
        // (1 along an axis, up to 1.41 on a diagonal), px
        let d = bary[k] / gradient;
        let across = (abs(g.x) + abs(g.y)) / gradient;
        let width = EDGE_WIDTH * clamp((sides[k] - EDGE_FADE.x) / EDGE_FADE.y, 0.0, 1.0);
        let alone = ((bits >> (3u + k)) & 1u) != 0u;
        let inside = select(0.5 * width, width, alone);
        let outside = select(0.5 * width, 0.0, alone);
        let h = 0.5 * across;
        cover = max(cover, clamp((min(d + h, inside) - max(d - h, -outside)) / across, 0.0, 1.0));
    }
    return cover;
}

// The colour of fragment `in` (premultiplied); `dx` and `dy` are its barycentric coordinates'
// derivatives.
fn shade(in: VertexOut, dx: vec3<f32>, dy: vec3<f32>) -> vec4<f32> {
    var rgb: vec3<f32>;
    var alpha = clamp(u.look.w, 0.0, 1.0);
    if in.missing != 0u {
        rgb = u.missing.rgb;
        alpha = alpha * clamp(u.missing.a, 0.0, 1.0);
    } else {
        let v = select(in.value, in.cell_value, (u.flags.x & FLAG_PER_CELL) != 0u);
        rgb = colour(place(v));
    }
    let shown = in.tri.x & u.flags.y & u.coloured.x;
    if (u.flags.x & FLAG_TINT) != 0u && shown != 0u {
        rgb = mix(rgb, u.tags[firstTrailingBit(shown)].rgb, TINT);
    }
    if (u.flags.x & FLAG_LIT) != 0u {
        rgb = lit(rgb, in.normal, in.world);
    }
    if u.flags.z != 0u {
        let cover = edge_cover(in.bary, dx, dy, in.sides, in.tri.y);
        rgb = mix(rgb, vec3<f32>(0.0), EDGE_ALPHA * cover);
    }
    return vec4<f32>(rgb * alpha, alpha);
}

@fragment
fn fs_main(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // the derivatives first, in uniform control flow
    let dx = dpdx(in.bary);
    let dy = dpdy(in.bary);
    if !kept(in, front) {
        discard;
    }
    return shade(in, dx, dy);
}

// A boundary drawn whole (no clip, no wall, no value missing drawn in no colour): nothing to
// discard, so the depth test may run before the fragment.
@fragment
fn fs_solid(in: VertexOut) -> @location(0) vec4<f32> {
    return shade(in, dpdx(in.bary), dpdy(in.bary));
}

// A pick: the cell of the triangle drawn at the pixel (its depth is the pick's point).
@fragment
fn fs_pick(in: VertexOut, @builtin(front_facing) front: bool) -> @location(0) u32 {
    if !kept(in, front) {
        discard;
    }
    return in.tri.z;
}

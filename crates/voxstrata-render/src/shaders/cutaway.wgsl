// The cutaway of a multiscale volume: the faces of the part of its grid a clip keeps (the grid's
// box cut by a plane), each pixel coloured by the voxel at the point its ray enters that part,
// as the slice colours it (nearest, as stored), at about a voxel a pixel from the finest
// resident level, the bricks it used and missed marked in the feedback as the volume's rays
// mark theirs. The cut face is unlit; the grid's boundary is lit by a light at the camera (the
// colours of the legend where a face faces it). A voxel without a value shows the lumen's grey
// at the depth of the first voxel with a value behind it (the lumen's floor), or, with the grey
// transparent, the field's surface behind it, lit as the boundary is. The depth written is the
// surface's, so that lines and tubes inside the part kept are hidden by its faces. Drawn
// see-through (the boundary of the iso-surfaces), a pass draws the faces where the rays enter the
// part kept or, a pass before it, where they leave it (the far side under the near one), each
// under the depth of what is opaque inside, without the lumens and, if asked, the cut face. The
// outline of the part kept is antialiased over what is behind it.

struct Uniforms {
    inv_view_proj: mat4x4<f32>,
    view_proj: mat4x4<f32>,
    // xyz: the eye, w: 1 perspective, 0 orthographic
    eye: vec4<f32>,
    // xyz: lower corner of the volume, w: edge of a level-0 voxel
    origin: vec4<f32>,
    // xyz: level-0 voxels, w: levels
    dims: vec4<u32>,
    // xyz: slots per atlas axis, w: pages
    atlas: vec4<u32>,
    // the half-space the clip keeps: m . p <= c as (m, c)
    clip: vec4<f32>,
    // x, y: the values of the ends of the colour map, z: its row, w: 1 clipped
    look: vec4<f32>,
    // x: 1 log, 0 linear; y: the value offset; z: 1 / the value scale; w: 1 draws the edges
    scale: vec4<f32>,
    // x: levels added to the one whose voxel is a pixel; y: px per world unit at distance 1;
    // z, w: the view's size in px
    lod: vec4<f32>,
    // the colour of a voxel without a value (linear, premultiplied by the host)
    lumen: vec4<f32>,
    // x: opacity (1 opaque), y: 1 draws the cut face, z: 1 the far side's faces, 0 the near;
    // w: the finest level held at the time shown
    face: vec4<f32>,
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
const MISSING: u32 = 1u;
const USED: u32 = 2u;
// the light at the camera (voxstrata-viewer's HEADLIGHT): ambient plus Lambert, adding up to 1
const AMBIENT: f32 = 0.4;
const DIFFUSE: f32 = 0.6;
const EDGE_MIN_PX: f32 = 4.0;
const EDGE_ALPHA: f32 = 0.3;
// the most voxels a ray crosses through a lumen to its floor
const LUMEN_STEPS: u32 = 512u;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

struct FragmentOut {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VertexOut {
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

fn is_nan(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u;
}

fn level_dims(level: u32) -> vec3<u32> {
    let s = (1u << level) - 1u;
    return max((u.dims.xyz + vec3<u32>(s)) >> vec3<u32>(level), vec3<u32>(1u));
}

fn page_at(voxel: vec3<u32>, level: u32) -> u32 {
    let brick = voxel / CORE;
    let nb = u.levels[level].xyz;
    return u.levels[level].w + brick.x + nb.x * (brick.y + nb.y * brick.z);
}

// The level-0 voxel coordinates of point `p`.
fn voxel0(p: vec3<f32>) -> vec3<f32> {
    return (p - u.origin.xyz) / u.origin.w;
}

struct Sample {
    found: bool,
    stored: f32,
    level: u32,
    // the point's voxel coordinates at `level` (fractional)
    v: vec3<f32>,
};

// The stored value of the voxel holding level-0 voxel point `v0`, at the finest resident level
// from `want` up; the brick used and the next finer one wanted are marked in the feedback.
fn fetch(v0: vec3<f32>, want: u32) -> Sample {
    let levels = u.dims.w;
    let n = u.atlas.xyz;
    var s: Sample;
    s.found = false;
    s.level = want;
    loop {
        s.v = v0 / f32(1u << s.level);
        let dims = level_dims(s.level);
        let voxel = min(vec3<u32>(max(floor(s.v), vec3<f32>(0.0))), dims - vec3<u32>(1u));
        let page = page_at(voxel, s.level);
        if page < u.atlas.w && pages[page] != 0u {
            let slot = pages[page] - 1u;
            let at = vec3<u32>(slot % n.x, (slot / n.x) % n.y, slot / (n.x * n.y));
            let brick = voxel / CORE;
            let texel = at * BRICK + vec3<u32>(1u) + voxel - brick * CORE;
            s.stored = textureLoad(atlas, vec3<i32>(texel), 0).r;
            s.found = true;
            atomicOr(&feedback[page], USED);
            break;
        }
        if s.level + 1u >= levels {
            break;
        }
        s.level = s.level + 1u;
    }
    // one level finer a round, or the coarsest where nothing is resident
    var missing = 0xffffffffu;
    let v = v0 / f32(1u << (levels - 1u));
    if !s.found {
        let dims = level_dims(levels - 1u);
        missing = page_at(min(vec3<u32>(max(floor(v), vec3<f32>(0.0))), dims - vec3<u32>(1u)), levels - 1u);
    } else if s.level > want {
        let finer = s.level - 1u;
        let vf = v0 / f32(1u << finer);
        let dims = level_dims(finer);
        missing = page_at(min(vec3<u32>(max(floor(vf), vec3<f32>(0.0))), dims - vec3<u32>(1u)), finer);
    }
    if missing < u.atlas.w {
        atomicOr(&feedback[missing], MISSING);
    }
    return s;
}

fn depth_of(p: vec3<f32>) -> f32 {
    let clip = u.view_proj * vec4<f32>(p, 1.0);
    return clamp(clip.z / clip.w, 0.0, 1.0);
}

// Colour `rgb` (linear) under the light at the camera on a face of normal `normal` seen along
// `dir`: the light scales the colour as shown (sRGB), as the viewer's surfaces are lit.
fn lit(rgb: vec3<f32>, normal: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let light = AMBIENT + DIFFUSE * abs(dot(normal, dir));
    let srgb = select(1.055 * pow(rgb, vec3<f32>(1.0 / 2.4)) - 0.055, rgb * 12.92, rgb <= vec3<f32>(0.0031308));
    let shown = srgb * light;
    return select(pow((shown + 0.055) / 1.055, vec3<f32>(2.4)), shown / 12.92, shown <= vec3<f32>(0.04045));
}

// The ray of the pixel at `ndc`: origin and direction (not normalised).
fn ray(ndc: vec2<f32>) -> array<vec3<f32>, 2> {
    let near = u.inv_view_proj * vec4<f32>(ndc, 0.0, 1.0);
    let far = u.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let ro = near.xyz / near.w;
    return array<vec3<f32>, 2>(ro, far.xyz / far.w - ro);
}

// Where the ray of the pixel at `ndc` meets the plane through `p` of normal `normal`.
fn on_face(ndc: vec2<f32>, p: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let r = ray(ndc);
    let along = dot(normal, r[1]);
    if abs(along) < 1e-30 {
        return p;
    }
    return r[0] + r[1] * (dot(normal, p - r[0]) / along);
}

// The part of a ray in the part kept, and the faces it crosses there.
struct Span {
    hit: bool,
    t_in: f32,
    t_out: f32,
    // the face entered, and whether it is the cut
    normal: vec3<f32>,
    cut: bool,
    // the face left
    exit_normal: vec3<f32>,
    exit_cut: bool,
};

// Where the ray `ro + t rd` crosses the grid's box, cut by the clip.
fn span(ro: vec3<f32>, rd: vec3<f32>) -> Span {
    let lo = u.origin.xyz;
    let hi = lo + vec3<f32>(u.dims.xyz) * u.origin.w;
    let inv = 1.0 / rd;
    let ta = (lo - ro) * inv;
    let tb = (hi - ro) * inv;
    let near = min(ta, tb);
    let far = max(ta, tb);
    var s: Span;
    s.t_in = max(max(near.x, near.y), near.z);
    s.t_out = min(min(far.x, far.y), far.z);
    // the face entered: the box's along the axis whose slab is entered last, or the cut
    var axis = 0u;
    if near.y >= near.x && near.y >= near.z {
        axis = 1u;
    } else if near.z >= near.x && near.z >= near.y {
        axis = 2u;
    }
    s.normal = -sign(rd[axis]) * unit(axis);
    s.cut = false;
    // the face left: the box's along the axis whose slab is left first, or the cut
    var exit_axis = 0u;
    if far.y <= far.x && far.y <= far.z {
        exit_axis = 1u;
    } else if far.z <= far.x && far.z <= far.y {
        exit_axis = 2u;
    }
    s.exit_normal = sign(rd[exit_axis]) * unit(exit_axis);
    s.exit_cut = false;
    if u.look.w > 0.5 {
        let along = dot(u.clip.xyz, rd);
        let room = u.clip.w - dot(u.clip.xyz, ro);
        if abs(along) < 1e-30 {
            if room < 0.0 {
                s.t_out = s.t_in;
            }
        } else if along > 0.0 {
            if room / along < s.t_out {
                s.t_out = room / along;
                s.exit_normal = u.clip.xyz;
                s.exit_cut = true;
            }
        } else if room / along > s.t_in {
            s.t_in = room / along;
            s.normal = u.clip.xyz;
            s.cut = true;
        }
    }
    s.hit = s.t_out > s.t_in && s.t_in >= 0.0;
    return s;
}

// The rays a side which measure how much of a pixel at the outline the part kept covers.
const COVER_RAYS: u32 = 6u;

@fragment
fn fs_main(in: VertexOut) -> FragmentOut {
    // the part kept is convex: a pixel whose corners it covers is covered. At its outline the
    // share of the pixel's rays which meet it is the pixel's share of its colour, the point
    // coloured on the ray at the pixel's centre, or on one which meets it nearest to that
    let half_px = 1.0 / u.lod.zw;
    var r = ray(in.ndc);
    var at = span(r[0], r[1]);
    var covered = 1.0;
    // the nearest of the outline's points in the pixel (t)
    var t_edge = 1e30;
    var corners = 0u;
    for (var i = 0u; i < 4u; i = i + 1u) {
        let c = vec2<f32>(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
        let edge = ray(in.ndc + c * half_px);
        corners = corners + u32(span(edge[0], edge[1]).hit);
    }
    if corners == 0u && !at.hit {
        discard;
    }
    if corners < 4u {
        var met = 0u;
        var nearest = 1e9;
        let centre_hit = at.hit;
        for (var i = 0u; i < COVER_RAYS * COVER_RAYS; i = i + 1u) {
            let cell = vec2<f32>(f32(i % COVER_RAYS), f32(i / COVER_RAYS)) + 0.5;
            let c = cell / f32(COVER_RAYS) * 2.0 - 1.0;
            let other = ray(in.ndc + c * half_px);
            let there = span(other[0], other[1]);
            if there.hit {
                met = met + 1u;
                t_edge = min(t_edge, there.t_in);
                if !centre_hit && dot(c, c) < nearest {
                    nearest = dot(c, c);
                    r = other;
                    at = there;
                }
            }
        }
        if met == 0u {
            discard;
        }
        covered = f32(met) / f32(COVER_RAYS * COVER_RAYS);
    }
    let ro = r[0];
    let rd = r[1];
    let dir = normalize(rd);
    let t_in = at.t_in;
    let t_out = at.t_out;
    var normal = at.normal;
    var cut = at.cut;
    let see_through = u.face.x < 1.0;
    var t_face = t_in;
    if u.face.z > 0.5 {
        t_face = t_out;
        normal = at.exit_normal;
        cut = at.exit_cut;
    }
    if cut && u.face.y < 0.5 {
        discard;
    }
    let p = ro + rd * t_face;
    // a hair inside the part kept, so that a face on a voxel's border takes the voxel inside
    let inside = p - normal * (u.origin.w * 1e-3);
    let distance = select(1.0, max(length(p - u.eye.xyz), 1e-3), u.eye.w > 0.5);
    // no finer than the finest level held at this time (face.w)
    let ideal = max(log2(distance / (u.origin.w * u.lod.y)) + u.lod.x, u.face.w);
    let want = u32(clamp(floor(ideal + 1e-6), 0.0, f32(u.dims.w - 1u)));
    let s = fetch(voxel0(inside), want);
    if !s.found {
        discard;
    }
    var out: FragmentOut;
    if is_nan(s.stored) && see_through {
        discard;
    }
    if is_nan(s.stored) {
        // through the voxels without a value to the first with one
        let size = u.origin.w * f32(1u << s.level);
        let step = size * 0.5 / length(rd);
        var t = t_in;
        var last = vec3<i32>(floor(s.v));
        var floor_t = t_out;
        var hit = false;
        var hit_normal = normal;
        var stored = 0.0;
        for (var i = 0u; i < LUMEN_STEPS; i = i + 1u) {
            t = t + step;
            if t >= t_out {
                break;
            }
            let q = fetch(voxel0(ro + rd * t), want);
            if !q.found {
                break;
            }
            let cell = vec3<i32>(floor(q.v));
            if !is_nan(q.stored) {
                hit = true;
                stored = q.stored;
                floor_t = t;
                // the face crossed into this voxel
                let crossed = cell != last;
                var best = -1.0;
                for (var a = 0u; a < 3u; a = a + 1u) {
                    if crossed[a] && abs(dir[a]) > best {
                        best = abs(dir[a]);
                        hit_normal = -sign(rd[a]) * unit(a);
                    }
                }
                break;
            }
            last = cell;
        }
        if u.lumen.a > 0.0 {
            out.colour = u.lumen * covered;
            out.depth = depth_of(ro + rd * floor_t);
            return out;
        }
        if !hit {
            discard;
        }
        let rgb = colour(place_stored(stored));
        out.colour = vec4<f32>(lit(rgb, hit_normal, dir), 1.0) * covered;
        out.depth = depth_of(ro + rd * floor_t);
        return out;
    }
    var rgb = colour(place_stored(s.stored));
    if u.scale.w > 0.5 {
        // 1 px lines inside the lower borders of the voxels on the face, antialiased: the
        // voxels a pixel across, from the neighbouring pixels' points on the face
        let px = 2.0 / u.lod.zw;
        let level_size = f32(1u << s.level);
        let dx = voxel0(on_face(in.ndc + vec2<f32>(px.x, 0.0), p, normal)) / level_size - s.v;
        let dy = voxel0(on_face(in.ndc + vec2<f32>(0.0, px.y), p, normal)) / level_size - s.v;
        var cover = 0.0;
        for (var a = 0u; a < 3u; a = a + 1u) {
            if abs(normal[a]) < 0.999 {
                let per_px = length(vec2<f32>(dx[a], dy[a]));
                if per_px > 0.0 && 1.0 / per_px >= EDGE_MIN_PX * 0.999 {
                    let d = fract(s.v[a]) / per_px;
                    cover = max(cover, clamp(min(d + 0.5, 1.0) - max(d - 0.5, 0.0), 0.0, 1.0));
                }
            }
        }
        rgb = mix(rgb, vec3<f32>(0.0), EDGE_ALPHA * cover);
    }
    if !cut {
        rgb = lit(rgb, normal, dir);
    }
    let opacity = clamp(u.face.x, 0.0, 1.0) * covered;
    out.colour = vec4<f32>(rgb * opacity, opacity);
    var at_depth = p;
    if covered < 1.0 && !see_through {
        // a pixel of the outline lies a pixel's width before it, so that a line along the edge
        // itself (the grid's box) is not drawn over some of its pixels
        let width = distance / u.lod.y / length(rd);
        at_depth = ro + rd * max(min(t_edge, t_face) - width, 0.0);
    }
    out.depth = depth_of(at_depth);
    return out;
}

// Tubes: each piece a capsule of its radius, ray cast in the box around it (its back faces, so a
// camera inside the box still sees it), its depth the hit's. The pieces of a large set too narrow
// on the screen to show their round are strips facing the camera, shaded as cylinders. A box and a clip cut them: where
// the ray meets the kept part first on a cut face, that face is drawn (the cap). As lines, each
// piece a line from end to end. Coloured by tree or by value, lit as meshes are.

struct Uniforms {
    view_proj: mat4x4<f32>,
    // xyz: the eye (w 1, perspective) or the view's direction (w 0, orthographic)
    eye: vec4<f32>,
    // the half-space the clip keeps: m . p <= c as (m, c)
    clip: vec4<f32>,
    // the box kept; lo.w: 1 clipped; hi.w: the opacity
    lo: vec4<f32>,
    hi: vec4<f32>,
    // x: 1 by value, y: 1 log, z: the value of the first colour, w: of the last
    look: vec4<f32>,
    // x: the colour map's row, z: the size of a pixel in the world (orthographic), or per unit
    // of distance from the eye (perspective)
    look2: vec4<f32>,
    // x: the trees shown, a bit each
    trees: vec4<u32>,
    // the depth of the planes which cut, on the screen: that at a pixel p is xyz . (p.x, p.y, 1);
    // w 1, or 0 for a plane seen edge on. The low faces of the box (x, y, z), the high ones, the
    // clip
    cuts: array<vec4<f32>, 7>,
    // the trees' colours, linear
    colours: array<vec4<f32>, 32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var colormaps: texture_2d<f32>;
@group(0) @binding(2) var linear_clamp: sampler;

const COLORMAP_ROWS: f32 = 6.0;
const AMBIENT: f32 = 0.4;
// The least width of a tube on the screen, px.
const MIN_WIDTH_PX: f32 = 1.0;
const DIFFUSE: f32 = 0.6;
// The radii, px, up to which a cap is drawn by its share of each pixel it is near, and from which
// on it is drawn whole in the pixels whose middle it covers, as the bodies are.
const BY_SHARE_PX: f32 = 1.0;
const WHOLE_PX: f32 = 2.0;
// How far a cap is drawn in front of the cut face it lies on, in depth: as a surface on another
// (fem.wgsl), less than the lines on a surface (glyphs.wgsl), which are drawn over it.
const ON_SURFACE: f32 = 1e-5;
// How far the cap of a tree is drawn in front of the next tree's, in depth (of the first eight
// trees, whose first is still behind the lines): caps which cross lie at one depth.
const TREE_STEP: f32 = 1e-6;
// The places across a pixel, px from its middle, at which a narrow cap's share is taken: those of
// equal weight of a smooth window three pixels wide (the quadratic B-spline). A dot smaller than a
// pixel is spread over its neighbours by it, wherever in a pixel it lies: over a pixel's square
// alone, one which lies in the middle of a pixel would fill it, a lone bright speck.
const NEAR: array<f32, 6> = array<f32, 6>(-0.7063, -0.3529, -0.1117, 0.1117, 0.3529, 0.7063);
// How far the farthest of those places is from the pixel's middle.
const REACH_PX: f32 = 1.0;
// Where a piece not drawn is put: past the near plane, so nothing of it is rasterised.
const NOWHERE: vec4<f32> = vec4<f32>(0.0, 0.0, -2.0, 1.0);

struct Piece {
    @location(0) a_radius: vec4<f32>,
    @location(1) b: vec3<f32>,
    @location(2) tree: u32,
    @location(3) value: f32,
};

struct TubeOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) @interpolate(flat) a_radius: vec4<f32>,
    @location(2) @interpolate(flat) b: vec3<f32>,
    @location(3) @interpolate(flat) tree: u32,
    @location(4) @interpolate(flat) value: f32,
    // of a narrow piece which a plane may cut: its own radius, the radius within which its cap
    // is near a pixel, and how far it is on its way to a wide one (0 to 1); else 0
    @location(5) @interpolate(flat) narrow: vec3<f32>,
    // 1 where no plane may cut the piece: all of its capsule is kept
    @location(6) @interpolate(flat) whole: u32,
    // its colour, sRGB (lit there): found once a piece, not once a pixel
    @location(7) @interpolate(flat) srgb: vec3<f32>,
};

struct LineOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    // its colour, linear
    @location(1) @interpolate(flat) rgb: vec3<f32>,
};

fn shown(tree: u32) -> bool {
    return tree < 32u && ((u.trees.x >> tree) & 1u) == 1u;
}

// The unit vector along `axis` (0, 1 or 2): no vector is written by a variable index (FXC).
fn unit(axis: u32) -> vec3<f32> {
    return vec3<f32>(f32(axis == 0u), f32(axis == 1u), f32(axis == 2u));
}

// Whether a plane (of the box or the clip) may cut the piece `a`-`b` of radius `r`.
fn may_be_cut(a: vec3<f32>, b: vec3<f32>, r: f32) -> bool {
    let past = any(min(a, b) - r < u.lo.xyz) || any(max(a, b) + r > u.hi.xyz);
    let m = u.clip.xyz;
    return past || (u.lo.w > 0.5 && max(dot(m, a), dot(m, b)) + r * length(m) > u.clip.w);
}

// Whether all of the piece `a`-`b` of radius `r` lies on the side a plane cuts away.
fn cut_away(a: vec3<f32>, b: vec3<f32>, r: f32) -> bool {
    let past = any(max(a, b) + r < u.lo.xyz) || any(min(a, b) - r > u.hi.xyz);
    let m = u.clip.xyz;
    return past || (u.lo.w > 0.5 && min(dot(m, a), dot(m, b)) - r * length(m) > u.clip.w);
}

// A corner of the box around a piece (`corner`'s bit 0: the end, bit 1 and 2: the sides; the
// host's indices make twelve triangles of them, turning counter-clockwise seen from outside).
@vertex
fn vs_tube(@builtin(vertex_index) corner: u32, p: Piece) -> TubeOut {
    return boxed(corner, p, false);
}

// As `vs_tube`, of the pieces a plane may cut alone: of pieces narrow enough to be drawn flat,
// which `vs_flat` leaves to this.
@vertex
fn vs_tube_cut(@builtin(vertex_index) corner: u32, p: Piece) -> TubeOut {
    return boxed(corner, p, true);
}

// The size of a pixel at the piece `a`-`b`, in the world: in perspective at its far end.
fn pixel_at(a: vec3<f32>, b: vec3<f32>) -> f32 {
    var per_px = u.look2.z;
    if u.eye.w > 0.5 {
        per_px = per_px * max(distance(a, u.eye.xyz), distance(b, u.eye.xyz));
    }
    return per_px;
}

// Whether a plane may cut the piece `a`-`b` of radius `r` or its cap's reach, where a pixel is
// `per_px`: what parts the pieces drawn flat from those among them drawn as capsules.
fn cut_or_near(a: vec3<f32>, b: vec3<f32>, r: f32, per_px: f32) -> bool {
    return may_be_cut(a, b, r + REACH_PX * per_px);
}

fn boxed(c: u32, p: Piece, cut_alone: bool) -> TubeOut {
    var out: TubeOut;
    out.a_radius = p.a_radius;
    out.b = p.b;
    out.tree = p.tree;
    out.value = p.value;
    out.narrow = vec3<f32>(0.0);
    out.whole = 0u;
    out.srgb = vec3<f32>(0.0);
    if !shown(p.tree) {
        out.position = NOWHERE;
        out.world = vec3<f32>(0.0);
        return out;
    }
    let a = p.a_radius.xyz;
    // a piece thinner than a pixel is drawn a pixel wide, or it would be dotted: it would miss
    // the pixels' centres along it (in perspective at its far end, so all of it is solid)
    let per_px = pixel_at(a, p.b);
    if cut_alone && !cut_or_near(a, p.b, p.a_radius.w, per_px) {
        out.position = NOWHERE;
        out.world = vec3<f32>(0.0);
        return out;
    }
    var radius = max(p.a_radius.w, MIN_WIDTH_PX * 0.5 * per_px);
    out.a_radius = vec4<f32>(a, radius);
    // the caps of a narrow piece are drawn by their share of the pixels they are near
    if p.a_radius.w < WHOLE_PX * per_px {
        let reach = p.a_radius.w + REACH_PX * per_px;
        // (only where a plane may cut it: the rest, nearly all of a large tree, is met once)
        if may_be_cut(a, p.b, reach) {
            let wide = smoothstep(BY_SHARE_PX, WHOLE_PX, p.a_radius.w / per_px);
            out.narrow = vec3<f32>(p.a_radius.w, reach, wide);
            radius = reach;
        }
    }
    if cut_away(a, p.b, radius) {
        out.position = NOWHERE;
        out.world = vec3<f32>(0.0);
        return out;
    }
    out.whole = u32(!may_be_cut(a, p.b, radius));
    out.srgb = to_srgb(colour(p.tree, p.value));
    // a margin so the box's faces never touch the capsule's silhouette
    let r = radius * 1.02 + 1e-4;
    let along = p.b - a;
    let len = length(along);
    var axis_u = vec3<f32>(1.0, 0.0, 0.0);
    if len > 1e-6 {
        axis_u = along / len;
    }
    let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(axis_u.x) < 0.9);
    let axis_v = normalize(cross(axis_u, helper));
    let axis_w = cross(axis_u, axis_v);
    let end = select(a - axis_u * r, p.b + axis_u * r, (c & 1u) == 1u);
    let sv = select(-r, r, (c & 2u) == 2u);
    let sw = select(-r, r, (c & 4u) == 4u);
    let world = end + axis_v * sv + axis_w * sw;
    out.world = world;
    out.position = u.view_proj * vec4<f32>(world, 1.0);
    return out;
}

struct FlatOut {
    @builtin(position) position: vec4<f32>,
    // across the strip, -1 to 1, and along it from its middle, in radii
    @location(0) at: vec2<f32>,
    // its colour, sRGB (lit there)
    @location(1) @interpolate(flat) srgb: vec3<f32>,
    // how far the axis is turned from the line of sight (0 along it, 1 across it), and half the
    // length of the axis as seen, in radii
    @location(2) @interpolate(flat) turned: vec2<f32>,
};

// A piece as a strip facing the camera, as wide and as long on the screen as its capsule (its
// caps with it), as near as the capsule's front: `vi` 0 to 3, a triangle strip. Of the pieces
// no plane may cut: the others are left to `vs_tube_cut`, which draws their caps.
@vertex
fn vs_flat(@builtin(vertex_index) vi: u32, p: Piece) -> FlatOut {
    var out: FlatOut;
    out.srgb = vec3<f32>(0.0);
    out.at = vec2<f32>(0.0);
    out.turned = vec2<f32>(1.0, 0.0);
    let a = p.a_radius.xyz;
    let per_px = pixel_at(a, p.b);
    if !shown(p.tree) || cut_or_near(a, p.b, p.a_radius.w, per_px) {
        out.position = NOWHERE;
        return out;
    }
    out.srgb = to_srgb(colour(p.tree, p.value));
    // a pixel wide at least, as the capsules are
    let radius = max(p.a_radius.w, MIN_WIDTH_PX * 0.5 * per_px);
    // towards the eye
    var to = -u.eye.xyz;
    if u.eye.w > 0.5 {
        to = u.eye.xyz - 0.5 * (a + p.b);
    }
    to = normalize(to);
    // the axis as seen: across the line of sight
    let along = p.b - a;
    let len = length(along);
    var on = along - to * dot(along, to);
    let seen = length(on);
    let half = 0.5 * seen / radius;
    if seen > 1e-5 * max(len, radius) {
        on = on / seen;
        out.turned = vec2<f32>(seen / len, half);
    } else {
        // seen end on: a square about it
        let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(to.x) < 0.9);
        on = normalize(cross(to, helper));
        out.turned = vec2<f32>(0.0, half);
    }
    let side = cross(on, to);
    let last = (vi & 1u) == 1u;
    let end = select(a - on * radius, p.b + on * radius, last);
    let across = select(-1.0, 1.0, (vi & 2u) == 2u);
    out.at = vec2<f32>(across, select(-1.0 - half, 1.0 + half, last));
    out.position = u.view_proj * vec4<f32>(end + side * (across * radius) + to * radius, 1.0);
    return out;
}

@vertex
fn vs_line(@builtin(vertex_index) vi: u32, p: Piece) -> LineOut {
    var out: LineOut;
    out.rgb = colour(p.tree, p.value);
    let world = select(p.a_radius.xyz, p.b, vi == 1u);
    out.world = world;
    if !shown(p.tree) {
        out.position = NOWHERE;
        return out;
    }
    out.position = u.view_proj * vec4<f32>(world, 1.0);
    return out;
}

fn is_nan(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u;
}

fn place(v: f32) -> f32 {
    let lo = u.look.z;
    let hi = u.look.w;
    // a range of no width, linear or log: 0, 0.5 or 1 below, at or above it (`Scale::map`)
    if hi == lo {
        return select(select(0.5, 0.0, v < lo), 1.0, v > lo);
    }
    if u.look.y > 0.5 {
        if v <= lo {
            return 0.0;
        }
        return log(v / lo) / log(hi / lo);
    }
    return (v - lo) / (hi - lo);
}

// The colour of a piece of tree `tree` and value `value`, linear: by its value, or without one
// by its tree.
fn colour(tree: u32, value: f32) -> vec3<f32> {
    if u.look.x > 0.5 && !is_nan(value) {
        let x = (0.5 + 255.0 * clamp(place(value), 0.0, 1.0)) / 256.0;
        let row = (u.look2.x + 0.5) / COLORMAP_ROWS;
        return textureSampleLevel(colormaps, linear_clamp, vec2<f32>(x, row), 0.0).rgb;
    }
    return u.colours[min(tree, 31u)].rgb;
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

// The first point of the capsule `pa`-`pb` of radius `r` along the ray (`rd` of length 1); -1
// where the ray misses it (after Inigo Quilez).
fn capsule(ro: vec3<f32>, rd: vec3<f32>, pa: vec3<f32>, pb: vec3<f32>, r: f32) -> f32 {
    let ba = pb - pa;
    let oa = ro - pa;
    let baba = dot(ba, ba);
    let bard = dot(ba, rd);
    let baoa = dot(ba, oa);
    let rdoa = dot(rd, oa);
    let oaoa = dot(oa, oa);
    let a = baba - bard * bard;
    // the body, unless the ray runs along the axis
    if a > 1e-9 * max(baba, 1e-12) {
        let b = baba * rdoa - baoa * bard;
        let c = baba * oaoa - baoa * baoa - r * r * baba;
        let h = b * b - a * c;
        if h < 0.0 {
            return -1.0;
        }
        let t = (-b - sqrt(h)) / a;
        let y = baoa + t * bard;
        if y > 0.0 && y < baba {
            return t;
        }
        let oc = select(ro - pb, oa, y <= 0.0);
        return sphere(oc, rd, r);
    }
    // along the axis: the cap the ray meets first
    let oc = select(ro - pb, oa, bard > 0.0);
    return sphere(oc, rd, r);
}

fn sphere(oc: vec3<f32>, rd: vec3<f32>, r: f32) -> f32 {
    let b = dot(rd, oc);
    let c = dot(oc, oc) - r * r;
    let h = b * b - c;
    if h < 0.0 {
        return -1.0;
    }
    return -b - sqrt(h);
}

// The capsule's normal at `p` on its surface.
fn capsule_normal(p: vec3<f32>, pa: vec3<f32>, pb: vec3<f32>, r: f32) -> vec3<f32> {
    let ba = pb - pa;
    let h = clamp(dot(p - pa, ba) / max(dot(ba, ba), 1e-20), 0.0, 1.0);
    return (p - pa - ba * h) / r;
}

// How far `p` lies from the axis `pa`-`pb`.
fn off_axis(p: vec3<f32>, pa: vec3<f32>, pb: vec3<f32>) -> f32 {
    let ba = pb - pa;
    return distance(p, pa + ba * clamp(dot(p - pa, ba) / max(dot(ba, ba), 1e-20), 0.0, 1.0));
}

struct Lit {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// Where a ray first meets what is kept of a capsule.
struct Met {
    // whether it does
    found: bool,
    t: f32,
    // whether on a plane which cuts it, which one of `cuts`, and that plane's normal
    cut: bool,
    face: u32,
    normal: vec3<f32>,
};

fn meet(ro: vec3<f32>, rd: vec3<f32>, pa: vec3<f32>, pb: vec3<f32>, r: f32) -> Met {
    var met = Met(false, 0.0, false, 0u, vec3<f32>(0.0));
    let t0 = capsule(ro, rd, pa, pb, r);
    if t0 < 0.0 {
        return met;
    }
    // where the ray leaves the capsule: the first point seen from past it, the other way
    let far = t0 + length(pb - pa) + 2.0 * r + 1.0;
    var ta = t0;
    var tb = far - capsule(ro + rd * far, -rd, pa, pb, r);
    // the box
    for (var k = 0u; k < 3u; k = k + 1u) {
        if abs(rd[k]) < 1e-12 {
            if ro[k] < u.lo[k] || ro[k] > u.hi[k] {
                return met;
            }
        } else {
            let s0 = (u.lo[k] - ro[k]) / rd[k];
            let s1 = (u.hi[k] - ro[k]) / rd[k];
            let enter = min(s0, s1);
            let leave = max(s0, s1);
            if enter > ta {
                ta = enter;
                met.cut = true;
                met.normal = -sign(rd[k]) * unit(k);
                met.face = select(k + 3u, k, rd[k] > 0.0);
            }
            tb = min(tb, leave);
        }
    }
    // the clip
    if u.lo.w > 0.5 {
        let m = u.clip.xyz;
        let d0 = dot(m, ro) - u.clip.w;
        let dd = dot(m, rd);
        if abs(dd) < 1e-12 {
            if d0 > 0.0 {
                return met;
            }
        } else {
            let tp = -d0 / dd;
            if dd > 0.0 {
                tb = min(tb, tp);
            } else if tp > ta {
                ta = tp;
                met.cut = true;
                met.normal = normalize(m);
                met.face = 6u;
            }
        }
    }
    met.found = ta <= tb;
    met.cut = met.cut && met.found;
    met.t = ta;
    return met;
}

// The share of the pixel of the ray `ro`, `rd` which the cap of the capsule on the plane through
// `hit` across `n` covers: of 16 places over it, or for a `narrow` piece of 36 about it (`NEAR`).
fn cap_share(
    ro: vec3<f32>, rd: vec3<f32>, hit: vec3<f32>, n: vec3<f32>,
    pa: vec3<f32>, pb: vec3<f32>, r: f32, narrow: bool,
) -> f32 {
    // the screen's axes in the world, and the size of a pixel there at the hit
    let m = transpose(u.view_proj);
    var px = u.look2.z;
    if u.eye.w > 0.5 {
        px = px * dot(hit - ro, normalize(m[3].xyz));
    }
    // well inside the cap (nearly all of a wide one): farther from its edge than the places are
    // from the hit, on a plane seen at an angle
    let inside = r - off_axis(hit, pa, pb);
    if inside * abs(dot(n, rd)) > select(1.0, 2.0, narrow) * px {
        return 1.0;
    }
    // a pixel's step to the right and up, on the plane along the ray (over a pixel or two the rays
    // are parallel)
    let right = normalize(m[0].xyz) * px;
    let up = normalize(m[1].xyz) * px;
    let on_right = right - rd * (dot(n, right) / dot(n, rd));
    let on_up = up - rd * (dot(n, up) / dot(n, rd));
    // the hit and the steps from the axis' start, and how far along the axis they go
    let ba = pb - pa;
    let per = ba / max(dot(ba, ba), 1e-20);
    let at = hit - pa;
    let go = vec3<f32>(dot(at, per), dot(on_right, per), dot(on_up, per));
    var covered = 0.0;
    let side = select(4u, 6u, narrow);
    for (var i = 0u; i < side; i = i + 1u) {
        let y = select((f32(i) - 1.5) * 0.25, NEAR[i], narrow);
        let row = at + on_up * y;
        let row_go = go.x + go.z * y;
        for (var j = 0u; j < side; j = j + 1u) {
            let x = select((f32(j) - 1.5) * 0.25, NEAR[j], narrow);
            let off = row + on_right * x - ba * clamp(row_go + go.y * x, 0.0, 1.0);
            covered += select(0.0, 1.0, dot(off, off) <= r * r);
        }
    }
    return covered / f32(side * side);
}

@fragment
fn fs_tube(in: TubeOut) -> Lit {
    let pa = in.a_radius.xyz;
    let r = in.a_radius.w;
    let pb = in.b;
    var ro: vec3<f32>;
    var rd: vec3<f32>;
    if u.eye.w > 0.5 {
        ro = u.eye.xyz;
        rd = normalize(in.world - ro);
    } else {
        // an orthographic ray starts just before the piece: from as far as the longest piece of
        // the set is long, the hit on a short one would be rounded to a visible grain
        rd = normalize(u.eye.xyz);
        let wide = max(r, in.narrow.y);
        ro = in.world - rd * (distance(pa, pb) + 6.0 * wide);
    }
    // a piece no plane may cut (nearly all of a large tree): where the ray meets its capsule,
    // without the planes
    if in.whole == 1u {
        let t = capsule(ro, rd, pa, pb, r);
        if t < 0.0 {
            discard;
        }
        let hit = ro + rd * t;
        let clip = u.view_proj * vec4<f32>(hit, 1.0);
        let depth = clip.z / clip.w;
        if depth < 0.0 || depth > 1.0 {
            discard;
        }
        let n = capsule_normal(hit, pa, pb, r);
        let light = AMBIENT + DIFFUSE * abs(dot(normalize(n), rd));
        let rgb = to_linear(in.srgb * light);
        var out: Lit;
        out.colour = vec4<f32>(rgb * u.hi.w, u.hi.w);
        out.depth = depth;
        return out;
    }
    // a narrow piece is met as far out as its cap is near a pixel, and the cap is drawn by the
    // share of the pixel it covers: whole in each pixel whose middle it covers (or a pixel wide,
    // as the body of a thin piece is) it would be a bright speck on the cut face
    let narrow = in.narrow.y > 0.0;
    var share = 1.0;
    var met = meet(ro, rd, pa, pb, select(r, in.narrow.y, narrow));
    if met.cut {
        let on_cap = ro + rd * met.t;
        let own = select(r, in.narrow.x, narrow);
        let exact = cap_share(ro, rd, on_cap, met.normal, pa, pb, own, narrow);
        // a wide piece cut at its tip or its side may have a cap smaller than a pixel too: one
        // which covers less than half of a pixel whose middle it covers (at an edge, or it would
        // be more) fades with what it covers
        let whole = select(0.0, min(1.0, 2.0 * exact), !narrow || off_axis(on_cap, pa, pb) <= own);
        // from the one to the other as the radius grows, so no radius is a step
        share = mix(exact, whole, select(1.0, in.narrow.z, narrow));
    }
    // off its cap a narrow piece is its body, a pixel wide at least
    if narrow && met.found && (!met.cut || share == 0.0) {
        share = 1.0;
        met = meet(ro, rd, pa, pb, r);
        met.found = met.found && !met.cut;
    }
    if !met.found || share == 0.0 {
        discard;
    }
    let cut = met.cut;
    let hit = ro + rd * met.t;
    var n = met.normal;
    if !cut {
        n = capsule_normal(hit, pa, pb, r);
    }
    let clip = u.view_proj * vec4<f32>(hit, 1.0);
    var depth = clip.z / clip.w;
    // a cap's depth is its plane's at the pixel, the same to the last bit for every piece: of
    // the caps of a tree which cover one pixel the last piece's is drawn. That of the hit differs
    // by the rounding of each piece's own ray, and the caps would mix pixel by pixel.
    if cut {
        let plane = u.cuts[met.face];
        if plane.w > 0.5 {
            depth = dot(plane.xyz, vec3<f32>(in.position.xy, 1.0));
        }
    }
    if depth < 0.0 || depth > 1.0 {
        discard;
    }
    // a cap on the cut face is unlit, as the tissue's cut face is: its colours the legend's
    let light = select(AMBIENT + DIFFUSE * abs(dot(normalize(n), rd)), 1.0, cut);
    let rgb = to_linear(in.srgb * light);
    let opacity = u.hi.w * share;
    var out: Lit;
    out.colour = vec4<f32>(rgb * opacity, opacity);
    let lift = ON_SURFACE + TREE_STEP * f32(7u - min(in.tree, 7u));
    // a cap lies on the tissue's cut face (or its boundary at the box): in front of it, or the
    // two would show by turns, pixel by pixel; of caps which cross, the lowest tree's in front
    out.depth = select(depth, max(depth - lift, 0.0), cut);
    return out;
}

// A strip shaded as the cylinder it stands for, lit from the eye: no ray is cast, no pixel left
// out and the depth is the strip's own, so what lies behind another is not shaded at all.
@fragment
fn fs_flat(in: FlatOut) -> @location(0) vec4<f32> {
    // how far its surface faces the eye: the cylinder's, past its ends too (a piece of a tree is
    // joined to the next, whose body is seen there), or where it is more the sphere's about an
    // end (all there is of a piece seen end on)
    let across = 1.0 - in.at.x * in.at.x;
    let half = in.turned.y;
    let from_end = min(abs(in.at.y + half), abs(in.at.y - half));
    let body = in.turned.x * sqrt(max(across, 0.0));
    let cap = sqrt(max(across - from_end * from_end, 0.0));
    let light = AMBIENT + DIFFUSE * max(body, cap);
    let rgb = to_linear(in.srgb * light);
    let opacity = u.hi.w;
    return vec4<f32>(rgb * opacity, opacity);
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    let p = in.world;
    if any(p < u.lo.xyz) || any(p > u.hi.xyz) {
        discard;
    }
    if u.lo.w > 0.5 && dot(u.clip.xyz, p) > u.clip.w {
        discard;
    }
    let opacity = u.hi.w;
    return vec4<f32>(in.rgb * opacity, opacity);
}

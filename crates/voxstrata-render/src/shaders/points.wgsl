// Points: each a sphere impostor of a size on the screen (the layer's, or smaller in a dense
// set, of which a part alone may be drawn), a square facing the camera whose
// pixels inside its circle are shaded as a sphere lit by the light at the camera, its depth the
// sphere's (so points pass through tubes and each other as spheres do). Coloured by their label,
// their value, or one colour; a clip keeps the points on its kept side whole.

struct Uniforms {
    view_proj: mat4x4<f32>,
    // xyz: the eye (w 1, perspective) or the view's direction (w 0, orthographic)
    eye: vec4<f32>,
    // the half-space the clip keeps: m . p <= c as (m, c)
    clip: vec4<f32>,
    // x: the radius in pixels, y: world units per pixel (at a distance of 1 in perspective),
    // z: 1 clipped, w: the opacity
    size: vec4<f32>,
    // x: 2 / the view's width, y: 2 / its height, z: how coloured (0 label, 1 value, 2 one),
    // w: the colour map's row
    view: vec4<f32>,
    // x: 1 log, y: the value of the first colour, z: of the last, w: 1 for a set of which a part
    // may be drawn (0: all are)
    scale: vec4<f32>,
    // the camera's forward direction (xyz)
    forward: vec4<f32>,
    // how dense the set may be drawn. The square of the radius, px, at which the points cover
    // their share of the set's place on the screen is x * (the box's faces as seen) / d^2 +
    // y / d + z, d the distance along the view (1 orthographic); w: the least radius, px
    dense: vec4<f32>,
    // xyz: the areas of the faces of the box around the set, across x, y and z; w: the radius,
    // px, under which a point is drawn in one pass, without a rim
    faces: vec4<f32>,
    // x: the labels drawn, a bit each (a label past 31 always)
    labels: vec4<u32>,
    // the colours by label (or the one colour first), linear
    colours: array<vec4<f32>, 32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var colormaps: texture_2d<f32>;
@group(0) @binding(2) var linear_clamp: sampler;

const COLORMAP_ROWS: f32 = 6.0;
const AMBIENT: f32 = 0.4;
const DIFFUSE: f32 = 0.6;
// The colour of a label past those given, and of a point without a value (linear).
const NONE: vec3<f32> = vec3<f32>(0.25, 0.25, 0.25);
// Where a point not drawn is put: past the near plane, so nothing of it is rasterised.
const NOWHERE: vec4<f32> = vec4<f32>(0.0, 0.0, -2.0, 1.0);
// The step between the fronts of points at one place by label, in radii (past the depth
// buffer's step at a distant view), for the first labels: the labels past them are drawn as the
// last.
const TIE: f32 = 0.02;
const TIED: u32 = 8u;

// The corners of the square, as two triangles.
const CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
);

struct Point {
    @location(0) at: vec3<f32>,
    @location(1) label: u32,
    @location(2) value: f32,
    // where it stands among the points of its part of the set, 0 to 1
    @location(3) rank: f32,
};

struct Out {
    @builtin(position) position: vec4<f32>,
    // the place in the square, -1 to 1 each way (1.0 a little past the circle, for the edge)
    @location(0) corner: vec2<f32>,
    @location(1) @interpolate(flat) centre: vec3<f32>,
    // the sphere's radius in world units
    @location(2) @interpolate(flat) radius: f32,
    @location(3) @interpolate(flat) colour: vec3<f32>,
    // how far its front is put back from the eye, in radii: points at one place (the ends of
    // several trees) are drawn in one order, the lowest label in front, never mixed pixel by
    // pixel
    @location(4) @interpolate(flat) back: f32,
    // its radius on the screen, px
    @location(5) @interpolate(flat) px: f32,
};

fn is_nan(x: f32) -> bool {
    return (bitcast<u32>(x) & 0x7fffffffu) > 0x7f800000u;
}

fn place(v: f32) -> f32 {
    let lo = u.scale.y;
    let hi = u.scale.z;
    // a range of no width, linear or log: 0, 0.5 or 1 below, at or above it (`Scale::map`)
    if hi == lo {
        return select(select(0.5, 0.0, v < lo), 1.0, v > lo);
    }
    if u.scale.x > 0.5 {
        if v <= lo {
            return 0.0;
        }
        return log(v / lo) / log(hi / lo);
    }
    return (v - lo) / (hi - lo);
}

// The colour of a point of label `label` and value `value`, linear.
fn colour(label: u32, value: f32) -> vec3<f32> {
    let by = u.view.z;
    if by < 0.5 {
        if label >= 32u {
            return NONE;
        }
        return u.colours[label].rgb;
    }
    if by < 1.5 {
        if is_nan(value) {
            return NONE;
        }
        let x = (0.5 + 255.0 * clamp(place(value), 0.0, 1.0)) / 256.0;
        let row = (u.view.w + 0.5) / COLORMAP_ROWS;
        return textureSampleLevel(colormaps, linear_clamp, vec2<f32>(x, row), 0.0).rgb;
    }
    return u.colours[0].rgb;
}

// The square a little larger than the circle, for its antialiased edge.
const MARGIN: f32 = 1.25;

@vertex
fn vs_point(@builtin(vertex_index) vi: u32, p: Point) -> Out {
    return placed(vi, p, false);
}

// The points with a rim: one drawn in one pass has none.
@vertex
fn vs_rim(@builtin(vertex_index) vi: u32, p: Point) -> Out {
    return placed(vi, p, true);
}

fn placed(vi: u32, p: Point, rim: bool) -> Out {
    var out: Out;
    let corner = CORNERS[vi] * MARGIN;
    out.corner = corner;
    out.centre = p.at;
    out.colour = colour(p.label, p.value);
    out.back = TIE * f32(min(p.label, TIED));
    out.px = 0.0;
    let hidden = p.label < 32u && ((u.labels.x >> p.label) & 1u) == 0u;
    // how far the point is along the view, and how the box's faces are seen from it
    var far = 1.0;
    var seen = abs(u.forward.xyz);
    if u.eye.w > 0.5 {
        far = max(dot(p.at - u.eye.xyz, u.forward.xyz), 1e-6);
        seen = abs(normalize(p.at - u.eye.xyz));
    }
    // of a dense set the points are smaller, and past the least radius a part of them is
    // drawn: the first of its part's (shuffled) order, more of them the nearer the view
    let fit = u.dense.x * dot(seen, u.faces.xyz) / (far * far) + u.dense.y / far + u.dense.z;
    let least = u.dense.w;
    let left_out = u.scale.w > 0.5 && p.rank >= fit / (least * least);
    let px = clamp(sqrt(fit), least, u.size.x);
    if hidden || left_out || (rim && px < u.faces.w)
        || (u.size.z > 0.5 && dot(u.clip.xyz, p.at) > u.clip.w) {
        out.position = NOWHERE;
        out.radius = 0.0;
        return out;
    }
    out.px = px;
    let clip = u.view_proj * vec4<f32>(p.at, 1.0);
    // world units per pixel at the point: in perspective, by its distance along the view
    let per_px = u.size.y * far;
    out.radius = px * per_px;
    let offset = corner * px * u.view.xy * clip.w;
    out.position = vec4<f32>(clip.xy + offset, clip.zw);
    return out;
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

struct Lit {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

// The part of the square the circle covers at this pixel, for its antialiased edge.
fn covered(corner: vec2<f32>, px: f32) -> f32 {
    // a pixel's width in the square's units
    let aa = max(1.0 / max(px, 0.5), 1e-3);
    return 1.0 - smoothstep(1.0 - aa, 1.0 + aa, length(corner));
}

// A point see-through: all of it, writing no depth.
@fragment
fn fs_point(in: Out) -> Lit {
    let coverage = covered(in.corner, in.px);
    if coverage <= 0.0 {
        discard;
    }
    return lit(in, coverage, false);
}

// An opaque point's inside, the pixels it covers whole: these alone write depth.
@fragment
fn fs_inside(in: Out) -> Lit {
    // (a point too small for a rim: the pixels it covers half of, all of it in this pass)
    if covered(in.corner, in.px) < select(1.0, 0.5, in.px < u.faces.w) {
        discard;
    }
    return lit(in, 1.0, false);
}

// An opaque point's antialiased edge, once everything opaque is drawn: first its depth alone,
// then its colour where it is the nearest rim (`Part::Rims`). A rim's depth is its sphere's
// silhouette's, so that of two points at one place the rims of the one in front are nearer
// all around it.
@fragment
fn fs_edge(in: Out) -> Lit {
    let coverage = covered(in.corner, in.px);
    if coverage <= 0.0 || coverage >= 1.0 {
        discard;
    }
    return lit(in, coverage, true);
}

// The point lit as a sphere at this pixel, its depth the sphere's front there (on its `rim`,
// its silhouette's).
fn lit(in: Out, coverage: f32, rim: bool) -> Lit {
    let d2 = dot(in.corner, in.corner);
    // the sphere's normal towards the camera (z) and in the screen's plane (xy)
    let nz = sqrt(max(1.0 - min(d2, 1.0), 0.0));
    let light = AMBIENT + DIFFUSE * nz;
    let rgb = to_linear(to_srgb(in.colour) * light);
    // the sphere's front at this pixel: towards the eye by nz radii
    var towards = -u.forward.xyz;
    if u.eye.w > 0.5 {
        towards = normalize(u.eye.xyz - in.centre);
    }
    let bulge = select(nz, 0.0, rim);
    let front = in.centre + towards * (in.radius * (bulge - in.back));
    let clip = u.view_proj * vec4<f32>(front, 1.0);
    let depth = clip.z / clip.w;
    if depth < 0.0 || depth > 1.0 {
        discard;
    }
    let alpha = u.size.w * coverage;
    var out: Lit;
    out.colour = vec4<f32>(rgb * alpha, alpha);
    out.depth = depth;
    return out;
}

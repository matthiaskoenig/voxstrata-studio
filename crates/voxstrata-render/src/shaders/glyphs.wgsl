// Segments of a width in pixels (pressure lines, flow lines, the strokes of arrows): each a quad
// along its two ends on the screen, a pixel wider than the line for its antialiased edge; one
// colour, or its value's in a colour map. Where a segment goes on into another the bend is round,
// and each pixel there is of the segment on its side of the line which halves the angle: whole,
// and drawn once, see-through too. Drawn just in front of a surface they lie on (a slice's
// plane, a cut face). Never a vector's component written by a dynamic index (Direct3D's FXC).

struct Uniforms {
    view_proj: mat4x4<f32>,
    // the target's size in pixels, the line's width, its opacity
    viewport: vec4<f32>,
    // the colour (linear, not premultiplied)
    colour: vec4<f32>,
    // by value (1) or not, log (1) or linear, the scale's ends
    look: vec4<f32>,
    // the colour map's row, where on the map the scale starts
    look2: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var colormaps: texture_2d<f32>;
@group(0) @binding(2) var linear_clamp: sampler;

const COLORMAP_ROWS: f32 = 6.0;

struct Out {
    @builtin(position) position: vec4<f32>,
    // the ends on the screen, pixels
    @location(0) @interpolate(flat) ends: vec4<f32>,
    @location(1) @interpolate(flat) value: f32,
    // from each end towards the other end of the segment it goes on into, on the screen, of
    // length 1; 0 where it goes on into none
    @location(2) @interpolate(flat) on: vec4<f32>,
};

// The place of a point of clip space on the screen, pixels.
fn on_screen(p: vec4<f32>) -> vec2<f32> {
    return (vec2<f32>(0.5, -0.5) * p.xy / p.w + 0.5) * u.viewport.xy;
}

// `v` of length 1; 0 where it has none.
fn direction(v: vec2<f32>) -> vec2<f32> {
    let l = length(v);
    if l < 1e-6 {
        return vec2<f32>(0.0);
    }
    return v / l;
}

// The direction on the screen from `origin` to the point `p` of the world; 0 where it is none
// (NaN) or behind the eye.
fn towards(origin: vec2<f32>, p: vec3<f32>) -> vec2<f32> {
    if is_nan(p.x) {
        return vec2<f32>(0.0);
    }
    let q = u.view_proj * vec4<f32>(p, 1.0);
    if q.w <= 0.0 {
        return vec2<f32>(0.0);
    }
    return direction(on_screen(q) - origin);
}

// The depth at `ndc` on the screen of the plane through the point `at` of the world, `p` in clip
// space, across `normal`; that of `p` where there is no normal or the plane is seen edge on. A
// corner of a line's quad lies off the line on the screen: at the line's own depth it would be
// behind the surface on the side towards the eye, and half of the line hidden.
fn depth_on(ndc: vec2<f32>, at: vec3<f32>, p: vec4<f32>, normal: vec3<f32>) -> f32 {
    let depth = p.z / p.w;
    if all(normal == vec3<f32>(0.0)) {
        return depth;
    }
    // two directions in the plane, of the size of what is seen
    let helper = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(normal.x) > 0.7);
    let e = normalize(cross(normal, helper));
    let f = normalize(cross(normal, e));
    let pe = u.view_proj * vec4<f32>(e, 0.0);
    let pf = u.view_proj * vec4<f32>(f, 0.0);
    // the point p + s pe + t pf at ndc: two equations linear in s and t
    let c0 = pe.xy - ndc * pe.w;
    let c1 = pf.xy - ndc * pf.w;
    let r = ndc * p.w - p.xy;
    let det = c0.x * c1.y - c0.y * c1.x;
    // (a plane within about a degree of the view: no depth of use)
    if abs(det) < 0.02 * length(c0) * length(c1) || det == 0.0 {
        return depth;
    }
    let s = (r.x * c1.y - r.y * c1.x) / det;
    let t = (c0.x * r.y - c0.y * r.x) / det;
    let q = p + s * pe + t * pf;
    if q.w <= 0.0 {
        return depth;
    }
    return clamp(q.z / q.w, 0.0, 1.0);
}

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @location(0) a: vec3<f32>,
    @location(1) b: vec3<f32>,
    @location(2) value: f32,
    @location(3) before: vec3<f32>,
    @location(4) after: vec3<f32>,
    @location(5) normal: vec3<f32>,
) -> Out {
    // the quad's corners: along (0 or 1), aside (-1 or 1)
    let along = select(0.0, 1.0, vertex == 1u || vertex == 2u || vertex == 4u);
    let aside = select(-1.0, 1.0, vertex == 2u || vertex == 4u || vertex == 5u);
    var pa = u.view_proj * vec4<f32>(a, 1.0);
    var pb = u.view_proj * vec4<f32>(b, 1.0);
    // an end behind the near plane has no place on the screen: the line starts at the plane, and
    // goes on into nothing there
    let cut_a = pa.z < 0.0 && pb.z > 0.0;
    let cut_b = pb.z < 0.0 && pa.z > 0.0;
    let near = pa.z / (pa.z - pb.z);
    let at_near = mix(pa, pb, near);
    var from_a = a;
    var from_b = b;
    if cut_a {
        pa = at_near;
        from_a = mix(a, b, near);
    }
    if cut_b {
        pb = at_near;
        from_b = mix(a, b, near);
    }
    let sa = on_screen(pa);
    let sb = on_screen(pb);
    var d = direction(sb - sa);
    if all(d == vec2<f32>(0.0)) {
        d = vec2<f32>(1.0, 0.0);
    }
    let n = vec2<f32>(-d.y, d.x);
    let half = 0.5 * u.viewport.z + 1.0;
    let on = vec4<f32>(
        select(towards(sa, before), vec2<f32>(0.0), cut_a),
        select(towards(sb, after), vec2<f32>(0.0), cut_b),
    );
    var p = mix(pa, pb, along);
    // past an end which goes on, for the bend
    let bends = select(any(on.xy != vec2<f32>(0.0)), any(on.zw != vec2<f32>(0.0)), along > 0.5);
    let past = select(0.0, half, bends) * (2.0 * along - 1.0);
    // a pixel is 2 / size in normalized device units, y up
    let off = (n * aside * half + d * past) * vec2<f32>(2.0, -2.0) / u.viewport.xy;
    let ndc = p.xy / p.w + off;
    let end = select(from_a, from_b, along > 0.5);
    p = vec4<f32>(ndc * p.w, depth_on(ndc, end, p, normal) * p.w, p.w);
    // in front of the surface the line lies on
    p.z = p.z - 2e-5 * p.w;
    var out: Out;
    out.position = p;
    out.ends = vec4<f32>(sa, sb);
    out.on = on;
    out.value = value;
    return out;
}

fn place(v: f32) -> f32 {
    let lo = u.look.z;
    let hi = u.look.w;
    // a range of no width, linear or log: 0, 0.5 or 1 below, at or above it (`Scale::map`)
    if hi == lo {
        return select(select(0.5, 0.0, v < lo), 1.0, v > lo);
    }
    if u.look.y > 0.5 {
        if v <= lo || lo <= 0.0 {
            return 0.0;
        }
        return log(v / lo) / log(hi / lo);
    }
    return (v - lo) / (hi - lo);
}

fn is_nan(v: f32) -> bool {
    return !(v == v);
}

// Whether the pixel `q` from the end of a segment is of the one it goes on into: it lies nearer
// the direction `on` of that one than its own, `d`. On the line between them one of the two has it.
fn of_other(q: vec2<f32>, d: vec2<f32>, on: vec2<f32>) -> bool {
    if all(on == vec2<f32>(0.0)) {
        return false;
    }
    let more = d - on;
    let side = dot(q, more);
    if side == 0.0 {
        return more.x < 0.0 || (more.x == 0.0 && more.y < 0.0);
    }
    return side < 0.0;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let p = in.position.xy;
    let a = in.ends.xy;
    let b = in.ends.zw;
    var d = direction(b - a);
    if all(d == vec2<f32>(0.0)) {
        d = vec2<f32>(1.0, 0.0);
    }
    if of_other(p - a, d, in.on.xy) || of_other(p - b, -d, in.on.zw) {
        discard;
    }
    // how far off the line, pixels: past an end from the end
    let along = dot(p - a, d);
    let past = along - clamp(along, 0.0, length(b - a));
    let off = length(vec2<f32>(dot(p - a, vec2<f32>(-d.y, d.x)), past));
    let coverage = clamp(0.5 * u.viewport.z + 0.5 - off, 0.0, 1.0);
    var rgb = u.colour.rgb;
    if u.look.x > 0.5 && !is_nan(in.value) {
        let t = u.look2.y + (1.0 - u.look2.y) * clamp(place(in.value), 0.0, 1.0);
        let x = (0.5 + 255.0 * t) / 256.0;
        let row = (u.look2.x + 0.5) / COLORMAP_ROWS;
        rgb = textureSampleLevel(colormaps, linear_clamp, vec2<f32>(x, row), 0.0).rgb;
    }
    let alpha = u.colour.a * u.viewport.w * coverage;
    if alpha <= 0.0 {
        discard;
    }
    return vec4<f32>(rgb * alpha, alpha);
}

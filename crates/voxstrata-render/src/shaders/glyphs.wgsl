// Segments of a width in pixels (pressure lines, flow lines, the strokes of arrows): each a quad
// along its two ends on the screen, a pixel wider than the line for its antialiased edge; one
// colour, or its value's in a colour map. Drawn just in front of a surface they lie on (a slice's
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

const COLORMAP_ROWS: f32 = 5.0;

struct Out {
    @builtin(position) position: vec4<f32>,
    // across the line, in pixels from its middle
    @location(0) across: f32,
    @location(1) value: f32,
};

@vertex
fn vs_main(
    @builtin(vertex_index) vertex: u32,
    @location(0) a: vec3<f32>,
    @location(1) b: vec3<f32>,
    @location(2) value: f32,
) -> Out {
    // the quad's corners: along (0 or 1), aside (-1 or 1)
    let along = select(0.0, 1.0, vertex == 1u || vertex == 2u || vertex == 4u);
    let aside = select(-1.0, 1.0, vertex == 2u || vertex == 4u || vertex == 5u);
    let pa = u.view_proj * vec4<f32>(a, 1.0);
    let pb = u.view_proj * vec4<f32>(b, 1.0);
    let size = u.viewport.xy;
    let sa = pa.xy / pa.w * size * 0.5;
    let sb = pb.xy / pb.w * size * 0.5;
    var d = sb - sa;
    if length(d) < 1e-6 {
        d = vec2<f32>(1.0, 0.0);
    }
    d = normalize(d);
    let n = vec2<f32>(-d.y, d.x);
    let half = 0.5 * u.viewport.z + 1.0;
    var p = mix(pa, pb, along);
    // a pixel is 2 / size in normalized device units
    p = vec4<f32>(p.xy + n * aside * half * 2.0 / size * p.w, p.z, p.w);
    // in front of the surface the line lies on
    p.z = p.z - 2e-5 * p.w;
    var out: Out;
    out.position = p;
    out.across = aside * half;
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

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let coverage = clamp(0.5 * u.viewport.z + 0.5 - abs(in.across), 0.0, 1.0);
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

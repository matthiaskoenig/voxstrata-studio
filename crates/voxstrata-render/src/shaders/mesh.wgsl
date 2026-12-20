// A mesh in one colour, lit by a light at the camera on either side of its faces (ambient plus
// Lambert, adding up to 1: a face turned to the camera shows the colour whole), scaling the
// colour as shown (sRGB), as the cutaway's boundary is lit; a clip discards the part cut away.

struct Uniforms {
    view_proj: mat4x4<f32>,
    // xyz: the eye (w 1, perspective) or the view's direction (w 0, orthographic)
    eye: vec4<f32>,
    // linear, premultiplied
    colour: vec4<f32>,
    // the half-space the clip keeps: m . p <= c as (m, c)
    clip: vec4<f32>,
    // x: 1 clipped, y: 1 lit
    flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;

const AMBIENT: f32 = 0.4;
const DIFFUSE: f32 = 0.6;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.position = u.view_proj * vec4<f32>(v.position, 1.0);
    out.world = v.position;
    out.normal = v.normal;
    return out;
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    if u.flags.x > 0.5 && dot(u.clip.xyz, in.world) > u.clip.w {
        discard;
    }
    if u.flags.y < 0.5 || u.colour.a <= 0.0 {
        return u.colour;
    }
    let dir = select(u.eye.xyz, normalize(in.world - u.eye.xyz), u.eye.w > 0.5);
    let n = in.normal;
    let len = length(n);
    var cosine = 0.0;
    if len > 0.0 {
        cosine = abs(dot(n / len, dir));
    }
    let light = AMBIENT + DIFFUSE * cosine;
    let rgb = to_linear(to_srgb(u.colour.rgb / u.colour.a) * light);
    return vec4<f32>(rgb * u.colour.a, u.colour.a);
}

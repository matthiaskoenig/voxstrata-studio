// The depth of one pixel of a depth texture, written as the colour of a pixel of a row of them:
// how a pick reads a layer's depth at the pixel picked (a depth texture is copied only whole).

@group(0) @binding(0) var depth: texture_depth_2d;

struct Probe {
    // x, y: the pixel read
    pixel: vec4<u32>,
}
@group(0) @binding(1) var<uniform> probe: Probe;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs() -> @location(0) vec4<f32> {
    let d = textureLoad(depth, vec2<i32>(probe.pixel.xy), 0);
    return vec4<f32>(d, 0.0, 0.0, 1.0);
}

// Draw a texture over the whole view (premultiplied alpha) with its depth: volumes marched at a
// lower resolution.

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var linear_clamp: sampler;
@group(0) @binding(2) var source_depth: texture_depth_2d;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VertexOut {
    let xy = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    var out: VertexOut;
    out.position = vec4<f32>(xy, 0.0, 1.0);
    out.uv = vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5);
    return out;
}

struct FragmentOut {
    @location(0) colour: vec4<f32>,
    @builtin(frag_depth) depth: f32,
};

@fragment
fn fs_main(in: VertexOut) -> FragmentOut {
    var out: FragmentOut;
    out.colour = textureSampleLevel(source, linear_clamp, in.uv, 0.0);
    // the depth of the low-resolution texel under this pixel (depths do not blend)
    let size = vec2<f32>(textureDimensions(source_depth));
    let texel = vec2<i32>(min(floor(in.uv * size), size - 1.0));
    out.depth = textureLoad(source_depth, texel, 0);
    return out;
}

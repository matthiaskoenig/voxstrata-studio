// The slide pass (slide.rs): one quad per part of a tile of the slide's pyramid, on the plane
// z = 0 of the world. A tile's texture has an apron of one texel on every side holding its
// neighbours' edge texels, so that filtering across a tile's border is that of one image.
//
// Magnified (a texel larger than a device pixel), each texel is drawn flat, with a transition of
// one device pixel centred on its edge: the slide's pixels stay sharp and where they are.
// Minified, plain bilinear filtering between the texels' centres. Then brightness and contrast
// (about the middle grey) on the colours as stored (sRGB), then the opacity; the target, sRGB,
// takes linear colours.

struct Uniforms {
    view_proj: mat4x4f,
    // brightness (-1 to 1, added), contrast (0 up, about the middle), opacity, and the push of
    // the depth behind what lies on z = 0 (clip z per w; 0 where the slide lies under all)
    look: vec4f,
}

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var tile_sampler: sampler;
@group(1) @binding(0) var tile: texture_2d<f32>;

struct Varyings {
    @builtin(position) position: vec4f,
    // the texture's texel coordinates (the apron included): texel k spans [k, k + 1)
    @location(0) texel: vec2f,
}

@vertex
fn vs_main(@location(0) position: vec2f, @location(1) texel: vec2f) -> Varyings {
    var out: Varyings;
    var clip = u.view_proj * vec4f(position, 0.0, 1.0);
    clip.z = min(clip.z + u.look.w * clip.w, clip.w);
    out.position = clip;
    out.texel = texel;
    return out;
}

fn to_linear(c: vec3f) -> vec3f {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3f(2.4));
    return select(high, low, c <= vec3f(0.04045));
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(tile));
    // between the centres of texels i and i + 1 at the fraction f; their edge at f = 1/2
    let s = in.texel - 0.5;
    let i = floor(s);
    let f = s - i;
    // texels per device pixel, at most 1: a minified texture is filtered bilinearly
    let w = clamp(fwidth(s), vec2f(1e-6), vec2f(1.0));
    let g = clamp((f - 0.5) / w + 0.5, vec2f(0.0), vec2f(1.0));
    let texel = textureSampleLevel(tile, tile_sampler, (i + g + 0.5) / size, 0.0);
    // a clear texel holds no colour (0, 0, 0, 0): of what is filtered the rest is taken alone
    if texel.a <= 0.0 {
        discard;
    }
    let stored = texel.rgb / texel.a;
    let adjusted = clamp((stored - 0.5) * u.look.y + 0.5 + u.look.x, vec3f(0.0), vec3f(1.0));
    let opacity = clamp(u.look.z, 0.0, 1.0) * texel.a;
    return vec4f(to_linear(adjusted) * opacity, opacity);
}

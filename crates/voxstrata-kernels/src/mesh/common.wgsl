// Shared by the mesh shaders (src/mesh/gpu.rs puts it before each): the index that is not there,
// the index of an invocation, and the vertices and cells of a mesh.

// The index that is not there: an item without a key, a cell without a value.
const NONE: u32 = 0xffffffffu;

// The index of an invocation of a dispatch of workgroups of 64, laid out along x and then y (a
// dispatch of more than 65535 workgroups wraps into y).
fn flat(gid: vec3<u32>, nwg: vec3<u32>) -> u32 {
    return gid.x + gid.y * nwg.x * 64u;
}

// The index of a workgroup of such a dispatch.
fn group_index(wg: vec3<u32>, nwg: vec3<u32>) -> u32 {
    return wg.x + wg.y * nwg.x;
}

// Corner k (0 to 3) of a cell.
fn corner(c: vec4<u32>, k: u32) -> u32 {
    switch (k) {
        case 0u: { return c.x; }
        case 1u: { return c.y; }
        case 2u: { return c.z; }
        default: { return c.w; }
    }
}

// Whether the value `v` is missing: NaN or infinite (all exponent bits set), by its bits: WGSL
// lets a compiler assume no float is NaN or infinite, so `v != v` may be folded away.
fn is_missing(v: f32) -> bool {
    return (bitcast<u32>(v) & 0x7f800000u) == 0x7f800000u;
}

// NaN, which WGSL has no constant for: made at run time, as a constant expression of NaN is
// an error in WebGPU (Tint), though not in naga.
fn nan() -> f32 {
    var bits = 0x7fc00000u;
    return bitcast<f32>(bits);
}

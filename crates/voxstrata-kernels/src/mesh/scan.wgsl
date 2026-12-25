// An exclusive prefix sum of u32 in place, in blocks of 1024 (256 invocations of 4): `blocks`
// sums each block and writes its total to `sums`; where there is more than one block the host
// sums `sums` the same way and `add` adds each block's offset back (src/mesh/gpu.rs).

struct Params {
    n: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read_write> data: array<u32>;
@group(0) @binding(2) var<storage, read_write> sums: array<u32>;

var<workgroup> scratch: array<u32, 256>;

@compute @workgroup_size(256)
fn blocks(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nwg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let block = group_index(wg, nwg);
    if (block * 1024u >= params.n) {
        return;
    }
    let first = block * 1024u + li * 4u;
    var v: array<u32, 4>;
    var own = 0u;
    for (var k = 0u; k < 4u; k++) {
        v[k] = 0u;
        if (first + k < params.n) {
            v[k] = data[first + k];
        }
        own += v[k];
    }
    scratch[li] = own;
    workgroupBarrier();
    // the inclusive sum of the 256 invocations' totals (Hillis and Steele)
    for (var s = 1u; s < 256u; s = s * 2u) {
        var add = 0u;
        if (li >= s) {
            add = scratch[li - s];
        }
        workgroupBarrier();
        scratch[li] = scratch[li] + add;
        workgroupBarrier();
    }
    var at = scratch[li] - own;
    for (var k = 0u; k < 4u; k++) {
        if (first + k < params.n) {
            data[first + k] = at;
        }
        at += v[k];
    }
    if (li == 255u) {
        sums[block] = scratch[255];
    }
}

@compute @workgroup_size(256)
fn add(
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(num_workgroups) nwg: vec3<u32>,
    @builtin(local_invocation_index) li: u32,
) {
    let block = group_index(wg, nwg);
    if (block * 1024u >= params.n) {
        return;
    }
    let offset = sums[block];
    for (var k = 0u; k < 4u; k++) {
        let i = block * 1024u + li * 4u + k;
        if (i < params.n) {
            data[i] += offset;
        }
    }
}

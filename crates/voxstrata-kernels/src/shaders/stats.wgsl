// The statistics of the 8^3 blocks of bricks of 64^3 texels: per block its least and greatest
// finite value and the number of finite texels. Workgroup (b, n) is block b of brick n.
// Texels come as their bits, so that a value which is not finite is told by its exponent and
// not by a comparison the compiler may assume away.

const BRICK: u32 = 64u;
const BLOCK: u32 = 8u;

struct BlockStats {
    lo: f32,
    hi: f32,
    finite: u32,
    pad: u32,
}

@group(0) @binding(0) var<storage, read> texels: array<u32>;
@group(0) @binding(1) var<storage, read_write> blocks: array<BlockStats>;

var<workgroup> w_lo: array<f32, 64>;
var<workgroup> w_hi: array<f32, 64>;
var<workgroup> w_n: array<u32, 64>;

@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    let block = wg.x;
    let brick = wg.y;
    let b = vec3<u32>(block % 8u, (block / 8u) % 8u, block / 64u) * BLOCK;
    let x = b.x + li % BLOCK;
    let y = b.y + li / BLOCK;
    var lo = bitcast<f32>(0x7f7fffffu);
    var hi = -lo;
    var n = 0u;
    for (var dz = 0u; dz < BLOCK; dz++) {
        let t = brick * BRICK * BRICK * BRICK + x + BRICK * (y + BRICK * (b.z + dz));
        let bits = texels[t];
        if ((bits & 0x7f800000u) != 0x7f800000u) {
            let v = bitcast<f32>(bits);
            lo = min(lo, v);
            hi = max(hi, v);
            n += 1u;
        }
    }
    w_lo[li] = lo;
    w_hi[li] = hi;
    w_n[li] = n;
    workgroupBarrier();
    for (var s = 32u; s > 0u; s = s / 2u) {
        if (li < s) {
            w_lo[li] = min(w_lo[li], w_lo[li + s]);
            w_hi[li] = max(w_hi[li], w_hi[li + s]);
            w_n[li] = w_n[li] + w_n[li + s];
        }
        workgroupBarrier();
    }
    if (li == 0u) {
        blocks[brick * 512u + block] = BlockStats(w_lo[0], w_hi[0], w_n[0], 0u);
    }
}

// Items grouped by key (src/mesh/gpu.rs): `count` counts the items of each bucket (the key's x)
// into `start`, which the host sums into where each bucket's items start; `scatter` lists them
// in `members`; `find` gives each item the least item of its key, how many have it and the
// greatest; `lookup` gives each asked key the least item which has it.

struct Params {
    n: u32,
    buckets: u32,
    asked: u32,
    pad: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> keys: array<vec4<u32>>;
@group(0) @binding(2) var<storage, read_write> start: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> cursor: array<atomic<u32>>;
@group(0) @binding(4) var<storage, read_write> members: array<u32>;
@group(0) @binding(5) var<storage, read_write> found: array<vec4<u32>>;
@group(0) @binding(6) var<storage, read> asked: array<vec4<u32>>;
@group(0) @binding(7) var<storage, read_write> hits: array<u32>;

@compute @workgroup_size(64)
fn count(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = flat(gid, nwg);
    if (i >= params.n) {
        return;
    }
    let k = keys[i].x;
    if (k != NONE) {
        atomicAdd(&start[k], 1u);
    }
}

@compute @workgroup_size(64)
fn scatter(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = flat(gid, nwg);
    if (i >= params.n) {
        return;
    }
    let k = keys[i].x;
    if (k != NONE) {
        members[atomicLoad(&start[k]) + atomicAdd(&cursor[k], 1u)] = i;
    }
}

@compute @workgroup_size(64)
fn find(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let i = flat(gid, nwg);
    if (i >= params.n) {
        return;
    }
    let k = keys[i];
    if (k.x == NONE) {
        found[i] = vec4<u32>(NONE, 0u, NONE, 0u);
        return;
    }
    var first = i;
    var last = i;
    var n = 0u;
    let end = atomicLoad(&start[k.x + 1u]);
    for (var s = atomicLoad(&start[k.x]); s < end; s++) {
        let m = members[s];
        if (all(keys[m].xyz == k.xyz)) {
            n += 1u;
            first = min(first, m);
            last = max(last, m);
        }
    }
    found[i] = vec4<u32>(first, n, last, 0u);
}

@compute @workgroup_size(64)
fn lookup(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let q = flat(gid, nwg);
    if (q >= params.asked) {
        return;
    }
    let k = asked[q];
    var hit = NONE;
    if (k.x < params.buckets) {
        let end = atomicLoad(&start[k.x + 1u]);
        for (var s = atomicLoad(&start[k.x]); s < end; s++) {
            let m = members[s];
            if (all(keys[m].xyz == k.xyz)) {
                hit = min(hit, m);
            }
        }
    }
    hits[q] = hit;
}

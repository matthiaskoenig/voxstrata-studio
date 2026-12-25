// Cell values averaged to the vertices (src/mesh/average.rs): `average` sums the values of each
// vertex's cells (listed by the host once per mesh, ascending) in ascending order, as the CPU
// does.

struct Params {
    vertices: u32,
    values: u32,
    pad0: u32,
    pad1: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
// per vertex where its cells start in `around`; after the last vertex the end
@group(0) @binding(1) var<storage, read> start: array<u32>;
@group(0) @binding(2) var<storage, read> around: array<u32>;
@group(0) @binding(3) var<storage, read> cell_of_value: array<u32>;
@group(0) @binding(4) var<storage, read> values: array<f32>;
@group(0) @binding(5) var<storage, read_write> means: array<f32>;

@compute @workgroup_size(64)
fn average(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let v = flat(gid, nwg);
    if (v >= params.vertices) {
        return;
    }
    var sum = 0.0;
    var n = 0u;
    let hi = start[v + 1u];
    for (var i = start[v]; i < hi; i++) {
        let index = cell_of_value[around[i]];
        if (index < params.values) {
            let value = values[index];
            if (!is_missing(value)) {
                sum += value;
                n += 1u;
            }
        }
    }
    if (n == 0u) {
        means[v] = nan();
    } else {
        means[v] = sum / f32(n);
    }
}

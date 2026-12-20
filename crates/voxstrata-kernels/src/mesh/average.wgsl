// Cell values averaged to the vertices (src/mesh/average.rs): the cells around each vertex are
// counted, listed (`incidence_count`, a sum by the host, `incidence_fill`) and sorted
// (`incidence_sort`) once per mesh; `average` sums the values of each vertex's cells in
// ascending order, as the CPU does.

struct Params {
    cells: u32,
    vertices: u32,
    corners: u32,
    values: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> cells: array<vec4<u32>>;
// per vertex: its cells, then where they start; after the last vertex the end
@group(0) @binding(2) var<storage, read_write> start: array<atomic<u32>>;
@group(0) @binding(3) var<storage, read_write> cursor: array<atomic<u32>>;
@group(0) @binding(4) var<storage, read_write> around: array<u32>;
@group(0) @binding(5) var<storage, read> cell_of_value: array<u32>;
@group(0) @binding(6) var<storage, read> values: array<f32>;
@group(0) @binding(7) var<storage, read_write> means: array<f32>;

@compute @workgroup_size(64)
fn incidence_count(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let c = flat(gid, nwg);
    if (c >= params.cells) {
        return;
    }
    let cell = cells[c];
    for (var k = 0u; k < params.corners; k++) {
        atomicAdd(&start[corner(cell, k)], 1u);
    }
}

@compute @workgroup_size(64)
fn incidence_fill(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let c = flat(gid, nwg);
    if (c >= params.cells) {
        return;
    }
    let cell = cells[c];
    for (var k = 0u; k < params.corners; k++) {
        let v = corner(cell, k);
        around[atomicLoad(&start[v]) + atomicAdd(&cursor[v], 1u)] = c;
    }
}

@compute @workgroup_size(64)
fn incidence_sort(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let v = flat(gid, nwg);
    if (v >= params.vertices) {
        return;
    }
    let lo = atomicLoad(&start[v]);
    let hi = atomicLoad(&start[v + 1u]);
    // insertion sort: a vertex has a few dozen cells
    for (var i = lo + 1u; i < hi; i++) {
        let x = around[i];
        var j = i;
        while (j > lo && around[j - 1u] > x) {
            around[j] = around[j - 1u];
            j -= 1u;
        }
        around[j] = x;
    }
}

@compute @workgroup_size(64)
fn average(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) nwg: vec3<u32>) {
    let v = flat(gid, nwg);
    if (v >= params.vertices) {
        return;
    }
    var sum = 0.0;
    var n = 0u;
    let hi = atomicLoad(&start[v + 1u]);
    for (var i = atomicLoad(&start[v]); i < hi; i++) {
        let index = cell_of_value[around[i]];
        if (index < params.values) {
            let value = values[index];
            if (!is_nan(value)) {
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

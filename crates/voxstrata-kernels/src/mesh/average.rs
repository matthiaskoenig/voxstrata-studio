//! Cell values averaged to the vertices: each vertex gets the mean of the values of the cells
//! around it which have one, so that a field of cells can be drawn and cut as a P1 field. The
//! sum runs over the cells in ascending order, in float32, on the CPU and the GPU alike.

use voxstrata_render::Gpu;

use super::gpu::Work;
use super::{GpuMesh, are_triangles};
use crate::Kernels;

/// The mean at each of `vertex_count` vertices of the values of the cells around it: cell `c`
/// has `values[cell_of_value[c]]`, none where that is [`crate::NO_INDEX`] or the value NaN. A vertex
/// without a value around it is NaN.
pub fn cell_to_vertex(
    cells: &[[u32; 4]],
    cell_of_value: &[u32],
    values: &[f32],
    vertex_count: usize,
) -> Vec<f32> {
    let corners = if are_triangles(cells) { 3 } else { 4 };
    let mut sum = vec![0.0f32; vertex_count];
    let mut count = vec![0u32; vertex_count];
    for (cell, &i) in cells.iter().zip(cell_of_value) {
        // NO_INDEX is past the values
        let Some(&value) = values.get(i as usize) else {
            continue;
        };
        if value.is_nan() {
            continue;
        }
        for &v in &cell[..corners] {
            sum[v as usize] += value;
            count[v as usize] += 1;
        }
    }
    sum.iter()
        .zip(&count)
        .map(|(&s, &n)| if n == 0 { f32::NAN } else { s / n as f32 })
        .collect()
}

/// The cells around each vertex on the GPU, ascending: those of vertex `v` from `start[v]` to
/// `start[v + 1]` in `cells`.
pub(crate) struct Incidence {
    start: wgpu::Buffer,
    cells: wgpu::Buffer,
}

impl Incidence {
    pub(crate) fn bytes(&self) -> u64 {
        self.start.size() + self.cells.size()
    }
}

/// The parameters of average.wgsl.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    cells: u32,
    vertices: u32,
    corners: u32,
    values: u32,
}

/// The entry points of average.wgsl.
pub(crate) const ENTRIES: &[&str] = &[
    "incidence_count",
    "incidence_fill",
    "incidence_sort",
    "average",
];

impl Kernels {
    /// The mean of the cell values around each vertex of `mesh`, as [`cell_to_vertex`] gives
    /// it.
    pub async fn cell_to_vertex(
        &self,
        gpu: &Gpu,
        mesh: &GpuMesh,
        cell_of_value: &[u32],
        values: &[f32],
    ) -> Vec<f32> {
        assert_eq!(
            cell_of_value.len(),
            mesh.cells.len(),
            "a value index per cell"
        );
        let programs = self.mesh_programs(gpu);
        let program = &programs.average;
        let vertices = mesh.vertices.len() as u32;
        if vertices == 0 {
            return Vec::new();
        }
        let params = Params {
            cells: mesh.cells.len() as u32,
            vertices,
            corners: if mesh.triangles() { 3 } else { 4 },
            values: values.len() as u32,
        };
        let incidence = mesh.incidence.get_or_init(|| {
            // made once, in a submission of its own
            let mut work = Work::new(gpu);
            let uniform = work.uniform(&params);
            let start = work.zeros("incidence start", u64::from(vertices) + 1, 4);
            let cursor = work.zeros("incidence cursor", u64::from(vertices), 4);
            let cells = work.zeros(
                "incidence cells",
                u64::from(params.cells * params.corners),
                4,
            );
            let cell = &mesh.cell_buffer;
            work.run(
                program,
                "incidence_count",
                &[(0, &uniform), (1, cell), (2, &start)],
                params.cells,
            );
            work.scan(&programs.plumbing, &start, vertices + 1);
            let bindings = [
                (0, &uniform),
                (1, cell),
                (2, &start),
                (3, &cursor),
                (4, &cells),
            ];
            work.run(program, "incidence_fill", &bindings, params.cells);
            let bindings = [(0, &uniform), (2, &start), (4, &cells)];
            work.run(program, "incidence_sort", &bindings, vertices);
            work.submit();
            Incidence { start, cells }
        });
        let mut work = Work::new(gpu);
        let uniform = work.uniform(&params);
        let index = work.upload("cell value index", cell_of_value);
        let value_buffer = work.upload("cell values", values);
        let out = work.zeros("vertex means", u64::from(vertices), 4);
        let bindings = [
            (0, &uniform),
            (2, &incidence.start),
            (4, &incidence.cells),
            (5, &index),
            (6, &value_buffer),
            (7, &out),
        ];
        work.run(program, "average", &bindings, vertices);
        work.read(&out, 0, vertices as usize).await
    }
}

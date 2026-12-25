//! Cell values averaged to the vertices: each vertex gets the mean of the values of the cells
//! around it which have one, so that a field of cells can be drawn and cut as a P1 field. The
//! sum runs over the cells in ascending order, in float32, on the CPU and the GPU alike.

use voxstrata_render::Gpu;

use super::gpu::{Work, upload};
use super::{GpuMesh, MeshError, are_triangles, check_cells, check_length, missing};
use crate::{Kernels, NO_INDEX};

/// The inputs of [`cell_to_vertex`] agree: a value index per cell, each [`NO_INDEX`] or one of
/// `values`.
fn check_values(cells: usize, cell_of_value: &[u32], values: &[f32]) -> Result<(), MeshError> {
    check_length("value indices", cells, cell_of_value.len())?;
    match cell_of_value
        .iter()
        .position(|&i| i != NO_INDEX && i as usize >= values.len())
    {
        Some(at) => Err(MeshError::Index {
            what: "cell value index",
            at,
            index: cell_of_value[at],
            bound: values.len(),
        }),
        None => Ok(()),
    }
}

/// The mean at each of `vertex_count` vertices of the values of the cells around it: cell `c`
/// has `values[cell_of_value[c]]`, none where that is [`NO_INDEX`] or the value is missing (NaN
/// or infinite). A vertex without a value around it is NaN. An error where `cell_of_value` is
/// not one per cell or names a value past `values`, or a cell names a vertex past
/// `vertex_count`.
pub fn cell_to_vertex(
    cells: &[[u32; 4]],
    cell_of_value: &[u32],
    values: &[f32],
    vertex_count: usize,
) -> Result<Vec<f32>, MeshError> {
    check_cells(cells, vertex_count)?;
    check_values(cells.len(), cell_of_value, values)?;
    let corners = if are_triangles(cells) { 3 } else { 4 };
    let mut sum = vec![0.0f32; vertex_count];
    let mut count = vec![0u32; vertex_count];
    for (cell, &i) in cells.iter().zip(cell_of_value) {
        if i == NO_INDEX || missing(values[i as usize]) {
            continue;
        }
        let value = values[i as usize];
        for &v in &cell[..corners] {
            sum[v as usize] += value;
            count[v as usize] += 1;
        }
    }
    Ok(sum
        .iter()
        .zip(&count)
        .map(|(&s, &n)| if n == 0 { f32::NAN } else { s / n as f32 })
        .collect())
}

/// The cells around each vertex, ascending: those of vertex `v` from `start[v]` to
/// `start[v + 1]` of `cells` (a counting sort, linear however many cells a vertex has).
fn incidence(cells: &[[u32; 4]], vertices: usize) -> (Vec<u32>, Vec<u32>) {
    let corners = if are_triangles(cells) { 3 } else { 4 };
    let mut start = vec![0u32; vertices + 1];
    for cell in cells {
        for &v in &cell[..corners] {
            start[v as usize + 1] += 1;
        }
    }
    for v in 0..vertices {
        start[v + 1] += start[v];
    }
    let mut next = start.clone();
    let mut around = vec![0u32; start[vertices] as usize];
    for (c, cell) in cells.iter().enumerate() {
        for &v in &cell[..corners] {
            around[next[v as usize] as usize] = c as u32;
            next[v as usize] += 1;
        }
    }
    (start, around)
}

/// The cells around each vertex on the GPU, ascending ([`incidence`]).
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
    vertices: u32,
    values: u32,
    pad: [u32; 2],
}

/// The entry points of average.wgsl.
pub(crate) const ENTRIES: &[&str] = &["average"];

impl Kernels {
    /// The mean of the cell values around each vertex of `mesh`, as [`cell_to_vertex`] gives
    /// it.
    pub async fn cell_to_vertex(
        &self,
        gpu: &Gpu,
        mesh: &GpuMesh,
        cell_of_value: &[u32],
        values: &[f32],
    ) -> Result<Vec<f32>, MeshError> {
        check_values(mesh.cells.len(), cell_of_value, values)?;
        let vertices = mesh.vertices.len() as u32;
        if vertices == 0 {
            return Ok(Vec::new());
        }
        let incidence = match mesh.incidence.get() {
            Some(incidence) => incidence,
            None => {
                // made once per mesh
                let (start, around) = incidence(&mesh.cells, mesh.vertices.len());
                let made = Incidence {
                    start: upload(gpu, "incidence start", &start)?,
                    cells: upload(gpu, "incidence cells", &around)?,
                };
                mesh.incidence.get_or_init(|| made)
            }
        };
        let program = &self.mesh_programs(gpu).average;
        let mut work = Work::new(gpu);
        let uniform = work.uniform(&Params {
            vertices,
            values: values.len() as u32,
            pad: [0; 2],
        });
        let index = work.upload("cell value index", cell_of_value)?;
        let value_buffer = work.upload("cell values", values)?;
        let out = work.zeros("vertex means", u64::from(vertices), 4)?;
        let bindings = [
            (0, &uniform),
            (1, &incidence.start),
            (2, &incidence.cells),
            (3, &index),
            (4, &value_buffer),
            (5, &out),
        ];
        work.run(program, "average", &bindings, vertices);
        Ok(work.read(&out, 0, vertices as usize).await)
    }
}

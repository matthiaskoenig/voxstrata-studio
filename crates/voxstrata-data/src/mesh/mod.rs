//! Finite element meshes: the triangles or tetrahedra of a run, its values over time behind
//! [`MeshSource`] (the mesh twin of [`crate::volume::BrickSource`]), and the [`Locator`] that
//! finds the cell a point lies in.

mod locate;

use std::sync::Arc;

pub use locate::{BucketGrid, Locator, PICK_ROUNDING_STEPS};

use crate::{BoxFuture, DataError};

/// The index that is not there: the fourth vertex of a triangle, the third of an edge, the cell
/// value of a cell whose element holds no cells.
pub const NO_INDEX: u32 = u32::MAX;

/// A mesh of triangles (2D) or tetrahedra (3D) in um, as a run writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FemMesh {
    /// The dimension: 2 (triangles) or 3 (tetrahedra).
    pub dim: u8,
    /// The vertices in um (z 0 in 2D).
    pub vertices: Vec<[f64; 3]>,
    /// The vertex indices of each cell; the fourth is [`NO_INDEX`] for a triangle.
    pub cells: Vec<[u32; 4]>,
    /// The coarse element id of each cell.
    pub element: Vec<u64>,
    /// The tags of the cells, by name: the indices of their cells, ascending.
    pub cell_tags: Vec<(String, Vec<u32>)>,
    /// The tags of the facets (triangles in 3D, edges in 2D), by name: the vertex indices of each
    /// facet, ascending; the third is [`NO_INDEX`] for an edge.
    pub facet_tags: Vec<(String, Vec<[u32; 3]>)>,
}

impl FemMesh {
    /// The lower and the upper corner of the box holding the vertices whose coordinates are all
    /// finite (both 0 without any).
    pub fn bounds(&self) -> [[f64; 3]; 2] {
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let finite = self
            .vertices
            .iter()
            .filter(|v| v.iter().all(|x| x.is_finite()));
        let mut any = false;
        for v in finite {
            any = true;
            for a in 0..3 {
                lo[a] = lo[a].min(v[a]);
                hi[a] = hi[a].max(v[a]);
            }
        }
        if any { [lo, hi] } else { [[0.0; 3]; 2] }
    }

    /// The vertices of a cell: 3 for a triangle, 4 for a tetrahedron.
    pub fn corners(&self) -> usize {
        if self.dim == 2 { 3 } else { 4 }
    }

    /// What a window needs to know of it without holding it.
    pub fn summary(&self) -> MeshSummary {
        MeshSummary {
            dim: self.dim,
            bounds: self.bounds(),
            vertices: self.vertices.len(),
            cells: self.cells.len(),
            facet_tags: self.facet_tags.iter().map(|(n, _)| n.clone()).collect(),
            edge: self.median_edge(),
        }
    }

    /// The median length of the cells' edges in um (the lower of the middle two), each edge
    /// counted once per cell holding it; an edge with a vertex that is not finite is left out.
    /// 0 for a mesh without an edge.
    pub fn median_edge(&self) -> f64 {
        let corners = self.corners();
        let mut lengths: Vec<f64> = Vec::with_capacity(self.cells.len() * 6);
        for cell in &self.cells {
            for a in 0..corners {
                for b in a + 1..corners {
                    let (Some(p), Some(q)) = (
                        self.vertices.get(cell[a] as usize),
                        self.vertices.get(cell[b] as usize),
                    ) else {
                        continue;
                    };
                    let length = (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>().sqrt();
                    if length.is_finite() {
                        lengths.push(length);
                    }
                }
            }
        }
        if lengths.is_empty() {
            return 0.0;
        }
        let middle = (lengths.len() - 1) / 2;
        *lengths.select_nth_unstable_by(middle, f64::total_cmp).1
    }
}

/// What a window needs to know of a mesh without holding it (where another thread makes its
/// pieces): its dimension, its box, its counts and the names of its facet tags.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MeshSummary {
    /// The dimension: 2 (triangles) or 3 (tetrahedra).
    pub dim: u8,
    /// The box of its vertices ([`FemMesh::bounds`]).
    pub bounds: [[f64; 3]; 2],
    /// The number of its vertices.
    pub vertices: usize,
    /// The number of its cells.
    pub cells: usize,
    /// The names of its facet tags, in order.
    pub facet_tags: Vec<String>,
    /// The median length of its cells' edges, um ([`FemMesh::median_edge`]): the edge of the
    /// voxels its volume is resampled into.
    pub edge: f64,
}

/// Where the values of a property are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Location {
    /// One per cell.
    Cell,
    /// One per vertex.
    Point,
}

/// What a variable of a mesh is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MeshVarKind {
    /// A field over time: a value per vertex (P1).
    Field,
    /// A value of the cells per element over time: a value per element which holds cells.
    CellValue,
    /// The steady perfusion pressure: a value per vertex.
    Pressure,
    /// A property fixed over the run.
    Property {
        /// Where its values are.
        location: Location,
    },
}

/// A variable of a mesh: what can colour it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MeshVar {
    /// Its name in the store (`glucose`, `mesh.volume`; `pressure` for the pressure).
    pub name: String,
    /// The units of its values ("mM"; empty: none said).
    pub units: String,
    /// What it is.
    pub kind: MeshVarKind,
    /// What it is, in a sentence, as the store describes it (empty: none said).
    pub description: String,
}

impl MeshVar {
    /// The key a [`MeshSource`] reads it by, unique among its variables (a field and a cell
    /// value may share a name): its path in the store, `fields/<name>`, `cells/<name>`,
    /// `flow/pressure` or `properties/<name>`.
    pub fn key(&self) -> String {
        match self.kind {
            MeshVarKind::Field => format!("fields/{}", self.name),
            MeshVarKind::CellValue => format!("cells/{}", self.name),
            MeshVarKind::Pressure => "flow/pressure".to_owned(),
            MeshVarKind::Property { .. } => format!("properties/{}", self.name),
        }
    }

    /// Whether its values change with time (a field or a cell value).
    pub fn timed(&self) -> bool {
        matches!(self.kind, MeshVarKind::Field | MeshVarKind::CellValue)
    }
}

/// A mesh with values over time, read on demand.
pub trait MeshSource: Send + Sync {
    /// The mesh.
    fn mesh(&self) -> Arc<FemMesh>;
    /// What a window needs to know of the mesh ([`FemMesh::summary`]): all a source whose mesh
    /// is held elsewhere knows of it.
    fn summary(&self) -> MeshSummary {
        self.mesh().summary()
    }
    /// The output times, in [`MeshSource::time_unit`] (written or not).
    fn times(&self) -> Vec<f64>;
    /// The unit of the output times: seconds, as result/4 writes them.
    fn time_unit(&self) -> String {
        "s".to_owned()
    }
    /// The number of leading output times written (all of them but in a store still being
    /// written): the values of a later time are [`DataError::NotWritten`].
    fn written(&self) -> u32;
    /// The variables: the fields, the cell values, the pressure, the properties.
    fn variables(&self) -> Vec<MeshVar>;
    /// The values of the variable of key `var` ([`MeshVar::key`]) at time index `time`, in
    /// float64: one per vertex of a field or the pressure, one per element with cells of a cell
    /// value (index them with [`MeshSource::cell_of_value`]), one per cell or vertex of a
    /// property. The pressure and the properties are the same at every time.
    fn values(&self, var: &str, time: u32) -> BoxFuture<'_, Result<Arc<[f64]>, DataError>>;
    /// The smallest and the largest finite value of `var` at time index `time`, or over the
    /// times written where `time` is `None`, as the store records them; `None` where there is
    /// none (no finite value, a time not written, a variable whose values were not read yet).
    fn extent(&self, var: &str, time: Option<u32>) -> Option<[f64; 2]>;
    /// Per cell of the mesh, the index of its value among the values of a cell value (those of
    /// its element); [`NO_INDEX`] where its element holds no cells.
    fn cell_of_value(&self) -> Arc<[u32]>;
    /// Read what the store says it has written again (true when there are more times).
    fn refresh(&self) -> BoxFuture<'_, Result<bool, DataError>>;
    /// The steady perfusion's mean velocity over each cell in um/s (z 0 in 2D), where the
    /// store has a perfusion and the source holds it; none by default (a source whose mesh is
    /// held elsewhere reads the velocity there).
    fn velocity(&self) -> Option<Arc<[[f64; 3]]>> {
        None
    }
    /// The largest speed of the steady perfusion's velocity in um/s ([`peak_speed`]), where the
    /// store has a perfusion; by default of [`MeshSource::velocity`] (a source whose mesh is held
    /// elsewhere says what the holder found).
    fn peak_speed(&self) -> Option<f64> {
        self.velocity().map(|v| peak_speed(&v))
    }
}

/// The largest speed of `velocity` (one vector per cell, um/s); 0 without one finite.
pub fn peak_speed(velocity: &[[f64; 3]]) -> f64 {
    velocity
        .iter()
        .map(|v| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt())
        .filter(|s| s.is_finite())
        .fold(0.0, f64::max)
}

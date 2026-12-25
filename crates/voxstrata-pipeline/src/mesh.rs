//! Finite element meshes made for drawing: the surface of a mesh (its boundary and the walls
//! inside it), its cuts by the slice's plane with the outlines of the walls on them, its
//! iso-surfaces, its values as the GPU draws them and its fields resampled into the bricks of a
//! volume.
//!
//! A [`MeshMaker`] makes them off the frame: natively on a thread of the host with the kernels'
//! CPU paths, in the browser with their GPU paths where the device holds the work (the CPU paths
//! otherwise). Both give the same triangles (the kernels' twins agree), so a picture does not
//! depend on where its geometry was made.
//!
//! A cut follows the kernels' rule: a vertex exactly on the plane is above it, so that a plane at
//! the mesh's lowest coordinate cuts nothing and one at its highest gives the top faces. The clip
//! of a surface keeps the same points ([`voxstrata_render::FemLayer`]); a face on the plane is
//! the cut's or the clipped surface's, never both ([`MeshMaker::cut`]).

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use voxstrata_data::mesh::{BucketGrid, FemMesh, Location, MeshVar, MeshVarKind, NO_INDEX};
pub use voxstrata_kernels::MeshError;
use voxstrata_kernels::{
    CellBuckets, Cut, GpuMesh, Kernels, MeshKernel, SURFACE_TAGS, boundary, cell_to_vertex,
    contours_on, cut, marching_tets, resample,
};
use voxstrata_render::volume::VolumeGrid;
use voxstrata_render::{Axis, FemGeometry, Gpu, TriMesh};

/// A segment of an outline, its ends in um.
pub type Segment = [[f32; 3]; 2];

thread_local! {
    /// The pieces of work on a mesh done on this thread.
    static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Count a piece of work on a mesh on this thread.
pub(crate) fn worked() {
    WORK.with(|w| w.set(w.get() + 1));
}

/// The pieces of work on a mesh (its copy for the kernels, surfaces, cuts, iso-surfaces, means,
/// interpolations, resampled bricks, contours, arrows and flow lines) done on the calling thread
/// so far: a host's tests see that its window's thread does none.
pub fn mesh_work_here() -> u64 {
    WORK.with(std::cell::Cell::get)
}

/// A mesh as the kernels take it: its vertices in float32, its cells and the faces (3D) or
/// edges (2D) of its facet tags.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshInput {
    /// 2 (triangles) or 3 (tetrahedra).
    pub dim: u8,
    /// The vertices, um.
    pub vertices: Vec<[f32; 3]>,
    /// The cells (the fourth index of a triangle [`NO_INDEX`]).
    pub cells: Vec<[u32; 4]>,
    /// The facets of each facet tag, in the mesh's order (tag `k` is bit `k` of a wall).
    pub facets: Vec<Vec<[u32; 3]>>,
}

impl MeshInput {
    /// The mesh `mesh` as the kernels take it.
    pub fn new(mesh: &FemMesh) -> MeshInput {
        worked();
        MeshInput {
            dim: mesh.dim,
            vertices: mesh.vertices.iter().map(|v| v.map(|x| x as f32)).collect(),
            cells: mesh.cells.clone(),
            facets: mesh.facet_tags.iter().map(|(_, f)| f.clone()).collect(),
        }
    }

    /// The walls the surface of a mesh of tetrahedra carries: each facet tag below
    /// [`SURFACE_TAGS`] with its faces.
    fn walls(&self) -> Vec<(u8, &[[u32; 3]])> {
        if self.dim != 3 {
            return Vec::new();
        }
        self.facets
            .iter()
            .enumerate()
            .take(SURFACE_TAGS as usize)
            .map(|(k, f)| (k as u8, f.as_slice()))
            .collect()
    }
}

/// A geometry made for drawing: the triangles of the surface of a mesh or of a cut, and what
/// the values and the outlines on it need.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MeshShape {
    /// The triangles. A surface's edges are its feature edges (where its faces fold, and its
    /// borders), a cut's those of the cells it crosses (each side once, no diagonal of a
    /// cell's cut).
    pub geometry: FemGeometry,
    /// Per position of a cut, the edge of the mesh it lies on (`[b, b]` at a vertex); empty
    /// for a surface, whose positions are the mesh's vertices.
    pub edge: Vec<[u32; 2]>,
    /// Per position of a cut, its weight on its edge: a P1 value there is
    /// `(1 - w) v[a] + w v[b]`.
    pub weight: Vec<f32>,
    /// The outlines of the facet tags on it, by tag: on a cut, where the walls cross its plane;
    /// on the surface of a mesh of triangles, the tagged edges themselves.
    pub outlines: Vec<Vec<Segment>>,
    /// Whether it is whole: false where the device held only a part of a cut.
    pub complete: bool,
}

impl MeshShape {
    /// The values `per_vertex` (one per vertex of the mesh) at the positions of the geometry:
    /// as they are on a surface, interpolated along their edges on a cut. A value missing at
    /// either end of an edge which a point does not lie on the end of is missing there.
    pub fn nodal(&self, per_vertex: &[f32]) -> Vec<f32> {
        worked();
        if self.edge.is_empty() {
            return per_vertex.to_vec();
        }
        let at = |i: u32| per_vertex.get(i as usize).copied().unwrap_or(f32::NAN);
        self.edge
            .iter()
            .zip(&self.weight)
            .map(|(&[a, b], &w)| {
                if a == b || w == 1.0 {
                    at(b)
                } else if w == 0.0 {
                    at(a)
                } else {
                    (1.0 - w) * at(a) + w * at(b)
                }
            })
            .collect()
    }

    /// The contour lines at `levels` of `values` (one per position, as [`MeshShape::nodal`]
    /// gives them) on its triangles (of a surface those of the boundary, not the walls inside):
    /// the pressure lines on a cut or a surface.
    pub fn contours(&self, values: &[f32], levels: &[f32]) -> Result<Vec<Segment>, MeshError> {
        worked();
        contours_on(
            &self.geometry.positions,
            &self.geometry.triangles[..self.geometry.boundary as usize],
            values,
            levels,
        )
    }
}

/// An iso-surface of a mesh's values.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct IsoShape {
    /// Its triangles, with normals towards the greater values.
    pub mesh: TriMesh,
    /// Whether it is whole: false where the device held only a part.
    pub complete: bool,
    /// The least and the largest finite value the mesh took; none without one.
    pub span: Option<[f32; 2]>,
}

/// Whether the GPU draws the values of variable `var` one per cell ([`drawn_values`]): those of
/// a cell value or a property of the cells.
pub fn drawn_per_cell(var: &MeshVar) -> bool {
    matches!(
        var.kind,
        MeshVarKind::CellValue
            | MeshVarKind::Property {
                location: Location::Cell
            }
    )
}

/// The values of variable `var` as the GPU draws them, from `raw` as the store holds them: one
/// per vertex of a field, the pressure or a property of the points; one per cell of a cell
/// value (`cell_of_value` places the value of each cell among those of `raw`, NaN where none)
/// or a property of the cells. Returns them in float32 and whether they are per cell.
pub fn drawn_values(var: &MeshVar, raw: &[f64], cell_of_value: &[u32]) -> (Vec<f32>, bool) {
    match var.kind {
        MeshVarKind::CellValue => (
            cell_of_value
                .iter()
                .map(|&i| {
                    if i == NO_INDEX {
                        f32::NAN
                    } else {
                        raw.get(i as usize).map_or(f32::NAN, |&v| v as f32)
                    }
                })
                .collect(),
            true,
        ),
        MeshVarKind::Property {
            location: Location::Cell,
        } => (raw.iter().map(|&v| v as f32).collect(), true),
        MeshVarKind::Field
        | MeshVarKind::Pressure
        | MeshVarKind::Property {
            location: Location::Point,
        } => (raw.iter().map(|&v| v as f32).collect(), false),
    }
}

/// The feature edges of `edges`.
fn features(edges: &[[u32; 2]], feature: &[bool]) -> Vec<[u32; 2]> {
    edges
        .iter()
        .zip(feature)
        .filter(|(_, f)| **f)
        .map(|(e, _)| *e)
        .collect()
}

/// The sides of the cells' cuts among `triangles` (each `cell_of` one cell): each side once, a
/// side two triangles of the same cell share (the diagonal of a cell's cut of four corners) not.
fn cut_edges(triangles: &[[u32; 3]], cell_of: &[u32]) -> Vec<[u32; 2]> {
    let mut sides: Vec<(u32, u32, u32)> = triangles
        .iter()
        .zip(cell_of)
        .flat_map(|(t, &c)| {
            [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])].map(|(a, b)| (a.min(b), a.max(b), c))
        })
        .collect();
    sides.sort_unstable();
    let mut out: Vec<[u32; 2]> = Vec::with_capacity(sides.len() / 2);
    let mut i = 0;
    while i < sides.len() {
        let (a, b, _) = sides[i];
        let mut j = i + 1;
        let mut diagonal = false;
        // (the sides of one edge are sorted by cell: a diagonal's two are side by side)
        while j < sides.len() && (sides[j].0, sides[j].1) == (a, b) {
            diagonal |= sides[j].2 == sides[j - 1].2;
            j += 1;
        }
        if !diagonal {
            out.push([a, b]);
        }
        i = j;
    }
    out
}

/// The triangles of `cut` which lie on its plane (each corner a vertex of the mesh) and are a
/// face of the boundary of `cells` (no other cell has them): the faces a clip keeping its plane
/// draws as the surface's.
fn faces_on_the_boundary(cut: &Cut, cells: &[[u32; 4]]) -> HashSet<usize> {
    let on_plane: Vec<(usize, [u32; 3])> = cut
        .triangles
        .iter()
        .enumerate()
        .filter_map(|(t, tri)| {
            let ends = tri.map(|p| cut.edge[p as usize]);
            ends.iter().all(|e| e[0] == e[1]).then(|| {
                let mut face = ends.map(|e| e[1]);
                face.sort_unstable();
                (t, face)
            })
        })
        .collect();
    if on_plane.is_empty() {
        return HashSet::new();
    }
    let wanted: HashSet<[u32; 3]> = on_plane.iter().map(|(_, f)| *f).collect();
    // how many cells have each face
    let mut count: std::collections::HashMap<[u32; 3], u32> = Default::default();
    for c in cells {
        for k in 0..4 {
            let mut f = [c[(k + 1) % 4], c[(k + 2) % 4], c[(k + 3) % 4]];
            f.sort_unstable();
            if wanted.contains(&f) {
                *count.entry(f).or_default() += 1;
            }
        }
    }
    on_plane
        .into_iter()
        .filter(|(_, f)| count.get(f).copied().unwrap_or(0) == 1)
        .map(|(t, _)| t)
        .collect()
}

/// `cut` as a shape: its triangles (without those of `drop`), the sides of the cells' cuts, and
/// the outlines of `input`'s walls on its plane across `axis` at `at`.
fn shape_of_cut(
    input: &MeshInput,
    mut cut: Cut,
    drop: &HashSet<usize>,
    axis: Axis,
    at: f32,
) -> Result<MeshShape, MeshError> {
    if !drop.is_empty() {
        let mut t = 0;
        cut.cell_of.retain(|_| {
            t += 1;
            !drop.contains(&(t - 1))
        });
        let mut t = 0;
        cut.triangles.retain(|_| {
            t += 1;
            !drop.contains(&(t - 1))
        });
    }
    let coordinate: Vec<f32> = input.vertices.iter().map(|v| v[axis.index()]).collect();
    let outlines = input
        .facets
        .iter()
        .map(|faces| contours_on(&input.vertices, faces, &coordinate, &[at]))
        .collect::<Result<Vec<_>, _>>()?;
    let edges = cut_edges(&cut.triangles, &cut.cell_of);
    let n = cut.triangles.len() as u32;
    Ok(MeshShape {
        geometry: FemGeometry {
            positions: cut.points,
            triangles: cut.triangles,
            cell_of: cut.cell_of,
            tags: Vec::new(),
            boundary: n,
            edges,
        },
        edge: cut.edge,
        weight: cut.weight,
        outlines,
        complete: cut.complete,
    })
}

/// The triangles of an iso-surface as a mesh with normals: the sum of the normals of the
/// triangles around each point (towards the greater values, as they are wound).
fn tri_mesh(points: &[[f32; 3]], triangles: &[[u32; 3]]) -> TriMesh {
    let mut normals = vec![glam::Vec3::ZERO; points.len()];
    for t in triangles {
        let [a, b, c] = t.map(|i| glam::Vec3::from(points[i as usize]));
        let n = (b - a).cross(c - a);
        for &i in t {
            normals[i as usize] += n;
        }
    }
    TriMesh {
        positions: points.to_vec(),
        normals: normals
            .into_iter()
            .map(|n| n.normalize_or_zero().to_array())
            .collect(),
        indices: triangles.iter().flatten().copied().collect(),
    }
}

/// The least and the largest finite value of `values`.
fn span(values: &[f32]) -> Option<[f32; 2]> {
    values
        .iter()
        .filter(|v| v.is_finite())
        .fold(None, |s: Option<[f32; 2]>, &v| {
            Some(s.map_or([v, v], |[lo, hi]| [lo.min(v), hi.max(v)]))
        })
}

/// The GPU a maker runs the kernels' GPU paths on, and the mesh there (made on first use).
struct OnGpu {
    gpu: Gpu,
    kernels: Arc<Kernels>,
    mesh: OnceLock<Option<GpuMesh>>,
}

/// Makes the surface, the cuts and the iso-surfaces of one mesh.
pub struct MeshMaker {
    input: Arc<MeshInput>,
    gpu: Option<OnGpu>,
}

impl MeshMaker {
    /// A maker of `input` on the CPU.
    pub fn new(input: Arc<MeshInput>) -> MeshMaker {
        MeshMaker { input, gpu: None }
    }

    /// A maker of `input` running `kernels` on `gpu` where the device holds the work, the CPU
    /// paths otherwise.
    pub fn with_gpu(input: Arc<MeshInput>, gpu: Gpu, kernels: Arc<Kernels>) -> MeshMaker {
        MeshMaker {
            input,
            gpu: Some(OnGpu {
                gpu,
                kernels,
                mesh: OnceLock::new(),
            }),
        }
    }

    /// The mesh.
    pub fn input(&self) -> &MeshInput {
        &self.input
    }

    /// The GPU, its kernels and the mesh there, where `kernel` fits the device.
    fn on_gpu(&self, kernel: MeshKernel) -> Option<(&Gpu, &Kernels, &GpuMesh)> {
        let on = self.gpu.as_ref()?;
        let input = &self.input;
        if !GpuMesh::fits(&on.gpu, kernel, input.vertices.len(), input.cells.len()) {
            return None;
        }
        let mesh = on
            .mesh
            .get_or_init(|| GpuMesh::new(&on.gpu, &input.vertices, &input.cells).ok())
            .as_ref()?;
        Some((&on.gpu, &on.kernels, mesh))
    }

    /// The most triangles a cut or an iso-surface of the mesh has (two a cell).
    fn limit(&self) -> u32 {
        (2 * self.input.cells.len()).min(u32::MAX as usize) as u32
    }

    /// The surface of the mesh: its boundary, and the walls inside it of its facet tags (a mesh
    /// of tetrahedra), each triangle with its tags; its edges the feature edges. A mesh of
    /// triangles is its own surface, its tagged edges the outlines.
    pub async fn surface(&self) -> Result<MeshShape, MeshError> {
        worked();
        let input = &self.input;
        let walls = input.walls();
        let surface = match self.on_gpu(MeshKernel::Boundary) {
            Some((gpu, kernels, mesh)) => kernels.boundary(gpu, mesh, &walls).await?,
            None => boundary(&input.vertices, &input.cells, &walls)?,
        };
        let outlines = if input.dim == 2 {
            input
                .facets
                .iter()
                .map(|edges| {
                    edges
                        .iter()
                        .filter_map(|e| {
                            let v = |i: u32| input.vertices.get(i as usize).copied();
                            Some([v(e[0])?, v(e[1])?])
                        })
                        .collect()
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(MeshShape {
            geometry: FemGeometry {
                positions: input.vertices.clone(),
                edges: features(&surface.edges, &surface.feature),
                triangles: surface.triangles,
                cell_of: surface.cell_of,
                tags: surface.tags,
                boundary: surface.boundary,
            },
            edge: Vec::new(),
            weight: Vec::new(),
            outlines,
            complete: true,
        })
    }

    /// The cut of the mesh by the plane across `axis` at `at` (um), with the outlines of its
    /// walls there. A vertex on the plane is above it, as a clip keeps it: where the clip of
    /// the surface keeps the plane (`keeps_plane`, a clip keeping the side above), the faces of
    /// the boundary on the plane are the surface's and the cut leaves them out; else they are
    /// the cut's (the clip drops them). A face on the plane is drawn once either way.
    pub async fn cut(
        &self,
        axis: Axis,
        at: f32,
        keeps_plane: bool,
    ) -> Result<MeshShape, MeshError> {
        worked();
        let input = &self.input;
        let made = match self.on_gpu(MeshKernel::Cut) {
            Some((gpu, kernels, mesh)) => {
                kernels
                    .cut(gpu, mesh, axis, f64::from(at), self.limit())
                    .await?
            }
            None => cut(&input.vertices, &input.cells, axis, f64::from(at))?,
        };
        let drop = if keeps_plane {
            faces_on_the_boundary(&made, &input.cells)
        } else {
            HashSet::new()
        };
        shape_of_cut(input, made, &drop, axis, at)
    }

    /// The iso-surface at `level` of `values` (one per vertex).
    pub async fn iso(&self, values: &[f32], level: f32) -> Result<IsoShape, MeshError> {
        worked();
        let input = &self.input;
        let made = match self.on_gpu(MeshKernel::Cut) {
            Some((gpu, kernels, mesh)) => {
                kernels
                    .marching_tets(gpu, mesh, values, level, self.limit())
                    .await?
            }
            None => marching_tets(&input.vertices, &input.cells, values, level)?,
        };
        Ok(IsoShape {
            mesh: tri_mesh(&made.points, &made.triangles),
            complete: made.complete,
            span: span(values),
        })
    }

    /// Brick `brick` of level `level` of `grid` of the P1 field `values` (one per vertex, NaN
    /// where missing), its texels the field at their voxels' centres and NaN off the mesh; the
    /// cells found through `buckets` (the mesh's, as its locator holds them).
    pub async fn resample(
        &self,
        values: &[f32],
        buckets: &BucketGrid,
        grid: &VolumeGrid,
        level: u8,
        brick: [u32; 3],
    ) -> Result<Vec<f32>, MeshError> {
        worked();
        let input = &self.input;
        let buckets = CellBuckets {
            bounds: buckets.bounds,
            size: buckets.size,
            dims: buckets.dims,
            start: &buckets.start,
            cells: &buckets.cells,
        };
        match self.on_gpu(MeshKernel::Resample) {
            Some((gpu, kernels, mesh)) => {
                kernels
                    .resample(gpu, mesh, values, &buckets, grid, level, brick)
                    .await
            }
            None => resample(
                &input.vertices,
                &input.cells,
                values,
                &buckets,
                grid,
                level,
                brick,
            ),
        }
    }

    /// The mean at each vertex of the values of the cells around it, `per_cell` one per cell
    /// (NaN: none); NaN at a vertex without a value around it.
    pub async fn averaged(&self, per_cell: &[f32]) -> Result<Vec<f32>, MeshError> {
        worked();
        let input = &self.input;
        let each: Vec<u32> = (0..input.cells.len() as u32).collect();
        match self.on_gpu(MeshKernel::Average) {
            Some((gpu, kernels, mesh)) => kernels.cell_to_vertex(gpu, mesh, &each, per_cell).await,
            None => cell_to_vertex(&input.cells, &each, per_cell, input.vertices.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_s_diagonal_is_no_edge_and_a_shared_side_is_one() {
        // a quad of cell 0 split along 0-2, and a triangle of cell 1 beside it on 1-2
        let triangles = [[0, 1, 2], [0, 2, 3], [1, 4, 2]];
        let edges = cut_edges(&triangles, &[0, 0, 1]);
        assert_eq!(edges, vec![[0, 1], [0, 3], [1, 2], [1, 4], [2, 3], [2, 4]]);
    }

    #[test]
    fn a_cut_interpolates_p1_values_along_its_edges() {
        let shape = MeshShape {
            edge: vec![[0, 1], [2, 2], [0, 1]],
            weight: vec![0.25, 1.0, 0.0],
            ..MeshShape::default()
        };
        assert_eq!(
            shape.nodal(&[0.0, 4.0, 7.0]),
            vec![1.0, 7.0, 0.0],
            "a quarter of the way, at a vertex, at the other end"
        );
        // a missing value at the far end of a point at a vertex does not reach it
        assert_eq!(shape.nodal(&[0.0, f32::NAN, 7.0])[2], 0.0);
        assert!(shape.nodal(&[0.0, f32::NAN, 7.0])[0].is_nan());
    }
}

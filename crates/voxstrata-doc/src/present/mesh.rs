//! The panels of a mesh store (`result/4`): the triangles of a 2D mesh; the cut of a 3D mesh by
//! the slice's plane in 2D; its surface clipped by that plane with the cut on the plane (the
//! cutaway), or its iso-surfaces in its see-through surface, in 3D.
//!
//! What a panel draws is made off the frame: the presenter asks for it ([`MeshWant`], taken by
//! the host with [`Presenter::take_mesh_wants`]), the host makes it ([`make`], on a thread, a
//! task or a worker, which keeps what it made in a [`MeshKept`]) and gives it back ([`Presenter::set_mesh_made`]); the presenter keeps what was made
//! by mesh, plane and variable, time and level, and tells the host what to put on the renderer
//! ([`Presenter::take_mesh_updates`]). A frame never waits: while a new cut or the values of a
//! new time are made, a panel draws the last ones (a final frame waits for
//! [`Presenter::mesh_settled`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::mesh::{Locator, MeshSource, MeshVar, MeshVarKind};
use voxstrata_data::{DataError, ImageInfo, ImageKind};
use voxstrata_pipeline::mesh::{IsoShape, MeshMaker, MeshShape, drawn_values};
use voxstrata_pipeline::mesh_flow::CellVelocity;
use voxstrata_pipeline::range::{RangeStats, Resolved, resolve};
use voxstrata_render::{
    BoxLayer, Camera, Clip, EdgeStyle, FemError, FemId, FemLayer, Layer, LayerId, LayerKind,
    LineColour, LinesLayer, MeshId, MeshLayer, Scale, Segment, TriMesh,
};

use super::{
    NO_MESH_VOLUMES, NOT_WRITTEN, PanelNote, Presenter, TUBES, TubesShown, ViewPort, iso_values,
    legend_colour, no_iso_note, time_index, time_said, tubes_layer, tubes_not_drawn, uniform_note,
};
use crate::flow::{
    FlowLegend, FlowOf, OUTLINE_HALO_PX, OUTLINE_PX, Over, Plane, arrows_layer, lines_layer, plan,
    pressure_layer,
};
use crate::format::format_quantity;
use crate::{Axis, Document, Iso, Mode3d, RangeMode, Side, ViewKind};

/// The layers of a mesh panel, by their offset from its first: the surface or the 2D cut, the
/// bounds, the iso-surfaces, the cut face of the cutaway and the outlines of the tags (one each).
const SURFACE: LayerId = 0;
const BOUNDS: LayerId = 1;
const ISO: LayerId = 8;
const CUT_FACE: LayerId = 16;
const OUTLINES: LayerId = 20;

/// The most tags outlined (as a surface's triangles carry them).
const MAX_TAGS: usize = voxstrata_render::FEM_TAGS as usize;

/// The cuts kept made besides those drawn (the last positions of the slice).
const CUTS_KEPT: usize = 4;
/// The times of each variable whose values are kept besides those drawn.
const VALUES_KEPT: usize = 4;
/// The surfaces on the renderer kept besides those drawn.
const FEMS_KEPT: usize = 4;
/// The iso-surfaces on the renderer kept besides those drawn.
const ISO_KEPT: usize = 6;

/// The first id of the meshes of the iso-surfaces of meshes, apart from those a host numbers
/// itself (the iso-surfaces of voxels).
pub const FIRST_MESH_ISO: MeshId = 1 << 40;

/// The renderer's id of the tubes of the vessel trees of a mesh store, apart from those of the
/// volumes of a voxel store (their volumes' ids).
pub const MESH_TUBES: voxstrata_render::TubesId = 1 << 41;

/// The pieces of the perfusion kept made besides those drawn.
const FLOW_KEPT: usize = 8;

/// What a mesh panel draws its values on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum GeometryKey {
    /// The surface of the mesh: its boundary and the walls inside it (a mesh of triangles: its
    /// triangles).
    Surface,
    /// The cut by the plane across `axis` at `at` (the bits of an `f32`, um); `keeps_plane`:
    /// the faces of the boundary on the plane are left to the surface, whose clip keeps them.
    Cut {
        /// The plane's normal.
        axis: voxstrata_render::Axis,
        /// Its position, the bits of an `f32`.
        at: u32,
        /// Whether the clip of the surface keeps the plane.
        keeps_plane: bool,
    },
}

impl GeometryKey {
    /// The axis its plane lies across (none: it is no cut).
    fn plane(self) -> Option<voxstrata_render::Axis> {
        match self {
            GeometryKey::Surface => None,
            GeometryKey::Cut { axis, .. } => Some(axis),
        }
    }
}

/// What a mesh panel needs made off the frame.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MeshWant {
    /// A geometry of the mesh.
    Geometry(GeometryKey),
    /// The values of the variable of key `var` ([`MeshVar::key`]) at output time `time` (0 for
    /// one fixed over the run), as the GPU draws them.
    Values {
        /// The variable's key.
        var: String,
        /// The output time.
        time: u32,
    },
    /// The values at the vertices of `var` at `time` on the points of `geometry` (a cut's
    /// points interpolated along their edges).
    OnGeometry {
        /// The geometry.
        geometry: GeometryKey,
        /// The variable's key.
        var: String,
        /// The output time.
        time: u32,
    },
    /// The iso-surface at `level` (the bits of an `f32`) of the variable of key `var` at
    /// output time `time` (of the values of cells: of their mean at the vertices).
    Iso {
        /// The variable's key.
        var: String,
        /// The output time.
        time: u32,
        /// The level, the bits of an `f32`.
        level: u32,
    },
    /// The pressure lines on `geometry`: the contours of the perfusion's pressure at the levels
    /// of its range ([`voxstrata_pipeline::contours::pressure_levels`]).
    PressureLines {
        /// The geometry.
        geometry: GeometryKey,
    },
    /// The arrows of the cells' velocity on the plane across `axis` at `at` (the bits of an
    /// `f32`, um), `spacing` um apart (the bits of an `f64`).
    Arrows {
        /// The plane's normal.
        axis: voxstrata_render::Axis,
        /// Its position, the bits of an `f32`.
        at: u32,
        /// The arrows' spacing, the bits of an `f64`.
        spacing: u64,
    },
    /// The arrows of the cells' velocity on the faces of the 3D cutaway: the boundary of what the
    /// clip keeps, and the face it cuts; `spacing` um apart (the bits of an `f64`).
    FaceArrows {
        /// The clip: the axis of its plane, its position (the bits of an `f32`) and the side it
        /// keeps (none: no clip).
        cut: Option<(voxstrata_render::Axis, u32, Side)>,
        /// The arrows' spacing, the bits of an `f64`.
        spacing: u64,
    },
    /// The flow lines through the cells from the seeds of the plane across `axis` at `at` (the
    /// bits of an `f32`, um); `in_plane`: traced in the plane (the 2D view); `keep`: the side of
    /// the plane a 3D view's clip keeps, the lines beyond it not drawn.
    FlowLines {
        /// The plane's normal.
        axis: voxstrata_render::Axis,
        /// Its position, the bits of an `f32`.
        at: u32,
        /// Traced in the plane.
        in_plane: bool,
        /// The side the clip keeps (none: no clip).
        keep: Option<Side>,
    },
}

/// What a host keeps of the pieces it made of a mesh, for the wants which name them: the
/// geometries, the values read and the means at the vertices of cell values. A want names its
/// pieces by key and carries none (made in a worker, nothing large crosses to it). It keeps as
/// many of each as a presenter does, the least recently used forgotten first; a piece
/// forgotten is made again when a want names it.
#[derive(Default)]
pub struct MeshKept {
    kept: std::sync::Mutex<Kept>,
    /// The locator of the mesh's cells, made once by the first piece that needs it.
    locator: std::sync::OnceLock<Locator>,
}

/// The pieces of a [`MeshKept`], each list the most recently used last.
#[derive(Default)]
struct Kept {
    shapes: Vec<(GeometryKey, Arc<MeshShape>)>,
    values: Vec<MadeValues>,
    means: Vec<MadeVertices>,
}

/// The least recently used of `list` past `n` of those `same` groups with each, forgotten.
fn keep_last<T>(list: &mut Vec<T>, n: usize, same: impl Fn(&T, &T) -> bool) {
    let mut i = 0;
    while i < list.len() {
        let newer = list[i + 1..].iter().filter(|t| same(t, &list[i])).count();
        if newer >= n {
            list.remove(i);
        } else {
            i += 1;
        }
    }
}

impl MeshKept {
    /// Nothing kept yet.
    pub fn new() -> MeshKept {
        MeshKept::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The geometry `key`, if kept (now the most recently used).
    fn shape(&self, key: GeometryKey) -> Option<Arc<MeshShape>> {
        let mut kept = self.lock();
        let i = kept.shapes.iter().position(|(k, _)| *k == key)?;
        let entry = kept.shapes.remove(i);
        let shape = entry.1.clone();
        kept.shapes.push(entry);
        Some(shape)
    }

    /// Keep the geometry `key`: the surface and as many cuts as a presenter keeps, on its
    /// renderer and not.
    fn keep_shape(&self, key: GeometryKey, shape: Arc<MeshShape>) {
        let mut kept = self.lock();
        kept.shapes.retain(|(k, _)| *k != key);
        kept.shapes.push((key, shape));
        keep_last(&mut kept.shapes, CUTS_KEPT + FEMS_KEPT, |(a, _), (b, _)| {
            (*a == GeometryKey::Surface) == (*b == GeometryKey::Surface)
        });
    }

    /// The values of `var` at `time`, if kept (now the most recently used).
    fn values(&self, var: &str, time: u32) -> Option<(Arc<[f32]>, bool)> {
        let mut kept = self.lock();
        let i = kept
            .values
            .iter()
            .position(|((v, t), _, _)| v == var && *t == time)?;
        let entry = kept.values.remove(i);
        let found = (entry.1.clone(), entry.2);
        kept.values.push(entry);
        Some(found)
    }

    /// Keep the values of `var` at `time`: the last few times of each variable.
    fn keep_values(&self, var: &str, time: u32, values: Arc<[f32]>, per_cell: bool) {
        let mut kept = self.lock();
        kept.values
            .retain(|((v, t), _, _)| !(v == var && *t == time));
        kept.values.push(((var.to_owned(), time), values, per_cell));
        keep_last(&mut kept.values, VALUES_KEPT, |a, b| a.0.0 == b.0.0);
    }

    /// The means at the vertices of `var` at `time`, if kept (now the most recently used).
    fn means(&self, var: &str, time: u32) -> Option<Arc<[f32]>> {
        let mut kept = self.lock();
        let i = kept
            .means
            .iter()
            .position(|((v, t), _)| v == var && *t == time)?;
        let entry = kept.means.remove(i);
        let found = entry.1.clone();
        kept.means.push(entry);
        Some(found)
    }

    /// Keep the means at the vertices of `var` at `time`: the last few times of each variable.
    fn keep_means(&self, var: &str, time: u32, means: Arc<[f32]>) {
        let mut kept = self.lock();
        kept.means.retain(|((v, t), _)| !(v == var && *t == time));
        kept.means.push(((var.to_owned(), time), means));
        keep_last(&mut kept.means, VALUES_KEPT, |a, b| a.0.0 == b.0.0);
    }

    /// The locator of the cells of the mesh of `source`: made here the first time (it copies the
    /// mesh), off the window's thread as every piece is.
    pub fn locator(&self, source: &dyn MeshSource) -> &Locator {
        self.locator.get_or_init(|| Locator::new(&source.mesh()))
    }

    /// How many geometries, values and means are kept (for tests).
    pub fn counts(&self) -> [usize; 3] {
        let kept = self.lock();
        [kept.shapes.len(), kept.values.len(), kept.means.len()]
    }
}

/// What was made for a [`MeshWant`].
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MeshMade {
    /// A geometry.
    Geometry(Arc<MeshShape>),
    /// Values: one per vertex (or point of a geometry), or one per cell (`per_cell`).
    Values {
        /// The values in float32.
        values: Arc<[f32]>,
        /// Whether one per cell.
        per_cell: bool,
        /// The least value above 0 of the variable at the time, anywhere in the mesh (none: no
        /// value above 0): where a log scale of this time's range starts.
        least: Option<f32>,
    },
    /// An iso-surface.
    Iso(IsoShape),
    /// Lines: pressure lines (of no value) or flow lines (each segment valued by its speed).
    Lines(Arc<[Segment]>),
    /// Flow arrows, and the speed of a full length one.
    Arrows(voxstrata_pipeline::arrows::Arrows),
}

/// What the host does on its renderer for the mesh panels, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum MeshUpdate {
    /// Add the surface `id` of the geometry of `shape` ([`voxstrata_render::Renderer::add_fem`]);
    /// a refusal goes back with [`Presenter::fem_refused`].
    AddFem {
        /// Its id.
        id: FemId,
        /// What it is made of.
        shape: Arc<MeshShape>,
    },
    /// Give surface `id` its values ([`voxstrata_render::Renderer::set_fem_values`]).
    FemValues {
        /// Its id.
        id: FemId,
        /// The values, one per position of its geometry or one per cell of the mesh.
        values: Arc<[f32]>,
        /// Whether one per cell.
        per_cell: bool,
    },
    /// Forget surface `id`.
    RemoveFem(FemId),
    /// Add mesh `id`, an iso-surface ([`voxstrata_render::Renderer::add_mesh`]).
    AddMesh {
        /// Its id.
        id: MeshId,
        /// Its triangles.
        mesh: Arc<TriMesh>,
    },
    /// Forget mesh `id`.
    RemoveMesh(MeshId),
}

/// What a panel says where the renderer refused a surface: what happened and what to do.
pub fn fem_refusal(error: &FemError) -> String {
    match error {
        FemError::NoVertexStorage { adapter } => format!(
            "This graphics adapter ({adapter}) cannot draw meshes: it reads no storage buffers \
             in vertex shaders. Open Studio on another adapter."
        ),
        FemError::TooLarge { what, bytes, limit } => format!(
            "The mesh is too large for this graphics device: its {what} take {} MiB, past the \
             {} MiB a buffer holds.",
            bytes >> 20,
            limit >> 20
        ),
        FemError::OverBudget { bytes, available } => format!(
            "The mesh takes {} MiB of the GPU budget, past the {} MiB it may: open with a \
             larger budget (MiB).",
            bytes.div_ceil(1 << 20),
            available >> 20
        ),
        FemError::Invalid(why) => format!("The mesh could not be drawn ({why})."),
    }
}

/// The images of a mesh store's variables, as the data panel lists them and the document names
/// them: a field by its name, the values of cells as `cells.<name>` (a state of the cells), the
/// pressure and the properties by their names.
pub fn mesh_images(variables: &[MeshVar]) -> Vec<ImageInfo> {
    variables.iter().map(image_of).collect()
}

/// The image of variable `var`.
fn image_of(var: &MeshVar) -> ImageInfo {
    let (name, kind, long_name, description) = match var.kind {
        MeshVarKind::Field => (
            var.name.clone(),
            ImageKind::Field,
            var.name.clone(),
            String::new(),
        ),
        MeshVarKind::CellValue => (
            format!("cells.{}", var.name),
            ImageKind::CellState,
            format!("{} (cells)", var.name),
            "A value of the cells of each element, flat over it.".to_owned(),
        ),
        MeshVarKind::Pressure => (
            var.name.clone(),
            ImageKind::Property,
            "Pressure".to_owned(),
            "The steady pressure of the perfusion at the vertices.".to_owned(),
        ),
        MeshVarKind::Property { .. } => (
            var.name.clone(),
            ImageKind::Property,
            var.name.clone(),
            var.description.clone(),
        ),
    };
    ImageInfo {
        name,
        long_name,
        units: var.units.clone(),
        kind,
        description,
        categories: Vec::new(),
    }
}

/// Make `want` of `source` with `maker`: read its values and make its geometry, the values on
/// it or its iso-surface, from the pieces `kept` where they are (what it makes is kept). An
/// error is what the panel says.
pub async fn make(
    maker: &MeshMaker,
    source: &dyn MeshSource,
    kept: &MeshKept,
    want: &MeshWant,
) -> Result<MeshMade, String> {
    match want {
        MeshWant::Geometry(key) => shape_of(maker, kept, *key).await.map(MeshMade::Geometry),
        MeshWant::Values { var, time } => {
            let (values, per_cell) = values_of(source, kept, var, *time)
                .await
                .map_err(|e| unread(source, var, &e))?;
            Ok(MeshMade::Values {
                least: least_above_0(&values),
                values,
                per_cell,
            })
        }
        MeshWant::OnGeometry {
            geometry,
            var,
            time,
        } => {
            let (values, per_cell) = values_of(source, kept, var, *time)
                .await
                .map_err(|e| unread(source, var, &e))?;
            let least = least_above_0(&values);
            if per_cell || *geometry == GeometryKey::Surface {
                return Ok(MeshMade::Values {
                    values,
                    per_cell,
                    least,
                });
            }
            let shape = shape_of(maker, kept, *geometry).await?;
            Ok(MeshMade::Values {
                values: shape.nodal(&values).into(),
                per_cell: false,
                least,
            })
        }
        MeshWant::Iso { var, time, level } => {
            let nodal = at_vertices(maker, source, kept, var, *time)
                .await
                .map_err(|e| unread(source, var, &e))?;
            maker
                .iso(&nodal, f32::from_bits(*level))
                .await
                .map(MeshMade::Iso)
                .map_err(|e| failed("iso-surface", e))
        }
        MeshWant::PressureLines { geometry } => {
            let Some(var) = pressure_of(source) else {
                return Err(crate::flow::NO_PRESSURE.to_owned());
            };
            let key = var.key();
            let (values, _) = values_of(source, kept, &key, 0)
                .await
                .map_err(|e| unread(source, &key, &e))?;
            let Some([lo, hi]) = source.extent(&key, None) else {
                return Ok(MeshMade::Lines(Arc::from([])));
            };
            let (_, levels) = voxstrata_pipeline::contours::pressure_levels(lo, hi);
            let levels: Vec<f32> = levels.iter().map(|&l| l as f32).collect();
            let shape = shape_of(maker, kept, *geometry).await?;
            let lines = shape
                .contours(&shape.nodal(&values), &levels)
                .map_err(|e| failed("pressure lines", e))?;
            let axis = geometry.plane();
            Ok(MeshMade::Lines(
                lines
                    .into_iter()
                    .map(|[a, b]| crate::flow::segment(a, b, axis))
                    .collect(),
            ))
        }
        MeshWant::Arrows { axis, at, spacing } => {
            let velocity = velocity_of(source)?;
            let field = CellVelocity::new(kept.locator(source), &velocity);
            let summary = source.summary();
            let arrows = voxstrata_pipeline::mesh_flow::mesh_arrows(
                &field,
                summary.bounds,
                *axis,
                f32::from_bits(*at),
                f64::from_bits(*spacing),
                summary.edge,
            );
            Ok(MeshMade::Arrows(arrows))
        }
        MeshWant::FaceArrows { cut, spacing } => {
            let velocity = velocity_of(source)?;
            let surface = shape_of(maker, kept, GeometryKey::Surface).await?;
            let field = CellVelocity::new(kept.locator(source), &velocity);
            let summary = source.summary();
            let cut = cut.map(|(axis, at, keep)| {
                let at = f32::from_bits(at);
                (axis, at, Clip::across(axis, at, render_side(keep)))
            });
            let arrows = voxstrata_pipeline::mesh_flow::mesh_face_arrows(
                &field,
                &surface.geometry,
                summary.bounds,
                cut,
                f64::from_bits(*spacing),
                summary.edge,
            );
            Ok(MeshMade::Arrows(arrows))
        }
        MeshWant::FlowLines {
            axis,
            at,
            in_plane,
            keep,
        } => {
            let velocity = velocity_of(source)?;
            let field = CellVelocity::new(kept.locator(source), &velocity);
            let summary = source.summary();
            let lines = voxstrata_pipeline::mesh_flow::mesh_lines(
                &field,
                summary.bounds,
                *axis,
                f32::from_bits(*at),
                summary.edge,
                *in_plane,
            );
            let lines = crate::flow::kept(lines, *axis, f32::from_bits(*at), *keep);
            Ok(MeshMade::Lines(lines.into()))
        }
    }
}

/// The side of a clip which keeps `side`.
fn render_side(side: Side) -> voxstrata_render::Side {
    match side {
        Side::Low => voxstrata_render::Side::Below,
        Side::High => voxstrata_render::Side::Above,
    }
}

/// The perfusion's pressure among the variables of `source`.
fn pressure_of(source: &dyn MeshSource) -> Option<MeshVar> {
    source
        .variables()
        .into_iter()
        .find(|v| v.kind == MeshVarKind::Pressure)
}

/// The velocity of each cell, um/s.
type Velocity = Arc<[[f64; 3]]>;

/// The velocity of the cells of `source`, or what a panel says where it has none.
fn velocity_of(source: &dyn MeshSource) -> Result<Velocity, String> {
    source
        .velocity()
        .ok_or_else(|| crate::flow::NO_VELOCITY.to_owned())
}

/// What a panel says of the values of the variable of key `var` of `source` that `e` kept from
/// being read ([`crate::said`]).
fn unread(source: &dyn MeshSource, var: &str, e: &DataError) -> String {
    let variables = source.variables();
    let name = variables
        .iter()
        .find(|v| v.key() == var)
        .map_or(var, |v| v.name.as_str());
    crate::said::values_unread(name, e)
}

/// What a panel says of a piece of the mesh, `what`, which could not be made.
fn failed(what: &str, e: voxstrata_pipeline::mesh::MeshError) -> String {
    format!("The {what} of the mesh could not be made ({e}).")
}

/// The geometry `key`: kept, else made (and kept).
async fn shape_of(
    maker: &MeshMaker,
    kept: &MeshKept,
    key: GeometryKey,
) -> Result<Arc<MeshShape>, String> {
    if let Some(shape) = kept.shape(key) {
        return Ok(shape);
    }
    let shape = match key {
        GeometryKey::Surface => maker.surface().await.map_err(|e| failed("surface", e))?,
        GeometryKey::Cut {
            axis,
            at,
            keeps_plane,
        } => maker
            .cut(axis, f32::from_bits(at), keeps_plane)
            .await
            .map_err(|e| failed("cut", e))?,
    };
    let shape = Arc::new(shape);
    kept.keep_shape(key, shape.clone());
    Ok(shape)
}

/// The values of `var` at `time` as the GPU draws them, and whether one per cell: kept, else
/// read (and kept); or why they could not be read.
pub(super) async fn values_of(
    source: &dyn MeshSource,
    kept: &MeshKept,
    var: &str,
    time: u32,
) -> Result<(Arc<[f32]>, bool), DataError> {
    if let Some(found) = kept.values(var, time) {
        return Ok(found);
    }
    let Some(v) = source.variables().into_iter().find(|v| v.key() == var) else {
        return Err(no_variable(var));
    };
    let raw = source.values(var, time).await?;
    let (values, per_cell) = drawn_values(&v, &raw, &source.cell_of_value());
    let values: Arc<[f32]> = values.into();
    kept.keep_values(var, time, values.clone(), per_cell);
    Ok((values, per_cell))
}

/// The values at the vertices of `var` at `time` its iso-surfaces are of: of cell values,
/// their means (kept, else made and kept).
pub(super) async fn at_vertices(
    maker: &MeshMaker,
    source: &dyn MeshSource,
    kept: &MeshKept,
    var: &str,
    time: u32,
) -> Result<Arc<[f32]>, DataError> {
    let (values, per_cell) = values_of(source, kept, var, time).await?;
    if !per_cell {
        return Ok(values);
    }
    if let Some(means) = kept.means(var, time) {
        return Ok(means);
    }
    let means: Arc<[f32]> = maker
        .averaged(&values)
        .await
        .map_err(|e| {
            DataError::Failed(format!("the mean at the vertices could not be made ({e})"))
        })?
        .into();
    kept.keep_means(var, time, means.clone());
    Ok(means)
}

/// Why the values of `var` could not be read: the store does not hold it (its variables are
/// not what it said they are).
pub(super) fn no_variable(var: &str) -> DataError {
    DataError::Metadata(format!("the store has no variable {var}"))
}

/// How often a piece which could not be made is asked for again.
const TRIES: u32 = 3;

/// A surface on the renderer: its geometry and variable, the values it holds and whether it
/// was refused.
struct Fem {
    id: FemId,
    geometry: GeometryKey,
    var: String,
    /// The time whose values it holds.
    values: Option<u32>,
    /// Why the renderer refused it.
    refused: Option<String>,
    /// Whether it was offered again after a refusal (once, when idle surfaces were dropped).
    retried: bool,
    /// The frame it was last drawn in.
    used: u64,
}

/// An iso-surface made, and its mesh on the renderer.
#[derive(Clone)]
struct IsoMade {
    mesh: Option<(MeshId, Arc<TriMesh>)>,
    complete: bool,
    span: Option<[f32; 2]>,
    uploaded: bool,
    used: u64,
}

/// Values made: of a variable (its key) at a time, as the GPU takes them, and whether one per
/// cell.
type MadeValues = ((String, u32), Arc<[f32]>, bool);

/// The means at the vertices of cell values made: by variable and time.
type MadeVertices = ((String, u32), Arc<[f32]>);

/// Values at the points of a geometry made: by geometry, variable and time.
type MadeOnShape = ((GeometryKey, String, u32), Arc<[f32]>);

/// An iso-surface made, as another presenter takes it: by variable, time and level, its
/// triangles (none: no surface there), whether complete and the span of the values.
type SharedIso = (
    (String, u32, u32),
    Option<Arc<TriMesh>>,
    bool,
    Option<[f32; 2]>,
);

/// What a presenter made of its mesh (cuts, values, iso-surfaces), shared: another presenter
/// of the same store starts from it ([`Presenter::mesh_pieces`], [`Presenter::seed_mesh`]).
#[derive(Clone, Default)]
pub struct MeshPieces {
    shapes: Vec<(GeometryKey, Arc<MeshShape>)>,
    values: Vec<MadeValues>,
    on_shapes: Vec<MadeOnShape>,
    isos: Vec<SharedIso>,
    flow: Vec<(MeshWant, MeshMade)>,
}

/// The mesh a presenter shows and what was made of it.
pub(super) struct MeshShown {
    pub(super) source: Arc<dyn MeshSource>,
    images: Vec<(ImageInfo, MeshVar)>,
    /// The box of its vertices, um.
    pub(super) bounds: (Vec3, Vec3),
    /// The names of its facet tags (the walls; edges in 2D), in order.
    tags: Vec<String>,
    /// Its dimension.
    dim: u8,
    /// The geometries made, the most recent last.
    shapes: Vec<(GeometryKey, Arc<MeshShape>)>,
    /// The outlines of the tags on them, as they are drawn.
    outlines: HashMap<(GeometryKey, usize), Arc<[Segment]>>,
    /// The values made by variable and time, the most recent last.
    values: Vec<MadeValues>,
    /// The values at the points of a geometry by geometry, variable and time, the most recent
    /// last.
    on_shapes: Vec<MadeOnShape>,
    /// The least value above 0 of each variable at each time whose values were made (none: no
    /// value above 0).
    leasts: HashMap<(String, u32), Option<f32>>,
    isos: HashMap<(String, u32, u32), IsoMade>,
    /// What the panels in the iso mode drew surfaces of, with the frame each was last drawn in.
    isos_of: HashMap<usize, (MeshVar, crate::PanelSettings, u64)>,
    /// The pieces of the perfusion made (pressure lines, arrows, flow lines), the most recent
    /// last, with the frame each was last drawn in.
    flow: Vec<(MeshWant, MeshMade, u64)>,
    /// Why a want could not be made, and how often it was tried.
    failed: HashMap<MeshWant, (String, u32)>,
    /// The jobs to take, and the wants taken and not made yet.
    wants: Vec<MeshWant>,
    asked: HashSet<MeshWant>,
    /// The panels drawn in the window's frame so far (a panel drawn again starts the next).
    drawn: HashSet<usize>,
    /// The geometries made since the window's frame began (not drawn yet: kept).
    fresh: Vec<GeometryKey>,
    fems: Vec<Fem>,
    updates: Vec<MeshUpdate>,
    /// The geometry each panel drew last, by its role (0: the surface or the 2D cut, 1: the
    /// cut face): drawn while the one wanted is made.
    last: HashMap<(usize, u8), GeometryKey>,
    /// Per panel, what its legend says of its iso-surfaces.
    legends: HashMap<usize, String>,
    /// The flow lines and the arrows each panel showed last.
    shown_flow: crate::flow::ShownFlow,
    next_fem: FemId,
    next_mesh: MeshId,
    frame: u64,
}

impl MeshShown {
    fn new(source: Arc<dyn MeshSource>) -> MeshShown {
        // what is known of the mesh where another thread holds it
        let mesh = source.summary();
        let [lo, hi] = mesh.bounds;
        let to = |v: [f64; 3]| Vec3::from(v.map(|x| x as f32));
        let images = source
            .variables()
            .into_iter()
            .map(|v| (image_of(&v), v))
            .collect();
        MeshShown {
            tags: mesh.facet_tags,
            dim: mesh.dim,
            bounds: (to(lo), to(hi)),
            images,
            source,
            shapes: Vec::new(),
            outlines: HashMap::new(),
            values: Vec::new(),
            on_shapes: Vec::new(),
            leasts: HashMap::new(),
            isos: HashMap::new(),
            isos_of: HashMap::new(),
            flow: Vec::new(),
            failed: HashMap::new(),
            wants: Vec::new(),
            asked: HashSet::new(),
            drawn: HashSet::new(),
            fresh: Vec::new(),
            fems: Vec::new(),
            updates: Vec::new(),
            last: HashMap::new(),
            legends: HashMap::new(),
            shown_flow: Default::default(),
            next_fem: 1,
            next_mesh: FIRST_MESH_ISO,
            frame: 0,
        }
    }

    /// Whether `want` is to be taken or on its way.
    fn pending(&self, want: &MeshWant) -> bool {
        self.asked.contains(want) || self.wants.contains(want)
    }

    /// The wants on their way or to be taken.
    fn in_flight(&self) -> impl Iterator<Item = &MeshWant> {
        self.asked.iter().chain(self.wants.iter())
    }

    /// Ask for `want` unless it is on its way or failed [`TRIES`] times; with `alone`, only
    /// while no other want like it is (the latest of a slider's positions is made, not each).
    fn ask(&mut self, want: MeshWant, alone: impl Fn(&MeshWant) -> bool) {
        if self.pending(&want) || self.gave_up(&want) {
            return;
        }
        if self.in_flight().any(alone) {
            return;
        }
        self.wants.push(want);
    }

    /// Why `want` could not be made (it may be on its way again).
    fn why(&self, want: &MeshWant) -> Option<&String> {
        self.failed.get(want).map(|f| &f.0)
    }

    /// The geometry `key`, if made (marked as the most recent).
    fn shape(&mut self, key: GeometryKey) -> Option<Arc<MeshShape>> {
        let i = self.shapes.iter().position(|(k, _)| *k == key)?;
        let entry = self.shapes.remove(i);
        let shape = entry.1.clone();
        self.shapes.push(entry);
        Some(shape)
    }

    /// The values of `var` at `time`, if made.
    fn values_at(&self, var: &str, time: u32) -> Option<(Arc<[f32]>, bool)> {
        self.values
            .iter()
            .find(|((v, t), _, _)| v == var && *t == time)
            .map(|(_, values, per_cell)| (values.clone(), *per_cell))
    }

    /// The piece of the perfusion `want` names, if made (drawn in this frame).
    fn flow_made(&mut self, want: &MeshWant) -> Option<MeshMade> {
        let frame = self.frame;
        let (_, made, used) = self.flow.iter_mut().find(|(w, _, _)| w == want)?;
        *used = frame;
        Some(made.clone())
    }

    /// The surface of `geometry` and `var` on the renderer, added (with `shape`) where it is not.
    fn fem(&mut self, geometry: GeometryKey, var: &str, shape: &Arc<MeshShape>) -> usize {
        let frame = self.frame;
        if let Some(i) = self
            .fems
            .iter()
            .position(|f| f.geometry == geometry && f.var == var)
        {
            self.fems[i].used = frame;
            return i;
        }
        let id = self.next_fem;
        self.next_fem += 1;
        self.updates.push(MeshUpdate::AddFem {
            id,
            shape: shape.clone(),
        });
        self.fems.push(Fem {
            id,
            geometry,
            var: var.to_owned(),
            values: None,
            refused: None,
            retried: false,
            used: frame,
        });
        self.fems.len() - 1
    }

    /// The values of `var` (`per_cell`: one per cell) at `time` as a surface of `geometry` draws
    /// them, else the want they wait for (asked for): those of the cells, and those at the
    /// vertices on the surface, as read; those at the vertices on a cut, interpolated to its
    /// points. Each is made off the frame, named by its keys (the host keeps the pieces).
    fn drawn_at(
        &mut self,
        geometry: GeometryKey,
        var: &str,
        time: u32,
        per_cell: bool,
    ) -> Result<(Arc<[f32]>, bool), MeshWant> {
        let var = var.to_owned();
        if per_cell || geometry == GeometryKey::Surface {
            if let Some(found) = self.values_at(&var, time) {
                return Ok(found);
            }
            let want = MeshWant::Values {
                var: var.clone(),
                time,
            };
            self.ask(
                want.clone(),
                |w| matches!(w, MeshWant::Values { var: v, .. } if *v == var),
            );
            return Err(want);
        }
        let key = (geometry, var.clone(), time);
        if let Some((_, v)) = self.on_shapes.iter().find(|(k, _)| *k == key) {
            return Ok((v.clone(), false));
        }
        let want = MeshWant::OnGeometry {
            geometry,
            var: var.clone(),
            time,
        };
        self.ask(
            want.clone(),
            |w| matches!(w, MeshWant::OnGeometry { geometry: g, var: v, .. } if *g == geometry && *v == var),
        );
        Err(want)
    }

    /// Ask for what the surfaces and iso-surfaces drawn last draw at output time `time`: whether
    /// all of it is made (or could not be, [`TRIES`] times: its panel says why). Never at a time
    /// not written: playback holds at the last one which is. None where the mesh drew none.
    fn ready_at(&mut self, time: u32) -> Option<bool> {
        let frame = self.frame;
        let var = |key: &str| self.images.iter().map(|(_, v)| v).find(|v| v.key() == key);
        let surfaces: Vec<(GeometryKey, MeshVar)> = self
            .fems
            .iter()
            .filter(|f| f.used == frame)
            .filter_map(|f| Some((f.geometry, var(&f.var)?.clone())))
            .collect();
        let isos: Vec<(MeshVar, crate::PanelSettings)> = self
            .isos_of
            .values()
            .filter(|(_, _, used)| *used == frame)
            .map(|(v, settings, _)| (v.clone(), settings.clone()))
            .collect();
        if surfaces.is_empty() && isos.is_empty() {
            return None;
        }
        let mut drawn = surfaces
            .iter()
            .map(|(_, v)| v)
            .chain(isos.iter().map(|(v, _)| v));
        if time >= self.source.written() && drawn.any(MeshVar::timed) {
            return Some(false);
        }
        let at = |v: &MeshVar| if v.timed() { time } else { 0 };
        let mut waits = Vec::new();
        for (geometry, v) in &surfaces {
            let per_cell = voxstrata_pipeline::mesh::drawn_per_cell(v);
            waits.extend(self.drawn_at(*geometry, &v.key(), at(v), per_cell).err());
        }
        for (v, settings) in &isos {
            let (key, time) = (v.key(), at(v));
            // the levels of the range of that time in log start at its least value above 0,
            // which is known once its values are made
            let values = MeshWant::Values {
                var: key.clone(),
                time,
            };
            if settings.range == RangeMode::ThisTime
                && !self.leasts.contains_key(&(key.clone(), time))
                && waits.contains(&values)
                && !self.gave_up(&values)
            {
                continue;
            }
            for (_, level) in mesh_iso_values(self, settings, v, time) {
                let level = level.to_bits();
                if !self.isos.contains_key(&(key.clone(), time, level)) {
                    let want = MeshWant::Iso {
                        var: key.clone(),
                        time,
                        level,
                    };
                    self.ask(want.clone(), |_| false);
                    waits.push(want);
                }
            }
        }
        Some(waits.iter().all(|w| self.gave_up(w)))
    }

    /// Whether `want` could not be made [`TRIES`] times.
    fn gave_up(&self, want: &MeshWant) -> bool {
        self.failed.get(want).is_some_and(|f| f.1 >= TRIES)
    }

    /// Give surface `fem` of `geometry` the values of `var` (`per_cell`: one per cell) at
    /// `time` (else those of the latest time made, while they are made): whether it holds
    /// values, and the want it waits for.
    fn fill(
        &mut self,
        fem: usize,
        geometry: GeometryKey,
        var: &str,
        time: u32,
        per_cell: bool,
    ) -> (bool, Option<MeshWant>) {
        if self.fems[fem].values == Some(time) {
            return (true, None);
        }
        let (made, waiting) = match self.drawn_at(geometry, var, time, per_cell) {
            Ok(values) => (Some((time, values)), None),
            Err(want) => (None, Some(want)),
        };
        let made = made.or_else(|| {
            // the last values made of the variable, while this time's are made
            if self.fems[fem].values.is_some() {
                return None;
            }
            if per_cell || geometry == GeometryKey::Surface {
                return self
                    .values
                    .iter()
                    .rev()
                    .find(|((v, _), _, p)| v == var && *p == per_cell)
                    .map(|((_, t), values, p)| (*t, (values.clone(), *p)));
            }
            self.on_shapes
                .iter()
                .rev()
                .find(|((g, v, _), _)| *g == geometry && v == var)
                .map(|((_, _, t), values)| (*t, (values.clone(), false)))
        });
        let Some((at, (values, per_cell))) = made else {
            return (self.fems[fem].values.is_some(), waiting);
        };
        self.updates.push(MeshUpdate::FemValues {
            id: self.fems[fem].id,
            values,
            per_cell,
        });
        self.fems[fem].values = Some(at);
        (true, waiting)
    }

    /// Forget what was made and drawn beyond what the last frame drew and a few more.
    fn trim(&mut self) {
        let frame = self.frame;
        // the surfaces on the renderer
        let mut idle: Vec<(u64, FemId)> = self
            .fems
            .iter()
            .filter(|f| f.used != frame)
            .map(|f| (f.used, f.id))
            .collect();
        idle.sort_unstable();
        let gone: HashSet<FemId> = idle
            .iter()
            .take(idle.len().saturating_sub(FEMS_KEPT))
            .map(|(_, id)| *id)
            .collect();
        for &id in &gone {
            self.updates.push(MeshUpdate::RemoveFem(id));
        }
        self.fems.retain(|f| !gone.contains(&f.id));
        // a surface refused is offered again, once, where idle ones were dropped
        if !gone.is_empty() {
            for f in self
                .fems
                .iter_mut()
                .filter(|f| f.refused.is_some() && !f.retried)
            {
                let Some((_, shape)) = self.shapes.iter().find(|(k, _)| *k == f.geometry) else {
                    continue;
                };
                f.refused = None;
                f.retried = true;
                f.values = None;
                self.updates.push(MeshUpdate::AddFem {
                    id: f.id,
                    shape: shape.clone(),
                });
            }
        }
        // the cuts made: those on the renderer, and the last few
        let cuts: Vec<GeometryKey> = self
            .shapes
            .iter()
            .map(|(k, _)| *k)
            .filter(|k| *k != GeometryKey::Surface)
            .collect();
        let drop = cuts.len().saturating_sub(CUTS_KEPT);
        let dropped: Vec<GeometryKey> = cuts
            .into_iter()
            .filter(|k| !self.fems.iter().any(|f| f.geometry == *k) && !self.fresh.contains(k))
            .take(drop)
            .collect();
        self.shapes.retain(|(k, _)| !dropped.contains(k));
        self.outlines.retain(|(k, _), _| !dropped.contains(k));
        self.fresh.clear();
        // the values of each variable: the last few times
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut keep = vec![false; self.values.len()];
        for (i, ((var, _), _, _)) in self.values.iter().enumerate().rev() {
            let n = seen.entry(var.clone()).or_default();
            *n += 1;
            keep[i] = *n <= VALUES_KEPT;
        }
        let mut i = 0;
        self.values.retain(|_| {
            i += 1;
            keep[i - 1]
        });
        // the values on the geometries kept: the last few
        let shapes: Vec<GeometryKey> = self.shapes.iter().map(|(k, _)| *k).collect();
        let mut seen: HashMap<(GeometryKey, String), usize> = HashMap::new();
        self.on_shapes.reverse();
        self.on_shapes.retain(|((g, var, _), _)| {
            let n = seen.entry((*g, var.clone())).or_default();
            *n += 1;
            *n <= VALUES_KEPT && shapes.contains(g)
        });
        self.on_shapes.reverse();
        // the pieces of the perfusion: those drawn last, and the last few made
        let mut idle: Vec<(u64, usize)> = self
            .flow
            .iter()
            .enumerate()
            .filter(|(_, (_, _, used))| *used != frame)
            .map(|(i, (_, _, used))| (*used, i))
            .collect();
        idle.sort_unstable();
        let gone: HashSet<usize> = idle
            .iter()
            .take(idle.len().saturating_sub(FLOW_KEPT))
            .map(|(_, i)| *i)
            .collect();
        let mut i = 0;
        self.flow.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
        // the iso-surfaces
        let mut idle: Vec<(u64, (String, u32, u32))> = self
            .isos
            .iter()
            .filter(|(_, m)| m.used != frame)
            .map(|(k, m)| (m.used, k.clone()))
            .collect();
        idle.sort_unstable();
        for (_, key) in idle.iter().take(idle.len().saturating_sub(ISO_KEPT)) {
            if let Some(m) = self.isos.remove(key)
                && let Some((id, _)) = m.mesh
                && m.uploaded
            {
                self.updates.push(MeshUpdate::RemoveMesh(id));
            }
        }
    }
}

/// What a panel says of the walls past the [`MAX_TAGS`] a surface can show, of the walls `tags`
/// of a mesh, where it is to show some of them (`shown`: the walls named; none: every wall).
fn walls_left_out(tags: &[String], shown: Option<&[String]>) -> Option<String> {
    let past: Vec<&str> = tags
        .iter()
        .skip(MAX_TAGS)
        .filter(|t| shown.is_none_or(|names| names.contains(t)))
        .map(String::as_str)
        .collect();
    let (last, others) = past.split_last()?;
    let (names, are) = if others.is_empty() {
        ((*last).to_owned(), "is")
    } else {
        (format!("{} and {last}", others.join(", ")), "are")
    };
    Some(format!(
        "The mesh has {} walls: the first {MAX_TAGS} are shown, and {names} {are} not.",
        tags.len()
    ))
}

/// The least value above 0 of `values` (none: no value above 0).
fn least_above_0(values: &[f32]) -> Option<f32> {
    values
        .iter()
        .copied()
        .filter(|v| *v > 0.0 && v.is_finite())
        .reduce(f32::min)
}

/// The scale of variable `var` of the mesh `m` at `time` as `settings` draw it.
fn mesh_scale_of(
    m: &MeshShown,
    settings: &crate::PanelSettings,
    var: &MeshVar,
    time: u32,
) -> Resolved {
    // (a mesh's variables open linear)
    let log = settings.log.unwrap_or(false);
    resolve(&settings.range, log, &mesh_stats(m, var, time))
}

/// The colour range's statistics of variable `var` of the mesh `m` at `time`.
fn mesh_stats(m: &MeshShown, var: &MeshVar, time: u32) -> RangeStats {
    let source = m.source.as_ref();
    let key = var.key();
    let at = if var.timed() { time } else { 0 };
    let least = m.leasts.get(&(key.clone(), at)).copied().flatten();
    RangeStats {
        all_times: source.extent(&key, None),
        this_time: if var.timed() {
            source.extent(&key, Some(time))
        } else {
            source.extent(&key, None)
        },
        least_positive_this_time: least.map(f64::from),
        histogram: None,
    }
}

/// The values of the iso-surfaces of variable `var` of the mesh `m` at `time` as `settings` draw
/// them, with their slots.
fn mesh_iso_values(
    m: &MeshShown,
    settings: &crate::PanelSettings,
    var: &MeshVar,
    time: u32,
) -> Vec<(usize, f32)> {
    let raw = raw_mesh_range(&settings.range, m.source.as_ref(), var);
    iso_values(
        &settings.iso,
        mesh_scale_of(m, settings, var, time).scale,
        raw,
    )
}

/// The values a variable takes for its colour range: the extent over the times written; 0 to 1
/// where none is known.
fn raw_extent(source: &dyn MeshSource, var: &MeshVar) -> [f64; 2] {
    source.extent(&var.key(), None).unwrap_or([0.0, 1.0])
}

/// The colour range a panel asks for before it is widened to draw.
fn raw_mesh_range(range: &RangeMode, source: &dyn MeshSource, var: &MeshVar) -> [f64; 2] {
    match *range {
        RangeMode::Fixed { lo, hi } => [lo, hi],
        _ => raw_extent(source, var),
    }
}

impl Presenter {
    /// Show the mesh store `source` (none: none): its variables are the panels' as
    /// [`mesh_images`] names them. What was made of the last one is forgotten, and the host
    /// told to forget what it put on its renderer.
    pub fn set_mesh(&mut self, source: Option<Arc<dyn MeshSource>>) {
        let mut forgotten = Vec::new();
        if let Some(old) = self.mesh.take() {
            forgotten.extend(old.updates);
            forgotten.extend(old.fems.iter().map(|f| MeshUpdate::RemoveFem(f.id)));
            forgotten.extend(
                old.isos
                    .values()
                    .filter(|m| m.uploaded)
                    .filter_map(|m| m.mesh.as_ref())
                    .map(|(id, _)| MeshUpdate::RemoveMesh(*id)),
            );
        }
        self.mesh = source.map(MeshShown::new);
        if let Some(m) = &mut self.mesh {
            m.updates = forgotten;
        } else {
            self.forgotten.extend(forgotten);
        }
    }

    /// The mesh store shown.
    pub fn mesh_source(&self) -> Option<&Arc<dyn MeshSource>> {
        self.mesh.as_ref().map(|m| &m.source)
    }

    /// The images of the mesh store shown ([`mesh_images`]).
    pub fn mesh_images(&self) -> Vec<ImageInfo> {
        self.mesh
            .as_ref()
            .map(|m| m.images.iter().map(|(i, _)| i.clone()).collect())
            .unwrap_or_default()
    }

    /// The variable of the mesh store shown that image `name` is.
    pub fn mesh_var(&self, name: &str) -> Option<&MeshVar> {
        let m = self.mesh.as_ref()?;
        m.images
            .iter()
            .find(|(i, _)| i.name == name)
            .map(|(_, v)| v)
    }

    /// What the mesh panels of the last frames need made, each asked for once: the host makes
    /// each with [`make`] and gives it back with [`Presenter::set_mesh_made`].
    pub fn take_mesh_wants(&mut self) -> Vec<MeshWant> {
        let Some(m) = &mut self.mesh else {
            return Vec::new();
        };
        let wants = std::mem::take(&mut m.wants);
        m.asked.extend(wants.iter().cloned());
        wants
    }

    /// What was made of `want` (or why it could not be).
    pub fn set_mesh_made(&mut self, want: &MeshWant, made: Result<MeshMade, String>) {
        let Some(m) = &mut self.mesh else {
            return;
        };
        m.asked.remove(want);
        let made = match made {
            Ok(made) => {
                m.failed.remove(want);
                made
            }
            Err(why) => {
                let tries = m.failed.get(want).map_or(0, |f| f.1) + 1;
                m.failed.insert(want.clone(), (why, tries));
                return;
            }
        };
        match (want, made) {
            (MeshWant::Geometry(key), MeshMade::Geometry(shape)) => {
                m.shapes.retain(|(k, _)| k != key);
                m.shapes.push((*key, shape));
                m.fresh.push(*key);
            }
            (
                MeshWant::Values { var, time },
                MeshMade::Values {
                    values,
                    per_cell,
                    least,
                },
            ) => {
                m.leasts.insert((var.clone(), *time), least);
                m.values.retain(|((v, t), _, _)| !(v == var && t == time));
                m.values.push(((var.clone(), *time), values, per_cell));
            }
            (
                MeshWant::OnGeometry {
                    geometry,
                    var,
                    time,
                },
                MeshMade::Values { values, least, .. },
            ) => {
                m.leasts.insert((var.clone(), *time), least);
                let key = (*geometry, var.clone(), *time);
                m.on_shapes.retain(|(k, _)| *k != key);
                m.on_shapes.push((key, values));
            }
            (
                MeshWant::PressureLines { .. }
                | MeshWant::Arrows { .. }
                | MeshWant::FaceArrows { .. }
                | MeshWant::FlowLines { .. },
                made @ (MeshMade::Lines(_) | MeshMade::Arrows(_)),
            ) => {
                m.flow.retain(|(w, _, _)| w != want);
                m.flow.push((want.clone(), made, m.frame));
            }
            (MeshWant::Iso { var, time, level }, MeshMade::Iso(iso)) => {
                let mesh = (iso.mesh.triangles() > 0).then(|| {
                    let id = m.next_mesh;
                    m.next_mesh += 1;
                    (id, Arc::new(iso.mesh))
                });
                m.isos.insert(
                    (var.clone(), *time, *level),
                    IsoMade {
                        mesh,
                        complete: iso.complete,
                        span: iso.span,
                        uploaded: false,
                        used: m.frame,
                    },
                );
            }
            _ => {}
        }
    }

    /// What the host does on its renderer for the mesh panels since the last call, in order.
    pub fn take_mesh_updates(&mut self) -> Vec<MeshUpdate> {
        let mut out = std::mem::take(&mut self.forgotten);
        if let Some(m) = &mut self.mesh {
            out.append(&mut m.updates);
        }
        out
    }

    /// The renderer refused surface `id`: `why` is what its panels say ([`fem_refusal`]).
    pub fn fem_refused(&mut self, id: FemId, why: String) {
        self.geometry_fem_refused(id);
        if let Some(f) = self
            .mesh
            .as_mut()
            .and_then(|m| m.fems.iter_mut().find(|f| f.id == id))
        {
            f.refused = Some(why);
        }
    }

    /// Ask again for what could not be made (the store was written further, or a read is
    /// retried).
    pub fn retry_mesh(&mut self) {
        if let Some(m) = &mut self.mesh {
            m.failed.clear();
        }
    }

    /// Whether the mesh can be shown at output time `time` as it is drawn now (playback steps
    /// there once it can); what is missing is asked for ([`Presenter::take_mesh_wants`]). None
    /// where no mesh was drawn.
    pub fn mesh_ready(&mut self, time: u32) -> Option<bool> {
        self.mesh.as_mut()?.ready_at(time)
    }

    /// Whether everything the mesh panels of the last frame wanted was made and handed to the
    /// host (a final frame waits for it).
    pub fn mesh_settled(&self) -> bool {
        self.forgotten.is_empty()
            && self
                .mesh
                .as_ref()
                .is_none_or(|m| m.wants.is_empty() && m.asked.is_empty() && m.updates.is_empty())
    }

    /// How many of the mesh's pieces could not be made (and were not made since).
    pub fn mesh_failures(&self) -> usize {
        self.mesh.as_ref().map_or(0, |m| m.failed.len())
    }

    /// What was made of the mesh so far, shared (cheap: the pieces are not copied).
    pub fn mesh_pieces(&self) -> MeshPieces {
        let Some(m) = &self.mesh else {
            return MeshPieces::default();
        };
        MeshPieces {
            shapes: m.shapes.clone(),
            values: m.values.clone(),
            on_shapes: m.on_shapes.clone(),
            isos: m
                .isos
                .iter()
                .map(|(k, i)| {
                    let mesh = i.mesh.as_ref().map(|(_, mesh)| mesh.clone());
                    (k.clone(), mesh, i.complete, i.span)
                })
                .collect(),
            flow: m
                .flow
                .iter()
                .map(|(w, made, _)| (w.clone(), made.clone()))
                .collect(),
        }
    }

    /// Start from `pieces` another presenter made of the same mesh: what it made is not made
    /// again.
    pub fn seed_mesh(&mut self, pieces: MeshPieces) {
        let Some(m) = &mut self.mesh else {
            return;
        };
        m.shapes.extend(pieces.shapes);
        m.values.extend(pieces.values);
        m.on_shapes.extend(pieces.on_shapes);
        let frame = m.frame;
        m.flow
            .extend(pieces.flow.into_iter().map(|(w, made)| (w, made, frame)));
        for (key, mesh, complete, span) in pieces.isos {
            let mesh = mesh.map(|mesh| {
                let id = m.next_mesh;
                m.next_mesh += 1;
                (id, mesh)
            });
            m.isos.insert(
                key,
                IsoMade {
                    mesh,
                    complete,
                    span,
                    uploaded: false,
                    used: m.frame,
                },
            );
        }
    }

    /// Whether the presenter has mesh work for the next frame (what it asked for is not taken
    /// yet, or what it drew is not on the renderer): what is being made wakes the host itself.
    pub fn mesh_needs_frame(&self) -> bool {
        self.mesh
            .as_ref()
            .is_some_and(|m| !m.wants.is_empty() || !m.updates.is_empty())
    }

    /// What panel `panel`'s legend says of its iso-surfaces or its volume in the last frame
    /// (that those of cell values are of their mean at the vertices).
    pub fn mesh_legend(&self, panel: usize) -> Option<&str> {
        self.mesh.as_ref()?.legends.get(&panel).map(String::as_str)
    }

    /// The box of the mesh shown and whether it is of tetrahedra.
    pub fn mesh_box(&self) -> Option<((Vec3, Vec3), bool)> {
        self.mesh.as_ref().map(|m| (m.bounds, m.dim == 3))
    }

    /// The names of the mesh store's facet tags (none: no mesh store).
    pub(super) fn mesh_tags(&self) -> Option<&[String]> {
        self.mesh.as_ref().map(|m| m.tags.as_slice())
    }

    /// The scale of the colour bar of mesh panel `panel` of `doc`, and how it was set.
    pub(super) fn mesh_resolved(&self, doc: &Document, panel: usize) -> Option<Resolved> {
        let m = self.mesh.as_ref()?;
        let p = doc.panels.get(panel)?;
        let var = self.mesh_var(&p.variable)?;
        let time = time_index(doc, &m.source.times());
        Some(mesh_scale_of(m, &p.settings, var, time))
    }

    /// The values the variable of mesh panel `panel` takes.
    pub(super) fn mesh_range(&self, doc: &Document, panel: usize) -> Option<[f64; 2]> {
        let m = self.mesh.as_ref()?;
        let var = self.mesh_var(&doc.panels.get(panel)?.variable)?;
        Some(raw_extent(m.source.as_ref(), var))
    }

    /// Panel `view` of the mesh store: its layers from `first_layer` on and what it says; its
    /// camera.
    pub(super) fn mesh_panel(
        &mut self,
        doc: &Document,
        view: &ViewPort,
        first_layer: LayerId,
        layers: &mut Vec<Layer>,
        notes: &mut Vec<PanelNote>,
    ) -> Camera {
        let panel = &doc.panels[view.panel];
        let var = self.mesh_var(&panel.variable).cloned().expect("a variable");
        let look = self.look;
        let (lo, hi) = self.mesh_box().expect("a mesh").0;
        let three_d_mesh = self.mesh_box().is_some_and(|(_, t)| t);
        let framing = self.view2d(doc, view).expect("a mesh");
        let m = self.mesh.as_mut().expect("a mesh");
        let times = m.source.times();
        let time = if var.timed() {
            time_index(doc, &times)
        } else {
            0
        };
        let say = |text: String| PanelNote {
            panel: view.panel,
            text,
        };
        let settings = &panel.settings;
        let scale = mesh_scale_of(m, settings, &var, time).scale;
        let edges = settings.edges_on(true);
        let key = var.key();
        let written = !var.timed() || time < m.source.written();
        if !written {
            notes.push(say(NOT_WRITTEN.into()));
        }
        let per_cell = voxstrata_pipeline::mesh::drawn_per_cell(&var);
        // the tags shown: those named, else every facet tag
        let shown_tags: Vec<usize> = (0..m.tags.len().min(MAX_TAGS))
            .filter(|&k| {
                settings
                    .tags
                    .as_ref()
                    .is_none_or(|names| names.contains(&m.tags[k]))
            })
            .collect();
        let tags_shown = shown_tags.iter().fold(0u32, |b, &k| b | 1 << k);
        let fem_layer = |fem: FemId, edges: EdgeStyle, clip: Option<Clip>, opacity: f32| FemLayer {
            fem,
            scale,
            colormap: settings.colormap.into(),
            edges,
            tags_shown,
            tag_tint: false,
            tag_colours: look.tags.to_vec(),
            lit: true,
            opacity,
            clip,
            missing: [0.0; 4],
            on_surface: false,
        };
        let axis = mesh_slice_axis(doc, three_d_mesh);
        let extent = [f64::from(lo[axis.index()]), f64::from(hi[axis.index()])];
        let at = position_in(doc, extent, axis) as f32;
        let render_axis = super::render_axis(axis);
        let three_d = settings.view == ViewKind::ThreeD && three_d_mesh;
        // the walls past those a surface can show, where the panel would show them
        if (!three_d || settings.mode == Mode3d::Cutaway)
            && let Some(left_out) = walls_left_out(&m.tags, settings.tags.as_deref())
        {
            notes.push(say(left_out));
        }
        // draws geometry `key` in role `role` as layer `offset`, the last one drawn while it is
        // made; its outlines as the layers from OUTLINES on
        let draw = |m: &mut MeshShown,
                    role: u8,
                    geometry: GeometryKey,
                    layer: &dyn Fn(FemId) -> FemLayer,
                    offset: LayerId,
                    outlines: bool,
                    layers: &mut Vec<Layer>,
                    notes: &mut Vec<PanelNote>| {
            let want = MeshWant::Geometry(geometry);
            let shown = match m.shape(geometry) {
                Some(shape) => Some((geometry, shape)),
                None => {
                    m.ask(want.clone(), |w| {
                        matches!(w, MeshWant::Geometry(GeometryKey::Cut { .. }))
                            && geometry != GeometryKey::Surface
                    });
                    if let Some(why) = m.why(&want) {
                        notes.push(say(why.clone()));
                    }
                    m.last
                        .get(&(view.panel, role))
                        .copied()
                        .and_then(|k| Some((k, m.shape(k)?)))
                }
            };
            let Some((geometry, shape)) = shown else {
                return;
            };
            m.last.insert((view.panel, role), geometry);
            if !written {
                return;
            }
            let fem = m.fem(geometry, &key, &shape);
            if let Some(why) = &m.fems[fem].refused {
                notes.push(say(why.clone()));
                return;
            }
            let (filled, waiting) = m.fill(fem, geometry, &key, time, per_cell);
            let failed = waiting.as_ref().and_then(|w| m.why(w)).cloned();
            if let Some(why) = &failed
                && !notes
                    .iter()
                    .any(|n| n.panel == view.panel && n.text == *why)
            {
                notes.push(say(why.clone()));
            }
            // while its values are made nothing is drawn; where they could not be read, the
            // shape bare (every value missing: in the look's neutral), with the note
            if !filled && failed.is_none() {
                return;
            }
            let mut kind = layer(m.fems[fem].id);
            if !filled {
                kind.missing = look.bare;
            }
            layers.push(Layer {
                id: first_layer + offset,
                visible: true,
                kind: LayerKind::Fem(kind),
            });
            if outlines {
                for &k in &shown_tags {
                    let Some(segments) = shape.outlines.get(k).filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    // (made once: the renderer keeps it as long as it is the same)
                    let outline = m.outlines.entry((geometry, k)).or_insert_with(|| {
                        segments
                            .iter()
                            .map(|&[a, b]| crate::flow::segment(a, b, geometry.plane()))
                            .collect()
                    });
                    let colour = look
                        .tags
                        .get(k % look.tags.len().max(1))
                        .copied()
                        .unwrap_or([1.0; 4]);
                    layers.push(Layer {
                        id: first_layer + OUTLINES + k as LayerId,
                        visible: true,
                        kind: LayerKind::Lines(LinesLayer {
                            segments: outline.clone(),
                            colour: LineColour::Fixed(colour),
                            width_px: OUTLINE_PX,
                            halo: Some((look.background, OUTLINE_HALO_PX)),
                            opacity: 1.0,
                            on_top: false,
                        }),
                    });
                }
            }
        };
        let camera;
        if three_d {
            camera = super::orbit_box(doc, lo, hi);
            let clip = doc.shared.clip.then(|| {
                Clip::across(
                    render_axis,
                    at,
                    match doc.shared.side {
                        Side::Low => voxstrata_render::Side::Below,
                        Side::High => voxstrata_render::Side::Above,
                    },
                )
            });
            match settings.mode {
                Mode3d::Volume => {
                    // the variable resampled into the bricks of the mesh's grid, drawn as voxels
                    if voxstrata_pipeline::mesh::drawn_per_cell(&var) {
                        m.legends.insert(
                            view.panel,
                            "The volume of the mean of the cells at the vertices.".to_owned(),
                        );
                    }
                    if !self.mesh_volumes_made {
                        notes.push(say(NO_MESH_VOLUMES.into()));
                    } else if written {
                        let id = first_layer + SURFACE;
                        let name = panel.variable.as_str();
                        let colormap = settings.colormap.into();
                        let source = self.sources.get(name);
                        let refused = source.and_then(|s| self.refusal(name, &s.grid()));
                        let volume = super::mesh_volume::volume_layer(
                            source.zip(self.ids.get(name).copied()),
                            refused,
                            &look.volume.with(&doc.shared.volume),
                            (view.panel, id),
                            time,
                            scale,
                            colormap,
                            clip,
                            notes,
                        );
                        layers.extend(volume);
                    }
                }
                Mode3d::Iso => {
                    let opacity = doc.shared.tissue_opacity.clamp(0.0, 1.0);
                    draw(
                        m,
                        0,
                        GeometryKey::Surface,
                        &|fem| fem_layer(fem, EdgeStyle::Off, clip, opacity),
                        SURFACE,
                        false,
                        layers,
                        notes,
                    );
                    if written {
                        let source = m.source.clone();
                        iso_layers(
                            m,
                            &IsoPanel {
                                panel: view.panel,
                                var: &var,
                                key: &key,
                                time,
                                times: &times,
                                settings,
                                scale,
                                clip,
                                first_layer,
                            },
                            source.as_ref(),
                            layers,
                            notes,
                        );
                    }
                }
                Mode3d::Cutaway => {
                    draw(
                        m,
                        0,
                        GeometryKey::Surface,
                        &|fem| {
                            let style = if edges {
                                EdgeStyle::All
                            } else {
                                EdgeStyle::Off
                            };
                            FemLayer {
                                tag_tint: true,
                                ..fem_layer(fem, style, clip, 1.0)
                            }
                        },
                        SURFACE,
                        false,
                        layers,
                        notes,
                    );
                    if clip.is_some() {
                        let cut = GeometryKey::Cut {
                            axis: render_axis,
                            at: at.to_bits(),
                            keeps_plane: doc.shared.side == Side::High,
                        };
                        draw(
                            m,
                            1,
                            cut,
                            // flat: a value on the cut has the colour of the legend and
                            // of the slice there
                            &|fem| {
                                let style = if edges {
                                    EdgeStyle::Boundary
                                } else {
                                    EdgeStyle::Off
                                };
                                FemLayer {
                                    lit: false,
                                    ..fem_layer(fem, style, None, 1.0)
                                }
                            },
                            CUT_FACE,
                            true,
                            layers,
                            notes,
                        );
                    }
                }
            }
            if let Some(colour) = look.bounds {
                layers.push(Layer {
                    id: first_layer + BOUNDS,
                    visible: true,
                    kind: LayerKind::Box(BoxLayer {
                        min: lo,
                        max: hi,
                        color: colour,
                        fill: Default::default(),
                    }),
                });
            }
        } else {
            let um_per_px = framing.um_per_point / f64::from(view.scale.max(1e-3));
            let [u, v] = render_axis.in_plane();
            let mut centre = Vec3::ZERO;
            centre[render_axis.index()] = at;
            centre[u] = framing.centre_um[0] as f32;
            centre[v] = framing.centre_um[1] as f32;
            let height = (f64::from(view.size[1].max(1)) * um_per_px) as f32;
            camera = Camera::slice(render_axis, centre, height);
            let (geometry, style) = if three_d_mesh {
                // (a cut keeps the vertices on its plane above it, so that on the mesh's lower
                // bound it meets no cell: there it is made a hair within the mesh)
                let k = render_axis.index();
                let within = at.max(lo[k] + 1e-5 * (hi[k] - lo[k]));
                (
                    GeometryKey::Cut {
                        axis: render_axis,
                        at: within.to_bits(),
                        keeps_plane: false,
                    },
                    EdgeStyle::Boundary,
                )
            } else {
                (GeometryKey::Surface, EdgeStyle::All)
            };
            let opacity = doc.shared.tissue_opacity.clamp(0.0, 1.0);
            draw(
                m,
                0,
                geometry,
                &|fem| {
                    let mut l = fem_layer(
                        fem,
                        if edges { style } else { EdgeStyle::Off },
                        None,
                        opacity,
                    );
                    l.lit = false;
                    l
                },
                SURFACE,
                true,
                layers,
                notes,
            );
            if three_d_mesh
                && let Some(shape) = m.shape(geometry)
                && shape.geometry.triangles.is_empty()
            {
                notes.push(say(format!(
                    "The plane at {} = {} cuts no cell of the mesh: move the slice into it.",
                    render_axis.label(),
                    format_quantity(f64::from(at), "um", 4)
                )));
            }
        }
        // the perfusion: its pressure lines and its arrows on the slice or the cutaway's faces, its
        // flow lines from the slice's plane
        let clip = (three_d && doc.shared.clip)
            .then(|| Clip::across(render_axis, at, render_side(doc.shared.side)));
        let plane = Plane {
            axis: render_axis,
            position: at,
            ideal: 0,
            px_per_um: if three_d {
                super::pixels_per_unit(&camera, view.size) / view.scale.max(1e-3)
            } else {
                (1.0 / framing.um_per_point.max(1e-12)) as f32
            },
            three_d,
            cutaway: three_d && settings.mode == Mode3d::Cutaway,
            clip,
            keep: clip.is_some().then_some(doc.shared.side),
            time,
        };
        let m = self.mesh.as_mut().expect("a mesh");
        let flow = flow_layers(
            m,
            &mut self.flow.legends,
            view.panel,
            settings,
            &plane,
            notes,
        );
        layers.extend(flow.into_iter().map(|(offset, kind)| Layer {
            id: first_layer + offset,
            visible: true,
            kind,
        }));
        // the vessel trees, in 3D
        if three_d && let Some(trees) = &self.vessels {
            let shown = TubesShown {
                id: MESH_TUBES,
                scale,
                clip,
                bounds: (lo, hi),
            };
            if let Some(kind) = tubes_layer(doc, settings, trees, &shown) {
                layers.push(Layer {
                    id: first_layer + TUBES,
                    visible: true,
                    kind,
                });
                notes.extend(tubes_not_drawn(trees).map(say));
            }
        }
        camera
    }

    /// Start a frame of the mesh panels: their legends are said again.
    pub(super) fn mesh_frame_start(&mut self, panels: &[usize]) {
        let Some(m) = &mut self.mesh else {
            return;
        };
        // a host draws its panels with a call each, or all with one: the window's frame ends
        // where a panel is drawn again, and what that frame left idle is forgotten past a few
        if m.frame == 0 || panels.iter().any(|p| m.drawn.contains(p)) {
            if m.frame > 0 {
                m.trim();
            }
            m.frame += 1;
            m.drawn.clear();
        }
        for p in panels {
            m.drawn.insert(*p);
            m.legends.remove(p);
        }
    }
}

/// What the iso-surfaces of a mesh panel are of.
struct IsoPanel<'a> {
    panel: usize,
    var: &'a MeshVar,
    key: &'a str,
    time: u32,
    times: &'a [f64],
    settings: &'a crate::PanelSettings,
    scale: Scale,
    clip: Option<Clip>,
    first_layer: LayerId,
}

/// The iso-surfaces of `p`'s panel as layers, and what it says of them.
fn iso_layers(
    m: &mut MeshShown,
    p: &IsoPanel<'_>,
    source: &dyn MeshSource,
    layers: &mut Vec<Layer>,
    notes: &mut Vec<PanelNote>,
) {
    let say = |text: String| PanelNote {
        panel: p.panel,
        text,
    };
    let name = p.var.name.as_str();
    let units = &p.var.units;
    let raw = raw_mesh_range(&p.settings.range, source, p.var);
    let auto = p.settings.iso.contains(&Iso::Auto);
    if auto
        && let Some(note) = uniform_note(
            name,
            units,
            raw,
            &p.settings.range,
            &time_said(p.times, p.time),
            [source.written(), p.times.len() as u32],
        )
    {
        notes.push(say(note));
    }
    if voxstrata_pipeline::mesh::drawn_per_cell(p.var) {
        m.legends.insert(
            p.panel,
            "Iso-surfaces of the mean of the cells at the vertices.".to_owned(),
        );
    }
    let colormap: voxstrata_render::Colormap = p.settings.colormap.into();
    let levels = mesh_iso_values(m, p.settings, p.var, p.time);
    m.isos_of
        .insert(p.panel, (p.var.clone(), p.settings.clone(), m.frame));
    // the levels wanted now: an iso-surface of the variable at another level or time on its
    // way holds the next back (the latest levels of a dragged range are made, not each)
    let wanted: Vec<(u32, u32)> = levels
        .iter()
        .map(|&(_, value)| (p.time, value.to_bits()))
        .collect();
    let mut all_made = true;
    let mut drawn: Vec<IsoMade> = Vec::new();
    let frame = m.frame;
    for &(slot, value) in &levels {
        let key = (p.key.to_owned(), p.time, value.to_bits());
        let want = MeshWant::Iso {
            var: p.key.to_owned(),
            time: p.time,
            level: value.to_bits(),
        };
        let Some(made) = m.isos.get_mut(&key) else {
            all_made = false;
            let var = p.key.to_owned();
            m.ask(want.clone(), |w| {
                matches!(w, MeshWant::Iso { var: v, time, level }
                    if *v == var && !wanted.contains(&(*time, *level)))
            });
            if let Some(why) = m.why(&want) {
                notes.push(say(why.clone()));
            }
            continue;
        };
        made.used = frame;
        if let Some((id, mesh)) = &made.mesh {
            if !made.uploaded {
                m.updates.push(MeshUpdate::AddMesh {
                    id: *id,
                    mesh: mesh.clone(),
                });
                made.uploaded = true;
            }
            layers.push(Layer {
                id: p.first_layer + ISO + slot as LayerId,
                visible: true,
                kind: LayerKind::Mesh(MeshLayer {
                    mesh: *id,
                    colour: legend_colour(colormap, p.scale.map(value).unwrap_or(0.0)),
                    clip: p.clip,
                    lit: true,
                }),
            });
        }
        drawn.push(made.clone());
    }
    if drawn.iter().any(|d| !d.complete) {
        notes.push(say(
            "The iso-surface is incomplete: the graphics device holds only a part of it.".into(),
        ));
    }
    if all_made
        && !drawn.is_empty()
        && drawn.iter().all(|d| d.mesh.is_none())
        && let Some([lo, hi]) = drawn[0].span
    {
        notes.push(say(no_iso_note(
            name,
            units,
            [f64::from(lo), f64::from(hi)],
            &time_said(p.times, p.time),
        )));
    }
}

/// What the perfusion of the mesh of `source` is, as a panel of `settings` draws it: the
/// pressure's range and units, the largest speed of the cells' velocity (um/s), the velocity
/// in the place of the bar's flow where the panel chose it.
pub(super) fn mesh_flow_of(source: &dyn MeshSource, settings: &crate::PanelSettings) -> FlowOf {
    let pressure =
        pressure_of(source).and_then(|v| Some((source.extent(&v.key(), None)?, v.units)));
    let velocity = source
        .peak_speed()
        .map(|peak| (peak as f32, VELOCITY_UNITS.to_owned()));
    let chosen = match (&settings.vectors, &velocity) {
        (crate::VectorOverlay::Velocity, Some((peak, units))) => {
            Some(("Fluid velocity".to_owned(), units.clone(), *peak))
        }
        _ => None,
    };
    FlowOf {
        pressure,
        velocity,
        chosen,
        over: Over::Mesh,
    }
}

/// The units of the velocity of a result/4 store.
const VELOCITY_UNITS: &str = "um/s";

/// The layers of the perfusion of panel `panel` of `settings` on `plane` (each with its offset
/// from the panel's first layer), from the pieces made of `m`: the pressure lines on the
/// geometries the panel draws (the 2D cut, the surface of a mesh of triangles, the surface and
/// the cut face of the cutaway), the arrows there and the flow lines; its legend into
/// `legends`, what it says into `notes`.
fn flow_layers(
    m: &mut MeshShown,
    legends: &mut HashMap<usize, FlowLegend>,
    panel: usize,
    settings: &crate::PanelSettings,
    plane: &Plane,
    notes: &mut Vec<PanelNote>,
) -> Vec<(u64, LayerKind)> {
    let of = mesh_flow_of(m.source.as_ref(), settings);
    let plan = plan(settings, plane, &of);
    legends.insert(panel, plan.legend.clone());
    notes.extend(plan.notes.iter().map(|text| PanelNote {
        panel,
        text: text.clone(),
    }));
    let mut layers = Vec::new();
    let at = plane.position.to_bits();
    let mut wanted = Vec::new();
    if plan.pressure.is_some() {
        // the slice's (or the surface's of a mesh of triangles), the cutaway's surface; its cut
        let roles = 0..=u8::from(plane.three_d && plane.clip.is_some());
        wanted.extend(roles.filter_map(|role| {
            let geometry = *m.last.get(&(panel, role))?;
            Some(MeshWant::PressureLines { geometry })
        }));
    }
    if let Some(speed) = &plan.speed {
        if speed.arrows {
            let spacing = speed.spacing.to_bits();
            wanted.push(if plane.three_d {
                MeshWant::FaceArrows {
                    cut: plane.keep.map(|keep| (plane.axis, at, keep)),
                    spacing,
                }
            } else {
                MeshWant::Arrows {
                    axis: plane.axis,
                    at,
                    spacing,
                }
            });
        }
        if speed.lines {
            wanted.push(MeshWant::FlowLines {
                axis: plane.axis,
                at,
                in_plane: !plane.three_d,
                keep: plane.keep,
            });
        }
    }
    // the pressure lines of all the geometries, as one layer
    let mut pressure: Vec<(Arc<[Segment]>, Option<Clip>)> = Vec::new();
    for want in wanted {
        let Some(made) = m.flow_made(&want) else {
            if let Some(why) = m.why(&want)
                && !notes.iter().any(|n| n.panel == panel && n.text == *why)
            {
                notes.push(PanelNote {
                    panel,
                    text: why.clone(),
                });
            }
            let kind = std::mem::discriminant(&want);
            m.ask(want, |w| std::mem::discriminant(w) == kind);
            continue;
        };
        let speed = plan.speed.as_ref();
        match (&want, made, speed) {
            (MeshWant::PressureLines { geometry }, MeshMade::Lines(lines), _) => {
                // (the cut lies on the clip's plane: the surface alone is cut)
                let clip = plane.clip.filter(|_| *geometry == GeometryKey::Surface);
                pressure.push((lines, clip));
            }
            (
                MeshWant::Arrows { .. } | MeshWant::FaceArrows { .. },
                MeshMade::Arrows(arrows),
                Some(speed),
            ) => {
                let shown = m.shown_flow.arrows(panel, &arrows.arrows, speed.cutoff);
                layers.push(arrows_layer(shown, speed));
                crate::flow::say_full(legends.get_mut(&panel), arrows.full, plane.three_d);
            }
            (MeshWant::FlowLines { .. }, MeshMade::Lines(lines), Some(speed)) => {
                let shown = m.shown_flow.lines(panel, &lines, speed.cutoff);
                layers.push(lines_layer(shown, speed));
            }
            _ => {}
        }
    }
    if !pressure.is_empty() {
        layers.push(pressure_layer(m.shown_flow.pressure(panel, pressure)));
    }
    layers
}

/// The slice's axis on a mesh: z on a mesh of triangles, else the document's.
pub(super) fn mesh_slice_axis(doc: &Document, three_d: bool) -> Axis {
    if three_d {
        doc.shared.slice.axis
    } else {
        Axis::Z
    }
}

/// The slice's position along `axis` within `extent`: the document's, clamped to it; the
/// middle where it has none.
pub(super) fn position_in(doc: &Document, extent: [f64; 2], axis: Axis) -> f64 {
    let [lo, hi] = extent;
    doc.shared.slice.position_um[axis.index()]
        .filter(|p| p.is_finite())
        .unwrap_or(0.5 * (lo + hi))
        .clamp(lo, hi)
}

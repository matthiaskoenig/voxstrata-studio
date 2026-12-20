//! The panels of a mesh store (`result/4`): the triangles of a 2D mesh; the cut of a 3D mesh by
//! the slice's plane in 2D; its surface clipped by that plane with the cut on the plane (the
//! cutaway), or its iso-surfaces in its see-through surface, in 3D.
//!
//! What a panel draws is made off the frame: the presenter asks for it ([`MeshWant`], taken by
//! the host with [`Presenter::take_mesh_wants`]), the host makes it ([`make`], on a thread or
//! a task) and gives it back ([`Presenter::set_mesh_made`]); the presenter keeps what was made
//! by mesh, plane and variable, time and level, and tells the host what to put on the renderer
//! ([`Presenter::take_mesh_updates`]). A frame never waits: while a new cut or the values of a
//! new time are made, a panel draws the last ones (a final frame waits for
//! [`Presenter::mesh_settled`]).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::mesh::{FemMesh, MeshSource, MeshVar, MeshVarKind};
use voxstrata_data::{DataError, ImageInfo, ImageKind};
use voxstrata_pipeline::iso::uniform_span;
use voxstrata_pipeline::mesh::{IsoShape, MeshMaker, MeshShape, drawn_values};
use voxstrata_pipeline::range::{RangeStats, resolve};
use voxstrata_render::{
    BoxLayer, Camera, Clip, EdgeStyle, FemError, FemId, FemLayer, Layer, LayerId, LayerKind,
    LineColour, LinesLayer, MeshId, MeshLayer, Scale, Segment, TriMesh,
};

use super::{NOT_WRITTEN, PanelNote, Presenter, ViewPort, iso_values, legend_colour};
use crate::format::{distinct_digits, format_quantity, format_time, time_unit};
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

/// The width in px of the outlines of the tags, and of the halo beneath them.
const OUTLINE_PX: f32 = 2.0;
const OUTLINE_HALO_PX: f32 = 4.0;

/// What a mesh panel draws its values on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

/// What a mesh panel needs made off the frame.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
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
    /// The mean at the vertices of the cell values of `var` at `time` (what its iso-surfaces
    /// are of), made once for every level.
    Vertices {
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
}

/// A [`MeshWant`] with what the presenter already holds for it (the values an iso-surface or
/// an interpolation is made of): what a host makes with [`make`].
#[derive(Clone, Debug)]
pub struct MeshJob {
    /// What is wanted.
    pub want: MeshWant,
    input: Input,
}

/// What a job is made of besides the mesh and the store.
#[derive(Clone, Debug)]
enum Input {
    None,
    /// Values at the vertices (an iso-surface's) or of the cells (their means').
    Values(Arc<[f32]>),
    /// A geometry and the values at the vertices to interpolate to its points.
    OnShape(Arc<MeshShape>, Arc<[f32]>),
}

/// What was made for a [`MeshWant`].
#[derive(Clone, Debug, PartialEq)]
pub enum MeshMade {
    /// A geometry.
    Geometry(MeshShape),
    /// Values: one per vertex (or point of a geometry), or one per cell (`per_cell`).
    Values {
        /// The values in float32.
        values: Arc<[f32]>,
        /// Whether one per cell.
        per_cell: bool,
    },
    /// An iso-surface.
    Iso(IsoShape),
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
            String::new(),
        ),
    };
    ImageInfo {
        name,
        long_name,
        units: var.units.clone(),
        kind,
        description,
    }
}

/// Make `want` of `source` with `maker`: read its values and make its geometry or its
/// iso-surface. An error is what the panel says.
pub async fn make(
    maker: &MeshMaker,
    source: &dyn MeshSource,
    job: &MeshJob,
) -> Result<MeshMade, String> {
    let want = &job.want;
    let values = |var: &str, time: u32| {
        let var = var.to_owned();
        async move {
            let Some(v) = source.variables().into_iter().find(|v| v.key() == var) else {
                return Err(format!("The store has no variable {var}."));
            };
            let raw = source.values(&var, time).await.map_err(|e| match e {
                DataError::NotWritten => NOT_WRITTEN.to_owned(),
                e => format!("The values of {} could not be read ({e}).", v.name),
            })?;
            Ok(drawn_values(&v, &raw, &source.cell_of_value()))
        }
    };
    let failed = |what: &str, e: voxstrata_pipeline::mesh::MeshError| {
        format!("The {what} of the mesh could not be made ({e}).")
    };
    match want {
        MeshWant::Geometry(GeometryKey::Surface) => maker
            .surface()
            .await
            .map(MeshMade::Geometry)
            .map_err(|e| failed("surface", e)),
        MeshWant::Geometry(GeometryKey::Cut {
            axis,
            at,
            keeps_plane,
        }) => maker
            .cut(*axis, f32::from_bits(*at), *keeps_plane)
            .await
            .map(MeshMade::Geometry)
            .map_err(|e| failed("cut", e)),
        MeshWant::Values { var, time } => {
            let (values, per_cell) = values(var, *time).await?;
            Ok(MeshMade::Values {
                values: values.into(),
                per_cell,
            })
        }
        MeshWant::Vertices { .. } => {
            let Input::Values(per_cell) = &job.input else {
                return Err("The means at the vertices were asked for without values.".into());
            };
            maker
                .averaged(per_cell)
                .await
                .map(|v| MeshMade::Values {
                    values: v.into(),
                    per_cell: false,
                })
                .map_err(|e| failed("mean at the vertices", e))
        }
        MeshWant::OnGeometry { .. } => {
            let Input::OnShape(shape, nodal) = &job.input else {
                return Err("The values on a cut were asked for without values.".into());
            };
            Ok(MeshMade::Values {
                values: shape.nodal(nodal).into(),
                per_cell: false,
            })
        }
        MeshWant::Iso { level, .. } => {
            let Input::Values(nodal) = &job.input else {
                return Err("An iso-surface was asked for without values.".into());
            };
            maker
                .iso(nodal, f32::from_bits(*level))
                .await
                .map(MeshMade::Iso)
                .map_err(|e| failed("iso-surface", e))
        }
    }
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
type SharedIso = ((String, u32, u32), Option<Arc<TriMesh>>, bool, Option<[f32; 2]>);

/// What a presenter made of its mesh (cuts, values, iso-surfaces), shared: another presenter
/// of the same store starts from it ([`Presenter::mesh_pieces`], [`Presenter::seed_mesh`]).
#[derive(Clone, Default)]
pub struct MeshPieces {
    shapes: Vec<(GeometryKey, Arc<MeshShape>)>,
    values: Vec<MadeValues>,
    vertices: Vec<MadeVertices>,
    on_shapes: Vec<MadeOnShape>,
    isos: Vec<SharedIso>,
}

/// The mesh a presenter shows and what was made of it.
pub(super) struct MeshShown {
    pub(super) source: Arc<dyn MeshSource>,
    mesh: Arc<FemMesh>,
    images: Vec<(ImageInfo, MeshVar)>,
    /// The box of its vertices, um.
    pub(super) bounds: (Vec3, Vec3),
    /// The names of its facet tags (the walls; edges in 2D), in order.
    tags: Vec<String>,
    /// The geometries made, the most recent last.
    shapes: Vec<(GeometryKey, Arc<MeshShape>)>,
    /// The values made by variable and time, the most recent last.
    values: Vec<MadeValues>,
    /// The means at the vertices of cell values by variable and time, the most recent last.
    vertices: Vec<MadeVertices>,
    /// The values at the points of a geometry by geometry, variable and time, the most recent
    /// last.
    on_shapes: Vec<MadeOnShape>,
    isos: HashMap<(String, u32, u32), IsoMade>,
    /// Why a want could not be made, and how often it was tried.
    failed: HashMap<MeshWant, (String, u32)>,
    /// The jobs to take, and the wants taken and not made yet.
    wants: Vec<MeshJob>,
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
    next_fem: FemId,
    next_mesh: MeshId,
    frame: u64,
}

impl MeshShown {
    fn new(source: Arc<dyn MeshSource>) -> MeshShown {
        let mesh = source.mesh();
        let [lo, hi] = mesh.bounds();
        let to = |v: [f64; 3]| Vec3::from(v.map(|x| x as f32));
        let images = source
            .variables()
            .into_iter()
            .map(|v| (image_of(&v), v))
            .collect();
        MeshShown {
            tags: mesh.facet_tags.iter().map(|(n, _)| n.clone()).collect(),
            bounds: (to(lo), to(hi)),
            mesh,
            images,
            source,
            shapes: Vec::new(),
            values: Vec::new(),
            vertices: Vec::new(),
            on_shapes: Vec::new(),
            isos: HashMap::new(),
            failed: HashMap::new(),
            wants: Vec::new(),
            asked: HashSet::new(),
            drawn: HashSet::new(),
            fresh: Vec::new(),
            fems: Vec::new(),
            updates: Vec::new(),
            last: HashMap::new(),
            legends: HashMap::new(),
            next_fem: 1,
            next_mesh: FIRST_MESH_ISO,
            frame: 0,
        }
    }

    /// Whether `want` is to be taken or on its way.
    fn pending(&self, want: &MeshWant) -> bool {
        self.asked.contains(want) || self.wants.iter().any(|j| j.want == *want)
    }

    /// The wants on their way or to be taken.
    fn in_flight(&self) -> impl Iterator<Item = &MeshWant> {
        self.asked.iter().chain(self.wants.iter().map(|j| &j.want))
    }

    /// Ask for `want` made of `input` unless it is on its way or failed [`TRIES`] times; with
    /// `alone`, only while no other want like it is (the latest of a slider's positions is
    /// made, not each).
    fn ask_with(&mut self, want: MeshWant, input: Input, alone: impl Fn(&MeshWant) -> bool) {
        if self.pending(&want) || self.failed.get(&want).is_some_and(|f| f.1 >= TRIES) {
            return;
        }
        if self.in_flight().any(alone) {
            return;
        }
        self.wants.push(MeshJob { want, input });
    }

    /// [`MeshShown::ask_with`] of nothing but the mesh and the store.
    fn ask(&mut self, want: MeshWant, alone: impl Fn(&MeshWant) -> bool) {
        self.ask_with(want, Input::None, alone);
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

    /// The values of `var` at `time` as surface `fem` of `geometry` (`shape`) draws them: one
    /// per cell, or interpolated to its points (made off the frame, asked for here).
    fn drawn_at(
        &mut self,
        geometry: GeometryKey,
        shape: &Arc<MeshShape>,
        var: &str,
        time: u32,
    ) -> Option<(Arc<[f32]>, bool)> {
        let (values, per_cell) = self.values_at(var, time)?;
        if per_cell {
            return Some((values, true));
        }
        let key = (geometry, var.to_owned(), time);
        if let Some((_, v)) = self.on_shapes.iter().find(|(k, _)| *k == key) {
            return Some((v.clone(), false));
        }
        let want = MeshWant::OnGeometry {
            geometry,
            var: var.to_owned(),
            time,
        };
        let var = var.to_owned();
        self.ask_with(
            want,
            Input::OnShape(shape.clone(), values),
            |w| matches!(w, MeshWant::OnGeometry { geometry: g, var: v, .. } if *g == geometry && *v == var),
        );
        None
    }

    /// Give surface `fem` of `geometry` (`shape`) the values of `var` at `time` (else those of
    /// the latest time made, while they are made): whether it holds values.
    fn fill(
        &mut self,
        fem: usize,
        geometry: GeometryKey,
        shape: &Arc<MeshShape>,
        var: &str,
        time: u32,
    ) -> bool {
        if self.fems[fem].values == Some(time) {
            return true;
        }
        let made = self.drawn_at(geometry, shape, var, time).map(|v| (time, v));
        let made = made.or_else(|| {
            // the last values made of the variable, while this time's are made
            if self.fems[fem].values.is_some() {
                return None;
            }
            let per_cell = self
                .values
                .iter()
                .rev()
                .find(|((v, _), _, p)| v == var && *p)
                .map(|((_, t), values, _)| (*t, (values.clone(), true)));
            per_cell.or_else(|| {
                self.on_shapes
                    .iter()
                    .rev()
                    .find(|((g, v, _), _)| *g == geometry && v == var)
                    .map(|((_, _, t), values)| (*t, (values.clone(), false)))
            })
        });
        let Some((at, (values, per_cell))) = made else {
            return self.fems[fem].values.is_some();
        };
        self.updates.push(MeshUpdate::FemValues {
            id: self.fems[fem].id,
            values,
            per_cell,
        });
        self.fems[fem].values = Some(at);
        true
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
        // the means at the vertices, and the values on the geometries kept: the last few
        let mut seen: HashMap<String, usize> = HashMap::new();
        self.vertices.reverse();
        self.vertices.retain(|((var, _), _)| {
            let n = seen.entry(var.clone()).or_default();
            *n += 1;
            *n <= VALUES_KEPT
        });
        self.vertices.reverse();
        let shapes: Vec<GeometryKey> = self.shapes.iter().map(|(k, _)| *k).collect();
        let mut seen: HashMap<(GeometryKey, String), usize> = HashMap::new();
        self.on_shapes.reverse();
        self.on_shapes.retain(|((g, var, _), _)| {
            let n = seen.entry((*g, var.clone())).or_default();
            *n += 1;
            *n <= VALUES_KEPT && shapes.contains(g)
        });
        self.on_shapes.reverse();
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

/// A sentence saying output time `time` of `times`: `16 min`.
fn time_said(times: &[f64], time: u32) -> String {
    let t = times.get(time as usize).copied().unwrap_or(0.0);
    format_time(t, time_unit(times))
}

/// The output time of the document's time among `times` (the nearest; none: the first).
pub fn time_of(doc: &Document, times: &[f64]) -> u32 {
    let Some(t) = doc.shared.time else {
        return 0;
    };
    times
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - t).abs().total_cmp(&(b.1 - t).abs()))
        .map_or(0, |(i, _)| i as u32)
}

/// The colour range's statistics of variable `var` of `source` at `time`.
fn mesh_stats(source: &dyn MeshSource, var: &MeshVar, time: u32) -> RangeStats {
    let key = var.key();
    RangeStats {
        all_times: source.extent(&key, None),
        this_time: if var.timed() {
            source.extent(&key, Some(time))
        } else {
            source.extent(&key, None)
        },
        ..RangeStats::default()
    }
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
    pub fn take_mesh_wants(&mut self) -> Vec<MeshJob> {
        let Some(m) = &mut self.mesh else {
            return Vec::new();
        };
        let jobs = std::mem::take(&mut m.wants);
        m.asked.extend(jobs.iter().map(|j| j.want.clone()));
        jobs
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
                m.shapes.push((*key, Arc::new(shape)));
                m.fresh.push(*key);
            }
            (MeshWant::Values { var, time }, MeshMade::Values { values, per_cell }) => {
                m.values.retain(|((v, t), _, _)| !(v == var && t == time));
                m.values.push(((var.clone(), *time), values, per_cell));
            }
            (MeshWant::Vertices { var, time }, MeshMade::Values { values, .. }) => {
                m.vertices.retain(|((v, t), _)| !(v == var && t == time));
                m.vertices.push(((var.clone(), *time), values));
            }
            (
                MeshWant::OnGeometry {
                    geometry,
                    var,
                    time,
                },
                MeshMade::Values { values, .. },
            ) => {
                let key = (*geometry, var.clone(), *time);
                m.on_shapes.retain(|(k, _)| *k != key);
                m.on_shapes.push((key, values));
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

    /// Whether everything the mesh panels of the last frame wanted was made and handed to the
    /// host (a final frame waits for it).
    pub fn mesh_settled(&self) -> bool {
        self.forgotten.is_empty()
            && self
                .mesh
                .as_ref()
                .is_none_or(|m| m.wants.is_empty() && m.asked.is_empty() && m.updates.is_empty())
    }

    /// What was made of the mesh so far, shared (cheap: the pieces are not copied).
    pub fn mesh_pieces(&self) -> MeshPieces {
        let Some(m) = &self.mesh else {
            return MeshPieces::default();
        };
        MeshPieces {
            shapes: m.shapes.clone(),
            values: m.values.clone(),
            vertices: m.vertices.clone(),
            on_shapes: m.on_shapes.clone(),
            isos: m
                .isos
                .iter()
                .map(|(k, i)| {
                    let mesh = i.mesh.as_ref().map(|(_, mesh)| mesh.clone());
                    (k.clone(), mesh, i.complete, i.span)
                })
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
        m.vertices.extend(pieces.vertices);
        m.on_shapes.extend(pieces.on_shapes);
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

    /// What panel `panel`'s legend says of its iso-surfaces in the last frame (that those of
    /// cell values are of their mean at the vertices).
    pub fn mesh_legend(&self, panel: usize) -> Option<&str> {
        self.mesh.as_ref()?.legends.get(&panel).map(String::as_str)
    }

    /// The box of the mesh shown and whether it is of tetrahedra.
    pub fn mesh_box(&self) -> Option<((Vec3, Vec3), bool)> {
        self.mesh.as_ref().map(|m| (m.bounds, m.mesh.dim == 3))
    }

    /// The scale of the colour bar of mesh panel `panel` of `doc`.
    pub(super) fn mesh_scale(&self, doc: &Document, panel: usize) -> Option<Scale> {
        let m = self.mesh.as_ref()?;
        let p = doc.panels.get(panel)?;
        let var = self.mesh_var(&p.variable)?;
        let time = time_of(doc, &m.source.times());
        let stats = mesh_stats(m.source.as_ref(), var, time);
        Some(resolve(&p.settings.range, p.settings.log, &stats).scale)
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
        let time = if var.timed() { time_of(doc, &times) } else { 0 };
        let say = |text: String| PanelNote {
            panel: view.panel,
            text,
        };
        let settings = &panel.settings;
        let stats = mesh_stats(m.source.as_ref(), &var, time);
        let scale = resolve(&settings.range, settings.log, &stats).scale;
        let edges = settings.edges_on(true);
        let key = var.key();
        let written = !var.timed() || time < m.source.written();
        if !written {
            notes.push(say(NOT_WRITTEN.into()));
        } else {
            let want = MeshWant::Values {
                var: key.clone(),
                time,
            };
            if m.values_at(&key, time).is_none() {
                m.ask(
                    want.clone(),
                    |w| matches!(w, MeshWant::Values { var, .. } if *var == key),
                );
            }
            if let Some(why) = m.why(&want) {
                notes.push(say(why.clone()));
            }
        }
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
        };
        let axis = mesh_slice_axis(doc, three_d_mesh);
        let extent = [f64::from(lo[axis.index()]), f64::from(hi[axis.index()])];
        let at = position_in(doc, extent, axis) as f32;
        let render_axis = super::render_axis(axis);
        let three_d = settings.view == ViewKind::ThreeD && three_d_mesh;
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
            if !m.fill(fem, geometry, &shape, &key, time) {
                return;
            }
            layers.push(Layer {
                id: first_layer + offset,
                visible: true,
                kind: LayerKind::Fem(layer(m.fems[fem].id)),
            });
            if outlines {
                for &k in &shown_tags {
                    let Some(segments) = shape.outlines.get(k).filter(|s| !s.is_empty()) else {
                        continue;
                    };
                    let colour = look
                        .tags
                        .get(k % look.tags.len().max(1))
                        .copied()
                        .unwrap_or([1.0; 4]);
                    layers.push(Layer {
                        id: first_layer + OUTLINES + k as LayerId,
                        visible: true,
                        kind: LayerKind::Lines(LinesLayer {
                            segments: segments
                                .iter()
                                .map(|&[a, b]| Segment {
                                    a: a.into(),
                                    b: b.into(),
                                    value: 0.0,
                                })
                                .collect(),
                            colour: LineColour::Fixed(colour),
                            width_px: OUTLINE_PX,
                            halo: Some((look.background, OUTLINE_HALO_PX)),
                            opacity: 1.0,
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
            let mode = match settings.mode {
                Mode3d::Volume => {
                    notes.push(say(
                        "The volume view draws voxel stores: the cutaway shows this mesh.".into(),
                    ));
                    Mode3d::Cutaway
                }
                mode => mode,
            };
            match mode {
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
                _ => {
                    draw(
                        m,
                        0,
                        GeometryKey::Surface,
                        &|fem| {
                            fem_layer(
                                fem,
                                if edges {
                                    EdgeStyle::All
                                } else {
                                    EdgeStyle::Off
                                },
                                clip,
                                1.0,
                            )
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
                            &|fem| {
                                fem_layer(
                                    fem,
                                    if edges {
                                        EdgeStyle::Boundary
                                    } else {
                                        EdgeStyle::Off
                                    },
                                    None,
                                    1.0,
                                )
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
                (
                    GeometryKey::Cut {
                        axis: render_axis,
                        at: at.to_bits(),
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
    if auto && uniform_span(raw[0], raw[1]) {
        notes.push(say(format!(
            "{name} is uniform ({}): it gives no default iso levels.",
            format_quantity(raw[0], units, 3)
        )));
    }
    let per_cell = matches!(
        p.var.kind,
        MeshVarKind::CellValue
            | MeshVarKind::Property {
                location: voxstrata_data::mesh::Location::Cell
            }
    );
    if per_cell {
        m.legends.insert(
            p.panel,
            "Iso-surfaces of the mean of the cells at the vertices.".to_owned(),
        );
    }
    let colormap: voxstrata_render::Colormap = p.settings.colormap.into();
    let levels = iso_values(&p.settings.iso, p.scale, raw);
    // the values at the vertices the iso-surfaces are of: of cells, their means (made once
    // for every level)
    let vertices = match m.values_at(p.key, p.time) {
        Some((values, false)) => Some(values),
        Some((values, true)) => {
            let found = m
                .vertices
                .iter()
                .find(|((v, t), _)| v == p.key && *t == p.time)
                .map(|(_, v)| v.clone());
            if found.is_none() {
                let want = MeshWant::Vertices {
                    var: p.key.to_owned(),
                    time: p.time,
                };
                let var = p.key.to_owned();
                m.ask_with(
                    want.clone(),
                    Input::Values(values),
                    |w| matches!(w, MeshWant::Vertices { var: v, .. } if *v == var),
                );
                if let Some(why) = m.why(&want) {
                    notes.push(say(why.clone()));
                }
            }
            found
        }
        None => None,
    };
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
            if let Some(values) = &vertices {
                let var = p.key.to_owned();
                m.ask_with(want.clone(), Input::Values(values.clone()), |w| {
                    matches!(w, MeshWant::Iso { var: v, time, level }
                        if *v == var && !wanted.contains(&(*time, *level)))
                });
            }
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
        let (lo, hi) = (f64::from(lo), f64::from(hi));
        let digits = distinct_digits(&[lo, hi]);
        let where_ = if uniform_span(lo, hi) {
            format!("are uniform there ({})", format_quantity(lo, units, 3))
        } else {
            format!(
                "lie between {} and {}",
                format_quantity(lo, units, digits),
                format_quantity(hi, units, digits)
            )
        };
        notes.push(say(format!(
            "No iso-surface of {name} at {}: its values {where_}.",
            time_said(p.times, p.time)
        )));
    }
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

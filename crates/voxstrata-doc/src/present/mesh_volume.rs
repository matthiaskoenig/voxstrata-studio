//! The volume of a mesh: each variable of a mesh of tetrahedra resampled into the bricks of a
//! grid over its box, so that the volume mode draws a mesh through the voxels' passes.
//!
//! The grid's voxels are of the mesh's median edge ([`mesh_grid`]), its levels go until one
//! brick holds the coarsest. A brick is the field at its voxels' centres ([`make_brick`]: the
//! values at the vertices, of a cell value their means, interpolated in the cell holding each
//! centre; missing off the mesh), made off the frame where the mesh is held and kept in the
//! atlas as the bricks of voxels are. The host shows each variable a panel draws so as a
//! [`voxstrata_data::volume::BrickSource`] of the presenter's ([`Presenter::mesh_volumes`]),
//! whose values say they are resampled ([`voxstrata_data::volume::BrickSource::resampled`]):
//! the float64 values of the store are the mesh's, the volume a picture of them.
//!
//! A grid the device cannot draw ([`VolumeGrid::refusal`]) draws no cloud: the panel says why.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::DataError;
use voxstrata_data::mesh::{
    BucketGrid, Location, Locator, MeshSource, MeshSummary, MeshVar, MeshVarKind, NO_INDEX,
};
use voxstrata_data::volume::BrickSource;
use voxstrata_pipeline::mesh::MeshMaker;
use voxstrata_render::volume::{BrickKey, CORE, MAX_LEVELS, VolumeGrid, VolumeRefused};
use voxstrata_render::{Clip, Colormap, Layer, LayerId, LayerKind, Scale, VolumeId, VolumeLayer};

use super::mesh::at_vertices;
use super::{MeshKept, PanelNote, Presenter, VolumeLook};
use crate::format::{format_count, format_quantity};
use crate::{Document, Mode3d, ViewKind};

/// The grid of the volume of a mesh of tetrahedra of `summary`: over its box, in voxels of its
/// median edge, with levels until one brick holds the coarsest. None for a mesh of triangles,
/// or of no edge.
pub fn mesh_grid(summary: &MeshSummary) -> Option<VolumeGrid> {
    let edge = summary.edge;
    if summary.dim != 3 || !(edge.is_finite() && edge > 0.0) {
        return None;
    }
    let [lo, hi] = summary.bounds;
    // past u32 voxels the grid is refused for its levels anyway
    let dims = [0, 1, 2].map(|a| ((hi[a] - lo[a]).max(0.0) / edge).ceil().clamp(1.0, 4e9) as u32);
    let mut levels = 1;
    while dims
        .iter()
        .any(|&d| d.div_ceil(1 << (levels - 1).min(31)) > CORE)
        && levels < 64
    {
        levels += 1;
    }
    Some(VolumeGrid::new(
        dims,
        levels,
        edge as f32,
        Vec3::from(lo.map(|x| x as f32)),
    ))
}

/// What a panel whose grid is not drawn says (`why`): what happened, who limits it (Studio's
/// passes or the graphics device), and what to do. `mesh` is the median edge of a mesh whose
/// volume the grid is, none for a store's voxels.
pub fn grid_refused(grid: &VolumeGrid, why: &VolumeRefused, mesh: Option<f64>) -> String {
    let longest = format_count(u64::from(grid.dims.into_iter().max().unwrap_or(0)));
    let most = format_count(u64::from(CORE) << (MAX_LEVELS - 1));
    match (mesh, why) {
        (Some(edge), VolumeRefused::Levels { .. }) => format!(
            "No volume: in voxels of its median edge ({}) this mesh is {longest} long, and \
             Studio draws at most {most}. The cutaway and the iso-surfaces show it.",
            format_quantity(edge, "um", 3)
        ),
        (Some(edge), VolumeRefused::Pages { pages, .. }) => format!(
            "No volume: in voxels of its median edge ({}) this mesh takes {} bricks, more than \
             this graphics device holds. The cutaway and the iso-surfaces show it.",
            format_quantity(edge, "um", 3),
            format_count(*pages)
        ),
        (None, VolumeRefused::Levels { levels }) => format!(
            "No picture: this store has {levels} levels, and Studio draws at most {MAX_LEVELS}. \
             Write it with fewer levels."
        ),
        (None, VolumeRefused::Pages { pages, .. }) => format!(
            "No picture: this grid's {} bricks are more than this graphics device holds. Open \
             it on a device with more memory.",
            format_count(*pages)
        ),
    }
}

/// Brick `key` of the variable of key `var` of `source` on `grid`: its values at the vertices
/// (of a cell value, their means; kept in `kept`, as the pieces of [`super::make`] are)
/// resampled by `maker` in the cells `buckets` lists. What a panel says where it cannot be
/// made.
#[allow(clippy::too_many_arguments)]
pub async fn make_brick(
    maker: &MeshMaker,
    buckets: &BucketGrid,
    source: &dyn MeshSource,
    kept: &MeshKept,
    var: &str,
    grid: &VolumeGrid,
    key: BrickKey,
) -> Result<Vec<f32>, DataError> {
    let values = at_vertices(maker, source, kept, var, read_at(source, var, key.time)).await?;
    maker
        .resample(&values, buckets, grid, key.level, key.brick)
        .await
        .map_err(|e| DataError::Failed(format!("the volume of the mesh could not be made ({e})")))
}

/// The time index whose values the volume of the variable of key `var` of `source` at time
/// index `time` is of: `time`, or 0 for a variable fixed over the run (a property).
fn read_at(source: &dyn MeshSource, var: &str, time: u32) -> u32 {
    let timed = source
        .variables()
        .iter()
        .find(|v| v.key() == var)
        .is_none_or(|v| v.timed());
    if timed { time } else { 0 }
}

/// What the mesh holds at points ([`read_points`]): where each lies, and the values there.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PointsRead {
    /// Per point whether it lies on the mesh (a cell holds it).
    pub on_mesh: Vec<bool>,
    /// Per point where it was placed in or on the mesh ([`Locator::point`]): itself (to
    /// float64's rounding) in a cell, or for a point picked beside the surface the nearest
    /// point of the cell beside it; none off the mesh. A point pinned there is on the mesh
    /// whatever the camera's distance it was picked from.
    pub placed: Vec<Option<[f64; 3]>>,
    /// Per variable asked for, per point its value (float64), none off the mesh or where the
    /// store holds no value; or why the variable could not be read (each variable stands
    /// alone: one that fails leaves the others read).
    pub values: Vec<Result<Vec<Option<f64>>, DataError>>,
    /// Per point the steady perfusion's velocity in its cell (um/s), where it was asked for and
    /// the store has a perfusion; empty where it was not.
    pub velocity: Vec<Option<[f64; 3]>>,
}

/// What [`read_points`] reads: variables at points at a time, and the perfusion's velocity.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PointsWant {
    /// The keys of the variables ([`voxstrata_data::mesh::MeshVar::key`]).
    pub vars: Vec<String>,
    /// The time index.
    pub time: u32,
    /// The points, um.
    pub points: Vec<[f64; 3]>,
    /// Whether to read the perfusion's velocity too.
    pub velocity: bool,
    /// Per point, where it was picked on the drawn mesh, the pick's own error, um
    /// ([`voxstrata_render::Hit::error`]): a point picked on its surface is a little off it,
    /// and is read in the cell beside it within that error and its float32 rounding
    /// ([`Locator::pick_reach`]). None (or no entry): not picked, read on the mesh only.
    pub picked: Vec<Option<f64>>,
}

/// The values of the variables `want.vars` of `source` at the points `want.points` at time
/// index `want.time`, as the store holds them (float64): each point located once by `locator`;
/// a field's (the pressure's, a property of the points') interpolated linearly by the point's
/// barycentric weights in the cell holding it, a cell value's (a property of the cells') that
/// cell's, flat; each variable's values of the time read once (a chunk, kept by the source).
/// None off the mesh, or where it has no value. A variable that cannot be read says why in its
/// place; the others are read still.
pub async fn read_points(
    locator: &Locator,
    source: &dyn MeshSource,
    want: &PointsWant,
) -> Result<PointsRead, String> {
    let variables = source.variables();
    let located: Vec<Option<(u32, [f64; 4])>> = want
        .points
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let reach = match want.picked.get(i).copied().flatten() {
                Some(error) => locator.pick_reach(error),
                None => 0.0,
            };
            locator.locate_near(p, reach)
        })
        .collect();
    let mut values = Vec::with_capacity(want.vars.len());
    for var in &want.vars {
        values.push(read_variable(locator, source, &variables, var, want.time, &located).await);
    }
    let velocity = match want.velocity.then(|| source.velocity()).flatten() {
        Some(field) => located
            .iter()
            .map(|l| {
                let v = *field.get(l.as_ref()?.0 as usize)?;
                v.iter().all(|c| c.is_finite()).then_some(v)
            })
            .collect(),
        None => Vec::new(),
    };
    Ok(PointsRead {
        on_mesh: located.iter().map(Option::is_some).collect(),
        placed: located
            .iter()
            .map(|l| l.map(|(cell, weights)| locator.point(cell, weights)))
            .collect(),
        values,
        velocity,
    })
}

/// The values of variable `var` of `source` at time index `time` at the points `located`
/// ([`read_points`]), or why they could not be read.
async fn read_variable(
    locator: &Locator,
    source: &dyn MeshSource,
    variables: &[MeshVar],
    var: &str,
    time: u32,
    located: &[Option<(u32, [f64; 4])>],
) -> Result<Vec<Option<f64>>, DataError> {
    let Some(v) = variables.iter().find(|v| v.key() == var) else {
        return Err(super::mesh::no_variable(var));
    };
    if located.iter().all(Option::is_none) {
        return Ok(vec![None; located.len()]);
    }
    let raw = source.values(var, read_at(source, var, time)).await?;
    let at = |i: usize| raw.get(i).copied().unwrap_or(f64::NAN);
    let cell_of_value = matches!(v.kind, MeshVarKind::CellValue).then(|| source.cell_of_value());
    Ok(located
        .iter()
        .map(|l| {
            let (cell, weights) = (*l)?;
            let value = match v.kind {
                MeshVarKind::CellValue => {
                    match cell_of_value.as_ref().and_then(|c| c.get(cell as usize)) {
                        Some(&i) if i != NO_INDEX => at(i as usize),
                        _ => f64::NAN,
                    }
                }
                MeshVarKind::Property {
                    location: Location::Cell,
                } => at(cell as usize),
                _ => locator
                    .cell(cell)
                    .iter()
                    .zip(weights)
                    .map(|(&k, w)| if w == 0.0 { 0.0 } else { at(k as usize) * w })
                    .sum(),
            };
            value.is_finite().then_some(value)
        })
        .collect())
}

impl Presenter {
    /// The variables of the mesh shown whose volume the document's panels draw (3D panels in the
    /// volume mode, of a mesh of tetrahedra), by their image names: the host shows each as a
    /// source ([`Presenter::insert_source`]) of its bricks on the mesh's grid.
    pub fn mesh_volumes(&self, doc: &Document) -> Vec<String> {
        let Some(((_, _), true)) = self.mesh_box() else {
            return Vec::new();
        };
        let mut out: Vec<String> = Vec::new();
        for panel in &doc.panels {
            if panel.settings.view == ViewKind::ThreeD
                && panel.settings.mode == Mode3d::Volume
                && self.mesh_var(&panel.variable).is_some()
                && !out.contains(&panel.variable)
            {
                out.push(panel.variable.clone());
            }
        }
        out
    }

    /// Whether panel `index` of `doc` draws a volume resampled from a mesh (what it draws
    /// under the probe is not the store's value at the point, which the probe reads).
    pub fn draws_resampled(&self, doc: &Document, index: usize) -> bool {
        doc.panels.get(index).is_some_and(|panel| {
            panel.settings.view == ViewKind::ThreeD
                && panel.settings.mode == Mode3d::Volume
                && self.source(&panel.variable).is_some_and(|s| s.resampled())
        })
    }
}

/// The volume layer `id` of mesh panel `panel` of its variable's bricks `source` (its source and
/// volume) at time index `time`, as `look` draws a volume, and what it says: none while the host
/// has not shown the variable's bricks yet, or where their grid is `refused` (it says why).
#[allow(clippy::too_many_arguments)]
pub(super) fn volume_layer(
    source: Option<(&Arc<dyn BrickSource>, VolumeId)>,
    refused: Option<VolumeRefused>,
    look: &VolumeLook,
    (panel, id): (usize, LayerId),
    time: u32,
    scale: Scale,
    colormap: Colormap,
    clip: Option<Clip>,
    notes: &mut Vec<PanelNote>,
) -> Option<Layer> {
    let (source, volume) = source?;
    let grid = source.grid();
    if let Some(why) = refused {
        notes.push(PanelNote {
            panel,
            text: grid_refused(&grid, &why, Some(f64::from(grid.voxel_size))),
        });
        return None;
    }
    Some(Layer {
        id,
        visible: true,
        kind: LayerKind::Volume(VolumeLayer {
            min_level: source.finest_level(time),
            volume,
            time,
            scale,
            colormap,
            density: look.density,
            opacity: look.opacity,
            mode: look.mode,
            step: look.step,
            clip,
        }),
    })
}

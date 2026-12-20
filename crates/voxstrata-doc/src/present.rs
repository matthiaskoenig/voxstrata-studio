//! The presenter: what a [`Document`] shows of its sources, as a [`RenderScene`], the bricks it
//! needs and what each panel says. The window, the browser and the batch binary present a
//! document through it alike, so the three draw the same picture.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::schedule::{Priority, Request};
use voxstrata_data::volume::BrickSource;
use voxstrata_pipeline::range::{RangeStats, resolve};
use voxstrata_render::volume::VolumeGrid;
use voxstrata_render::{
    BoxLayer, Camera, Clip, CutawayLayer, EDGE_MIN_PX, Layer, LayerId, LayerKind, Projection,
    RenderScene, Scale, SliceLayer, View, ViewId, VolumeId, VolumeLayer, VolumeMode, plane_bricks,
};

use crate::{Axis, Document, Mode3d, Side, View2d, ViewKind};

/// The open sources of a document by variable name.
pub type Sources = BTreeMap<String, Arc<dyn BrickSource>>;

/// A panel's place on the screen: its size in device px and device px per point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewPort {
    /// The panel (index into the document's panels).
    pub panel: usize,
    /// Width and height, device px.
    pub size: [u32; 2],
    /// Device px per point.
    pub scale: f32,
}

/// A sentence a panel says over its picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelNote {
    /// The panel.
    pub panel: usize,
    /// The sentence.
    pub text: String,
}

/// The slice bar of a 3D store: the slice's axis, its position and the grid's extent along it
/// (um).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliceBar {
    /// The axis.
    pub axis: Axis,
    /// The position, within `bounds`.
    pub position: f64,
    /// The grid's extent along the axis.
    pub bounds: [f64; 2],
}

/// How the 3D view draws a volume (not in the document yet).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeLook {
    /// Opacity per voxel at the top of the colour range.
    pub density: f32,
    /// The opacity ramp over the colour range (normalized).
    pub opacity: [f32; 2],
    /// Composite or maximum intensity projection.
    pub mode: VolumeMode,
    /// Step in voxels.
    pub step: f32,
}

impl Default for VolumeLook {
    fn default() -> VolumeLook {
        VolumeLook {
            density: 0.02,
            opacity: [0.04, 0.9],
            mode: VolumeMode::Composite,
            step: 0.5,
        }
    }
}

/// What the views draw besides the data: their background, the bounds' colour (none: not drawn)
/// and the volume's look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The views' background, linear RGBA.
    pub background: [f32; 4],
    /// The colour of the grid's bounds in the 3D view.
    pub bounds: Option<[f32; 4]>,
    /// The volume of the 3D view.
    pub volume: VolumeLook,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            background: [0.0, 0.0, 0.0, 1.0],
            bounds: None,
            volume: VolumeLook::default(),
        }
    }
}

/// What the GPU budget holding a picture only in part makes a panel say (voxstrata-viewer).
pub const HELD_IN_PART: &str =
    "The GPU budget holds the picture only in part: open with a larger budget (MiB).";

/// The colour of a cut lumen in the cutaway (linear RGBA): voxstrata-viewer's neutral grey,
/// sRGB 0.5, apart from the colour maps' ends and either theme's page.
pub const LUMEN_GREY: [f32; 4] = [0.214_041, 0.214_041, 0.214_041, 1.0];

/// What a panel whose image is not written at the time shown says.
pub const NOT_WRITTEN: &str = "Not written at this time.";

/// What a panel held in part says of the level it is drawn from.
pub fn drawn_from(level: u8) -> String {
    format!("Drawn from level {level} where the budget holds it, from coarser levels elsewhere.")
}

/// The part of a panel a fitted slice fills along its longer side.
const FIT: f64 = 1.0 / 1.06;

/// Turns a document and its sources into pictures, requests and notes.
pub struct Presenter {
    sources: Sources,
    ids: BTreeMap<String, VolumeId>,
    slots: u32,
    /// What the views draw besides the data.
    pub look: Look,
}

impl Presenter {
    /// A presenter of `sources` (the variables of `doc` are looked up by name each frame).
    pub fn new(_doc: &Document, sources: Sources) -> Presenter {
        let ids = sources
            .keys()
            .enumerate()
            .map(|(i, name)| (name.clone(), i as VolumeId + 1))
            .collect();
        Presenter {
            sources,
            ids,
            slots: u32::MAX,
            look: Look::default(),
        }
    }

    /// The presenter with its volumes numbered from `first` (a window opening another store
    /// keeps the ids of the last one's bricks apart).
    pub fn numbered_from(mut self, first: VolumeId) -> Presenter {
        for (i, id) in self.ids.values_mut().enumerate() {
            *id = first + i as VolumeId;
        }
        self
    }

    /// The bricks the atlas holds: a panel's slice is drawn from a level whose bricks fit in
    /// its share.
    pub fn set_atlas_slots(&mut self, slots: u32) {
        self.slots = slots.max(1);
    }

    /// The volumes to register with the renderer: id, grid and source.
    pub fn volumes(&self) -> Vec<(VolumeId, VolumeGrid, Arc<dyn BrickSource>)> {
        self.sources
            .iter()
            .map(|(name, source)| (self.ids[name], source.grid(), source.clone()))
            .collect()
    }

    /// The volume of `variable`.
    pub fn volume_of(&self, variable: &str) -> Option<VolumeId> {
        self.ids.get(variable).copied()
    }

    /// The source of `variable`.
    pub fn source(&self, variable: &str) -> Option<&Arc<dyn BrickSource>> {
        self.sources.get(variable)
    }

    /// The view id of panel `panel` in the scene.
    pub fn view_id(panel: usize) -> ViewId {
        panel as ViewId + 1
    }

    /// The grid the document's panels share (the first panel's source's).
    fn grid(&self, doc: &Document) -> Option<VolumeGrid> {
        doc.panels
            .iter()
            .find_map(|p| self.sources.get(&p.variable))
            .or_else(|| self.sources.values().next())
            .map(|s| s.grid())
    }

    /// The output time index of the document's time in `source` (the nearest; none: the first).
    pub fn time_index(doc: &Document, source: &dyn BrickSource) -> u32 {
        let Some(t) = doc.shared.time else {
            return 0;
        };
        source
            .time_values()
            .iter()
            .enumerate()
            .min_by(|a, b| (a.1 - t).abs().total_cmp(&(b.1 - t).abs()))
            .map_or(0, |(i, _)| i as u32)
    }

    /// The slice bar of the document's store: none for a 2D result (one voxel thick along z).
    pub fn slice_bar(&self, doc: &Document) -> Option<SliceBar> {
        let grid = self.grid(doc)?;
        if grid.dims[2] == 1 {
            return None;
        }
        let axis = doc.shared.slice.axis;
        let bounds = extent(&grid, axis);
        Some(SliceBar {
            axis,
            position: position(doc, &grid, axis),
            bounds,
        })
    }

    /// How the 2D panel `view` frames its slice: the document's framing of the slice's axis, or
    /// the slice fitted to the panel.
    pub fn view2d(&self, doc: &Document, view: &ViewPort) -> Option<View2d> {
        let grid = self.grid(doc)?;
        let axis = slice_axis(doc, &grid);
        if let Some(v) = doc.shared.view2d.filter(|v| v.axis == axis) {
            return Some(v);
        }
        let (lo, hi) = grid.bounds();
        let [u, v] = render_axis(axis).in_plane();
        let points =
            [0, 1].map(|k| f64::from(view.size[k].max(1)) / f64::from(view.scale.max(1e-3)));
        let span = [u, v].map(|a| f64::from(hi[a] - lo[a]));
        Some(View2d {
            axis,
            centre_um: [u, v].map(|a| 0.5 * f64::from(lo[a] + hi[a])),
            um_per_point: (span[0] / points[0]).max(span[1] / points[1]) / FIT,
        })
    }

    /// The scene of `views`, the bricks their slices need (the coarsest level first) and what
    /// the panels say.
    pub fn frame(
        &mut self,
        doc: &Document,
        views: &[ViewPort],
    ) -> (RenderScene, Vec<Request>, Vec<PanelNote>) {
        let mut scene = RenderScene::default();
        let mut requests: Vec<Request> = Vec::new();
        let mut notes = Vec::new();
        // the atlas is shared by the document's panels, whichever of them this frame presents
        let panels = doc.panels.len().max(views.len()).max(1) as u32;
        let share = (self.slots / panels).max(1);
        for view in views {
            let Some(panel) = doc.panels.get(view.panel) else {
                continue;
            };
            let (Some(source), Some(&volume)) = (
                self.sources.get(&panel.variable),
                self.ids.get(&panel.variable),
            ) else {
                continue;
            };
            let grid = source.grid();
            let time = Presenter::time_index(doc, source.as_ref());
            let say = |text: String| PanelNote {
                panel: view.panel,
                text,
            };
            if time >= source.written() {
                notes.push(say(NOT_WRITTEN.into()));
            }
            let settings = &panel.settings;
            let stats = RangeStats {
                all_times: Some(source.value_range().map(f64::from)),
                ..RangeStats::default()
            };
            let scale = resolve(&settings.range, settings.log, &stats).scale;
            let first_layer = view.panel as LayerId * 16 + 1;
            let mut layers = Vec::new();
            let flat = flat_axis(&grid);
            let three_d = settings.view == ViewKind::ThreeD && grid.dims[2] > 1;
            let camera;
            if three_d {
                camera = orbit(doc, &grid);
                let axis = slice_axis(doc, &grid);
                let clip = doc.shared.clip.then(|| {
                    Clip::across(
                        render_axis(axis),
                        position(doc, &grid, axis) as f32,
                        match doc.shared.side {
                            Side::Low => voxstrata_render::Side::Below,
                            Side::High => voxstrata_render::Side::Above,
                        },
                    )
                });
                match (settings.mode, flat) {
                    (Mode3d::Cutaway, _) => {
                        layers.push(Layer {
                            id: first_layer,
                            visible: true,
                            kind: LayerKind::Cutaway(CutawayLayer {
                                volume,
                                time,
                                clip,
                                scale,
                                colormap: settings.colormap.into(),
                                edges: settings.edges,
                                lumen_grey: LUMEN_GREY,
                            }),
                        });
                        // the faces are drawn at about a voxel a pixel: their edges show only
                        // where the finest voxels are 4 px or more
                        let px = f64::from(grid.voxel_size)
                            * f64::from(pixels_per_unit(&camera, view.size));
                        let level = level_for(px, grid.levels);
                        let px = px * f64::from(1u32 << level);
                        if settings.edges && px < f64::from(EDGE_MIN_PX) * 0.999 {
                            notes.push(say(sentence(&format!(
                                "voxel edges hidden: voxels under {} px at level {level}",
                                EDGE_MIN_PX
                            ))));
                        }
                    }
                    (mode, Some(along)) => notes.push(say(sentence(&format!(
                        "{} more than one layer, and this store is one voxel thick along {}: \
                         the slice view shows it",
                        if mode == Mode3d::Iso {
                            "iso-surfaces need"
                        } else {
                            "the volume view needs"
                        },
                        along.label()
                    )))),
                    (Mode3d::Volume, None) => {
                        let look = self.look.volume;
                        layers.push(Layer {
                            id: first_layer,
                            visible: true,
                            kind: LayerKind::Volume(VolumeLayer {
                                volume,
                                time,
                                scale,
                                colormap: settings.colormap.into(),
                                density: look.density,
                                opacity: look.opacity,
                                mode: look.mode,
                                step: look.step,
                                clip,
                            }),
                        });
                    }
                    // the iso-surfaces come with their pass
                    (Mode3d::Iso, None) => {}
                }
                if let Some(colour) = self.look.bounds {
                    let (min, max) = grid.bounds();
                    layers.push(Layer {
                        id: first_layer + 1,
                        visible: true,
                        kind: LayerKind::Box(BoxLayer {
                            min,
                            max,
                            color: colour,
                        }),
                    });
                }
            } else {
                let axis = slice_axis(doc, &grid);
                let at = position(doc, &grid, axis) as f32;
                let framing = self.view2d(doc, view).expect("a grid");
                let um_per_px = framing.um_per_point / f64::from(view.scale.max(1e-3));
                let [u, v] = render_axis(axis).in_plane();
                let mut centre = Vec3::ZERO;
                centre[render_axis(axis).index()] = at;
                centre[u] = framing.centre_um[0] as f32;
                centre[v] = framing.centre_um[1] as f32;
                let height = (f64::from(view.size[1].max(1)) * um_per_px) as f32;
                camera = Camera::slice(render_axis(axis), centre, height);
                match flat.filter(|f| *f != render_axis(axis)) {
                    Some(along) => notes.push(say(sentence(&format!(
                        "this store is one voxel thick along {}: the slice across {} shows it, \
                         not one across {}",
                        along.label(),
                        along.label(),
                        render_axis(axis).label()
                    )))),
                    None => {
                        let mut slice = SliceLayer {
                            volume,
                            time,
                            axis: render_axis(axis),
                            position: at,
                            level: 0,
                            scale,
                            colormap: settings.colormap.into(),
                            edges: settings.edges,
                            opacity: doc.shared.tissue_opacity,
                        };
                        let size = (view.size[0].max(1), view.size[1].max(1));
                        let top = grid.levels.saturating_sub(1) as u8;
                        // the level whose voxel is about a pixel (0.5 to 1 px), coarser while
                        // its bricks and the coarsest's do not fit in the panel's share
                        let ideal = level_for(f64::from(grid.voxel_size) / um_per_px, grid.levels);
                        let mut level = ideal;
                        let wanted = |level: u8| {
                            let at = SliceLayer { level, ..slice };
                            let mut keys = plane_bricks(&grid, &camera, size, &at);
                            if level != top {
                                let mut coarse = plane_bricks(
                                    &grid,
                                    &camera,
                                    size,
                                    &SliceLayer {
                                        level: top,
                                        ..slice
                                    },
                                );
                                coarse.append(&mut keys);
                                keys = coarse;
                            }
                            keys
                        };
                        let mut keys = wanted(level);
                        while keys.len() as u64 > u64::from(share) && level < top {
                            level += 1;
                            keys = wanted(level);
                        }
                        if level > ideal {
                            notes.push(say(HELD_IN_PART.into()));
                            notes.push(say(drawn_from(level)));
                        }
                        slice.level = level;
                        let px = f64::from(grid.voxel_size_at(level.into())) / um_per_px;
                        if settings.edges && px < f64::from(EDGE_MIN_PX) * 0.999 {
                            notes.push(say(sentence(&format!(
                                "voxel edges hidden: voxels under {} px at level {level}",
                                EDGE_MIN_PX
                            ))));
                        }
                        for key in keys {
                            let request = Request {
                                key,
                                source: volume,
                                priority: Priority::Visible,
                            };
                            if !requests.contains(&request) {
                                requests.push(request);
                            }
                        }
                        layers.push(Layer {
                            id: first_layer,
                            visible: true,
                            kind: LayerKind::Slice(slice),
                        });
                    }
                }
            }
            scene.views.push(View {
                id: Presenter::view_id(view.panel),
                camera,
                background: self.look.background,
                layers: layers.iter().map(|l| l.id).collect(),
                volume_scale: 1.0,
            });
            scene.layers.extend(layers);
        }
        // the coarsest bricks first, whichever panel wants them
        requests.sort_by_key(|r| std::cmp::Reverse(r.key.level));
        (scene, requests, notes)
    }
}

/// A sentence of `text`: capitalized, ending in a full stop (voxstrata-viewer's
/// `errorSentence`).
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

fn render_axis(axis: Axis) -> voxstrata_render::Axis {
    match axis {
        Axis::X => voxstrata_render::Axis::X,
        Axis::Y => voxstrata_render::Axis::Y,
        Axis::Z => voxstrata_render::Axis::Z,
    }
}

/// The axis along which `grid` is one voxel thick (a 2D lobule's z), the last such where more
/// are.
fn flat_axis(grid: &VolumeGrid) -> Option<voxstrata_render::Axis> {
    voxstrata_render::Axis::ALL
        .into_iter()
        .rev()
        .find(|a| grid.dims[a.index()] == 1)
}

/// The slice's axis: z for a 2D result, else the document's.
fn slice_axis(doc: &Document, grid: &VolumeGrid) -> Axis {
    if grid.dims[2] == 1 {
        Axis::Z
    } else {
        doc.shared.slice.axis
    }
}

/// The grid's extent along `axis`, um.
fn extent(grid: &VolumeGrid, axis: Axis) -> [f64; 2] {
    let (lo, hi) = grid.bounds();
    let a = axis.index();
    [f64::from(lo[a]), f64::from(hi[a])]
}

/// The slice's position along `axis`: the document's, clamped to the grid's extent; the middle
/// where it has none.
fn position(doc: &Document, grid: &VolumeGrid, axis: Axis) -> f64 {
    let [lo, hi] = extent(grid, axis);
    doc.shared.slice.position_um[axis.index()]
        .filter(|p| p.is_finite())
        .unwrap_or(0.5 * (lo + hi))
        .clamp(lo, hi)
}

/// The 3D view's camera: the document's, or the grid seen from the default direction.
fn orbit(doc: &Document, grid: &VolumeGrid) -> Camera {
    let (lo, hi) = grid.bounds();
    match doc.shared.camera {
        Some(c) => Camera::orbit(
            Vec3::from(c.target.map(|v| v as f32)),
            c.distance as f32,
            c.yaw as f32,
            c.pitch as f32,
        ),
        None => Camera::orbit((lo + hi) * 0.5, (hi - lo).length() * 1.6, 0.7, 0.45),
    }
}

/// Pixels per world unit at the target of `camera` in a view of `size` px.
fn pixels_per_unit(camera: &Camera, size: [u32; 2]) -> f32 {
    match camera.projection {
        Projection::Perspective { fov_y, .. } => {
            let distance = (camera.target - camera.eye).length().max(1e-6);
            size[1] as f32 / (2.0 * distance * (fov_y / 2.0).tan())
        }
        Projection::Orthographic { height, .. } => size[1] as f32 / height.abs().max(1e-12),
    }
}

/// The level whose voxels are about a pixel (0.5 to 1 px) where level-0 voxels are `px` px:
/// voxstrata-viewer's `floor(log2(1 / px))`, at least 0, at most the coarsest.
fn level_for(px: f64, levels: u32) -> u8 {
    let level = ((1.0 / px.max(1e-12)).log2() + 1e-9).floor().max(0.0);
    (level as u32).min(levels.saturating_sub(1)) as u8
}

/// The scale of a document's panel (for its colour bar).
pub fn scale_of(doc: &Document, panel: usize, source: &dyn BrickSource) -> Option<Scale> {
    let settings = &doc.panels.get(panel)?.settings;
    let stats = RangeStats {
        all_times: Some(source.value_range().map(f64::from)),
        ..RangeStats::default()
    };
    Some(resolve(&settings.range, settings.log, &stats).scale)
}

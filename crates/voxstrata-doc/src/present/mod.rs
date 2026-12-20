//! The presenter: what a [`Document`] shows of its sources, as a [`RenderScene`], the bricks it
//! needs and what each panel says. The window, the browser and the batch binary present a
//! document through it alike, so the three draw the same picture.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::schedule::{Priority, Request};
use voxstrata_data::volume::BrickSource;
use voxstrata_pipeline::range::{RangeStats, resolve};
use voxstrata_render::volume::VolumeGrid;
use voxstrata_render::{
    BoxLayer, Camera, Clip, CutawayLayer, EDGE_MIN_PX, Layer, LayerId, LayerKind, MAX_TREES,
    MeshId, MeshLayer, Projection, RenderScene, Scale, SliceLayer, TubeColour, TubeStyle,
    TubesLayer, View, ViewId, VolumeId, VolumeLayer, VolumeMode, plane_bricks,
};

use crate::format::{distinct_digits, format_count, format_quantity, format_time, time_unit};
use crate::{
    Axis, Document, Iso, Mode3d, RangeMode, Side, VesselColour, VesselStyle, View2d, ViewKind,
};
use voxstrata_pipeline::iso::{default_levels, iso_lod, uniform_span};

pub use crate::flow::{
    ARROWS_IN_2D, FlowData, FlowImages, FlowLegend, FlowWant, NO_PRESSURE, NO_VELOCITY, PlaneKey,
    SPEED_FROM, STILL, SpeedLegend, VectorField, read_flow,
};
use crate::flow::{Flow, Plane};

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

/// The views' density of a volume of `grid`: about the same look at any size, an optical depth
/// of a few across the grid.
pub fn volume_density(grid: &VolumeGrid) -> f32 {
    let edge = grid.dims.into_iter().max().unwrap_or(1) as f32;
    (8.0 / edge).clamp(0.002, 0.2)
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

/// A setting a panel may be unable to draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// The 3D view (and its modes).
    ThreeD,
    /// The iso-surfaces.
    Iso,
    /// The volume rendering.
    Volume,
    /// The flow's lines and arrows.
    Flow,
    /// The pressure lines.
    Pressure,
    /// The flow arrows.
    Arrows,
    /// The vessel trees.
    Vessels,
    /// The log scale.
    Log,
}

/// What a panel can draw, and why not where it cannot.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelCaps {
    /// The 3D view.
    pub three_d: bool,
    /// The iso-surfaces.
    pub iso: bool,
    /// The volume rendering.
    pub volume: bool,
    /// The flow's arrows and lines.
    pub flow: bool,
    /// The pressure lines.
    pub pressure: bool,
    /// The vessel trees.
    pub vessels: bool,
    /// The values of the panel's variable (for a range entered).
    pub range: [f64; 2],
    /// Why a setting cannot be drawn, by setting.
    pub reasons: Vec<(Setting, &'static str)>,
}

impl PanelCaps {
    /// Why `setting` cannot be drawn; none where it can.
    pub fn reason(&self, setting: Setting) -> Option<&'static str> {
        self.reasons
            .iter()
            .find(|(s, _)| *s == setting)
            .map(|(_, why)| *why)
    }
}

/// The vessel trees of a store: their letters, and how many pieces are in trees past
/// [`MAX_TREES`] (which are not drawn). The host uploads the pieces as the tubes of each
/// variable's volume id ([`voxstrata_render::Renderer::add_tubes`]), their values the
/// concentrations of that variable in the lumen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VesselTrees {
    /// The letters of the trees (`A`, `P`, `V`, `B`).
    pub trees: Vec<String>,
    /// The pieces not drawn.
    pub not_drawn: u32,
}

/// The colour of tree `letter` (sRGB), the `index`th of its store: the viewer's arterial red,
/// portal violet, venous blue and biliary green, and for another tree one of a palette far from
/// those.
pub fn tree_colour(letter: &str, index: usize) -> [u8; 3] {
    const PALETTE: [[u8; 3]; 8] = [
        [255, 128, 40],
        [64, 214, 196],
        [255, 140, 200],
        [170, 230, 60],
        [200, 160, 110],
        [170, 170, 170],
        [140, 110, 255],
        [0, 170, 120],
    ];
    match letter {
        "A" => [230, 57, 70],
        "P" => [190, 70, 230],
        "V" => [60, 110, 250],
        "B" => [126, 231, 135],
        _ => PALETTE[index % PALETTE.len()],
    }
}

/// The trees' colours, linear RGBA, as the tubes take them.
fn tree_colours(trees: &[String]) -> Vec<[f32; 4]> {
    let linear = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    trees
        .iter()
        .enumerate()
        .take(usize::from(MAX_TREES))
        .map(|(i, t)| {
            let [r, g, b] = tree_colour(t, i);
            [linear(r), linear(g), linear(b), 1.0]
        })
        .collect()
}

/// An iso-surface a panel draws: of its variable at the time shown, from the bricks of `lod`, at
/// `value`.
#[derive(Clone, Debug, PartialEq)]
pub struct IsoWant {
    /// The panel.
    pub panel: usize,
    /// The level's slot (0 to 2).
    pub slot: usize,
    /// The panel's variable.
    pub variable: String,
    /// The output time (index).
    pub time: u32,
    /// The level of detail of the bricks.
    pub lod: u8,
    /// The value.
    pub value: f32,
}

/// An iso-surface the host built for an [`IsoWant`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IsoDrawn {
    /// The renderer's mesh.
    pub mesh: MeshId,
    /// Its triangles.
    pub triangles: u32,
    /// Whether it holds them all (the device's limit).
    pub complete: bool,
    /// The values the field took where it was built.
    pub span: Option<[f32; 2]>,
}

/// What a panel whose image is not written at the time shown says.
pub const NOT_WRITTEN: &str = "Not written at this time.";

/// What a panel says where its time holds no level finer than `finest` (the engine writes the
/// finest levels of a large grid at some output times only).
pub fn not_held(finest: u8) -> String {
    match finest {
        1 => "Level 0 is not written at this time: drawn from level 1.".to_owned(),
        _ => format!(
            "Levels 0 to {} are not written at this time: drawn from level {finest}.",
            finest - 1
        ),
    }
}

/// The colour range's statistics of `source` at time index `time`: over the times written, and
/// of that time, as the store records them.
fn range_stats(source: &dyn BrickSource, time: u32) -> RangeStats {
    RangeStats {
        all_times: Some(source.value_range().map(f64::from)),
        this_time: source.extent_at(time).map(|e| e.map(f64::from)),
        ..RangeStats::default()
    }
}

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
    /// The iso-surfaces built, by variable, time, level and value.
    iso: HashMap<(String, u32, u8, u32), IsoDrawn>,
    triangle_limit: u32,
    /// The store's vessel trees.
    vessels: Option<VesselTrees>,
    /// The store's flow and what is made of it.
    flow: Flow,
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
            iso: HashMap::new(),
            triangle_limit: u32::MAX,
            vessels: None,
            flow: Flow::default(),
            look: Look::default(),
        }
    }

    /// Show `source` as variable `name` in volume `id` of the renderer (a variable shown
    /// keeps its id).
    pub fn insert_source(&mut self, name: &str, source: Arc<dyn BrickSource>, id: VolumeId) {
        self.sources.insert(name.to_owned(), source);
        self.ids.insert(name.to_owned(), id);
    }

    /// The store's vessel trees (none: it has none).
    pub fn set_vessels(&mut self, vessels: Option<VesselTrees>) {
        self.vessels = vessels;
    }

    /// The store's vessel trees.
    pub fn vessels(&self) -> Option<&VesselTrees> {
        self.vessels.as_ref()
    }

    /// The store's flow images (forgetting what was made of the last).
    pub fn set_flow(&mut self, images: FlowImages) {
        self.flow.set_images(images);
    }

    /// The store's flow images.
    pub fn flow_images(&self) -> &FlowImages {
        &self.flow.images
    }

    /// The planes and lines the last frames lacked, each asked for once: the host reads them
    /// and gives them with [`Presenter::set_flow_data`].
    pub fn take_flow_wants(&mut self) -> Vec<FlowWant> {
        self.flow.take_wants()
    }

    /// What the host found for `want`.
    pub fn set_flow_data(&mut self, want: &FlowWant, data: FlowData) {
        self.flow.set_data(want, data);
    }

    /// The legend of panel `panel`'s flow in the last frame.
    pub fn flow_legend(&self, panel: usize) -> Option<FlowLegend> {
        self.flow
            .legends
            .get(&panel)
            .filter(|l| l.pressure.is_some() || l.speed.is_some())
            .cloned()
    }

    /// What panel `panel` of `doc` can draw.
    pub fn caps(&self, doc: &Document, panel: usize) -> PanelCaps {
        let source = doc
            .panels
            .get(panel)
            .and_then(|p| self.sources.get(&p.variable));
        let flat = source.is_none_or(|s| s.grid().dims[2] <= 1);
        let range = source.map_or([0.0, 1.0], |s| s.value_range().map(f64::from));
        let images = &self.flow.images;
        let mut reasons = Vec::new();
        if images.velocity.is_none() {
            reasons.push((Setting::Flow, NO_VELOCITY));
        } else if images.still() {
            reasons.push((Setting::Flow, STILL));
        }
        if images.pressure.is_none() {
            reasons.push((Setting::Pressure, NO_PRESSURE));
        }
        let three_d = doc
            .panels
            .get(panel)
            .is_some_and(|p| p.settings.view == ViewKind::ThreeD);
        if three_d {
            reasons.push((Setting::Arrows, ARROWS_IN_2D));
        }
        if self.vessels.is_none() {
            reasons.push((Setting::Vessels, "This result has no vessel trees."));
        }
        if flat {
            let why = "This store is one voxel thick: it has no 3D view.";
            reasons.extend([
                (Setting::ThreeD, why),
                (Setting::Iso, why),
                (Setting::Volume, why),
            ]);
        }
        if range[1] <= 0.0 {
            reasons.push((Setting::Log, "A range with no value above 0 stays linear."));
        }
        PanelCaps {
            three_d: !flat,
            iso: !flat,
            volume: !flat,
            flow: images.velocity.is_some() && !images.still(),
            pressure: images.pressure.is_some(),
            vessels: self.vessels.is_some() && !flat,
            range,
            reasons,
        }
    }

    /// The iso-surfaces the document's 3D panels in the iso mode draw.
    pub fn iso_wants(&self, doc: &Document) -> Vec<IsoWant> {
        let mut out = Vec::new();
        for (index, panel) in doc.panels.iter().enumerate() {
            let settings = &panel.settings;
            let Some(source) = self.sources.get(&panel.variable) else {
                continue;
            };
            let grid = source.grid();
            if settings.view != ViewKind::ThreeD
                || settings.mode != Mode3d::Iso
                || grid.dims[2] <= 1
                || flat_axis(&grid).is_some()
            {
                continue;
            }
            let time = Presenter::time_index(doc, source.as_ref());
            let Some(scale) = scale_of(doc, index, source.as_ref()) else {
                continue;
            };
            let raw = raw_range(&settings.range, source.as_ref());
            for (slot, value) in iso_values(&settings.iso, scale, raw) {
                out.push(IsoWant {
                    panel: index,
                    slot,
                    variable: panel.variable.clone(),
                    time,
                    lod: iso_lod(&grid).max(source.finest_level(time)),
                    value,
                });
            }
        }
        out
    }

    /// The iso-surface built for `want`.
    pub fn set_iso(&mut self, want: &IsoWant, drawn: IsoDrawn) {
        self.iso.insert(
            (
                want.variable.clone(),
                want.time,
                want.lod,
                want.value.to_bits(),
            ),
            drawn,
        );
    }

    /// Forget the iso-surface built for `want` (its mesh is gone).
    pub fn forget_iso(&mut self, want: &IsoWant) {
        self.iso.remove(&(
            want.variable.clone(),
            want.time,
            want.lod,
            want.value.to_bits(),
        ));
    }

    /// The most triangles the graphics device holds (for the note of an incomplete surface).
    pub fn set_triangle_limit(&mut self, limit: u32) {
        self.triangle_limit = limit;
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
        self.flow.legends.clear();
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
            // the finest level the store holds at this time: none finer is drawn or read
            let finest = source.finest_level(time);
            let say = |text: String| PanelNote {
                panel: view.panel,
                text,
            };
            if time >= source.written() {
                notes.push(say(NOT_WRITTEN.into()));
            }
            let settings = &panel.settings;
            let stats = range_stats(source.as_ref(), time);
            let scale = resolve(&settings.range, settings.log, &stats).scale;
            let first_layer = view.panel as LayerId * 16 + 1;
            let mut layers = Vec::new();
            let flat = flat_axis(&grid);
            let three_d = settings.view == ViewKind::ThreeD && grid.dims[2] > 1;
            let camera;
            if three_d {
                camera = orbit(doc, &grid);
                // the level about a voxel a pixel where the view is framed
                let near = level_for(
                    f64::from(grid.voxel_size) * f64::from(pixels_per_unit(&camera, view.size)),
                    grid.levels,
                );
                if finest > near {
                    notes.push(say(not_held(finest)));
                }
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
                                min_level: finest,
                                volume,
                                time,
                                clip,
                                scale,
                                colormap: settings.colormap.into(),
                                edges: settings.edges,
                                lumen_grey: LUMEN_GREY,
                                opacity: 1.0,
                                cut_face: true,
                            }),
                        });
                        // the faces are drawn at about a voxel a pixel: their edges show only
                        // where the finest voxels are 4 px or more
                        let px = f64::from(grid.voxel_size)
                            * f64::from(pixels_per_unit(&camera, view.size));
                        let level = level_for(px, grid.levels).max(finest);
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
                                min_level: finest,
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
                    (Mode3d::Iso, None) => {
                        // the boundary, see-through, over the surfaces of the levels
                        layers.push(Layer {
                            id: first_layer,
                            visible: true,
                            kind: LayerKind::Cutaway(CutawayLayer {
                                min_level: finest,
                                volume,
                                time,
                                clip,
                                scale,
                                colormap: settings.colormap.into(),
                                edges: false,
                                lumen_grey: LUMEN_GREY,
                                opacity: doc.shared.tissue_opacity.clamp(0.0, 1.0),
                                cut_face: false,
                            }),
                        });
                        let colormap: voxstrata_render::Colormap = settings.colormap.into();
                        let raw = raw_range(&settings.range, source.as_ref());
                        let auto = settings.iso.contains(&Iso::Auto);
                        let name = panel.variable.as_str();
                        let units = source.units();
                        if auto && uniform_span(raw[0], raw[1]) {
                            let value = format_quantity(raw[0], &units, 3);
                            notes.push(say(match settings.range {
                                RangeMode::Fixed { .. } => format!(
                                    "The colour range of {name} has no width ({value}): it \
                                     gives no default iso levels."
                                ),
                                RangeMode::ThisTime => format!(
                                    "{name} is uniform at {} ({value}): its default iso \
                                     levels, of the colour range of this time, are drawn at \
                                     the times where it varies.",
                                    time_text(source.as_ref(), time)
                                ),
                                RangeMode::AllTimes if source.written() < source.times() => {
                                    let n = source.written();
                                    format!(
                                        "{name} is uniform at {} written so far ({value}): it \
                                         has no default iso levels yet.",
                                        if n == 1 {
                                            "the one time".to_owned()
                                        } else {
                                            format!("the {n} times")
                                        }
                                    )
                                }
                                RangeMode::AllTimes => format!(
                                    "{name} is uniform at all times ({value}): it has no \
                                     default iso levels."
                                ),
                            }));
                        }
                        let lod = iso_lod(&grid).max(finest);
                        let levels = iso_values(&settings.iso, scale, raw);
                        let drawn: Vec<Option<IsoDrawn>> = levels
                            .iter()
                            .map(|&(_, value)| {
                                self.iso
                                    .get(&(panel.variable.clone(), time, lod, value.to_bits()))
                                    .copied()
                            })
                            .collect();
                        for (&(slot, value), d) in levels.iter().zip(&drawn) {
                            let Some(d) = d.filter(|d| d.triangles > 0) else {
                                continue;
                            };
                            layers.push(Layer {
                                id: first_layer + 4 + slot as LayerId,
                                visible: true,
                                kind: LayerKind::Mesh(MeshLayer {
                                    mesh: d.mesh,
                                    colour: legend_colour(
                                        colormap,
                                        scale.map(value).unwrap_or(0.0),
                                    ),
                                    clip,
                                    lit: true,
                                }),
                            });
                        }
                        if drawn.iter().flatten().any(|d| !d.complete) {
                            notes.push(say(format!(
                                "The iso-surface is incomplete: it has more triangles than the \
                                 graphics device holds ({}); those past them are not drawn.",
                                format_count(u64::from(self.triangle_limit))
                            )));
                        }
                        let all: Option<Vec<IsoDrawn>> = drawn.iter().copied().collect();
                        if let Some(all) = all.filter(|a| !a.is_empty())
                            && all.iter().all(|d| d.triangles == 0)
                            && let Some([lo, hi]) = all[0].span
                        {
                            let (lo, hi) = (f64::from(lo), f64::from(hi));
                            let digits = distinct_digits(&[lo, hi]);
                            let at = time_text(source.as_ref(), time);
                            let where_ = if uniform_span(lo, hi) {
                                format!("are uniform there ({})", format_quantity(lo, &units, 3))
                            } else {
                                format!(
                                    "lie between {} and {}",
                                    format_quantity(lo, &units, digits),
                                    format_quantity(hi, &units, digits)
                                )
                            };
                            notes.push(say(format!(
                                "No iso-surface of {name} at {at}: its values {where_}."
                            )));
                        }
                    }
                }
                // the flow from the slice's plane: its pressure lines on the cut face
                if flat.is_none() {
                    let px =
                        f64::from(grid.voxel_size) * f64::from(pixels_per_unit(&camera, view.size));
                    let plane = Plane {
                        axis: render_axis(axis),
                        position: position(doc, &grid, axis) as f32,
                        ideal: level_for(px, grid.levels),
                        px_per_um: 1.0,
                        three_d: true,
                        cut: settings.mode == Mode3d::Cutaway && clip.is_some(),
                        time,
                    };
                    let (flow, said) = self.flow.panel(view.panel, settings, &plane);
                    notes.extend(said.into_iter().map(say));
                    layers.extend(flow.into_iter().map(|(offset, kind)| Layer {
                        id: first_layer + offset,
                        visible: true,
                        kind,
                    }));
                }
                if let Some(trees) = &self.vessels
                    && settings.vessel_style != VesselStyle::Off
                {
                    let shown = |i: usize, t: &String| {
                        doc.shared.trees.as_ref().is_none_or(|s| s.contains(t))
                            && i < usize::from(MAX_TREES)
                    };
                    let visible_trees = trees
                        .trees
                        .iter()
                        .enumerate()
                        .filter(|(i, t)| shown(*i, t))
                        .fold(0u32, |m, (i, _)| m | 1 << i);
                    let colours = tree_colours(&trees.trees);
                    layers.push(Layer {
                        id: first_layer + 2,
                        visible: true,
                        kind: LayerKind::Tubes(TubesLayer {
                            tubes: volume,
                            style: match settings.vessel_style {
                                VesselStyle::Lines => TubeStyle::Lines,
                                _ => TubeStyle::Tubes,
                            },
                            colour: match settings.vessel_colour {
                                VesselColour::Tree => TubeColour::Tree(colours),
                                VesselColour::Lumen => TubeColour::Value {
                                    scale,
                                    colormap: settings.colormap.into(),
                                    trees: colours,
                                },
                            },
                            opacity: doc.shared.vessel_opacity.clamp(0.0, 1.0),
                            visible_trees,
                            clip,
                            bounds: if doc.shared.whole_trees {
                                (Vec3::splat(-f32::MAX), Vec3::splat(f32::MAX))
                            } else {
                                grid.bounds()
                            },
                        }),
                    });
                    if trees.not_drawn > 0 {
                        notes.push(say(format!(
                            "{} vessel pieces of trees past the {}nd are not drawn.",
                            format_count(u64::from(trees.not_drawn)),
                            MAX_TREES
                        )));
                    }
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
                        let near = level_for(f64::from(grid.voxel_size) / um_per_px, grid.levels);
                        if finest > near {
                            notes.push(say(not_held(finest)));
                        }
                        let ideal = near.max(finest);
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
                        let plane = Plane {
                            axis: render_axis(axis),
                            position: at,
                            ideal,
                            px_per_um: (1.0 / framing.um_per_point.max(1e-12)) as f32,
                            three_d: false,
                            cut: false,
                            time,
                        };
                        let (flow, said) = self.flow.panel(view.panel, settings, &plane);
                        notes.extend(said.into_iter().map(say));
                        layers.extend(flow.into_iter().map(|(offset, kind)| Layer {
                            id: first_layer + offset,
                            visible: true,
                            kind,
                        }));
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

/// The values of the iso levels `slots` under colour range `scale`: an entered value as it is,
/// a default one at 25, 50 or 75 % of the range (none where the range, `raw` before it was
/// widened to draw, is of no width), none for one switched off; with their slots.
pub fn iso_values(slots: &[Iso; 3], scale: Scale, raw: [f64; 2]) -> Vec<(usize, f32)> {
    let defaults = (!uniform_span(raw[0], raw[1]))
        .then(|| default_levels(scale))
        .flatten();
    slots
        .iter()
        .enumerate()
        .filter_map(|(slot, iso)| match *iso {
            Iso::At(v) => Some((slot, v)),
            Iso::Off => None,
            Iso::Auto => defaults.map(|d| (slot, d[slot])),
        })
        .collect()
}

/// The colour range a panel asks for, before it is widened to draw: the one entered, else the
/// values the source takes.
fn raw_range(range: &RangeMode, source: &dyn BrickSource) -> [f64; 2] {
    match *range {
        RangeMode::Fixed { lo, hi } => [lo, hi],
        _ => source.value_range().map(f64::from),
    }
}

/// Output time `time` of `source` as the notes say it: `16 min`.
fn time_text(source: &dyn BrickSource, time: u32) -> String {
    let times = source.time_values();
    let t = times.get(time as usize).copied().unwrap_or(0.0);
    format_time(t, time_unit(&times))
}

/// The linear colour of place `t` of `colormap` as the legend shows it (its 8-bit sRGB colour).
fn legend_colour(colormap: voxstrata_render::Colormap, t: f32) -> [f32; 4] {
    let [r, g, b] = colormap.sample(t).map(|c| {
        let c = (c * 255.0).round() / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    [r, g, b, 1.0]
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
    let stats = range_stats(source, Presenter::time_index(doc, source));
    Some(resolve(&settings.range, settings.log, &stats).scale)
}

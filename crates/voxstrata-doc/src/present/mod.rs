//! The presenter: what a [`Document`] shows of its sources, as a [`RenderScene`], the bricks it
//! needs and what each panel says. The window, the browser and the batch binary present a
//! document through it alike, so the three draw the same picture.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::schedule::Request;
use voxstrata_data::volume::BrickSource;
use voxstrata_pipeline::range::{LogHistogram, RangeStats, Resolved, open_in_log, resolve};
use voxstrata_render::volume::{VolumeGrid, VolumeLimits, VolumeRefused};
use voxstrata_render::{
    Camera, LayerId, MAX_TREES, MeshId, Projection, RenderScene, Scale, View, ViewId, VolumeId,
    VolumeMode,
};

use crate::format::{distinct_digits, format_count, format_quantity, format_time, time_unit};
use crate::{Axis, Document, Iso, Mode3d, RangeMode, View2d, ViewKind};
use voxstrata_pipeline::iso::{default_levels, iso_lod, uniform_span};

mod geometry;
mod mesh;
mod mesh_volume;
mod shown;
mod voxels;

pub use geometry::{
    AREA_OPACITY, AREA_OVER_DATA, AreasShown, ChainsShown, FIRST_GEOMETRY_FEM,
    FIRST_GEOMETRY_POINTS, GEOMETRY_TUBES, GeometryPieces, GeometryShown, KeyEntry, KeyMark,
    POINT_RADIUS_PX, PointsShown, PolygonsShown, SetKey, area_opacity, is_area_fill_layer,
    is_geometry_layer,
};
pub use mesh::{
    FIRST_MESH_ISO, GeometryKey, MESH_TUBES, MeshKept, MeshMade, MeshPieces, MeshUpdate, MeshWant,
    fem_refusal, make, mesh_images,
};
pub use mesh_volume::{PointsRead, PointsWant, grid_refused, make_brick, mesh_grid, read_points};
pub use shown::{areas_filled, data_under};

use crate::flow::Flow;
pub use crate::flow::{
    FlowData, FlowImages, FlowLegend, FlowOffer, FlowWant, NO_PRESSURE, NO_VELOCITY, Over,
    PlaneKey, SPEED_FROM, STILL, STILL_MESH, SpeedLegend, TagImages, VectorField, read_flow,
};

/// The open sources of a document by variable name.
pub type Sources = BTreeMap<String, Arc<dyn BrickSource>>;

/// A panel's place on the screen: its size in device px, device px per point and the bands its
/// host's overlays take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewPort {
    /// The panel (index into the document's panels).
    pub panel: usize,
    /// Width and height, device px.
    pub size: [u32; 2],
    /// Device px per point.
    pub scale: f32,
    /// What a fitted slice leaves clear of its host's overlays.
    pub clear: Clearance,
}

/// What a fitted slice leaves clear of a panel for its host's overlays, points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clearance {
    /// The band at the top, across the panel (title and tools).
    pub top: f32,
    /// The band at the bottom, across the panel (time and scale bar).
    pub bottom: f32,
    /// The bottom right corner, its width and height from the panel's edges (the legend): the
    /// slice passes beside it or above it, whichever leaves it larger; `[0, 0]` none.
    pub corner: [f32; 2],
}

impl ViewPort {
    /// What a fitted slice leaves clear where the host says nothing ([`ViewPort::new`]).
    pub const CLEAR: Clearance = Clearance {
        top: 36.0,
        bottom: 36.0,
        corner: [0.0, 0.0],
    };

    /// Panel `panel` of `size` device px at `scale` device px per point, with the bands of
    /// [`ViewPort::CLEAR`].
    pub fn new(panel: usize, size: [u32; 2], scale: f32) -> ViewPort {
        ViewPort {
            panel,
            size,
            scale,
            clear: ViewPort::CLEAR,
        }
    }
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

impl VolumeLook {
    /// This look, the store's own, with what a document's `set` sets.
    pub fn with(self, set: &crate::VolumeSettings) -> VolumeLook {
        let opacity = set.opacity.map_or(self.opacity, |[from, full]| {
            let from = from.clamp(0.0, 0.99);
            [from, full.clamp(from + 0.001, 1.0)]
        });
        VolumeLook {
            density: set
                .density
                .map_or(self.density, |v| v.clamp(f32::MIN_POSITIVE, 1.0)),
            opacity,
            mode: match set.projection {
                crate::Projection::Composite => VolumeMode::Composite,
                crate::Projection::Maximum => VolumeMode::Mip,
            },
            step: set.step.map_or(self.step, |v| v.clamp(0.25, 2.0)),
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
    /// The colours of the tags' outlines and walls (linear RGBA), by tag, again from the first
    /// past the last: the host's theme's.
    pub tags: [[f32; 4]; TAG_COLOURS],
    /// The colour of a mesh's surface whose values could not be read, drawn bare (linear RGBA):
    /// the host's theme's neutral.
    pub bare: [f32; 4],
}

/// The colours of tags a look holds.
pub const TAG_COLOURS: usize = 8;

impl Default for Look {
    fn default() -> Look {
        // voxstrata-ui's tag colours (`tokens::TAG_COLOURS`, which Studio gives its look; this
        // crate does not depend on it), as linear RGBA: Studio's tests hold them equal
        let tags = [
            0xf2f2f2, 0xff78c8, 0x50dcff, 0xffc83c, 0xb48cff, 0x78ff78, 0xff6e50, 0xbebebe,
        ]
        .map(linear);
        Look {
            background: [0.0, 0.0, 0.0, 1.0],
            bounds: None,
            volume: VolumeLook::default(),
            tags,
            bare: LUMEN_GREY,
        }
    }
}

/// sRGB `0xrrggbb` as linear RGBA.
pub fn linear(hex: u32) -> [f32; 4] {
    let c = |v: u32| {
        let s = f32::from((v & 0xff) as u8) / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    [c(hex >> 16), c(hex >> 8), c(hex), 1.0]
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
    /// The edges of the cells or the voxels.
    Edges,
    /// The tags' outlines.
    Tags,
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
    /// The concentrations in the vessels' lumen (to colour the trees by).
    pub lumen: bool,
    /// The values of the panel's variable (for a range entered).
    pub range: [f64; 2],
    /// Whether the panel's variable is drawn in log unless the panel says otherwise.
    pub log: bool,
    /// Whether the panel draws a mesh (its edges are the cells', not the voxels').
    pub mesh: bool,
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
    /// Whether the store keeps the concentrations in the lumen (a voxel store; a mesh store
    /// keeps none: its trees are coloured by tree).
    pub lumen: bool,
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

/// The layer of a panel's vessel trees, by its offset from the panel's first.
const TUBES: LayerId = 2;

/// The tubes a panel draws: the renderer's id of their set, the scale of the lumen's values,
/// the clip and the box they are cut to (unless whole).
struct TubesShown {
    id: voxstrata_render::TubesId,
    scale: Scale,
    clip: Option<voxstrata_render::Clip>,
    bounds: (glam::Vec3, glam::Vec3),
}

/// The layer of the vessel trees `trees` a panel of `settings` draws in `doc` (none: off):
/// tubes or lines, by tree or by the lumen's values (by tree where the store keeps none).
fn tubes_layer(
    doc: &Document,
    settings: &crate::PanelSettings,
    trees: &VesselTrees,
    shown: &TubesShown,
) -> Option<voxstrata_render::LayerKind> {
    use voxstrata_render::{LayerKind, TubeColour, TubeStyle, TubesLayer};
    if settings.vessel_style == crate::VesselStyle::Off {
        return None;
    }
    let visible = |i: usize, t: &String| {
        doc.shared.trees.as_ref().is_none_or(|s| s.contains(t)) && i < usize::from(MAX_TREES)
    };
    let visible_trees = trees
        .trees
        .iter()
        .enumerate()
        .filter(|(i, t)| visible(*i, t))
        .fold(0u32, |m, (i, _)| m | 1 << i);
    let colours = tree_colours(&trees.trees);
    Some(LayerKind::Tubes(TubesLayer {
        tubes: shown.id,
        style: match settings.vessel_style {
            crate::VesselStyle::Lines => TubeStyle::Lines,
            _ => TubeStyle::Tubes,
        },
        colour: match settings.vessel_colour {
            crate::VesselColour::Lumen if trees.lumen => TubeColour::Value {
                scale: shown.scale,
                colormap: settings.colormap.into(),
                trees: colours,
            },
            _ => TubeColour::Tree(colours),
        },
        opacity: doc.shared.vessel_opacity.clamp(0.0, 1.0),
        visible_trees,
        clip: shown.clip,
        bounds: if doc.shared.whole_trees {
            (glam::Vec3::splat(-f32::MAX), glam::Vec3::splat(f32::MAX))
        } else {
            shown.bounds
        },
    }))
}

/// What a panel drawing `trees` says of the pieces of trees past [`MAX_TREES`].
fn tubes_not_drawn(trees: &VesselTrees) -> Option<String> {
    (trees.not_drawn > 0).then(|| {
        format!(
            "{} vessel pieces of trees past the {}nd are not drawn.",
            format_count(u64::from(trees.not_drawn)),
            MAX_TREES
        )
    })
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

/// What a panel in the volume mode of a mesh says where nothing makes its volume (a page whose
/// mesh worker did not start).
pub const NO_MESH_VOLUMES: &str = "No volume: this page makes a mesh's volume in its mesh worker, \
     which did not start. Reload the page, or use the cutaway or the iso-surfaces.";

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
/// (`sample`: a sample of its values, where one was taken).
fn range_stats(source: &dyn BrickSource, time: u32, sample: Option<&LogHistogram>) -> RangeStats {
    RangeStats {
        all_times: Some(source.value_range().map(f64::from)),
        this_time: source.extent_at(time).map(|e| e.map(f64::from)),
        least_positive_this_time: None,
        histogram: sample.cloned(),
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
    /// A sample of the values of each image, where one was taken.
    samples: HashMap<String, LogHistogram>,
    ids: BTreeMap<String, VolumeId>,
    slots: u32,
    /// The volumes drawn in 3D from coarser levels, by how many ([`Presenter::set_coarser`]).
    coarser: Vec<(VolumeId, u8)>,
    /// The iso-surfaces built, by variable, time, level and value.
    iso: HashMap<(String, u32, u8, u32), IsoDrawn>,
    triangle_limit: u32,
    /// What the device the volumes are drawn on holds of a grid.
    volume_limits: VolumeLimits,
    /// The volumes the renderer refused (a render worker's device may hold less than the
    /// window's), with why.
    volumes_refused: BTreeMap<VolumeId, VolumeRefused>,
    /// Whether the host makes the volumes of the mesh shown (a page without a mesh worker does
    /// not).
    mesh_volumes_made: bool,
    /// The store's vessel trees.
    vessels: Option<VesselTrees>,
    /// The store's flow and what is made of it.
    flow: Flow,
    /// The mesh store shown and what is made of it.
    mesh: Option<mesh::MeshShown>,
    /// The geometry store shown, on its own or over the data.
    geometry: Option<GeometryShown>,
    /// The slide drawn under the data ([`Presenter::set_slide`]).
    slide: Option<voxstrata_render::SlideLayer>,
    /// What the host is to forget of a mesh no longer shown.
    forgotten: Vec<MeshUpdate>,
    /// What the views draw besides the data.
    pub look: Look,
    /// The names of the categories of each image of states, by variable: drawn in the
    /// categorical map, whatever the panel's map.
    categories: BTreeMap<String, Vec<String>>,
}

/// The settings a panel of `settings` draws its variable with: an image of categories in the
/// categorical map over its range, its values not scaled.
pub fn shown_settings(
    settings: &crate::PanelSettings,
    categorical: bool,
) -> std::borrow::Cow<'_, crate::PanelSettings> {
    if !categorical {
        return std::borrow::Cow::Borrowed(settings);
    }
    let [lo, hi] = voxstrata_render::Colormap::categorical_range();
    let mut shown = settings.clone();
    shown.colormap = crate::Colormap::Categorical;
    shown.range = crate::RangeMode::Fixed {
        lo: f64::from(lo),
        hi: f64::from(hi),
    };
    shown.log = Some(false);
    std::borrow::Cow::Owned(shown)
}

/// The layer ids of a panel: its first is `panel * LAYERS + 1`.
const LAYERS: LayerId = 128;

/// The offset of a panel's slide layer from its first (the window adds it under the data).
const SLIDE: LayerId = 63;

/// The id of the slide layer of panel `panel` (the window's slide under the data).
pub fn slide_layer(panel: usize) -> LayerId {
    panel as LayerId * LAYERS + 1 + SLIDE
}

/// Whether layer `id` is a panel's slide layer.
pub fn is_slide_layer(id: LayerId) -> bool {
    id > 0 && (id - 1) % LAYERS == SLIDE
}

/// Whether layer `id` is one of a panel's perfusion: its pressure lines, its flow lines or its
/// arrows (drawn over the data, shown with it hidden).
pub fn is_flow_layer(id: LayerId) -> bool {
    use crate::flow::{ARROWS_LAYER, LINES_LAYER, PRESSURE_LAYER};
    id > 0 && [PRESSURE_LAYER, LINES_LAYER, ARROWS_LAYER].contains(&((id - 1) % LAYERS))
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
            samples: HashMap::new(),
            ids,
            slots: u32::MAX,
            coarser: Vec::new(),
            iso: HashMap::new(),
            triangle_limit: u32::MAX,
            volume_limits: VolumeLimits::default(),
            volumes_refused: BTreeMap::new(),
            mesh_volumes_made: true,
            vessels: None,
            flow: Flow::default(),
            mesh: None,
            geometry: None,
            slide: None,
            forgotten: Vec::new(),
            look: Look::default(),
            categories: BTreeMap::new(),
        }
    }

    /// Variable `name` is an image of the categories `categories` (none: of values).
    pub fn set_categories(&mut self, name: &str, categories: Vec<String>) {
        if categories.is_empty() {
            self.categories.remove(name);
        } else {
            self.categories.insert(name.to_owned(), categories);
        }
    }

    /// The names of the categories of variable `name`, where it is an image of states.
    pub fn categories(&self, name: &str) -> Option<&[String]> {
        self.categories.get(name).map(Vec::as_slice)
    }

    /// The colour map panel `panel` of `doc` draws in: the categorical one for an image of
    /// states, else the panel's.
    pub fn colormap(&self, doc: &Document, panel: usize) -> voxstrata_render::Colormap {
        doc.panels.get(panel).map_or_else(Default::default, |p| {
            if self.categories.contains_key(&p.variable) {
                voxstrata_render::Colormap::Categorical
            } else {
                p.settings.colormap.into()
            }
        })
    }

    /// Forget variable `name`: its source and its volume's id, which it returns (none: it was
    /// not shown), and its iso-surfaces (the host removes their meshes).
    pub fn remove_source(&mut self, name: &str) -> Option<VolumeId> {
        self.sources.remove(name);
        self.samples.remove(name);
        self.iso.retain(|(variable, ..), _| variable != name);
        let id = self.ids.remove(name)?;
        self.volumes_refused.remove(&id);
        Some(id)
    }

    /// Show `source` as variable `name` in volume `id` of the renderer (a variable shown
    /// keeps its id).
    pub fn insert_source(&mut self, name: &str, source: Arc<dyn BrickSource>, id: VolumeId) {
        self.volumes_refused.remove(&id);
        self.sources.insert(name.to_owned(), source);
        self.ids.insert(name.to_owned(), id);
    }

    /// The store's vessel trees (none: it has none).
    pub fn set_vessels(&mut self, vessels: Option<VesselTrees>) {
        self.vessels = vessels;
    }

    /// The store's vessel trees.
    pub fn vessels(&self) -> Option<&VesselTrees> {
        self.vessels
            .as_ref()
            .or_else(|| self.geometry.as_ref().and_then(|g| g.trees.as_ref()))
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

    /// What the store's flow offers a panel: its pressure lines, its arrows and flow lines,
    /// the vector fields to draw in their place; of a voxel store's images or a mesh's
    /// perfusion.
    pub fn flow_offer(&self) -> FlowOffer {
        match &self.mesh {
            Some(m) => {
                let of = mesh::mesh_flow_of(m.source.as_ref(), &crate::PanelSettings::default());
                let mut overlays = vec![(crate::VectorOverlay::Off, "Off".to_owned())];
                if of.velocity.is_some() {
                    overlays.push((crate::VectorOverlay::Velocity, "Fluid velocity".to_owned()));
                }
                FlowOffer {
                    pressure: of.pressure.is_some(),
                    velocity: of.velocity.is_some(),
                    still: of.velocity.as_ref().is_some_and(|(peak, _)| *peak == 0.0),
                    overlays,
                    over: Over::Mesh,
                }
            }
            None => {
                let images = &self.flow.images;
                FlowOffer {
                    pressure: images.pressure.is_some(),
                    velocity: images.velocity.is_some(),
                    still: images.still(),
                    overlays: images.overlays(),
                    over: Over::Grid,
                }
            }
        }
    }

    /// The legend of panel `panel`'s flow in the last frame.
    pub fn flow_legend(&self, panel: usize) -> Option<FlowLegend> {
        self.flow
            .legends
            .get(&panel)
            .filter(|l| l.pressure.is_some() || l.speed.is_some())
            .cloned()
    }

    /// The tags of the store a panel outlines (the boundaries; at most as many as have their
    /// own colour), by name, each with the index of its colour in [`Look::tags`].
    pub fn outline_tags(&self) -> Vec<(String, usize)> {
        if let Some(names) = self.mesh_tags() {
            return names
                .iter()
                .take(voxstrata_render::FEM_TAGS as usize)
                .enumerate()
                .map(|(k, name)| (name.clone(), k))
                .collect();
        }
        let Some(images) = &self.flow.images.tags else {
            return Vec::new();
        };
        images
            .kinds
            .iter()
            .take(TAG_COLOURS)
            .enumerate()
            .filter(|(_, (_, kind))| {
                matches!(
                    kind,
                    voxstrata_data::TagKind::BoundaryOutside
                        | voxstrata_data::TagKind::BoundaryInside
                )
            })
            .map(|(k, (name, _))| (name.clone(), k))
            .collect()
    }

    /// What panel `panel` of `doc` can draw.
    pub fn caps(&self, doc: &Document, panel: usize) -> PanelCaps {
        let source = doc
            .panels
            .get(panel)
            .and_then(|p| self.sources.get(&p.variable));
        let mesh = self.mesh_box();
        let flat = match mesh {
            Some((_, three_d)) => !three_d,
            None => source.is_none_or(|s| s.grid().dims[2] <= 1),
        };
        let range = self.values_of(doc, panel).map_or([0.0, 1.0], |(_, r)| r);
        let offer = self.flow_offer();
        let mut reasons = Vec::new();
        if !offer.velocity {
            reasons.push((Setting::Flow, NO_VELOCITY));
        } else if offer.still {
            reasons.push((Setting::Flow, offer.over.still()));
        }
        if !offer.pressure {
            reasons.push((Setting::Pressure, NO_PRESSURE));
        }
        let three_d = doc
            .panels
            .get(panel)
            .is_some_and(|p| p.settings.view == ViewKind::ThreeD);
        if self.vessels.is_none() {
            reasons.push((Setting::Vessels, "This result has no vessel trees."));
        }
        if flat {
            let why = if mesh.is_some() {
                "This mesh is of triangles: it has no 3D view."
            } else {
                "This store is one voxel thick: it has no 3D view."
            };
            reasons.extend([
                (Setting::ThreeD, why),
                (Setting::Iso, why),
                (Setting::Volume, why),
            ]);
        }
        if range[1] <= 0.0 {
            reasons.push((Setting::Log, "A range with no value above 0 stays linear."));
        }
        // a volume or iso view has no cut: no edges, outlines, pressure lines nor arrows
        // on it
        let mode = doc.panels.get(panel).map(|p| p.settings.mode);
        if three_d && !flat {
            let none = match mode {
                Some(Mode3d::Volume) => Some([
                    "The volume view draws no edges: the cutaway and the 2D slice do.",
                    "The volume view outlines no tags: the cutaway and the 2D slice do.",
                    "The volume view draws no pressure lines: the cutaway and the 2D slice do.",
                    "The volume view draws no arrows: the cutaway and the 2D slice do.",
                ]),
                Some(Mode3d::Iso) => Some([
                    "The iso view draws no edges: the cutaway and the 2D slice do.",
                    "The iso view outlines no tags: the cutaway and the 2D slice do.",
                    "The iso view draws no pressure lines: the cutaway and the 2D slice do.",
                    "The iso view draws no arrows: the cutaway and the 2D slice do.",
                ]),
                _ => None,
            };
            if let Some([edges, tags, pressure, arrows]) = none {
                if offer.velocity {
                    reasons.push((Setting::Arrows, arrows));
                }
                reasons.push((Setting::Edges, edges));
                reasons.push((Setting::Tags, tags));
                if offer.pressure {
                    reasons.push((Setting::Pressure, pressure));
                }
            }
        }
        PanelCaps {
            three_d: !flat,
            iso: !flat,
            volume: !flat,
            flow: offer.velocity && !offer.still,
            pressure: offer.pressure,
            vessels: self.vessels.is_some() && !flat,
            lumen: self.vessels.as_ref().is_some_and(|v| v.lumen),
            range,
            log: doc
                .panels
                .get(panel)
                .is_some_and(|p| self.opens_in_log(&p.variable)),
            mesh: mesh.is_some(),
            reasons,
        }
    }

    /// The scale of panel `panel`'s colour bar.
    pub fn scale(&self, doc: &Document, panel: usize) -> Option<Scale> {
        self.resolved(doc, panel).map(|r| r.scale)
    }

    /// The scale of panel `panel`'s colour bar, and how a log one was set or why it is drawn
    /// linear.
    pub fn resolved(&self, doc: &Document, panel: usize) -> Option<Resolved> {
        let panel_of = doc.panels.get(panel)?;
        let variable = &panel_of.variable;
        if self.mesh_var(variable).is_some() {
            return self.mesh_resolved(doc, panel);
        }
        let source = self.sources.get(variable)?;
        let categorical = self.categories.contains_key(variable);
        let settings = shown_settings(&panel_of.settings, categorical);
        Some(self.image_resolved(
            variable,
            &settings,
            source.as_ref(),
            Presenter::time_index(doc, source.as_ref()),
        ))
    }

    /// The scale of image `name` of `source` as `settings` draw it at time index `time`.
    pub(super) fn image_resolved(
        &self,
        name: &str,
        settings: &crate::PanelSettings,
        source: &dyn BrickSource,
        time: u32,
    ) -> Resolved {
        let stats = range_stats(source, time, self.samples.get(name));
        let log = settings.log.unwrap_or_else(|| self.opens_in_log(name));
        resolve(&settings.range, log, &stats)
    }

    /// Whether image `name` is drawn in log unless a panel says otherwise: where most of its
    /// values, by the sample taken of them, span more than three decades.
    pub fn opens_in_log(&self, name: &str) -> bool {
        self.samples.get(name).is_some_and(open_in_log)
    }

    /// A sample of the values of image `name` ([`voxstrata_pipeline::range::Sample`]): it says
    /// whether the image opens in log, and where a log range from 0 starts.
    pub fn set_sample(&mut self, name: &str, sample: LogHistogram) {
        self.samples.insert(name.to_owned(), sample);
    }

    /// The iso-surfaces the document's 3D panels in the iso mode draw.
    pub fn iso_wants(&self, doc: &Document) -> Vec<IsoWant> {
        let mut out = Vec::new();
        for (index, panel) in doc.panels.iter().enumerate() {
            let settings = &panel.settings;
            // a mesh's iso-surfaces are made of its cells ([`Presenter::take_mesh_wants`])
            if self.mesh_var(&panel.variable).is_some() {
                continue;
            }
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
            let Some(scale) = self.scale(doc, index) else {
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

    /// The surface to draw until that of `want` is built: of the store's coarsest level, which
    /// has the fewest bricks (none: `want` is of it, or is built).
    pub fn iso_stand_in(&self, want: &IsoWant) -> Option<IsoWant> {
        let coarsest = self.sources.get(&want.variable)?.grid().levels.max(1) - 1;
        (u32::from(want.lod) < coarsest && self.iso_built(want, want.lod).is_none()).then(|| {
            IsoWant {
                lod: coarsest as u8,
                ..want.clone()
            }
        })
    }

    /// The surface of `want` built from the bricks of `lod`.
    fn iso_built(&self, want: &IsoWant, lod: u8) -> Option<IsoDrawn> {
        self.iso
            .get(&(want.variable.clone(), want.time, lod, want.value.to_bits()))
            .copied()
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

    /// What the device the volumes are drawn on holds of a grid: a grid past it draws nothing
    /// and its panels say why ([`VolumeGrid::refusal`]).
    pub fn set_volume_limits(&mut self, limits: VolumeLimits) {
        self.volume_limits = limits;
    }

    /// Whether the host makes the volumes of the mesh shown: where it does not, a panel in the
    /// volume mode draws none and says so ([`NO_MESH_VOLUMES`]).
    pub fn set_mesh_volumes_made(&mut self, made: bool) {
        self.mesh_volumes_made = made;
    }

    /// The renderer refused volume `id` (its device holds less than the limits set): its panels
    /// draw nothing of it and say why.
    pub fn volume_refused(&mut self, id: VolumeId, why: VolumeRefused) {
        self.volumes_refused.insert(id, why);
    }

    /// Why the variable `name`'s volume of grid `grid` is not drawn: past the limits set, or
    /// refused by the renderer; none where it is drawn.
    fn refusal(&self, name: &str, grid: &VolumeGrid) -> Option<VolumeRefused> {
        grid.refusal(&self.volume_limits).or_else(|| {
            let id = self.ids.get(name)?;
            self.volumes_refused.get(id).cloned()
        })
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

    /// The volumes the 3D views draw from coarser levels than a voxel a pixel, with how many
    /// levels coarser, as the renderer says: their panels say so.
    pub fn set_coarser(&mut self, coarser: Vec<(VolumeId, u8)>) {
        self.coarser = coarser;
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
        time_index(doc, &source.time_values())
    }

    /// The output time panel `panel` of `doc` shows (index): the nearest to the document's of
    /// its variable's (0 for one fixed over the run, or none).
    pub fn panel_time(&self, doc: &Document, panel: usize) -> u32 {
        let Some(p) = doc.panels.get(panel) else {
            return 0;
        };
        if let Some(var) = self.mesh_var(&p.variable) {
            return match &self.mesh {
                Some(m) if var.timed() => time_index(doc, &m.source.times()),
                _ => 0,
            };
        }
        self.sources
            .get(&p.variable)
            .map_or(0, |s| Presenter::time_index(doc, s.as_ref()))
    }

    /// The units of the variable of panel `panel` of `doc` (empty: none said) and the values
    /// it takes over the run, whether of voxels or of a mesh.
    pub fn values_of(&self, doc: &Document, panel: usize) -> Option<(String, [f64; 2])> {
        let variable = &doc.panels.get(panel)?.variable;
        if let Some(var) = self.mesh_var(variable) {
            return Some((var.units.clone(), self.mesh_range(doc, panel)?));
        }
        let source = self.sources.get(variable)?;
        Some((source.units(), source.value_range().map(f64::from)))
    }

    /// The box of the document's store, um, and whether it is 3D: a mesh of tetrahedra, or a
    /// grid more than a voxel thick along z; without either, the geometry's box and whether it
    /// is of a 3D model.
    pub fn store_box(&self, doc: &Document) -> Option<((Vec3, Vec3), bool)> {
        if let Some(b) = self.mesh_box() {
            return Some(b);
        }
        match self.grid(doc) {
            Some(grid) => Some((grid.bounds(), grid.dims[2] > 1)),
            None => self.geometry.as_ref().map(|g| (g.bounds, g.three_d)),
        }
    }

    /// The slice's axis in the document's store: z for a 2D result, else the document's.
    fn store_slice_axis(&self, doc: &Document) -> Option<Axis> {
        let (_, three_d) = self.store_box(doc)?;
        Some(mesh::mesh_slice_axis(doc, three_d))
    }

    /// The slice bar of the document's store: none for a 2D result (one voxel thick along z,
    /// or a mesh of triangles).
    pub fn slice_bar(&self, doc: &Document) -> Option<SliceBar> {
        let ((lo, hi), three_d) = self.store_box(doc)?;
        if !three_d {
            return None;
        }
        let axis = doc.shared.slice.axis;
        let bounds = [f64::from(lo[axis.index()]), f64::from(hi[axis.index()])];
        Some(SliceBar {
            axis,
            position: mesh::position_in(doc, bounds, axis),
            bounds,
        })
    }

    /// How the 2D panel `view` frames its slice: the document's framing of the slice's axis, or
    /// the slice fitted to the panel.
    pub fn view2d(&self, doc: &Document, view: &ViewPort) -> Option<View2d> {
        let ((lo, hi), _) = self.store_box(doc)?;
        let axis = self.store_slice_axis(doc)?;
        if let Some(v) = doc.shared.view2d.filter(|v| v.axis == axis) {
            return Some(v);
        }
        let [u, v] = render_axis(axis).in_plane();
        let points =
            [0, 1].map(|k| f64::from(view.size[k].max(1)) / f64::from(view.scale.max(1e-3)));
        let span = [u, v].map(|a| f64::from(hi[a] - lo[a]).max(1e-9));
        let clear = view.clear;
        let at = |c: f32| f64::from(c.max(0.0));
        // clear of the host's overlays at the top and the bottom where the panel is tall
        // enough to spare their bands (a third of it left between them at least): the slice
        // centred between them (um per point, and how far the slice's middle is above the
        // panel's, points)
        let fit = |top: f64, bottom: f64| {
            let mut height = points[1];
            let shift = if height >= 1.5 * (top + bottom) {
                height -= top + bottom;
                0.5 * (bottom - top)
            } else {
                0.0
            };
            ((span[0] / points[0]).max(span[1] / height) / FIT, shift)
        };
        let (mut um_per_point, mut shift) = fit(at(clear.top), at(clear.bottom));
        // the legend in the bottom right corner: the slice passes beside it (narrowed to pass
        // it, centred still) or above it (its height a band), whichever leaves it larger
        let [cw, ch] = clear.corner.map(at);
        let reaches = |upp: f64, shift: f64| {
            0.5 * points[0] + 0.5 * span[0] / upp > points[0] - cw
                && 0.5 * points[1] - shift + 0.5 * span[1] / upp > points[1] - ch
        };
        if cw > 0.0 && ch > 0.0 && reaches(um_per_point, shift) {
            let (upp, up) = fit(at(clear.top), at(clear.bottom).max(ch));
            let above = (upp.max(um_per_point), up);
            let room = points[0] - 2.0 * cw;
            let beside = (room > 0.0).then(|| (um_per_point.max(span[0] / room / FIT), shift));
            // the larger of those clear of it (a panel too short for the legend's band fits the
            // slice to all of its height), else the smaller
            let mut ways: Vec<(f64, f64)> = beside.into_iter().chain([above]).collect();
            ways.sort_by(|a, b| a.0.total_cmp(&b.0));
            (um_per_point, shift) = ways
                .iter()
                .copied()
                .find(|&(upp, up)| !reaches(upp, up))
                .unwrap_or(ways[ways.len() - 1]);
        }
        // the slice's middle `shift` points above the panel's: the panel's middle shows the
        // point that far below it (v points up the screen but on a slice across z)
        let up = if render_axis(axis) == voxstrata_render::Axis::Z {
            -1.0
        } else {
            1.0
        };
        let centre = [u, v].map(|a| 0.5 * f64::from(lo[a] + hi[a]));
        Some(View2d {
            axis,
            centre_um: [centre[0], centre[1] - up * shift * um_per_point],
            um_per_point,
        })
    }

    /// Where the slice of the 2D panel `view` lies in it ([`Presenter::view2d`]'s framing):
    /// `[left, top, right, bottom]`, points from the panel's top left corner (beyond the panel
    /// where the framing is zoomed or panned past it).
    pub fn slice_rect(&self, doc: &Document, view: &ViewPort) -> Option<[f32; 4]> {
        let ((lo, hi), _) = self.store_box(doc)?;
        let framing = self.view2d(doc, view)?;
        let [u, v] = render_axis(framing.axis).in_plane();
        let points =
            [0, 1].map(|k| f64::from(view.size[k].max(1)) / f64::from(view.scale.max(1e-3)));
        let upp = framing.um_per_point.max(1e-12);
        let up = if render_axis(framing.axis) == voxstrata_render::Axis::Z {
            -1.0
        } else {
            1.0
        };
        let x = |um: f32| 0.5 * points[0] + (f64::from(um) - framing.centre_um[0]) / upp;
        let y = |um: f32| 0.5 * points[1] - up * (f64::from(um) - framing.centre_um[1]) / upp;
        let (x0, x1) = (x(lo[u]), x(hi[u]));
        let (y0, y1) = (y(lo[v]), y(hi[v]));
        Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)].map(|c| c as f32))
    }

    /// The scene of `views`, the bricks their slices need (the coarsest level first) and what
    /// the panels say.
    pub fn frame(
        &mut self,
        doc: &Document,
        views: &[ViewPort],
    ) -> (RenderScene, Vec<Request>, Vec<PanelNote>) {
        // over a slide shown, the data at its opacity over the slide (the document keeps the
        // one set for the data alone, back as soon as the slide is hidden)
        let over_slide;
        let doc = if self.slide_shown(doc).is_some()
            && doc.shared.tissue_opacity != doc.shared.data_over_slide
        {
            over_slide = {
                let mut over = doc.clone();
                over.shared.tissue_opacity = doc.shared.data_over_slide;
                over
            };
            &over_slide
        } else {
            doc
        };
        // the bounds are drawn in the look's colour where the document shows them
        let bounds = self.look.bounds;
        if !doc.shared.bounds_shown {
            self.look.bounds = None;
        }
        let (mut scene, requests, notes) = self.frame_of(doc, views);
        self.look.bounds = bounds;
        self.apply_shown(doc, &mut scene);
        (scene, requests, notes)
    }

    /// [`Presenter::frame`] before the document's shown and hidden layers are applied.
    fn frame_of(
        &mut self,
        doc: &Document,
        views: &[ViewPort],
    ) -> (RenderScene, Vec<Request>, Vec<PanelNote>) {
        let mut scene = RenderScene::default();
        let mut requests: Vec<Request> = Vec::new();
        let mut notes = Vec::new();
        self.flow.legends.clear();
        let panels: Vec<usize> = views.iter().map(|v| v.panel).collect();
        self.mesh_frame_start(&panels);
        // the atlas is shared by the document's panels, whichever of them this frame presents
        let panels = doc.panels.len().max(views.len()).max(1) as u32;
        let share = (self.slots / panels).max(1);
        scene.volume_bricks = Some(share);
        for view in views {
            let Some(panel) = doc.panels.get(view.panel) else {
                continue;
            };
            let first_layer = view.panel as LayerId * LAYERS + 1;
            let mut layers = Vec::new();
            let mut alone = false;
            let camera = if self.mesh_var(&panel.variable).is_some() {
                self.mesh_panel(doc, view, first_layer, &mut layers, &mut notes)
            } else {
                match self.voxel_panel(
                    doc,
                    view,
                    share,
                    first_layer,
                    &mut layers,
                    &mut requests,
                    &mut notes,
                ) {
                    Some(camera) => camera,
                    // a geometry's panel of no variable of its own
                    None if !self.ids.contains_key(&panel.variable) => {
                        match self.geometry_panel(doc, view) {
                            Some(camera) => {
                                alone = true;
                                camera
                            }
                            None => continue,
                        }
                    }
                    None => continue,
                }
            };
            self.geometry_layers(doc, view, first_layer, alone, &mut layers, &mut notes);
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

/// The index of the output time among `times` nearest to the document's ([`crate::nearest_time`];
/// none: the first).
pub fn time_index(doc: &Document, times: &[f64]) -> u32 {
    doc.shared
        .time
        .and_then(|t| crate::nearest_time(times, t))
        .map_or(0, |i| i as u32)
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
    mesh::position_in(doc, extent(grid, axis), axis)
}

/// The 3D view's camera: the document's, or the grid seen from the default direction.
fn orbit(doc: &Document, grid: &VolumeGrid) -> Camera {
    let (lo, hi) = grid.bounds();
    orbit_box(doc, lo, hi)
}

/// The 3D view's camera: the document's, or the box from `lo` to `hi` seen from the default
/// direction.
fn orbit_box(doc: &Document, lo: Vec3, hi: Vec3) -> Camera {
    match doc.shared.camera {
        // the document's angles are in degrees
        Some(c) => Camera::orbit(
            Vec3::from(c.target.map(|v| v as f32)),
            c.distance as f32,
            (c.yaw as f32).to_radians(),
            (c.pitch as f32).to_radians(),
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
    time_said(&source.time_values(), time)
}

/// Output time `time` of `times` as a panel says it: `16 min`.
fn time_said(times: &[f64], time: u32) -> String {
    let t = times.get(time as usize).copied().unwrap_or(0.0);
    format_time(t, time_unit(times))
}

/// What a panel of `name` (in `units`) in the iso mode says where its colour range `raw` (as
/// `range` asks for it) has no width, so it gives no default iso levels; `at`: the time shown,
/// said; `written` of `times` output times written. None where the range has a width.
fn uniform_note(
    name: &str,
    units: &str,
    raw: [f64; 2],
    range: &RangeMode,
    at: &str,
    [written, times]: [u32; 2],
) -> Option<String> {
    if !uniform_span(raw[0], raw[1]) {
        return None;
    }
    let value = format_quantity(raw[0], units, 3);
    Some(match range {
        RangeMode::Fixed { .. } => format!(
            "The colour range of {name} has no width ({value}): it gives no default iso levels."
        ),
        RangeMode::ThisTime => format!(
            "{name} is uniform at {at} ({value}): its default iso levels, of the colour range \
             of this time, are drawn at the times where it varies."
        ),
        RangeMode::AllTimes if written < times => format!(
            "{name} is uniform at {} written so far ({value}): it has no default iso levels \
             yet.",
            if written == 1 {
                "the one time".to_owned()
            } else {
                format!("the {written} times")
            }
        ),
        RangeMode::AllTimes => {
            format!("{name} is uniform at all times ({value}): it has no default iso levels.")
        }
    })
}

/// What a panel of `name` (in `units`) says where none of its iso levels has a surface at the
/// time said `at`: its values span `[lo, hi]` there.
fn no_iso_note(name: &str, units: &str, [lo, hi]: [f64; 2], at: &str) -> String {
    let where_ = if uniform_span(lo, hi) {
        format!("are uniform there ({})", format_quantity(lo, units, 3))
    } else {
        let digits = distinct_digits(&[lo, hi]);
        format!(
            "lie between {} and {}",
            format_quantity(lo, units, digits),
            format_quantity(hi, units, digits)
        )
    };
    format!("No iso-surface of {name} at {at}: its values {where_}.")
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

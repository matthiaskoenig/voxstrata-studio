//! The document `view/1`: what a window shows of a store, panel by panel, and what the panels
//! share.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use voxstrata_data::{ImageInfo, ImageKind};
pub use voxstrata_pipeline::range::RangeMode;

/// The format of the document, `view/1`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ViewFormat {
    /// The first version.
    #[default]
    #[serde(rename = "view/1")]
    V1,
}

/// What a window shows: a store, its panels and what they share.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Document {
    /// The format, `view/1`.
    pub view: ViewFormat,
    /// Where the data comes from (none: not chosen yet).
    pub source: Option<Source>,
    /// A geometry store drawn over the store, by its address (`voxstrata import`'s); without a
    /// source, the geometry shown alone.
    #[serde(default)]
    pub geometry: Option<String>,
    /// An OME-Zarr slide drawn under the store, by its address.
    #[serde(default)]
    pub slide: Option<String>,
    /// The study open in Build mode, by the path of its study.json, on the web by its address.
    #[serde(default)]
    pub builder: Option<String>,
    /// A run in the browser: its scene and its workers.
    #[serde(default)]
    pub run: BrowserRun,
    /// The panels in their order, at least one.
    pub panels: Vec<Panel>,
    /// What the panels share.
    pub shared: Shared,
}

/// Where the data of a document comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    /// A store (result/4, result/5 or geometry/1), by its address: a URL, or a directory on this
    /// machine (`store=`).
    Store {
        /// Its address.
        url: String,
        /// The server whose list it was opened from (`server=` beside `store=`): Back goes to
        /// that list, and a reload asks the server for its token where the tab has none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        server: Option<String>,
    },
    /// A `voxstrata serve` server, whose stores and runs are listed, by its root (`server=`).
    Server {
        /// Its address.
        url: String,
    },
}

/// A run in the browser (its lobule and HCC demos): the scene run, the workers it runs on and
/// the HCC demo's inputs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct BrowserRun {
    /// The scene, by its name (`lobule2d`, `hcc`); none: no run.
    pub scene: Option<String>,
    /// The workers of its pool; none: as many as the machine offers.
    pub workers: Option<u32>,
    /// The HCC demo's inputs (`hcc.*`): none named, its defaults.
    pub hcc: crate::hcc::HccRun,
    /// The lobule demo's inputs (`lobule.*`): none named, its defaults.
    pub lobule: crate::lobule::LobuleRun,
}

/// One panel: a variable and how it is drawn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    /// The variable shown: an image of the store by name (`ged`, `cells.ged`, `pressure`); empty
    /// for the store's first.
    pub variable: String,
    /// How it is drawn.
    pub settings: PanelSettings,
}

/// The colour maps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Colormap {
    /// Viridis (the default).
    #[default]
    Viridis,
    /// Cividis.
    Cividis,
    /// Magma.
    Magma,
    /// A diverging map about the middle of the range.
    Diverging,
    /// Grey.
    Grey,
    /// A colour for each category of an image of states.
    Categorical,
}

impl From<voxstrata_render::Colormap> for Colormap {
    fn from(c: voxstrata_render::Colormap) -> Colormap {
        match c {
            voxstrata_render::Colormap::Viridis => Colormap::Viridis,
            voxstrata_render::Colormap::Cividis => Colormap::Cividis,
            voxstrata_render::Colormap::Magma => Colormap::Magma,
            voxstrata_render::Colormap::Diverging => Colormap::Diverging,
            voxstrata_render::Colormap::Grey => Colormap::Grey,
            voxstrata_render::Colormap::Categorical => Colormap::Categorical,
        }
    }
}

impl From<Colormap> for voxstrata_render::Colormap {
    fn from(c: Colormap) -> voxstrata_render::Colormap {
        match c {
            Colormap::Viridis => voxstrata_render::Colormap::Viridis,
            Colormap::Cividis => voxstrata_render::Colormap::Cividis,
            Colormap::Magma => voxstrata_render::Colormap::Magma,
            Colormap::Diverging => voxstrata_render::Colormap::Diverging,
            Colormap::Grey => voxstrata_render::Colormap::Grey,
            Colormap::Categorical => voxstrata_render::Colormap::Categorical,
        }
    }
}

/// A panel's view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ViewKind {
    /// The 2D slice (the default).
    #[default]
    #[serde(rename = "2d")]
    TwoD,
    /// The 3D view.
    #[serde(rename = "3d")]
    ThreeD,
}

/// The mode of the 3D view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode3d {
    /// The faces of the grid cut by the slice (the default).
    #[default]
    Cutaway,
    /// Iso-surfaces.
    Iso,
    /// The volume, ray marched.
    Volume,
}

/// An axis of the grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// x.
    X,
    /// y.
    Y,
    /// z (the default).
    #[default]
    Z,
}

impl Axis {
    /// The index of the axis: x 0, y 1, z 2.
    pub fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }
}

/// The part of the grid the clip by the slice's plane keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// Below the plane (the default).
    #[default]
    Low,
    /// Above it.
    High,
}

/// An iso level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Iso {
    /// The default, which follows the colour range (the default).
    #[default]
    Auto,
    /// None drawn.
    Off,
    /// A value in the variable's units.
    At(f32),
}

/// The vectors drawn over a panel.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum VectorOverlay {
    /// None (the default).
    #[default]
    Off,
    /// The Darcy velocity.
    Velocity,
    /// The flux density of a field, by its name.
    Flux(String),
}

/// How a panel draws the vessel trees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VesselStyle {
    /// As tubes of their radius (the default).
    #[default]
    Tubes,
    /// As lines.
    Lines,
    /// Not at all.
    Off,
}

/// What colours the vessels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VesselColour {
    /// The concentration in their lumen (the default).
    #[default]
    Lumen,
    /// Their tree.
    Tree,
}

/// How a panel draws its variable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PanelSettings {
    /// The colour map.
    pub colormap: Colormap,
    /// What the colour range spans.
    pub range: RangeMode,
    /// A log scale; none: the image's own, log where most of its values span more than three
    /// decades.
    pub log: Option<bool>,
    /// The 2D slice or the 3D view.
    pub view: ViewKind,
    /// The mode of the 3D view.
    pub mode: Mode3d,
    /// The three iso levels.
    pub iso: [Iso; 3],
    /// The edges of the voxels or of the mesh's cells; none: the store's default, on for a mesh
    /// and off for voxels.
    pub edges: Option<bool>,
    /// The tags outlined, by name; none: every tag of the store.
    pub tags: Option<Vec<String>>,
    /// The vectors drawn over it.
    pub vectors: VectorOverlay,
    /// The pressure lines of a perfusion.
    pub pressure_lines: bool,
    /// The flow arrows of a perfusion.
    pub arrows: bool,
    /// The flow lines.
    pub flow_lines: bool,
    /// The opacity of the arrows, 0 to 1.
    pub arrows_opacity: f32,
    /// How the vessel trees are drawn.
    pub vessel_style: VesselStyle,
    /// What colours them.
    pub vessel_colour: VesselColour,
}

impl PanelSettings {
    /// Whether the edges are drawn: as set, else on for a mesh (`mesh`) and off for voxels.
    pub fn edges_on(&self, mesh: bool) -> bool {
        self.edges.unwrap_or(mesh)
    }
}

impl Default for PanelSettings {
    fn default() -> Self {
        PanelSettings {
            colormap: Colormap::Viridis,
            range: RangeMode::AllTimes,
            log: None,
            view: ViewKind::TwoD,
            mode: Mode3d::Cutaway,
            iso: [Iso::Auto; 3],
            edges: None,
            tags: None,
            vectors: VectorOverlay::Off,
            pressure_lines: false,
            arrows: false,
            flow_lines: false,
            arrows_opacity: 1.0,
            vessel_style: VesselStyle::Tubes,
            vessel_colour: VesselColour::Lumen,
        }
    }
}

/// The camera of the 3D view.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CameraState {
    /// The point it turns about in um.
    pub target: [f64; 3],
    /// The turn about z in degrees, within (-180, 180].
    pub yaw: f64,
    /// The angle above the horizon in degrees, within +-89.4.
    pub pitch: f64,
    /// The distance from the target in um.
    pub distance: f64,
}

/// The slice: its axis and a position along each axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct SliceState {
    /// The axis across the slice.
    pub axis: Axis,
    /// The position along x, y and z in um; none: the middle of the grid.
    pub position_um: [Option<f64>; 3],
}

/// How the 2D panels frame their slice: the point at their centre and the zoom, shared by the
/// panels; none fits the slice to each panel. A framing of another axis than the slice's is
/// not used (a new axis opens fitted), nor written in a link.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct View2d {
    /// The slice's axis it frames.
    pub axis: Axis,
    /// The point at the panels' centre along the two axes of the picture (y and z on a slice
    /// across x), um.
    pub centre_um: [f64; 2],
    /// The zoom: um per point of the screen.
    pub um_per_point: f64,
}

/// The colour scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// Light.
    Light,
    /// Dark.
    Dark,
    /// Dark of a high contrast.
    Contrast,
}

/// How the rays through a volume make its picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Projection {
    /// The values along a ray laid over one another, each as opaque as it is large.
    #[default]
    Composite,
    /// The largest value along a ray.
    Maximum,
}

/// How the volume views draw: what is none is the store's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct VolumeSettings {
    /// Where in the colour range the opacity starts and where it is full, each a share of the
    /// range, the first below the second.
    pub opacity: Option<[f32; 2]>,
    /// The opacity of a voxel where it is full, above 0 and at most 1.
    pub density: Option<f32>,
    /// How the rays make the picture.
    pub projection: Projection,
    /// The rays' step in voxels, 0.25 to 2.
    pub step: Option<f32>,
    /// Whether the volume is drawn in full while the camera moves, rather than as fine as the
    /// frame budget allows.
    pub full_moving: bool,
}

/// What the panels share.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Shared {
    /// The time shown in s; none: the first output time.
    pub time: Option<f64>,
    /// The camera of the 3D views; none: the default view.
    pub camera: Option<CameraState>,
    /// The slice.
    pub slice: SliceState,
    /// How the 2D panels frame the slice.
    pub view2d: Option<View2d>,
    /// The pinned points in um, at most 8: each of 3 coordinates, or 2 of a 2D store's (a
    /// window drops those of the other dimension than its store's, and those off its mesh).
    pub pins: Vec<Vec<f64>>,
    /// The cut by the slice's plane in the 3D view.
    pub clip: bool,
    /// The part the cut keeps.
    pub side: Side,
    /// The opacity of the tissue, 0 to 1.
    pub tissue_opacity: f32,
    /// How the volume views draw.
    pub volume: VolumeSettings,
    /// The opacity of the vessels, 0 to 1.
    pub vessel_opacity: f32,
    /// The vessel trees shown, by letter; none: all of them.
    pub trees: Option<Vec<String>>,
    /// The whole trees, not cut by the grid's box.
    pub whole_trees: bool,
    /// Playback loops.
    #[serde(rename = "loop")]
    pub loop_: bool,
    /// Output times per second while playing.
    pub speed: f32,
    /// The GPU atlas of the bricks in MiB (none: the device's own, by its kind).
    pub budget_mib: Option<u32>,
    /// The colour scheme; none: the system's.
    pub theme: Option<Theme>,
    /// Playback starts by itself.
    pub autoplay: bool,
    /// Whether the geometry drawn over the store shows (`geometry.shown`).
    pub geometry_shown: bool,
    /// Whether the slide drawn under the store shows (`slide.shown`).
    pub slide_shown: bool,
    /// The slide's opacity, from 0 to 1 (`slide.opacity`).
    pub slide_opacity: f32,
    /// The data's opacity over a slide which shows, from 0 to 1 (`slide.data`): the slide
    /// shows through. Without a slide the data has its own opacity.
    pub data_over_slide: f32,
    /// Whether the data shows: the volume, the mesh or the raster of each panel
    /// (`data.shown`).
    pub data_shown: bool,
    /// Whether the bounds of the store show (`bounds.shown`).
    pub bounds_shown: bool,
    /// Whether the geometry's areas are filled (`geometry.areas`); none: where nothing is
    /// drawn under them (over data they are outlines alone, its colours read true).
    pub areas_filled: Option<bool>,
    /// The totals shown over time, by slot (`totals`; an empty name: a free slot); none:
    /// the store's first ones.
    pub totals: Option<Vec<String>>,
}

/// The opacity of the data over a slide before it is set ([`Shared::data_over_slide`]).
pub const DATA_OVER_SLIDE: f32 = 0.6;

/// The most pinned points.
pub const MAX_PINS: usize = 8;

impl Default for Shared {
    fn default() -> Self {
        Shared {
            time: None,
            camera: None,
            slice: SliceState::default(),
            view2d: None,
            pins: Vec::new(),
            clip: true,
            side: Side::Low,
            tissue_opacity: 1.0,
            volume: VolumeSettings::default(),
            vessel_opacity: 1.0,
            trees: None,
            whole_trees: false,
            loop_: true,
            speed: 2.0,
            budget_mib: None,
            theme: None,
            autoplay: false,
            geometry_shown: true,
            slide_shown: true,
            slide_opacity: 1.0,
            data_over_slide: DATA_OVER_SLIDE,
            data_shown: true,
            bounds_shown: true,
            areas_filled: None,
            totals: None,
        }
    }
}

/// What a document read from a query could not take, in a sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    /// The sentence.
    pub text: String,
}

impl Note {
    /// A note saying `text`.
    pub fn new(text: impl Into<String>) -> Note {
        Note { text: text.into() }
    }
}

impl Document {
    /// A document of one panel of the first variable of `source`, every setting the default.
    pub fn new(source: Option<Source>) -> Document {
        Document {
            view: ViewFormat::V1,
            source,
            geometry: None,
            slide: None,
            builder: None,
            run: BrowserRun::default(),
            panels: vec![Panel {
                variable: String::new(),
                settings: PanelSettings::default(),
            }],
            shared: Shared::default(),
        }
    }

    /// Name the panels' variables by the store's images: a field before a cell value of the
    /// same name (`cells:S`, the image `cells.S`) and both before a property (`flow:pressure`,
    /// `property:S`); a name the store has not leaves its panel out, and without a panel left
    /// the first image is shown. The names left out, in their order.
    pub fn resolve_vars(&mut self, images: &[ImageInfo]) -> Vec<String> {
        let resolve = |var: &str| resolve_var(var, images);
        let given = std::mem::take(&mut self.panels);
        let first = given
            .first()
            .map(|p| p.settings.clone())
            .unwrap_or_default();
        let mut left_out = Vec::new();
        let panels: Vec<Panel> = given
            .into_iter()
            .filter_map(|p| match resolve(&p.variable) {
                Some(variable) => Some(Panel {
                    variable,
                    settings: p.settings,
                }),
                None => {
                    left_out.push(p.variable);
                    None
                }
            })
            .collect();
        self.panels = panels;
        if self.panels.is_empty() {
            self.panels.push(Panel {
                variable: images.first().map(|i| i.name.clone()).unwrap_or_default(),
                settings: first,
            });
        }
        left_out
    }
}

/// The image a panel's variable `var` names among `images` (as [`Document::resolve_vars`] reads
/// it): none where the store has no such image; the first image for no name.
pub fn resolve_var(var: &str, images: &[ImageInfo]) -> Option<String> {
    let find = |name: &str, kinds: &[ImageKind]| {
        images
            .iter()
            .find(|i| i.name == name && kinds.contains(&i.kind))
            .map(|i| i.name.clone())
    };
    let timed = [
        ImageKind::Field,
        ImageKind::Observation,
        ImageKind::CellState,
    ];
    if var.is_empty() {
        return images.first().map(|i| i.name.clone());
    }
    if let Some(state) = var.strip_prefix("cells:") {
        return find(&format!("cells.{state}"), &[ImageKind::CellState]);
    }
    if let Some(name) = var
        .strip_prefix("flow:")
        .or_else(|| var.strip_prefix("property:"))
    {
        return find(name, &[ImageKind::Property]);
    }
    find(var, &[ImageKind::Field, ImageKind::Observation])
        .or_else(|| find(&format!("cells.{var}"), &[ImageKind::CellState]))
        .or_else(|| find(var, &[ImageKind::Property]))
        .or_else(|| find(var, &timed))
}

/// The output time of `times` (in order) nearest `t`: the earlier of two as near, the first or
/// the last outside them; none without times.
pub fn nearest_time(times: &[f64], t: f64) -> Option<usize> {
    let after = times.partition_point(|&v| v < t);
    match (after.checked_sub(1), times.get(after)) {
        (None, None) => None,
        (Some(before), None) => Some(before),
        (None, Some(_)) => Some(after),
        (Some(before), Some(&next)) => Some(if t - times[before] <= next - t {
            before
        } else {
            after
        }),
    }
}

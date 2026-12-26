//! A panel's flow: the Lines bar's pressure lines, flow arrows and flow lines, and the Vectors
//! overlay drawn in their place (voxstrata-viewer's voxel flow); with them the outlines of the
//! boundary tags on the slice. The presenter reads nothing: it asks the host for the planes and
//! lines it lacks ([`FlowWant`]), keeps what comes back ([`FlowData`]), and makes the lines and
//! arrows of each from it.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use voxstrata_data::TagKind;
use voxstrata_data::volume::BrickSource;
use voxstrata_pipeline::arrows::{self, ARROW_MIN_PX, ARROW_SPACING_UM, VectorSource};
use voxstrata_pipeline::contours::{lines_on_slice, pressure_levels, tag_outlines};
use voxstrata_pipeline::slice::{SliceValues, SliceValues3, flow_level};
use voxstrata_render::volume::VolumeGrid;
use voxstrata_render::{
    Arrow, Axis, Clip, Colormap, GlyphLayer, LayerKind, LineColour, LinesLayer, Scale, Segment,
};

use crate::format::{display_units, format_quantity};
use crate::present::{Look, TAG_COLOURS};
use crate::{PanelSettings, VectorOverlay};

/// What a store without velocities says where its flow is asked for.
pub const NO_VELOCITY: &str =
    "The store holds no velocity (a run before it was stored): no flow is drawn.";

/// What a store without pressure says where its pressure lines are asked for.
pub const NO_PRESSURE: &str = "The store holds no pressure: no pressure lines are drawn.";

/// Why a still velocity draws no flow.
pub const STILL: &str = "The fluid velocity is zero throughout the grid: no flow is drawn.";

/// Why a still velocity of a mesh draws no flow.
pub const STILL_MESH: &str = "The fluid velocity is zero throughout the mesh: no flow is drawn.";

/// The layers of a panel's flow, by their offset from its first: the pressure lines, the flow
/// lines and the arrows.
pub(crate) const PRESSURE_LAYER: u64 = 3;
pub(crate) const LINES_LAYER: u64 = 4;
pub(crate) const ARROWS_LAYER: u64 = 5;

/// The pressure lines: white over a soft dark halo (linear RGBA, CSS px).
const PRESSURE_CORE: ([f32; 4], f32) = ([1.0, 1.0, 1.0, 0.9], 1.25);
const PRESSURE_HALO: ([f32; 4], f32) = ([0.0, 0.0, 0.0, 0.45], 3.25);

/// The width of a flow line (CSS px).
const FLOW_LINE_PX: f32 = 1.25;

/// Where on magma the speeds start: its red, no dark line on the dark theme.
pub const SPEED_FROM: f32 = 0.4;

/// The planes and lines kept (the last few planes a slice was moved through).
const KEPT: usize = 64;

/// A tag's outline: its colour over a halo of the background (CSS px), a mesh's and a voxel
/// store's alike.
pub(crate) const OUTLINE_PX: f32 = 2.0;
pub(crate) const OUTLINE_HALO_PX: f32 = 4.0;

/// The outlines of the tags on a plane, by bit.
type Outlines = Arc<[Arc<[Segment]>]>;

/// The layer of tag `k`'s outline on a voxel slice, from a panel's first.
const TAG_OUTLINES: u64 = 32;

/// The tags of a store's voxels, and where its field ends: what their outlines are drawn from.
#[derive(Clone)]
pub struct TagImages {
    /// The image `tags`: bit `k` of a voxel the tag `kinds[k]`.
    pub tags: Arc<dyn BrickSource>,
    /// The image `domain`: 1 where the field has a value.
    pub domain: Arc<dyn BrickSource>,
    /// The tags, by bit: their names and kinds.
    pub kinds: Vec<(String, TagKind)>,
}

/// A vector field of a store: the velocity, or a substance's flux.
#[derive(Clone)]
pub struct VectorField {
    /// `velocity` or `flux.<id>`.
    pub key: String,
    /// `Fluid velocity` or `<id> flux`.
    pub label: String,
    /// Its units.
    pub units: String,
    /// Its components.
    pub source: VectorSource,
}

impl VectorField {
    /// The fluid velocity of `velocity_x`, `velocity_y` and `velocity_z`.
    pub fn velocity(source: VectorSource) -> VectorField {
        VectorField {
            key: "velocity".into(),
            label: "Fluid velocity".into(),
            units: source.x.units(),
            source,
        }
    }

    /// The flux of substance `id` (`flux.<id>.x` ...).
    pub fn flux(id: &str, source: VectorSource) -> VectorField {
        VectorField {
            key: format!("flux.{id}"),
            label: format!("{id} flux"),
            units: source.x.units(),
            source,
        }
    }

    /// The largest speed its components allow (one scale for all its times).
    pub fn bound(&self) -> f32 {
        self.source.bound()
    }
}

/// The flow images of a store.
#[derive(Clone, Default)]
pub struct FlowImages {
    /// The perfusion's pressure.
    pub pressure: Option<Arc<dyn BrickSource>>,
    /// The fluid velocity.
    pub velocity: Option<VectorField>,
    /// The substances' fluxes.
    pub fluxes: Vec<VectorField>,
    /// The tags and the domain, where the store has boundary tags.
    pub tags: Option<TagImages>,
}

impl FlowImages {
    /// Whether the variable `name` is of the perfusion: its pressure or a component of its
    /// velocity.
    pub fn is_perfusion(name: &str) -> bool {
        matches!(
            name,
            "pressure" | "velocity_x" | "velocity_y" | "velocity_z"
        )
    }

    /// Whether the image `name` is one drawn over a slice (to open for [`FlowImages::of`]).
    pub fn is_flow(name: &str) -> bool {
        matches!(name, "pressure" | "tags" | "domain")
            || name.starts_with("velocity_")
            || name.starts_with("flux.")
    }

    /// The flow images among `names`, opened by `open`: `pressure`, `velocity_x/y/z` and the
    /// fluxes `flux.<id>.x/y/z`, each vector of three components in the same units; `tags` and
    /// `domain` where one of the store's `tags` (by bit, with its kind) is a boundary's.
    pub fn of(
        names: &[String],
        tags: &[(String, TagKind)],
        open: impl Fn(&str) -> Option<Arc<dyn BrickSource>>,
    ) -> FlowImages {
        let has = |n: &str| names.iter().any(|m| m == n);
        let boundary = tags
            .iter()
            .any(|(_, k)| matches!(k, TagKind::BoundaryOutside | TagKind::BoundaryInside));
        let tags = (boundary && has("tags") && has("domain"))
            .then(|| {
                Some(TagImages {
                    tags: open("tags")?,
                    domain: open("domain")?,
                    kinds: tags.to_vec(),
                })
            })
            .flatten();
        let vector = |x: &str, y: &str, z: &str| {
            let [x, y, z] =
                [x, y, z].map(|n| names.iter().any(|m| m == n).then(|| open(n)).flatten());
            let (x, y, z) = (x?, y?, z?);
            (x.units() == y.units() && y.units() == z.units()).then_some(VectorSource { x, y, z })
        };
        let fluxes = names
            .iter()
            .filter_map(|n| n.strip_prefix("flux.")?.strip_suffix(".x"))
            .filter_map(|id| {
                vector(
                    &format!("flux.{id}.x"),
                    &format!("flux.{id}.y"),
                    &format!("flux.{id}.z"),
                )
                .map(|s| VectorField::flux(id, s))
            })
            .collect();
        FlowImages {
            pressure: names
                .iter()
                .any(|n| n == "pressure")
                .then(|| open("pressure"))
                .flatten(),
            velocity: vector("velocity_x", "velocity_y", "velocity_z").map(VectorField::velocity),
            fluxes,
            tags,
        }
    }

    /// The vector field `overlay` names.
    pub fn vectors(&self, overlay: &VectorOverlay) -> Option<&VectorField> {
        match overlay {
            VectorOverlay::Off => None,
            VectorOverlay::Velocity => self.velocity.as_ref(),
            VectorOverlay::Flux(id) => {
                let key = format!("flux.{id}");
                self.fluxes.iter().find(|f| f.key == key)
            }
        }
    }

    /// The vector overlays offered: Off, the velocity, each flux.
    pub fn overlays(&self) -> Vec<(VectorOverlay, String)> {
        let mut out = vec![(VectorOverlay::Off, "Off".to_owned())];
        if self.velocity.is_some() {
            out.push((VectorOverlay::Velocity, "Fluid velocity".to_owned()));
        }
        for f in &self.fluxes {
            let id = f.key.trim_start_matches("flux.");
            out.push((VectorOverlay::Flux(id.to_owned()), f.label.clone()));
        }
        out
    }

    /// Whether the velocity is zero throughout the grid.
    pub fn still(&self) -> bool {
        self.velocity.as_ref().is_some_and(|v| v.bound() == 0.0)
    }
}

/// A plane of an image: the image (`pressure`, or a vector field's key), the time index, the
/// level, the axis and the position (its bits).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PlaneKey {
    /// The image.
    pub image: String,
    /// The time index.
    pub time: u32,
    /// The level read.
    pub level: u8,
    /// The slice's axis.
    pub axis: Axis,
    /// The slice's position (um, its bits).
    pub position: u64,
}

impl PlaneKey {
    /// The slice's position (um).
    pub fn position_um(&self) -> f64 {
        f64::from_bits(self.position)
    }
}

/// What the presenter asks the host for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FlowWant {
    /// The pressure's values on a plane ([`voxstrata_pipeline::slice::read_slice`]).
    Pressure(PlaneKey),
    /// A vector field's on a plane ([`VectorSource::read_slice`]).
    Vectors(PlaneKey),
    /// The tags' and the domain's on a plane.
    Tags(PlaneKey),
    /// A vector field's lines from the seeds of a plane
    /// ([`voxstrata_pipeline::arrows::lines_from_slice`]); `in_plane`: on the plane (2D).
    Lines {
        /// The plane.
        plane: PlaneKey,
        /// Traced in the plane.
        in_plane: bool,
        /// The side of the plane the 3D view's clip keeps (none: no clip): the lines beyond it
        /// are not drawn.
        keep: Option<crate::Side>,
    },
}

/// What the host found for a [`FlowWant`].
#[derive(Clone, Debug)]
pub enum FlowData {
    /// The pressure on a plane.
    Pressure(Arc<SliceValues>),
    /// A vector field on a plane.
    Vectors(Arc<SliceValues3>),
    /// Flow lines, each segment valued by its speed.
    Lines(Arc<[Segment]>),
    /// The tags (their bits) and the domain on a plane.
    Tags {
        /// The tags.
        tags: Arc<SliceValues>,
        /// The domain.
        domain: Arc<SliceValues>,
    },
}

/// The legend of a panel's flow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowLegend {
    /// `Pressure lines every 50 Pa`.
    pub pressure: Option<String>,
    /// The arrows' scale, once they are made, in three lines: `Arrows full length from 759 µm/s`,
    /// `(95 % of the slice's are not faster);`, `faster ones are capped`.
    pub arrows: Option<String>,
    /// The speeds' colour bar: its title, its scale (magma from [`SPEED_FROM`]) and its notes.
    pub speed: Option<SpeedLegend>,
}

/// The colour bar of the speeds.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeedLegend {
    /// `Flow arrows`, `Flow lines`, a vector field's label.
    pub title: String,
    /// The speeds' scale.
    pub scale: Scale,
    /// Its units.
    pub units: String,
    /// What it says.
    pub notes: Vec<String>,
}

/// What a panel's flow is drawn on.
pub(crate) struct Plane {
    /// The slice's axis and position.
    pub axis: Axis,
    pub position: f32,
    /// The level whose voxels are about a pixel.
    pub ideal: u8,
    /// CSS pixels per um (the arrows' spacing), in 3D at what the camera looks at.
    pub px_per_um: f32,
    /// The 3D view; with it whether it is the cutaway, whose faces the pressure lines and the
    /// arrows lie on, and its clip.
    pub three_d: bool,
    pub cutaway: bool,
    pub clip: Option<Clip>,
    /// The side of the plane the 3D view's clip keeps (none: no clip).
    pub keep: Option<crate::Side>,
    /// The panel's time index of a timed image.
    pub time: u32,
}

/// The flow of the document's panels: the images, what the host found, what is made of it.
#[derive(Default)]
pub(crate) struct Flow {
    pub images: FlowImages,
    data: HashMap<FlowWant, FlowData>,
    order: VecDeque<FlowWant>,
    asked: HashSet<FlowWant>,
    wants: Vec<FlowWant>,
    contours: HashMap<PlaneKey, Arc<[Segment]>>,
    arrows: HashMap<(Vec<PlaneKey>, u64), arrows::Arrows>,
    /// The pressure lines on the faces each 3D panel showed last, with what they were made of.
    on_faces: HashMap<usize, (Vec<PlaneKey>, Arc<[Segment]>)>,
    /// The flow lines and the arrows each panel showed last.
    shown: ShownFlow,
    /// The outlines of the boundary tags on a plane, by bit, for the bits shown.
    outlines: HashMap<(PlaneKey, u32), Outlines>,
    pub legends: HashMap<usize, FlowLegend>,
}

impl Flow {
    pub fn set_images(&mut self, images: FlowImages) {
        *self = Flow {
            images,
            ..Flow::default()
        };
    }

    pub fn take_wants(&mut self) -> Vec<FlowWant> {
        std::mem::take(&mut self.wants)
    }

    pub fn set_data(&mut self, want: &FlowWant, data: FlowData) {
        if self.data.insert(want.clone(), data).is_none() {
            self.order.push_back(want.clone());
        }
        while self.order.len() > KEPT {
            if let Some(old) = self.order.pop_front() {
                self.data.remove(&old);
                self.asked.remove(&old);
            }
        }
        if self.contours.len() > KEPT {
            self.contours.clear();
        }
        if self.arrows.len() > KEPT {
            self.arrows.clear();
        }
        if self.outlines.len() > KEPT {
            self.outlines.clear();
        }
    }

    /// The data of `want`, asked for where there is none.
    fn get(&mut self, want: FlowWant) -> Option<FlowData> {
        if let Some(d) = self.data.get(&want) {
            return Some(d.clone());
        }
        if self.asked.insert(want.clone()) {
            self.wants.push(want);
        }
        None
    }

    /// The time index of `source` at the panel's time (a steady image has one).
    fn time_of(source: &dyn BrickSource, time: u32) -> u32 {
        time.min(source.times().saturating_sub(1))
    }

    /// The layers of panel `panel` with `settings` on `plane` (each with its offset from the
    /// panel's first layer), the notes it says, its legend; the tags' outlines in `look`'s
    /// colours.
    pub fn panel(
        &mut self,
        panel: usize,
        settings: &PanelSettings,
        plane: &Plane,
        look: &Look,
    ) -> (Vec<(u64, LayerKind)>, Vec<String>) {
        let mut layers = self.tag_layers(settings, plane, look);
        let images = self.images.clone();
        let chosen = images.vectors(&settings.vectors);
        let of = FlowOf {
            pressure: images
                .pressure
                .as_ref()
                .map(|p| (p.value_range().map(f64::from), p.units())),
            velocity: images
                .velocity
                .as_ref()
                .map(|v| (v.bound(), v.units.clone())),
            chosen: chosen.map(|f| (f.label.clone(), f.units.clone(), f.bound())),
            over: Over::Grid,
        };
        let plan = plan(settings, plane, &of);
        self.legends.insert(panel, plan.legend.clone());
        // the planes of the image `image` of `source` on each of `faces`, none finer than `finest`
        let keys = |image: &str, source: &dyn BrickSource, faces: &[(Axis, f32)], finest: u8| {
            faces
                .iter()
                .map(|&(axis, at)| PlaneKey {
                    image: image.to_owned(),
                    time: Flow::time_of(source, plane.time),
                    level: flow_level(&source.grid(), axis, plane.ideal.max(finest)),
                    axis,
                    position: f64::from(at).to_bits(),
                })
                .collect::<Vec<PlaneKey>>()
        };
        // the pressure lines: on the slice, or the faces of the 3D cutaway
        if let (Some(levels), Some(source)) = (&plan.pressure, images.pressure.clone()) {
            let finest = source.finest_level(Flow::time_of(source.as_ref(), plane.time));
            let faces = plane.faces(&source.grid());
            let mut read = Vec::new();
            for k in keys("pressure", source.as_ref(), &faces, finest) {
                if let Some(FlowData::Pressure(values)) = self.get(FlowWant::Pressure(k.clone())) {
                    self.contours.entry(k.clone()).or_insert_with(|| {
                        lines_on_slice(&values, levels)
                            .into_iter()
                            .map(|[a, b]| segment(a, b, Some(k.axis)))
                            .collect()
                    });
                    read.push(k);
                }
            }
            if !read.is_empty() {
                layers.push(pressure_layer(self.lines_on(panel, read, plane)));
            }
        }
        let Some(speed) = &plan.speed else {
            return (layers, plan.notes);
        };
        // the vectors chosen, in the place of the bar's flow
        let Some(field) = chosen.or(images.velocity.as_ref()) else {
            return (layers, plan.notes);
        };
        // none finer than its components hold at the time
        let finest = [&field.source.x, &field.source.y, &field.source.z]
            .iter()
            .map(|s| s.finest_level(Flow::time_of(s.as_ref(), plane.time)))
            .max()
            .unwrap_or(0);
        let x = field.source.x.clone();
        if speed.arrows {
            let faces = keys(&field.key, x.as_ref(), &plane.faces(&x.grid()), finest);
            // all of them asked for at once; drawn together, of one scale
            let read: Vec<Option<Arc<SliceValues3>>> = faces
                .iter()
                .map(|k| match self.get(FlowWant::Vectors(k.clone())) {
                    Some(FlowData::Vectors(values)) => Some(values),
                    _ => None,
                })
                .collect();
            if let Some(read) = read.into_iter().collect::<Option<Vec<_>>>() {
                let made = self
                    .arrows
                    .entry((faces, speed.spacing.to_bits()))
                    .or_insert_with(|| {
                        let read: Vec<&SliceValues3> = read.iter().map(Arc::as_ref).collect();
                        arrows::grid_on_faces(&read, plane.clip, speed.spacing)
                    })
                    .clone();
                let shown = self.shown.arrows(panel, &made.arrows, speed.cutoff);
                layers.push(arrows_layer(shown, speed));
                say_full(self.legends.get_mut(&panel), made.full, plane.three_d);
            }
        }
        if speed.lines {
            let slice = [(plane.axis, plane.position)];
            let want = FlowWant::Lines {
                plane: keys(&field.key, x.as_ref(), &slice, finest).remove(0),
                in_plane: !plane.three_d,
                keep: plane.keep,
            };
            if let Some(FlowData::Lines(segments)) = self.get(want) {
                let shown = self.shown.lines(panel, &segments, speed.cutoff);
                layers.push(lines_layer(shown, speed));
            }
        }
        (layers, plan.notes)
    }
}

impl Plane {
    /// The planes a panel draws the flow of a grid on: the slice; of the 3D cutaway the faces of
    /// the grid's box the clip leaves something of, and the face it cuts.
    fn faces(&self, grid: &VolumeGrid) -> Vec<(Axis, f32)> {
        if !self.three_d {
            return vec![(self.axis, self.position)];
        }
        if !self.cutaway {
            return Vec::new();
        }
        let (lo, hi) = grid.bounds();
        let mut faces = Vec::with_capacity(7);
        for axis in [Axis::X, Axis::Y, Axis::Z] {
            for at in [lo, hi] {
                let whole = self.clip.is_none_or(|c| axis != self.axis || c.keeps(at));
                if whole {
                    faces.push((axis, at[axis.index()]));
                }
            }
        }
        let cut = (self.axis, self.position);
        if self.clip.is_some() && !faces.contains(&cut) {
            faces.push(cut);
        }
        faces
    }
}

/// The parts of `segments` which `clip` keeps.
pub(crate) fn clipped(segments: &[Segment], clip: Clip) -> Vec<Segment> {
    let [x, y, z, c] = clip.half_space();
    let m = glam::Vec3::new(x, y, z);
    // (a line on the clip's own plane is kept whole)
    let past = |p: glam::Vec3| m.dot(p) - c;
    let room = 1e-5 * c.abs().max(1.0);
    segments
        .iter()
        .filter_map(|s| {
            let (a, b) = (past(s.a), past(s.b));
            if a <= room && b <= room {
                return Some(*s);
            }
            if a > room && b > room {
                return None;
            }
            let at = s.a + (s.b - s.a) * (a / (a - b));
            let mut part = *s;
            if a > b {
                part.a = at;
            } else {
                part.b = at;
            }
            Some(part)
        })
        .collect()
}

impl Flow {
    /// The pressure lines of the planes `of`, made before, as panel `panel` draws them: of a 3D
    /// view all of its faces', cut as the clip cuts them.
    fn lines_on(&mut self, panel: usize, of: Vec<PlaneKey>, plane: &Plane) -> Arc<[Segment]> {
        if let (false, [one]) = (plane.three_d, of.as_slice()) {
            return self.contours[one].clone();
        }
        // (the face cut is of the clip's place: the same planes are the same clip, but for its
        // side, which leaves other faces)
        if let Some((from, lines)) = self.on_faces.get(&panel)
            && *from == of
        {
            return lines.clone();
        }
        let mut lines = Vec::new();
        for k in &of {
            match plane.clip {
                Some(clip) if k.axis != plane.axis => {
                    lines.extend(clipped(&self.contours[k], clip));
                }
                _ => lines.extend_from_slice(&self.contours[k]),
            }
        }
        let lines: Arc<[Segment]> = lines.into();
        self.on_faces.insert(panel, (of, lines.clone()));
        lines
    }
}

/// The segments of `lines` on the side `keep` of the plane across `axis` at `at` (all of them
/// without a side): the flow lines a 3D view's clip keeps, as it keeps the tissue.
pub(crate) fn kept(
    lines: Vec<Segment>,
    axis: voxstrata_render::Axis,
    at: f32,
    keep: Option<crate::Side>,
) -> Vec<Segment> {
    let Some(keep) = keep else {
        return lines;
    };
    let k = axis.index();
    let on = |p: [f32; 3]| match keep {
        crate::Side::Low => p[k] <= at,
        crate::Side::High => p[k] >= at,
    };
    lines
        .into_iter()
        .filter(|s| on(s.a.to_array()) && on(s.b.to_array()))
        .collect()
}

/// What a store's flow offers a panel ([`crate::present::Presenter::flow_offer`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FlowOffer {
    /// The pressure lines.
    pub pressure: bool,
    /// The fluid velocity: the arrows and the flow lines.
    pub velocity: bool,
    /// Whether the velocity is zero throughout.
    pub still: bool,
    /// The vector overlays: Off, the velocity, each flux; with their labels.
    pub overlays: Vec<(VectorOverlay, String)>,
    /// Where the flow is.
    pub over: Over,
}

impl FlowOffer {
    /// Whether there is any flow to offer.
    pub fn any(&self) -> bool {
        self.pressure || self.velocity || self.overlays.len() > 1
    }

    /// The label of the vector overlay `overlay`, where it is one of those offered and not Off.
    pub fn label(&self, overlay: &VectorOverlay) -> Option<&str> {
        self.overlays
            .iter()
            .find(|(o, _)| o == overlay && *o != VectorOverlay::Off)
            .map(|(_, l)| l.as_str())
    }
}

/// Where a store's flow is: what its notes say it fills.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// The voxels of a grid.
    Grid,
    /// The cells of a mesh.
    Mesh,
}

impl Over {
    /// What the field fills, as a note names it.
    fn noun(self) -> &'static str {
        match self {
            Over::Grid => "grid",
            Over::Mesh => "mesh",
        }
    }

    /// Why a still velocity draws no flow.
    pub(crate) fn still(self) -> &'static str {
        match self {
            Over::Grid => STILL,
            Over::Mesh => STILL_MESH,
        }
    }
}

/// What a panel's flow is drawn from: the store's pressure and its speeds.
pub(crate) struct FlowOf {
    /// The pressure: the values it takes, its units (none: the store has none).
    pub pressure: Option<([f64; 2], String)>,
    /// The fluid velocity: its largest speed, its units (none: the store has none).
    pub velocity: Option<(f32, String)>,
    /// The vector field the panel chose in the place of the bar's flow: its label, its units
    /// and its largest speed.
    pub chosen: Option<(String, String, f32)>,
    /// Where it is.
    pub over: Over,
}

/// The speeds a panel's flow draws: its arrows and its lines, coloured on `scale`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SpeedPlan {
    /// The arrows on the slice.
    pub arrows: bool,
    /// The flow lines.
    pub lines: bool,
    /// The colours of the speeds.
    pub scale: Scale,
    /// The speed below which nothing is drawn.
    pub cutoff: f32,
    /// The arrows' opacity.
    pub opacity: f32,
    /// The arrows' spacing (um).
    pub spacing: f64,
}

/// What a panel's flow draws, what it says and its legend.
pub(crate) struct FlowPlan {
    /// The levels of the pressure lines; none: none drawn.
    pub pressure: Option<Vec<f64>>,
    /// The speeds; none: none drawn.
    pub speed: Option<SpeedPlan>,
    /// The notes of the panel.
    pub notes: Vec<String>,
    /// Its legend.
    pub legend: FlowLegend,
}

/// What a panel of `settings` on `plane` draws of the flow `of`, alike for voxels and meshes:
/// the pressure lines on the slice or the faces of the 3D cutaway; the vectors chosen (arrows
/// in 2D, lines in 3D) or the bar's flow (its arrows on the slice or the faces, its lines); the
/// notes of what is not there; the legend.
pub(crate) fn plan(settings: &PanelSettings, plane: &Plane, of: &FlowOf) -> FlowPlan {
    let mut out = FlowPlan {
        pressure: None,
        speed: None,
        notes: Vec::new(),
        legend: FlowLegend::default(),
    };
    if settings.pressure_lines {
        match &of.pressure {
            None => out.notes.push(NO_PRESSURE.to_owned()),
            Some(([lo, hi], units)) if !plane.three_d || plane.cutaway => {
                let (step, levels) = pressure_levels(*lo, *hi);
                if !levels.is_empty() {
                    out.legend.pressure = Some(format!(
                        "Pressure lines every {}",
                        format_quantity(step, units, step_digits(step))
                    ));
                    out.pressure = Some(levels);
                }
            }
            Some(_) => {}
        }
    }
    let (arrows_on, lines_on, range, cutoff, title, units, opacity) = match &of.chosen {
        Some((label, units, peak)) => {
            let peak = *peak;
            if peak == 0.0 {
                out.notes.push(format!(
                    "{label} is zero throughout the {} (0 {}).",
                    of.over.noun(),
                    display_units(units)
                ));
                return out;
            }
            let floor = peak * 1e-3;
            (
                !plane.three_d,
                plane.three_d,
                [floor, peak],
                floor,
                label.clone(),
                units.clone(),
                1.0,
            )
        }
        None => {
            let wanted = settings.arrows || settings.flow_lines;
            match &of.velocity {
                _ if !wanted => return out,
                None => {
                    out.notes.push(NO_VELOCITY.to_owned());
                    return out;
                }
                Some((peak, _)) if *peak == 0.0 => {
                    out.notes.push(of.over.still().to_owned());
                    return out;
                }
                Some((peak, units)) => {
                    let arrows_on = settings.arrows && (!plane.three_d || plane.cutaway);
                    if !arrows_on && !settings.flow_lines {
                        return out;
                    }
                    let title = match (arrows_on, settings.flow_lines) {
                        (true, true) => "Flow lines and arrows",
                        (true, false) => "Flow arrows",
                        _ => "Flow lines",
                    };
                    (
                        arrows_on,
                        settings.flow_lines,
                        [peak * 1e-3, *peak],
                        0.0,
                        title.to_owned(),
                        units.clone(),
                        settings.arrows_opacity.clamp(0.0, 1.0),
                    )
                }
            }
        }
    };
    let scale = Scale::Log {
        lo: range[0],
        hi: range[1],
    };
    let spacing = arrows::spacing(plane.px_per_um, ARROW_SPACING_UM, ARROW_MIN_PX);
    let mut notes = vec!["Colour log of the speed".to_owned()];
    if arrows_on {
        notes.push(arrows_note(spacing, plane.three_d));
    }
    out.legend.speed = Some(SpeedLegend {
        title,
        scale,
        units,
        notes,
    });
    out.speed = Some(SpeedPlan {
        arrows: arrows_on,
        lines: lines_on,
        scale,
        cutoff,
        opacity,
        spacing,
    });
    out
}

/// Of a piece made, what a panel shows: all of it, or (an overlay's) the part as fast as the
/// overlay's floor. The part is kept by the very piece it was taken from and the floor, so that
/// a frame which changed neither does no work.
struct Filtered<T> {
    from: Arc<[T]>,
    floor: u32,
    shown: Arc<[T]>,
}

/// Lines, each cut by a clip or whole.
type Parts = Vec<(Arc<[Segment]>, Option<Clip>)>;

/// The flow lines and the arrows each panel showed last ([`Filtered`]).
#[derive(Default)]
pub(crate) struct ShownFlow {
    /// The pressure lines of a panel of several geometries, with what they were taken from.
    pressure: HashMap<usize, (Parts, Arc<[Segment]>)>,
    lines: HashMap<usize, Filtered<Segment>>,
    arrows: HashMap<usize, Filtered<Arrow>>,
}

impl ShownFlow {
    /// The lines `parts` of panel `panel` as one, each as its clip leaves it.
    pub(crate) fn pressure(&mut self, panel: usize, parts: Parts) -> Arc<[Segment]> {
        if let [(lines, None)] = parts.as_slice() {
            return lines.clone();
        }
        if let Some((from, lines)) = self.pressure.get(&panel)
            && from.len() == parts.len()
            && from
                .iter()
                .zip(&parts)
                .all(|(a, b)| Arc::ptr_eq(&a.0, &b.0) && a.1 == b.1)
        {
            return lines.clone();
        }
        let lines: Arc<[Segment]> = parts
            .iter()
            .flat_map(|(lines, clip)| match clip {
                Some(clip) => clipped(lines, *clip),
                None => lines.to_vec(),
            })
            .collect();
        self.pressure.insert(panel, (parts, lines.clone()));
        lines
    }

    /// The flow lines `made` of panel `panel` as fast as `floor` (all of them at 0).
    pub(crate) fn lines(
        &mut self,
        panel: usize,
        made: &Arc<[Segment]>,
        floor: f32,
    ) -> Arc<[Segment]> {
        filtered(&mut self.lines, panel, made, floor, |s| s.value)
    }

    /// The arrows `made` of panel `panel` as fast as `floor` (all of them at 0).
    pub(crate) fn arrows(&mut self, panel: usize, made: &Arc<[Arrow]>, floor: f32) -> Arc<[Arrow]> {
        filtered(&mut self.arrows, panel, made, floor, |a| a.speed)
    }
}

/// The part of `made` panel `panel` shows, as fast as `floor` by `speed`: as `kept` holds it
/// where neither changed.
fn filtered<T: Copy>(
    kept: &mut HashMap<usize, Filtered<T>>,
    panel: usize,
    made: &Arc<[T]>,
    floor: f32,
    speed: impl Fn(&T) -> f32,
) -> Arc<[T]> {
    if floor <= 0.0 {
        kept.remove(&panel);
        return made.clone();
    }
    if let Some(f) = kept.get(&panel)
        && Arc::ptr_eq(&f.from, made)
        && f.floor == floor.to_bits()
    {
        return f.shown.clone();
    }
    let shown: Arc<[T]> = made.iter().filter(|x| speed(x) >= floor).copied().collect();
    kept.insert(
        panel,
        Filtered {
            from: made.clone(),
            floor: floor.to_bits(),
            shown: shown.clone(),
        },
    );
    shown
}

/// What the speeds' bar says of the arrows `spacing` um apart, on the slice or the faces of a
/// 3D view (`three_d`).
fn arrows_note(spacing: f64, three_d: bool) -> String {
    let (on, plane) = if three_d {
        ("the faces", "their planes")
    } else {
        ("the slice", "its plane")
    };
    format!(
        "Arrows one every {} on {on}; their length grows with the log of the speed in {plane}",
        format_quantity(spacing, "um", 2)
    )
}

/// Say in `legend` the speed `full` (in its speeds' units) from which the arrows of the slice (or
/// of the faces of a 3D view, `three_d`) are full length; nothing where there is no arrow
/// (`full` 0).
pub(crate) fn say_full(legend: Option<&mut FlowLegend>, full: f32, three_d: bool) {
    let Some(legend) = legend else {
        return;
    };
    legend.arrows = match &legend.speed {
        Some(speed) if full > 0.0 => Some(format!(
            "Arrows full length from {}\n({:.0}\u{a0}% of the {} are not faster);\nfaster ones \
             are capped",
            format_quantity(f64::from(full), &speed.units, 3),
            100.0 * arrows::FULL_PERCENTILE,
            if three_d { "faces'" } else { "slice's" }
        )),
        _ => None,
    };
}

/// A segment of a line of no value (not NaN: a scene compares equal to the last), on a plane across
/// `axis` (none: on no plane).
pub(crate) fn segment(a: [f32; 3], b: [f32; 3], axis: Option<voxstrata_render::Axis>) -> Segment {
    Segment {
        a: a.into(),
        b: b.into(),
        value: 0.0,
        normal: axis.map_or(glam::Vec3::ZERO, |axis| glam::Vec3::AXES[axis.index()]),
    }
}

/// The pressure lines of `segments`: white over a soft dark halo.
pub(crate) fn pressure_layer(segments: Arc<[Segment]>) -> (u64, LayerKind) {
    (
        PRESSURE_LAYER,
        LayerKind::Lines(LinesLayer {
            segments,
            colour: LineColour::Fixed(PRESSURE_CORE.0),
            width_px: PRESSURE_CORE.1,
            halo: Some(PRESSURE_HALO),
            opacity: 1.0,
            on_top: false,
        }),
    )
}

/// The arrows `arrows`, coloured by their speeds as `speed` says.
pub(crate) fn arrows_layer(arrows: Arc<[Arrow]>, speed: &SpeedPlan) -> (u64, LayerKind) {
    (
        ARROWS_LAYER,
        LayerKind::Glyphs(GlyphLayer {
            arrows,
            scale: speed.scale,
            colormap: Colormap::Magma,
            from: SPEED_FROM,
            opacity: speed.opacity,
        }),
    )
}

/// The flow lines `segments` (each valued by its speed; [`ShownFlow::lines`] leaves out those
/// slower than the overlay's floor).
pub(crate) fn lines_layer(segments: Arc<[Segment]>, speed: &SpeedPlan) -> (u64, LayerKind) {
    (
        LINES_LAYER,
        LayerKind::Lines(LinesLayer {
            segments,
            colour: LineColour::Value {
                scale: speed.scale,
                colormap: Colormap::Magma,
                from: SPEED_FROM,
            },
            width_px: FLOW_LINE_PX,
            halo: None,
            opacity: 1.0,
            on_top: false,
        }),
    )
}

impl Flow {
    /// The outlines of the boundary tags shown (those `settings` name, else all) on the slice of
    /// `plane`, or on the cut face of the 3D cutaway: a layer each, from [`TAG_OUTLINES`] on.
    fn tag_layers(
        &mut self,
        settings: &PanelSettings,
        plane: &Plane,
        look: &Look,
    ) -> Vec<(u64, LayerKind)> {
        let Some(images) = self.images.tags.clone() else {
            return Vec::new();
        };
        if plane.three_d && !(plane.cutaway && plane.clip.is_some()) {
            return Vec::new();
        }
        let shown = (0..images.kinds.len().min(TAG_COLOURS))
            .filter(|&k| {
                let (name, kind) = &images.kinds[k];
                matches!(kind, TagKind::BoundaryOutside | TagKind::BoundaryInside)
                    && settings.tags.as_ref().is_none_or(|n| n.contains(name))
            })
            .fold(0u32, |m, k| m | 1 << k);
        if shown == 0 {
            return Vec::new();
        }
        let finest = images.tags.finest_level(0);
        let level = flow_level(&images.tags.grid(), plane.axis, plane.ideal.max(finest));
        let k = PlaneKey {
            image: "tags".to_owned(),
            time: 0,
            level,
            axis: plane.axis,
            position: f64::from(plane.position).to_bits(),
        };
        let Some(FlowData::Tags { tags, domain }) = self.get(FlowWant::Tags(k.clone())) else {
            return Vec::new();
        };
        let kinds: Vec<TagKind> = images.kinds.iter().map(|t| t.1).collect();
        let outlines = self
            .outlines
            .entry((k, shown))
            .or_insert_with(|| {
                tag_outlines(&tags, &domain, &kinds, shown)
                    .into_iter()
                    .map(|segments| {
                        segments
                            .into_iter()
                            .map(|[a, b]| segment(a, b, Some(plane.axis)))
                            .collect()
                    })
                    .collect()
            })
            .clone();
        outlines
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.is_empty())
            .map(|(k, segments)| {
                (
                    TAG_OUTLINES + k as u64,
                    LayerKind::Lines(LinesLayer {
                        segments: segments.clone(),
                        colour: LineColour::Fixed(look.tags[k % TAG_COLOURS]),
                        width_px: OUTLINE_PX,
                        halo: Some((look.background, OUTLINE_HALO_PX)),
                        opacity: 1.0,
                        on_top: false,
                    }),
                )
            })
            .collect()
    }
}

/// The digits a step of 2.5 needs (2), else 1 (voxstrata-viewer's legend).
fn step_digits(step: f64) -> usize {
    let lead = step / 10f64.powf(step.abs().log10().floor());
    if (lead - lead.round()).abs() > 1e-9 {
        2
    } else {
        1
    }
}

/// Read `want` from `images`: what a host hands the presenter for it ([`FlowData`]).
pub async fn read_flow(images: &FlowImages, want: &FlowWant) -> Result<FlowData, String> {
    use voxstrata_pipeline::arrows::{FLOW_SEEDS, FLOW_STEPS, lines_from_slice, seeds};
    use voxstrata_pipeline::slice::read_slice;
    let field = |key: &str| {
        std::iter::once(images.velocity.as_ref())
            .flatten()
            .chain(&images.fluxes)
            .find(|f| f.key == key)
            .ok_or_else(|| format!("the store has no {key}"))
    };
    match want {
        FlowWant::Pressure(k) => {
            let source = images
                .pressure
                .as_ref()
                .ok_or("the store has no pressure")?;
            let values = read_slice(source.as_ref(), k.time, k.level, k.axis, k.position_um())
                .await
                .map_err(|e| e.to_string())?;
            Ok(FlowData::Pressure(Arc::new(values)))
        }
        FlowWant::Vectors(k) => {
            let values = field(&k.image)?
                .source
                .read_slice(k.time, k.level, k.axis, k.position_um())
                .await
                .map_err(|e| e.to_string())?;
            Ok(FlowData::Vectors(Arc::new(values)))
        }
        FlowWant::Lines {
            plane,
            in_plane,
            keep,
        } => {
            let source = &field(&plane.image)?.source;
            let grid = source.x.grid();
            let from = seeds(&grid, plane.axis, plane.position_um() as f32, FLOW_SEEDS);
            let lines = lines_from_slice(
                source,
                plane.time,
                plane.level,
                &from,
                FLOW_STEPS,
                in_plane.then_some(plane.axis),
            )
            .await
            .map_err(|e| e.to_string())?;
            let lines = kept(lines, plane.axis, plane.position_um() as f32, *keep);
            Ok(FlowData::Lines(Arc::from(lines)))
        }
        FlowWant::Tags(k) => {
            let images = images.tags.as_ref().ok_or("the store has no tags")?;
            let read = |source: &Arc<dyn BrickSource>| {
                let source = source.clone();
                async move {
                    read_slice(source.as_ref(), 0, k.level, k.axis, k.position_um())
                        .await
                        .map(Arc::new)
                        .map_err(|e| e.to_string())
                }
            };
            Ok(FlowData::Tags {
                tags: read(&images.tags).await?,
                domain: read(&images.domain).await?,
            })
        }
    }
}

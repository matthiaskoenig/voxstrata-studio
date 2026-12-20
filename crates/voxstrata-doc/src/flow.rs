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
use voxstrata_render::{
    Arrow, Axis, Colormap, GlyphLayer, LayerKind, LineColour, LinesLayer, Scale, Segment,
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

/// Why the 3D view draws no arrows.
pub const ARROWS_IN_2D: &str = "A voxel store draws its arrows on the 2D slice";

/// The pressure lines: white over a soft dark halo (linear RGBA, CSS px).
const PRESSURE_CORE: ([f32; 4], f32) = ([1.0, 1.0, 1.0, 0.9], 1.25);
const PRESSURE_HALO: ([f32; 4], f32) = ([0.0, 0.0, 0.0, 0.45], 3.25);

/// The width of a flow line (CSS px).
const FLOW_LINE_PX: f32 = 1.25;

/// Where on magma the speeds start: its red, no dark line on the dark theme.
pub const SPEED_FROM: f32 = 0.4;

/// The planes and lines kept (the last few planes a slice was moved through).
const KEPT: usize = 24;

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
    /// CSS pixels per um (the arrows' spacing).
    pub px_per_um: f32,
    /// The 3D view; with it, the clip (the pressure lines lie on its cut face).
    pub three_d: bool,
    pub cut: bool,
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
    arrows: HashMap<(PlaneKey, u64), Arc<[Arrow]>>,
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
        let mut notes = Vec::new();
        let mut legend = FlowLegend::default();
        let key = |image: &str, source: &dyn BrickSource, level: u8| PlaneKey {
            image: image.to_owned(),
            time: Flow::time_of(source, plane.time),
            level,
            axis: plane.axis,
            position: f64::from(plane.position).to_bits(),
        };
        // the pressure lines: on the slice, or the cut face of the 3D cutaway
        if settings.pressure_lines {
            match self.images.pressure.clone() {
                None => notes.push(NO_PRESSURE.to_owned()),
                Some(source) if !plane.three_d || plane.cut => {
                    let [lo, hi] = source.value_range().map(f64::from);
                    let (step, levels) = pressure_levels(lo, hi);
                    if !levels.is_empty() {
                        let finest =
                            source.finest_level(Flow::time_of(source.as_ref(), plane.time));
                        let level = flow_level(&source.grid(), plane.axis, plane.ideal.max(finest));
                        let k = key("pressure", source.as_ref(), level);
                        if let Some(FlowData::Pressure(values)) =
                            self.get(FlowWant::Pressure(k.clone()))
                        {
                            let segments = self
                                .contours
                                .entry(k)
                                .or_insert_with(|| {
                                    lines_on_slice(&values, &levels)
                                        .into_iter()
                                        .map(|[a, b]| Segment {
                                            a: a.into(),
                                            b: b.into(),
                                            // not NaN: a scene compares equal to the last
                                            value: 0.0,
                                        })
                                        .collect()
                                })
                                .clone();
                            layers.push((
                                3,
                                LayerKind::Lines(LinesLayer {
                                    segments,
                                    colour: LineColour::Fixed(PRESSURE_CORE.0),
                                    width_px: PRESSURE_CORE.1,
                                    halo: Some(PRESSURE_HALO),
                                    opacity: 1.0,
                                }),
                            ));
                        }
                        legend.pressure = Some(format!(
                            "Pressure lines every {}",
                            format_quantity(step, &source.units(), step_digits(step))
                        ));
                    }
                }
                Some(_) => {}
            }
        }
        // the vectors chosen, in the place of the bar's flow
        let chosen = self.images.vectors(&settings.vectors).cloned();
        let (field, arrows_on, lines_on, range, cutoff, title) = match &chosen {
            Some(field) => {
                let peak = field.bound();
                let floor = peak * 1e-3;
                if peak == 0.0 {
                    notes.push(format!(
                        "{} is zero throughout the grid (0 {}).",
                        field.label,
                        display_units(&field.units)
                    ));
                    self.legends.insert(panel, legend);
                    return (layers, notes);
                }
                (
                    field.clone(),
                    !plane.three_d,
                    plane.three_d,
                    [floor, peak],
                    floor,
                    field.label.clone(),
                )
            }
            None => {
                let wanted = settings.arrows || settings.flow_lines;
                match self.images.velocity.clone() {
                    None if wanted => {
                        notes.push(NO_VELOCITY.to_owned());
                        self.legends.insert(panel, legend);
                        return (layers, notes);
                    }
                    Some(_) if wanted && self.images.still() => {
                        notes.push(STILL.to_owned());
                        self.legends.insert(panel, legend);
                        return (layers, notes);
                    }
                    Some(v) if wanted => {
                        let hi = v.bound();
                        let arrows_on = settings.arrows && !plane.three_d;
                        let title = match (arrows_on, settings.flow_lines) {
                            (true, true) => "Flow lines and arrows",
                            (true, false) => "Flow arrows",
                            _ => "Flow lines",
                        };
                        (
                            v,
                            arrows_on,
                            settings.flow_lines,
                            [hi * 1e-3, hi],
                            0.0,
                            title.to_owned(),
                        )
                    }
                    _ => {
                        self.legends.insert(panel, legend);
                        return (layers, notes);
                    }
                }
            }
        };
        let scale = Scale::Log {
            lo: range[0],
            hi: range[1],
        };
        // none finer than its components hold at the time
        let finest = [&field.source.x, &field.source.y, &field.source.z]
            .iter()
            .map(|s| s.finest_level(Flow::time_of(s.as_ref(), plane.time)))
            .max()
            .unwrap_or(0);
        let level = flow_level(&field.source.x.grid(), plane.axis, plane.ideal.max(finest));
        let k = key(&field.key, field.source.x.as_ref(), level);
        let mut speed_notes = vec!["Colour log of the speed".to_owned()];
        if arrows_on {
            let spacing = arrows::spacing(plane.px_per_um, ARROW_SPACING_UM, ARROW_MIN_PX);
            if let Some(FlowData::Vectors(values)) = self.get(FlowWant::Vectors(k.clone())) {
                let shown = self
                    .arrows
                    .entry((k.clone(), spacing.to_bits()))
                    .or_insert_with(|| {
                        arrows::grid(
                            &values,
                            range[1],
                            ARROW_SPACING_UM,
                            plane.px_per_um,
                            ARROW_MIN_PX,
                        )
                        .into_iter()
                        .filter(|a| a.speed >= cutoff)
                        .collect()
                    })
                    .clone();
                layers.push((
                    5,
                    LayerKind::Glyphs(GlyphLayer {
                        arrows: shown,
                        scale,
                        colormap: Colormap::Magma,
                        from: SPEED_FROM,
                        opacity: if chosen.is_some() {
                            1.0
                        } else {
                            settings.arrows_opacity.clamp(0.0, 1.0)
                        },
                        normal: {
                            let mut n = glam::Vec3::ZERO;
                            n[plane.axis.index()] = 1.0;
                            n
                        },
                    }),
                ));
            }
            speed_notes.push(format!(
                "Arrows one every {} on the slice: their length log of the speed in its plane",
                format_quantity(spacing, "um", 2)
            ));
        }
        if lines_on {
            let want = FlowWant::Lines {
                plane: k,
                in_plane: !plane.three_d,
            };
            if let Some(FlowData::Lines(segments)) = self.get(want) {
                let segments: Arc<[Segment]> = if cutoff > 0.0 {
                    segments
                        .iter()
                        .filter(|s| s.value >= cutoff)
                        .copied()
                        .collect()
                } else {
                    segments
                };
                layers.push((
                    4,
                    LayerKind::Lines(LinesLayer {
                        segments,
                        colour: LineColour::Value {
                            scale,
                            colormap: Colormap::Magma,
                            from: SPEED_FROM,
                        },
                        width_px: FLOW_LINE_PX,
                        halo: None,
                        opacity: 1.0,
                    }),
                ));
            }
        }
        legend.speed = Some(SpeedLegend {
            title,
            scale,
            units: field.units.clone(),
            notes: speed_notes,
        });
        self.legends.insert(panel, legend);
        (layers, notes)
    }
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
        if plane.three_d && !plane.cut {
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
                            .map(|[a, b]| Segment {
                                a: a.into(),
                                b: b.into(),
                                value: 0.0,
                            })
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
        FlowWant::Lines { plane, in_plane } => {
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

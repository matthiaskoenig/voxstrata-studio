//! What a panel draws of a geometry store (`geometry/1`), on its own or over a result in the same
//! um frame: the vessel graphs as tubes or lines, the point sets as spheres coloured by their
//! labels, the polygon sets' areas filled in their tags' colours with their outlines, and their
//! chains as lines. The host uploads the pieces ([`GeometryShown`] says under which ids); the
//! rasters are variables of their own, drawn as any field's slice.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_render::{
    BoxLayer, Camera, Clip, EdgeStyle, FemId, FemLayer, Layer, LayerId, LayerKind, LineColour,
    LinesLayer, PointColour, PointsId, PointsLayer, Scale, Segment, TubesId,
};

use super::{
    LAYERS, PanelNote, Presenter, TubesShown, VesselTrees, ViewPort, orbit_box, render_axis,
    tree_colour, tubes_layer, tubes_not_drawn,
};
use crate::{Axis, Document, Side, ViewKind};

/// The renderer's id of the tubes of a geometry store's graphs, apart from a store's own.
pub const GEOMETRY_TUBES: TubesId = 1 << 42;
/// The first renderer id of a geometry store's point sets.
pub const FIRST_GEOMETRY_POINTS: PointsId = 1 << 42;
/// The first renderer id of the areas of a geometry store's polygon sets, apart from a mesh's
/// surfaces.
pub const FIRST_GEOMETRY_FEM: FemId = 1 << 42;

/// The layers of a panel's geometry, by their offset from the panel's first: the bounds (of a
/// panel showing only the geometry), the tubes, the point sets, the areas' fills and their
/// outlines (one per tag of each set) and the chains (one per tag of each set).
const BOUNDS: LayerId = 1;
const TUBES: LayerId = 64;
const POINTS: LayerId = 65;
const AREAS: LayerId = 72;
const OUTLINES: LayerId = 88;
const CHAINS: LayerId = 104;
/// The most point sets, areas' tags and chains' tags drawn.
const MAX_POINT_SETS: usize = (AREAS - POINTS) as usize;
const MAX_AREA_LAYERS: usize = (OUTLINES - AREAS) as usize;
const MAX_CHAIN_LAYERS: usize = (LAYERS - CHAINS) as usize;

/// Whether layer `id` is one of a panel's geometry (drawn over the data, shown with it hidden).
pub fn is_geometry_layer(id: LayerId) -> bool {
    id > 0 && (id - 1) % LAYERS >= TUBES
}

/// Whether layer `id` is the fill of a geometry's areas (shown and hidden on its own).
pub fn is_area_fill_layer(id: LayerId) -> bool {
    id > 0 && (AREAS..OUTLINES).contains(&((id - 1) % LAYERS))
}

/// The radius of a point on the screen, points (logical pixels: as large on a high-density
/// screen).
pub const POINT_RADIUS_PX: f32 = 5.0;
/// The opacity of the areas' fill where the panel shows only the geometry.
pub const AREA_OPACITY: f32 = 0.35;
/// The opacity of the areas' fill over a raster or a result, where it is asked for (over data
/// the areas are outlines alone by default): the values under them read through.
pub const AREA_OVER_DATA: f32 = 0.15;

/// The opacity of the areas' fill, `over_data` (a raster or a result drawn under it) or not.
pub fn area_opacity(over_data: bool) -> f32 {
    if over_data {
        AREA_OVER_DATA
    } else {
        AREA_OPACITY
    }
}
/// The width of the chains, px, over a halo of that colour and width.
const CHAIN_PX: f32 = 1.5;
const CHAIN_HALO: ([f32; 4], f32) = ([0.0, 0.0, 0.0, 0.45], 3.5);

/// A point set of a geometry store as the host uploaded it.
#[derive(Clone, Debug, PartialEq)]
pub struct PointsShown {
    /// The renderer's id of its points.
    pub id: PointsId,
    /// Its name (`trees.terminals`).
    pub name: String,
    /// The names of its labels (the label of a point indexes them; none: no labels).
    pub labels: Vec<String>,
}

/// The areas of one tag of a polygon set, as the host uploaded them.
#[derive(Clone, Debug, PartialEq)]
pub struct AreasShown {
    /// The tag.
    pub tag: String,
    /// The renderer's id of their triangles.
    pub fem: FemId,
    /// Their rings, on z = 0.
    pub outline: Arc<[Segment]>,
    /// Whether the renderer did not take their triangles (they are not filled).
    pub refused: bool,
}

/// The chains of one tag of a polygon set.
#[derive(Clone, Debug, PartialEq)]
pub struct ChainsShown {
    /// The tag.
    pub tag: String,
    /// Their segments, on z = 0.
    pub segments: Arc<[Segment]>,
}

/// A polygon set of a geometry store as the host uploaded it.
#[derive(Clone, Debug, PartialEq)]
pub struct PolygonsShown {
    /// Its name.
    pub name: String,
    /// Its areas by tag, in the order of the tags.
    pub areas: Vec<AreasShown>,
    /// Its chains by tag, in the order of the tags.
    pub chains: Vec<ChainsShown>,
}

/// A geometry store as the host uploaded it: what the panels draw of it.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometryShown {
    /// Its name.
    pub name: String,
    /// The box of everything in it, um.
    pub bounds: (Vec3, Vec3),
    /// Whether it is of a 3D model.
    pub three_d: bool,
    /// The trees of its graphs, uploaded as [`GEOMETRY_TUBES`] (none: it has no graphs).
    pub trees: Option<VesselTrees>,
    /// Its point sets.
    pub points: Vec<PointsShown>,
    /// Its polygon sets.
    pub polygons: Vec<PolygonsShown>,
}

/// The pieces of a geometry store as a renderer takes them, with what the panels draw of
/// them: what a window puts on its stage, and voxstrata-batch on its renderer for an export.
#[derive(Clone, Debug)]
pub struct GeometryPieces {
    /// What the panels draw of it.
    pub shown: GeometryShown,
    /// The tubes of its graphs ([`GEOMETRY_TUBES`]; their trees those of `shown`).
    pub tubes: Vec<voxstrata_render::Tube>,
    /// Its point sets.
    pub points: Vec<(PointsId, Vec<voxstrata_render::Point>)>,
    /// Its areas by polygon set and tag: their triangles and the number of their cells (drawn
    /// without values, each in its tag's colour).
    pub fems: Vec<(FemId, voxstrata_render::FemGeometry, usize)>,
}

/// What an entry of a key marks: a point, an area or a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyMark {
    /// A point of a point set.
    Point,
    /// An area of a polygon set.
    Area,
    /// A chain of a polygon set.
    Line,
}

/// An entry of a key of the legend: a name, its colour (sRGB) and what it marks.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyEntry {
    /// What the colour stands for.
    pub name: String,
    /// The colour, sRGB.
    pub colour: [u8; 3],
    /// What it marks.
    pub mark: KeyMark,
}

/// A key of a geometry's set: what the colours of its points, areas and chains stand for.
#[derive(Clone, Debug, PartialEq)]
pub struct SetKey {
    /// The set's name.
    pub name: String,
    /// Its labels or tags and their colours.
    pub entries: Vec<KeyEntry>,
}

/// Linear `c` as sRGB.
fn srgb(c: [f32; 4]) -> [u8; 3] {
    std::array::from_fn(|k| {
        let l = c[k].clamp(0.0, 1.0);
        let s = if l <= 0.003_130_8 {
            12.92 * l
        } else {
            1.055 * l.powf(1.0 / 2.4) - 0.055
        };
        (s * 255.0).round() as u8
    })
}

/// sRGB `c` as linear RGBA.
fn linear(c: [u8; 3]) -> [f32; 4] {
    super::linear(u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]))
}

/// Whether every one of `labels` is the letter of a tree (their colours then the trees').
fn tree_letters(labels: &[String]) -> bool {
    !labels.is_empty()
        && labels
            .iter()
            .all(|l| matches!(l.as_str(), "A" | "P" | "V" | "B"))
}

impl Presenter {
    /// Show the geometry store `shown` (none: forget it): on its own, or over the store's data.
    pub fn set_geometry(&mut self, shown: Option<GeometryShown>) {
        self.geometry = shown;
    }

    /// The geometry store shown.
    pub fn geometry(&self) -> Option<&GeometryShown> {
        self.geometry.as_ref()
    }

    /// The colours (sRGB) of the labels `labels` of a point set: the trees' where they are the
    /// letters of trees (as their tubes), else the tags' in turn.
    pub fn label_colours(&self, labels: &[String]) -> Vec<[u8; 3]> {
        if tree_letters(labels) {
            labels
                .iter()
                .enumerate()
                .map(|(i, l)| tree_colour(l, i))
                .collect()
        } else {
            (0..labels.len())
                .map(|i| srgb(self.look.tags[i % self.look.tags.len()]))
                .collect()
        }
    }

    /// The colour (linear) of tag `k` of the areas (`chain` false) or of the chains of a polygon
    /// set with `areas` area tags: the chains' after the areas', in turn.
    fn tag_colour(&self, areas: usize, k: usize, chain: bool) -> [f32; 4] {
        let at = if chain { areas + k } else { k };
        self.look.tags[at % self.look.tags.len()]
    }

    /// The renderer refused the triangles `fem` of a geometry's areas: they are not filled,
    /// and the panels say so. None of the geometry's: nothing changes.
    pub(super) fn geometry_fem_refused(&mut self, fem: FemId) {
        let Some(g) = &mut self.geometry else {
            return;
        };
        for a in g.polygons.iter_mut().flat_map(|s| s.areas.iter_mut()) {
            if a.fem == fem {
                a.refused = true;
            }
        }
    }

    /// What panel `panel` of `doc` keys of the geometry: the labels of the point sets it draws,
    /// and the tags of the areas and the chains of its polygon sets, in the colours drawn.
    pub fn geometry_keys(&self, doc: &Document, panel: usize) -> Vec<SetKey> {
        let (Some(g), Some(p)) = (&self.geometry, doc.panels.get(panel)) else {
            return Vec::new();
        };
        let alone = !self.ids.contains_key(&p.variable) && self.mesh_var(&p.variable).is_none();
        let mut keys = Vec::new();
        if self.draws_points(doc, p.settings.view, alone) {
            keys.extend(
                g.points
                    .iter()
                    .take(MAX_POINT_SETS)
                    .filter(|s| !s.labels.is_empty())
                    .map(|s| SetKey {
                        name: s.name.clone(),
                        entries: s
                            .labels
                            .iter()
                            .zip(self.label_colours(&s.labels))
                            .map(|(name, colour)| KeyEntry {
                                name: name.clone(),
                                colour,
                                mark: KeyMark::Point,
                            })
                            .collect(),
                    }),
            );
        }
        // the tags drawn, within the layers there are
        let (mut areas, mut chains) = (MAX_AREA_LAYERS, MAX_CHAIN_LAYERS);
        for set in &g.polygons {
            let n = set.areas.len();
            let mut entries = Vec::new();
            for (k, a) in set.areas.iter().enumerate().take(areas) {
                entries.push(KeyEntry {
                    name: a.tag.clone(),
                    colour: srgb(self.tag_colour(n, k, false)),
                    mark: KeyMark::Area,
                });
            }
            for (k, c) in set.chains.iter().enumerate().take(chains) {
                entries.push(KeyEntry {
                    name: c.tag.clone(),
                    colour: srgb(self.tag_colour(n, k, true)),
                    mark: KeyMark::Line,
                });
            }
            areas -= n.min(areas);
            chains -= set.chains.len().min(chains);
            if !entries.is_empty() {
                keys.push(SetKey {
                    name: set.name.clone(),
                    entries,
                });
            }
        }
        keys
    }

    /// Whether a panel of view `view` draws the geometry's points and graphs: in 3D, in 2D where
    /// the store is flat, or `alone` (the panel shows nothing else: seen along the slice's axis).
    /// A 2D panel of a 3D store's data shows a plane, which they do not lie on.
    fn draws_points(&self, doc: &Document, view: ViewKind, alone: bool) -> bool {
        let three_d = self.store_box(doc).is_some_and(|(_, d)| d);
        alone || !three_d || view == ViewKind::ThreeD
    }

    /// The camera of panel `view`, which shows only the geometry (its variable is none): the 3D
    /// view's, or the 2D slice fitted to the panel.
    pub(super) fn geometry_panel(&self, doc: &Document, view: &ViewPort) -> Option<Camera> {
        self.geometry.as_ref()?;
        let ((lo, hi), three_d) = self.store_box(doc)?;
        let settings = &doc.panels.get(view.panel)?.settings;
        if three_d && settings.view == ViewKind::ThreeD {
            return Some(orbit_box(doc, lo, hi));
        }
        let framing = self.view2d(doc, view)?;
        let axis = render_axis(framing.axis);
        let um_per_px = framing.um_per_point / f64::from(view.scale.max(1e-3));
        let [u, v] = axis.in_plane();
        let mut centre = Vec3::ZERO;
        centre[axis.index()] = 0.5 * (lo[axis.index()] + hi[axis.index()]);
        centre[u] = framing.centre_um[0] as f32;
        centre[v] = framing.centre_um[1] as f32;
        let height = (f64::from(view.size[1].max(1)) * um_per_px) as f32;
        Some(Camera::slice(axis, centre, height))
    }

    /// The clip of the 3D panels of `doc`: across the slice's axis at its position, keeping the
    /// document's side (none: no clip).
    fn geometry_clip(&self, doc: &Document) -> Option<Clip> {
        let ((lo, hi), three_d) = self.store_box(doc)?;
        if !(doc.shared.clip && three_d) {
            return None;
        }
        let axis: Axis = doc.shared.slice.axis;
        let at = super::mesh::position_in(
            doc,
            [f64::from(lo[axis.index()]), f64::from(hi[axis.index()])],
            axis,
        );
        Some(Clip::across(
            render_axis(axis),
            at as f32,
            match doc.shared.side {
                Side::Low => voxstrata_render::Side::Below,
                Side::High => voxstrata_render::Side::Above,
            },
        ))
    }

    /// The layers of the geometry panel `view` draws (from `first_layer` on), and what it says;
    /// `alone` where it shows nothing else (its bounds then drawn in 3D).
    pub(super) fn geometry_layers(
        &self,
        doc: &Document,
        view: &ViewPort,
        first_layer: LayerId,
        alone: bool,
        layers: &mut Vec<Layer>,
        notes: &mut Vec<PanelNote>,
    ) {
        let Some(g) = &self.geometry else {
            return;
        };
        let Some(panel) = doc.panels.get(view.panel) else {
            return;
        };
        let settings = &panel.settings;
        let three_d_view =
            settings.view == ViewKind::ThreeD && self.store_box(doc).is_some_and(|(_, d)| d);
        let clip = if three_d_view {
            self.geometry_clip(doc)
        } else {
            None
        };
        let say = |text: String| PanelNote {
            panel: view.panel,
            text,
        };
        let mut push = |offset: LayerId, kind: LayerKind| {
            layers.push(Layer {
                id: first_layer + offset,
                visible: true,
                kind,
            });
        };
        if alone
            && three_d_view
            && let Some(colour) = self.look.bounds
        {
            push(
                BOUNDS,
                LayerKind::Box(BoxLayer {
                    min: g.bounds.0,
                    max: g.bounds.1,
                    color: colour,
                    fill: Default::default(),
                }),
            );
        }
        if self.draws_points(doc, settings.view, alone) {
            if let Some(trees) = &g.trees {
                let shown = TubesShown {
                    id: GEOMETRY_TUBES,
                    scale: Scale::default(),
                    clip,
                    bounds: (Vec3::splat(-f32::MAX), Vec3::splat(f32::MAX)),
                };
                if let Some(kind) = tubes_layer(doc, settings, trees, &shown) {
                    push(TUBES, kind);
                    notes.extend(tubes_not_drawn(trees).map(say));
                }
            }
            for (k, set) in g.points.iter().take(MAX_POINT_SETS).enumerate() {
                // the points of a tree switched off are hidden with it
                let labels_shown = if tree_letters(&set.labels) {
                    set.labels
                        .iter()
                        .enumerate()
                        .filter(|(i, l)| {
                            *i < 32 && doc.shared.trees.as_ref().is_none_or(|s| s.contains(l))
                        })
                        .fold(0u32, |m, (i, _)| m | 1 << i)
                } else {
                    u32::MAX
                };
                let colour = if set.labels.is_empty() {
                    PointColour::One(self.look.tags[0])
                } else {
                    PointColour::Label(
                        self.label_colours(&set.labels)
                            .into_iter()
                            .map(linear)
                            .collect(),
                    )
                };
                push(
                    POINTS + k as LayerId,
                    LayerKind::Points(PointsLayer {
                        points: set.id,
                        radius_px: POINT_RADIUS_PX * view.scale.max(1e-3),
                        colour,
                        labels_shown,
                        opacity: doc.shared.vessel_opacity.clamp(0.0, 1.0),
                        clip,
                    }),
                );
            }
            if g.points.len() > MAX_POINT_SETS {
                notes.push(say(format!(
                    "{} point sets past the first {MAX_POINT_SETS} are not drawn: {}.",
                    g.points.len() - MAX_POINT_SETS,
                    listed(g.points[MAX_POINT_SETS..].iter().map(|p| p.name.as_str()))
                )));
            }
        }
        let mut areas = 0;
        let mut chains = 0;
        let mut areas_left = Vec::new();
        let mut chains_left = Vec::new();
        for set in &g.polygons {
            let n = set.areas.len();
            for (k, a) in set.areas.iter().enumerate() {
                if areas == MAX_AREA_LAYERS {
                    areas_left.push(a.tag.as_str());
                    continue;
                }
                let colour = self.tag_colour(n, k, false);
                // filled, see-through, where nothing is under them: over data, outlines alone
                // until the fills are asked for (the app shows and hides them on their own)
                if a.refused {
                    notes.push(say(format!(
                        "The areas tagged {} are not filled: this graphics device did not take \
                         their triangles. Their outlines are drawn.",
                        a.tag
                    )));
                } else {
                    push(
                        AREAS + areas as LayerId,
                        LayerKind::Fem(FemLayer {
                            fem: a.fem,
                            scale: Scale::default(),
                            colormap: settings.colormap.into(),
                            edges: EdgeStyle::Off,
                            tags_shown: 0,
                            tag_tint: false,
                            tag_colours: Vec::new(),
                            lit: false,
                            opacity: area_opacity(!alone),
                            clip,
                            missing: colour,
                            on_surface: true,
                        }),
                    );
                }
                push(
                    OUTLINES + areas as LayerId,
                    LayerKind::Lines(LinesLayer {
                        segments: a.outline.clone(),
                        colour: LineColour::Fixed(colour),
                        width_px: CHAIN_PX,
                        halo: Some(CHAIN_HALO),
                        opacity: 1.0,
                        on_top: false,
                    }),
                );
                areas += 1;
            }
            for (k, c) in set.chains.iter().enumerate() {
                if chains == MAX_CHAIN_LAYERS {
                    chains_left.push(c.tag.as_str());
                    continue;
                }
                push(
                    CHAINS + chains as LayerId,
                    LayerKind::Lines(LinesLayer {
                        segments: c.segments.clone(),
                        colour: LineColour::Fixed(self.tag_colour(n, k, true)),
                        width_px: CHAIN_PX,
                        halo: Some(CHAIN_HALO),
                        opacity: 1.0,
                        on_top: false,
                    }),
                );
                chains += 1;
            }
        }
        // the fills over data are drawn where asked for alone
        for fill in layers.iter_mut().filter(|l| {
            l.id >= first_layer && l.id < first_layer + LAYERS && is_area_fill_layer(l.id)
        }) {
            fill.visible = alone;
        }
        if !areas_left.is_empty() {
            notes.push(say(format!(
                "{} area tags past the first {MAX_AREA_LAYERS} are not drawn: {}.",
                areas_left.len(),
                listed(areas_left.iter().copied())
            )));
        }
        if !chains_left.is_empty() {
            notes.push(say(format!(
                "{} chain tags past the first {MAX_CHAIN_LAYERS} are not drawn: {}.",
                chains_left.len(),
                listed(chains_left.iter().copied())
            )));
        }
    }
}

/// `names` as a list a note says: the first few, and how many more.
fn listed<'a>(names: impl Iterator<Item = &'a str>) -> String {
    const SAID: usize = 4;
    let names: Vec<&str> = names.collect();
    let mut text = names[..names.len().min(SAID)].join(", ");
    if names.len() > SAID {
        text.push_str(&format!(" and {} more", names.len() - SAID));
    }
    text
}

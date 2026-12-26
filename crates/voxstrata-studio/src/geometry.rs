//! A geometry store (`geometry/1`) in the window: its pieces made where it is read (off the
//! window's thread: the triangulation of its areas is the work), put on the stage and shown by
//! the presenter, on their own or over the store's data; its rasters the window's variables.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::ImageInfo;
use voxstrata_data::volume::BrickSource;
use voxstrata_doc::present::{
    AreasShown, ChainsShown, FIRST_GEOMETRY_FEM, FIRST_GEOMETRY_POINTS, GEOMETRY_TUBES,
    GeometryShown, KeyMark, PointsShown, PolygonsShown, Presenter, VesselTrees,
};
use voxstrata_io::geometry::{GeometryStore, Polygons};
use voxstrata_kernels::{AreaRings, triangulate};
use voxstrata_render::{FemGeometry, FemId, MAX_TREES, Point, PointsId, Segment, Tube};

use crate::bridge::{FemData, SourceSpec};
use crate::stage::Stage;

/// Where a store over HTTP is read: its address, and the token of its server where one was
/// given for it.
pub type At = (String, Option<voxstrata_data::Credential>);

/// A raster's bricks (or why they are not drawn) and where a render worker reads it again
/// (none: on this machine's disk).
pub type RasterOpen = (Result<Arc<dyn BrickSource>, String>, Option<SourceSpec>);

/// A raster of a geometry store as a variable of the window.
pub struct RasterVar {
    /// The variable's name: the raster's id, or with ` (geometry)` where the store the geometry
    /// lies over has a variable of that name.
    pub name: String,
    /// The raster's id in the store.
    pub id: String,
    /// What it is: a field and its units.
    pub info: ImageInfo,
    /// Its bricks, or why it is not drawn.
    pub bricks: Result<Arc<dyn BrickSource>, String>,
}

/// A geometry store and its pieces as the stage takes them.
pub struct Made {
    /// The store.
    pub store: Arc<GeometryStore>,
    /// What the panels draw of it.
    pub shown: GeometryShown,
    /// The tubes of its graphs (their trees those of `shown`).
    tubes: Vec<Tube>,
    /// Its point sets.
    points: Vec<(PointsId, Vec<Point>)>,
    /// Its point sets as they are drawn: how many of a dense one a view draws.
    clouds: Vec<(PointsId, voxstrata_render::PointCloud)>,
    /// Its areas by polygon set and tag: their triangles and their number.
    fems: Vec<(FemId, FemGeometry, usize)>,
    /// Its rasters.
    pub rasters: Vec<RasterVar>,
    /// Where it is read over HTTP (none: on this machine's disk).
    at: Option<At>,
}

impl std::fmt::Debug for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Made")
            .field("name", &self.shown.name)
            .field("tubes", &self.tubes.len())
            .field("points", &self.points.len())
            .field("fems", &self.fems.len())
            .finish()
    }
}

/// The rings of the areas of tag `tag` of `set` as segments on z = 0.
fn rings_of(set: &Polygons, tag: u32) -> Arc<[Segment]> {
    set.areas
        .iter()
        .filter(|a| a.tag == tag)
        .flat_map(|a| &a.rings)
        .flat_map(|ring| {
            // closed: the last point back to the first
            let n = ring.len();
            (0..n)
                .filter(move |_| n > 1)
                .map(move |i| (ring[i], ring[(i + 1) % n]))
        })
        .filter(|(a, b)| a != b)
        .map(|(a, b)| Segment {
            a: Vec3::new(a[0] as f32, a[1] as f32, 0.0),
            b: Vec3::new(b[0] as f32, b[1] as f32, 0.0),
            value: 0.0,
            normal: Vec3::Z,
        })
        .collect()
}

/// The chains of tag `tag` of `set` as segments on z = 0.
fn chains_of(set: &Polygons, tag: u32) -> Arc<[Segment]> {
    set.chains
        .iter()
        .filter(|c| c.tag == tag)
        .flat_map(|c| c.points.windows(2))
        .map(|w| Segment {
            a: Vec3::new(w[0][0] as f32, w[0][1] as f32, 0.0),
            b: Vec3::new(w[1][0] as f32, w[1][1] as f32, 0.0),
            value: 0.0,
            normal: Vec3::Z,
        })
        .collect()
}

impl Made {
    /// The pieces of `store`, named `name` and read at `at`: its graphs' edges as tubes, its
    /// points, its areas triangulated per tag and its chains per tag; its rasters as variables,
    /// named apart from `taken` (the variables of the store it lies over). The work of a store:
    /// run it off the window's thread.
    pub fn of(name: &str, store: Arc<GeometryStore>, at: Option<At>, taken: &[String]) -> Made {
        // the graphs: a tree each, by its letter (its id where it has none)
        let mut trees = Vec::new();
        let mut tubes = Vec::new();
        for (t, g) in store.graphs().iter().enumerate() {
            trees.push(g.tree.clone().unwrap_or_else(|| g.id.clone()));
            let tree = u16::try_from(t).unwrap_or(u16::MAX);
            tubes.extend(g.edges.iter().zip(&g.radius_um).map(|(e, &r)| {
                let at = |n: u32| Vec3::from(g.positions[n as usize].map(|v| v as f32));
                Tube {
                    a: at(e[0]),
                    b: at(e[1]),
                    radius: r as f32,
                    tree,
                    value: f32::NAN,
                }
            }));
        }
        let not_drawn = tubes.iter().filter(|t| t.tree >= MAX_TREES).count() as u32;
        let mut points: Vec<(PointsId, Vec<Point>)> = Vec::new();
        let mut points_shown = Vec::new();
        for (k, set) in store.points().iter().enumerate() {
            let id = FIRST_GEOMETRY_POINTS + k as PointsId;
            points.push((
                id,
                set.positions
                    .iter()
                    .enumerate()
                    .map(|(i, p)| Point {
                        at: Vec3::from(p.map(|v| v as f32)),
                        label: set.labels.get(i).copied().unwrap_or(0),
                        value: f32::NAN,
                    })
                    .collect(),
            ));
            points_shown.push(PointsShown {
                id,
                name: set.id.clone(),
                labels: set.label_names.clone(),
            });
        }
        let mut fems = Vec::new();
        let mut polygons = Vec::new();
        for set in store.polygons() {
            let mut areas = Vec::new();
            for (tag, name) in set.area_tags.iter().enumerate() {
                let rings: Vec<AreaRings<'_>> = set
                    .areas
                    .iter()
                    .filter(|a| a.tag == tag as u32)
                    .map(|a| AreaRings {
                        rings: &a.rings,
                        tags: 0,
                    })
                    .collect();
                let id = FIRST_GEOMETRY_FEM + fems.len() as FemId;
                fems.push((id, triangulate(&rings, 0.0), rings.len()));
                areas.push(AreasShown {
                    tag: name.clone(),
                    fem: id,
                    outline: rings_of(set, tag as u32),
                    refused: false,
                });
            }
            let chains = set
                .chain_tags
                .iter()
                .enumerate()
                .map(|(tag, name)| ChainsShown {
                    tag: name.clone(),
                    segments: chains_of(set, tag as u32),
                })
                .collect();
            polygons.push(PolygonsShown {
                name: set.id.clone(),
                areas,
                chains,
            });
        }
        let rasters = store
            .rasters()
            .iter()
            .map(|r| {
                let name = if taken.contains(&r.id) {
                    format!("{} (geometry)", r.id)
                } else {
                    r.id.clone()
                };
                // the same at every time of the store it lies over
                let info = ImageInfo {
                    kind: voxstrata_data::ImageKind::Property,
                    ..ImageInfo::field(&name, &r.units)
                };
                RasterVar {
                    info,
                    name,
                    id: r.id.clone(),
                    bricks: r.bricks().map(|b| b as Arc<dyn BrickSource>),
                }
            })
            .collect();
        let [lo, hi] = store.bounds_um();
        let shown = GeometryShown {
            name: name.to_owned(),
            bounds: (
                Vec3::from(lo.map(|v| v as f32)),
                Vec3::from(hi.map(|v| v as f32)),
            ),
            three_d: store.dimension() == 3,
            trees: (!tubes.is_empty()).then_some(VesselTrees {
                trees,
                not_drawn,
                lumen: false,
            }),
            points: points_shown,
            polygons,
        };
        Made {
            store,
            shown,
            tubes,
            clouds: points
                .iter()
                .map(|(id, points)| (*id, voxstrata_render::PointCloud::new(points)))
                .collect(),
            points,
            fems,
            rasters,
            at,
        }
    }

    /// The raster shown as variable `name`: its bricks (or why it is not drawn) and where a
    /// render worker reads it again (none: on this machine's disk); none: no raster of that name.
    pub fn raster(&self, name: &str) -> Option<RasterOpen> {
        let r = self.rasters.iter().find(|r| r.name == name)?;
        let spec = self.at.as_ref().map(|(url, token)| SourceSpec::Raster {
            url: url.clone(),
            token: token.clone(),
            raster: r.id.clone(),
        });
        Some((r.bricks.clone(), spec))
    }

    /// Where it is read over HTTP, and with which token (none: on this machine's disk).
    pub fn at(&self) -> Option<&At> {
        self.at.as_ref()
    }

    /// The rasters as images of the window.
    pub fn images(&self) -> Vec<ImageInfo> {
        self.rasters.iter().map(|r| r.info.clone()).collect()
    }

    /// Its pieces as a renderer takes them (an export's: voxstrata-batch draws them as the
    /// window does).
    pub fn pieces(&self) -> voxstrata_doc::present::GeometryPieces {
        voxstrata_doc::present::GeometryPieces {
            shown: self.shown.clone(),
            tubes: self.tubes.clone(),
            points: self.points.clone(),
            fems: self.fems.clone(),
        }
    }

    /// Put the pieces on `stage` and show them in `presenter`.
    pub fn apply(&self, stage: &mut Stage, presenter: &mut Presenter) {
        if !self.tubes.is_empty() {
            stage.add_tubes(GEOMETRY_TUBES, &self.tubes);
        }
        for (id, points) in &self.points {
            stage.add_points(*id, points);
        }
        if !self.fems.is_empty() {
            stage.prepare_fems();
        }
        for (id, geometry, cells) in &self.fems {
            stage.add_fem(*id, geometry);
            // no values: each area in its tag's colour
            stage.set_fem_values(*id, FemData::PerCell(vec![f32::NAN; *cells].into()));
        }
        presenter.set_geometry(Some(self.shown.clone()));
    }

    /// Take the pieces off `stage` and out of `presenter`.
    pub fn forget(&self, stage: &mut Stage, presenter: &mut Presenter) {
        stage.remove_tubes(GEOMETRY_TUBES);
        for (id, _) in &self.points {
            stage.remove_points(*id);
        }
        for (id, _, _) in &self.fems {
            stage.remove_fem(*id);
        }
        presenter.set_geometry(None);
    }

    /// How many of the points of `layer` (one of its sets') a view of `size` pixels through
    /// `camera` draws: of a dense set a part.
    pub fn points_drawn(
        &self,
        layer: &voxstrata_render::PointsLayer,
        camera: &voxstrata_render::Camera,
        size: (u32, u32),
    ) -> Option<voxstrata_render::PointsDrawn> {
        self.clouds
            .iter()
            .find(|(id, _)| *id == layer.points)
            .map(|(_, cloud)| cloud.drawn(layer, camera, size))
    }

    /// What the status bar says of it: how many vessel pieces, points, areas, chains and
    /// rasters it holds, and how many of its points the panel looked at draws (`drawn`),
    /// where those are not all.
    pub fn describe(&self, drawn: Option<u32>) -> String {
        let count = |n: usize, one: &str, many: &str| {
            format!(
                "{} {}",
                voxstrata_doc::format::format_count(n as u64),
                if n == 1 { one } else { many }
            )
        };
        let store = &self.store;
        let points: usize = store.points().iter().map(|p| p.positions.len()).sum();
        let areas: usize = store.polygons().iter().map(|p| p.areas.len()).sum();
        let chains: usize = store.polygons().iter().map(|p| p.chains.len()).sum();
        let points_said = match drawn {
            Some(drawn) if (drawn as usize) < points => format!(
                "{} of {}",
                voxstrata_doc::format::format_count(u64::from(drawn)),
                count(points, "point", "points")
            ),
            _ => count(points, "point", "points"),
        };
        [
            (self.tubes.len(), "vessel piece", "vessel pieces"),
            (points, "point", "points"),
            (areas, "area", "areas"),
            (chains, "chain", "chains"),
            (self.rasters.len(), "raster", "rasters"),
        ]
        .into_iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| {
            if one == "point" {
                points_said.clone()
            } else {
                count(n, one, many)
            }
        })
        .collect::<Vec<_>>()
        .join(" \u{00b7} ")
    }

    /// Whether it has areas to fill.
    pub fn has_areas(&self) -> bool {
        !self.fems.is_empty()
    }

    /// The triangles of its areas.
    pub fn triangles(&self) -> usize {
        self.fems.iter().map(|(_, g, _)| g.triangles.len()).sum()
    }
}

/// The widest a key of the legend is, points (in a narrower panel, the panel's width).
pub const KEY_WIDTH: f32 = 300.0;

/// The key of a set of the geometry in the legend: its name over a swatch and a name per label
/// or tag, the swatch marking a point, an area as drawn (filled at the opacity `fill`, or
/// outlined alone) or a chain; the entries in rows at most `width` wide (a name wider than that
/// alone ends in an ellipsis).
pub fn key_ui(
    ui: &mut egui::Ui,
    key: &voxstrata_doc::present::SetKey,
    fill: Option<f32>,
    width: f32,
) {
    const SWATCH: f32 = 8.0;
    const INSIDE: f32 = 4.0;
    const BETWEEN: f32 = 8.0;
    let t = voxstrata_ui::theme_in(ui);
    let font = voxstrata_ui::font_in(ui, egui::FontId::proportional(t.text.small));
    let widths: Vec<f32> = key
        .entries
        .iter()
        .map(|e| {
            let text = ui.fonts_mut(|f| {
                f.layout_no_wrap(e.name.clone(), font.clone(), egui::Color32::PLACEHOLDER)
            });
            SWATCH + INSIDE + text.size().x
        })
        .collect();
    // the entries row by row, as many as fit
    let mut rows: Vec<std::ops::Range<usize>> = Vec::new();
    let mut used = 0.0;
    for (i, w) in widths.iter().enumerate() {
        match rows.last_mut() {
            Some(row) if used + BETWEEN + w <= width => {
                row.end = i + 1;
                used += BETWEEN + w;
            }
            _ => {
                rows.push(i..i + 1);
                used = *w;
            }
        }
    }
    ui.vertical(|ui| {
        ui.set_max_width(width);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.add(
            egui::Label::new(egui::RichText::new(&key.name).weak().size(t.text.small)).truncate(),
        );
        for row in rows {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = BETWEEN;
                for (e, &w) in key.entries[row.clone()].iter().zip(&widths[row]) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = INSIDE;
                        let size = egui::vec2(SWATCH, SWATCH);
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        swatch(ui.painter(), rect, e, fill);
                        let name = egui::RichText::new(&e.name).font(font.clone());
                        if w <= width {
                            ui.label(name);
                        } else {
                            // a name wider than the key alone: shortened to its width
                            let size =
                                egui::vec2(width - SWATCH - INSIDE, SWATCH).max(egui::Vec2::ZERO);
                            ui.allocate_ui_with_layout(
                                size,
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| ui.add(egui::Label::new(name).truncate()),
                            );
                        }
                    });
                }
            });
        }
    });
}

/// The colour of an area's fill of `colour` at `opacity` over `under` (the view's), as the
/// picture draws it: blended in linear light, opaque.
pub fn area_swatch(colour: egui::Color32, opacity: f32, under: egui::Color32) -> egui::Color32 {
    let over = egui::Rgba::from(colour);
    let under = egui::Rgba::from(under);
    let k = opacity.clamp(0.0, 1.0);
    let blend = |a: f32, b: f32| a * (1.0 - k) + b * k;
    egui::Color32::from(egui::Rgba::from_rgb(
        blend(under.r(), over.r()),
        blend(under.g(), over.g()),
        blend(under.b(), over.b()),
    ))
}

/// The swatch of key entry `e` in `rect`: a dot, an area as drawn (filled at the opacity `fill`,
/// or outlined alone), or a line.
fn swatch(
    painter: &egui::Painter,
    rect: egui::Rect,
    e: &voxstrata_doc::present::KeyEntry,
    fill: Option<f32>,
) {
    let [r, g, b] = e.colour;
    let colour = egui::Color32::from_rgb(r, g, b);
    match e.mark {
        KeyMark::Point => {
            painter.circle_filled(rect.center(), 0.5 * rect.width(), colour);
        }
        KeyMark::Area => {
            if let Some(opacity) = fill {
                let view = voxstrata_ui::theme(painter.ctx()).palette.view;
                painter.rect_filled(rect, 1.0, area_swatch(colour, opacity, view));
            }
            painter.rect_stroke(
                rect.shrink(0.5),
                1.0,
                egui::Stroke::new(1.0, colour),
                egui::StrokeKind::Inside,
            );
        }
        KeyMark::Line => {
            painter.line_segment(
                [rect.left_center(), rect.right_center()],
                egui::Stroke::new(2.0, colour),
            );
        }
    }
}

/// Why a geometry in the frame of `geometry` does not lie over a result in the frame of
/// `result` (none: it does): both are of slides, and of other ones.
pub fn frame_refusal(
    geometry: Option<&contracts::Slide>,
    result: Option<&contracts::Slide>,
) -> Option<String> {
    let (g, r) = (geometry?, result?);
    let same = g.name == r.name && (g.um_per_px - r.um_per_px).abs() <= 1e-12 * r.um_per_px;
    (!same).then(|| {
        format!(
            "The geometry is in the frame of the slide {} at {} um a pixel, the result in that \
             of {} at {} um a pixel, so it does not lie over it. Add the geometry imported from \
             the result's model.",
            g.name, g.um_per_px, r.name, r.um_per_px
        )
    })
}

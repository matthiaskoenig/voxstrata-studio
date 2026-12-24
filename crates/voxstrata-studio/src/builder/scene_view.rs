//! The scene of a study as it is drawn and picked before a run: the pieces a view draws of a
//! [`Shape`] and of the shapes the study names in it, what of them is under the pointer, and the
//! handles that change them.
//!
//! The pieces are lines of the renderer. Their segments are made once for a scene; what follows
//! the camera, as whether the voxels are wide enough to be drawn and which sides of the box are in
//! front, only chooses among them. The renderer picks no lines, so what is under the pointer is
//! worked out here ([`SceneView::pick`]).

use std::cell::RefCell;
use std::sync::Arc;

use egui::{Color32, Pos2, Rect, Vec2};
use glam::{Mat4, Vec3};
use serde_json::{Value, json};
use voxstrata_doc::builder::shape::{BoxShape, Face, Mark, Outline, Shape, marks};
use voxstrata_doc::command::{At, Part};
use voxstrata_render::{
    Camera, Layer, LayerId, LayerKind, LineColour, LinesLayer, Projection, Segment, SlideId,
    SlideLayer,
};
use voxstrata_ui::tokens::{MARK_HALO, TAG_COLOURS, VIEW_BOUNDS};

use super::mesh_view::{MeshView, too_many, wall_colour};

/// The ids of the layers start here: past those of a presenter's panels, and among those it counts
/// as a geometry's, which a pick of the data leaves out.
const LAYERS: LayerId = (1 << 40) + 80;

/// And those of its maps here.
const MAPS: LayerId = LAYERS + 1000;

/// The least width of a voxel to be drawn, physical pixels.
const VOXEL_PX: f32 = 4.0;

/// The most lines between the voxels of a box, along its three axes together, that are made at
/// once: of a box with more those near what is seen are.
const MAX_GRID: u64 = 50_000;

/// How many voxels on each side of the middle of the view the lines of such a box go, and the
/// steps in which they are made anew as the view moves. (Where a voxel is [`VOXEL_PX`] wide in the
/// middle one so far away is much narrower than a pixel.)
const GRID_REACH: f32 = 8192.0;
const GRID_STEP: u32 = 1024;

/// The most voxels between the origin and the far end of a box whose voxels are drawn: with more
/// the 32 bit numbers of a picture do not tell one from the next.
const MAX_VOXELS_AWAY: f64 = 524_288.0;

/// What is said where the lines between the voxels of a box are never drawn: they are too many, or
/// it is too far away.
const TOO_SMALL: &str = "The voxels of this box are too small beside it to be drawn";
const TOO_FAR: &str = "The box is too far from the origin for its voxels to be drawn";

/// What is said of the box around vessels.
const TREES_COME: &str = "The vessel trees are drawn after the first run";

/// How far within a side cut off by the edge of the view its name points, points.
const WITHIN: f32 = 6.0;

/// How near the pointer is to a line it picks, points.
const REACH: f32 = 7.0;

/// The most lines of one part that a name is kept clear of.
const MOST_AVOIDED: usize = 5000;

/// The pieces of a circle.
const CIRCLE: usize = 64;

/// The widths of lines, points: of a side of the box or a wall, of a voxel, of a mark, and of what
/// is selected.
const EDGE: f32 = 1.5;
const VOXEL: f32 = 1.0;
const MARK: f32 = 1.75;
const SELECTED: f32 = 3.5;
const SELECTED_MARK: f32 = 2.5;

/// How much of itself the last valid state of a scene with errors is drawn at.
const DIMMED: f32 = 0.35;

/// The layer that draws the map of number `i` of the scene, whose picture is `slide`; `stale` as
/// [`Look::stale`].
pub(crate) fn map_layer(i: usize, slide: SlideId, stale: bool) -> Layer {
    Layer {
        id: MAPS + i as LayerId,
        visible: true,
        kind: LayerKind::Slide(SlideLayer {
            slide,
            brightness: 0.0,
            contrast: 1.0,
            opacity: if stale { DIMMED } else { 1.0 },
        }),
    }
}

/// How a view looks at the scene: its camera, and where it is on the screen.
#[derive(Clone, Copy, Debug)]
pub struct Eye {
    /// The camera.
    pub camera: Camera,
    /// The view on the screen, points.
    pub rect: Rect,
    seen: Mat4,
}

impl Eye {
    /// The view `rect` through `camera`.
    pub fn new(camera: Camera, rect: Rect) -> Eye {
        let aspect = rect.width().max(1.0) / rect.height().max(1.0);
        Eye {
            camera,
            rect,
            seen: camera.view_proj(aspect),
        }
    }

    /// Where the point `p` is on the screen; none for one behind the camera.
    pub fn project(&self, p: Vec3) -> Option<Pos2> {
        let clip = self.seen * p.extend(1.0);
        if clip.w.is_nan() || clip.w <= 1e-6 {
            return None;
        }
        let at = clip.truncate() / clip.w;
        Some(Pos2::new(
            self.rect.min.x + (at.x + 1.0) * 0.5 * self.rect.width(),
            self.rect.min.y + (1.0 - at.y) * 0.5 * self.rect.height(),
        ))
    }

    /// Where four points are on the screen; none where one is behind the camera.
    fn corners(&self, points: [Vec3; 4]) -> Option<[Pos2; 4]> {
        let [a, b, c, d] = points.map(|p| self.project(p));
        Some([a?, b?, c?, d?])
    }

    /// The corners of the part of `side`, which is flat and convex, that is in the view.
    fn seen_of(&self, side: [Vec3; 4]) -> Vec<Vec3> {
        let mut points = side.to_vec();
        // (how far within each edge of the view, and in front of the near plane, a point is)
        let within: [fn(glam::Vec4) -> f32; 5] = [
            |p| p.z,
            |p| p.w + p.x,
            |p| p.w - p.x,
            |p| p.w + p.y,
            |p| p.w - p.y,
        ];
        for within in within {
            let far = |p: Vec3| within(self.seen * p.extend(1.0));
            let next = points.iter().cycle().skip(1);
            let mut kept = Vec::new();
            for (a, b) in points.iter().zip(next) {
                let (from, to) = (far(*a), far(*b));
                if from >= 0.0 {
                    kept.push(*a);
                }
                if (from >= 0.0) != (to >= 0.0) {
                    kept.push(a.lerp(*b, from / (from - to)));
                }
            }
            points = kept;
        }
        points
    }

    /// Where on the screen the `middle` of `side`, which is flat and convex, is; or of one whose
    /// middle is outside the view what is nearest to that, a little within what is seen of it.
    fn seen_near(&self, side: [Vec3; 4], middle: Vec3) -> Option<Pos2> {
        let middle = self.project(middle);
        if let Some(at) = middle.filter(|at| self.rect.contains(*at)) {
            return Some(at);
        }
        let seen = self.seen_of(side).into_iter();
        let seen: Vec<Pos2> = seen.filter_map(|p| self.project(p)).collect();
        let sum = seen.iter().fold(Vec2::ZERO, |sum, p| sum + p.to_vec2());
        // (none has no centre)
        let centre = (!seen.is_empty()).then(|| (sum / seen.len() as f32).to_pos2())?;
        let edges = seen.iter().zip(seen.iter().cycle().skip(1));
        // (behind the camera it is nowhere on the screen)
        let nearest = middle.and_then(|middle| {
            let points = edges.map(|(a, b)| {
                let (far, t) = from_line(middle, *a, *b);
                (far, *a + (*b - *a) * t)
            });
            points.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, p)| p)
        });
        let nearest = nearest.unwrap_or(centre);
        let inwards = centre - nearest;
        let within = inwards.normalized() * inwards.length().min(WITHIN);
        Some(self.rect.clamp(nearest + within))
    }

    /// How far in front of the camera `p` is.
    fn depth(&self, p: Vec3) -> f32 {
        (p - self.camera.eye).dot(self.forward())
    }

    fn forward(&self) -> Vec3 {
        (self.camera.target - self.camera.eye).normalize_or_zero()
    }

    /// The ray under `at`: where it starts and its direction.
    fn ray(&self, at: Pos2) -> (Vec3, Vec3) {
        let forward = self.forward();
        let right = forward.cross(self.camera.up).normalize_or_zero();
        let up = right.cross(forward);
        let half = 0.5 * self.rect.height().max(1.0);
        let off = (at - self.rect.center()) / half;
        match self.camera.projection {
            Projection::Perspective { fov_y, .. } => {
                let tan = (0.5 * fov_y).tan();
                let to = forward + (right * off.x - up * off.y) * tan;
                (self.camera.eye, to.normalize_or_zero())
            }
            Projection::Orthographic { height, .. } => {
                let aside = (right * off.x - up * off.y) * 0.5 * height;
                (self.camera.eye + aside, forward)
            }
        }
    }

    /// The um a point of the screen covers at `p`.
    fn um_per_point(&self, p: Vec3) -> f32 {
        self.um_per_point_at(self.depth(p))
    }

    /// The same `depth` um in front of the camera.
    fn um_per_point_at(&self, depth: f32) -> f32 {
        let tall = match self.camera.projection {
            Projection::Perspective { fov_y, .. } => 2.0 * depth.max(0.0) * (0.5 * fov_y).tan(),
            Projection::Orthographic { height, .. } => height.abs(),
        };
        tall / self.rect.height().max(1.0)
    }
}

/// What a click in the scene means.
#[derive(Clone, Debug, PartialEq)]
pub enum ScenePick {
    /// The part of the boundary with this tag.
    Tag(String),
    /// The shape that the study names at this place.
    Region(At),
}

/// How the pieces are to look.
pub struct Look<'a> {
    /// What is selected, drawn in the accent colour.
    pub selected: Option<&'a ScenePick>,
    /// The accent colour of the theme.
    pub accent: Color32,
    /// Physical pixels to a point.
    pub scale: f32,
    /// Whether the scene has errors, and this is what it was.
    pub stale: bool,
}

/// What the window drew of the scene last, for tests.
pub struct SceneSeen {
    /// The view, points.
    pub rect: Rect,
    /// How it was seen.
    pub eye: Eye,
    /// The layers drawn.
    pub layers: Vec<Layer>,
    /// Whether the voxels are among them.
    pub grid: bool,
    /// Whether it is the last valid state of a scene with errors.
    pub stale: bool,
    /// What the part selected is called.
    pub marked: Option<String>,
    /// The handles: the name of each and where it is.
    pub handles: Vec<(String, Pos2)>,
    /// Where the name of the part selected stands.
    pub label: Option<Rect>,
    /// The key: the tags and their colours.
    pub key: Vec<(String, Color32)>,
    /// Where the maps are listed.
    pub maps: Option<Rect>,
    /// The pixels of the maps that are kept in memory for the tiles to come.
    pub map_pixels: usize,
}

/// Lines ready to be drawn.
type Lines = Arc<[Segment]>;

/// The voxels of a box from one to another, along each axis.
type Voxels = [[u32; 2]; 3];

/// A scene, ready to be drawn.
pub struct SceneView {
    shape: Shape,
    /// The lines of the shape, by tag: the box's edges are one piece without a tag.
    lines: Vec<(Option<String>, Lines)>,
    /// The lines between the voxels of each face, in the order of the box's faces, and which voxels
    /// along each axis they are of. They are made when they are drawn first.
    grid: RefCell<Option<(Voxels, [Lines; 6])>>,
    marks: Vec<Mark>,
    mark_lines: Vec<Lines>,
    all_marks: Lines,
    /// The mesh of the scene, and whether it is that of the scene as it was.
    mesh: Option<(Arc<MeshView>, bool)>,
}

fn vec(p: [f64; 3]) -> Vec3 {
    Vec3::from(p.map(|v| v as f32))
}

fn flat(p: [f64; 2]) -> Vec3 {
    vec([p[0], p[1], 0.0])
}

fn segment(a: Vec3, b: Vec3, normal: Vec3) -> Segment {
    Segment {
        a,
        b,
        value: 0.0,
        normal,
    }
}

/// The direction out of a box through `face`.
fn outwards(face: Face) -> Vec3 {
    let mut out = Vec3::ZERO;
    out[face.axis] = if face.high { 1.0 } else { -1.0 };
    out
}

/// The corners of `face` of the box `lo..hi`, around it.
fn corners(lo: Vec3, hi: Vec3, face: Face) -> [Vec3; 4] {
    let [u, v] = [(face.axis + 1) % 3, (face.axis + 2) % 3];
    [(false, false), (true, false), (true, true), (false, true)].map(|(at_u, at_v)| {
        let mut corner = lo;
        corner[face.axis] = if face.high { hi } else { lo }[face.axis];
        corner[u] = if at_u { hi } else { lo }[u];
        corner[v] = if at_v { hi } else { lo }[v];
        corner
    })
}

/// The line around `points`, back to the first.
fn around(points: &[Vec3]) -> impl Iterator<Item = Segment> + '_ {
    let next = points.iter().cycle().skip(1);
    points
        .iter()
        .zip(next)
        .map(|(a, b)| segment(*a, *b, Vec3::ZERO))
}

/// The twelve edges of the box `lo..hi`.
fn edges(lo: Vec3, hi: Vec3) -> Vec<Segment> {
    let ends = [false, true].map(|high| corners(lo, hi, Face { axis: 2, high }));
    let upright = ends[0].iter().zip(&ends[1]);
    let upright = upright.map(|(a, b)| segment(*a, *b, Vec3::ZERO));
    let mut out: Vec<_> = around(&ends[0]).chain(around(&ends[1])).collect();
    out.extend(upright);
    out
}

/// The lines of `outline`: a box's edges, or an ellipsoid's circles across its axes.
fn lines_of(outline: &Outline) -> Vec<Segment> {
    match *outline {
        Outline::Cuboid { min, max } => edges(vec(min), vec(max)),
        Outline::Ellipsoid {
            center,
            semiaxes,
            axes,
            ..
        } => {
            let center = vec(center);
            let arms: [Vec3; 3] = std::array::from_fn(|i| vec(axes[i]) * semiaxes[i] as f32);
            let circles = [(0, 1), (1, 2), (2, 0)].into_iter().flat_map(|(a, b)| {
                let points: Vec<Vec3> = (0..CIRCLE)
                    .map(|k| {
                        let (sin, cos) =
                            (k as f32 / CIRCLE as f32 * std::f32::consts::TAU).sin_cos();
                        center + arms[a] * cos + arms[b] * sin
                    })
                    .collect();
                around(&points).collect::<Vec<_>>()
            });
            circles.collect()
        }
    }
}

/// The lines between the `voxels` on each face of `shape`, as long as those are.
fn grid_of(shape: &BoxShape, voxels: &Voxels) -> [Lines; 6] {
    let [lo, hi] = shape.bounds.map(vec);
    let at = |axis: usize, k: u32| match k {
        0 => lo[axis],
        k if k == shape.dims[axis] => hi[axis],
        k => (shape.bounds[0][axis] + f64::from(k) * shape.voxel_um) as f32,
    };
    std::array::from_fn(|i| {
        let face = shape.faces[i].1;
        let mut out = Vec::new();
        for along in [(face.axis + 1) % 3, (face.axis + 2) % 3] {
            let across = 3 - face.axis - along;
            let [from, to] = voxels[along];
            for k in from.max(1)..=to.min(shape.dims[along] - 1) {
                let mut a = corners(lo, hi, face)[0];
                a[along] = at(along, k);
                let mut b = a;
                [a[across], b[across]] = voxels[across].map(|k| at(across, k));
                if a != b {
                    out.push(segment(a, b, outwards(face)));
                }
            }
        }
        out.into()
    })
}

/// The part of the line from `a` to `b` that is within `rect`; none where it passes it.
fn cut(rect: Rect, [a, b]: [Pos2; 2]) -> Option<[Pos2; 2]> {
    let (mut from, mut to) = (0.0f32, 1.0f32);
    for k in 0..2 {
        let along = b[k] - a[k];
        let ends = [rect.min[k] - a[k], rect.max[k] - a[k]];
        if along.abs() < 1e-6 {
            if ends[0] > 0.0 || ends[1] < 0.0 {
                return None;
            }
        } else {
            let (p, q) = (ends[0] / along, ends[1] / along);
            (from, to) = (from.max(p.min(q)), to.min(p.max(q)));
        }
    }
    // (rounded, an end may be just outside)
    (from <= to).then(|| [from, to].map(|t| rect.clamp(a + (b - a) * t)))
}

/// How far the point `p` is from the line between `a` and `b`, and how far along it, 0 to 1, that
/// is.
fn from_line(p: Pos2, a: Pos2, b: Pos2) -> (f32, f32) {
    let along = b - a;
    let t = ((p - a).dot(along) / along.length_sq().max(1e-12)).clamp(0.0, 1.0);
    (p.distance(a + along * t), t)
}

impl SceneView {
    /// The view of `shape`, with nothing named in it yet.
    pub fn new(shape: Shape) -> SceneView {
        let lines = match &shape {
            Shape::Box(b) => {
                let [lo, hi] = b.bounds.map(vec);
                vec![(None, edges(lo, hi).into())]
            }
            Shape::Lobules(lobules) => {
                let mut by_tag: Vec<(Option<String>, Vec<Segment>)> = Vec::new();
                for (tag, points) in &lobules.chains {
                    let pieces = points.windows(2);
                    let pieces = pieces.map(|p| segment(flat(p[0]), flat(p[1]), Vec3::Z));
                    match by_tag.iter_mut().find(|(of, _)| of.as_ref() == Some(tag)) {
                        Some((_, lines)) => lines.extend(pieces),
                        None => by_tag.push((Some(tag.clone()), pieces.collect())),
                    }
                }
                let lines = by_tag.into_iter();
                lines.map(|(tag, lines)| (tag, lines.into())).collect()
            }
            Shape::None(_) => Vec::new(),
        };
        SceneView {
            shape,
            lines,
            grid: RefCell::default(),
            marks: Vec::new(),
            mark_lines: Vec::new(),
            all_marks: Arc::from([]),
            mesh: None,
        }
    }

    /// Takes the mesh of the scene, and whether it is that of the scene as it was.
    pub(crate) fn set_mesh(&mut self, mesh: Option<(Arc<MeshView>, bool)>) {
        // (a box has none)
        self.mesh = mesh.filter(|_| !matches!(self.shape, Shape::Box(_)));
    }

    /// The mesh that is drawn.
    pub(crate) fn mesh(&self) -> Option<&MeshView> {
        self.mesh.as_ref().map(|(mesh, _)| &**mesh)
    }

    /// The mesh where it is all there is of the scene: nothing else is known of its shape.
    fn mesh_alone(&self) -> Option<&MeshView> {
        self.mesh().filter(|_| matches!(self.shape, Shape::None(_)))
    }

    /// The lines of the shape, by tag; where there is only a mesh those of its walls or its edges.
    fn own_lines(&self) -> &[(Option<String>, Lines)] {
        self.mesh_alone().map_or(&self.lines, |mesh| &mesh.lines)
    }

    /// What is drawn.
    pub fn shape(&self) -> &Shape {
        &self.shape
    }

    /// Why nothing is drawn, where that is so.
    pub fn nothing(&self) -> Option<&str> {
        match &self.shape {
            Shape::None(why) if self.mesh.is_none() => Some(why),
            _ => None,
        }
    }

    /// Takes the shapes `study` names; a box has them, 2D lobules have no room for them.
    pub fn set_marks(&mut self, study: &Value) {
        let marks = match &self.shape {
            Shape::Box(_) => marks(study),
            _ => Vec::new(),
        };
        if marks != self.marks {
            let lines = marks.iter().map(|mark| lines_of(&mark.outline).into());
            self.mark_lines = lines.collect();
            let all = self
                .mark_lines
                .iter()
                .flat_map(|lines| lines.iter().copied());
            self.all_marks = all.collect();
            self.marks = marks;
        }
    }

    /// The box around all of it but the marks; none where nothing is drawn.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        match &self.shape {
            Shape::Box(b) => Some((vec(b.bounds[0]), vec(b.bounds[1]))),
            Shape::Lobules(l) => Some((flat(l.bounds[0]), flat(l.bounds[1]))),
            Shape::None(_) => self.mesh().map(|mesh| mesh.bounds),
        }
    }

    /// Whether it is flat: seen from above, and moved but not turned.
    pub fn is_flat(&self) -> bool {
        let flat = |mesh: &MeshView| mesh.is_flat;
        matches!(self.shape, Shape::Lobules(_)) || self.mesh_alone().is_some_and(flat)
    }

    /// The tags with the colour the lines of each are drawn in as `look` says, where these have
    /// one.
    pub fn colours(&self, look: &Look<'_>) -> Vec<(&str, Color32)> {
        let faces = self.mesh_alone().into_iter().flat_map(MeshView::wall_names);
        let faces: Vec<_> = faces.map(Some).collect();
        let lines = self.own_lines().iter().map(|(tag, _)| tag.as_deref());
        let tags = if faces.is_empty() {
            lines.collect()
        } else {
            faces
        };
        let coloured = tags.into_iter().enumerate();
        let coloured = coloured.filter_map(|(k, tag)| {
            let tag = tag?;
            let is_selected = matches!(look.selected, Some(ScenePick::Tag(of)) if of == tag);
            let colour = if is_selected {
                look.accent
            } else {
                wall_colour(k)
            };
            Some((tag, colour))
        });
        coloured.collect()
    }

    /// What is to be said of the colours, where there are more tags than those: sentences.
    pub(crate) fn colours_say(&self) -> Vec<String> {
        let walls = match self.mesh_alone().map(|mesh| mesh.wall_names().count()) {
            Some(faces) if faces > 0 => faces,
            _ => self
                .own_lines()
                .iter()
                .filter(|(tag, _)| tag.is_some())
                .count(),
        };
        let walls = too_many(walls, TAG_COLOURS.len(), "boundaries");
        let areas = self.mesh().map(MeshView::areas_say).unwrap_or_default();
        walls.into_iter().chain(areas).collect()
    }

    /// Whether the name of `of` stands at a face of its own colour.
    pub(crate) fn is_named_on_faces(&self, of: &ScenePick) -> bool {
        let ScenePick::Tag(tag) = of else {
            return false;
        };
        let mesh = self.mesh_alone();
        mesh.is_some_and(|mesh| mesh.wall_points(tag).is_some())
    }

    /// The lines of the shape and of the marks on the screen in `eye`.
    pub fn lines_seen(&self, eye: &Eye) -> Vec<[Pos2; 2]> {
        let lines = self.own_lines().iter().map(|(_, lines)| lines);
        let lines = lines.chain([&self.all_marks]);
        // (a mesh may have so many that a name finds no place between them anyway)
        let lines = lines
            .filter(|l| l.len() <= MOST_AVOIDED)
            .flat_map(|l| l.iter());
        lines
            .filter_map(|line| Some([eye.project(line.a)?, eye.project(line.b)?]))
            .collect()
    }

    /// The sides of the box in front, each as its corners on the screen in `eye`.
    pub fn sides_in_front(&self, eye: &Eye) -> Vec<[Pos2; 4]> {
        let (Shape::Box(shape), Some((lo, hi))) = (&self.shape, self.bounds()) else {
            return Vec::new();
        };
        let faces = shape.faces.iter().map(|(_, face)| *face);
        faces
            .filter(|face| self.is_front(eye, lo, hi, *face))
            .filter_map(|face| eye.corners(corners(lo, hi, face)))
            .collect()
    }

    /// Why the voxels are not drawn however near they are seen, where that is so.
    pub fn no_voxels(&self) -> Option<&'static str> {
        let Shape::Box(shape) = &self.shape else {
            return None;
        };
        let most = MAX_VOXELS_AWAY * shape.voxel_um;
        let away = shape.bounds.iter().flatten();
        if away.fold(0.0, |far, v| v.abs().max(far)) <= most {
            return None;
        }
        let [lo, hi] = shape.bounds;
        let long = (0..3).any(|k| hi[k] - lo[k] > most);
        Some(if long { TOO_SMALL } else { TOO_FAR })
    }

    /// What of the scene is not drawn yet, where a run gives it.
    pub fn comes_later(&self) -> Option<&'static str> {
        // (the sides of a box around vessels alone have no tag)
        let Shape::Box(shape) = &self.shape else {
            return None;
        };
        let no_tags = shape.faces.iter().all(|(tag, _)| tag.is_none());
        no_tags.then_some(TREES_COME)
    }

    /// The lines between the voxels, where one is wide enough to be drawn in `eye`, `scale` physical
    /// pixels to a point.
    fn voxels(&self, eye: &Eye, scale: f32) -> Option<[Lines; 6]> {
        let Shape::Box(shape) = &self.shape else {
            return None;
        };
        let width = shape.voxel_um as f32 / eye.um_per_point(eye.camera.target) * scale;
        if width.is_nan() || width < VOXEL_PX || self.no_voxels().is_some() {
            return None;
        }
        let voxels = self.voxels_near(shape, eye);
        let mut grid = self.grid.borrow_mut();
        match &*grid {
            Some((of, lines)) if *of == voxels => Some(lines.clone()),
            _ => {
                let lines = grid_of(shape, &voxels);
                *grid = Some((voxels, lines.clone()));
                Some(lines)
            }
        }
    }

    /// The voxels whose lines are drawn in `eye`: all of them, or of too many those around what is
    /// seen.
    fn voxels_near(&self, shape: &BoxShape, eye: &Eye) -> Voxels {
        let all = shape.dims.map(|n| [0, n]);
        if shape.dims.iter().map(|n| u64::from(*n)).sum::<u64>() <= MAX_GRID {
            return all;
        }
        let [lo, hi] = shape.bounds.map(vec);
        let mut seen = [[f32::INFINITY, f32::NEG_INFINITY]; 3];
        for (_, face) in &shape.faces {
            for p in eye.seen_of(corners(lo, hi, *face)) {
                for (axis, [from, to]) in seen.iter_mut().enumerate() {
                    let k = (p[axis] - lo[axis]) / shape.voxel_um as f32;
                    (*from, *to) = (from.min(k), to.max(k));
                }
            }
        }
        let middle = (eye.camera.target - lo) / shape.voxel_um as f32;
        std::array::from_fn(|axis| {
            let ([from, to], count) = (seen[axis], shape.dims[axis]);
            if from > to {
                return [0, 0];
            }
            let middle = middle[axis].clamp(from, to);
            let step = GRID_STEP as f32;
            let from = (from.max(middle - GRID_REACH) / step).floor().max(0.0);
            let to = (to.min(middle + GRID_REACH) / step).ceil().max(0.0);
            [from, to].map(|k| (k as u32).saturating_mul(GRID_STEP).min(count))
        })
    }

    /// Whether `face` is seen from outside in `eye`.
    fn is_front(&self, eye: &Eye, lo: Vec3, hi: Vec3, face: Face) -> bool {
        let on = corners(lo, hi, face)[0];
        let to = match eye.camera.projection {
            Projection::Perspective { .. } => on - eye.camera.eye,
            Projection::Orthographic { .. } => eye.forward(),
        };
        to.dot(outwards(face)) < 0.0
    }

    /// The layers that draw it as `look` says, and whether the voxels are among them. They are
    /// drawn on the faces in front of `eye`, or from within the box on the walls that are near
    /// enough. Without an eye, as over a result, they are not, and the
    /// lines are on top of all else: the faces of a result are opaque, and at one depth with the
    /// box's edges.
    pub fn layers(&self, look: &Look<'_>, eye: Option<&Eye>) -> (Vec<Layer>, bool) {
        let mut layers = Vec::new();
        let old = self.mesh.as_ref().is_some_and(|(_, old)| *old);
        let dimmed = |dims: bool| if dims { DIMMED } else { 1.0 };
        // (the mesh of the scene as it was dims alone where the scene itself is drawn over it)
        let opacity = dimmed(look.stale || (old && self.mesh_alone().is_some()));
        // the edges of a 3D mesh stand for it over a result, whose faces are opaque
        let mut own = self.own_lines();
        if let (Some(mesh), Some(_)) = (self.mesh(), eye) {
            let selected = match look.selected {
                Some(ScenePick::Tag(tag)) => Some(tag.as_str()),
                _ => None,
            };
            layers.push(Layer {
                id: LAYERS,
                visible: true,
                kind: mesh.layer(dimmed(look.stale || old), selected, look.accent),
            });
            if !mesh.is_flat {
                own = &self.lines;
            }
        }
        let around = self
            .mesh_alone()
            .filter(|mesh| !mesh.is_flat && eye.is_some());
        let mut add = |segments: &Lines, colour: Color32, width: f32, faint: f32| {
            if segments.is_empty() {
                return;
            }
            let rgba = |colour: Color32| egui::Rgba::from(colour).to_array();
            let halo = (faint == 1.0).then(|| {
                let [.., alpha] = egui::Rgba::from(MARK_HALO).to_array();
                ([0.0, 0.0, 0.0, alpha], (width + 2.0) * look.scale)
            });
            layers.push(Layer {
                id: LAYERS + layers.len() as LayerId,
                visible: true,
                kind: LayerKind::Lines(LinesLayer {
                    segments: segments.clone(),
                    colour: LineColour::Fixed(rgba(colour)),
                    width_px: width * look.scale,
                    halo,
                    opacity: opacity * faint,
                    on_top: eye.is_none(),
                }),
            });
        };
        if let Some(mesh) = around {
            // (the letters of the axes stand at it)
            add(
                &edges(mesh.bounds.0, mesh.bounds.1).into(),
                VIEW_BOUNDS,
                VOXEL,
                0.8,
            );
        }
        let grid = eye.and_then(|eye| Some((eye, self.voxels(eye, look.scale)?)));
        let mut sides = 0;
        if let (Some((eye, grid)), Shape::Box(shape), Some((lo, hi))) =
            (&grid, &self.shape, self.bounds())
        {
            // (from within the box its walls are seen, each at a distance of its own)
            let at = eye.camera.eye;
            let within = lo.cmple(at).all() && at.cmple(hi).all();
            for ((_, face), lines) in shape.faces.iter().zip(grid) {
                let shown = if within {
                    let wall = if face.high { hi } else { lo }[face.axis];
                    let away = (wall - eye.camera.eye[face.axis]).abs();
                    shape.voxel_um as f32 / eye.um_per_point_at(away) * look.scale >= VOXEL_PX
                } else {
                    self.is_front(eye, lo, hi, *face)
                };
                if shown {
                    add(lines, VIEW_BOUNDS, VOXEL, 0.8);
                    sides += 1;
                }
            }
        }
        let voxels = sides > 0;
        for (k, (tag, lines)) in own.iter().enumerate() {
            // (the edges of a box are of no tag)
            let colour = tag.as_ref().map_or(TAG_COLOURS[7], |_| wall_colour(k));
            add(lines, colour, EDGE, 1.0);
        }
        add(&self.all_marks, TAG_COLOURS[2], MARK, 1.0);
        if let Some(of) = look.selected
            && let Some(lines) = self.outline_of(of)
        {
            // (its circles lie close together)
            let width = match of {
                ScenePick::Tag(_) => SELECTED,
                ScenePick::Region(_) => SELECTED_MARK,
            };
            add(&lines, look.accent, width, 1.0);
        }
        (layers, voxels)
    }

    fn mark(&self, at: &At) -> Option<(usize, &Mark)> {
        self.marks.iter().enumerate().find(|(_, m)| m.at == *at)
    }

    /// The lines around the part `of`; none where it is not drawn.
    fn outline_of(&self, of: &ScenePick) -> Option<Lines> {
        match (of, &self.shape) {
            (ScenePick::Region(at), _) => self.mark(at).map(|(i, _)| self.mark_lines[i].clone()),
            (ScenePick::Tag(tag), Shape::Box(shape)) => {
                let (lo, hi) = self.bounds()?;
                let faces: Vec<Face> = faces_of(shape, tag).collect();
                if faces.len() == 6 {
                    return Some(self.lines[0].1.clone());
                }
                let lines = faces
                    .iter()
                    .flat_map(|face| around(&corners(lo, hi, *face)).collect::<Vec<_>>());
                let lines: Lines = lines.collect();
                (!lines.is_empty()).then_some(lines)
            }
            (ScenePick::Tag(tag), _) => {
                let mut lines = self.own_lines().iter();
                let lines = lines.find(|(of, _)| of.as_ref() == Some(tag));
                lines.map(|(_, lines)| lines.clone())
            }
        }
    }

    /// The sides of the box with the tag of `of`, of several those in front, each as its corners on
    /// the screen in `eye`.
    pub fn sides(&self, of: &ScenePick, eye: &Eye) -> Vec<[Pos2; 4]> {
        let (ScenePick::Tag(tag), Shape::Box(shape), Some((lo, hi))) =
            (of, &self.shape, self.bounds())
        else {
            return Vec::new();
        };
        let all = faces_of(shape, tag).count() > 1;
        faces_of(shape, tag)
            .filter(|face| !all || self.is_front(eye, lo, hi, *face))
            .filter_map(|face| eye.corners(corners(lo, hi, face)))
            .collect()
    }

    /// What is under `at` in `eye`. The outline of a mark within reach comes first, since the faces
    /// before it are seen through, and of several the one in front; then the nearest face, or the
    /// nearest wall of 2D lobules.
    pub fn pick(&self, eye: &Eye, at: Pos2) -> Option<ScenePick> {
        if !eye.rect.contains(at) {
            return None;
        }
        // (the least by the first number)
        let least =
            |found: &mut Option<(f32, ScenePick)>, by: f32, what: &dyn Fn() -> ScenePick| {
                if found.as_ref().is_none_or(|(least, _)| by < *least) {
                    *found = Some((by, what()));
                }
            };
        let mut found = None;
        for (mark, lines) in self.marks.iter().zip(&self.mark_lines) {
            for line in lines.iter() {
                if let Some((distance, depth)) = beside(eye, at, line)
                    && distance <= REACH
                {
                    least(&mut found, depth, &|| ScenePick::Region(mark.at.clone()));
                }
            }
        }
        if let Some((_, pick)) = found {
            return Some(pick);
        }
        match &self.shape {
            Shape::Box(shape) => {
                let (lo, hi) = self.bounds()?;
                let (from, to) = eye.ray(at);
                for (tag, face) in &shape.faces {
                    // (no boundary is of one without a tag)
                    let Some(tag) = tag else { continue };
                    let plane = if face.high { hi } else { lo }[face.axis];
                    let t = (plane - from[face.axis]) / to[face.axis];
                    let hit = from + to * t;
                    let others = [(face.axis + 1) % 3, (face.axis + 2) % 3];
                    let inside = others.iter().all(|k| (lo[*k]..=hi[*k]).contains(&hit[*k]));
                    if t.is_finite() && t > 0.0 && inside {
                        least(&mut found, t, &|| ScenePick::Tag(tag.clone()));
                    }
                }
            }
            Shape::Lobules(_) | Shape::None(_) => {
                if let Some(mesh) = self.mesh_alone().filter(|mesh| !mesh.is_flat) {
                    let (from, to) = eye.ray(at);
                    return mesh.pick(from, to).map(|tag| ScenePick::Tag(tag.into()));
                }
                for (tag, lines) in self.own_lines() {
                    let Some(tag) = tag else { continue };
                    for line in lines.iter() {
                        if let Some((distance, _)) = beside(eye, at, line)
                            && distance <= REACH
                        {
                            least(&mut found, distance, &|| ScenePick::Tag(tag.clone()));
                        }
                    }
                }
            }
        }
        found.map(|(_, pick)| pick)
    }

    /// What the part `of` is called; none where it is not drawn.
    pub fn name(&self, of: &ScenePick) -> Option<String> {
        match of {
            ScenePick::Tag(tag) => {
                let faces = self.mesh_alone().and_then(|mesh| mesh.wall_points(tag));
                if faces.is_none() {
                    self.outline_of(of)?;
                }
                Some(tag.clone())
            }
            ScenePick::Region(at) => {
                let (_, mark) = self.mark(at)?;
                Some(match (at.pointer.as_str(), mark.name.as_str()) {
                    ("/voxel/exclusive", _) => "exclusive cells".into(),
                    (_, "") => "no name".into(),
                    (_, name) => name.into(),
                })
            }
        }
    }

    /// The point of the part `of` in `eye` that its name stands beside, and the direction it is best
    /// to be in: the middle of a side of the box, out of the box; or the highest point of its lines,
    /// up. Of a part that is cut off by the edge of the view it is a point that is seen; none where
    /// nothing of it is.
    pub fn name_at(&self, of: &ScenePick, eye: &Eye) -> Option<(Pos2, Vec2)> {
        let up = egui::vec2(0.0, -1.0);
        if let (ScenePick::Tag(tag), Shape::Box(shape)) = (of, &self.shape) {
            let (lo, hi) = self.bounds()?;
            let faces = faces_of(shape, tag).map(|face| {
                let side = corners(lo, hi, face);
                let middle = (side[0] + side[2]) * 0.5;
                (side, middle, self.is_front(eye, lo, hi, face))
            });
            // (of several the one in front that is nearest)
            let mut faces: Vec<_> = faces.collect();
            faces.sort_by(|(_, p, f), (_, q, g)| {
                let depths = eye.depth(*p).total_cmp(&eye.depth(*q));
                g.cmp(f).then(depths)
            });
            let mut seen = faces.into_iter();
            let at = seen.find_map(|(side, middle, _)| eye.seen_near(side, middle))?;
            let out = eye.project((lo + hi) * 0.5).map(|middle| at - middle);
            return Some((at, out.filter(|out| out.length() > 1.0).unwrap_or(up)));
        }
        if let (ScenePick::Tag(tag), Some(mesh)) = (of, self.mesh_alone())
            && let Some(points) = mesh.wall_points(tag)
        {
            // what is seen of the wall, and of that the middle
            let seen = points.iter().filter_map(|p| {
                let at = eye.project(*p).filter(|at| eye.rect.contains(*at))?;
                let (from, to) = eye.ray(at);
                (mesh.pick(from, to) == Some(tag)).then_some(at)
            });
            let seen: Vec<Pos2> = seen.collect();
            let sum = seen.iter().fold(Vec2::ZERO, |sum, p| sum + p.to_vec2());
            let middle = (sum / seen.len().max(1) as f32).to_pos2();
            let far = |p: &Pos2| p.distance_sq(middle);
            let at = seen.into_iter().min_by(|a, b| far(a).total_cmp(&far(b)))?;
            return Some((at, up));
        }
        let lines = self.outline_of(of)?;
        // (one vein of several is enough: the first)
        let one = match &self.shape {
            Shape::Lobules(lobules) => {
                let mut chains = lobules.chains.iter();
                let of_tag = |(tag, _): &&(String, _)| *of == ScenePick::Tag(tag.clone());
                chains
                    .find(of_tag)
                    .map_or(0, |(_, points)| points.len() - 1)
            }
            _ => lines.len(),
        };
        let highest = |lines: &[Segment]| {
            let seen = lines.iter().filter_map(|line| {
                let line = [eye.project(line.a)?, eye.project(line.b)?];
                cut(eye.rect, line)
            });
            seen.flatten().min_by(|a, b| a.y.total_cmp(&b.y))
        };
        // (one that is not in the view has no name in it: another one may be)
        let highest = highest(&lines[..one]).or_else(|| highest(&lines))?;
        Some((highest, up))
    }

    /// The handles of the mark at `at` in `eye`; one whose axis points at the eye has none, since it
    /// could not be dragged along it.
    pub fn handles(&self, at: &At, eye: &Eye) -> Vec<Handle> {
        let Some((_, mark)) = self.mark(at) else {
            return Vec::new();
        };
        let sides = (0..6).map(|i| (i / 2, i % 2 == 1));
        let handles = sides.map(|(axis, high)| match mark.outline {
            Outline::Cuboid { min, max } => {
                let mut on = vec(min).midpoint(vec(max));
                on[axis] = if high { max } else { min }[axis] as f32;
                Handle {
                    number: at.child(if high { "max_um" } else { "min_um" }).child(axis),
                    name: format!(
                        "Drag the {} {} side of {}",
                        if high { "upper" } else { "lower" },
                        ["x", "y", "z"][axis],
                        mark.name
                    ),
                    at: on,
                    along: Vec3::from(std::array::from_fn(|k| f32::from(u8::from(k == axis)))),
                    value: if high { max } else { min }[axis],
                    least: if high { min[axis] } else { f64::NEG_INFINITY },
                    most: if high { f64::INFINITY } else { max[axis] },
                }
            }
            Outline::Ellipsoid {
                center,
                semiaxes,
                axes,
                sphere,
            } => {
                let along = vec(axes[axis]) * if high { 1.0 } else { -1.0 };
                Handle {
                    number: match sphere {
                        true => at.child("radius_um"),
                        false => at.child("semiaxes_um").child(axis),
                    },
                    name: format!(
                        "Drag semiaxis {} at its {} end",
                        axis + 1,
                        if high { "upper" } else { "lower" }
                    ),
                    at: vec(center) + along * semiaxes[axis] as f32,
                    along,
                    value: semiaxes[axis],
                    least: 0.0,
                    most: f64::INFINITY,
                }
            }
        });
        handles
            .filter(|handle| handle.can_be_dragged(eye))
            .collect()
    }
}

fn faces_of<'a>(shape: &'a BoxShape, tag: &'a str) -> impl Iterator<Item = Face> + 'a {
    let faces = shape
        .faces
        .iter()
        .filter(move |(name, _)| name.as_deref() == Some(tag));
    faces.map(|(_, face)| *face)
}

/// How far `line` is from `at` on the screen, and how far in front of the camera there; none for
/// one that is behind it.
fn beside(eye: &Eye, at: Pos2, line: &Segment) -> Option<(f32, f32)> {
    let (distance, t) = from_line(at, eye.project(line.a)?, eye.project(line.b)?);
    Some((distance, eye.depth(line.a.lerp(line.b, t))))
}

/// A handle that changes one number of a mark along an axis.
#[derive(Clone, Debug)]
pub struct Handle {
    /// The place of the number.
    pub number: At,
    /// What it does.
    pub name: String,
    /// Where it is.
    pub at: Vec3,
    /// The direction in which the number grows, of length 1.
    along: Vec3,
    value: f64,
    /// What the number stays between.
    least: f64,
    most: f64,
}

impl Handle {
    fn can_be_dragged(&self, eye: &Eye) -> bool {
        // (sideways to the ray by a tenth of its length)
        let to = match eye.camera.projection {
            Projection::Perspective { .. } => (self.at - eye.camera.eye).normalize_or_zero(),
            Projection::Orthographic { .. } => eye.forward(),
        };
        eye.project(self.at).is_some() && to.cross(self.along).length() > 0.1
    }

    /// How far along its axis from where it is the pointer at `at` is; none where the two do not
    /// meet.
    pub fn along(&self, eye: &Eye, at: Pos2) -> Option<f64> {
        let (from, to) = eye.ray(at);
        let between = self.at - from;
        let cos = self.along.dot(to);
        let far = (cos * between.dot(to) - between.dot(self.along)) / (1.0 - cos * cos);
        far.is_finite().then_some(f64::from(far))
    }

    /// The number once the handle is moved by `by` um, to the digit that is seen in `eye` and
    /// within its bounds; the one it had, with all its digits, where the way is less than such a
    /// digit. None where there is no such number.
    pub fn moved(&self, eye: &Eye, by: f64) -> Option<f64> {
        let step = f64::from(eye.um_per_point(self.at));
        let step = 10f64.powf(step.log10().floor());
        if !(step.is_finite() && step > 0.0 && by.is_finite()) {
            return None;
        }
        if (by / step).round() == 0.0 {
            return Some(self.value);
        }
        let steps = ((self.value + by) / step).round();
        // (not on the bound: a side of nothing is no shape)
        let steps = steps
            .min((self.most / step).ceil() - 1.0)
            .max((self.least / step).floor() + 1.0);
        let digits = (-step.log10()).round().clamp(0.0, 12.0) as usize;
        let number: f64 = format!("{:.*}", digits, steps * step).parse().ok()?;
        let within = number.is_finite() && number > self.least && number < self.most;
        within.then_some(number)
    }
}

/// `study` with `number` at `at`: what of it a scene draws, for the while of a drag.
pub fn with_number(study: &Value, at: &At, number: f64) -> Value {
    let mut out = json!({"voxel": study["voxel"]});
    debug_assert_eq!(at.part, Part::Study);
    if let Some(there) = out.pointer_mut(&at.pointer) {
        *there = json!(number);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a_box(voxel_um: f64, dims: [u32; 3], names: [&str; 6]) -> SceneView {
        let faces = names.iter().enumerate().map(|(i, name)| {
            let (axis, high) = (i / 2, i % 2 == 1);
            (Some((*name).to_owned()), Face { axis, high })
        });
        SceneView::new(Shape::Box(BoxShape {
            bounds: [[0.0; 3], dims.map(|n| f64::from(n) * voxel_um)],
            voxel_um,
            dims,
            faces: faces.collect(),
        }))
    }

    const NAMES: [&str; 6] = ["x_min", "x_max", "y_min", "y_max", "z_min", "z_max"];

    fn look() -> Look<'static> {
        Look {
            selected: None,
            accent: TAG_COLOURS[1],
            scale: 1.0,
            stale: false,
        }
    }

    fn eye(target: Vec3, distance: f32) -> Eye {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        Eye::new(Camera::orbit(target, distance, 0.7, 0.45), rect)
    }

    #[test]
    fn a_ray_goes_through_the_point_it_was_seen_at() {
        let view = eye(Vec3::splat(50.0), 300.0);
        for p in [Vec3::ZERO, Vec3::new(100.0, 20.0, 80.0)] {
            let (from, to) = view.ray(view.project(p).unwrap());
            assert!((p - from).cross(to).length() < 0.05, "{p}");
        }
        let camera = Camera::slice(voxstrata_render::Axis::Z, Vec3::new(5.0, 6.0, 0.0), 100.0);
        let view = Eye::new(camera, view.rect);
        let p = Vec3::new(-20.0, 30.0, 0.0);
        let (from, to) = view.ray(view.project(p).unwrap());
        assert!((p - from).cross(to).length() < 0.05);
    }

    #[test]
    fn the_nearest_face_is_picked_and_not_one_behind_it() {
        let scene = a_box(10.0, [10, 10, 10], NAMES);
        let view = eye(Vec3::splat(50.0), 400.0);
        for (p, tag) in [
            (Vec3::new(100.0, 50.0, 50.0), "x_max"),
            (Vec3::new(50.0, 100.0, 50.0), "y_max"),
            (Vec3::new(50.0, 50.0, 100.0), "z_max"),
        ] {
            let at = view.project(p).unwrap();
            assert_eq!(scene.pick(&view, at), Some(ScenePick::Tag(tag.into())));
        }
        assert_eq!(scene.pick(&view, Pos2::new(1.0, 1.0)), None);
        assert_eq!(scene.pick(&view, Pos2::new(-50.0, 300.0)), None);
    }

    #[test]
    fn a_mark_is_picked_by_its_outline_and_the_face_beside_it() {
        let mut scene = a_box(10.0, [10, 10, 10], NAMES);
        scene.set_marks(&json!({"voxel": {"initial_states": [
            {"id": "a", "center_um": [50, 50, 50], "radius_um": 30}
        ]}}));
        let view = eye(Vec3::splat(50.0), 400.0);
        let on = view.project(Vec3::new(50.0, 50.0, 80.0)).unwrap();
        let first = At::new(Part::Study, "/voxel/initial_states/0");
        assert_eq!(scene.pick(&view, on), Some(ScenePick::Region(first)));
        let off = view.project(Vec3::new(5.0, 95.0, 100.0)).unwrap();
        assert_eq!(scene.pick(&view, off), Some(ScenePick::Tag("z_max".into())));
    }

    #[test]
    fn a_bath_is_marked_all_around() {
        let scene = a_box(10.0, [10, 10, 10], ["bath"; 6]);
        let bath = ScenePick::Tag("bath".into());
        assert_eq!(scene.outline_of(&bath).unwrap().len(), 12);
        assert_eq!(scene.outline_of(&ScenePick::Tag("x_min".into())), None);
        assert_eq!(scene.name(&ScenePick::Tag("x_min".into())), None);
    }

    /// Over a result all of it is on top and in its place: at the depth of the result's faces the
    /// lines would break up.
    #[test]
    fn over_a_result_the_lines_are_on_top_and_in_their_place() {
        let scene = a_box(10.0, [80, 10, 10], NAMES);
        let side = ScenePick::Tag("y_max".into());
        let look = Look {
            selected: Some(&side),
            ..look()
        };
        let drawn = |eye: Option<&Eye>| -> Vec<(bool, f32)> {
            let (layers, _) = scene.layers(&look, eye);
            let lines = layers.iter().filter_map(|layer| match &layer.kind {
                LayerKind::Lines(lines) => Some(lines),
                _ => None,
            });
            let highest = |lines: &LinesLayer| {
                let y = lines.segments.iter().map(|s| s.a.y).reduce(f32::max);
                (lines.on_top, y.unwrap())
            };
            lines.map(highest).collect()
        };
        assert_eq!(drawn(None), [(true, 100.0); 2]);
        let far = eye(Vec3::new(400.0, 50.0, 50.0), 1e5);
        assert_eq!(drawn(Some(&far)), [(false, 100.0); 2]);
    }

    /// Of a box of many voxels the lines in view are drawn, and no more than a bound.
    #[test]
    fn a_long_box_has_the_lines_between_the_voxels_in_view() {
        let scene = a_box(1.0, [400_000, 3, 3], NAMES);
        for middle in [100.0, 200_000.0, 399_900.0f32] {
            let view = eye(Vec3::new(middle, 1.5, 3.0), 60.0);
            let (layers, drawn) = scene.layers(&look(), Some(&view));
            assert!(drawn, "at {middle}");
            let lines = layers.iter().filter_map(|layer| match &layer.kind {
                LayerKind::Lines(lines) if lines.width_px == VOXEL => Some(&lines.segments),
                _ => None,
            });
            let lines: Vec<Segment> = lines.flat_map(|s| s.iter().copied()).collect();
            assert!(lines.len() < 200_000, "{}", lines.len());
            // every line across x that is seen on the top of the box
            for k in -10..=10 {
                let x = middle + k as f32;
                let at = |s: &Segment| s.a.x == x && s.b.x == x && s.a.z == 3.0 && s.b.z == 3.0;
                assert!(lines.iter().any(at), "no line at {x}");
            }
        }
    }

    #[test]
    fn the_voxels_of_a_very_long_box_are_not_made() {
        let scene = a_box(1.0, [4_000_000_000, 1, 1], NAMES);
        let near = eye(Vec3::ZERO, 10.0);
        assert!(!scene.layers(&look(), Some(&near)).1);
        // seen from afar they are not even asked for
        let scene = a_box(1.0, [1000, 1000, 1000], NAMES);
        let far = eye(Vec3::splat(500.0), 3000.0);
        assert!(!scene.layers(&look(), Some(&far)).1 && scene.grid.borrow().is_none());
        // half as wide on a screen of twice the pixels is as wide
        let top = Vec3::new(500.0, 500.0, 1000.0);
        let view = eye(top, 200.0);
        let width = 1.0 / view.um_per_point(top);
        let scale = |px: f32| Look {
            scale: px / width,
            ..look()
        };
        assert!(!scene.layers(&scale(3.9), Some(&view)).1);
        assert!(scene.layers(&scale(4.1), Some(&view)).1);
        // from within the box the walls are seen, here too far away for their voxels
        let within = eye(Vec3::splat(500.0), 200.0);
        assert!(!scene.layers(&scale(4.1), Some(&within)).1);
        let near = eye(Vec3::new(500.0, 500.0, 950.0), 20.0);
        let (layers, drawn) = scene.layers(&look(), Some(&near));
        // (the edges, and the one wall that is near)
        assert_eq!((layers.len(), drawn), (2, true));
    }

    #[test]
    fn a_number_that_is_dragged_is_one_the_study_takes() {
        let view = eye(Vec3::splat(50.0), 400.0);
        let handle = |value: f64, least: f64, most: f64| Handle {
            number: At::new(Part::Study, "/voxel/exclusive/semiaxes_um/0"),
            name: String::new(),
            at: Vec3::splat(50.0),
            along: Vec3::X,
            value,
            least,
            most,
        };
        // (a point is some 0.56 um: to a tenth)
        let axis = handle(30.0, 0.0, f64::INFINITY);
        assert_eq!(axis.moved(&view, 12.3456), Some(42.3));
        assert_eq!(axis.moved(&view, -500.0), Some(0.1));
        // (what is not moved as far as can be seen keeps its digits)
        let fine = handle(30.123, 0.0, f64::INFINITY);
        assert_eq!(fine.moved(&view, 0.04), Some(30.123));
        assert_eq!(fine.moved(&view, -0.06), Some(30.1));
        let side = handle(30.0, f64::NEG_INFINITY, 40.0);
        assert_eq!(side.moved(&view, 500.0), Some(39.9));
        assert_eq!(side.moved(&view, -50.0), Some(-20.0));
        assert_eq!(axis.moved(&view, f64::NAN), None);
        assert_eq!(handle(30.0, 40.0, 40.0).moved(&view, 1.0), None);
    }
}

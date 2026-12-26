//! A mesh made ready to be drawn and picked, away from the window's thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::Color32;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use voxstrata_data::mesh::FemMesh;
use voxstrata_doc::builder::facts::MeshTag;
use voxstrata_doc::format::format_count;
use voxstrata_pipeline::mesh::{MeshInput, MeshMaker};
use voxstrata_render::{
    Colormap, EdgeStyle, FEM_TAGS, FemGeometry, FemId, FemLayer, FemLayout, LayerKind, Scale,
    Segment,
};
use voxstrata_ui::tokens::{AREA_COLOURS, MESH_BODY, TAG_COLOURS};

use crate::geometry::area_swatch;

/// The mesh, in the renderer of the scene.
pub(crate) const FEM: FemId = 1;

/// The triangles that are looked at together for a pick.
const TOGETHER: usize = 64;

/// The most points of a wall among which that for its name is sought: each is looked for from the
/// eye, in every frame.
const NAMED: usize = 48;

/// The most lines drawn of the edges of a 3D mesh.
const MAX_EDGES: usize = 200_000;

/// The share of a tag's colour in a face that is tinted (`TINT` of the renderer's `fem.wgsl`).
const TINT: f32 = 0.5;

/// The colour of the wall number `k`: grey past those there are colours for.
pub(crate) fn wall_colour(k: usize) -> Color32 {
    TAG_COLOURS.get(k).copied().unwrap_or(MESH_BODY)
}

/// What is said where `count` tags, called `what`, are more than the `colours` there are; none
/// where they are not.
pub(crate) fn too_many(count: usize, colours: usize, what: &str) -> Option<String> {
    (count > colours).then(|| {
        format!("Only {colours} of the {count} {what} have a colour. The others are grey.")
    })
}

/// The areas of a mesh, in 3D its volumes, where it has more than one.
#[derive(Serialize, Deserialize)]
struct Areas {
    names: Vec<String>,
    /// How many of them have a colour, the first ones.
    coloured: usize,
    /// The bit of the first in the tags of the faces, after those of the walls.
    first: usize,
    /// Whether one that has a colour has no face with it: it lies inside, or walls have its faces.
    hidden: bool,
}

/// Finds the areas of `mesh` and notes them in the tags of the faces of `geometry`, whose walls
/// come first there: a face of both is drawn as that of the wall.
fn areas(mesh: &FemMesh, geometry: &mut FemGeometry) -> Option<Areas> {
    if mesh.cell_tags.len() < 2 {
        return None;
    }
    let bits = FEM_TAGS as usize;
    // (in 2D the walls are lines)
    let first = if mesh.dim == 2 {
        0
    } else {
        mesh.facet_tags.len().min(bits)
    };
    let coloured = mesh.cell_tags.len();
    let coloured = coloured.min(AREA_COLOURS.len()).min(bits - first);
    let mut of = vec![0u32; mesh.cells.len()];
    for (k, (_, cells)) in mesh.cell_tags.iter().take(coloured).enumerate() {
        for cell in cells {
            of[*cell as usize] |= 1 << (first + k);
        }
    }
    for (tags, cell) in geometry.tags.iter_mut().zip(&geometry.cell_of) {
        *tags |= of[*cell as usize];
    }
    let outside = geometry.tags.iter().take(geometry.boundary as usize);
    let seen = outside.fold(0, |seen, tags| seen | (tags & tags.wrapping_neg()));
    Some(Areas {
        names: mesh
            .cell_tags
            .iter()
            .map(|(name, _)| name.clone())
            .collect(),
        coloured,
        first,
        hidden: (0..coloured).any(|k| seen & (1 << (first + k)) == 0),
    })
}

/// Triangles that lie close to each other: the box around them.
#[derive(Serialize, Deserialize)]
struct Pile {
    low: Vec3,
    high: Vec3,
    triangles: Vec<u32>,
}

/// The number of the next mesh.
fn next_number() -> u64 {
    static NUMBER: AtomicU64 = AtomicU64::new(1);
    NUMBER.fetch_add(1, Ordering::Relaxed)
}

/// A mesh as it is drawn. (It crosses from the page's worker as it is, but for its number.)
#[derive(Serialize, Deserialize)]
pub(crate) struct MeshView {
    /// Another one for each mesh.
    #[serde(skip, default = "next_number")]
    pub(crate) number: u64,
    pub(crate) geometry: FemGeometry,
    /// How that is laid out for the renderer: made here, away from the window's thread.
    pub(crate) layout: Option<FemLayout>,
    pub(crate) is_flat: bool,
    /// All tags, those of the walls first.
    pub(crate) tags: Vec<MeshTag>,
    /// The walls in 2D by their tags; in 3D the edges of the mesh, as one piece without a tag.
    pub(crate) lines: Vec<(Option<String>, Arc<[Segment]>)>,
    /// The lower and the upper corner, um.
    pub(crate) bounds: (Vec3, Vec3),
    /// The tags of the walls in 3D, each with points of it.
    walls: Vec<(String, Vec<Vec3>)>,
    areas: Option<Areas>,
    piles: Vec<Pile>,
    cells: usize,
}

impl MeshView {
    /// `mesh`, ready to be drawn; or why it cannot be, as a sentence.
    pub(crate) async fn new(mesh: &FemMesh) -> Result<MeshView, String> {
        let is_flat = mesh.dim == 2;
        let maker = MeshMaker::new(Arc::new(MeshInput::new(mesh)));
        let shape = maker.surface().await;
        let shape = shape.map_err(|e| format!("The mesh cannot be drawn: {e}."))?;
        let mut geometry = shape.geometry;
        let areas = areas(mesh, &mut geometry);
        let at = |i: u32| Vec3::from(geometry.positions[i as usize]);
        let line = |[a, b]: [Vec3; 2], normal: Vec3| Segment {
            a,
            b,
            value: 0.0,
            normal,
        };
        let names = mesh.facet_tags.iter().map(|(name, _)| name);
        let lines = if is_flat {
            let walls = names.zip(shape.outlines).map(|(name, wall)| {
                let wall = wall
                    .into_iter()
                    .map(|ends| line(ends.map(Vec3::from), Vec3::Z));
                (Some(name.clone()), wall.collect())
            });
            walls.collect()
        } else {
            let edges = geometry.edges.iter().take(MAX_EDGES);
            let edges = edges.map(|ends| line(ends.map(at), Vec3::ZERO));
            vec![(None, edges.collect())]
        };
        let walls = mesh.facet_tags.iter().filter(|_| !is_flat);
        let walls = walls.map(|(name, faces)| {
            // (from all over it, whatever order its faces are in)
            let spread = |k: usize| &faces[k.wrapping_mul(0x9e37_79b1) % faces.len()];
            let points = (0..NAMED.min(faces.len())).map(|k| {
                let [a, b, c] = spread(k).map(at);
                (a + b + c) / 3.0
            });
            (name.clone(), points.collect())
        });
        let of = |tags: usize, name: &String, dim| MeshTag {
            name: name.clone(),
            dim: if tags == 0 { dim - 1 } else { dim },
        };
        let tags = (mesh
            .facet_tags
            .iter()
            .map(|(name, _)| of(0, name, mesh.dim)))
        .chain(mesh.cell_tags.iter().map(|(name, _)| of(1, name, mesh.dim)));
        let [low, high] = mesh.bounds().map(|p| Vec3::from(p.map(|x| x as f32)));
        Ok(MeshView {
            number: next_number(),
            is_flat,
            tags: tags.collect(),
            lines,
            bounds: (low, high),
            walls: walls.collect(),
            areas,
            piles: if is_flat {
                Vec::new()
            } else {
                piles(&geometry)
            },
            cells: mesh.cells.len(),
            layout: FemLayout::of(&geometry),
            geometry,
        })
    }

    /// What it consists of, in words.
    pub(crate) fn says(&self) -> String {
        let what = if self.is_flat {
            "triangle"
        } else {
            "tetrahedron"
        };
        let count = format_count(self.cells as u64);
        match (self.cells, self.is_flat) {
            (1, _) => format!("1 {what}"),
            (_, true) => format!("{count} triangles"),
            (_, false) => format!("{count} tetrahedra"),
        }
    }

    /// The names of its walls where they are faces, which are drawn in the colours of their tags.
    pub(crate) fn wall_names(&self) -> impl Iterator<Item = &str> {
        self.walls.iter().map(|(name, _)| name.as_str())
    }

    /// The areas, in 3D the volumes, where there are several, each with the colour its faces have.
    pub(crate) fn area_colours(&self) -> impl Iterator<Item = (&str, Color32)> {
        self.areas.iter().flat_map(|areas| {
            areas.names.iter().enumerate().map(|(k, name)| {
                let colour = AREA_COLOURS.get(k).filter(|_| k < areas.coloured);
                let colour = colour.map(|colour| area_swatch(*colour, TINT, MESH_BODY));
                (name.as_str(), colour.unwrap_or(MESH_BODY))
            })
        })
    }

    /// What the parts of [`MeshView::area_colours`] are called.
    pub(crate) fn areas_are(&self) -> &'static str {
        if self.is_flat { "Areas" } else { "Volumes" }
    }

    /// What is to be said of the colours of the areas, sentences.
    pub(crate) fn areas_say(&self) -> Vec<String> {
        let Some(areas) = &self.areas else {
            return Vec::new();
        };
        let what = if self.is_flat { "areas" } else { "volumes" };
        let many = too_many(areas.names.len(), areas.coloured, what);
        let hidden = areas.hidden.then(|| {
            format!("Some {what} show no face: they lie inside, or a boundary has their faces.")
        });
        many.into_iter().chain(hidden).collect()
    }

    /// The points of the wall `tag` among which that for its name is: middles of its faces.
    pub(crate) fn wall_points(&self, tag: &str) -> Option<&[Vec3]> {
        let mut walls = self.walls.iter();
        walls
            .find(|(name, _)| name == tag)
            .map(|(_, points)| &points[..])
    }

    /// The layer that draws it at `opacity`, the wall `selected` in the colour `accent`.
    pub(crate) fn layer(&self, opacity: f32, selected: Option<&str>, accent: Color32) -> LayerKind {
        let rgba = |colour: Color32| egui::Rgba::from(colour).to_array();
        let walls = self.wall_names().enumerate().map(|(k, name)| {
            rgba(match selected == Some(name) {
                true => accent,
                false => wall_colour(k),
            })
        });
        let first = self.areas.as_ref().map_or(usize::MAX, |areas| areas.first);
        let coloured = self.areas.as_ref().map_or(0, |areas| areas.coloured);
        let areas = AREA_COLOURS[..coloured].iter().map(|colour| rgba(*colour));
        let colours = walls.take(first).chain(areas);
        LayerKind::Fem(FemLayer {
            fem: FEM,
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::default(),
            edges: EdgeStyle::All,
            tags_shown: u32::MAX,
            tag_tint: !self.is_flat || self.areas.is_some(),
            tag_colours: colours.collect(),
            lit: !self.is_flat,
            opacity,
            clip: None,
            missing: rgba(MESH_BODY),
            on_surface: false,
        })
    }

    /// The tag of the face in front along the ray from `from` in the direction `to`; none where that
    /// has none, or there is no face. In 2D there are no faces to pick.
    pub(crate) fn pick(&self, from: Vec3, to: Vec3) -> Option<&str> {
        let mut nearest = (f32::INFINITY, None);
        let over = to.recip();
        for pile in &self.piles {
            let (a, b) = ((pile.low - from) * over, (pile.high - from) * over);
            let (enters, leaves) = (a.min(b).max_element(), a.max(b).min_element());
            // (one that is flat across an axis the ray runs along gives no number: it is looked at)
            if leaves < enters.max(0.0) || enters > nearest.0 {
                continue;
            }
            for &i in &pile.triangles {
                let corners = self.geometry.triangles[i as usize];
                let corners = corners.map(|k| Vec3::from(self.geometry.positions[k as usize]));
                if let Some(far) = meets(corners, from, to)
                    && far < nearest.0
                {
                    nearest = (far, Some(i));
                }
            }
        }
        let bits = self.geometry.tags.get(nearest.1? as usize).copied()?;
        let wall = (bits != 0).then(|| self.walls.get(bits.trailing_zeros() as usize));
        wall?.map(|(name, _)| name.as_str())
    }
}

/// How far along the ray from `from` in the direction `to` the triangle is met.
fn meets([a, b, c]: [Vec3; 3], from: Vec3, to: Vec3) -> Option<f32> {
    let (u, v) = (b - a, c - a);
    let across = to.cross(v);
    let turned = u.dot(across);
    if turned == 0.0 {
        return None;
    }
    let off = from - a;
    let along_u = off.dot(across) / turned;
    let other = off.cross(u);
    let along_v = to.dot(other) / turned;
    let far = v.dot(other) / turned;
    let inside = along_u >= 0.0 && along_v >= 0.0 && along_u + along_v <= 1.0;
    (inside && far > 0.0).then_some(far)
}

/// The triangles of `geometry` in piles of those near each other.
fn piles(geometry: &FemGeometry) -> Vec<Pile> {
    let corners =
        |i: u32| geometry.triangles[i as usize].map(|k| Vec3::from(geometry.positions[k as usize]));
    let mut all: Vec<u32> = (0..geometry.triangles.len() as u32).collect();
    let mut out = Vec::new();
    let mut due = vec![&mut all[..]];
    // halved across the longest side of what they span, until they are few
    while let Some(some) = due.pop() {
        let (mut low, mut high) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for p in some.iter().flat_map(|i| corners(*i)) {
            (low, high) = (low.min(p), high.max(p));
        }
        if some.len() <= TOGETHER {
            if !some.is_empty() {
                let triangles = some.to_vec();
                out.push(Pile {
                    low,
                    high,
                    triangles,
                });
            }
            continue;
        }
        let axis = (high - low).max_position();
        let middle = |i: &u32| corners(*i).iter().map(|p| p[axis]).sum::<f32>();
        let half = some.len() / 2;
        some.select_nth_unstable_by(half, |a, b| middle(a).total_cmp(&middle(b)));
        let (one, other) = some.split_at_mut(half);
        due.extend([one, other]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far apart two colours look (the distance in OKLab).
    fn apart(a: Color32, b: Color32) -> f32 {
        let lab = |c: Color32| {
            let c = egui::Rgba::from(c);
            let cone = |r: f32, g: f32, b: f32| (r * c.r() + g * c.g() + b * c.b()).cbrt();
            let l = cone(0.412_221_47, 0.536_332_54, 0.051_445_993_f32);
            let m = cone(0.211_903_5, 0.680_699_5, 0.107_396_96);
            let s = cone(0.088_302_46, 0.281_718_84, 0.629_978_7);
            glam::vec3(
                0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
                1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
                0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
            )
        };
        lab(a).distance(lab(b))
    }

    #[test]
    fn the_colours_of_areas_are_told_apart_as_they_are_drawn() {
        let drawn = |colour| area_swatch(colour, TINT, MESH_BODY);
        let accent = voxstrata_ui::Theme::new(voxstrata_ui::ThemeKind::GraphiteDark)
            .palette
            .accent;
        let mut all: Vec<Color32> = AREA_COLOURS.map(drawn).to_vec();
        all.extend([MESH_BODY, drawn(accent)]);
        for (i, a) in all.iter().enumerate() {
            for (k, b) in all.iter().enumerate().skip(i + 1) {
                let apart = apart(*a, *b);
                assert!(apart > 0.1, "{i} and {k}: {apart}");
            }
        }
    }

    /// A cube of six tetrahedra, `n` of them along x, its side at x 0 called `left`.
    fn cubes(n: u32) -> FemMesh {
        let mut mesh = FemMesh {
            dim: 3,
            vertices: Vec::new(),
            cells: Vec::new(),
            element: Vec::new(),
            cell_tags: Vec::new(),
            facet_tags: vec![("left".into(), vec![[0, 1, 3], [0, 2, 3]])],
        };
        for x in 0..=n {
            for [y, z] in [[0, 0], [1, 0], [0, 1], [1, 1]] {
                mesh.vertices
                    .push([f64::from(x), f64::from(y), f64::from(z)]);
            }
        }
        for x in 0..n {
            let at = |[i, y, z]: [u32; 3]| 4 * (x + i) + y + 2 * z;
            // (along each way from the lower to the upper corner)
            for [p, q] in [[0, 1], [1, 0], [0, 2], [2, 0], [1, 2], [2, 1]] {
                let mut corner = [0, 0, 0];
                let mut cell = [at(corner), 0, 0, at([1, 1, 1])];
                for (k, axis) in [p, q].into_iter().enumerate() {
                    corner[axis] = 1;
                    cell[k + 1] = at(corner);
                }
                mesh.cells.push(cell);
            }
        }
        mesh.element = vec![0; mesh.cells.len()];
        mesh.cell_tags = vec![("tissue".into(), (0..mesh.cells.len() as u32).collect())];
        mesh
    }

    #[test]
    fn the_face_in_front_is_picked() {
        let view = pollster::block_on(MeshView::new(&cubes(200))).unwrap();
        assert!(view.piles.len() > 10);
        assert_eq!(view.says(), "1,200 tetrahedra");
        let tags: Vec<_> = view.tags.iter().map(|t| (t.name.as_str(), t.dim)).collect();
        assert_eq!(tags, [("left", 2), ("tissue", 3)]);
        let from = Vec3::new(-5.0, 0.3, 0.6);
        assert_eq!(view.pick(from, Vec3::X), Some("left"));
        assert_eq!(view.pick(from, Vec3::NEG_X), None, "behind");
        assert_eq!(view.pick(from + Vec3::Y, Vec3::X), None, "beside");
        // from the other end the wall is behind a face without a tag
        let from = Vec3::new(205.0, 0.3, 0.6);
        assert_eq!(view.pick(from, Vec3::NEG_X), None);
        let aslant = (Vec3::new(0.0, 0.5, 0.5) - Vec3::new(-3.0, 2.0, 4.0)).normalize();
        assert_eq!(view.pick(Vec3::new(-3.0, 2.0, 4.0), aslant), Some("left"));
    }
}

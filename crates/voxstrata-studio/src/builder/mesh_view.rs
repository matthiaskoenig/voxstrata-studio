//! A mesh made ready to be drawn and picked, away from the window's thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::Color32;
use glam::Vec3;
use voxstrata_data::mesh::FemMesh;
use voxstrata_doc::builder::facts::MeshTag;
use voxstrata_doc::format::format_count;
use voxstrata_pipeline::mesh::{MeshInput, MeshMaker};
use voxstrata_render::{
    Colormap, EdgeStyle, FemGeometry, FemId, FemLayer, LayerKind, Scale, Segment,
};
use voxstrata_ui::tokens::{MESH_BODY, TAG_COLOURS};

/// The mesh, in the renderer of the scene.
pub(crate) const FEM: FemId = 1;

/// The triangles that are looked at together for a pick.
const TOGETHER: usize = 64;

/// The most points of a wall among which that for its name is sought: each is looked for from the
/// eye, in every frame.
const NAMED: usize = 48;

/// The most lines drawn of the edges of a 3D mesh.
const MAX_EDGES: usize = 200_000;

/// Triangles that lie close to each other: the box around them.
struct Pile {
    low: Vec3,
    high: Vec3,
    triangles: Vec<u32>,
}

/// A mesh as it is drawn.
pub(crate) struct MeshView {
    /// Another one for each mesh.
    pub(crate) number: u64,
    pub(crate) geometry: FemGeometry,
    pub(crate) is_flat: bool,
    /// All tags, those of the walls first.
    pub(crate) tags: Vec<MeshTag>,
    /// The walls in 2D by their tags; in 3D the edges of the mesh, as one piece without a tag.
    pub(crate) lines: Vec<(Option<String>, Arc<[Segment]>)>,
    /// The lower and the upper corner, um.
    pub(crate) bounds: (Vec3, Vec3),
    /// The tags of the walls in 3D, each with points of it.
    walls: Vec<(String, Vec<Vec3>)>,
    piles: Vec<Pile>,
    cells: usize,
}

impl MeshView {
    /// `mesh`, ready to be drawn; or why it cannot be, as a sentence.
    pub(crate) async fn new(mesh: &FemMesh) -> Result<MeshView, String> {
        static NUMBER: AtomicU64 = AtomicU64::new(1);
        let is_flat = mesh.dim == 2;
        let maker = MeshMaker::new(Arc::new(MeshInput::new(mesh)));
        let shape = maker.surface().await;
        let shape = shape.map_err(|e| format!("The mesh cannot be drawn: {e}."))?;
        let geometry = shape.geometry;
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
            number: NUMBER.fetch_add(1, Ordering::Relaxed),
            is_flat,
            tags: tags.collect(),
            lines,
            bounds: (low, high),
            walls: walls.collect(),
            piles: if is_flat {
                Vec::new()
            } else {
                piles(&geometry)
            },
            cells: mesh.cells.len(),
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
        let colours = self.wall_names().zip(TAG_COLOURS.iter().cycle());
        let colours = colours.map(|(name, colour)| match selected == Some(name) {
            true => rgba(accent),
            false => rgba(*colour),
        });
        LayerKind::Fem(FemLayer {
            fem: FEM,
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::default(),
            edges: EdgeStyle::All,
            tags_shown: u32::MAX,
            tag_tint: !self.is_flat,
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

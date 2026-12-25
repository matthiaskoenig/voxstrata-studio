//! The presenter on a mesh store: the triangles of a 2D mesh, the cut of a 3D mesh in 2D, its
//! cutaway and iso-surfaces in 3D, each made off the frame and drawn once made.

use std::collections::HashMap;
use std::sync::Arc;

use voxstrata_data::mesh::{MeshSource, NO_INDEX};
use voxstrata_doc::present::{
    GeometryKey, MeshKept, MeshUpdate, MeshWant, Presenter, Setting, Sources, ViewPort, make,
    mesh_images,
};
use voxstrata_doc::{Axis, Document, Mode3d, Panel, PanelSettings, Side, ViewKind};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::testing::Result4Builder;
use voxstrata_io::zarr3::FsStore;
use voxstrata_pipeline::mesh::{MeshInput, MeshMaker, MeshShape};
use voxstrata_render::{Clip, EdgeStyle, FemId, FemLayer, LayerKind, RenderScene};

/// The lattice vertex (i, j, k) of 4 x 4 x 4 cubes.
fn vertex(i: u32, j: u32, k: u32) -> u32 {
    i + 5 * (j + 5 * k)
}

/// The faces of the lattice's plane `i` across x: two triangles a square, split as the cubes'
/// tetrahedra are (along the diagonal from the lower corner).
fn plane_x(i: u32) -> Vec<[u32; 3]> {
    let mut out = Vec::new();
    for k in 0..4 {
        for j in 0..4 {
            let a = vertex(i, j, k);
            let b = vertex(i, j + 1, k);
            let c = vertex(i, j + 1, k + 1);
            let d = vertex(i, j, k + 1);
            out.push([a, b, c]);
            out.push([a, c, d]);
        }
    }
    out
}

/// The value of element `e` (cube (i, j, k) is element i + 4 (j + 4 k)) of the cell value: its
/// cube's i.
fn cube_i(_t: u32, e: usize) -> f64 {
    (e % 4) as f64
}

/// A 3D store of 4 x 4 x 4 cubes of 10 um (384 tetrahedra) at two times: the field `glucose`
/// (x, plus 100 at the second time), the cell value `ATP` (the cube's i) of every element, a
/// wall inside at x = 20 um and one on the boundary at x = 0.
fn cubes() -> Result4Builder {
    Result4Builder::cubes([4, 4, 4], 10.0, &[0.0, 60.0])
        .field("glucose", |t, p| p[0] + 100.0 * f64::from(t))
        .cell_elements((0..64).collect())
        .cell_value("ATP", cube_i)
        .facet_tag("inner", plane_x(2))
        .facet_tag("left", plane_x(0))
}

/// The values of a surface, and whether one per cell.
type Values = (Arc<[f32]>, bool);

/// The presenter of the store `builder` writes, showing `variable` in the panels `views`.
struct Shown {
    _dir: tempfile::TempDir,
    source: Arc<dyn MeshSource>,
    maker: MeshMaker,
    /// What the "host" keeps of the pieces it made.
    kept: MeshKept,
    presenter: Presenter,
    doc: Document,
    /// The surfaces on the "renderer": what each was made of, and its values.
    fems: HashMap<FemId, (Arc<MeshShape>, Option<Values>)>,
    meshes: Vec<u64>,
}

impl Shown {
    fn new(builder: Result4Builder, variables: &[&str]) -> Shown {
        let dir = tempfile::tempdir().expect("a directory");
        builder.write(dir.path());
        let store = pollster::block_on(Result4Store::open(Arc::new(FsStore::new(dir.path()))))
            .expect("the store opens");
        let source: Arc<dyn MeshSource> = Arc::new(store);
        let maker = MeshMaker::new(Arc::new(MeshInput::new(&source.mesh())));
        let doc = Document {
            panels: variables
                .iter()
                .map(|v| Panel {
                    variable: (*v).to_owned(),
                    settings: PanelSettings::default(),
                })
                .collect(),
            ..Document::new(None)
        };
        let mut presenter = Presenter::new(&doc, Sources::new());
        presenter.set_mesh(Some(source.clone()));
        Shown {
            _dir: dir,
            source,
            maker,
            kept: MeshKept::new(),
            presenter,
            doc,
            fems: HashMap::new(),
            meshes: Vec::new(),
        }
    }

    /// Frames until everything the panels want was made (a final frame): the last scene and
    /// what the panels said.
    fn settle(&mut self) -> (RenderScene, Vec<String>) {
        let ports: Vec<ViewPort> = (0..self.doc.panels.len())
            .map(|panel| ViewPort {
                panel,
                size: [400, 300],
                scale: 1.0,
                clear: ViewPort::CLEAR,
            })
            .collect();
        for _ in 0..64 {
            let (scene, _, notes) = self.presenter.frame(&self.doc, &ports);
            self.apply();
            let wants = self.presenter.take_mesh_wants();
            self.make(&wants);
            if wants.is_empty() && self.presenter.mesh_settled() {
                return (scene, notes.into_iter().map(|n| n.text).collect());
            }
        }
        panic!("the panels never settled");
    }

    /// One frame of the panels `panels`, each drawn by a call of its own as the window draws
    /// them: the updates for the renderer (applied) and the jobs asked for (not made).
    fn frame_each(&mut self, panels: &[usize]) -> (Vec<MeshUpdate>, Vec<MeshWant>) {
        let mut updates = Vec::new();
        for &panel in panels {
            let port = ViewPort {
                panel,
                size: [400, 300],
                scale: 1.0,
                clear: ViewPort::CLEAR,
            };
            let _ = self.presenter.frame(&self.doc, &[port]);
            updates.extend(self.apply());
        }
        (updates, self.presenter.take_mesh_wants())
    }

    /// One frame of every panel in one call: the scene, and the jobs asked for (not made).
    fn frame(&mut self) -> (RenderScene, Vec<MeshWant>) {
        let ports: Vec<ViewPort> = (0..self.doc.panels.len())
            .map(|panel| ViewPort {
                panel,
                size: [400, 300],
                scale: 1.0,
                clear: ViewPort::CLEAR,
            })
            .collect();
        let (scene, _, _) = self.presenter.frame(&self.doc, &ports);
        self.apply();
        (scene, self.presenter.take_mesh_wants())
    }

    /// Make `jobs` and give them to the presenter.
    fn make(&mut self, jobs: &[MeshWant]) {
        for job in jobs {
            let made = pollster::block_on(make(&self.maker, self.source.as_ref(), &self.kept, job));
            self.presenter.set_mesh_made(job, made);
        }
    }

    /// Put the presenter's updates on the "renderer"; them.
    fn apply(&mut self) -> Vec<MeshUpdate> {
        let updates = self.presenter.take_mesh_updates();
        for update in updates.clone() {
            match update {
                MeshUpdate::AddFem { id, shape } => {
                    self.fems.insert(id, (shape, None));
                }
                MeshUpdate::FemValues {
                    id,
                    values,
                    per_cell,
                } => {
                    self.fems.get_mut(&id).expect("added first").1 = Some((values, per_cell));
                }
                MeshUpdate::RemoveFem(id) => {
                    self.fems.remove(&id);
                }
                MeshUpdate::AddMesh { id, .. } => self.meshes.push(id),
                MeshUpdate::RemoveMesh(id) => self.meshes.retain(|m| *m != id),
            }
        }
        updates
    }

    /// The FEM layers of panel `panel` in `scene`, in order.
    fn fem_layers(scene: &RenderScene, panel: usize) -> Vec<FemLayer> {
        let view = &scene.views[panel];
        view.layers
            .iter()
            .filter_map(|id| scene.layers.iter().find(|l| l.id == *id))
            .filter_map(|l| match &l.kind {
                LayerKind::Fem(f) => Some(f.clone()),
                _ => None,
            })
            .collect()
    }

    fn shape(&self, fem: FemId) -> Arc<MeshShape> {
        self.fems[&fem].0.clone()
    }

    fn values(&self, fem: FemId) -> (Arc<[f32]>, bool) {
        self.fems[&fem].1.clone().expect("values given")
    }
}

fn three_d(doc: &mut Document, panel: usize, mode: Mode3d) {
    doc.panels[panel].settings.view = ViewKind::ThreeD;
    doc.panels[panel].settings.mode = mode;
}

#[test]
fn a_3d_mesh_opens_on_z_at_mid_height_as_a_slice_of_tetrahedra() {
    let mut s = Shown::new(cubes(), &["glucose"]);
    let bar = s
        .presenter
        .slice_bar(&s.doc)
        .expect("a 3D mesh has a slice bar");
    assert_eq!(
        (bar.axis, bar.position, bar.bounds),
        (Axis::Z, 20.0, [0.0, 40.0]),
        "z, the middle of 0 to 40 um"
    );
    let (scene, notes) = s.settle();
    assert!(notes.is_empty(), "{notes:?}");
    let layers = Shown::fem_layers(&scene, 0);
    assert_eq!(layers.len(), 1, "the cut, alone");
    assert_eq!(
        layers[0].edges,
        EdgeStyle::Boundary,
        "a mesh opens with its edges"
    );
    assert_eq!(layers[0].clip, None);
    let shape = s.shape(layers[0].fem);
    let g = &shape.geometry;
    assert!(!g.triangles.is_empty());
    assert!(
        g.positions.iter().all(|p| p[2] == 20.0),
        "on the plane z = 20 um"
    );
    // the plane runs along the lattice: the cut is the faces of the tetrahedra below it, each
    // square of the 16 two triangles
    assert_eq!(g.triangles.len(), 32);
    let cells = s.source.mesh().cells.len() as u32;
    assert!(
        g.cell_of.iter().all(|&c| c < cells),
        "each of a tetrahedron"
    );
    // the field at its points: x there
    let (values, per_cell) = s.values(layers[0].fem);
    assert!(!per_cell);
    for (p, v) in g.positions.iter().zip(values.iter()) {
        assert_eq!(*v, p[0], "glucose is x at the first time");
    }
    // a time later: the values of that time on the same cut
    s.doc.shared.time = Some(60.0);
    let (scene, _) = s.settle();
    let fem = Shown::fem_layers(&scene, 0)[0].fem;
    assert_eq!(fem, layers[0].fem, "the cut is not made again");
    let (values, _) = s.values(fem);
    assert_eq!(values[0], g.positions[0][0] + 100.0);
}

#[test]
fn cell_values_are_flat_per_tetrahedron() {
    let mut s = Shown::new(cubes(), &["cells.ATP"]);
    let names: Vec<String> = mesh_images(&s.source.variables())
        .into_iter()
        .map(|i| i.name)
        .collect();
    assert_eq!(names, ["glucose", "cells.ATP"]);
    let (scene, notes) = s.settle();
    assert!(notes.is_empty(), "{notes:?}");
    let fem = Shown::fem_layers(&scene, 0)[0].fem;
    let (values, per_cell) = s.values(fem);
    assert!(per_cell, "one value a cell, each triangle flat");
    let mesh = s.source.mesh();
    assert_eq!(values.len(), mesh.cells.len());
    for (c, v) in values.iter().enumerate() {
        assert_eq!(*v as f64, cube_i(0, mesh.element[c] as usize), "cell {c}");
    }
    // each triangle of the cut takes the value of its tetrahedron
    let shape = s.shape(fem);
    assert!(shape.geometry.cell_of.iter().all(|&c| c != NO_INDEX));
}

/// The triangles of `shape` lying on the plane z = `at`, as sorted vertex positions.
fn on_plane(shape: &MeshShape, at: f32, kept: impl Fn(usize) -> bool) -> Vec<[[u32; 3]; 3]> {
    let g = &shape.geometry;
    let key = |p: [f32; 3]| p.map(|x| (x * 1000.0).round() as u32);
    g.triangles
        .iter()
        .enumerate()
        .filter(|(t, tri)| kept(*t) && tri.iter().all(|&i| g.positions[i as usize][2] == at))
        .map(|(_, tri)| {
            let mut corners = tri.map(|i| key(g.positions[i as usize]));
            corners.sort_unstable();
            corners
        })
        .collect()
}

/// Whether the fragment shader keeps a point of clip distance `p` of `clip` (a point on the
/// plane is above it).
fn kept(clip: &Clip, p: [f32; 3]) -> bool {
    let z = p[clip_axis(clip)];
    let at = clip.plane.offset;
    match clip.keep {
        voxstrata_render::Side::Below => z < at,
        voxstrata_render::Side::Above => z >= at,
    }
}

fn clip_axis(clip: &Clip) -> usize {
    (0..3)
        .find(|&a| clip.plane.normal[a] != 0.0)
        .expect("an axis")
}

#[test]
fn clip_at_the_box_face_draws_the_face_once() {
    for (at, side) in [
        (40.0, Side::High),
        (40.0, Side::Low),
        (0.0, Side::High),
        (0.0, Side::Low),
        (20.0, Side::High),
        (20.0, Side::Low),
    ] {
        let mut s = Shown::new(cubes(), &["glucose"]);
        three_d(&mut s.doc, 0, Mode3d::Cutaway);
        s.doc.shared.slice.position_um[2] = Some(at);
        s.doc.shared.side = side;
        let (scene, _) = s.settle();
        let layers = Shown::fem_layers(&scene, 0);
        let surface = s.shape(layers[0].fem);
        let clip = layers[0].clip.expect("the surface is clipped");
        let mut faces = on_plane(&surface, at as f32, |t| {
            let g = &surface.geometry;
            (t as u32) < g.boundary
                && g.triangles[t]
                    .iter()
                    .all(|&i| kept(&clip, g.positions[i as usize]))
        });
        if let Some(face) = layers.get(1) {
            assert_eq!(face.clip, None, "the cut face is not clipped");
            faces.extend(on_plane(&s.shape(face.fem), at as f32, |_| true));
        }
        let mut once = faces.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), faces.len(), "z = {at}, {side:?}: no face twice");
        // where the side kept holds cells, its face on the plane is whole: 16 squares
        if !(at == 0.0 && side == Side::Low) {
            assert_eq!(faces.len(), 32, "z = {at}, {side:?}: the face is drawn");
        }
    }
}

#[test]
fn flip_shows_the_other_side() {
    let mut s = Shown::new(cubes(), &["glucose"]);
    three_d(&mut s.doc, 0, Mode3d::Cutaway);
    let (scene, _) = s.settle();
    let low = Shown::fem_layers(&scene, 0)[0].clip.expect("clipped");
    assert_eq!(low.keep, voxstrata_render::Side::Below);
    assert_eq!(low.plane.offset, 20.0);
    s.doc.shared.side = Side::High;
    let (scene, _) = s.settle();
    let layers = Shown::fem_layers(&scene, 0);
    let high = layers[0].clip.expect("clipped");
    assert_eq!(high.keep, voxstrata_render::Side::Above);
    assert_eq!(high.plane, low.plane, "the same plane, the other side kept");
    assert_eq!(
        layers.len(),
        2,
        "the cut face shows from the other side too"
    );
}

#[test]
fn clip_off_shows_the_whole_surface() {
    let mut s = Shown::new(cubes(), &["glucose"]);
    three_d(&mut s.doc, 0, Mode3d::Cutaway);
    s.doc.shared.clip = false;
    let (scene, notes) = s.settle();
    assert!(notes.is_empty(), "{notes:?}");
    let layers = Shown::fem_layers(&scene, 0);
    assert_eq!(layers.len(), 1, "no cut face without a clip");
    assert_eq!(layers[0].clip, None);
    assert_eq!(
        layers[0].edges,
        EdgeStyle::All,
        "every edge of the cells on the surface"
    );
    let g = &s.shape(layers[0].fem).geometry;
    // the boundary of 4 x 4 x 4 cubes: 6 sides of 16 squares, two triangles each
    assert_eq!(g.boundary, 6 * 16 * 2);
}

#[test]
fn the_cut_face_equals_the_slice() {
    let mut s = Shown::new(cubes(), &["glucose", "glucose"]);
    three_d(&mut s.doc, 1, Mode3d::Cutaway);
    s.doc.shared.slice.position_um[2] = Some(17.5);
    let (scene, _) = s.settle();
    let slice = Shown::fem_layers(&scene, 0)[0].clone();
    let face = Shown::fem_layers(&scene, 1)[1].clone();
    assert_eq!(face.fem, slice.fem, "the one surface on the renderer");
    let g = &s.shape(face.fem).geometry;
    assert!(g.positions.iter().all(|p| p[2] == 17.5));
    assert!(!g.triangles.is_empty());
}

#[test]
fn a_wall_inside_the_mesh_is_drawn_only_while_its_tag_is() {
    let mut s = Shown::new(cubes(), &["glucose"]);
    three_d(&mut s.doc, 0, Mode3d::Cutaway);
    let (scene, _) = s.settle();
    let layer = Shown::fem_layers(&scene, 0)[0].clone();
    let g = &s.shape(layer.fem).geometry;
    // the wall at x = 20 um: its 32 faces twice, wound out of the cells on either side
    let walls = &g.tags[g.boundary as usize..];
    assert_eq!(walls.len(), 64);
    assert!(walls.iter().all(|&t| t == 1), "of tag 0, inner");
    assert_eq!(layer.tags_shown & 1, 1, "every wall shown by default");
    // the tags of the left side are on the boundary's faces: no wall inside
    assert!(g.tags[..g.boundary as usize].contains(&2));
    s.doc.panels[0].settings.tags = Some(vec!["left".into()]);
    let (scene, _) = s.settle();
    let layer = Shown::fem_layers(&scene, 0)[0].clone();
    assert_eq!(
        layer.tags_shown, 2,
        "only the left tag: the wall inside is not drawn"
    );
    assert!(
        !layer.tag_colours.is_empty(),
        "the tags' colours are the look's"
    );
}

#[test]
fn iso_of_cell_values_averages_to_vertices_and_the_legend_says_so() {
    let mut s = Shown::new(cubes(), &["cells.ATP"]);
    three_d(&mut s.doc, 0, Mode3d::Iso);
    let (scene, notes) = s.settle();
    assert!(notes.is_empty(), "{notes:?}");
    let meshes: Vec<u64> = scene
        .layers
        .iter()
        .filter_map(|l| match &l.kind {
            LayerKind::Mesh(m) => Some(m.mesh),
            _ => None,
        })
        .collect();
    // the cubes' i from 0 to 3: the default levels at 0.75, 1.5 and 2.25, each a surface of
    // the mean of the cells around each vertex
    assert_eq!(meshes.len(), 3, "three levels");
    assert!(meshes.iter().all(|m| s.meshes.contains(m)));
    let legend = s.presenter.mesh_legend(0).expect("the legend says how");
    assert!(
        legend.contains("mean of the cells at the vertices"),
        "{legend}"
    );
    // a field's iso-surfaces need no such word
    let mut f = Shown::new(cubes(), &["glucose"]);
    three_d(&mut f.doc, 0, Mode3d::Iso);
    f.settle();
    assert_eq!(f.presenter.mesh_legend(0), None);
}

#[test]
fn a_2d_mesh_draws_its_triangles_and_its_tagged_edges() {
    let builder = Result4Builder::squares([4, 3], 10.0, &[0.0])
        .field("glucose", |_, p| p[1])
        .facet_tag("wall", vec![[0, 1, NO_INDEX], [1, 2, NO_INDEX]]);
    let mut s = Shown::new(builder, &["glucose"]);
    assert_eq!(s.presenter.slice_bar(&s.doc), None, "no slice of a 2D mesh");
    let caps = s.presenter.caps(&s.doc, 0);
    assert!(!caps.three_d && !caps.volume);
    assert_eq!(
        caps.reason(Setting::Volume),
        Some("This mesh is of triangles: it has no 3D view."),
        "no volume of a mesh of triangles, and why"
    );
    let (scene, notes) = s.settle();
    assert!(notes.is_empty(), "{notes:?}");
    let layers = Shown::fem_layers(&scene, 0);
    assert_eq!(layers[0].edges, EdgeStyle::All);
    let g = &s.shape(layers[0].fem).geometry;
    assert_eq!(g.triangles.len(), 24);
    let lines: Vec<_> = scene
        .layers
        .iter()
        .filter_map(|l| match &l.kind {
            LayerKind::Lines(l) => Some(l.segments.len()),
            _ => None,
        })
        .collect();
    assert_eq!(lines, [2], "the wall's two edges outlined");
    // edges off where the panel says so
    s.doc.panels[0].settings.edges = Some(false);
    let (scene, _) = s.settle();
    assert_eq!(Shown::fem_layers(&scene, 0)[0].edges, EdgeStyle::Off);
}

#[test]
fn a_time_not_written_says_so_and_draws_no_value() {
    let mut s = Shown::new(cubes().written(1), &["glucose"]);
    s.doc.shared.time = Some(60.0);
    let (scene, notes) = s.settle();
    assert_eq!(notes, ["Not written at this time."]);
    assert!(Shown::fem_layers(&scene, 0).is_empty());
}

#[test]
fn a_wall_on_the_clip_plane_is_drawn_once() {
    // the wall "inner" lies on x = 20: clipped there, the cut holds its face and the surface
    // leaves its walls on the plane to it (the renderer's rule), on either side
    for side in [Side::High, Side::Low] {
        let mut s = Shown::new(cubes(), &["glucose"]);
        three_d(&mut s.doc, 0, Mode3d::Cutaway);
        s.doc.shared.slice.axis = voxstrata_doc::Axis::X;
        s.doc.shared.slice.position_um[0] = Some(20.0);
        s.doc.shared.side = side;
        let (scene, _) = s.settle();
        let layers = Shown::fem_layers(&scene, 0);
        let surface = s.shape(layers[0].fem);
        let clip = layers[0].clip.expect("the surface is clipped");
        let key = |p: [f32; 3]| p.map(|x| (x * 1000.0).round() as i64);
        let at_x = |shape: &MeshShape, keep: &dyn Fn(usize) -> bool| -> Vec<[[i64; 3]; 3]> {
            let g = &shape.geometry;
            (0..g.triangles.len())
                .filter(|&t| keep(t))
                .filter(|&t| {
                    g.triangles[t]
                        .iter()
                        .all(|&i| g.positions[i as usize][0] == 20.0)
                })
                .map(|t| {
                    let mut c = g.triangles[t].map(|i| key(g.positions[i as usize]));
                    c.sort_unstable();
                    c
                })
                .collect()
        };
        let g = &surface.geometry;
        // the renderer: a boundary face on the plane is kept above it, a wall on it never
        let mut faces = at_x(&surface, &|t| {
            let wall = t as u32 >= g.boundary;
            let shown = g.tags[t] & layers[0].tags_shown != 0;
            !wall
                || shown
                    && !g.triangles[t]
                        .iter()
                        .all(|&i| g.positions[i as usize][0] == 20.0)
        });
        faces.retain(|f| f.iter().all(|p| kept(&clip, p.map(|x| x as f32 / 1000.0))));
        let face = layers.get(1).expect("the cut face");
        faces.extend(at_x(&s.shape(face.fem), &|_| true));
        let mut once = faces.clone();
        once.sort_unstable();
        once.dedup();
        assert_eq!(once.len(), faces.len(), "{side:?}: no face twice");
        assert_eq!(faces.len(), 32, "{side:?}: the plane's 16 squares");
    }
}

/// Whether `update` puts something on the renderer or takes it off (not values).
fn churn(update: &MeshUpdate) -> bool {
    !matches!(update, MeshUpdate::FemValues { .. })
}

#[test]
fn many_panels_keep_what_they_draw_across_frames() {
    // seven panels drawn each by a call of its own, as the window does: cutaways, slices and
    // iso-surfaces of a field and of cell values
    let mut s = Shown::new(
        cubes(),
        &[
            "glucose",
            "cells.ATP",
            "glucose",
            "cells.ATP",
            "glucose",
            "cells.ATP",
            "glucose",
        ],
    );
    s.doc.shared.side = Side::High;
    for p in 0..2 {
        three_d(&mut s.doc, p, Mode3d::Cutaway);
    }
    for p in 4..7 {
        three_d(&mut s.doc, p, Mode3d::Iso);
    }
    s.doc.panels[6].settings.iso = [5.0, 15.0, 25.0].map(voxstrata_doc::Iso::At);
    let panels: Vec<usize> = (0..7).collect();
    let mut settled = false;
    for _ in 0..64 {
        let (_, jobs) = s.frame_each(&panels);
        if jobs.is_empty() && s.presenter.mesh_settled() {
            settled = true;
            break;
        }
        s.make(&jobs);
    }
    assert!(settled, "the panels settle");
    assert!(
        s.fems.len() > 4,
        "more surfaces than kept idle: {}",
        s.fems.len()
    );
    assert!(
        s.meshes.len() > 6,
        "more iso-surfaces than kept idle: {}",
        s.meshes.len()
    );
    for frame in 0..8 {
        let (updates, jobs) = s.frame_each(&panels);
        assert!(
            jobs.is_empty(),
            "frame {frame}: nothing asked again: {jobs:?}"
        );
        assert!(
            !updates.iter().any(churn),
            "frame {frame}: nothing removed and added again: {updates:?}"
        );
    }
}

#[test]
fn a_range_dragged_makes_the_latest_iso_levels_only() {
    let mut s = Shown::new(cubes(), &["glucose"]);
    three_d(&mut s.doc, 0, Mode3d::Iso);
    s.settle();
    // a slow host: what is asked for is made every fifth frame of a drag of 20 frames
    let mut pending: Vec<MeshWant> = Vec::new();
    let mut isos = 0;
    for i in 0..20 {
        s.doc.panels[0].settings.range = voxstrata_doc::RangeMode::Fixed {
            lo: 0.0,
            hi: 41.0 + f64::from(i),
        };
        let (_, jobs) = s.frame();
        isos += jobs
            .iter()
            .filter(|j| matches!(j, MeshWant::Iso { .. }))
            .count();
        pending.extend(jobs);
        if i % 5 == 4 {
            let jobs = std::mem::take(&mut pending);
            s.make(&jobs);
        }
    }
    assert!(
        isos <= 4 * 3 + 3,
        "a bounded number of iso-surfaces made: {isos}"
    );
    let jobs = std::mem::take(&mut pending);
    s.make(&jobs);
    let (scene, _) = s.settle();
    // the iso-surfaces drawn are those of the last range, 0 to 60
    let colours = |scene: &RenderScene| -> Vec<[f32; 4]> {
        scene
            .layers
            .iter()
            .filter_map(|l| match &l.kind {
                LayerKind::Mesh(m) => Some(m.colour),
                _ => None,
            })
            .collect()
    };
    let mut last = Shown::new(cubes(), &["glucose"]);
    three_d(&mut last.doc, 0, Mode3d::Iso);
    last.doc.panels[0].settings.range = s.doc.panels[0].settings.range;
    let (want, _) = last.settle();
    assert!(!colours(&want).is_empty());
    assert_eq!(colours(&scene), colours(&want));
}

#[test]
fn a_piece_which_could_not_be_made_is_asked_for_again_a_few_times() {
    let mut s = Shown::new(cubes(), &["glucose"]);
    let mut tries = 0;
    for _ in 0..12 {
        let (_, jobs) = s.frame();
        for job in &jobs {
            if matches!(job, MeshWant::Geometry(GeometryKey::Cut { .. })) {
                tries += 1;
                s.presenter
                    .set_mesh_made(job, Err("The disk was busy.".to_owned()));
            } else {
                s.make(std::slice::from_ref(job));
            }
        }
    }
    assert_eq!(tries, 3, "asked again, a bounded number of times");
    let (_, notes) = s.settle();
    assert_eq!(notes, ["The disk was busy."], "and said");
    // made at last on another try
    let mut s = Shown::new(cubes(), &["glucose"]);
    let mut failed = false;
    for _ in 0..12 {
        let (_, jobs) = s.frame();
        for job in &jobs {
            if !failed && matches!(job, MeshWant::Geometry(_)) {
                failed = true;
                s.presenter
                    .set_mesh_made(job, Err("The disk was busy.".to_owned()));
            } else {
                s.make(std::slice::from_ref(job));
            }
        }
    }
    let (scene, notes) = s.settle();
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(Shown::fem_layers(&scene, 0).len(), 1);
}

#[test]
fn a_surface_refused_is_offered_again_once_idle_ones_are_dropped() {
    let mut s = Shown::new(cubes(), &["glucose", "glucose"]);
    three_d(&mut s.doc, 0, Mode3d::Cutaway);
    let (scene, _) = s.settle();
    let surface = Shown::fem_layers(&scene, 0)[0].fem;
    s.presenter
        .fem_refused(surface, "Too large for this adapter.".to_owned());
    s.fems.remove(&surface);
    let (_, notes) = s.settle();
    assert!(notes.contains(&"Too large for this adapter.".to_owned()));
    // the slice moves: the cuts left behind are idle, and past a few they are dropped
    let mut offered = false;
    for z in [5.0, 10.0, 15.0, 25.0, 30.0, 35.0, 12.5, 27.5] {
        s.doc.shared.slice.position_um[2] = Some(z);
        s.settle();
        offered |= s.fems.contains_key(&surface);
    }
    assert!(offered, "the refused surface is added again");
}

#[test]
fn the_cut_face_holds_the_p1_values_off_the_lattice() {
    // glucose = x: on a plane between the lattice's, each point of the cut holds its x
    let mut s = Shown::new(cubes(), &["glucose"]);
    s.doc.shared.slice.position_um[2] = Some(17.5);
    let (scene, _) = s.settle();
    let fem = Shown::fem_layers(&scene, 0)[0].fem;
    let shape = s.shape(fem);
    let (values, per_cell) = s.values(fem);
    assert!(!per_cell);
    assert_eq!(values.len(), shape.geometry.positions.len());
    let mut off_lattice = 0;
    for (p, v) in shape.geometry.positions.iter().zip(values.iter()) {
        assert_eq!(p[2], 17.5);
        assert!((v - p[0]).abs() < 1e-4, "{v} at x = {}", p[0]);
        off_lattice += usize::from(p[0] % 10.0 != 0.0);
    }
    assert!(off_lattice > 0, "points between the lattice's vertices");
}

#[test]
fn a_cut_is_drawn_while_the_next_is_made_and_the_latest_position_wins() {
    let mut s = Shown::new(cubes(), &["glucose"]);
    let (scene, _) = s.settle();
    let first = Shown::fem_layers(&scene, 0)[0].fem;
    let cut_at = |job: &MeshWant| match *job {
        MeshWant::Geometry(GeometryKey::Cut { at, .. }) => Some(f32::from_bits(at)),
        _ => None,
    };
    let mut asked = Vec::new();
    // the slice dragged 25, 30, 35 with nothing made meanwhile: the first cut stays drawn
    let mut pending = Vec::new();
    for z in [25.0, 30.0, 35.0] {
        s.doc.shared.slice.position_um[2] = Some(z);
        let (scene, jobs) = s.frame();
        assert_eq!(
            Shown::fem_layers(&scene, 0)[0].fem,
            first,
            "z = {z}: the last cut"
        );
        asked.extend(jobs.iter().filter_map(cut_at));
        pending.extend(jobs);
    }
    s.make(&pending);
    for _ in 0..4 {
        let (_, jobs) = s.frame();
        asked.extend(jobs.iter().filter_map(cut_at));
        s.make(&jobs);
    }
    assert_eq!(
        asked,
        [25.0, 35.0],
        "one cut on its way; the latest position next"
    );
    let (scene, _) = s.settle();
    let shape = s.shape(Shown::fem_layers(&scene, 0)[0].fem);
    assert!(shape.geometry.positions.iter().all(|p| p[2] == 35.0));
}

#[test]
fn the_means_of_cells_are_made_once_for_every_iso_level() {
    let mut s = Shown::new(cubes(), &["cells.ATP"]);
    three_d(&mut s.doc, 0, Mode3d::Iso);
    s.doc.panels[0].settings.iso = [0.5, 1.5, 2.5].map(voxstrata_doc::Iso::At);
    let mut jobs = Vec::new();
    for _ in 0..16 {
        let (_, made) = s.frame();
        s.make(&made);
        jobs.extend(made);
    }
    let count = |f: fn(&MeshWant) -> bool| jobs.iter().filter(|w| f(w)).count();
    assert_eq!(count(|w| matches!(w, MeshWant::Values { .. })), 1);
    assert_eq!(count(|w| matches!(w, MeshWant::Iso { .. })), 3);
    assert_eq!(s.meshes.len(), 3, "three iso-surfaces");
    assert_eq!(
        s.kept.counts()[2],
        1,
        "the means kept by the host, made of the values it read"
    );
}

#[test]
fn a_presenter_seeded_with_anothers_pieces_makes_nothing_again() {
    let mut s = Shown::new(cubes(), &["glucose", "cells.ATP"]);
    three_d(&mut s.doc, 0, Mode3d::Cutaway);
    three_d(&mut s.doc, 1, Mode3d::Iso);
    s.doc.panels[1].settings.iso = [0.5, 1.5, 2.5].map(voxstrata_doc::Iso::At);
    let (want, _) = s.settle();
    // an export's presenter of the same store and document
    let pieces = s.presenter.mesh_pieces();
    let mut other = Presenter::new(&s.doc, Sources::new());
    other.set_mesh(Some(s.source.clone()));
    other.seed_mesh(pieces);
    s.presenter = other;
    s.fems.clear();
    s.meshes.clear();
    let (_, jobs) = s.frame();
    assert!(jobs.is_empty(), "nothing made again: {jobs:?}");
    let (scene, _) = s.settle();
    assert_eq!(scene.layers.len(), want.layers.len());
    assert_eq!(s.meshes.len(), 3, "its iso-surfaces put on its renderer");
}

#[test]
fn a_uniform_mesh_variable_says_what_a_uniform_volume_says() {
    let mut s = Shown::new(cubes().field("flat", |_, _| 2.0), &["flat"]);
    three_d(&mut s.doc, 0, Mode3d::Iso);
    let (_, notes) = s.settle();
    assert_eq!(
        notes,
        ["flat is uniform at all times (2.00\u{a0}mM): it has no default iso levels."]
    );
    let mut s = Shown::new(cubes().field("flat", |_, _| 2.0).written(1), &["flat"]);
    three_d(&mut s.doc, 0, Mode3d::Iso);
    let (_, notes) = s.settle();
    assert_eq!(
        notes,
        [
            "flat is uniform at the one time written so far (2.00\u{a0}mM): it has no default iso levels yet."
        ]
    );
    s.doc.panels[0].settings.range = voxstrata_doc::RangeMode::ThisTime;
    let (_, notes) = s.settle();
    assert_eq!(
        notes,
        [
            "flat is uniform at 0\u{a0}s (2.00\u{a0}mM): its default iso levels, of the colour range of this \
             time, are drawn at the times where it varies."
        ]
    );
}

#[test]
fn a_want_names_its_pieces_and_the_host_makes_those_it_forgot_again() {
    let s = Shown::new(cubes(), &["glucose"]);
    let cut = GeometryKey::Cut {
        axis: voxstrata_render::Axis::Z,
        at: 15f32.to_bits(),
        keeps_plane: false,
    };
    let on_cut = MeshWant::OnGeometry {
        geometry: cut,
        var: "fields/glucose".to_owned(),
        time: 0,
    };
    // a host which kept nothing makes the cut and reads the values the want names
    let kept = MeshKept::new();
    let made = pollster::block_on(make(&s.maker, s.source.as_ref(), &kept, &on_cut)).unwrap();
    let Ok(voxstrata_doc::present::MeshMade::Geometry(shape)) = pollster::block_on(make(
        &s.maker,
        s.source.as_ref(),
        &kept,
        &MeshWant::Geometry(cut),
    )) else {
        panic!("the cut");
    };
    let voxstrata_doc::present::MeshMade::Values {
        values, per_cell, ..
    } = made
    else {
        panic!("values");
    };
    assert!(!per_cell);
    assert_eq!(
        values.len(),
        shape.geometry.positions.len(),
        "one per point of the cut"
    );
    assert_eq!(kept.counts(), [1, 1, 0], "the cut and the values kept");
    // as many cuts kept as a presenter keeps, the least recently used forgotten
    for z in 0..20 {
        let cut = MeshWant::Geometry(GeometryKey::Cut {
            axis: voxstrata_render::Axis::Z,
            at: (z as f32 * 2.0).to_bits(),
            keeps_plane: false,
        });
        pollster::block_on(make(&s.maker, s.source.as_ref(), &kept, &cut)).unwrap();
    }
    assert!(kept.counts()[0] <= 8, "{:?}", kept.counts());
}

#[test]
fn a_volume_of_a_mesh_no_one_makes_says_so() {
    // a page whose mesh worker did not start: nothing makes the volume's bricks
    let mut s = Shown::new(cubes(), &["glucose"]);
    three_d(&mut s.doc, 0, Mode3d::Volume);
    s.presenter.set_mesh_volumes_made(false);
    let (scene, notes) = s.settle();
    assert_eq!(notes, [voxstrata_doc::present::NO_MESH_VOLUMES]);
    assert!(
        !scene
            .layers
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Volume(_))),
        "no volume"
    );
}

/// The data of the flow lines' layers and of the arrows' layers of a scene.
type FlowData = (
    Vec<Arc<[voxstrata_render::Segment]>>,
    Vec<Arc<[voxstrata_render::Arrow]>>,
);

/// The flow lines and the arrows of `scene`.
fn flow_data(scene: &RenderScene) -> FlowData {
    let mut lines = Vec::new();
    let mut arrows = Vec::new();
    for layer in scene
        .layers
        .iter()
        .filter(|l| voxstrata_doc::present::is_flow_layer(l.id))
    {
        match &layer.kind {
            LayerKind::Lines(l) => lines.push(l.segments.clone()),
            LayerKind::Glyphs(g) => arrows.push(g.arrows.clone()),
            _ => {}
        }
    }
    (lines, arrows)
}

#[test]
fn the_flow_of_an_overlay_is_filtered_once_not_every_frame() {
    // the fluid going along x and faster along y, so that some is slower than the overlay's
    // floor
    let builder = cubes().flow(
        |p| 1000.0 - 10.0 * p[0],
        |cell| [1e-4 + cell as f64, 0.0, 0.0],
    );
    let mut s = Shown::new(builder, &["glucose", "glucose"]);
    s.doc.panels[0].settings.vectors = voxstrata_doc::VectorOverlay::Velocity;
    three_d(&mut s.doc, 1, Mode3d::Cutaway);
    s.doc.panels[1].settings.vectors = voxstrata_doc::VectorOverlay::Velocity;
    let (scene, _) = s.settle();
    let (lines, arrows) = flow_data(&scene);
    assert!(
        !arrows.is_empty() && !lines.is_empty(),
        "the arrows in 2D, the lines in 3D"
    );
    // a frame with nothing changed shows the very data of the last
    let (again, _) = s.frame();
    let (lines_again, arrows_again) = flow_data(&again);
    assert!(
        lines
            .iter()
            .zip(&lines_again)
            .all(|(a, b)| Arc::ptr_eq(a, b)),
        "the lines as last shown"
    );
    assert!(
        arrows
            .iter()
            .zip(&arrows_again)
            .all(|(a, b)| Arc::ptr_eq(a, b)),
        "the arrows as last shown"
    );
}

#[test]
fn walls_past_the_32nd_are_said() {
    let n = voxstrata_render::FEM_TAGS as usize;
    let of = |tags: usize| {
        (0..tags).fold(
            Result4Builder::cubes([4, 4, 4], 10.0, &[0.0]).field("glucose", |_, p| p[0]),
            |b, k| b.facet_tag(&format!("wall{k:02}"), vec![plane_x(2)[k % 32]]),
        )
    };
    let said = format!(
        "The mesh has {} walls: the first {n} are shown, and wall32 and wall33 are not.",
        n + 2
    );
    for view in [None, Some(Mode3d::Cutaway)] {
        let mut s = Shown::new(of(n + 2), &["glucose"]);
        if let Some(mode) = view {
            three_d(&mut s.doc, 0, mode);
        }
        let (_, notes) = s.settle();
        assert!(notes.contains(&said), "{view:?}: {notes:?}");
        // the panel which shows none of them says nothing of them
        s.doc.panels[0].settings.tags = Some(vec!["wall00".into()]);
        let (_, notes) = s.settle();
        assert!(!notes.contains(&said), "{view:?}: {notes:?}");
    }
    let (_, notes) = Shown::new(of(n), &["glucose"]).settle();
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn the_cutaway_tints_its_walls_and_draws_its_cut_face_in_the_legends_colours() {
    let mut s = Shown::new(cubes(), &["glucose"]);
    three_d(&mut s.doc, 0, Mode3d::Cutaway);
    s.doc.shared.clip = true;
    let (scene, _) = s.settle();
    let fems = Shown::fem_layers(&scene, 0);
    let boundary = fems
        .iter()
        .find(|f| f.clip.is_some())
        .expect("the boundary");
    let cut = fems
        .iter()
        .find(|f| f.clip.is_none())
        .expect("the cut face");
    assert!(
        boundary.lit && boundary.tag_tint,
        "the walls shown are tinted"
    );
    // a value on the cut reads as in the legend and in the slice there
    assert!(
        !cut.lit && !cut.tag_tint,
        "the cut face is not shaded or tinted"
    );
}

/// With the range of the time shown, the surfaces made ahead of playback are those the next time
/// draws: at the levels of its range, not of the one shown; linear and in log.
#[test]
fn iso_surfaces_made_ahead_are_at_the_levels_of_the_next_times_range() {
    for log in [false, true] {
        // from 0 at every time: in log the range starts at the time's least value above 0
        let store = Result4Builder::cubes([4, 4, 4], 10.0, &[0.0, 60.0])
            .field("glucose", |t, p| p[0] * (1.0 + 9.0 * f64::from(t)));
        let mut s = Shown::new(store, &["glucose"]);
        three_d(&mut s.doc, 0, Mode3d::Iso);
        s.doc.panels[0].settings.range = voxstrata_doc::RangeMode::ThisTime;
        s.doc.panels[0].settings.log = Some(log);
        s.settle();
        // asked for until ready, as playback does
        let mut ahead = Vec::new();
        let mut ready = false;
        for _ in 0..16 {
            s.frame();
            ready = s.presenter.mesh_ready(1) == Some(true);
            if ready {
                break;
            }
            let jobs = s.presenter.take_mesh_wants();
            ahead.extend(
                jobs.iter()
                    .filter(|j| matches!(j, MeshWant::Iso { .. }))
                    .cloned(),
            );
            s.make(&jobs);
        }
        assert!(ready, "the next time can be shown (log {log})");
        assert_eq!(ahead.len(), 3, "{ahead:?}");
        // the step: nothing is left to make
        s.doc.shared.time = Some(60.0);
        let (scene, jobs) = s.frame();
        assert!(jobs.is_empty(), "made after the step (log {log}): {jobs:?}");
        let surfaces = scene
            .layers
            .iter()
            .filter(|l| matches!(l.kind, LayerKind::Mesh(_)))
            .count();
        assert_eq!(surfaces, 3, "log {log}");
    }
}

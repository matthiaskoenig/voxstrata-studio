//! The presenter on a mesh store: the triangles of a 2D mesh, the cut of a 3D mesh in 2D, its
//! cutaway and iso-surfaces in 3D, each made off the frame and drawn once made.

use std::collections::HashMap;
use std::sync::Arc;

use voxstrata_data::mesh::{MeshSource, NO_INDEX};
use voxstrata_doc::present::{MeshUpdate, Presenter, Sources, ViewPort, make, mesh_images};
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
            })
            .collect();
        for _ in 0..64 {
            let (scene, _, notes) = self.presenter.frame(&self.doc, &ports);
            for update in self.presenter.take_mesh_updates() {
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
            let wants = self.presenter.take_mesh_wants();
            for want in &wants {
                let made = pollster::block_on(make(&self.maker, self.source.as_ref(), want));
                self.presenter.set_mesh_made(want, made);
            }
            if wants.is_empty() && self.presenter.mesh_settled() {
                return (scene, notes.into_iter().map(|n| n.text).collect());
            }
        }
        panic!("the panels never settled");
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
    assert!(!s.presenter.caps(&s.doc, 0).three_d);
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

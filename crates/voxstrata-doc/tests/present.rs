//! The presenter: what a document shows of its sources, panel by panel: the slice, its level
//! and the notes a panel says.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::DataError;
use voxstrata_data::schedule::Priority;
use voxstrata_data::volume::BrickSource;
use voxstrata_doc::present::{Clearance, IsoDrawn, Presenter, Sources, ViewPort};
use voxstrata_doc::{Axis, Document, Panel, PanelSettings};
use voxstrata_render::volume::{BrickKey, VolumeGrid};
use voxstrata_render::{LayerKind, RenderScene, SliceLayer};

/// A field of `dims` voxels of 2 um, two levels, four times; its bricks are never read here.
struct Field(VolumeGrid);

impl BrickSource for Field {
    fn grid(&self) -> VolumeGrid {
        self.0
    }
    fn times(&self) -> u32 {
        4
    }
    fn value_range(&self) -> [f32; 2] {
        [0.0, 1.0]
    }
    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, DataError> {
        unreachable!("the presenter reads no brick")
    }
}

fn presenter(dims: [u32; 3]) -> (Presenter, Document) {
    let mut sources = Sources::new();
    sources.insert(
        "glucose".into(),
        Arc::new(Field(VolumeGrid::new(dims, 2, 2.0, Vec3::ZERO))) as Arc<dyn BrickSource>,
    );
    let doc = Document {
        panels: vec![Panel {
            variable: "glucose".into(),
            settings: PanelSettings::default(),
        }],
        ..Document::new(None)
    };
    (Presenter::new(&doc, sources), doc)
}

fn port() -> ViewPort {
    ViewPort {
        panel: 0,
        size: [400, 300],
        scale: 1.0,
        clear: ViewPort::CLEAR,
    }
}

fn slice_of(scene: &RenderScene) -> Option<SliceLayer> {
    scene.layers.iter().find_map(|l| match l.kind {
        LayerKind::Slice(s) => Some(s),
        _ => None,
    })
}

#[test]
fn a_3d_store_opens_on_z_at_mid_height() {
    let (mut p, doc) = presenter([40, 30, 20]);
    let (scene, requests, notes) = p.frame(&doc, &[port()]);
    let slice = slice_of(&scene).expect("a slice");
    assert_eq!(slice.axis, voxstrata_render::Axis::Z);
    assert_eq!(slice.position, 20.0, "the middle of 0..40 um");
    assert!(notes.is_empty(), "{notes:?}");
    // the slice bar: z over the grid's extent, at the middle
    let bar = p.slice_bar(&doc).expect("a 3D store has a slice bar");
    assert_eq!(
        (bar.axis, bar.position, bar.bounds),
        (Axis::Z, 20.0, [0.0, 40.0])
    );
    // the bricks of the plane, the coarsest first
    assert!(!requests.is_empty());
    assert!(requests.iter().all(|r| r.priority == Priority::Visible));
    assert_eq!(requests[0].key.level, 1);
}

#[test]
fn slice_position_is_clamped() {
    let (mut p, mut doc) = presenter([40, 30, 20]);
    doc.shared.slice.axis = Axis::X;
    doc.shared.slice.position_um = [Some(9999.0), None, Some(-5.0)];
    let (scene, _, _) = p.frame(&doc, &[port()]);
    let slice = slice_of(&scene).expect("a slice");
    assert_eq!(slice.axis, voxstrata_render::Axis::X);
    assert_eq!(slice.position, 80.0, "the upper bound of x");
    assert_eq!(p.slice_bar(&doc).expect("a bar").position, 80.0);
    doc.shared.slice.axis = Axis::Z;
    let (scene, _, _) = p.frame(&doc, &[port()]);
    assert_eq!(slice_of(&scene).expect("a slice").position, 0.0);
    // an axis not chosen yet opens at its middle
    doc.shared.slice.axis = Axis::Y;
    let (scene, _, _) = p.frame(&doc, &[port()]);
    assert_eq!(slice_of(&scene).expect("a slice").position, 30.0);
}

#[test]
fn a_plane_which_cuts_nothing_says_so() {
    // a store one voxel thick along x: a slice across z cuts one line of voxels, not drawn
    let (mut p, doc) = presenter([1, 30, 20]);
    let (scene, requests, notes) = p.frame(&doc, &[port()]);
    assert_eq!(slice_of(&scene), None);
    assert!(requests.is_empty());
    let texts: Vec<&str> = notes.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        texts,
        ["This store is one voxel thick along x: the slice across x shows it, not one across z."]
    );
    // the slice across x shows it
    let mut doc = doc;
    doc.shared.slice.axis = Axis::X;
    let (scene, _, notes) = p.frame(&doc, &[port()]);
    assert!(slice_of(&scene).is_some());
    assert!(notes.is_empty());
}

#[test]
fn a_store_flat_along_z_is_a_2d_result_without_slice_controls() {
    let (mut p, mut doc) = presenter([40, 30, 1]);
    assert_eq!(p.slice_bar(&doc), None);
    // whatever axis the document asks for, the picture is the store's plane
    doc.shared.slice.axis = Axis::X;
    let (scene, _, notes) = p.frame(&doc, &[port()]);
    let slice = slice_of(&scene).expect("a slice");
    assert_eq!(slice.axis, voxstrata_render::Axis::Z);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_panel_says_the_level_it_is_drawn_from() {
    // 200 x 200 voxels at about one a pixel: 16 bricks of level 0, 4 of level 1, 1 of level 2;
    // a budget of 2 bricks holds level 2
    let mut sources = Sources::new();
    sources.insert(
        "glucose".into(),
        Arc::new(Field(VolumeGrid::new([200, 200, 8], 3, 1.0, Vec3::ZERO))) as Arc<dyn BrickSource>,
    );
    let doc = Document {
        panels: vec![Panel {
            variable: "glucose".into(),
            settings: PanelSettings::default(),
        }],
        ..Document::new(None)
    };
    let mut p = Presenter::new(&doc, sources);
    p.set_atlas_slots(2);
    let view = ViewPort {
        panel: 0,
        size: [200, 200],
        scale: 1.0,
        clear: ViewPort::CLEAR,
    };
    let (scene, requests, notes) = p.frame(&doc, &[view]);
    let slice = slice_of(&scene).expect("a slice");
    assert_eq!(slice.level, 2);
    assert!(requests.len() <= 2, "{requests:?}");
    let texts: Vec<&str> = notes.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "The GPU budget holds the picture only in part: open with a larger budget (MiB).",
            "Drawn from level 2 where the budget holds it, from coarser levels elsewhere.",
        ]
    );
    // with the budget it needs, level 0 and no note
    p.set_atlas_slots(64);
    let (scene, _, notes) = p.frame(&doc, &[view]);
    assert_eq!(slice_of(&scene).expect("a slice").level, 0);
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn voxel_edges_under_4_px_are_said_to_be_hidden() {
    let (mut p, mut doc) = presenter([40, 30, 20]);
    doc.panels[0].settings.edges = Some(true);
    // fitted: 400 x 300 px over 80 x 60 um, about 9 px a voxel of 2 um: edges drawn
    let (_, _, notes) = p.frame(&doc, &[port()]);
    assert!(notes.is_empty(), "{notes:?}");
    let small = ViewPort {
        size: [100, 75],
        ..port()
    };
    let (_, _, notes) = p.frame(&doc, &[small]);
    let texts: Vec<&str> = notes.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(texts, ["Voxel edges hidden: voxels under 4 px at level 0."]);
}

fn three_d(doc: &mut Document, mode: voxstrata_doc::Mode3d) {
    doc.panels[0].settings.view = voxstrata_doc::ViewKind::ThreeD;
    doc.panels[0].settings.mode = mode;
}

#[test]
fn the_3d_view_opens_on_the_cutaway_clipped_by_the_slice() {
    use voxstrata_render::{Clip, Side};
    let (mut p, mut doc) = presenter([40, 30, 20]);
    three_d(&mut doc, voxstrata_doc::Mode3d::Cutaway);
    let cutaway = |p: &mut Presenter, doc: &Document| {
        let (scene, _, notes) = p.frame(doc, &[port()]);
        assert!(notes.is_empty(), "{notes:?}");
        scene
            .layers
            .iter()
            .find_map(|l| match l.kind {
                LayerKind::Cutaway(c) => Some(c),
                _ => None,
            })
            .expect("a cutaway")
    };
    // the part below the slice's plane, z at mid-height; the lumens' neutral grey
    let c = cutaway(&mut p, &doc);
    assert_eq!(
        c.clip,
        Some(Clip::across(voxstrata_render::Axis::Z, 20.0, Side::Below))
    );
    assert_eq!(c.lumen_grey, voxstrata_doc::present::LUMEN_GREY);
    // the flip keeps the other side; a moved slice moves the cut
    doc.shared.side = voxstrata_doc::Side::High;
    doc.shared.slice.axis = Axis::X;
    doc.shared.slice.position_um[0] = Some(12.5);
    let c = cutaway(&mut p, &doc);
    assert_eq!(
        c.clip,
        Some(Clip::across(voxstrata_render::Axis::X, 12.5, Side::Above))
    );
    // the clip off: the whole surface
    doc.shared.clip = false;
    assert_eq!(cutaway(&mut p, &doc).clip, None);
}

#[test]
fn the_documents_camera_turns_by_its_degrees() {
    let (mut p, mut doc) = presenter([40, 30, 20]);
    three_d(&mut doc, voxstrata_doc::Mode3d::Cutaway);
    // a quarter turn about z, level: the eye on +y of the target
    doc.shared.camera = Some(voxstrata_doc::CameraState {
        target: [10.0, 20.0, 5.0],
        yaw: 90.0,
        pitch: 0.0,
        distance: 100.0,
    });
    let (scene, _, _) = p.frame(&doc, &[port()]);
    let camera = scene.views[0].camera;
    assert!(
        (camera.eye - Vec3::new(10.0, 120.0, 5.0)).length() < 1e-3,
        "{camera:?}"
    );
}

#[test]
fn the_volume_mode_is_clipped_by_the_same_plane() {
    use voxstrata_render::{Clip, Side};
    let (mut p, mut doc) = presenter([40, 30, 20]);
    three_d(&mut doc, voxstrata_doc::Mode3d::Volume);
    let (scene, _, _) = p.frame(&doc, &[port()]);
    let v = scene
        .layers
        .iter()
        .find_map(|l| match l.kind {
            LayerKind::Volume(v) => Some(v),
            _ => None,
        })
        .expect("a volume");
    assert_eq!(
        v.clip,
        Some(Clip::across(voxstrata_render::Axis::Z, 20.0, Side::Below))
    );
}

#[test]
fn a_store_one_voxel_thick_shows_in_the_cutaway_but_not_the_volume() {
    let (mut p, mut doc) = presenter([1, 30, 20]);
    three_d(&mut doc, voxstrata_doc::Mode3d::Cutaway);
    let (scene, _, notes) = p.frame(&doc, &[port()]);
    assert!(notes.is_empty(), "{notes:?}");
    assert!(
        scene
            .layers
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Cutaway(_)))
    );
    three_d(&mut doc, voxstrata_doc::Mode3d::Volume);
    let (scene, _, notes) = p.frame(&doc, &[port()]);
    assert_eq!(
        notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
        [
            "The volume view needs more than one layer, and this store is one voxel thick along x: \
          the slice view shows it."
        ]
    );
    assert!(
        !scene
            .layers
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Volume(_)))
    );
}

/// A field whose values are 0.5 at every time.
struct Uniform(VolumeGrid);

impl BrickSource for Uniform {
    fn grid(&self) -> VolumeGrid {
        self.0
    }
    fn times(&self) -> u32 {
        4
    }
    fn value_range(&self) -> [f32; 2] {
        [0.5, 0.5]
    }
    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, DataError> {
        unreachable!("the presenter reads no brick")
    }
}

fn iso_doc(source: Arc<dyn BrickSource>) -> (Presenter, Document) {
    let mut sources = Sources::new();
    sources.insert("glucose".into(), source);
    let mut doc = Document {
        panels: vec![Panel {
            variable: "glucose".into(),
            settings: PanelSettings::default(),
        }],
        ..Document::new(None)
    };
    three_d(&mut doc, voxstrata_doc::Mode3d::Iso);
    (Presenter::new(&doc, sources), doc)
}

fn field() -> Arc<dyn BrickSource> {
    Arc::new(Field(VolumeGrid::new([40, 30, 20], 2, 2.0, Vec3::ZERO)))
}

fn meshes(scene: &RenderScene) -> Vec<voxstrata_render::MeshLayer> {
    scene
        .layers
        .iter()
        .filter_map(|l| match l.kind {
            LayerKind::Mesh(m) => Some(m),
            _ => None,
        })
        .collect()
}

/// Every iso-surface the presenter wants, built: mesh ids from 100, `triangles` each.
fn build(p: &mut Presenter, doc: &Document, triangles: u32, complete: bool, span: [f32; 2]) {
    for (i, want) in p.iso_wants(doc).iter().enumerate() {
        p.set_iso(
            want,
            IsoDrawn {
                mesh: 100 + i as u64,
                triangles,
                complete,
                span: Some(span),
            },
        );
    }
}

/// The linear colour of `place` on the viridis map.
fn viridis(place: f32) -> [f32; 4] {
    let lin = |c: f32| {
        let c = (c * 255.0).round() / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b] = voxstrata_render::Colormap::Viridis.sample(place).map(lin);
    [r, g, b, 1.0]
}

#[test]
fn the_iso_mode_draws_three_levels_inside_the_see_through_boundary() {
    let (mut p, mut doc) = iso_doc(field());
    doc.shared.tissue_opacity = 0.3;
    let wants = p.iso_wants(&doc);
    assert_eq!(
        wants.iter().map(|w| w.value).collect::<Vec<_>>(),
        [0.25, 0.5, 0.75]
    );
    build(&mut p, &doc, 10, true, [0.0, 1.0]);
    let (scene, _, notes) = p.frame(&doc, &[port()]);
    assert!(notes.is_empty(), "{notes:?}");
    let boundary = scene
        .layers
        .iter()
        .find_map(|l| match l.kind {
            LayerKind::Cutaway(c) => Some(c),
            _ => None,
        })
        .expect("the boundary");
    assert_eq!((boundary.opacity, boundary.cut_face), (0.3, false));
    let m = meshes(&scene);
    assert_eq!(
        m.iter().map(|m| m.mesh).collect::<Vec<_>>(),
        [100, 101, 102]
    );
    assert!(m.iter().all(|m| m.lit && m.clip == boundary.clip));
}

#[test]
fn a_coarser_surface_stands_in_until_the_finer_one_is_built() {
    let (mut p, doc) = iso_doc(field());
    let wants = p.iso_wants(&doc);
    assert!(wants.iter().all(|w| w.lod == 0));
    // of the coarsest level, which is there first
    let stand_ins: Vec<_> = wants.iter().filter_map(|w| p.iso_stand_in(w)).collect();
    assert_eq!(
        stand_ins
            .iter()
            .map(|w| (w.lod, w.value))
            .collect::<Vec<_>>(),
        [(1, 0.25), (1, 0.5), (1, 0.75)]
    );
    let drawn = |mesh, complete| IsoDrawn {
        mesh,
        triangles: 10,
        complete,
        span: Some([0.0, 1.0]),
    };
    for (i, want) in stand_ins.iter().enumerate() {
        p.set_iso(want, drawn(200 + i as u64, false));
    }
    let shown = |p: &mut Presenter| {
        let (scene, _, notes) = p.frame(&doc, &[port()]);
        assert!(
            notes.is_empty(),
            "of the surface asked for alone: {notes:?}"
        );
        meshes(&scene).iter().map(|m| m.mesh).collect::<Vec<_>>()
    };
    assert_eq!(shown(&mut p), [200, 201, 202]);
    // each gives way as its finer one comes
    p.set_iso(&wants[1], drawn(101, true));
    assert_eq!(shown(&mut p), [200, 101, 202]);
    // a store of one level has no coarser one
    let (p, doc) = iso_doc(Arc::new(Field(VolumeGrid::new(
        [40, 30, 20],
        1,
        2.0,
        Vec3::ZERO,
    ))));
    assert!(
        p.iso_wants(&doc)
            .iter()
            .all(|w| p.iso_stand_in(w).is_none())
    );
}

#[test]
fn iso_colours_are_their_levels() {
    let (mut p, mut doc) = iso_doc(field());
    build(&mut p, &doc, 10, true, [0.0, 1.0]);
    let (scene, _, _) = p.frame(&doc, &[port()]);
    let colours: Vec<_> = meshes(&scene).iter().map(|m| m.colour).collect();
    assert_eq!(colours, [viridis(0.25), viridis(0.5), viridis(0.75)]);
    // in a log scale too: the colour of the level's place in the decades
    doc.panels[0].settings.range = voxstrata_doc::RangeMode::Fixed {
        lo: 1.0,
        hi: 1000.0,
    };
    doc.panels[0].settings.log = Some(true);
    build(&mut p, &doc, 10, true, [1.0, 1000.0]);
    let (scene, _, _) = p.frame(&doc, &[port()]);
    let place = |v: f32| (v / 1.0).ln() / 1000f32.ln();
    let colours: Vec<_> = meshes(&scene).iter().map(|m| m.colour).collect();
    assert_eq!(
        colours,
        [
            viridis(place(5.62)),
            viridis(place(31.6)),
            viridis(place(178.0))
        ]
    );
}

#[test]
fn an_edited_level_stays_in_units_and_follows_no_range() {
    use voxstrata_doc::Iso;
    let (p, mut doc) = iso_doc(field());
    doc.panels[0].settings.iso = [Iso::At(0.3), Iso::Off, Iso::Auto];
    let values = |p: &Presenter, doc: &Document| {
        p.iso_wants(doc).iter().map(|w| w.value).collect::<Vec<_>>()
    };
    assert_eq!(values(&p, &doc), [0.3, 0.75]);
    doc.panels[0].settings.range = voxstrata_doc::RangeMode::Fixed { lo: 0.0, hi: 10.0 };
    assert_eq!(values(&p, &doc), [0.3, 7.5]);
}

#[test]
fn a_level_outside_the_field_draws_nothing_and_says_why() {
    let (mut p, doc) = iso_doc(field());
    build(&mut p, &doc, 0, true, [0.2, 0.4]);
    let (scene, _, notes) = p.frame(&doc, &[port()]);
    assert!(meshes(&scene).is_empty());
    assert_eq!(
        notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
        ["No iso-surface of glucose at 0\u{a0}s: its values lie between 0.200 and 0.400."]
    );
    // a uniform field there
    build(&mut p, &doc, 0, true, [0.5, 0.5]);
    let (_, _, notes) = p.frame(&doc, &[port()]);
    assert_eq!(
        notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
        ["No iso-surface of glucose at 0\u{a0}s: its values are uniform there (0.500)."]
    );
}

#[test]
fn a_uniform_field_says_so() {
    let (mut p, mut doc) = iso_doc(Arc::new(Uniform(VolumeGrid::new(
        [40, 30, 20],
        2,
        2.0,
        Vec3::ZERO,
    ))));
    assert!(p.iso_wants(&doc).is_empty());
    let (_, _, notes) = p.frame(&doc, &[port()]);
    assert_eq!(
        notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
        ["glucose is uniform at all times (0.500): it has no default iso levels."]
    );
    doc.panels[0].settings.range = voxstrata_doc::RangeMode::Fixed { lo: 0.5, hi: 0.5 };
    let (_, _, notes) = p.frame(&doc, &[port()]);
    assert_eq!(
        notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
        ["The colour range of glucose has no width (0.500): it gives no default iso levels."]
    );
}

#[test]
fn an_iso_surface_over_the_device_limit_is_told_incomplete() {
    let (mut p, doc) = iso_doc(field());
    p.set_triangle_limit(1000);
    build(&mut p, &doc, 1000, false, [0.0, 1.0]);
    let (_, _, notes) = p.frame(&doc, &[port()]);
    assert_eq!(
        notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
        [
            "The iso-surface is incomplete: it has more triangles than the graphics device holds \
          (1,000); those past them are not drawn."
        ]
    );
}

#[test]
fn vessel_trees_are_drawn_in_3d_as_the_panel_and_the_shared_settings_say() {
    use voxstrata_doc::present::VesselTrees;
    use voxstrata_doc::{VesselColour, VesselStyle};
    use voxstrata_render::{TubeColour, TubeStyle, TubesLayer};
    let (mut p, mut doc) = presenter([40, 30, 20]);
    let tubes = |p: &mut Presenter, doc: &Document| -> (Option<TubesLayer>, Vec<String>) {
        let (scene, _, notes) = p.frame(doc, &[port()]);
        let tubes = scene.layers.iter().find_map(|l| match &l.kind {
            LayerKind::Tubes(t) => Some(t.clone()),
            _ => None,
        });
        (tubes, notes.into_iter().map(|n| n.text).collect())
    };
    // a store without trees, or the 2D view: none
    three_d(&mut doc, voxstrata_doc::Mode3d::Cutaway);
    assert_eq!(tubes(&mut p, &doc).0, None);
    p.set_vessels(Some(VesselTrees {
        trees: vec!["A".into(), "P".into(), "V".into()],
        not_drawn: 0,
        lumen: true,
    }));
    doc.panels[0].settings.view = voxstrata_doc::ViewKind::TwoD;
    assert_eq!(tubes(&mut p, &doc).0, None);
    // 3D: tubes of the variable's volume, by its lumen and its scale, cut as the tissue is, to
    // the grid's box
    three_d(&mut doc, voxstrata_doc::Mode3d::Cutaway);
    let (t, notes) = tubes(&mut p, &doc);
    let t = t.expect("the trees");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(Some(t.tubes), p.volume_of("glucose"));
    assert_eq!(t.style, TubeStyle::Tubes);
    assert!(matches!(t.colour, TubeColour::Value { .. }));
    assert_eq!(t.visible_trees, 0b111);
    assert!(t.clip.is_some());
    assert_eq!(t.bounds, (Vec3::ZERO, Vec3::new(80.0, 60.0, 40.0)));
    assert_eq!(t.opacity, 1.0);
    // the shared settings: trees shown, their opacity, whole trees
    doc.shared.trees = Some(vec!["V".into(), "A".into()]);
    doc.shared.vessel_opacity = 0.4;
    doc.shared.whole_trees = true;
    let t = tubes(&mut p, &doc).0.expect("the trees");
    assert_eq!(t.visible_trees, 0b101);
    assert_eq!(t.opacity, 0.4);
    assert!(t.bounds.0.x < -1e5 && t.bounds.1.x > 1e5);
    // the panel's: by tree (the viewer's arterial red first), as lines, off
    doc.panels[0].settings.vessel_colour = VesselColour::Tree;
    doc.panels[0].settings.vessel_style = VesselStyle::Lines;
    let t = tubes(&mut p, &doc).0.expect("the trees");
    assert_eq!(t.style, TubeStyle::Lines);
    match &t.colour {
        TubeColour::Tree(colours) => {
            assert_eq!(colours.len(), 3);
            assert!(
                colours[0][0] > 0.7 && colours[0][1] < 0.1,
                "{:?}",
                colours[0]
            );
        }
        other => panic!("{other:?}"),
    }
    doc.panels[0].settings.vessel_style = VesselStyle::Off;
    assert_eq!(tubes(&mut p, &doc).0, None);
    // pieces of trees past the 32nd are said
    doc.panels[0].settings.vessel_style = VesselStyle::Tubes;
    p.set_vessels(Some(VesselTrees {
        trees: (0..40).map(|i| format!("T{i}")).collect(),
        not_drawn: 12,
        lumen: true,
    }));
    let notes = tubes(&mut p, &doc).1;
    assert!(
        notes
            .iter()
            .any(|n| n == "12 vessel pieces of trees past the 32nd are not drawn."),
        "{notes:?}"
    );
}

/// A field whose level 0 is written at even times only, of values 0 to `time + 1` at each time
/// (as its levels' ranges record them) and 0 to 10 over the run.
struct Sparse(VolumeGrid);

impl BrickSource for Sparse {
    fn grid(&self) -> VolumeGrid {
        self.0
    }
    fn times(&self) -> u32 {
        4
    }
    fn value_range(&self) -> [f32; 2] {
        [0.0, 10.0]
    }
    fn finest_level(&self, time: u32) -> u8 {
        (time % 2) as u8
    }
    fn extent_at(&self, time: u32) -> Option<[f32; 2]> {
        Some([0.0, time as f32 + 1.0])
    }
    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, DataError> {
        unreachable!("the presenter reads no brick")
    }
}

fn sparse() -> (Presenter, Document) {
    let mut sources = Sources::new();
    sources.insert(
        "glucose".into(),
        Arc::new(Sparse(VolumeGrid::new([200, 200, 8], 3, 1.0, Vec3::ZERO)))
            as Arc<dyn BrickSource>,
    );
    let doc = Document {
        panels: vec![Panel {
            variable: "glucose".into(),
            settings: PanelSettings::default(),
        }],
        ..Document::new(None)
    };
    let mut p = Presenter::new(&doc, sources);
    p.set_atlas_slots(64);
    (p, doc)
}

#[test]
fn a_time_without_level_0_says_the_level_it_is_drawn_from() {
    let (mut p, mut doc) = sparse();
    let view = ViewPort {
        panel: 0,
        size: [200, 200],
        scale: 1.0,
        clear: ViewPort::CLEAR,
    };
    let texts = |notes: &[voxstrata_doc::present::PanelNote]| -> Vec<String> {
        notes.iter().map(|n| n.text.clone()).collect()
    };
    let (_, _, notes) = p.frame(&doc, &[view]);
    assert!(notes.is_empty(), "time 0 holds level 0: {notes:?}");
    doc.shared.time = Some(1.0);
    let (scene, _, notes) = p.frame(&doc, &[view]);
    assert_eq!(slice_of(&scene).expect("a slice").level, 1);
    assert_eq!(
        texts(&notes),
        ["Level 0 is not written at this time: drawn from level 1."]
    );
    three_d(&mut doc, voxstrata_doc::Mode3d::Cutaway);
    let (_, _, notes) = p.frame(&doc, &[view]);
    assert!(
        texts(&notes).contains(&"Level 0 is not written at this time: drawn from level 1.".into()),
        "{notes:?}"
    );
}

#[test]
fn the_range_of_this_time_follows_the_time_shown() {
    let (mut p, mut doc) = sparse();
    doc.panels[0].settings.range = voxstrata_doc::RangeMode::ThisTime;
    let hi = |p: &mut Presenter, doc: &Document| {
        let (scene, _, _) = p.frame(doc, &[port()]);
        match slice_of(&scene).expect("a slice").scale {
            voxstrata_render::Scale::Linear { hi, .. } => hi,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(hi(&mut p, &doc), 1.0);
    doc.shared.time = Some(2.0);
    assert_eq!(hi(&mut p, &doc), 3.0);
    // the colour bar says the same
    assert!(matches!(
        p.scale(&doc, 0),
        Some(voxstrata_render::Scale::Linear { hi: 3.0, .. })
    ));
    doc.panels[0].settings.range = voxstrata_doc::RangeMode::AllTimes;
    assert_eq!(hi(&mut p, &doc), 10.0);
}

#[test]
fn a_fitted_slice_keeps_clear_of_the_bands_its_host_asks_for() {
    // 80 x 60 um on every axis's slice
    let (p, mut doc) = presenter([40, 30, 30]);
    for axis in [Axis::X, Axis::Y, Axis::Z] {
        doc.shared.slice.axis = axis;
        for clear in [[36.0, 36.0], [40.0, 90.0], [90.0, 20.0]] {
            let view = ViewPort {
                size: [400, 600],
                clear: Clearance {
                    top: clear[0],
                    bottom: clear[1],
                    corner: [0.0, 0.0],
                },
                ..port()
            };
            let [_, top, _, bottom] = p.slice_rect(&doc, &view).expect("a slice");
            let (above, below) = (top - clear[0], 600.0 - clear[1] - bottom);
            assert!(
                above >= 0.0 && below >= 0.0,
                "{axis:?}, {clear:?}: {top} to {bottom}"
            );
            // centred between the bands
            assert!(
                (above - below).abs() < 0.5,
                "{axis:?}, {clear:?}: {above} above, {below} below"
            );
        }
    }
    // a panel too short to spare its bands: the slice fitted to all of it
    let short = ViewPort {
        size: [400, 100],
        clear: Clearance {
            top: 40.0,
            bottom: 40.0,
            corner: [0.0, 0.0],
        },
        ..port()
    };
    let [_, top, _, bottom] = p.slice_rect(&doc, &short).expect("a slice");
    assert!(top < 40.0 && bottom > 60.0, "{top} to {bottom}");
}

#[test]
fn a_fitted_slice_keeps_clear_of_the_legend_in_its_corner_not_of_its_height_everywhere() {
    // 80 x 60 um across z
    let (p, mut doc) = presenter([40, 30, 30]);
    doc.shared.slice.axis = Axis::Z;
    let slice = |clear: Clearance| {
        let view = ViewPort {
            size: [800, 450],
            clear,
            ..port()
        };
        p.slice_rect(&doc, &view).expect("a slice")
    };
    let apart = |[_, _, r, b]: [f32; 4], [cw, ch]: [f32; 2]| r <= 800.0 - cw || b <= 450.0 - ch;
    let bands = Clearance {
        top: 40.0,
        bottom: 40.0,
        corner: [0.0, 0.0],
    };
    let alone = slice(bands);
    // a tall legend, narrow enough for the slice to keep clear of it beside it: the slice as
    // tall as without it, at most narrowed to pass it
    let corner = [190.0, 170.0];
    let beside = slice(Clearance { corner, ..bands });
    assert!(apart(beside, corner), "{beside:?}");
    let height = |[_, t, _, b]: [f32; 4]| b - t;
    let reserved = slice(Clearance {
        bottom: 170.0,
        ..bands
    });
    assert!(
        height(beside) > 1.25 * height(reserved),
        "beside {beside:?}, its height kept clear across the panel {reserved:?}"
    );
    assert!(height(beside) <= height(alone) + 0.01);
    // a legend too wide to pass: kept clear of by its height
    let corner = [390.0, 120.0];
    let below = slice(Clearance { corner, ..bands });
    assert!(apart(below, corner), "{below:?}");
    assert!(below[3] <= 450.0 - 120.0 + 0.01, "{below:?}");
    // no legend: as the bands alone
    assert_eq!(
        slice(Clearance {
            corner: [0.0, 0.0],
            ..bands
        }),
        alone
    );
}

#[test]
fn the_bounds_outline_is_drawn_where_no_opaque_data_fills_the_box() {
    use voxstrata_render::{BoxFill, Clip, Side};
    let (mut p, mut doc) = presenter([40, 30, 20]);
    p.look.bounds = Some([0.5, 0.5, 0.5, 1.0]);
    three_d(&mut doc, voxstrata_doc::Mode3d::Cutaway);
    let fill = |p: &mut Presenter, doc: &Document| {
        let (scene, _, _) = p.frame(doc, &[port()]);
        scene
            .layers
            .iter()
            .find_map(|l| match l.kind {
                LayerKind::Box(b) => Some(b.fill),
                _ => None,
            })
            .expect("the bounds")
    };
    // the cutaway fills the box below the cut: the outline is drawn above it
    let cut = Clip::across(voxstrata_render::Axis::Z, 20.0, Side::Below);
    assert_eq!(fill(&mut p, &doc), BoxFill::Kept(cut));
    // without a cut it fills all of it
    doc.shared.clip = false;
    assert_eq!(fill(&mut p, &doc), BoxFill::Whole);
    doc.shared.clip = true;
    // the data hidden: nothing fills it
    doc.shared.data_shown = false;
    assert_eq!(fill(&mut p, &doc), BoxFill::Nothing);
    doc.shared.data_shown = true;
    // a volume is seen through, and so is an iso-surface's boundary unless it is opaque
    three_d(&mut doc, voxstrata_doc::Mode3d::Volume);
    assert_eq!(fill(&mut p, &doc), BoxFill::Nothing);
    three_d(&mut doc, voxstrata_doc::Mode3d::Iso);
    doc.shared.tissue_opacity = 0.3;
    assert_eq!(fill(&mut p, &doc), BoxFill::Nothing);
    doc.shared.tissue_opacity = 1.0;
    assert_eq!(fill(&mut p, &doc), BoxFill::Kept(cut));
}

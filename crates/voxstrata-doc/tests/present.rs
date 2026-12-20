//! The presenter: what a document shows of its sources, panel by panel: the slice, its level
//! and the notes a panel says.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::DataError;
use voxstrata_data::schedule::Priority;
use voxstrata_data::volume::BrickSource;
use voxstrata_doc::present::{Presenter, Sources, ViewPort};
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
    doc.panels[0].settings.edges = true;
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

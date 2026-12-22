//! The presenter of a geometry store: the layers of its sets, the keys of the legend, and the
//! notes which say what is not drawn.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_doc::present::{
    AreasShown, ChainsShown, GeometryShown, KeyMark, PointsShown, PolygonsShown, Presenter,
    Sources, ViewPort, is_area_fill_layer,
};
use voxstrata_doc::{Document, Panel, PanelSettings};
use voxstrata_render::{LayerKind, Segment};

/// A flat geometry of `sets` point sets and one polygon set of `areas` area tags and `chains`
/// chain tags.
fn geometry(sets: usize, areas: usize, chains: usize) -> GeometryShown {
    let segment: Arc<[Segment]> = vec![Segment {
        a: Vec3::ZERO,
        b: Vec3::X,
        value: 0.0,
        normal: Vec3::Z,
    }]
    .into();
    GeometryShown {
        name: "slide".into(),
        bounds: (Vec3::ZERO, Vec3::new(100.0, 100.0, 0.0)),
        three_d: false,
        trees: None,
        points: (0..sets)
            .map(|k| PointsShown {
                id: 1 << 42 | k as u64,
                name: format!("set{k}"),
                labels: vec!["in".into(), "out".into()],
            })
            .collect(),
        polygons: vec![PolygonsShown {
            name: "zones".into(),
            areas: (0..areas)
                .map(|k| AreasShown {
                    tag: format!("area{k}"),
                    fem: 1 << 42 | k as u64,
                    outline: segment.clone(),
                    refused: false,
                })
                .collect(),
            chains: (0..chains)
                .map(|k| ChainsShown {
                    tag: format!("chain{k}"),
                    segments: segment.clone(),
                })
                .collect(),
        }],
    }
}

/// A presenter of `g` alone: a document of one panel of no variable.
fn alone(g: GeometryShown) -> (Presenter, Document) {
    let doc = Document {
        panels: vec![Panel {
            variable: String::new(),
            settings: PanelSettings::default(),
        }],
        ..Document::new(None)
    };
    let mut p = Presenter::new(&doc, Sources::new());
    p.set_geometry(Some(g));
    (p, doc)
}

fn port() -> ViewPort {
    ViewPort {
        panel: 0,
        size: [400, 300],
        scale: 1.0,
        clear: ViewPort::CLEAR,
    }
}

#[test]
fn the_areas_are_filled_see_through_on_their_own_layers() {
    let (mut p, doc) = alone(geometry(1, 2, 1));
    let (scene, _, notes) = p.frame(&doc, &[port()]);
    assert!(notes.is_empty(), "{notes:?}");
    let fills: Vec<_> = scene
        .layers
        .iter()
        .filter(|l| is_area_fill_layer(l.id))
        .collect();
    assert_eq!(fills.len(), 2);
    for f in fills {
        let LayerKind::Fem(fem) = &f.kind else {
            panic!("a fill is a surface: {:?}", f.kind);
        };
        // alone (nothing under them) filled by default, drawn in front of what they lie on
        assert!(f.visible);
        assert_eq!(fem.opacity, voxstrata_doc::present::AREA_OPACITY);
        assert!(fem.on_surface);
    }
    // the outlines and the chains are no fills
    let lines = scene
        .layers
        .iter()
        .filter(|l| matches!(l.kind, LayerKind::Lines(_)))
        .count();
    assert_eq!(lines, 3);
    assert!(
        scene
            .layers
            .iter()
            .filter(|l| matches!(l.kind, LayerKind::Lines(_)))
            .all(|l| !is_area_fill_layer(l.id))
    );
}

#[test]
fn sets_and_tags_past_the_layers_there_are_are_said() {
    let (mut p, doc) = alone(geometry(9, 18, 27));
    let (_, _, notes) = p.frame(&doc, &[port()]);
    let said: Vec<_> = notes.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        said,
        [
            "2 point sets past the first 7 are not drawn: set7, set8.",
            "2 area tags past the first 16 are not drawn: area16, area17.",
            "3 chain tags past the first 24 are not drawn: chain24, chain25, chain26.",
        ]
    );
    let (mut p, doc) = alone(geometry(1, 22, 0));
    let (_, _, notes) = p.frame(&doc, &[port()]);
    assert_eq!(
        notes[0].text,
        "6 area tags past the first 16 are not drawn: area16, area17, area18, area19 and 2 \
         more."
    );
}

#[test]
fn the_legend_keys_the_points_areas_and_chains_drawn() {
    let (p, doc) = alone(geometry(1, 2, 1));
    let keys = p.geometry_keys(&doc, 0);
    let names: Vec<_> = keys.iter().map(|k| k.name.as_str()).collect();
    assert_eq!(names, ["set0", "zones"]);
    let zones: Vec<_> = keys[1]
        .entries
        .iter()
        .map(|e| (e.name.as_str(), e.mark))
        .collect();
    assert_eq!(
        zones,
        [
            ("area0", KeyMark::Area),
            ("area1", KeyMark::Area),
            ("chain0", KeyMark::Line)
        ]
    );
    // each tag in its own colour
    let colours: std::collections::HashSet<_> = keys[1].entries.iter().map(|e| e.colour).collect();
    assert_eq!(colours.len(), 3);
}

#[test]
fn areas_whose_triangles_the_device_refused_are_said_not_filled() {
    let (mut p, doc) = alone(geometry(0, 2, 0));
    p.fem_refused(1 << 42 | 1, "Too large.".into());
    let (scene, _, notes) = p.frame(&doc, &[port()]);
    assert_eq!(
        scene
            .layers
            .iter()
            .filter(|l| is_area_fill_layer(l.id))
            .count(),
        1
    );
    assert_eq!(
        notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
        [
            "The areas tagged area1 are not filled: this graphics device did not take their \
          triangles. Their outlines are drawn."
        ]
    );
}

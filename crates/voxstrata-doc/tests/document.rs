//! The view/1 document: JSON, its schema, and its variables named by the store's images (the
//! query of a URL: `tests/query.rs`).

use voxstrata_data::{ImageInfo, ImageKind};
use voxstrata_doc::{
    Axis, CameraState, Colormap, Document, Iso, Mode3d, Panel, PanelSettings, RangeMode, Side,
    Source, VectorOverlay, VesselColour, VesselStyle, ViewKind, schema,
};

fn document() -> Document {
    let mut d = Document::new(Some(Source::Store {
        url: "http://127.0.0.1:8787/stores/bile-200um/result.zarr".into(),
        server: None,
    }));
    d.panels = vec![
        Panel {
            variable: "ged".into(),
            settings: PanelSettings {
                view: ViewKind::ThreeD,
                mode: Mode3d::Iso,
                iso: [Iso::At(1.5), Iso::Off, Iso::Auto],
                tags: Some(vec!["wall".into(), "outer".into()]),
                vectors: VectorOverlay::Flux("ged".into()),
                pressure_lines: true,
                vessel_style: VesselStyle::Lines,
                ..PanelSettings::default()
            },
        },
        Panel {
            variable: "cells.ged".into(),
            settings: PanelSettings {
                colormap: Colormap::Viridis,
                range: RangeMode::AllTimes,
                edges: Some(true),
                tags: Some(Vec::new()),
                vessel_colour: VesselColour::Tree,
                arrows: true,
                flow_lines: true,
                ..PanelSettings::default()
            },
        },
    ];
    d.geometry = Some("http://127.0.0.1:8787/g/geometry.zarr".into());
    let s = &mut d.shared;
    s.time = Some(960.0);
    s.camera = Some(CameraState {
        target: [100.0, 0.0, 150.5],
        yaw: -150.0,
        pitch: 30.0,
        distance: 1300.0,
    });
    s.slice.axis = Axis::X;
    s.slice.position_um = [Some(-20.5), None, None];
    s.pins = vec![vec![30120.5, 20200.0, 10.0], vec![30400.0, 20300.2, 0.0]];
    s.clip = false;
    s.side = Side::High;
    s.vessel_opacity = 0.5;
    s.trees = Some(vec!["A".into(), "V".into()]);
    s.whole_trees = true;
    s.budget_mib = Some(512);
    s.autoplay = true;
    d
}

#[test]
fn a_document_round_trips_through_json() {
    let d = document();
    let json = serde_json::to_string(&d).unwrap();
    assert!(json.contains(r#""view":"view/1""#), "{json}");
    let back: Document = serde_json::from_str(&json).unwrap();
    assert_eq!(back, d);
    // a document written before the geometry, the slide and the run were held reads
    let mut older: serde_json::Value = serde_json::to_value(&d).unwrap();
    for key in ["geometry", "slide", "run"] {
        older.as_object_mut().unwrap().remove(key);
    }
    let read: Document = serde_json::from_value(older).unwrap();
    assert_eq!((read.geometry, read.slide), (None, None));
}

#[test]
fn the_schema_validates_a_written_document() {
    let schema = schema();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let written = serde_json::to_value(document()).unwrap();
    let errors: Vec<String> = validator
        .iter_errors(&written)
        .map(|e| e.to_string())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
    let mut unknown = written.clone();
    unknown["shared"]["zoom"] = 2.into();
    assert!(!validator.is_valid(&unknown));
    let mut other = written;
    other["view"] = "view/2".into();
    assert!(!validator.is_valid(&other));
}

fn image(name: &str, kind: ImageKind) -> ImageInfo {
    ImageInfo {
        kind,
        ..ImageInfo::field(name, "")
    }
}

#[test]
fn vars_resolve_by_prefix_and_fall_back_to_the_first() {
    let images = [
        image("S", ImageKind::Field),
        image("cells.S", ImageKind::CellState),
        image("pressure", ImageKind::Property),
        image("zonation", ImageKind::Property),
    ];
    let (mut d, _) = Document::from_query(
        "p1.var=S&p2.var=cells:S&p3.var=flow:pressure&p4.var=property:zonation\
         &p5.var=zonation&p6.var=nope",
    );
    let left_out = d.resolve_vars(&images);
    let vars: Vec<&str> = d.panels.iter().map(|p| p.variable.as_str()).collect();
    assert_eq!(vars, ["S", "cells.S", "pressure", "zonation", "zonation"]);
    assert_eq!(left_out, ["nope"]);
    let (mut d, _) = Document::from_query("p1.var=nope");
    assert_eq!(d.resolve_vars(&images), ["nope"]);
    assert_eq!(d.panels.len(), 1);
    assert_eq!(d.panels[0].variable, "S");
    let mut d = Document::new(None);
    d.resolve_vars(&images);
    assert_eq!(d.panels[0].variable, "S");
}

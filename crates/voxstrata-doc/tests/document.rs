//! The view/1 document: JSON, the viewer's URL grammar, and its schema.

use voxstrata_data::{ImageInfo, ImageKind};
use voxstrata_doc::{
    Axis, CameraState, Colormap, Document, Iso, Mode3d, Panel, PanelSettings, RangeMode, Side,
    Source, VectorOverlay, VesselColour, VesselStyle, ViewKind, schema,
};

fn document() -> Document {
    let mut d = Document::new(Some(Source::Store {
        url: "http://127.0.0.1:8787/stores/bile-200um/result.zarr".into(),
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
    s.budget_mib = 512;
    s.autoplay = true;
    d
}

#[test]
fn a_document_round_trips_through_json_and_the_query() {
    let d = document();
    let json = serde_json::to_string(&d).unwrap();
    assert!(json.contains(r#""view":"view/1""#), "{json}");
    let back: Document = serde_json::from_str(&json).unwrap();
    assert_eq!(back, d);
    let query = d.to_query();
    let (parsed, notes) = Document::from_query(&query);
    assert!(notes.is_empty(), "{query}: {notes:?}");
    // the query holds what the viewer's URL holds: not the colour mapping
    assert_eq!(parsed, d, "{query}");
    // a default document has an empty query
    assert_eq!(Document::new(None).to_query(), "");
}

#[test]
fn the_query_is_the_viewers() {
    let (d, notes) = Document::from_query(
        "?result=../x/result.zarr&vars=S,P&view=3d;2d&mode=volume&iso=1.5,2.7,off;101,,102.1\
         &cam=100,0,150,-150,30,1300&slice=x:0&side=above&clip=off&time=960&trees=none\
         &vop=0.25&tags=wall;none&plines=1;0&aop=0.5&budget=512&theme=dark",
    );
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(
        d.source,
        Some(Source::Store {
            url: "../x/result.zarr".into()
        })
    );
    let vars: Vec<&str> = d.panels.iter().map(|p| p.variable.as_str()).collect();
    assert_eq!(vars, ["S", "P"]);
    let [a, b] = [&d.panels[0].settings, &d.panels[1].settings];
    assert_eq!((a.view, b.view), (ViewKind::ThreeD, ViewKind::TwoD));
    assert_eq!((a.mode, b.mode), (Mode3d::Volume, Mode3d::Volume));
    assert_eq!(a.iso, [Iso::At(1.5), Iso::At(2.7), Iso::Off]);
    assert_eq!(b.iso, [Iso::At(101.0), Iso::Auto, Iso::At(102.1)]);
    assert_eq!(a.tags, Some(vec!["wall".to_owned()]));
    assert_eq!(b.tags, Some(Vec::new()));
    assert_eq!((a.pressure_lines, b.pressure_lines), (true, false));
    assert_eq!((a.arrows_opacity, b.arrows_opacity), (0.5, 0.5));
    let s = &d.shared;
    assert_eq!(s.slice.axis, Axis::X);
    assert_eq!(s.slice.position_um, [Some(0.0), None, None]);
    assert_eq!((s.side, s.clip, s.time), (Side::High, false, Some(960.0)));
    assert_eq!(s.trees, Some(Vec::new()));
    assert_eq!((s.vessel_opacity, s.budget_mib), (0.25, 512));
    assert_eq!(s.camera.unwrap().distance, 1300.0);
}

fn notes_of(query: &str) -> (Document, Vec<String>) {
    let (d, notes) = Document::from_query(query);
    (d, notes.into_iter().map(|n| n.text).collect())
}

#[test]
fn unknown_query_values_are_noted_and_shown_as_default() {
    let (d, notes) = notes_of("mode=foo");
    assert_eq!(d.panels[0].settings.mode, Mode3d::Cutaway);
    assert_eq!(
        notes,
        ["The 3D mode foo is not known: the cutaway is shown."]
    );
    let (d, notes) = notes_of("budget=abc");
    assert_eq!(d.shared.budget_mib, 256);
    assert_eq!(
        notes,
        ["The budget abc is not a number of MiB above 0: 256 MiB are used."]
    );
    let (d, notes) = notes_of("iso=1,x,3");
    assert_eq!(
        d.panels[0].settings.iso,
        [Iso::At(1.0), Iso::Auto, Iso::At(3.0)]
    );
    assert_eq!(
        notes,
        ["The iso level x is not a number: the default level is shown."]
    );
    let (d, notes) = notes_of("vars=a,b&view=3d;2d;3d&vstyle=wavy&clip=maybe&cam=1,2");
    assert_eq!(d.panels.len(), 2);
    assert_eq!(d.panels[0].settings.vessel_style, VesselStyle::Tubes);
    assert!(d.shared.clip);
    assert_eq!(d.shared.camera, None);
    assert_eq!(
        notes,
        [
            "The view are of 3 panels, not 2: the others are left out.",
            "A panel's vessel style wavy is none of tubes, lines, off: tubes is shown.",
            "The clip maybe is neither on nor off: the clip is on.",
            "The camera 1,2 is not one: the default view is shown.",
        ]
    );
    let (_, notes) = notes_of("plines=yes&vop=2");
    assert_eq!(
        notes,
        [
            "The pressure lines yes are neither 1 nor 0: they are off.",
            "The vessels' opacity 2 is not a share from 0 to 1: they are opaque.",
        ]
    );
}

#[test]
fn more_than_eight_pins_are_dropped_with_a_note() {
    let pins: Vec<String> = (0..9).map(|i| format!("{i},1,2")).collect();
    let (d, notes) = notes_of(&format!("pins={}", pins.join(";")));
    assert_eq!(d.shared.pins.len(), 8);
    assert_eq!(d.shared.pins[7], [7.0, 1.0, 2.0]);
    assert_eq!(notes, ["At most 8 points: 1 dropped."]);
    // points of 2 and 3 coordinates are kept: the window drops those of the other dimension
    // than its store's
    let (d, notes) = notes_of("pins=1,2;3,4,5");
    assert_eq!(d.shared.pins, vec![vec![1.0, 2.0], vec![3.0, 4.0, 5.0]]);
    assert!(notes.is_empty(), "{notes:?}");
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
    let (mut d, _) =
        Document::from_query("vars=S,cells:S,flow:pressure,property:zonation,zonation,nope");
    d.resolve_vars(&images);
    let vars: Vec<&str> = d.panels.iter().map(|p| p.variable.as_str()).collect();
    assert_eq!(vars, ["S", "cells.S", "pressure", "zonation", "zonation"]);
    let (mut d, _) = Document::from_query("vars=nope");
    d.resolve_vars(&images);
    assert_eq!(d.panels.len(), 1);
    assert_eq!(d.panels[0].variable, "S");
    let mut d = Document::new(None);
    d.resolve_vars(&images);
    assert_eq!(d.panels[0].variable, "S");
}

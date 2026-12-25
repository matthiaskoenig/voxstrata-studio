//! A panel's flow: pressure lines and flow arrows of the Lines bar, the Vectors overlay in their
//! place, and what a store without them says.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_doc::present::{
    FlowData, FlowImages, FlowWant, Presenter, Setting, Sources, VectorField, ViewPort,
};
use voxstrata_doc::{Document, Panel, PanelSettings, VectorOverlay, ViewKind};
use voxstrata_pipeline::arrows::VectorSource;
use voxstrata_pipeline::slice::{SliceValues, SliceValues3};
use voxstrata_render::volume::{BrickKey, VolumeGrid};
use voxstrata_render::{LayerKind, RenderScene};

/// An image of 40 x 30 x 20 voxels of 2 um whose values span `range`; its bricks are never read.
struct Image([f32; 2], &'static str);

impl BrickSource for Image {
    fn grid(&self) -> VolumeGrid {
        VolumeGrid::new([40, 30, 20], 2, 2.0, Vec3::ZERO)
    }
    fn times(&self) -> u32 {
        1
    }
    fn value_range(&self) -> [f32; 2] {
        self.0
    }
    fn units(&self) -> String {
        self.1.into()
    }
    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, DataError> {
        unreachable!("the presenter reads no brick")
    }
}

fn image(range: [f32; 2], units: &'static str) -> Arc<dyn BrickSource> {
    Arc::new(Image(range, units))
}

fn vectors(range: [f32; 2], units: &'static str) -> VectorSource {
    VectorSource {
        x: image(range, units),
        y: image(range, units),
        z: image(range, units),
    }
}

/// A presenter of the phase image `phase` with the flow images `flow`; one panel of it.
fn presenter(flow: FlowImages) -> (Presenter, Document) {
    let mut sources = Sources::new();
    sources.insert("phase".into(), image([0.0, 1.0], ""));
    let doc = Document {
        panels: vec![Panel {
            variable: "phase".into(),
            settings: PanelSettings::default(),
        }],
        ..Document::new(None)
    };
    let mut p = Presenter::new(&doc, sources);
    p.set_flow(flow);
    (p, doc)
}

fn frame(p: &mut Presenter, doc: &Document) -> (RenderScene, Vec<String>) {
    let port = ViewPort {
        panel: 0,
        size: [400, 300],
        scale: 1.0,
        clear: ViewPort::CLEAR,
    };
    let (scene, _, notes) = p.frame(doc, &[port]);
    (scene, notes.into_iter().map(|n| n.text).collect())
}

/// A plane of 40 x 30 voxels across z of the values `f(i, j)`, 2 um apart.
fn plane(f: impl Fn(u32, u32) -> f32) -> SliceValues {
    let mut values = Vec::new();
    for j in 0..30 {
        for i in 0..40 {
            values.push(f(i, j));
        }
    }
    SliceValues {
        values,
        width: 40,
        height: 30,
        origin_um: [1.0, 1.0, 20.0],
        step_um: [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
    }
}

/// Answer every flow want: the pressure rising along x, the vectors along x of `speed`.
fn answer(p: &mut Presenter, speed: f32) {
    for want in p.take_flow_wants() {
        let data = match &want {
            FlowWant::Pressure(_) => FlowData::Pressure(Arc::new(plane(|i, _| i as f32 * 25.0))),
            FlowWant::Vectors(_) => FlowData::Vectors(Arc::new(SliceValues3 {
                x: plane(|_, _| speed),
                y: plane(|_, _| 0.0),
                z: plane(|_, _| 0.0),
            })),
            FlowWant::Lines { .. } => FlowData::Lines(Arc::from(Vec::new())),
            FlowWant::Tags(_) => unreachable!("no tags"),
        };
        p.set_flow_data(&want, data);
    }
}

#[test]
fn a_store_without_velocities_turns_flow_off_with_a_note() {
    let (mut p, mut doc) = presenter(FlowImages {
        pressure: Some(image([0.0, 1000.0], "Pa")),
        velocity: None,
        fluxes: Vec::new(),
        tags: None,
    });
    let caps = p.caps(&doc, 0);
    assert!(!caps.flow && caps.pressure);
    let no_velocity = "The store holds no velocity (a run before it was stored): no flow is drawn.";
    assert_eq!(caps.reason(Setting::Flow), Some(no_velocity));
    let s = &mut doc.panels[0].settings;
    s.pressure_lines = true;
    s.arrows = true;
    s.flow_lines = true;
    let (_, notes) = frame(&mut p, &doc);
    assert_eq!(notes, vec![no_velocity.to_owned()]);
    // the pressure lines are read for the plane, then drawn at their levels
    let wants = p.take_flow_wants();
    assert!(
        matches!(wants.as_slice(), [FlowWant::Pressure(_)]),
        "{wants:?}"
    );
    p.set_flow_data(
        &wants[0],
        FlowData::Pressure(Arc::new(plane(|i, _| i as f32 * 25.0))),
    );
    let (scene, _) = frame(&mut p, &doc);
    let lines: Vec<_> = scene
        .layers
        .iter()
        .filter_map(|l| match &l.kind {
            LayerKind::Lines(lines) => Some(lines.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(lines.len(), 1);
    assert!(!lines[0].segments.is_empty());
    assert!(
        !scene
            .layers
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Glyphs(_)))
    );
    assert_eq!(
        p.flow_legend(0).and_then(|l| l.pressure),
        Some("Pressure lines every 100\u{a0}Pa".to_owned())
    );
    // a store without pressure says so where it is asked for
    let (mut p, doc) = presenter(FlowImages::default());
    let mut doc = doc;
    doc.panels[0].settings.pressure_lines = true;
    let (_, notes) = frame(&mut p, &doc);
    assert_eq!(
        notes,
        vec!["The store holds no pressure: no pressure lines are drawn.".to_owned()]
    );
}

#[test]
fn a_phase_image_keeps_its_flux_overlay_and_reports_zero_velocity() {
    let (mut p, mut doc) = presenter(FlowImages {
        pressure: None,
        velocity: Some(VectorField::velocity(vectors([0.0, 0.0], "um/s"))),
        fluxes: vec![VectorField::flux(
            "lenvatinib",
            vectors([-2.0, 4.0], "mM*um/s"),
        )],
        tags: None,
    });
    let zero = "The fluid velocity is zero throughout the grid: no flow is drawn.";
    assert_eq!(p.caps(&doc, 0).reason(Setting::Flow), Some(zero));
    // the Vectors: the velocity is zero
    doc.panels[0].settings.vectors = VectorOverlay::Velocity;
    let (scene, notes) = frame(&mut p, &doc);
    assert_eq!(
        notes,
        vec!["Fluid velocity is zero throughout the grid (0 µm/s).".to_owned()]
    );
    assert!(
        !scene
            .layers
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Glyphs(_)))
    );
    // the flux of the phase image's store: arrows in 2D, coloured on a log scale of three
    // decades below the bound of its components
    doc.panels[0].settings.vectors = VectorOverlay::Flux("lenvatinib".into());
    let (_, notes) = frame(&mut p, &doc);
    assert!(notes.is_empty(), "{notes:?}");
    answer(&mut p, 3.0);
    let (scene, _) = frame(&mut p, &doc);
    let glyphs = scene
        .layers
        .iter()
        .find_map(|l| match &l.kind {
            LayerKind::Glyphs(g) => Some(g.clone()),
            _ => None,
        })
        .expect("the flux's arrows");
    let bound = (3.0f32 * 16.0).sqrt();
    let [lo, hi] = glyphs.scale.ends();
    assert!((hi - bound).abs() < 1e-4 && (lo - bound * 1e-3).abs() < 1e-6);
    assert!(glyphs.scale.is_log());
    assert!(!glyphs.arrows.is_empty());
    assert_eq!(glyphs.from, 0.4);
    // in 3D: lines traced from the slice through the bricks
    doc.panels[0].settings.view = ViewKind::ThreeD;
    let _ = frame(&mut p, &doc);
    let wants = p.take_flow_wants();
    assert!(
        wants.iter().any(|w| matches!(
            w,
            FlowWant::Lines {
                in_plane: false,
                ..
            }
        )),
        "{wants:?}"
    );
    // the Lines bar's flow arrows, zero velocity: none, said by its reason
    doc.panels[0].settings.view = ViewKind::TwoD;
    doc.panels[0].settings.vectors = VectorOverlay::Off;
    doc.panels[0].settings.arrows = true;
    let (scene, notes) = frame(&mut p, &doc);
    assert_eq!(notes, vec![zero.to_owned()]);
    assert!(
        !scene
            .layers
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Glyphs(_)))
    );
}

/// An image whose level 0 is not written (at its one time).
struct Coarse;

impl BrickSource for Coarse {
    fn grid(&self) -> VolumeGrid {
        VolumeGrid::new([40, 30, 20], 2, 2.0, Vec3::ZERO)
    }
    fn times(&self) -> u32 {
        1
    }
    fn value_range(&self) -> [f32; 2] {
        [0.1, 1.0]
    }
    fn finest_level(&self, _time: u32) -> u8 {
        1
    }
    fn units(&self) -> String {
        "um/s".into()
    }
    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, DataError> {
        unreachable!("the presenter reads no brick")
    }
}

#[test]
fn the_flow_reads_the_finest_level_its_images_hold() {
    let coarse = || Arc::new(Coarse) as Arc<dyn BrickSource>;
    let (mut p, mut doc) = presenter(FlowImages {
        pressure: Some(coarse()),
        velocity: Some(VectorField::velocity(VectorSource {
            x: coarse(),
            y: coarse(),
            z: coarse(),
        })),
        fluxes: Vec::new(),
        tags: None,
    });
    let s = &mut doc.panels[0].settings;
    s.pressure_lines = true;
    s.arrows = true;
    frame(&mut p, &doc);
    let wants = p.take_flow_wants();
    assert!(!wants.is_empty());
    for want in &wants {
        let level = match want {
            FlowWant::Pressure(k) | FlowWant::Vectors(k) | FlowWant::Tags(k) => k.level,
            FlowWant::Lines { plane, .. } => plane.level,
        };
        assert_eq!(level, 1, "{want:?}");
    }
}

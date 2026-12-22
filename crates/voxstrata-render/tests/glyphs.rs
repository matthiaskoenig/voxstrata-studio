//! Lines of a width in pixels and arrows: pressure lines white over a dark halo, flow arrows
//! coloured by their speed in magma from 0.4, none at an opacity of 0.

mod common;

use std::sync::Arc;

use glam::Vec3;
use voxstrata_render::{
    Arrow, Budgets, Camera, Colormap, GlyphLayer, Layer, LayerKind, LineColour, LinesLayer,
    Projection, RenderScene, Renderer, Scale, Segment, View,
};

/// Looking down z at the origin, orthographic, 64 um across 64 pixels: a pixel an um.
fn from_above() -> Camera {
    Camera {
        eye: Vec3::Z * 300.0,
        target: Vec3::ZERO,
        up: Vec3::Y,
        projection: Projection::Orthographic {
            height: 64.0,
            near: 1.0,
            far: 1000.0,
        },
    }
}

fn picture(layer: LayerKind, background: f32) -> image::RgbaImage {
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    let scene = RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: from_above(),
            background: [background, background, background, 1.0],
            layers: vec![1],
            volume_scale: 1.0,
        }],
        layers: vec![Layer {
            id: 1,
            visible: true,
            kind: layer,
        }],
    };
    pollster::block_on(r.capture(&gpu, &scene, 1, (64, 64)))
}

/// Two arrows along x at y = 10.5 (slow) and y = -9.5 (fast; on the middles of pixel rows 21
/// and 41), 40 um long.
fn arrows(opacity: f32) -> LayerKind {
    arrows_on(opacity, Scale::Log { lo: 0.001, hi: 1.0 })
}

/// [`arrows`] coloured on `scale`.
fn arrows_on(opacity: f32, scale: Scale) -> LayerKind {
    let arrow = |y: f32, speed: f32| Arrow {
        normal: Vec3::Z,
        at: Vec3::new(0.0, y, 0.0),
        dir: Vec3::X,
        length: 40.0,
        speed,
    };
    LayerKind::Glyphs(GlyphLayer {
        arrows: Arc::from(vec![arrow(10.5, 0.001), arrow(-9.5, 1.0)]),
        scale,
        colormap: Colormap::Magma,
        from: 0.4,
        opacity,
    })
}

#[test]
fn arrows_opacity_0_draws_none() {
    let drawn = picture(arrows(1.0), 0.0);
    common::assert_golden(&common::gpu(), "arrows", &drawn, 2, 0.002);
    // the slow arrow in magma at 0.4 (a red violet), the fast one in its light yellow; the
    // image's rows go down
    let brightest = |y0: u32| {
        (y0 - 2..y0 + 3)
            .map(|y| drawn.get_pixel(32, y).0)
            .max_by_key(|p| u16::from(p[0]) + u16::from(p[1]))
            .unwrap()
    };
    let (slow, fast) = (brightest(21), brightest(41));
    assert!(
        slow[0] > 120 && slow[1] < 60 && slow[2] > 100,
        "slow {slow:?}"
    );
    assert!(fast[0] > 200 && fast[1] > 200, "fast {fast:?}");
    // the head: strokes back from the tip, aside
    let head = (13..19)
        .flat_map(|y| (42..48).map(move |x| (x, y)))
        .any(|(x, y)| drawn.get_pixel(x, y).0[0] > 100);
    assert!(head, "the head of the slow arrow");
    let none = picture(arrows(0.0), 0.0);
    assert!(none.pixels().all(|p| p.0[..3] == [0, 0, 0]));
}

#[test]
fn lines_are_drawn_at_their_width_over_their_halo() {
    let line = |halo| {
        LayerKind::Lines(LinesLayer {
            segments: Arc::from(vec![Segment {
                a: Vec3::new(-30.0, 0.5, 0.0),
                b: Vec3::new(30.0, 0.5, 0.0),
                value: 0.0,
            }]),
            colour: LineColour::Fixed([1.0, 1.0, 1.0, 0.9]),
            width_px: 1.25,
            halo,
            opacity: 1.0,
        })
    };
    // on grey: the white core on row 31, the dark halo beside it
    let img = picture(line(Some(([0.0, 0.0, 0.0, 0.45], 3.25))), 0.5);
    let column: Vec<u8> = (27..36).map(|y| img.get_pixel(20, y).0[0]).collect();
    let grey = img.get_pixel(20, 10).0[0];
    let core = *column.iter().max().unwrap();
    assert!(core > 230, "{column:?}");
    assert!(
        column.iter().any(|&v| u16::from(v) + 20 < u16::from(grey)),
        "the halo: {column:?} on {grey}"
    );
    let drawn = column.iter().filter(|&&v| v != grey).count();
    assert!((3..=6).contains(&drawn), "{column:?}");
    // without the halo only the core
    let img = picture(line(None), 0.5);
    let column: Vec<u8> = (27..36).map(|y| img.get_pixel(20, y).0[0]).collect();
    assert!(
        column.iter().all(|&v| u16::from(v) + 2 >= u16::from(grey)),
        "{column:?}"
    );
}

#[test]
fn a_log_range_of_no_width_colours_as_a_linear_one() {
    // the slow arrow below 1, the fast one at it: the start of the map from 0.4 and its middle
    let linear = picture(arrows_on(1.0, Scale::Linear { lo: 1.0, hi: 1.0 }), 0.0);
    let log = picture(arrows_on(1.0, Scale::Log { lo: 1.0, hi: 1.0 }), 0.0);
    assert!(
        linear.get_pixel(32, 41).0[..3] != [0, 0, 0],
        "the fast arrow is drawn"
    );
    assert!(
        linear == log,
        "a log range of no width colours as a linear one"
    );
}

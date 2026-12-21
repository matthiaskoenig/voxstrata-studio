//! Points: sphere impostors of a size on the screen, coloured by their label, their value or one
//! colour, depth tested as spheres, cut by a clip.

mod common;

use glam::Vec3;
use voxstrata_render::{
    Budgets, Camera, Clip, Colormap, Layer, LayerKind, Point, PointColour, PointsLayer, Projection,
    RenderScene, Renderer, Scale, Side, View,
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

/// Three points along x at y = 0.5 (pixel row 31), labels 0, 1 and 2, values 0, 0.5 and 1.
fn three() -> Vec<Point> {
    [-20.0, 0.0, 20.0]
        .into_iter()
        .enumerate()
        .map(|(i, x)| Point {
            at: Vec3::new(x + 0.5, 0.5, 0.0),
            label: i as u32,
            value: i as f32 * 0.5,
        })
        .collect()
}

fn picture(points: &[Point], layer: PointsLayer, camera: Camera) -> image::RgbaImage {
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    r.add_points(&gpu, layer.points, points);
    let scene = RenderScene {
        views: vec![View {
            id: 1,
            camera,
            background: [0.0, 0.0, 0.0, 1.0],
            layers: vec![1],
            volume_scale: 1.0,
        }],
        layers: vec![Layer {
            id: 1,
            visible: true,
            kind: LayerKind::Points(layer),
        }],
    };
    pollster::block_on(r.capture(&gpu, &scene, 1, (64, 64)))
}

fn layer(colour: PointColour) -> PointsLayer {
    PointsLayer {
        points: 7,
        radius_px: 5.0,
        colour,
        opacity: 1.0,
        clip: None,
    }
}

const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

#[test]
fn points_are_spheres_of_their_size_in_their_labels_colours() {
    let img = picture(
        &three(),
        layer(PointColour::Label(vec![RED, GREEN, BLUE])),
        from_above(),
    );
    common::assert_golden(&common::gpu(), "points", &img, 2, 0.002);
    // each point's centre in its label's colour, lit full at the centre
    let centre = |x: u32| img.get_pixel(x, 31).0;
    let (r, g, b) = (centre(12), centre(32), centre(52));
    assert!(r[0] > 230 && r[1] < 20 && r[2] < 20, "red {r:?}");
    assert!(g[1] > 230 && g[0] < 20 && g[2] < 20, "green {g:?}");
    assert!(b[2] > 230 && b[0] < 20 && b[1] < 20, "blue {b:?}");
    // a radius of 5 px: lit 3 px from the centre, nothing 7 px away; darker towards the rim
    let near_rim = img.get_pixel(32 + 4, 31).0[1];
    assert!(
        near_rim > 60 && near_rim < g[1],
        "rim {near_rim} centre {}",
        g[1]
    );
    assert_eq!(img.get_pixel(32 + 7, 31).0[..3], [0, 0, 0]);
    assert_eq!(img.get_pixel(32, 31 - 7).0[..3], [0, 0, 0]);
}

#[test]
fn points_are_coloured_by_their_value_or_in_one_colour() {
    let by_value = picture(
        &three(),
        layer(PointColour::Value {
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::Grey,
        }),
        from_above(),
    );
    let grey: Vec<u8> = [12, 32, 52]
        .map(|x| by_value.get_pixel(x, 31).0[0])
        .to_vec();
    assert!(
        grey[0] < 10 && grey[1] > 100 && grey[1] < 200 && grey[2] > 240,
        "{grey:?}"
    );
    let one = picture(&three(), layer(PointColour::One(GREEN)), from_above());
    assert!(
        [12, 32, 52]
            .iter()
            .all(|&x| one.get_pixel(x, 31).0[1] > 230)
    );
}

#[test]
fn a_point_keeps_its_size_on_the_screen_at_any_distance() {
    // in perspective from afar and from near, the same radius in pixels
    let camera = |distance: f32| Camera {
        eye: Vec3::new(0.5, 0.5, distance),
        target: Vec3::new(0.5, 0.5, 0.0),
        up: Vec3::Y,
        projection: Projection::Perspective {
            fov_y: 0.8,
            near: 0.1,
            far: 10_000.0,
        },
    };
    let one = [Point {
        at: Vec3::new(0.5, 0.5, 0.0),
        label: 0,
        value: 0.0,
    }];
    let width =
        |img: &image::RgbaImage| (0..64).filter(|&x| img.get_pixel(x, 32).0[0] > 40).count();
    let near = picture(&one, layer(PointColour::One(RED)), camera(50.0));
    let far = picture(&one, layer(PointColour::One(RED)), camera(5000.0));
    let (n, f) = (width(&near), width(&far));
    assert!((9..=11).contains(&n) && n == f, "near {n} far {f}");
}

#[test]
fn a_clip_keeps_the_points_on_its_side() {
    let img = picture(
        &three(),
        PointsLayer {
            clip: Some(Clip::across(voxstrata_render::Axis::X, 10.0, Side::Below)),
            ..layer(PointColour::Label(vec![RED, GREEN, BLUE]))
        },
        from_above(),
    );
    assert!(img.get_pixel(12, 31).0[0] > 230);
    assert!(img.get_pixel(32, 31).0[1] > 230);
    assert_eq!(img.get_pixel(52, 31).0[..3], [0, 0, 0]);
}

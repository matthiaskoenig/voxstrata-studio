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
    common::assert_golden(&common::gpu(), "arrows", &drawn);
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
                normal: Vec3::ZERO,
            }]),
            colour: LineColour::Fixed([1.0, 1.0, 1.0, 0.9]),
            width_px: 1.25,
            halo,
            opacity: 1.0,
            on_top: false,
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

/// A ring of short segments (a vein's wall on a cut), as they come: in no order, some turned
/// around. Its halo and its line are whole on the outside of every bend, and see-through they are
/// no darker where two segments meet.
#[test]
fn a_ring_of_segments_is_whole_and_even_at_its_bends() {
    for sides in [8usize, 13, 24] {
        let radius = 12.0f32;
        let at = |k: usize| {
            let (sin, cos) = (std::f32::consts::TAU * (k % sides) as f32 / sides as f32).sin_cos();
            Vec3::new(radius * cos, radius * sin, 0.0)
        };
        let mut segments: Vec<Segment> = (0..sides)
            .map(|k| {
                let (a, b) = if k % 3 == 0 {
                    (at(k + 1), at(k))
                } else {
                    (at(k), at(k + 1))
                };
                Segment {
                    a,
                    b,
                    value: 0.0,
                    normal: Vec3::ZERO,
                }
            })
            .collect();
        segments.sort_by(|s, t| (s.a.x * 7.3 % 1.0).total_cmp(&(t.a.x * 7.3 % 1.0)));
        for alpha in [1.0, 0.45] {
            // a black halo alone on white: how dark each pixel of a band on it is
            let img = picture(
                LayerKind::Lines(LinesLayer {
                    segments: Arc::from(segments.clone()),
                    colour: LineColour::Fixed([0.0, 0.0, 0.0, alpha]),
                    width_px: 6.0,
                    halo: None,
                    opacity: 1.0,
                    on_top: false,
                }),
                1.0,
            );
            let mut greys = std::collections::BTreeSet::new();
            for (x, y, p) in img.enumerate_pixels() {
                let p_um = Vec3::new(x as f32 - 31.5, 31.5 - y as f32, 0.0);
                // the pixels which the line's width covers whole
                let off = segments
                    .iter()
                    .map(|s| {
                        let d = s.b - s.a;
                        let h = ((p_um - s.a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
                        p_um.distance(s.a + d * h)
                    })
                    .fold(f32::MAX, f32::min);
                if off < 2.4 {
                    greys.insert(p.0[0]);
                }
            }
            let (least, most) = (*greys.first().unwrap(), *greys.last().unwrap());
            assert!(
                most - least <= 1,
                "{sides} sides, opacity {alpha}: greys from {least} to {most}"
            );
        }
    }
}

/// A vein's wall on a cut face seen at an angle in perspective, at the scale of a liver's block:
/// the halo and the line are whole on both sides, on that towards the eye too, where the face
/// comes nearer than the line across the line's width; and so is an arrow's stroke.
#[test]
fn a_line_on_a_face_seen_at_an_angle_is_drawn_over_its_whole_width() {
    use voxstrata_render::{EdgeStyle, FemGeometry, FemLayer, FemValues};
    const FACE: u64 = 9;
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    let (side, z) = (100_000.0f32, 10_000.0f32);
    r.add_fem(
        &gpu,
        FACE,
        &FemGeometry {
            positions: vec![
                [0.0, 0.0, z],
                [side, 0.0, z],
                [side, side, z],
                [0.0, side, z],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            cell_of: vec![0; 2],
            tags: vec![0; 2],
            boundary: 2,
            edges: Vec::new(),
        },
    )
    .expect("the face");
    r.set_fem_values(&gpu, FACE, FemValues::Nodal(&[1.0; 4]))
        .expect("its values");
    let face = FemLayer {
        fem: FACE,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Grey,
        edges: EdgeStyle::Off,
        tags_shown: 0,
        tag_tint: false,
        tag_colours: Vec::new(),
        lit: false,
        opacity: 1.0,
        clip: None,
        missing: [0.0; 4],
        on_surface: false,
    };
    let middle = Vec3::new(50_000.0, 50_000.0, z);
    let sides = 24;
    let at = |k: usize| {
        let (sin, cos) = (std::f32::consts::TAU * (k % sides) as f32 / sides as f32).sin_cos();
        middle + 30_000.0 * Vec3::new(cos, sin, 0.0)
    };
    let segments: Arc<[Segment]> = (0..sides)
        .map(|k| Segment {
            a: at(k),
            b: at(k + 1),
            value: 0.0,
            normal: Vec3::Z,
        })
        .collect();
    // from steep to shallow
    for height in [150_000.0, 80_000.0, 30_000.0f32] {
        let camera = Camera {
            eye: middle + Vec3::new(-60_000.0, -150_000.0, height),
            target: middle,
            up: Vec3::Z,
            projection: Projection::Perspective {
                fov_y: 0.6,
                near: 1_000.0,
                far: 1_000_000.0,
            },
        };
        let layer = |id, kind| Layer {
            id,
            visible: true,
            kind,
        };
        let mut shot = |lines: Option<LayerKind>| {
            let mut layers = vec![layer(1, LayerKind::Fem(face.clone()))];
            layers.extend(lines.map(|l| layer(2, l)));
            let scene = RenderScene {
                volume_bricks: None,
                views: vec![View {
                    id: 1,
                    camera,
                    background: [0.0, 1.0, 0.0, 1.0],
                    layers: layers.iter().map(|l| l.id).collect(),
                    volume_scale: 1.0,
                }],
                layers,
            };
            pollster::block_on(r.capture(&gpu, &scene, 1, (128, 128)))
        };
        let img = shot(Some(LayerKind::Lines(LinesLayer {
            segments: segments.clone(),
            colour: LineColour::Fixed([1.0, 0.0, 0.0, 1.0]),
            width_px: 2.0,
            halo: Some(([0.0, 0.0, 0.0, 1.0], 6.0)),
            opacity: 1.0,
            on_top: false,
        })));
        // the pixels whose middle is within the halo, well inside its edge
        let view_proj = camera.view_proj(1.0);
        let on_screen = |p: Vec3| {
            let ndc = view_proj.project_point3(p);
            glam::Vec2::new(64.0 * (1.0 + ndc.x), 64.0 * (1.0 - ndc.y))
        };
        let (mut within, mut bare) = (0, 0);
        for (x, y, p) in img.enumerate_pixels() {
            let q = glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let off = segments
                .iter()
                .map(|s| {
                    let (a, b) = (on_screen(s.a), on_screen(s.b));
                    let h = ((q - a).dot(b - a) / (b - a).length_squared()).clamp(0.0, 1.0);
                    q.distance(a + (b - a) * h)
                })
                .fold(f32::MAX, f32::min);
            if off < 2.4 {
                within += 1;
                bare += usize::from(p.0[1] > 30);
            }
        }
        assert!(within > 300, "{within}");
        assert_eq!(bare, 0, "from {height} um: of {within} pixels of the halo");
        // an arrow of three strokes across the view: as many pixels as over nothing
        let arrow = LayerKind::Glyphs(GlyphLayer {
            arrows: Arc::from(vec![Arrow {
                normal: Vec3::Z,
                at: middle,
                dir: Vec3::X,
                length: 60_000.0,
                speed: 1.0,
            }]),
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::Magma,
            from: 0.4,
            opacity: 1.0,
        });
        let changed = |a: &image::RgbaImage, b: &image::RgbaImage| {
            a.pixels().zip(b.pixels()).filter(|(p, q)| p != q).count()
        };
        let over_face = changed(&shot(Some(arrow.clone())), &shot(None));
        let mut alone = |lines: Vec<LayerKind>| {
            let layers: Vec<Layer> = lines.into_iter().map(|l| layer(2, l)).collect();
            let scene = RenderScene {
                volume_bricks: None,
                views: vec![View {
                    id: 1,
                    camera,
                    background: [1.0, 1.0, 1.0, 1.0],
                    layers: layers.iter().map(|l| l.id).collect(),
                    volume_scale: 1.0,
                }],
                layers,
            };
            pollster::block_on(r.capture(&gpu, &scene, 1, (128, 128)))
        };
        let over_nothing = changed(&alone(vec![arrow]), &alone(Vec::new()));
        assert_eq!(over_face, over_nothing, "the arrow from {height} um");
    }
}

/// Lines within an opaque body: hidden by it, but for those drawn on top of everything.
#[test]
fn lines_on_top_are_drawn_over_what_is_in_front_of_them() {
    use voxstrata_render::{EdgeStyle, FemGeometry, FemLayer, FemValues};
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    // a square across the view, nearer the camera than the line
    let corner = |x: f32, y: f32| [x, y, 10.0];
    r.add_fem(
        &gpu,
        9,
        &FemGeometry {
            positions: vec![
                corner(-20.0, -20.0),
                corner(20.0, -20.0),
                corner(20.0, 20.0),
                corner(-20.0, 20.0),
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            cell_of: vec![0; 2],
            tags: vec![0; 2],
            boundary: 2,
            edges: Vec::new(),
        },
    )
    .expect("the square");
    r.set_fem_values(&gpu, 9, FemValues::Nodal(&[1.0; 4]))
        .expect("its values");
    for opacity in [1.0, 0.5] {
        let square = LayerKind::Fem(FemLayer {
            fem: 9,
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::Grey,
            edges: EdgeStyle::Off,
            tags_shown: 0,
            tag_tint: false,
            tag_colours: Vec::new(),
            lit: false,
            opacity,
            clip: None,
            missing: [0.0; 4],
            on_surface: false,
        });
        let mut row = |on_top: bool| {
            let line = LayerKind::Lines(LinesLayer {
                segments: Arc::from(vec![Segment {
                    a: Vec3::new(-30.0, 0.5, 0.0),
                    b: Vec3::new(30.0, 0.5, 0.0),
                    value: 0.0,
                    normal: Vec3::ZERO,
                }]),
                colour: LineColour::Fixed([1.0, 0.0, 0.0, 1.0]),
                width_px: 3.0,
                halo: None,
                opacity: 1.0,
                on_top,
            });
            let layers = [square.clone(), line].into_iter().zip(1..);
            let layers = layers.map(|(kind, id)| Layer {
                id,
                visible: true,
                kind,
            });
            let scene = RenderScene {
                volume_bricks: None,
                views: vec![View {
                    id: 1,
                    camera: from_above(),
                    background: [0.0, 0.0, 0.0, 1.0],
                    layers: vec![1, 2],
                    volume_scale: 1.0,
                }],
                layers: layers.collect(),
            };
            let img = pollster::block_on(r.capture(&gpu, &scene, 1, (64, 64)));
            // beside the square, and on it
            [5, 32].map(|x| img.get_pixel(x, 31).0)
        };
        let [beside, on] = row(true);
        assert_eq!((beside, on), ([255, 0, 0, 255], [255, 0, 0, 255]));
        let [beside, on] = row(false);
        assert_eq!(beside, [255, 0, 0, 255]);
        assert!(on[1] > 100, "under the square: {on:?}");
    }
}

/// A line that runs from in front of the eye to behind it is drawn as far as it is in front.
#[test]
fn a_line_which_goes_on_behind_the_eye_is_drawn_up_to_it() {
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    let mut shot = |a: Vec3, b: Vec3| {
        let scene = RenderScene {
            volume_bricks: None,
            views: vec![View {
                id: 1,
                camera: Camera {
                    eye: Vec3::ZERO,
                    target: Vec3::Y,
                    up: Vec3::Z,
                    projection: Projection::Perspective {
                        fov_y: 1.0,
                        near: 0.1,
                        far: 1000.0,
                    },
                },
                background: [0.0, 0.0, 0.0, 1.0],
                layers: vec![1],
                volume_scale: 1.0,
            }],
            layers: vec![Layer {
                id: 1,
                visible: true,
                kind: LayerKind::Lines(LinesLayer {
                    segments: Arc::from(vec![Segment {
                        a,
                        b,
                        value: 0.0,
                        normal: Vec3::Z,
                    }]),
                    colour: LineColour::Fixed([1.0, 1.0, 1.0, 1.0]),
                    width_px: 2.0,
                    halo: None,
                    opacity: 1.0,
                    on_top: false,
                }),
            }],
        };
        pollster::block_on(r.capture(&gpu, &scene, 1, (64, 64)))
    };
    // a unit under the eye and a little aside, away into the distance
    let at = |y: f32| Vec3::new(0.5, y, -1.0);
    let whole = shot(at(1.0), at(100.0));
    let lit = whole.pixels().filter(|p| p.0[0] > 100).count();
    assert!(lit > 40, "{lit}");
    for behind in [shot(at(-50.0), at(100.0)), shot(at(100.0), at(-50.0))] {
        let other = whole.pixels().zip(behind.pixels());
        let other = other.filter(|(a, b)| a.0[0].abs_diff(b.0[0]) > 60).count();
        assert!(other < 4, "{other} pixels are not as of the line in front");
    }
}

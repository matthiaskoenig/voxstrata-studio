//! Points: sphere impostors of a size on the screen, coloured by their label, their value or one
//! colour, depth tested as spheres, cut by a clip.

mod common;

use glam::Vec3;
use voxstrata_render::{
    Budgets, Camera, Clip, Colormap, Layer, LayerKind, MeshLayer, Point, PointColour, PointsLayer,
    Projection, RenderScene, Renderer, Scale, Side, TriMesh, Tube, TubeColour, TubeStyle,
    TubesLayer, View,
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
        volume_bricks: None,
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
        labels_shown: u32::MAX,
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
    common::assert_golden(&common::gpu(), "points", &img);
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
fn the_points_of_a_label_switched_off_are_not_drawn() {
    let img = picture(
        &three(),
        PointsLayer {
            labels_shown: 0b101,
            ..layer(PointColour::Label(vec![RED, GREEN, BLUE]))
        },
        from_above(),
    );
    assert!(img.get_pixel(12, 31).0[0] > 230);
    assert_eq!(img.get_pixel(32, 31).0[..3], [0, 0, 0]);
    assert!(img.get_pixel(52, 31).0[2] > 230);
}

#[test]
fn points_at_one_place_are_drawn_one_in_front_never_mixed() {
    // the ends of three trees at one place, in each order
    for labels in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
        let points: Vec<Point> = labels
            .iter()
            .map(|&label| Point {
                at: Vec3::new(0.5, 0.5, 0.0),
                label,
                value: 0.0,
            })
            .collect();
        let mut one = layer(PointColour::Label(vec![RED, GREEN, BLUE]));
        one.radius_px = 8.0;
        let img = picture(&points, one, from_above());
        // the disc in the lowest label's colour, whole
        for y in 26..37 {
            for x in 27..38 {
                let p = img.get_pixel(x, y).0;
                let (dx, dy) = (x as f32 - 32.0, y as f32 - 31.0);
                if dx * dx + dy * dy < 36.0 {
                    assert!(
                        p[0] > 60 && p[1] < 20 && p[2] < 20,
                        "{labels:?} ({x}, {y}): {p:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_point_just_behind_another_leaves_no_ring_around_it() {
    // the ends of two trees a hundredth of a pixel apart, the one behind drawn last
    for order in [[0u32, 1], [1, 0]] {
        let points: Vec<Point> = order
            .iter()
            .map(|&label| Point {
                at: Vec3::new(0.5 + 0.01 * label as f32, 0.5, 0.0),
                label,
                value: 0.0,
            })
            .collect();
        let mut one = layer(PointColour::Label(vec![RED, GREEN]));
        one.radius_px = 8.0;
        let img = picture(&points, one, from_above());
        let green: Vec<_> = img
            .enumerate_pixels()
            .filter(|(_, _, p)| p.0[1] > 8)
            .map(|(x, y, p)| (x, y, p.0))
            .collect();
        assert!(
            green.is_empty(),
            "{order:?}: the one behind shows at {green:?}"
        );
    }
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

/// One red point of radius 10 px at pixel (32, 31), drawn with `others` before (`first`) or after
/// it, as layers 2, 3 and so on.
fn with_others(
    first: bool,
    others: Vec<LayerKind>,
    add: impl FnOnce(&voxstrata_render::Gpu, &mut Renderer),
) -> image::RgbaImage {
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    let point = Point {
        at: Vec3::new(0.5, 0.5, 0.0),
        label: 0,
        value: 0.0,
    };
    r.add_points(&gpu, 7, &[point]);
    add(&gpu, &mut r);
    let mut points = layer(PointColour::One(RED));
    points.radius_px = 10.0;
    let mut layers: Vec<Layer> = others
        .into_iter()
        .enumerate()
        .map(|(i, kind)| Layer {
            id: i as u64 + 2,
            visible: true,
            kind,
        })
        .collect();
    let point = Layer {
        id: 1,
        visible: true,
        kind: LayerKind::Points(points),
    };
    if first {
        layers.insert(0, point);
    } else {
        layers.push(point);
    }
    let scene = RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: from_above(),
            background: [0.0, 0.0, 0.0, 1.0],
            layers: layers.iter().map(|l| l.id).collect(),
            volume_scale: 1.0,
        }],
        layers,
    };
    pollster::block_on(r.capture(&gpu, &scene, 1, (64, 64)))
}

#[test]
fn a_point_half_behind_a_surface_is_cut_where_its_sphere_goes_behind_it() {
    // the plane x = z through the point's centre, green: a flat disc at the centre's depth would
    // be cut along x = 0, the sphere is in front of it out to x = r / sqrt 2 (7 px)
    let plane = TriMesh {
        positions: vec![
            [-40.0, -40.0, -40.0],
            [40.0, -40.0, 40.0],
            [40.0, 40.0, 40.0],
            [-40.0, 40.0, -40.0],
        ],
        normals: vec![[-0.707, 0.0, 0.707]; 4],
        indices: vec![0, 1, 2, 0, 2, 3],
    };
    let mesh = LayerKind::Mesh(MeshLayer {
        mesh: 3,
        colour: GREEN,
        clip: None,
        lit: false,
    });
    let img = with_others(false, vec![mesh], |gpu, r| r.add_mesh(gpu, 3, &plane));
    let red = |x: u32| {
        let p = img.get_pixel(x, 31).0;
        p[0] > 60 && p[1] < 40
    };
    let green = |x: u32| {
        let p = img.get_pixel(x, 31).0;
        p[1] > 200 && p[0] < 40
    };
    assert!(red(32 - 8) && red(32 - 4) && red(32), "the near half");
    assert!(
        red(32 + 4),
        "the sphere in front of the plane past the centre"
    );
    assert!(green(32 + 9), "the sphere behind the plane");
}

#[test]
fn a_point_leaves_no_dark_fringe_on_what_is_drawn_after_it_behind_it() {
    // a green tube behind the point, drawn after it: around the point's edge each pixel is the
    // point's or the tube's, never the background through an edge which kept the tube out
    let tube = Tube {
        a: Vec3::new(-40.0, 0.5, -30.0),
        b: Vec3::new(40.0, 0.5, -30.0),
        radius: 25.0,
        tree: 0,
        value: 0.0,
    };
    let tubes = LayerKind::Tubes(TubesLayer {
        tubes: 4,
        style: TubeStyle::Tubes,
        colour: TubeColour::Tree(vec![GREEN]),
        opacity: 1.0,
        visible_trees: u32::MAX,
        clip: None,
        bounds: (Vec3::splat(-1e6), Vec3::splat(1e6)),
    });
    let img = with_others(true, vec![tubes], |gpu, r| {
        r.add_tubes(gpu, 4, &[tube]);
    });
    let mut dark = Vec::new();
    for y in 16..47u32 {
        for x in 17..48u32 {
            let (dx, dy) = (x as f32 + 0.5 - 32.5, y as f32 + 0.5 - 31.5);
            let d = (dx * dx + dy * dy).sqrt();
            let p = img.get_pixel(x, y).0;
            if (9.0..11.5).contains(&d) && p[0].max(p[1]) < 60 {
                dark.push((x, y, p));
            }
        }
    }
    assert!(dark.is_empty(), "dark pixels at the edge: {dark:?}");
}

/// 100 000 points of label 0 spread over a cube of 600 um about the origin, each at a place
/// of its own (no two frames of a test differ).
fn cloud() -> Vec<Point> {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 40) as f32 / (1u64 << 24) as f32 * 600.0 - 300.0
    };
    (0..100_000)
        .map(|_| Point {
            at: Vec3::new(next(), next(), next()),
            label: 0,
            value: 0.0,
        })
        .collect()
}

/// Looking down z at the origin, orthographic, `height` um across the view.
fn above(height: f32) -> Camera {
    Camera {
        projection: Projection::Orthographic {
            height,
            near: 1.0,
            far: 1000.0,
        },
        ..from_above()
    }
}

#[test]
fn a_dense_set_is_drawn_small_and_in_part_and_more_of_it_as_the_view_nears() {
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    let points = cloud();
    let like = layer(PointColour::Label(vec![RED]));
    r.add_points(&gpu, like.points, &points);
    let size = (256, 256);
    let picture = |r: &mut Renderer, camera: Camera| {
        let scene = RenderScene {
            volume_bricks: None,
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
                kind: LayerKind::Points(like.clone()),
            }],
        };
        pollster::block_on(r.capture(&gpu, &scene, 1, size))
    };
    let red = |img: &image::RgbaImage| img.pixels().filter(|p| p.0[0] > 60).count() as f32;
    // the cube 192 pixels across: at 5 px a point they would cover it 200 times over
    let over = above(800.0);
    let all = r.points_drawn(&like, &over, size);
    assert_eq!(all.of, 100_000);
    assert!(
        all.drawn > 2_000 && all.drawn < 20_000,
        "a part is drawn: {all:?}"
    );
    let img = picture(&mut r, over);
    let covered = red(&img) / (192.0 * 192.0);
    assert!(
        (0.1..0.6).contains(&covered),
        "the points leave room for what lies among them: {covered} of the cube"
    );
    // the same part in the next frame
    assert_eq!(picture(&mut r, over), img);
    // nearer, more of them, those drawn before among them: nothing that was red is not now
    // (a point is drawn twice as far from the middle, at least as large)
    let nearer = r.points_drawn(&like, &above(400.0), size);
    assert!(nearer.drawn > 3 * all.drawn, "{nearer:?} after {all:?}");
    let near = picture(&mut r, above(400.0));
    let kept = (64..192u32)
        .flat_map(|y| (64..192u32).map(move |x| (x, y)))
        .filter(|&(x, y)| img.get_pixel(x, y).0[0] > 60)
        .filter(|&(x, y)| {
            let (nx, ny) = (2 * x as i32 - 128, 2 * y as i32 - 128);
            // (the pixel's middle is half a pixel off in the nearer view)
            (-1..=2).any(|dy| {
                (-1..=2).any(|dx| {
                    let (px, py) = (nx + dx, ny + dy);
                    (0..256).contains(&px)
                        && (0..256).contains(&py)
                        && near.get_pixel(px as u32, py as u32).0[0] > 60
                })
            })
        })
        .count() as f32;
    let before = (64..192u32)
        .flat_map(|y| (64..192u32).map(move |x| (x, y)))
        .filter(|&(x, y)| img.get_pixel(x, y).0[0] > 60)
        .count() as f32;
    assert!(
        kept > 0.98 * before,
        "{kept} of {before} places are still drawn"
    );
    // close up, where they are far apart on the screen: all of them, at their size
    let close = above(20.0);
    let whole = r.points_drawn(&like, &close, size);
    assert_eq!(whole.drawn, whole.of, "{whole:?}");
}

#[test]
fn the_points_of_a_set_of_few_are_all_drawn_at_their_size_however_small_the_view() {
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    let like = layer(PointColour::Label(vec![RED, GREEN, BLUE]));
    r.add_points(&gpu, like.points, &three());
    for height in [64.0, 6400.0] {
        let drawn = r.points_drawn(&like, &above(height), (64, 64));
        assert_eq!((drawn.drawn, drawn.of), (3, 3));
    }
}

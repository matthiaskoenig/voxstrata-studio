//! Vessel trees: tubes ray cast as capsules of their radius (or lines), coloured by their tree or
//! by a value along them, cut by a clip with caps on the cut face, behind opaque tissue and seen
//! through see-through tissue, picked by their piece.

mod common;

use glam::Vec3;
use voxstrata_render::volume::VolumeGrid;
use voxstrata_render::{
    Budgets, Camera, Clip, Colormap, CutawayLayer, Layer, LayerKind, Projection, RenderScene,
    Renderer, Scale, Side, Tube, TubeColour, TubeStyle, TubesLayer, View,
};

const TUBES: u64 = 7;
const VOLUME: u64 = 2;
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// Looking along `-dir` at the origin, orthographic, `height` um across 64 pixels.
fn looking(from: Vec3, height: f32) -> Camera {
    Camera {
        eye: from * 300.0,
        target: Vec3::ZERO,
        up: if from.z.abs() > 0.5 { Vec3::Y } else { Vec3::Z },
        projection: Projection::Orthographic {
            height,
            near: 1.0,
            far: 1000.0,
        },
    }
}

fn scene(camera: Camera, layers: Vec<Layer>) -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera,
            background: [0.0, 0.0, 0.0, 1.0],
            layers: layers.iter().map(|l| l.id).collect(),
            volume_scale: 1.0,
        }],
        layers,
    }
}

fn layer(id: u64, kind: LayerKind) -> Layer {
    Layer {
        id,
        visible: true,
        kind,
    }
}

/// The tubes as the presenter draws them by default: by tree, opaque, every tree, no cut.
fn tubes(colour: TubeColour) -> TubesLayer {
    TubesLayer {
        tubes: TUBES,
        style: TubeStyle::Tubes,
        colour,
        opacity: 1.0,
        visible_trees: u32::MAX,
        clip: None,
        bounds: (Vec3::splat(-1e6), Vec3::splat(1e6)),
    }
}

fn by_tree() -> TubeColour {
    TubeColour::Tree(vec![RED, BLUE])
}

/// One tube along x through the origin, radius 5 um, of tree 0.
fn along_x() -> Vec<Tube> {
    vec![Tube {
        a: Vec3::new(-30.0, 0.0, 0.0),
        b: Vec3::new(30.0, 0.0, 0.0),
        radius: 5.0,
        tree: 0,
        value: 0.0,
    }]
}

fn renderer(gpu: &voxstrata_render::Gpu) -> Renderer {
    Renderer::with_budgets(gpu, Budgets::for_caps(&gpu.caps, false))
}

fn capture(gpu: &voxstrata_render::Gpu, r: &mut Renderer, s: &RenderScene) -> image::RgbaImage {
    pollster::block_on(r.capture(gpu, s, 1, (64, 64)))
}

fn drawn(p: &image::Rgba<u8>) -> bool {
    p.0[0] > 8 || p.0[1] > 8 || p.0[2] > 8
}

/// The drawn pixels of column `x`.
fn column(img: &image::RgbaImage, x: u32) -> u32 {
    (0..img.height())
        .filter(|&y| drawn(img.get_pixel(x, y)))
        .count() as u32
}

#[test]
fn tubes_are_drawn_at_their_radius() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let mut piece = along_x();
    piece[0].a.x = -20.0;
    piece[0].b.x = 20.0;
    assert_eq!(r.add_tubes(&gpu, TUBES, &piece), 0);
    // 64 um across 64 px: a tube of radius 5 um is 10 px wide
    let s = scene(
        looking(Vec3::Z, 64.0),
        vec![layer(1, LayerKind::Tubes(tubes(by_tree())))],
    );
    let img = capture(&gpu, &mut r, &s);
    let width = column(&img, 32);
    assert!((9..=11).contains(&width), "{width} px");
    // its ends are round: the cap reaches 5 um past each end
    assert!(drawn(img.get_pixel(32 + 23, 31)) && drawn(img.get_pixel(32 - 24, 31)));
    assert!(!drawn(img.get_pixel(32 + 27, 31)) && !drawn(img.get_pixel(32 - 28, 31)));
    common::assert_golden(&gpu, "tubes_radius", &img);
}

#[test]
fn tubes_are_clipped_with_caps_on_the_cut_face() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    r.add_tubes(&gpu, TUBES, &along_x());
    let mut cut = tubes(by_tree());
    cut.clip = Some(Clip::across(voxstrata_render::Axis::X, 0.0, Side::Below));
    // from above: the part at x > 0 is gone
    let top = capture(
        &gpu,
        &mut r,
        &scene(
            looking(Vec3::Z, 64.0),
            vec![layer(1, LayerKind::Tubes(cut.clone()))],
        ),
    );
    assert!(drawn(top.get_pixel(16, 32)), "x = -16 is kept");
    assert!(!drawn(top.get_pixel(48, 32)), "x = +16 is cut away");
    // along the axis from the cut side: the cap, a disc of radius 5 um facing the camera, lit
    // whole (its normal is the view's direction)
    let end = capture(
        &gpu,
        &mut r,
        &scene(
            looking(Vec3::X, 64.0),
            vec![layer(1, LayerKind::Tubes(cut.clone()))],
        ),
    );
    let centre = end.get_pixel(32, 32).0;
    assert!(
        centre[0] > 240 && centre[1] < 8 && centre[2] < 8,
        "{centre:?}"
    );
    let width = column(&end, 32);
    assert!((9..=11).contains(&width), "the cap is {width} px across");
    // seen at a slant the cap is unlit, as the tissue's cut face: its colour the legend's
    let slant = capture(
        &gpu,
        &mut r,
        &scene(
            looking(Vec3::new(1.0, 0.0, 1.0).normalize(), 64.0),
            vec![layer(1, LayerKind::Tubes(cut))],
        ),
    );
    let cap = (0..64)
        .flat_map(|y| (0..64).map(move |x| (x, y)))
        .map(|(x, y)| slant.get_pixel(x, y).0[0])
        .max()
        .unwrap();
    assert!(cap > 240, "the brightest red of the slanted cap: {cap}");
}

#[test]
fn tubes_are_hidden_by_opaque_tissue_and_seen_through_see_through_tissue() {
    let gpu = common::gpu();
    // tissue around the tube: a 64 um box of the value 0.5 (grey)
    let grid = VolumeGrid::new([64, 64, 32], 1, 1.0, Vec3::new(-32.0, -32.0, -16.0));
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &|_| 0.5);
    r.add_tubes(&gpu, TUBES, &along_x());
    let tissue = |opacity: f32| CutawayLayer {
        min_level: 0,
        volume: VOLUME,
        time: 0,
        clip: None,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Grey,
        edges: false,
        lumen_grey: [0.0; 4],
        opacity,
        cut_face: false,
    };
    let picture = |r: &mut Renderer, opacity: f32| {
        capture(
            &gpu,
            r,
            &scene(
                looking(Vec3::Z, 96.0),
                vec![
                    layer(1, LayerKind::Cutaway(tissue(opacity))),
                    layer(2, LayerKind::Tubes(tubes(by_tree()))),
                ],
            ),
        )
    };
    let opaque = picture(&mut r, 1.0).get_pixel(32, 32).0;
    assert!(
        opaque[0].abs_diff(opaque[1]) < 4 && opaque[1].abs_diff(opaque[2]) < 4,
        "the grey tissue hides the red tube: {opaque:?}"
    );
    let through = picture(&mut r, 0.3).get_pixel(32, 32).0;
    assert!(
        u16::from(through[0]) > u16::from(through[1]) + 40,
        "the red tube shows through: {through:?}"
    );
}

#[test]
fn trees_past_32_are_not_drawn_and_said() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let mut pieces = along_x();
    pieces[0].tree = 40;
    pieces.push(Tube {
        a: Vec3::new(-30.0, 20.0, 0.0),
        b: Vec3::new(30.0, 20.0, 0.0),
        radius: 3.0,
        tree: 1,
        value: 0.0,
    });
    // the renderer says how many pieces it cannot draw
    assert_eq!(r.add_tubes(&gpu, TUBES, &pieces), 1);
    let img = capture(
        &gpu,
        &mut r,
        &scene(
            looking(Vec3::Z, 64.0),
            vec![layer(1, LayerKind::Tubes(tubes(by_tree())))],
        ),
    );
    assert!(!drawn(img.get_pixel(32, 32)), "tree 40 is not drawn");
    assert!(drawn(img.get_pixel(32, 12)), "tree 1 is");
}

#[test]
fn a_pick_of_a_tube_reads_its_tree_and_radius() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let mut pieces = along_x();
    pieces.push(Tube {
        a: Vec3::new(-30.0, 20.0, 0.0),
        b: Vec3::new(30.0, 20.0, 0.0),
        radius: 3.0,
        tree: 1,
        value: 0.0,
    });
    r.add_tubes(&gpu, TUBES, &pieces);
    let s = scene(
        looking(Vec3::Z, 64.0),
        vec![layer(5, LayerKind::Tubes(tubes(by_tree())))],
    );
    r.render_view(&gpu, &s, 1, (64, 64));
    // the pixel over the second tube (y = +20 um is 20 px above the middle)
    let hit = pollster::block_on(r.pick(&gpu, 1, [40, 12], None)).expect("the tube");
    assert_eq!(hit.layer, 5);
    assert_eq!(hit.item, 1);
    let piece = &pieces[hit.item as usize];
    assert_eq!((piece.tree, piece.radius), (1, 3.0));
    // the point on its top, a radius above its axis
    let off_axis = Vec3::new(0.0, hit.position.y - 20.0, hit.position.z).length();
    assert!((off_axis - 3.0).abs() < 0.1, "{:?}", hit.position);
    // between the tubes: nothing
    assert_eq!(pollster::block_on(r.pick(&gpu, 1, [40, 22], None)), None);
}

#[test]
fn the_tubes_are_coloured_by_tree_or_lumen_or_drawn_as_lines_or_not_at_all() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let mut pieces = along_x();
    pieces.push(Tube {
        a: Vec3::new(-30.0, 20.0, 0.0),
        b: Vec3::new(30.0, 20.0, 0.0),
        radius: 5.0,
        tree: 1,
        value: 1.0,
    });
    r.add_tubes(&gpu, TUBES, &pieces);
    let picture = |r: &mut Renderer, l: TubesLayer| {
        capture(
            &gpu,
            r,
            &scene(looking(Vec3::Z, 64.0), vec![layer(1, LayerKind::Tubes(l))]),
        )
    };
    // by tree: red and blue
    let img = picture(&mut r, tubes(by_tree()));
    let (first, second) = (img.get_pixel(32, 32).0, img.get_pixel(32, 12).0);
    assert!(first[0] > 200 && first[2] < 8, "{first:?}");
    assert!(second[2] > 200 && second[0] < 8, "{second:?}");
    // by the lumen's value on grey: dark and bright, and the other way round once the values
    // of the next time arrive
    let lumen = TubeColour::Value {
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Grey,
        trees: vec![RED, BLUE],
    };
    let img = picture(&mut r, tubes(lumen.clone()));
    let (first, second) = (img.get_pixel(32, 32).0, img.get_pixel(32, 12).0);
    assert!(
        u16::from(first[1]) + 100 < u16::from(second[1]),
        "{first:?} {second:?}"
    );
    r.set_tube_values(&gpu, TUBES, &[1.0, 0.0]);
    let img = picture(&mut r, tubes(lumen.clone()));
    let (first, second) = (img.get_pixel(32, 32).0, img.get_pixel(32, 12).0);
    assert!(
        u16::from(first[1]) > u16::from(second[1]) + 100,
        "{first:?} {second:?}"
    );
    // on a range of no width at 1, linear or log alike: 1 in the middle grey, 0 below it
    let flat = |scale| TubeColour::Value {
        scale,
        colormap: Colormap::Grey,
        trees: vec![RED, BLUE],
    };
    let linear = picture(&mut r, tubes(flat(Scale::Linear { lo: 1.0, hi: 1.0 })));
    let log = picture(&mut r, tubes(flat(Scale::Log { lo: 1.0, hi: 1.0 })));
    let middle = linear.get_pixel(32, 32).0;
    assert!(middle[1] > 60 && middle[1] < 200, "{middle:?}");
    assert!(
        linear == log,
        "a log range of no width colours as a linear one"
    );
    // a piece without a value takes its tree's colour
    r.set_tube_values(&gpu, TUBES, &[f32::NAN, 0.0]);
    let first = picture(&mut r, tubes(lumen)).get_pixel(32, 32).0;
    assert!(first[0] > 200 && first[2] < 8, "{first:?}");
    // as lines: a pixel or two wide
    let mut lines = tubes(by_tree());
    lines.style = TubeStyle::Lines;
    let img = picture(&mut r, lines);
    assert!(
        (1..=2).contains(&column(&img, 32).min(column(&img, 20))),
        "lines"
    );
    assert!(column(&img, 32) <= 4);
    // one tree hidden, then none shown
    let mut only_second = tubes(by_tree());
    only_second.visible_trees = 0b10;
    let img = picture(&mut r, only_second);
    assert!(!drawn(img.get_pixel(32, 32)) && drawn(img.get_pixel(32, 12)));
    let mut none = tubes(by_tree());
    none.visible_trees = 0;
    let img = picture(&mut r, none);
    assert_eq!(column(&img, 32), 0);
}

#[test]
fn a_tube_in_its_lumen_shows_its_cap_on_the_cut_face_over_the_lumens_grey() {
    use voxstrata_render::{Axis, Clip, Side};
    let gpu = common::gpu();
    // tissue of the value 0.5 with the tube's lumen (no value) along x
    let grid = VolumeGrid::new([64, 64, 32], 1, 1.0, Vec3::new(-32.0, -32.0, -16.0));
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &|[_, y, z]| {
        let (y, z) = (y as f32 - 31.5, z as f32 - 15.5);
        if y.hypot(z) <= 5.0 { f32::NAN } else { 0.5 }
    });
    r.add_tubes(&gpu, TUBES, &along_x());
    // the part below z = 0, its cut face up to the camera, the lumen's grey opaque
    let clip = Some(Clip::across(Axis::Z, 0.0, Side::Below));
    let tissue = CutawayLayer {
        min_level: 0,
        volume: VOLUME,
        time: 0,
        clip,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Grey,
        edges: false,
        lumen_grey: [0.1, 0.1, 0.1, 1.0],
        opacity: 1.0,
        cut_face: true,
    };
    let img = capture(
        &gpu,
        &mut r,
        &scene(
            looking(Vec3::Z, 96.0),
            vec![
                layer(1, LayerKind::Cutaway(tissue)),
                layer(
                    2,
                    LayerKind::Tubes(TubesLayer {
                        clip,
                        ..tubes(by_tree())
                    }),
                ),
            ],
        ),
    );
    let cap = img.get_pixel(32, 32).0;
    assert!(
        u16::from(cap[0]) > u16::from(cap[1]) + 100,
        "the red cap over the lumen: {cap:?}"
    );
}

/// Every column a tube thinner than a pixel crosses on the screen has a drawn pixel.
fn solid(img: &image::RgbaImage, xs: std::ops::Range<u32>) -> Vec<u32> {
    xs.filter(|&x| column(img, x) == 0).collect()
}

#[test]
fn a_tube_thinner_than_a_pixel_is_drawn_solid_at_least_a_pixel_wide() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    // 64 um across 64 px: radius 0.05 um is a tenth of a pixel wide, slanted so pixel centres
    // are missed along it
    let piece = vec![Tube {
        a: Vec3::new(-25.0, -7.3, 0.0),
        b: Vec3::new(25.0, 9.1, 0.0),
        radius: 0.05,
        tree: 0,
        value: 0.0,
    }];
    assert_eq!(r.add_tubes(&gpu, TUBES, &piece), 0);
    let layers = vec![layer(1, LayerKind::Tubes(tubes(by_tree())))];
    let img = capture(&gpu, &mut r, &scene(looking(Vec3::Z, 64.0), layers.clone()));
    assert_eq!(solid(&img, 8..56), Vec::<u32>::new(), "orthographic: gaps");
    // and no wider than about 2 px
    assert!((8..56).all(|x| column(&img, x) <= 2));
    // in perspective, 300 um away, 45 degrees across 64 px
    let mut camera = looking(Vec3::Z, 64.0);
    camera.eye = Vec3::new(0.0, 0.0, 300.0);
    camera.projection = Projection::Perspective {
        fov_y: 45f32.to_radians(),
        near: 1.0,
        far: 1000.0,
    };
    let img = capture(&gpu, &mut r, &scene(camera, layers));
    assert_eq!(solid(&img, 27..37), Vec::<u32>::new(), "perspective: gaps");
    assert!((27..37).all(|x| column(&img, x) <= 2));
}

/// Vessels in tissue of finite elements: their caps lie on the plane of the tissue's cut face,
/// at its depth but for rounding. They show whole over it, opaque and see-through, as the
/// presenter draws them in perspective at the scale of a liver's block (um).
#[test]
fn the_caps_of_tubes_are_whole_on_the_cut_face_of_a_mesh() {
    use voxstrata_render::{Axis, EdgeStyle, FemGeometry, FemLayer, FemValues};
    const CUT: u64 = 9;
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let (side, z) = (100_000.0f32, 10_000.0f32);
    // the cut face, a lattice of 40 by 40 squares
    let n = 40u32;
    let at = |i: u32| side * i as f32 / n as f32;
    let positions: Vec<[f32; 3]> = (0..=n)
        .flat_map(|j| (0..=n).map(move |i| [at(i), at(j), z]))
        .collect();
    let triangles: Vec<[u32; 3]> = (0..n)
        .flat_map(|j| (0..n).map(move |i| i + j * (n + 1)))
        .flat_map(|a| [[a, a + 1, a + n + 2], [a, a + n + 2, a + n + 1]])
        .collect();
    let count = triangles.len();
    let values = vec![0.5; positions.len()];
    r.add_fem(
        &gpu,
        CUT,
        &FemGeometry {
            positions,
            triangles,
            cell_of: vec![0; count],
            tags: vec![0; count],
            boundary: count as u32,
            edges: Vec::new(),
        },
    )
    .expect("the cut face");
    r.set_fem_values(&gpu, CUT, FemValues::Nodal(&values))
        .expect("its values");
    // a vessel along the diagonal, its axis in the plane
    // wide enough that the pixel at a point well inside its cap has its centre in the cap too (a
    // pixel is up to 4 mm of the plane here)
    let radius = 10_000.0;
    r.add_tubes(
        &gpu,
        TUBES,
        &[Tube {
            a: Vec3::new(20_000.0, 20_000.0, z),
            b: Vec3::new(80_000.0, 80_000.0, z),
            radius,
            tree: 0,
            value: 0.0,
        }],
    );
    let middle = Vec3::new(50_000.0, 50_000.0, z);
    let camera = Camera {
        eye: middle + Vec3::new(-60_000.0, -150_000.0, 80_000.0),
        target: middle,
        up: Vec3::Z,
        projection: Projection::Perspective {
            fov_y: 0.6,
            near: 1_000.0,
            far: 1_000_000.0,
        },
    };
    let face = FemLayer {
        fem: CUT,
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
    let view_proj = camera.view_proj(1.0);
    for opacity in [1.0, 0.8] {
        let vessel = TubesLayer {
            opacity,
            clip: Some(Clip::across(Axis::Z, z, Side::Below)),
            ..tubes(by_tree())
        };
        let img = capture(
            &gpu,
            &mut r,
            &scene(
                camera,
                vec![
                    layer(1, LayerKind::Fem(face.clone())),
                    layer(2, LayerKind::Tubes(vessel)),
                ],
            ),
        );
        // every pixel over the cap's inside is the vessel's
        let (mut inside, mut missed) = (0, 0);
        let across = Vec3::new(1.0, -1.0, 0.0).normalize() * radius;
        for along in 0..200u8 {
            for side in -7..=7i8 {
                let s = 25_000.0 + 50_000.0 * f32::from(along) / 199.0;
                let p = Vec3::new(s, s, z) + across * (f32::from(side) / 10.0);
                let ndc = view_proj.project_point3(p);
                let (x, y) = (32.0 * (1.0 + ndc.x), 32.0 * (1.0 - ndc.y));
                let c = img.get_pixel(x as u32, y as u32).0;
                inside += 1;
                missed += usize::from(u16::from(c[0]) < u16::from(c[1]) + 60);
            }
        }
        assert_eq!(
            missed, 0,
            "of {inside} points of the cap, opacity {opacity}"
        );
    }
}

/// Vessels of two trees which cross on the cut face: their caps lie at one depth but for
/// rounding, and the lower tree's is whole over the other's, never mixed with it pixel by pixel.
#[test]
fn where_the_caps_of_two_trees_cross_the_lower_tree_is_in_front() {
    use voxstrata_render::Axis;
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let z = 10_000.0f32;
    let middle = Vec3::new(50_000.0, 50_000.0, z);
    let piece = |along: Vec3, tree: u16| Tube {
        a: middle - along,
        b: middle + along,
        radius: 12_000.0,
        tree,
        value: 0.0,
    };
    // the higher tree last, so that its cap would win where the depths are equal
    r.add_tubes(
        &gpu,
        TUBES,
        &[
            piece(Vec3::new(30_000.0, 21_000.0, 0.0), 0),
            piece(Vec3::new(-28_000.0, 24_000.0, 0.0), 1),
        ],
    );
    let camera = Camera {
        eye: middle + Vec3::new(-60_000.0, -150_000.0, 80_000.0),
        target: middle,
        up: Vec3::Z,
        projection: Projection::Perspective {
            fov_y: 0.6,
            near: 1_000.0,
            far: 1_000_000.0,
        },
    };
    let vessels = TubesLayer {
        clip: Some(Clip::across(Axis::Z, z, Side::Below)),
        ..tubes(by_tree())
    };
    let img = capture(
        &gpu,
        &mut r,
        &scene(camera, vec![layer(1, LayerKind::Tubes(vessels))]),
    );
    // the pixels around the crossing: both caps cover them
    for y in 31..34 {
        for x in 28..37 {
            let c = img.get_pixel(x, y).0;
            assert!(c[0] > 200 && c[2] < 40, "({x}, {y}): {c:?}");
        }
    }
}

/// Two pieces of one tree which meet at a bend on the cut face, of two values: where both caps
/// cover a pixel one of them is drawn, the same over all of them, never the two mixed pixel by
/// pixel. On a clip across an axis, on an oblique view of it and where the box cuts them; in
/// perspective and orthographic.
#[test]
fn where_two_pieces_of_a_tree_meet_on_a_cut_one_cap_is_drawn() {
    use voxstrata_render::Axis;
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let z = 10_000.0f32;
    let middle = Vec3::new(50_000.0, 50_000.0, z);
    let piece = |along: Vec3, value: f32| Tube {
        a: middle - along * 0.3,
        b: middle + along,
        radius: 14_000.0,
        tree: 0,
        value,
    };
    r.add_tubes(
        &gpu,
        TUBES,
        &[
            piece(Vec3::new(30_000.0, 21_000.0, 0.0), 0.0),
            piece(Vec3::new(-28_000.0, 24_000.0, 0.0), 1.0),
        ],
    );
    let eye = middle + Vec3::new(-60_000.0, -150_000.0, 80_000.0);
    let perspective = Projection::Perspective {
        fov_y: 0.3,
        near: 1_000.0,
        far: 1_000_000.0,
    };
    let orthographic = Projection::Orthographic {
        height: 60_000.0,
        near: 1_000.0,
        far: 1_000_000.0,
    };
    let clip = Some(Clip::across(Axis::Z, z, Side::Below));
    let whole = (Vec3::splat(-1e6), Vec3::splat(1e6));
    let boxed = (Vec3::splat(-1e6), Vec3::new(1e6, 1e6, z));
    let values = TubeColour::Value {
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Grey,
        trees: Vec::new(),
    };
    for (clip, bounds) in [(clip, whole), (None, boxed)] {
        for projection in [perspective, orthographic] {
            for turn in 0..8 {
                let (sin, cos) = (turn as f32 * 0.37).sin_cos();
                let from = eye - middle;
                let camera = Camera {
                    eye: middle
                        + Vec3::new(
                            from.x * cos - from.y * sin,
                            from.x * sin + from.y * cos,
                            from.z,
                        ),
                    target: middle,
                    up: Vec3::Z,
                    projection,
                };
                let vessels = TubesLayer {
                    clip,
                    bounds,
                    ..tubes(values.clone())
                };
                let img = capture(
                    &gpu,
                    &mut r,
                    &scene(camera, vec![layer(1, LayerKind::Tubes(vessels))]),
                );
                // both caps cover a disc of the radius around the joint
                let view_proj = camera.view_proj(1.0);
                let mut seen = std::collections::BTreeMap::new();
                for y in 0..64u32 {
                    for x in 0..64u32 {
                        let ndc = Vec3::new(
                            (x as f32 + 0.5) / 32.0 - 1.0,
                            1.0 - (y as f32 + 0.5) / 32.0,
                            0.0,
                        );
                        let inverse = view_proj.inverse();
                        let near = inverse.project_point3(ndc);
                        let far = inverse.project_point3(ndc.with_z(1.0));
                        let at = near + (far - near) * ((z - near.z) / (far.z - near.z));
                        if at.distance(middle) < 12_000.0 {
                            *seen.entry(img.get_pixel(x, y).0[0]).or_insert(0) += 1;
                        }
                    }
                }
                assert!(
                    seen.values().sum::<i32>() > 50 && seen.len() == 1,
                    "clip {}, {projection:?}, turn {turn}: the greys at the joint {seen:?}",
                    clip.is_some()
                );
            }
        }
    }
}

/// The light a pixel's channel stands for, linear: what a share of the pixel covered adds up in.
fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The share of the pixel `x`, `y` (of 64 x 64, 1 um each, the middle at 0) which the plane z = 0
/// cuts of the tube of `radius` through `at` along `along`, by the smooth window three pixels wide
/// about it (the quadratic B-spline): what a picture shows of what is smaller than its pixels.
fn covered(x: u32, y: u32, at: Vec3, along: Vec3, radius: f32) -> f32 {
    const N: u32 = 24;
    let axis = along.normalize();
    let place = |i: u32| 3.0 * (i as f32 + 0.5) / N as f32 - 1.5;
    let weight = |d: f32| {
        if d.abs() < 0.5 {
            0.75 - d * d
        } else {
            0.5 * (1.5 - d.abs()).powi(2)
        }
    };
    let middle = Vec3::new(x as f32 + 0.5 - 32.0, 31.5 - y as f32, 0.0);
    if (middle - at).cross(axis).length() > radius + 2.2 {
        return 0.0;
    }
    let (mut share, mut all) = (0.0, 0.0);
    for i in 0..N * N {
        let (dx, dy) = (place(i % N), place(i / N));
        let w = weight(dx) * weight(dy);
        let p = middle + Vec3::new(dx, dy, 0.0);
        all += w;
        if (p - at).cross(axis).length() <= radius {
            share += w;
        }
    }
    share / all
}

/// The caps of vessels thinner than a pixel on a cut: each pixel takes the vessel's colour by the
/// share of it the cap covers, so a cap looks as large as it is, whether the plane cuts the
/// vessel across (a dot) or along (a sliver). Drawn a pixel wide it would be a bright speck. The
/// same of vessels as wide as a pixel or two, with no step where they pass a pixel: each pixel by
/// its share up to two pixels wide, and as much in all beyond. A dot is spread over the pixels
/// about it: a lone bright pixel is a speck, wherever it lies.
#[test]
fn the_cap_of_a_vessel_about_a_pixel_wide_covers_its_share() {
    use voxstrata_render::Axis;
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    // a pixel is 1 um
    let perspective = Camera {
        eye: Vec3::new(0.0, 0.0, 400.0),
        target: Vec3::ZERO,
        up: Vec3::Y,
        projection: Projection::Perspective {
            fov_y: 2.0 * (32.0f32 / 400.0).atan(),
            near: 1.0,
            far: 1000.0,
        },
    };
    for camera in [looking(Vec3::Z, 64.0), perspective] {
        for (radius, slope) in [
            (0.15f32, 0.1f32),
            (0.25, 0.05),
            (0.3, 10.0),
            (0.4, 10.0),
            (0.49, 10.0),
            (0.51, 10.0),
            (0.62, 10.0),
            (0.62, 0.3),
            (0.8, 10.0),
            (1.0, 10.0),
            (1.0, 0.3),
            (1.3, 10.0),
            (1.6, 10.0),
            (1.9, 10.0),
            (2.1, 10.0),
            (3.0, 10.0),
        ] {
            let mut shown = 0.0;
            // the most a pixel is drawn past its share, and short of it
            let (mut over, mut under) = (0.0f32, 0.0f32);
            let places = 24;
            for k in 0..places {
                // at places all over a pixel
                let at = Vec3::new(k as f32 * 0.37 % 1.0, k as f32 * 0.61 % 1.0, 0.0);
                let along = Vec3::new(0.8, 0.6, slope).normalize() * 25.0;
                r.add_tubes(
                    &gpu,
                    TUBES,
                    &[Tube {
                        a: at - along,
                        b: at + along,
                        radius,
                        tree: 0,
                        value: 0.0,
                    }],
                );
                let mut vessel = tubes(by_tree());
                vessel.clip = Some(Clip::across(Axis::Z, 0.0, Side::Below));
                // the tissue under the cut, which hides the rest of the vessel
                vessel.bounds.0.z = -1e-4;
                let img = capture(
                    &gpu,
                    &mut r,
                    &scene(camera, vec![layer(1, LayerKind::Tubes(vessel))]),
                );
                for (x, y, p) in img.enumerate_pixels() {
                    let share = covered(x, y, at, along, radius);
                    over = over.max(linear(p.0[0]) - share);
                    under = under.max(share - linear(p.0[0]));
                }
                shown += img.pixels().map(|p| linear(p.0[0])).sum::<f32>() / places as f32;
            }
            // the ellipse the plane cuts
            let sine = slope / slope.hypot(1.0);
            let area = std::f32::consts::PI * radius * radius / sine;
            assert!(
                (shown / area - 1.0).abs() < 0.15,
                "radius {radius}, slope {slope}: {shown} px drawn of {area}"
            );
            if radius <= 1.0 {
                assert!(
                    over < 0.15 && under < 0.15,
                    "radius {radius}, slope {slope}: a pixel is drawn {over} past its share, \
                     one {under} short of it"
                );
            }
        }
    }
}

/// A large tree: 216 000 thin pieces (radius 1 um, 9 um long, of tree 1) in rows along x
/// filling a cube of 600 um about the origin, after four thick ones (radius 20 um, of tree 0)
/// across it along y. Every `step`-th thin piece alone, for a smaller one of the same place.
fn large_tree(step: usize) -> Vec<Tube> {
    let mut pieces: Vec<Tube> = [-150.0, -50.0, 50.0, 150.0]
        .into_iter()
        .map(|x| Tube {
            a: Vec3::new(x, -290.0, 0.0),
            b: Vec3::new(x, 290.0, 0.0),
            radius: 20.0,
            tree: 0,
            value: f32::NAN,
        })
        .collect();
    let at = |i: usize| -295.0 + 10.0 * i as f32;
    let mut k = 0;
    for z in 0..60 {
        for y in 0..60 {
            for x in 0..60 {
                k += 1;
                if k % step != 0 {
                    continue;
                }
                // (a little askew, so no row lies along a row of pixels)
                let a = Vec3::new(at(x) - 4.5, at(y), at(z));
                pieces.push(Tube {
                    a,
                    b: a + Vec3::new(9.0, 1.5, 1.0),
                    radius: 1.0,
                    tree: 1,
                    value: f32::NAN,
                });
            }
        }
    }
    pieces
}

/// The layers which draw `pieces` in sets small enough to be drawn as capsules, whatever their
/// size on the screen: what a large set is compared with.
fn as_small_sets(
    gpu: &voxstrata_render::Gpu,
    r: &mut Renderer,
    pieces: &[Tube],
    like: &TubesLayer,
) -> Vec<Layer> {
    pieces
        .chunks(15_000)
        .enumerate()
        .map(|(i, part)| {
            let id = 100 + i as u64;
            r.add_tubes(gpu, id, part);
            layer(
                id,
                LayerKind::Tubes(TubesLayer {
                    tubes: id,
                    ..like.clone()
                }),
            )
        })
        .collect()
}

/// The share of the pixels of `a` and `b` which differ by more than `levels` in a channel, and
/// the mean difference of a channel: of the means over squares of `block` pixels a side (1: of
/// the pixels themselves).
fn apart(a: &image::RgbaImage, b: &image::RgbaImage, block: u32, levels: f32) -> (f32, f32) {
    assert_eq!(a.dimensions(), b.dimensions());
    let (w, h) = (a.width() / block, a.height() / block);
    let mean = |img: &image::RgbaImage, x: u32, y: u32, c: usize| {
        let mut sum = 0.0;
        for dy in 0..block {
            for dx in 0..block {
                sum += f32::from(img.get_pixel(x * block + dx, y * block + dy).0[c]);
            }
        }
        sum / (block * block) as f32
    };
    let mut far = 0u32;
    let mut sum = 0.0;
    for y in 0..h {
        for x in 0..w {
            let d = (0..3)
                .map(|c| (mean(a, x, y, c) - mean(b, x, y, c)).abs())
                .fold(0.0, f32::max);
            far += u32::from(d > levels);
            sum += d;
        }
    }
    let n = (w * h) as f32;
    (far as f32 / n, sum / n)
}

const LARGE: (u32, u32) = (256, 256);

fn large_picture(
    gpu: &voxstrata_render::Gpu,
    r: &mut Renderer,
    s: &RenderScene,
) -> image::RgbaImage {
    pollster::block_on(r.capture(gpu, s, 1, LARGE))
}

/// A camera a little off the axes over the large tree, `height` um across the view.
fn over_the_large_tree(height: f32) -> Camera {
    Camera {
        eye: Vec3::new(0.3, 0.2, 1.0).normalize() * 2000.0,
        target: Vec3::ZERO,
        up: Vec3::Y,
        projection: Projection::Orthographic {
            height,
            near: 1.0,
            far: 5000.0,
        },
    }
}

#[test]
fn the_narrow_pieces_of_a_large_tree_are_drawn_flat_and_look_as_capsules_do() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let pieces = large_tree(1);
    r.add_tubes(&gpu, TUBES, &pieces);
    let like = tubes(by_tree());
    let small = as_small_sets(&gpu, &mut r, &pieces, &like);
    // the cube fills most of the view: a pixel is 3.1 um at its middle, a thin piece's radius a
    // third of one; orthographic, and in perspective from 1100 um
    let orthographic = over_the_large_tree(800.0);
    let perspective = Camera {
        eye: orthographic.eye * (1100.0 / 2000.0),
        projection: Projection::Perspective {
            fov_y: 40f32.to_radians(),
            near: 10.0,
            far: 5000.0,
        },
        ..orthographic
    };
    for camera in [orthographic, perspective] {
        let how = r.tubes_drawn(&like, &camera, LARGE);
        assert_eq!(
            how.capsules, 4,
            "the thick pieces alone are capsules: {how:?}"
        );
        assert_eq!(how.flat, 216_000, "{how:?}");
        assert_eq!(how.out_of_view, 0, "{how:?}");
        let flat = large_picture(
            &gpu,
            &mut r,
            &scene(camera, vec![layer(5, LayerKind::Tubes(like.clone()))]),
        );
        let capsules = large_picture(&gpu, &mut r, &scene(camera, small.clone()));
        // a piece a pixel wide is lit by where in it the pixel's middle falls, flat or round:
        // pixel by pixel the two differ as two pictures of capsules a pixel apart do, over 4
        // by 4 they are one picture
        let (far, mean) = apart(&flat, &capsules, 4, 32.0);
        assert!(far < 0.01 && mean < 8.0, "far apart {far}, mean {mean}");
    }
    // a small tree of the same look is not drawn flat: nothing of it changes
    let camera = orthographic;
    let few = large_tree(40);
    r.add_tubes(&gpu, TUBES, &few);
    let how = r.tubes_drawn(&like, &camera, LARGE);
    assert_eq!((how.capsules, how.flat), (few.len() as u32, 0), "{how:?}");
}

#[test]
fn close_up_the_pieces_of_a_large_tree_are_capsules_and_those_out_of_view_are_left_out() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let pieces = large_tree(1);
    r.add_tubes(&gpu, TUBES, &pieces);
    let like = tubes(by_tree());
    // 60 um across the view: a thin piece's radius is 4 pixels
    let camera = over_the_large_tree(60.0);
    let how = r.tubes_drawn(&like, &camera, LARGE);
    assert_eq!(how.flat, 0, "{how:?}");
    assert!(
        how.out_of_view > 150_000 && how.capsules > 0,
        "most of the cube is out of the view: {how:?}"
    );
    assert_eq!(how.capsules + how.out_of_view, pieces.len() as u32);
    let large = large_picture(
        &gpu,
        &mut r,
        &scene(camera, vec![layer(5, LayerKind::Tubes(like.clone()))]),
    );
    let small = as_small_sets(&gpu, &mut r, &pieces, &like);
    let capsules = large_picture(&gpu, &mut r, &scene(camera, small));
    let (far, mean) = apart(&large, &capsules, 1, 8.0);
    assert!(far < 0.001 && mean < 0.1, "far apart {far}, mean {mean}");
}

#[test]
fn the_values_and_the_picks_of_a_large_tree_are_of_its_pieces_in_their_order() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    // the thick pieces last, the widest not first: the order is the host's
    let mut pieces = large_tree(1);
    pieces.rotate_left(4);
    let n = pieces.len();
    r.add_tubes(&gpu, TUBES, &pieces);
    // a value for the second thick piece (x = -50 um) and for the first thin one alone
    let mut values = vec![f32::NAN; n];
    values[n - 3] = 1.0;
    values[0] = 0.0;
    r.set_tube_values(&gpu, TUBES, &values);
    let by_value = TubesLayer {
        // (the thick pieces' tree alone: the thin ones lie over them)
        visible_trees: 1,
        colour: TubeColour::Value {
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::Grey,
            trees: vec![RED, BLUE],
        },
        ..tubes(by_tree())
    };
    let camera = Camera {
        eye: Vec3::Z * 2000.0,
        ..over_the_large_tree(800.0)
    };
    let s = scene(camera, vec![layer(5, LayerKind::Tubes(by_value))]);
    let img = large_picture(&gpu, &mut r, &s);
    // 3.125 um a pixel: x = -50 um is 16 px left of the middle, x = -150 um 48 px
    let valued = img.get_pixel(112, 100);
    assert!(
        valued.0[0] > 200 && valued.0[1] > 200 && valued.0[2] > 200,
        "the piece of value 1 is the map's white: {valued:?}"
    );
    let plain = img.get_pixel(80, 100);
    assert!(
        plain.0[0] > 100 && plain.0[1] < 40 && plain.0[2] < 40,
        "the piece without a value is its tree's red: {plain:?}"
    );
    let hit = pollster::block_on(r.pick(&gpu, 1, [112, 100], None)).expect("the thick piece");
    assert_eq!(hit.item as usize, n - 3);
}

#[test]
fn a_large_tree_cut_by_a_clip_shows_the_caps_of_its_narrow_pieces() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    // the thin pieces alone, their rows along z: seen along z, cut at z = 0, each is its cap
    let pieces: Vec<Tube> = large_tree(1)
        .into_iter()
        .skip(4)
        .map(|t| Tube {
            a: Vec3::new(t.a.z, t.a.y, t.a.x),
            b: Vec3::new(t.b.z, t.b.y, t.b.x),
            ..t
        })
        .collect();
    r.add_tubes(&gpu, TUBES, &pieces);
    let like = TubesLayer {
        clip: Some(Clip::across(voxstrata_render::Axis::Z, 0.0, Side::Below)),
        ..tubes(by_tree())
    };
    // 500 um across the view: a pixel is 1.95 um, a thin piece's radius half of one, drawn flat
    // where no plane cuts it
    let camera = Camera {
        eye: Vec3::Z * 2000.0,
        ..over_the_large_tree(500.0)
    };
    let how = r.tubes_drawn(&like, &camera, LARGE);
    assert!(
        how.capsules > 1000 && how.flat > 10 * how.capsules,
        "the pieces the clip cuts are capsules, the others flat: {how:?}"
    );
    let large = large_picture(
        &gpu,
        &mut r,
        &scene(camera, vec![layer(5, LayerKind::Tubes(like.clone()))]),
    );
    let small = as_small_sets(&gpu, &mut r, &pieces, &like);
    let capsules = large_picture(&gpu, &mut r, &scene(camera, small));
    let caps = capsules.pixels().filter(|p| drawn(p)).count();
    assert!(caps > 1000, "the caps are drawn: {caps} pixels");
    // what is seen is the caps on the cut, capsules in both, and through the narrow ones a
    // little of the pieces behind them, flat in the one
    let (far, mean) = apart(&large, &capsules, 4, 16.0);
    assert!(far == 0.0 && mean < 3.0, "far apart {far}, mean {mean}");
}

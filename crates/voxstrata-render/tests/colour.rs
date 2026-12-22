//! Colour: the six colour maps (the categorical one of blocks), linear and log scales, and values far from 1 drawn as their own
//! colours (the bricks are normalised before they become half floats).

mod common;

use glam::Vec3;
use voxstrata_render::volume::{BRICK, Brick, BrickKey, VolumeGrid};
use voxstrata_render::{
    Budgets, Camera, Colormap, Layer, LayerKind, RenderScene, Renderer, Scale, View, VolumeLayer,
    VolumeMode,
};

#[test]
fn the_log_switch_colours_decades_evenly() {
    let log = Scale::Log {
        lo: 1.0,
        hi: 1000.0,
    };
    let near = |a: Option<f32>, b: f32| (a.expect("a place") - b).abs() < 1e-6;
    assert!(near(log.map(10.0), 1.0 / 3.0));
    assert!(near(log.map(100.0), 2.0 / 3.0));
    assert!(near(log.map(1.0), 0.0));
    assert!(near(log.map(1000.0), 1.0));
    // at or below the low end, and at or below 0: the first colour
    assert!(near(log.map(0.5), 0.0));
    assert!(near(log.map(0.0), 0.0));
    assert!(near(log.map(-3.0), 0.0));
    assert!(near(log.map(1e9), 1.0));
    assert_eq!(log.map(f32::NAN), None);
    let linear = Scale::Linear { lo: -1.0, hi: 3.0 };
    assert!(near(linear.map(0.0), 0.25));
    assert!(near(linear.map(9.0), 1.0));
    assert_eq!(linear.map(f32::NAN), None);
    // a range of no width puts its value in the middle
    assert!(near(Scale::Linear { lo: 2.0, hi: 2.0 }.map(2.0), 0.5));
}

#[test]
fn each_colormap_matches_its_reference_at_eleven_points() {
    // `round(255 * cmap(k))` of matplotlib 3.6.3 at k = 0, 25, 51, ..., 255 (t = k / 255); the
    // diverging map is matplotlib's `coolwarm`, the table of voxstrata-viewer
    let ks = [0u32, 25, 51, 76, 102, 127, 153, 178, 204, 229, 255];
    let references: [(Colormap, [[u8; 3]; 11]); 4] = [
        (
            Colormap::Viridis,
            [
                [68, 1, 84],
                [72, 36, 117],
                [65, 68, 135],
                [53, 95, 141],
                [42, 120, 142],
                [33, 144, 141],
                [34, 168, 132],
                [66, 190, 113],
                [122, 209, 81],
                [186, 222, 40],
                [253, 231, 37],
            ],
        ),
        (
            Colormap::Cividis,
            [
                [0, 34, 78],
                [8, 51, 112],
                [53, 69, 108],
                [79, 87, 108],
                [102, 105, 112],
                [124, 123, 120],
                [148, 142, 119],
                [173, 162, 114],
                [200, 184, 102],
                [228, 206, 83],
                [254, 232, 56],
            ],
        ),
        (
            Colormap::Magma,
            [
                [0, 0, 4],
                [20, 14, 54],
                [59, 15, 112],
                [100, 26, 128],
                [140, 41, 129],
                [181, 54, 122],
                [222, 73, 104],
                [246, 110, 92],
                [254, 159, 109],
                [254, 205, 144],
                [252, 253, 191],
            ],
        ),
        (
            Colormap::Diverging,
            [
                [59, 76, 192],
                [89, 119, 227],
                [123, 159, 249],
                [158, 190, 255],
                [192, 212, 245],
                [220, 221, 221],
                [242, 203, 183],
                [247, 173, 144],
                [238, 132, 104],
                [215, 84, 69],
                [180, 4, 38],
            ],
        ),
    ];
    for (map, colours) in references {
        for (k, want) in ks.iter().zip(colours) {
            let got = map
                .sample(*k as f32 / 255.0)
                .map(|c| (c * 255.0).round() as u8);
            assert_eq!(got, want, "{} at {k}", map.label());
        }
    }
    for k in ks {
        let t = k as f32 / 255.0;
        assert_eq!(Colormap::Grey.sample(t), [t; 3]);
    }
    assert_eq!(Colormap::ALL.len(), 6);
}

const VOLUME: u64 = 1;

/// A volume of 32^3 unit voxels about the origin, one level, holding `value` everywhere.
fn constant(r: &mut Renderer, gpu: &voxstrata_render::Gpu, value: f32, extent: [f32; 2]) {
    let grid = VolumeGrid::new([32, 32, 32], 1, 1.0, Vec3::splat(-16.0)).with_values(extent);
    r.add_volume(gpu, VOLUME, grid)
        .expect("a grid the device holds");
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    r.upload_brick(
        gpu,
        VOLUME,
        key,
        &Brick::new(vec![value; (BRICK * BRICK * BRICK) as usize]),
    );
}

fn scene(scale: Scale, colormap: Colormap) -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: Camera::orbit(Vec3::ZERO, 80.0, 0.3, 0.2),
            background: [0.0, 0.0, 0.0, 1.0],
            layers: vec![10],
            volume_scale: 1.0,
        }],
        layers: vec![Layer {
            id: 10,
            visible: true,
            kind: LayerKind::Volume(VolumeLayer {
                min_level: 0,
                volume: VOLUME,
                time: 0,
                scale,
                colormap,
                density: 1.0,
                opacity: [0.0, 1.0],
                mode: VolumeMode::Mip,
                step: 0.5,
                clip: None,
            }),
        }],
    }
}

#[test]
fn tiny_and_huge_values_draw_as_their_float32_colours() {
    let gpu = common::gpu();
    // (value, the store's extent, the scale): an amount of 1e-9 mM, a pressure of 1e6 Pa with a
    // small variation about it, a log scale over the decades of a concentration
    let cases = [
        (
            1.3e-9f32,
            [0.0, 2e-9],
            Scale::Linear { lo: 0.0, hi: 2e-9 },
            Colormap::Viridis,
        ),
        (
            1.000_25e6,
            [0.9995e6, 1.0005e6],
            Scale::Linear {
                lo: 0.9995e6,
                hi: 1.0005e6,
            },
            Colormap::Magma,
        ),
        (
            3e-7,
            [1e-12, 1e-3],
            Scale::Log { lo: 1e-9, hi: 1e-3 },
            Colormap::Cividis,
        ),
        (
            -2.5e-5,
            [-1e-4, 1e-4],
            Scale::Linear {
                lo: -1e-4,
                hi: 1e-4,
            },
            Colormap::Diverging,
        ),
        // a few percent about a mean far from 0: a fraction, a temperature, a pressure
        (
            100.83,
            [100.0, 101.1],
            Scale::Linear {
                lo: 100.0,
                hi: 101.1,
            },
            Colormap::Viridis,
        ),
        (
            37.31,
            [37.0, 37.5],
            Scale::Linear { lo: 37.0, hi: 37.5 },
            Colormap::Magma,
        ),
        (
            0.8137,
            [0.80, 0.82],
            Scale::Linear { lo: 0.80, hi: 0.82 },
            Colormap::Viridis,
        ),
        (
            1037.7,
            [1000.0, 1050.0],
            Scale::Linear {
                lo: 1000.0,
                hi: 1050.0,
            },
            Colormap::Cividis,
        ),
        // a negative field away from 0
        (
            -0.8137,
            [-0.82, -0.80],
            Scale::Linear {
                lo: -0.82,
                hi: -0.80,
            },
            Colormap::Viridis,
        ),
    ];
    for (value, extent, scale, colormap) in cases {
        let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
        constant(&mut r, &gpu, value, extent);
        let img = pollster::block_on(r.capture(&gpu, &scene(scale, colormap), 1, (48, 48)));
        let got = img.get_pixel(24, 24).0;
        let t = scale.map(value).expect("a place");
        let want = colormap.sample(t).map(|c| c * 255.0);
        for k in 0..3 {
            assert!(
                (f32::from(got[k]) - want[k]).abs() <= 2.0,
                "{value} in {scale:?}: {got:?} against {want:?} (t = {t})"
            );
        }
    }
}

#[test]
fn a_constant_field_takes_the_middle_colour() {
    // a range of no width (an auto range of a constant field) puts its value in the middle of
    // the map, as `Scale::map` says: the volume, the cutaway and the slice draw it as on a
    // range about it
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    constant(&mut r, &gpu, 0.4, [0.0, 1.0]);
    // linear, and log about the value (0.4 is the geometric middle of 0.2 and 0.8)
    let ranges = [
        (
            Scale::Linear { lo: 0.4, hi: 0.4 },
            Scale::Linear { lo: 0.3, hi: 0.5 },
        ),
        (
            Scale::Log { lo: 0.4, hi: 0.4 },
            Scale::Log { lo: 0.2, hi: 0.8 },
        ),
    ];
    for (flat, about) in ranges {
        assert_eq!(flat.map(0.4), Some(0.5), "{flat:?}");
        assert!(
            (about.map(0.4).expect("a place") - 0.5).abs() < 1e-6,
            "{about:?}"
        );
    }
    let cutaway = |scale| {
        LayerKind::Cutaway(voxstrata_render::CutawayLayer {
            volume: VOLUME,
            time: 0,
            min_level: 0,
            clip: None,
            scale,
            colormap: Colormap::Magma,
            edges: false,
            lumen_grey: [0.0; 4],
            opacity: 1.0,
            cut_face: true,
        })
    };
    let slice = |scale| {
        LayerKind::Slice(voxstrata_render::SliceLayer {
            volume: VOLUME,
            time: 0,
            axis: voxstrata_render::Axis::Z,
            position: 0.0,
            level: 0,
            scale,
            colormap: Colormap::Magma,
            edges: false,
            opacity: 1.0,
        })
    };
    let kinds: [(&str, &dyn Fn(Scale) -> LayerKind); 3] = [
        ("volume", &|scale| {
            scene(scale, Colormap::Magma).layers[0].kind.clone()
        }),
        ("cutaway", &cutaway),
        ("slice", &slice),
    ];
    for (name, kind) in kinds {
        for (flat, about) in ranges {
            let shot = |r: &mut Renderer, scale| {
                let mut s = scene(scale, Colormap::Magma);
                s.layers[0].kind = kind(scale);
                pollster::block_on(r.capture(&gpu, &s, 1, (48, 48)))
            };
            let (a, b) = (shot(&mut r, flat), shot(&mut r, about));
            let differ = a
                .pixels()
                .zip(b.pixels())
                .filter(|(p, q)| p.0.iter().zip(q.0.iter()).any(|(x, y)| x.abs_diff(*y) > 1))
                .count();
            assert_eq!(differ, 0, "{name} {flat:?}: {differ} pixels differ");
            assert!(a.pixels().any(|p| p.0[..3] != [0, 0, 0]), "{name} draws");
        }
    }
}

#[test]
fn the_categorical_map_gives_each_category_its_own_colour() {
    // over its range, category k takes the middle of block k: its own colour, and so does a
    // value near it (the blocks are a colour each, the texture's filter blends none within one)
    let [lo, hi] = Colormap::categorical_range();
    let scale = Scale::Linear { lo, hi };
    let colours: Vec<[u8; 3]> = (0..voxstrata_render::CATEGORIES)
        .map(|k| {
            let at = scale.map(k as f32).expect("a place");
            let got = Colormap::Categorical
                .sample(at)
                .map(|c| (c * 255.0).round() as u8);
            assert_eq!(got, voxstrata_render::CATEGORY_COLOURS[k], "category {k}");
            let near = scale.map(k as f32 + 0.3).expect("a place");
            assert_eq!(
                Colormap::Categorical
                    .sample(near)
                    .map(|c| (c * 255.0).round() as u8),
                got,
                "near category {k}"
            );
            got
        })
        .collect();
    for (i, a) in colours.iter().enumerate() {
        assert!(
            !colours[i + 1..].contains(a),
            "category {i}'s colour is its own"
        );
    }
    // a slice of category 2 draws in its colour
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    constant(&mut r, &gpu, 2.0, [lo, hi]);
    let mut s = scene(scale, Colormap::Categorical);
    s.layers[0].kind = LayerKind::Slice(voxstrata_render::SliceLayer {
        volume: VOLUME,
        time: 0,
        axis: voxstrata_render::Axis::Z,
        position: 0.0,
        level: 0,
        scale,
        colormap: Colormap::Categorical,
        edges: false,
        opacity: 1.0,
    });
    let shot = pollster::block_on(r.capture(&gpu, &s, 1, (48, 48)));
    let want = voxstrata_render::CATEGORY_COLOURS[2];
    let centre = shot.get_pixel(24, 24).0;
    assert!(
        centre[..3]
            .iter()
            .zip(want)
            .all(|(got, want)| got.abs_diff(want) <= 2),
        "the slice draws category 2 as {want:?}: {centre:?}"
    );
}

#[test]
fn a_volume_of_categories_draws_no_state_between_two() {
    // a volume of category 2 left of x = 0 and category 4 right of it, seen across z (each
    // ray stays on its side): the volume and its maximum projection show the two states, and
    // nowhere the 3 a blend of them would (pink, the red of neither)
    let gpu = common::gpu();
    let mut r = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    let [lo, hi] = Colormap::categorical_range();
    let grid = VolumeGrid::new([32, 32, 32], 1, 1.0, Vec3::splat(-16.0)).with_values([lo, hi]);
    r.add_volume(&gpu, VOLUME, grid)
        .expect("a grid the device holds");
    let n = BRICK as usize;
    // (texel x of the brick: voxel x + 1, the apron first)
    let values: Vec<f32> = (0..n * n * n)
        .map(|i| if i % n < 17 { 2.0 } else { 4.0 })
        .collect();
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    r.upload_brick(&gpu, VOLUME, key, &Brick::new(values));
    let scale = Scale::Linear { lo, hi };
    for mode in [VolumeMode::Mip, VolumeMode::Composite] {
        let mut s = scene(scale, Colormap::Categorical);
        s.views[0].camera =
            voxstrata_render::Camera::slice(voxstrata_render::Axis::Z, Vec3::ZERO, 24.0);
        if let LayerKind::Volume(v) = &mut s.layers[0].kind {
            v.mode = mode;
            v.density = 4.0;
        }
        let shot = pollster::block_on(r.capture(&gpu, &s, 1, (96, 96)));
        let blended = shot
            .pixels()
            .filter(|p| p.0[0] > 120 && p.0[0] > p.0[1])
            .count();
        assert_eq!(
            blended, 0,
            "{mode:?}: {blended} pixels of a state between the two"
        );
        let [blue, sky] = [2, 4].map(|k| voxstrata_render::CATEGORY_COLOURS[k]);
        let near = |c: [u8; 3]| {
            move |p: &&image::Rgba<u8>| {
                let [r, g, b, _] = p.0;
                // the state's colour, darkened where its volume is not opaque
                let k = f32::from(b) / f32::from(c[2]).max(1.0);
                (f32::from(r) - k * f32::from(c[0])).abs() < 12.0
                    && (f32::from(g) - k * f32::from(c[1])).abs() < 12.0
                    && k > 0.3
            }
        };
        let (left, right) = (
            shot.pixels().filter(near(blue)).count(),
            shot.pixels().filter(near(sky)).count(),
        );
        assert!(
            left > 500 && right > 500,
            "{mode:?}: both states drawn: {left} {right}"
        );
    }
}

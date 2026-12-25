//! Volume rendering from bricks in the atlas: fallbacks to coarser levels, ray-guided requests,
//! redraws when bricks arrive.

mod common;

use glam::Vec3;
use voxstrata_render::volume::{BRICK, Brick, BrickKey, CORE, VolumeGrid};
use voxstrata_render::{
    Budgets, Camera, Colormap, Layer, LayerKind, RenderScene, Renderer, Scale, View, VolumeLayer,
    VolumeMode,
};

const VOLUME: u64 = 3;

/// A ball of radius 50 in a 120^3 grid of unit voxels centred at the origin, two levels.
fn grid() -> VolumeGrid {
    VolumeGrid::new([120, 120, 120], 2, 1.0, Vec3::splat(-60.0))
}

fn ball(p: Vec3) -> f32 {
    (1.0 - p.length() / 50.0).max(0.0)
}

/// The texels of a brick (core plus apron, x fastest), sampled at the voxel centres.
fn brick(grid: &VolumeGrid, key: BrickKey) -> Vec<f32> {
    let dims = grid.level_dims(key.level.into());
    let size = grid.voxel_size_at(key.level.into());
    let mut out = Vec::with_capacity((BRICK * BRICK * BRICK) as usize);
    for k in 0..BRICK {
        for j in 0..BRICK {
            for i in 0..BRICK {
                let v = [i, j, k].map(|t| t as i64 - 1);
                let v = [0, 1, 2].map(|a| {
                    (key.brick[a] as i64 * CORE as i64 + v[a]).clamp(0, dims[a] as i64 - 1) as f32
                });
                let p = grid.origin + (Vec3::from(v) + 0.5) * size;
                out.push(ball(p));
            }
        }
    }
    out
}

fn all_keys(grid: &VolumeGrid, level: u8) -> Vec<BrickKey> {
    let [bx, by, bz] = grid.bricks(level.into());
    let mut keys = Vec::new();
    for z in 0..bz {
        for y in 0..by {
            for x in 0..bx {
                keys.push(BrickKey {
                    time: 0,
                    level,
                    brick: [x, y, z],
                });
            }
        }
    }
    keys
}

fn scene() -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: Camera::orbit(Vec3::ZERO, 220.0, 0.7, 0.4),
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
                scale: Scale::Linear { lo: 0.0, hi: 1.0 },
                colormap: Colormap::Viridis,
                density: 0.08,
                opacity: [0.05, 1.0],
                mode: VolumeMode::Composite,
                step: 0.5,
                clip: None,
            }),
        }],
    }
}

fn renderer(gpu: &voxstrata_render::Gpu) -> Renderer {
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 16 * u64::from(BRICK).pow(3) * 2; // 16 slots
    let mut r = Renderer::with_budgets(gpu, budgets);
    r.add_volume(gpu, VOLUME, grid())
        .expect("a grid the device holds");
    r
}

fn centre(img: &image::RgbaImage) -> [u8; 4] {
    img.get_pixel(img.width() / 2, img.height() / 2).0
}

#[test]
fn a_fully_resident_ball_matches_its_golden_image() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    for level in [1u8, 0] {
        for key in all_keys(&g, level) {
            r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
        }
    }
    let img = pollster::block_on(r.capture(&gpu, &scene(), 1, (192, 192)));
    let c = centre(&img);
    assert!(
        c[0] as u32 + c[1] as u32 + c[2] as u32 > 200,
        "the ball's centre is bright: {c:?}"
    );
    assert_eq!(
        img.get_pixel(2, 2).0,
        [0, 0, 0, 255],
        "the corner shows the background"
    );
    common::assert_golden(&gpu, "volume_ball", &img);
}

#[test]
fn missing_bricks_draw_from_coarser_levels_and_are_requested() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    let scene = scene();
    let size = (192, 192);
    // nothing resident: the coarsest bricks in view come first
    r.render_view(&gpu, &scene, 1, size);
    r.collect_feedback(&gpu, true);
    let first = r.volume_requests(&gpu, &scene, 1, size);
    let coarsest: Vec<_> = all_keys(&g, 1).into_iter().map(|k| (VOLUME, k)).collect();
    assert_eq!(first[..coarsest.len()], coarsest[..], "{first:?}");
    for (_, key) in &coarsest {
        r.upload_brick(&gpu, VOLUME, *key, &Brick::new(brick(&g, *key)));
    }
    // the coarse level draws the ball; the rays ask for the level-0 bricks they crossed
    let img = pollster::block_on(r.capture(&gpu, &scene, 1, size));
    assert_ne!(centre(&img), [0, 0, 0, 255], "the coarse level stands in");
    r.collect_feedback(&gpu, true);
    let second = r.volume_requests(&gpu, &scene, 1, size);
    assert!(
        !second.is_empty() && second.iter().all(|(_, k)| k.level == 0),
        "{second:?}"
    );
    for (_, key) in &second {
        r.upload_brick(&gpu, VOLUME, *key, &Brick::new(brick(&g, *key)));
    }
    assert!(r.render_view(&gpu, &scene, 1, size).redrawn);
    r.collect_feedback(&gpu, true);
    let third = r.volume_requests(&gpu, &scene, 1, size);
    assert!(
        third.is_empty(),
        "everything seen is resident: {third:?} after {second:?}"
    );
}

#[test]
fn an_uploaded_brick_redraws_the_view() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    let scene = scene();
    assert!(r.render_view(&gpu, &scene, 1, (32, 32)).redrawn);
    assert!(!r.render_view(&gpu, &scene, 1, (32, 32)).redrawn);
    let key = all_keys(&g, 1)[0];
    r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
    assert!(r.render_view(&gpu, &scene, 1, (32, 32)).redrawn);
}

#[test]
fn a_new_time_asks_for_the_bricks_the_last_time_needed() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    let size = (192, 192);
    let mut scene = scene();
    for key in all_keys(&g, 1) {
        r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
    }
    r.render_view(&gpu, &scene, 1, size);
    r.collect_feedback(&gpu, true);
    let fine: Vec<BrickKey> = r
        .volume_requests(&gpu, &scene, 1, size)
        .into_iter()
        .map(|(_, k)| k)
        .collect();
    assert!(fine.iter().any(|k| k.level == 0));
    // playing on: time 1 has nothing resident; its coarse level and the fine bricks time 0 needed
    // are asked for before a frame of time 1 was drawn
    let LayerKind::Volume(v) = &mut scene.layers[0].kind else {
        unreachable!()
    };
    v.time = 1;
    let next: Vec<BrickKey> = r
        .volume_requests(&gpu, &scene, 1, size)
        .into_iter()
        .map(|(_, k)| k)
        .collect();
    for k in all_keys(&g, 1).into_iter().chain(fine) {
        assert!(
            next.contains(&BrickKey { time: 1, ..k }),
            "{k:?} at time 1 in {next:?}"
        );
    }
}

/// Load what the rays ask for, round by round, until they ask for nothing; the rounds taken.
fn converge(
    gpu: &voxstrata_render::Gpu,
    r: &mut Renderer,
    scene: &RenderScene,
    g: &VolumeGrid,
    size: (u32, u32),
    mut source: impl FnMut(BrickKey) -> Vec<f32>,
) -> usize {
    for round in 0..40 {
        r.render_view(gpu, scene, 1, size);
        r.collect_feedback(gpu, true);
        let requests = r.volume_requests(gpu, scene, 1, size);
        if requests.is_empty() {
            return round;
        }
        for (_, key) in requests {
            assert_eq!(key.time, 0);
            assert!(u32::from(key.level) < g.levels);
            r.upload_brick(gpu, VOLUME, key, &Brick::new(source(key)));
        }
    }
    panic!("the requests never stopped");
}

#[test]
fn a_view_needing_more_bricks_than_the_atlas_holds_settles_on_coarser_levels() {
    let gpu = common::gpu();
    let g = VolumeGrid::new([240, 240, 240], 3, 0.5, Vec3::splat(-60.0));
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 12 * u64::from(BRICK).pow(3) * 2; // 12 slots: far fewer than 64 + 8 + 1
    let mut r = Renderer::with_budgets(&gpu, budgets);
    r.add_volume(&gpu, VOLUME, g)
        .expect("a grid the device holds");
    let scene = scene();
    let rounds = converge(&gpu, &mut r, &scene, &g, (256, 256), |k| brick(&g, k));
    assert!(rounds < 40);
    let img = pollster::block_on(r.capture(&gpu, &scene, 1, (256, 256)));
    let c = centre(&img);
    assert!(
        c[0] as u32 + c[1] as u32 + c[2] as u32 > 200,
        "the ball shows: {c:?}"
    );
}

#[test]
fn bricks_under_a_transparent_coarse_brick_are_not_asked_for() {
    let gpu = common::gpu();
    // the ball fills one octant of a 240^3 grid of half-unit voxels: 3 levels
    let g = VolumeGrid::new([240, 240, 240], 3, 0.5, Vec3::new(-30.0, -30.0, -30.0));
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 128 * u64::from(BRICK).pow(3) * 2;
    let mut r = Renderer::with_budgets(&gpu, budgets);
    r.add_volume(&gpu, VOLUME, g)
        .expect("a grid the device holds");
    let mut scene = scene();
    scene.views[0].camera = Camera::orbit(Vec3::splat(30.0), 150.0, 0.7, 0.4);
    let mut asked = Vec::new();
    let rounds = converge(&gpu, &mut r, &scene, &g, (256, 256), |k| {
        asked.push(k);
        brick(&g, k)
    });
    assert!(rounds < 40);
    let level0: Vec<_> = asked.iter().filter(|k| k.level == 0).collect();
    assert!(!level0.is_empty(), "the ball is refined");
    // the ball (radius 50 about the origin) lies in the level-1 bricks touching the low corner
    for k in &level0 {
        let (lo, _) = g.brick_bounds(0, k.brick);
        assert!(lo.min_element() < 50.0, "{k:?} at {lo} is empty space");
    }
}

#[test]
fn an_interactive_view_draws_the_volume_at_a_lower_resolution() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    for level in [1u8, 0] {
        for key in all_keys(&g, level) {
            r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
        }
    }
    let full = pollster::block_on(r.capture(&gpu, &scene(), 1, (192, 192)));
    let mut fast = scene();
    fast.views[0].volume_scale = 0.5;
    let half = pollster::block_on(r.capture(&gpu, &fast, 1, (192, 192)));
    assert_eq!((half.width(), half.height()), (192, 192));
    assert_eq!(half.get_pixel(2, 2).0, [0, 0, 0, 255]);
    let diff: f64 = full
        .pixels()
        .zip(half.pixels())
        .map(|(a, b)| {
            (0..3)
                .map(|c| (a.0[c] as f64 - b.0[c] as f64).abs())
                .sum::<f64>()
        })
        .sum::<f64>()
        / (192.0 * 192.0 * 3.0);
    assert!(
        diff < 4.0,
        "the half-resolution picture is close to the full one: {diff}"
    );
    assert_ne!(full, half, "but drawn at half resolution");
}

fn resident_renderer(gpu: &voxstrata_render::Gpu) -> Renderer {
    let mut r = renderer(gpu);
    let g = grid();
    for level in [1u8, 0] {
        for key in all_keys(&g, level) {
            r.upload_brick(gpu, VOLUME, key, &Brick::new(brick(&g, key)));
        }
    }
    r
}

fn with_layer(f: impl Fn(&mut VolumeLayer)) -> RenderScene {
    let mut s = scene();
    let LayerKind::Volume(v) = &mut s.layers[0].kind else {
        unreachable!()
    };
    f(v);
    s
}

#[test]
fn a_maximum_intensity_projection_shows_the_brightest_value_along_each_ray() {
    let gpu = common::gpu();
    let mut r = resident_renderer(&gpu);
    let mip = pollster::block_on(r.capture(
        &gpu,
        &with_layer(|v| v.mode = VolumeMode::Mip),
        1,
        (128, 128),
    ));
    let c = centre(&mip);
    // the ball peaks at 1 in its centre: the end of viridis, yellow
    let end = Colormap::Viridis.sample(1.0).map(|v| (v * 255.0) as i32);
    for k in 0..3 {
        assert!(
            (i32::from(c[k]) - end[k]).abs() <= 24,
            "{c:?} against {end:?}"
        );
    }
    assert_eq!(mip.get_pixel(2, 2).0, [0, 0, 0, 255]);
}

#[test]
fn a_larger_step_draws_nearly_the_same_picture() {
    let gpu = common::gpu();
    let mut r = resident_renderer(&gpu);
    let fine = pollster::block_on(r.capture(&gpu, &with_layer(|v| v.step = 0.5), 1, (128, 128)));
    let coarse = pollster::block_on(r.capture(&gpu, &with_layer(|v| v.step = 1.0), 1, (128, 128)));
    assert_ne!(fine, coarse, "the step changes the samples");
    let diff = fine
        .pixels()
        .zip(coarse.pixels())
        .map(|(a, b)| {
            (0..3)
                .map(|k| (i32::from(a.0[k]) - i32::from(b.0[k])).abs())
                .sum::<i32>()
        })
        .sum::<i32>() as f64
        / (128.0 * 128.0 * 3.0);
    assert!(diff < 3.0, "opacity is corrected for the step: {diff}");
}

#[test]
fn the_renderer_reports_what_is_resident_per_time() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    assert_eq!((r.atlas_used(), r.resident_times(VOLUME)), (0, vec![]));
    for key in all_keys(&g, 1) {
        r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
        r.upload_brick(
            &gpu,
            VOLUME,
            BrickKey { time: 4, ..key },
            &Brick::new(brick(&g, key)),
        );
    }
    let fine = all_keys(&g, 0)[0];
    r.upload_brick(
        &gpu,
        VOLUME,
        BrickKey { time: 4, ..fine },
        &Brick::new(brick(&g, fine)),
    );
    assert_eq!(r.atlas_used(), 3);
    assert_eq!(r.resident_times(VOLUME), vec![(0, 1), (4, 0)]);
}

#[test]
fn an_orthographic_view_asks_for_the_level_its_pixels_need() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    for key in all_keys(&g, 1) {
        r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
    }
    // the whole grid (120 voxels) across 128 pixels from far away: a level-0 voxel is a pixel
    let mut s = scene();
    let mut camera = Camera::orbit(Vec3::ZERO, 2000.0, -std::f32::consts::FRAC_PI_2, 0.0);
    camera.projection = voxstrata_render::Projection::Orthographic {
        height: 124.0,
        near: 1.0,
        far: 4000.0,
    };
    s.views[0].camera = camera;
    let size = (128, 128);
    pollster::block_on(r.capture(&gpu, &s, 1, size));
    r.collect_feedback(&gpu, true);
    let requests = r.volume_requests(&gpu, &s, 1, size);
    assert!(
        requests.iter().any(|(_, k)| k.level == 0),
        "the rays ask for level 0: {requests:?}"
    );
}

/// Two views drawn in one frame: the second draws while the first one's feedback is being read.
fn two_views() -> RenderScene {
    let mut s = scene();
    let mut close = s.views[0].clone();
    close.id = 2;
    // close to a corner: only level-0 bricks there will do
    close.camera = Camera::orbit(Vec3::splat(40.0), 30.0, 0.7, 0.4);
    s.views.push(close);
    // the first view is far away: level 1 is all it needs
    s.views[0].camera = Camera::orbit(Vec3::ZERO, 2000.0, 0.7, 0.4);
    s
}

#[test]
fn the_feedback_of_every_view_drawn_in_a_frame_arrives() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    for key in all_keys(&g, 1) {
        r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
    }
    let s = two_views();
    r.render_view(&gpu, &s, 1, (128, 128));
    r.render_view(&gpu, &s, 2, (128, 128));
    // nothing is drawn again: the second view's feedback still has to come through
    for _ in 0..3 {
        r.collect_feedback(&gpu, true);
    }
    let requests = r.volume_requests(&gpu, &s, 1, (128, 128));
    assert!(
        requests.iter().any(|(_, k)| k.level == 0),
        "the close view's misses: {requests:?}"
    );
}

#[test]
fn a_view_closed_is_forgotten_by_the_volume_it_showed() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let s = two_views();
    r.render_view(&gpu, &s, 1, (64, 64));
    r.render_view(&gpu, &s, 2, (64, 64));
    assert_eq!(r.volume_views(VOLUME), 2);
    r.keep_views(&[2]);
    assert_eq!(r.volume_views(VOLUME), 1, "the closed view stays");
}

#[test]
fn the_renderer_settles_once_the_feedback_covers_the_last_upload() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    let s = two_views();
    assert!(r.settled(), "nothing drawn, nothing to wait for");
    for key in all_keys(&g, 1) {
        r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
    }
    assert!(!r.settled(), "an upload is not drawn yet");
    let mut rounds = 0;
    loop {
        for view in [1, 2] {
            r.render_view(&gpu, &s, view, (128, 128));
        }
        assert!(
            !r.settled() || rounds > 0,
            "the feedback of the draw is still out"
        );
        r.collect_feedback(&gpu, true);
        r.collect_feedback(&gpu, true);
        let mut requests = r.volume_requests(&gpu, &s, 1, (128, 128));
        requests.extend(r.volume_requests(&gpu, &s, 2, (128, 128)));
        if requests.is_empty() {
            break;
        }
        for (_, key) in requests {
            r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
        }
        rounds += 1;
        assert!(rounds < 40, "it converges");
    }
    assert!(rounds > 0, "the close view needed finer bricks");
    assert!(r.settled());
}

#[test]
fn misses_of_an_old_camera_do_not_outlive_it() {
    // Two views of one volume redraw every frame (orbiting): the feedback must still be cleared
    // between frames, or the misses of a camera long gone are asked for forever.
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    for key in all_keys(&g, 1) {
        r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
    }
    let mut s = scene();
    let mut second = s.views[0].clone();
    second.id = 2;
    s.views.push(second);
    let size = (128, 128);
    let mut frame = |s: &mut RenderScene, target: Vec3, distance: f32, k: usize| {
        for v in &mut s.views {
            v.camera = Camera::orbit(target, distance, 0.7 + k as f32 * 0.01, 0.4);
        }
        r.collect_feedback(&gpu, true);
        r.render_view(&gpu, s, 1, size);
        r.render_view(&gpu, s, 2, size);
    };
    // close to a corner: the rays miss level-0 bricks there
    for k in 0..5 {
        frame(&mut s, Vec3::splat(40.0), 30.0, k);
    }
    // far away: level 1 is all either view needs
    for k in 5..15 {
        frame(&mut s, Vec3::ZERO, 2000.0, k);
    }
    r.collect_feedback(&gpu, true);
    let requests = r.volume_requests(&gpu, &s, 1, size);
    assert!(
        requests.iter().all(|(_, k)| k.level == 1),
        "only the far cameras' needs: {requests:?}"
    );
}

#[test]
fn a_constant_field_with_a_range_of_zero_width_is_drawn() {
    // A field that is the same everywhere (or a run whose times so far are all 0) has the range
    // [c, c]: it must still be drawn, as with a range of tiny width.
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    let constant = vec![0.5; (BRICK * BRICK * BRICK) as usize];
    for key in all_keys(&g, 1) {
        r.upload_brick(&gpu, VOLUME, key, &Brick::new(constant.clone()));
    }
    let draw = |r: &mut Renderer, range: [f32; 2]| {
        let s = with_layer(|v| {
            v.scale = Scale::Linear {
                lo: range[0],
                hi: range[1],
            };
            v.opacity = [0.0, 1.0];
        });
        pollster::block_on(r.capture(&gpu, &s, 1, (64, 64)))
    };
    let flat = draw(&mut r, [0.5, 0.5]);
    assert_ne!(centre(&flat), [0, 0, 0, 255], "the constant field is drawn");
    let tiny = draw(&mut r, [0.5 - 5e-4, 0.5 + 5e-4]);
    assert_eq!(centre(&flat), centre(&tiny));
}

#[test]
fn the_skip_of_empty_bricks_takes_their_values_as_the_texels_hold_them() {
    // A range of no width a little above a constant field, within a half float's step: the
    // texels hold the field at the range's value, so the field is drawn mid-map, and the bricks
    // the rays skip as empty are judged by the same values, not by the field's own.
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    let constant = vec![0.5; (BRICK * BRICK * BRICK) as usize];
    for key in all_keys(&g, 1) {
        r.upload_brick(&gpu, VOLUME, key, &Brick::new(constant.clone()));
    }
    let draw = |r: &mut Renderer, lo: f32| {
        let s = with_layer(|v| {
            v.scale = Scale::Linear { lo, hi: lo };
            v.opacity = [0.1, 1.0];
        });
        pollster::block_on(r.capture(&gpu, &s, 1, (64, 64)))
    };
    let at = draw(&mut r, 0.5);
    assert_ne!(centre(&at), [0, 0, 0, 255], "the constant field is drawn");
    let within = draw(&mut r, 0.5 + 1e-4);
    assert_eq!(
        centre(&within),
        centre(&at),
        "within a half float's step of it"
    );
}

/// The steps of a ray, in voxels, the tests of the edge of missing values draw at: the ends, the
/// default and a step between of Studio's range, and a fine one.
const STEPS: [f32; 5] = [0.1, 0.25, 0.5, 1.0, 2.0];

/// Looking down z at the middle of a 32 x 32 grid from above, one pixel a voxel.
fn down_z() -> Camera {
    Camera {
        eye: Vec3::new(16.0, 16.0, 300.0),
        target: Vec3::new(16.0, 16.0, 0.0),
        up: Vec3::Y,
        projection: voxstrata_render::Projection::Orthographic {
            height: 32.0,
            near: 1.0,
            far: 1000.0,
        },
    }
}

#[test]
fn the_edge_of_missing_values_fades_in_without_steps() {
    // The turned square of values inside and missing outside, composited: its rim fades from
    // nothing at the edge to the inside over about a voxel (no step of all or nothing, which
    // draws a toothed edge where the rim runs across the voxels), and nothing is drawn outside,
    // at every step Studio draws at.
    let gpu = common::gpu();
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 4 * u64::from(BRICK).pow(3) * 2;
    let mut r = Renderer::with_budgets(&gpu, budgets);
    let g = VolumeGrid::new([32, 32, 8], 1, 1.0, Vec3::ZERO);
    r.add_volume(&gpu, VOLUME, g)
        .expect("a grid the device holds");
    let (sin, cos) = 30f32.to_radians().sin_cos();
    let inside = |x: f32, y: f32| {
        let (dx, dy) = (x - 16.0, y - 16.0);
        let (u, v) = (cos * dx + sin * dy, -sin * dx + cos * dy);
        9.0 - u.abs().max(v.abs())
    };
    let texels: Vec<f32> = (0..BRICK.pow(3))
        .map(|n| {
            let [i, j] = [n % BRICK, n / BRICK % BRICK].map(|t| (t as f32 - 1.0).clamp(0.0, 31.0));
            if inside(i + 0.5, j + 0.5) >= 0.0 {
                1.0
            } else {
                f32::NAN
            }
        })
        .collect();
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    r.upload_brick(&gpu, VOLUME, key, &Brick::new(texels.clone()));
    for step in STEPS {
        let mut layer = slab_layer(Colormap::Grey, 1.0, VolumeMode::Composite);
        layer.step = step;
        let scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
        // four pixels a voxel
        let img = pollster::block_on(r.capture(&gpu, &scene, 1, (128, 128)));
        let shade = |p: &image::Rgba<u8>| f32::from(p.0[0].max(p.0[1]).max(p.0[2]));
        let mut inner: Vec<f32> = img
            .enumerate_pixels()
            .filter(|&(px, py, _)| {
                inside((px as f32 + 0.5) / 4.0, 32.0 - (py as f32 + 0.5) / 4.0) > 2.0
            })
            .map(|(_, _, p)| shade(p))
            .collect();
        inner.sort_by(f32::total_cmp);
        let full = inner[inner.len() / 2];
        assert!(
            full > 64.0,
            "at steps of {step} voxel the inside is drawn: {full}"
        );
        let (mut rim, mut between, mut bleeds) = (0, 0, Vec::new());
        for (px, py, p) in img.enumerate_pixels() {
            let d = inside((px as f32 + 0.5) / 4.0, 32.0 - (py as f32 + 0.5) / 4.0);
            let f = shade(p) / full;
            if d < -0.75 && shade(p) > 8.0 {
                bleeds.push((px, py, d));
            }
            if d.abs() < 0.5 {
                rim += 1;
                if f > 0.1 && f < 0.9 {
                    between += 1;
                }
            }
        }
        assert!(
            bleeds.is_empty(),
            "at steps of {step} voxel {} pixels outside drawn: {:?}",
            bleeds.len(),
            &bleeds[..bleeds.len().min(8)]
        );
        assert!(
            between * 3 >= rim,
            "at steps of {step} voxel the rim steps from all to nothing: {between} of its {rim} \
             pixels between"
        );
    }
}

#[test]
fn a_wall_one_voxel_thick_between_missing_values_draws_in_full() {
    // A sheet of values one voxel thick (z = 3) with missing values above and below it (a voxel
    // store's wall around a lumen), crossed square on by the rays at the steps Studio draws: it
    // is drawn opaque everywhere, as where every voxel has a value; the fade at the edge of
    // missing values dims no ray which crosses the wall.
    let gpu = common::gpu();
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 4 * u64::from(BRICK).pow(3) * 2;
    let mut r = Renderer::with_budgets(&gpu, budgets);
    let g = VolumeGrid::new([32, 32, 8], 1, 1.0, Vec3::ZERO);
    r.add_volume(&gpu, VOLUME, g)
        .expect("a grid the device holds");
    let texels: Vec<f32> = (0..BRICK.pow(3))
        .map(|n| {
            let k = (n / (BRICK * BRICK)) as i64 - 1;
            if k == 3 { 1.0 } else { f32::NAN }
        })
        .collect();
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    r.upload_brick(&gpu, VOLUME, key, &Brick::new(texels.clone()));
    for step in STEPS {
        let mut layer = slab_layer(Colormap::Grey, 200.0, VolumeMode::Composite);
        layer.step = step;
        let scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
        let img = pollster::block_on(r.capture(&gpu, &scene, 1, (64, 64)));
        let dim: Vec<(u32, u32, u8)> = img
            .enumerate_pixels()
            .filter(|&(px, py, _)| (4..60).contains(&px) && (4..60).contains(&py))
            .map(|(px, py, p)| (px, py, p.0[0].max(p.0[1]).max(p.0[2])))
            .filter(|&(_, _, shade)| shade < 250)
            .collect();
        assert!(
            dim.is_empty(),
            "at steps of {step} voxel {} pixels of the wall dimmed: {:?}",
            dim.len(),
            &dim[..dim.len().min(8)]
        );
    }
}

/// A renderer holding one brick of `VOLUME` on a grid of `dims` voxels: a value of 1 at the
/// voxels (and the texels around the grid) where `valid` says so, missing elsewhere.
fn with_valid(
    gpu: &voxstrata_render::Gpu,
    dims: [u32; 3],
    valid: impl Fn([i64; 3]) -> bool,
) -> Renderer {
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 4 * u64::from(BRICK).pow(3) * 2;
    let mut r = Renderer::with_budgets(gpu, budgets);
    r.add_volume(gpu, VOLUME, VolumeGrid::new(dims, 1, 1.0, Vec3::ZERO))
        .expect("a grid the device holds");
    let texels: Vec<f32> = (0..BRICK.pow(3))
        .map(|n| {
            let at = [n % BRICK, n / BRICK % BRICK, n / (BRICK * BRICK)].map(|t| i64::from(t) - 1);
            if valid(at) { 1.0 } else { f32::NAN }
        })
        .collect();
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    r.upload_brick(gpu, VOLUME, key, &Brick::new(texels.clone()));
    r
}

/// The pixels of `img` in the columns `xs` and rows `ys` darker than an opaque white.
fn dimmed(
    img: &image::RgbaImage,
    xs: std::ops::Range<u32>,
    ys: std::ops::Range<u32>,
) -> Vec<(u32, u32, u8)> {
    img.enumerate_pixels()
        .filter(|&(px, py, _)| xs.contains(&px) && ys.contains(&py))
        .map(|(px, py, p)| (px, py, p.0[0].max(p.0[1]).max(p.0[2])))
        .filter(|&(_, _, shade)| shade < 250)
        .collect()
}

#[test]
fn a_diagonal_wall_one_voxel_thick_draws_without_gaps() {
    // A wall one voxel thick running diagonally through the voxels, missing values on both
    // sides: its voxels touch only along their edges. A ray passing between two of them is in
    // the wall as much as one through a voxel's middle: the wall is drawn opaque everywhere, at
    // every step Studio draws at, with no stripe where the voxels meet.
    let gpu = common::gpu();
    // askew: the wall climbs a voxel in z for each in x and is looked at down z
    let mut r = with_valid(&gpu, [32, 32, 32], |[i, _, k]| i == k);
    for step in STEPS {
        let mut layer = slab_layer(Colormap::Grey, 200.0, VolumeMode::Composite);
        layer.step = step;
        let scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
        let img = pollster::block_on(r.capture(&gpu, &scene, 1, (128, 128)));
        let dim = dimmed(&img, 8..120, 8..120);
        assert!(
            dim.is_empty(),
            "askew, at steps of {step} voxel {} pixels of the wall dimmed: {:?}",
            dim.len(),
            &dim[..dim.len().min(8)]
        );
    }
    // square on: the wall runs along x = y and is looked at across it, the rays passing through
    // the edges its voxels touch along
    let mut r = with_valid(&gpu, [32, 32, 8], |[i, j, _]| i == j);
    for step in STEPS {
        let mut layer = slab_layer(Colormap::Grey, 200.0, VolumeMode::Composite);
        layer.step = step;
        let mut scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
        let centre = Vec3::new(16.0, 16.0, 4.0);
        scene.views[0].camera = Camera {
            eye: centre + Vec3::new(1.0, -1.0, 0.0).normalize() * 300.0,
            target: centre,
            up: Vec3::Z,
            projection: voxstrata_render::Projection::Orthographic {
                height: 8.0,
                near: 1.0,
                far: 1000.0,
            },
        };
        // eight pixels a voxel, the middle 28 voxels of the wall's 45 wide and 6 of its 8 high
        let img = pollster::block_on(r.capture(&gpu, &scene, 1, (512, 64)));
        let dim = dimmed(&img, 144..368, 8..56);
        assert!(
            dim.is_empty(),
            "square on, at steps of {step} voxel {} pixels of the wall dimmed: {:?}",
            dim.len(),
            &dim[..dim.len().min(8)]
        );
    }
}

#[test]
fn a_diagonal_wall_seen_along_itself_is_drawn_in_its_voxels_only() {
    // The wall along x = y looked at down z, along itself: a chain of squares touching at their
    // corners. Joining them draws nothing beside the wall: no pixel outside the squares is
    // drawn but within a quarter voxel of a corner two of them share, and their middles are.
    let gpu = common::gpu();
    let mut r = with_valid(&gpu, [32, 32, 8], |[i, j, _]| i == j);
    for step in STEPS {
        let mut layer = slab_layer(Colormap::Grey, 1.0, VolumeMode::Composite);
        layer.step = step;
        let scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
        // four pixels a voxel
        let img = pollster::block_on(r.capture(&gpu, &scene, 1, (128, 128)));
        let (mut bleeds, mut holes) = (Vec::new(), Vec::new());
        for (px, py, p) in img.enumerate_pixels() {
            let (x, y) = ((px as f32 + 0.5) / 4.0, 32.0 - (py as f32 + 0.5) / 4.0);
            let shade = p.0[0].max(p.0[1]).max(p.0[2]);
            let corner = ((x + y) / 2.0).round();
            let from_corner = (x - corner).hypot(y - corner);
            if x.floor() != y.floor() && from_corner > 0.25 && shade > 8 {
                bleeds.push((px, py, shade));
            }
            let from_middle = (x.fract() - 0.5).abs().max((y.fract() - 0.5).abs());
            if x.floor() == y.floor() && from_middle < 0.2 && shade < 64 {
                holes.push((px, py, shade));
            }
        }
        assert!(
            bleeds.is_empty(),
            "at steps of {step} voxel {} pixels beside the wall drawn: {:?}",
            bleeds.len(),
            &bleeds[..bleeds.len().min(8)]
        );
        assert!(
            holes.is_empty(),
            "at steps of {step} voxel {} pixels in the wall's voxels not drawn: {:?}",
            holes.len(),
            &holes[..holes.len().min(8)]
        );
    }
}

/// Looking at `target` along `towards` (up z), `height` world units high, from far outside.
fn along(towards: Vec3, target: Vec3, height: f32) -> Camera {
    Camera {
        eye: target - towards.normalize() * 300.0,
        target,
        up: Vec3::Z,
        projection: voxstrata_render::Projection::Orthographic {
            height,
            near: 1.0,
            far: 1000.0,
        },
    }
}

#[test]
fn a_sheet_whose_voxels_meet_three_at_a_corner_draws_without_gaps() {
    // The sheet x + y + z = 48, one voxel thick, missing values on both sides: its voxels touch
    // along edges and meet three at a corner. Looked at along (1, 1, 1) a ray through such a
    // corner passes between three voxels; the sheet is drawn opaque there as everywhere, from
    // that side and askew, at every step.
    let gpu = common::gpu();
    let mut r = with_valid(&gpu, [32, 32, 32], |[i, j, k]| i + j + k == 48);
    let views = [
        ("along (1, 1, 1)", Vec3::new(-1.0, -1.0, -1.0)),
        (
            "down z",
            Vec3::new(0.0, 0.0, -1.0) + Vec3::new(1e-4, 0.0, 0.0),
        ),
        ("along (2, 1, 1)", Vec3::new(-2.0, -1.0, -1.0)),
        ("along (3, 2, 1)", Vec3::new(-3.0, -2.0, -1.0)),
    ];
    for (name, towards) in views {
        for step in STEPS {
            let mut layer = slab_layer(Colormap::Grey, 200.0, VolumeMode::Composite);
            layer.step = step;
            let mut scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
            // sixteen pixels a voxel, the middle 10 voxels of the sheet
            scene.views[0].camera = along(towards, Vec3::splat(16.0), 10.0);
            let img = pollster::block_on(r.capture(&gpu, &scene, 1, (160, 160)));
            let dim = dimmed(&img, 0..160, 0..160);
            assert!(
                dim.is_empty(),
                "{name}, at steps of {step} voxel {} pixels of the sheet dimmed: {:?}",
                dim.len(),
                &dim[..dim.len().min(8)]
            );
        }
    }
}

#[test]
fn a_sheet_whose_voxels_meet_at_corners_is_drawn_near_its_voxels_only() {
    // The same sheet looked at along (1, -1, 0), within itself: its voxels are seen as rows of
    // bars 1.41 by 1 voxel, each row half a bar on from the one above. Joining the voxels at
    // their corners draws nothing further than a quarter voxel from them.
    let gpu = common::gpu();
    let mut r = with_valid(&gpu, [32, 32, 32], |[i, j, k]| i + j + k == 48);
    let root = std::f32::consts::SQRT_2;
    // how far (u along (1, 1, 0), z) is from the bar of the sheet's voxels of layer `k`
    let from_bar = |u: f32, z: f32, k: f32| {
        let (lo, hi) = ((48.0 - k) / root, (50.0 - k) / root);
        let du = (lo - u).max(u - hi).max(0.0);
        let dz = (k - z).max(z - (k + 1.0)).max(0.0);
        du.hypot(dz)
    };
    for step in STEPS {
        let mut layer = slab_layer(Colormap::Grey, 1.0, VolumeMode::Composite);
        layer.step = step;
        let mut scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
        // sixteen pixels a voxel, 8 voxels around the middle of the grid
        scene.views[0].camera = along(Vec3::new(-1.0, 1.0, 0.0), Vec3::splat(16.0), 8.0);
        let img = pollster::block_on(r.capture(&gpu, &scene, 1, (128, 128)));
        let (mut bleeds, mut drawn) = (Vec::new(), 0);
        for (px, py, p) in img.enumerate_pixels() {
            let u = 32.0 / root + (px as f32 + 0.5 - 64.0) / 16.0;
            let z = 16.0 + (64.0 - (py as f32 + 0.5)) / 16.0;
            let shade = p.0[0].max(p.0[1]).max(p.0[2]);
            let away = (0..32)
                .map(|k| from_bar(u, z, k as f32))
                .fold(f32::INFINITY, f32::min);
            if away > 0.25 && shade > 8 {
                bleeds.push((px, py, shade));
            }
            if away == 0.0 && shade > 64 {
                drawn += 1;
            }
        }
        assert!(
            bleeds.is_empty(),
            "at steps of {step} voxel {} pixels away from the sheet drawn: {:?}",
            bleeds.len(),
            &bleeds[..bleeds.len().min(8)]
        );
        assert!(
            drawn > 1000,
            "at steps of {step} voxel the sheet is drawn: {drawn}"
        );
    }
}

#[test]
fn a_rim_grazed_in_front_of_a_diagonal_wall_does_not_dim_the_wall() {
    // A plate two voxels thick ending at y = 16, and behind it a diagonal wall one voxel thick
    // climbing along x, looked at down z. The rays just inside the plate's rim graze it and
    // then cross the wall, some between two of its voxels: they are covered in full by the
    // wall, as the rays further inside the plate are, and not as far as the rim alone would
    // cover them.
    let gpu = common::gpu();
    let mut r = with_valid(&gpu, [32, 32, 32], |[i, j, k]| {
        (i == k && k < 24) || ((28..30).contains(&k) && j < 16)
    });
    for step in STEPS {
        let mut layer = slab_layer(Colormap::Grey, 1.0, VolumeMode::Composite);
        layer.step = step;
        let scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
        // four pixels a voxel
        let img = pollster::block_on(r.capture(&gpu, &scene, 1, (128, 128)));
        let shade = |px: u32, py: u32| {
            let p = img.get_pixel(px, py).0;
            f32::from(p[0].max(p[1]).max(p[2]))
        };
        let mut dim = Vec::new();
        for px in 8..92 {
            // well inside the plate (y = 14.4)
            let full = shade(px, 70);
            assert!(full > 128.0, "the plate and the wall are drawn: {full}");
            // the two rows inside the rim (y = 15.9 and 15.6)
            for py in [64, 65] {
                if shade(px, py) < 0.9 * full {
                    dim.push((px, py, shade(px, py), full));
                }
            }
        }
        assert!(
            dim.is_empty(),
            "at steps of {step} voxel {} pixels inside the rim dimmed: {:?}",
            dim.len(),
            &dim[..dim.len().min(8)]
        );
    }
}

fn plain(kind: LayerKind) -> Layer {
    Layer {
        id: 10,
        visible: true,
        kind,
    }
}

fn slab_layer(colormap: Colormap, density: f32, mode: VolumeMode) -> VolumeLayer {
    VolumeLayer {
        min_level: 0,
        volume: VOLUME,
        time: 0,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap,
        density,
        opacity: [0.0, 1.0],
        mode,
        step: 0.1,
        clip: None,
    }
}

fn looking_down(layers: Vec<Layer>) -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: down_z(),
            background: [0.0, 0.0, 0.0, 1.0],
            layers: layers.iter().map(|l| l.id).collect(),
            volume_scale: 1.0,
        }],
        layers,
    }
}

#[test]
fn voxel_volume_composites_to_analytic_opacity() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([32, 32, 20], 1, 1.0, Vec3::ZERO);
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &|_| 1.0);
    // white at the top of the range: the pixel is the opacity of 20 voxels at 0.05 each
    let layer = slab_layer(Colormap::Grey, 0.05, VolumeMode::Composite);
    let img = pollster::block_on(r.capture(
        &gpu,
        &looking_down(vec![plain(LayerKind::Volume(layer))]),
        1,
        (32, 32),
    ));
    let alpha = 1.0 - (-0.05f32 * 20.0).exp();
    let want = common::srgb(alpha);
    for (x, y) in [(16, 16), (3, 5), (28, 27)] {
        let got = img.get_pixel(x, y).0[0];
        assert!(
            got.abs_diff(want) <= 1,
            "{got} against {want} at ({x}, {y})"
        );
    }
}

#[test]
fn mip_shows_the_largest_value_on_each_ray() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([32, 32, 20], 1, 1.0, Vec3::ZERO);
    // the largest value of a column is in its middle, 0.8 at most and less towards x = 0
    let f = |[x, _, z]: [u32; 3]| (0.8 - (z as f32 - 10.0).abs() * 0.03) * (0.5 + x as f32 / 62.0);
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &f);
    let layer = slab_layer(Colormap::Viridis, 0.05, VolumeMode::Mip);
    let img = pollster::block_on(r.capture(
        &gpu,
        &looking_down(vec![plain(LayerKind::Volume(layer))]),
        1,
        (32, 32),
    ));
    for x in [2u32, 16, 30] {
        let want = Colormap::Viridis
            .sample(f([x, 0, 10]))
            .map(|c| (c * 255.0).round() as u8);
        let p = img.get_pixel(x, 16).0;
        assert!(
            p.iter().zip(want.iter()).all(|(a, b)| a.abs_diff(*b) <= 3),
            "{p:?} against {want:?} at x {x}"
        );
    }
}

#[test]
fn nan_is_transparent() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([32, 32, 20], 1, 1.0, Vec3::ZERO);
    let f = |[x, _, _]: [u32; 3]| if x < 16 { f32::NAN } else { 1.0 };
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &f);
    let layer = slab_layer(Colormap::Grey, 0.05, VolumeMode::Composite);
    let img = pollster::block_on(r.capture(
        &gpu,
        &looking_down(vec![plain(LayerKind::Volume(layer))]),
        1,
        (32, 32),
    ));
    for y in 0..32 {
        assert_eq!(img.get_pixel(4, y).0, [0, 0, 0, 255], "row {y}");
        assert!(img.get_pixel(28, y).0[0] > 100, "row {y}");
    }
}

#[test]
fn a_clipped_volume_keeps_one_side() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([32, 32, 20], 1, 1.0, Vec3::ZERO);
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &|_| 1.0);
    let mut layer = slab_layer(Colormap::Grey, 0.05, VolumeMode::Composite);
    layer.clip = Some(voxstrata_render::Clip::across(
        voxstrata_render::Axis::X,
        16.0,
        voxstrata_render::Side::Below,
    ));
    let img = pollster::block_on(r.capture(
        &gpu,
        &looking_down(vec![plain(LayerKind::Volume(layer))]),
        1,
        (32, 32),
    ));
    assert!(img.get_pixel(8, 16).0[0] > 100, "the kept side");
    assert_eq!(img.get_pixel(24, 16).0, [0, 0, 0, 255], "the side cut away");
}

#[test]
fn lines_behind_an_opaque_volume_are_hidden() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([32, 32, 20], 1, 1.0, Vec3::ZERO);
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &|_| 1.0);
    // a red box under the volume, seen through it from above
    let lines = Layer {
        id: 20,
        visible: true,
        kind: LayerKind::Box(voxstrata_render::BoxLayer {
            min: Vec3::new(8.0, 8.0, -10.0),
            max: Vec3::new(24.0, 24.0, -9.0),
            color: [1.0, 0.0, 0.0, 1.0],
            fill: Default::default(),
        }),
    };
    let alone =
        pollster::block_on(r.capture(&gpu, &looking_down(vec![lines.clone()]), 1, (32, 32)));
    let red = |img: &image::RgbaImage| {
        img.pixels()
            .filter(|p| p.0[0] > 200 && p.0[1] < 60 && p.0[2] < 60)
            .count()
    };
    assert!(red(&alone) > 20, "the box shows alone");
    let layer = slab_layer(Colormap::Grey, 1.0, VolumeMode::Composite);
    let both = pollster::block_on(r.capture(
        &gpu,
        &looking_down(vec![plain(LayerKind::Volume(layer)), lines]),
        1,
        (32, 32),
    ));
    assert_eq!(red(&both), 0, "the opaque volume hides the box behind it");
}

#[test]
fn a_time_forgotten_is_asked_for_again_and_drawn_without_its_old_bricks() {
    let gpu = common::gpu();
    let mut r = renderer(&gpu);
    let g = grid();
    let scene = scene();
    for key in all_keys(&g, 1) {
        r.upload_brick(&gpu, VOLUME, key, &Brick::new(brick(&g, key)));
        r.upload_brick(
            &gpu,
            VOLUME,
            BrickKey { time: 1, ..key },
            &Brick::new(brick(&g, key)),
        );
    }
    let size = (64, 64);
    let empty = centre(&pollster::block_on(
        renderer(&gpu).capture(&gpu, &scene, 1, size),
    ));
    let before = pollster::block_on(r.capture(&gpu, &scene, 1, size));
    assert_ne!(centre(&before), empty, "the ball is drawn");
    assert!(!r.render_view(&gpu, &scene, 1, size).redrawn);
    // time 0 grew: its bricks go, time 1's stay, and the view is drawn again, empty
    r.forget_time(VOLUME, 0);
    assert_eq!(r.resident_keys(VOLUME, 0), vec![]);
    assert_eq!(r.resident_keys(VOLUME, 1).len(), all_keys(&g, 1).len());
    assert!(r.render_view(&gpu, &scene, 1, size).redrawn);
    let after = pollster::block_on(r.capture(&gpu, &scene, 1, size));
    assert_eq!(centre(&after), empty, "no stand-in from before the refresh");
    r.collect_feedback(&gpu, true);
    let asked = r.volume_requests(&gpu, &scene, 1, size);
    assert!(
        asked.iter().any(|(_, k)| k.time == 0),
        "asked for again: {asked:?}"
    );
}

#[test]
fn a_grid_beyond_the_device_is_refused_with_why() {
    let gpu = common::gpu();
    let limits = voxstrata_render::volume::VolumeLimits::of(&gpu.caps.limits);
    let mut r = Renderer::new(&gpu);
    // the levels of a grid 2^20 bricks long: more than the passes address
    let long = VolumeGrid::new([CORE << 20, 1, 1], 21, 1.0, Vec3::ZERO);
    let refused = long.refusal(&limits).expect("too many levels");
    assert_eq!(
        refused.to_string(),
        "it has 21 levels, and the volume passes address at most 16"
    );
    assert_eq!(r.add_volume(&gpu, VOLUME, long), Err(refused));
    // the page tables of a grid of too many bricks: past what a buffer binds
    let max = limits.max_pages;
    let side = (max as f64).cbrt().ceil() as u32 + 1;
    let wide = VolumeGrid::new([side * CORE; 3], 1, 1.0, Vec3::ZERO);
    let refused = wide.refusal(&limits).expect("too many bricks");
    assert!(
        refused.to_string().starts_with(&format!(
            "its {} bricks need page tables of more than",
            u64::from(side).pow(3)
        )),
        "{refused}"
    );
    assert_eq!(r.add_volume(&gpu, VOLUME, wide), Err(refused));
    // a grid the device holds
    assert_eq!(grid().refusal(&limits), None);
    assert_eq!(r.add_volume(&gpu, VOLUME, grid()), Ok(()));
}

#[test]
fn a_field_missing_outside_a_shape_is_drawn_to_its_edge() {
    // A square turned 30 degrees, of values inside and missing outside (the volume of a mesh,
    // whose voxel centres off the mesh have no value): the volume draws to the square's edges
    // within half a voxel and a quarter, not a voxel in from them, with no hole along its rim.
    let gpu = common::gpu();
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 4 * u64::from(BRICK).pow(3) * 2;
    let mut r = Renderer::with_budgets(&gpu, budgets);
    let g = VolumeGrid::new([32, 32, 8], 1, 1.0, Vec3::ZERO);
    r.add_volume(&gpu, VOLUME, g)
        .expect("a grid the device holds");
    let (sin, cos) = 30f32.to_radians().sin_cos();
    // the distance of `p` (x, y) inside the square's edges (negative outside)
    let inside = |x: f32, y: f32| {
        let (dx, dy) = (x - 16.0, y - 16.0);
        let (u, v) = (cos * dx + sin * dy, -sin * dx + cos * dy);
        9.0 - u.abs().max(v.abs())
    };
    let texels: Vec<f32> = (0..BRICK.pow(3))
        .map(|n| {
            let [i, j] = [n % BRICK, n / BRICK % BRICK].map(|t| (t as f32 - 1.0).clamp(0.0, 31.0));
            if inside(i + 0.5, j + 0.5) >= 0.0 {
                0.5
            } else {
                f32::NAN
            }
        })
        .collect();
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    r.upload_brick(&gpu, VOLUME, key, &Brick::new(texels.clone()));
    let mut layer = slab_layer(Colormap::Viridis, 1.0, VolumeMode::Mip);
    layer.scale = Scale::Linear { lo: 0.0, hi: 1.0 };
    let scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
    // two pixels a voxel
    let img = pollster::block_on(r.capture(&gpu, &scene, 1, (64, 64)));
    let (mut holes, mut bleeds) = (Vec::new(), Vec::new());
    for (px, py, p) in img.enumerate_pixels() {
        let (x, y) = ((px as f32 + 0.5) / 2.0, 32.0 - (py as f32 + 0.5) / 2.0);
        let drawn = p.0[..3].iter().any(|&c| c > 8);
        let d = inside(x, y);
        if d > 0.75 && !drawn {
            holes.push((px, py, d));
        }
        if d < -0.75 && drawn {
            bleeds.push((px, py, d));
        }
    }
    assert!(
        holes.is_empty(),
        "{} pixels inside not drawn: {:?}",
        holes.len(),
        &holes[..holes.len().min(8)]
    );
    assert!(
        bleeds.is_empty(),
        "{} pixels outside drawn: {:?}",
        bleeds.len(),
        &bleeds[..bleeds.len().min(8)]
    );
}

/// The bricks of a burst, made as a loader makes them (their guides with them): of a field with
/// holes (a guide to build for each), at keys of a grid of 4 x 4 x 4 bricks.
fn burst() -> (VolumeGrid, Vec<(BrickKey, Brick)>) {
    let n = 4 * CORE;
    let grid = VolumeGrid::new([n, n, n], 1, 1.0, Vec3::ZERO);
    let holes = |[x, y, z]: [u32; 3]| {
        if (x / 3 + y / 5 + z / 7) % 4 == 0 {
            f32::NAN
        } else {
            (x + y + z) as f32
        }
    };
    let bricks = all_keys(&grid, 0)
        .into_iter()
        .map(|key| (key, Brick::new(common::brick_of(&grid, key, &holes))))
        .collect();
    (grid, bricks)
}

#[test]
fn a_burst_of_64_uploads_costs_the_drawing_thread_no_more_than_its_texels() {
    let gpu = common::gpu();
    let (grid, bricks) = burst();
    assert_eq!(bricks.len(), 64);
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 64 * u64::from(BRICK).pow(3) * 2;
    let mut r = Renderer::with_budgets(&gpu, budgets);
    r.add_volume(&gpu, VOLUME, grid)
        .expect("a grid the device holds");
    // a warm-up: the first write allocates the queue's staging
    let (key, first) = &bricks[0];
    assert!(r.upload_brick(&gpu, VOLUME, *key, first));
    let built = voxstrata_render::volume::guides_built_here();
    let start = std::time::Instant::now();
    for (key, brick) in &bricks[1..] {
        assert!(r.upload_brick(&gpu, VOLUME, *key, brick));
    }
    let per_brick = start.elapsed().as_secs_f64() * 1000.0 / 63.0;
    assert_eq!(
        voxstrata_render::volume::guides_built_here(),
        built,
        "no guide built while uploading"
    );
    assert!(
        bricks
            .iter()
            .all(|(_, b)| matches!(b.guide, voxstrata_render::volume::BrickGuide::Words(_))),
        "every brick of the burst has a guide to build"
    );
    eprintln!("an upload costs the drawing thread {per_brick:.3} ms a brick");
    // no more than before the guides were built at upload (release; a debug build converts the
    // texels several times slower, and its uploads are untimed)
    if !cfg!(debug_assertions) {
        assert!(
            per_brick <= 0.85,
            "an upload costs the drawing thread {per_brick:.3} ms a brick, more than 0.85 ms"
        );
    }
}

#[test]
fn the_density_scales_the_volume_and_values_below_the_ramp_are_clear() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([32, 32, 20], 1, 1.0, Vec3::ZERO);
    // low values on the left, the top of the range on the right
    let f = |[x, _, _]: [u32; 3]| if x < 16 { 0.2 } else { 1.0 };
    let mut r = common::resident(&gpu, VOLUME, grid, 0, &f);
    let mut at = |density: f32| {
        let mut layer = slab_layer(Colormap::Grey, density, VolumeMode::Composite);
        layer.opacity = [0.3, 1.0];
        let scene = looking_down(vec![plain(LayerKind::Volume(layer))]);
        let img = pollster::block_on(r.capture(&gpu, &scene, 1, (32, 32)));
        [img.get_pixel(5, 16).0[0], img.get_pixel(26, 16).0[0]]
    };
    let (thin, thick) = (at(0.02), at(0.1));
    assert_eq!([thin[0], thick[0]], [0, 0], "values below 0.3 are clear");
    for (density, got) in [(0.02f32, thin[1]), (0.1, thick[1])] {
        let want = common::srgb(1.0 - (-density * 20.0).exp());
        assert!(got.abs_diff(want) <= 1, "{got} against {want} at {density}");
    }
}

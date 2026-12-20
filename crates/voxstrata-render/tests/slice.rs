//! Slices through the brick pool: the stored values at level 0, the picture's axes, NaN as the
//! background, the voxels' edges, and the coarser bricks drawn where finer ones are missing.

mod common;

use glam::Vec3;
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};
use voxstrata_render::{
    Axis, Budgets, Camera, Colormap, Layer, LayerKind, RenderScene, Renderer, Scale, SliceLayer,
    View,
};

const VOLUME: u64 = 5;
const BACKGROUND: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The texels of brick `key` of `grid` (core plus apron, x fastest) of the voxel values `f`.
fn brick(grid: &VolumeGrid, key: BrickKey, f: &dyn Fn([u32; 3]) -> f32) -> Vec<f32> {
    let dims = grid.level_dims(key.level.into());
    let mut out = Vec::with_capacity((BRICK * BRICK * BRICK) as usize);
    for k in 0..BRICK {
        for j in 0..BRICK {
            for i in 0..BRICK {
                let v = [i, j, k].map(|t| t as i64 - 1);
                let v = [0, 1, 2].map(|a| {
                    (key.brick[a] as i64 * CORE as i64 + v[a]).clamp(0, dims[a] as i64 - 1) as u32
                });
                out.push(grid.texel(f(v)));
            }
        }
    }
    out
}

/// A renderer holding every brick of `level` of `grid`, of values `f`.
fn renderer(
    gpu: &voxstrata_render::Gpu,
    grid: VolumeGrid,
    level: u8,
    f: &dyn Fn([u32; 3]) -> f32,
) -> Renderer {
    let mut renderer = Renderer::with_budgets(gpu, Budgets::for_caps(&gpu.caps, false));
    renderer.add_volume(gpu, VOLUME, grid);
    let [bx, by, bz] = grid.bricks(level.into());
    for z in 0..bz {
        for y in 0..by {
            for x in 0..bx {
                let key = BrickKey {
                    time: 0,
                    level,
                    brick: [x, y, z],
                };
                assert!(renderer.upload_brick(gpu, VOLUME, key, &brick(&grid, key, f)));
            }
        }
    }
    renderer
}

fn slice(axis: Axis, position: f32, edges: bool) -> SliceLayer {
    SliceLayer {
        volume: VOLUME,
        time: 0,
        axis,
        position,
        level: 0,
        scale: Scale::Linear { lo: 0.0, hi: 1.0 },
        colormap: Colormap::Viridis,
        edges,
        opacity: 1.0,
    }
}

fn scene(camera: Camera, layer: SliceLayer) -> RenderScene {
    RenderScene {
        views: vec![View {
            id: 1,
            camera,
            background: BACKGROUND,
            layers: vec![7],
            volume_scale: 1.0,
        }],
        layers: vec![Layer {
            id: 7,
            visible: true,
            kind: LayerKind::Slice(layer),
        }],
    }
}

/// The colour of value `v` on the viridis map, as the 8-bit sRGB target holds it.
fn colour(v: f32) -> [u8; 3] {
    Colormap::Viridis
        .sample(v)
        .map(|c| (c * 255.0).round() as u8)
}

fn close(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| x.abs_diff(*y) <= tolerance)
}

fn rgb(img: &image::RgbaImage, x: u32, y: u32) -> [u8; 3] {
    let p = img.get_pixel(x, y).0;
    [p[0], p[1], p[2]]
}

#[test]
fn a_voxel_slice_at_level_0_equals_the_stored_values() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([64, 64, 16], 1, 1.0, Vec3::ZERO);
    let f = |[x, y, z]: [u32; 3]| ((x * 7 + y * 13 + z * 5) % 64) as f32 / 63.0;
    let mut renderer = renderer(&gpu, grid, 0, &f);
    // one voxel per pixel: pixel (i, j) is voxel (i, j) of the layer z = 10
    let camera = Camera::slice(Axis::Z, Vec3::new(32.0, 32.0, 10.5), 64.0);
    let img = pollster::block_on(renderer.capture(
        &gpu,
        &scene(camera, slice(Axis::Z, 10.5, false)),
        1,
        (64, 64),
    ));
    let mut bad = Vec::new();
    for j in 0..64 {
        for i in 0..64 {
            let want = colour(f([i, j, 10]));
            let got = rgb(&img, i, j);
            if !close(got, want, 2) {
                bad.push(((i, j), got, want));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} of 4096 pixels differ: {:?}",
        bad.len(),
        &bad[..bad.len().min(5)]
    );
}

/// Values rising 0.3 across the first axis of the picture and 0.7 across the second.
fn ramp(a: u32, na: u32, b: u32, nb: u32) -> f32 {
    0.3 * a as f32 / (na - 1) as f32 + 0.7 * b as f32 / (nb - 1) as f32
}

#[test]
fn a_z_slice_is_drawn_with_y_down() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([30, 20, 10], 1, 1.0, Vec3::ZERO);
    let f = |[x, y, _]: [u32; 3]| ramp(x, 30, y, 20);
    let mut renderer = renderer(&gpu, grid, 0, &f);
    let camera = Camera::slice(Axis::Z, Vec3::new(15.0, 10.0, 4.5), 20.0);
    let img = pollster::block_on(renderer.capture(
        &gpu,
        &scene(camera, slice(Axis::Z, 4.5, false)),
        1,
        (90, 60),
    ));
    // x to the right, y downwards: the top left is voxel (0, 0), the bottom left (0, 19)
    assert!(close(rgb(&img, 1, 1), colour(0.0), 2));
    assert!(close(rgb(&img, 88, 1), colour(0.3), 2));
    assert!(close(rgb(&img, 1, 58), colour(0.7), 2));
    assert!(close(rgb(&img, 88, 58), colour(1.0), 2));
    common::assert_golden(&gpu, "slice_z", &img, 2, 0.0);
}

#[test]
fn across_x_or_y_z_points_up() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([30, 20, 10], 1, 1.0, Vec3::ZERO);
    // across x: y to the right, z upwards
    let f = |[_, y, z]: [u32; 3]| ramp(y, 20, z, 10);
    let mut r = renderer(&gpu, grid, 0, &f);
    let camera = Camera::slice(Axis::X, Vec3::new(14.5, 10.0, 5.0), 10.0);
    let img = pollster::block_on(r.capture(
        &gpu,
        &scene(camera, slice(Axis::X, 14.5, false)),
        1,
        (80, 40),
    ));
    assert!(close(rgb(&img, 1, 38), colour(0.0), 2), "bottom left");
    assert!(close(rgb(&img, 78, 38), colour(0.3), 2), "bottom right");
    assert!(close(rgb(&img, 1, 1), colour(0.7), 2), "top left");
    common::assert_golden(&gpu, "slice_x", &img, 2, 0.0);
    // across y: x to the right, z upwards
    let f = |[x, _, z]: [u32; 3]| ramp(x, 30, z, 10);
    let mut r = renderer(&gpu, grid, 0, &f);
    let camera = Camera::slice(Axis::Y, Vec3::new(15.0, 9.5, 5.0), 10.0);
    let img = pollster::block_on(r.capture(
        &gpu,
        &scene(camera, slice(Axis::Y, 9.5, false)),
        1,
        (120, 40),
    ));
    assert!(close(rgb(&img, 1, 38), colour(0.0), 2), "bottom left");
    assert!(close(rgb(&img, 118, 38), colour(0.3), 2), "bottom right");
    assert!(close(rgb(&img, 1, 1), colour(0.7), 2), "top left");
    common::assert_golden(&gpu, "slice_y", &img, 2, 0.0);
}

#[test]
fn nan_draws_as_background() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([20, 20, 4], 1, 1.0, Vec3::ZERO);
    // a lumen: no value in the left half
    let f = |[x, _, _]: [u32; 3]| if x < 10 { f32::NAN } else { 0.5 };
    let mut renderer = renderer(&gpu, grid, 0, &f);
    let camera = Camera::slice(Axis::Z, Vec3::new(10.0, 10.0, 1.5), 20.0);
    let img = pollster::block_on(renderer.capture(
        &gpu,
        &scene(camera, slice(Axis::Z, 1.5, true)),
        1,
        (40, 40),
    ));
    for j in 0..40 {
        // the lumen is the background, its edges too (nothing is drawn where nothing is)
        assert_eq!(rgb(&img, 5, j), [0, 0, 0], "row {j}");
        assert!(close(rgb(&img, 31, j), colour(0.5), 2), "row {j}");
    }
}

#[test]
fn voxel_edges_are_hidden_below_4_px() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([8, 8, 2], 1, 1.0, Vec3::ZERO);
    let f = |[x, y, _]: [u32; 3]| (x + y) as f32 / 14.0;
    let mut renderer = renderer(&gpu, grid, 0, &f);
    let camera = Camera::slice(Axis::Z, Vec3::new(4.0, 4.0, 0.5), 8.0);
    let at = |r: &mut Renderer, px: u32| {
        pollster::block_on(r.capture(
            &gpu,
            &scene(camera, slice(Axis::Z, 0.5, true)),
            1,
            (8 * px, 8 * px),
        ))
    };
    // 3 px a voxel: no edges, every pixel its voxel's colour
    let small = at(&mut renderer, 3);
    for j in 0..24 {
        for i in 0..24 {
            assert!(close(rgb(&small, i, j), colour(f([i / 3, j / 3, 0])), 2));
        }
    }
    common::assert_golden(&gpu, "slice_edges_3px", &small, 2, 0.0);
    // 5 px a voxel: the pixels at the voxels' borders are darker, the middle ones are not
    let large = at(&mut renderer, 5);
    let middle = rgb(&large, 12, 12);
    let border = rgb(&large, 15, 12);
    assert!(close(middle, colour(f([2, 2, 0])), 2));
    assert!(
        border
            .iter()
            .zip(colour(f([3, 2, 0])).iter())
            .all(|(b, c)| b < c),
        "{border:?}"
    );
    common::assert_golden(&gpu, "slice_edges_5px", &large, 2, 0.0);
}

#[test]
fn a_slice_draws_coarser_bricks_where_finer_ones_are_missing_and_says_which() {
    let gpu = common::gpu();
    let grid = VolumeGrid::new([100, 100, 8], 2, 1.0, Vec3::ZERO);
    let f = |[x, _, _]: [u32; 3]| x as f32 / 99.0;
    // level 1 whole, level 0 only its first brick
    let mut renderer = renderer(&gpu, grid, 1, &|[x, y, z]| f([2 * x, 2 * y, 2 * z]));
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    assert!(renderer.upload_brick(&gpu, VOLUME, key, &brick(&grid, key, &f)));
    let camera = Camera::slice(Axis::Z, Vec3::new(50.0, 50.0, 2.5), 100.0);
    let s = scene(camera, slice(Axis::Z, 2.5, false));
    let drawn = renderer.render_view(&gpu, &s, 1, (100, 100));
    assert_eq!(drawn.levels, vec![(7, 1)], "the coarsest level drawn");
    assert!(!drawn.missing);
    let img = pollster::block_on(renderer.capture(&gpu, &s, 1, (100, 100)));
    // the first brick at level 0, the rest at level 1 (two voxels a value)
    assert!(close(rgb(&img, 61, 10), colour(f([61, 10, 2])), 2));
    assert!(close(rgb(&img, 63, 10), colour(f([62, 10, 2])), 2));
    // without any brick of a part: drawn, and said to be missing
    let mut empty = Renderer::with_budgets(&gpu, Budgets::for_caps(&gpu.caps, false));
    empty.add_volume(&gpu, VOLUME, grid);
    let drawn = empty.render_view(&gpu, &s, 1, (100, 100));
    assert!(drawn.missing);
}

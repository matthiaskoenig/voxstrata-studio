//! Volume rendering from bricks in the atlas: fallbacks to coarser levels, ray-guided requests,
//! redraws when bricks arrive.

mod common;

use glam::Vec3;
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};
use voxstrata_render::{
    Budgets, Camera, Colormap, Layer, LayerKind, RenderScene, Renderer, View, VolumeLayer,
};

const VOLUME: u64 = 3;

/// A ball of radius 50 in a 120^3 grid of unit voxels centred at the origin, two levels.
fn grid() -> VolumeGrid {
    VolumeGrid {
        dims: [120, 120, 120],
        levels: 2,
        voxel_size: 1.0,
        origin: Vec3::splat(-60.0),
    }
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
        views: vec![View {
            id: 1,
            camera: Camera::orbit(Vec3::ZERO, 220.0, 0.7, 0.4),
            background: [0.0, 0.0, 0.0, 1.0],
            layers: vec![10],
        }],
        layers: vec![Layer {
            id: 10,
            visible: true,
            kind: LayerKind::Volume(VolumeLayer {
                volume: VOLUME,
                time: 0,
                range: [0.0, 1.0],
                colormap: Colormap::Viridis,
                density: 0.08,
                opacity: [0.05, 1.0],
            }),
        }],
    }
}

fn renderer(gpu: &voxstrata_render::Gpu) -> Renderer {
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 16 * u64::from(BRICK).pow(3) * 2; // 16 slots
    let mut r = Renderer::with_budgets(gpu, budgets);
    r.add_volume(gpu, VOLUME, grid());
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
            r.upload_brick(&gpu, VOLUME, key, &brick(&g, key));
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
    common::assert_golden(&gpu, "volume_ball", &img, 3, 0.01);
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
        r.upload_brick(&gpu, VOLUME, *key, &brick(&g, *key));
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
        r.upload_brick(&gpu, VOLUME, *key, &brick(&g, *key));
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
    r.upload_brick(&gpu, VOLUME, key, &brick(&g, key));
    assert!(r.render_view(&gpu, &scene, 1, (32, 32)).redrawn);
}

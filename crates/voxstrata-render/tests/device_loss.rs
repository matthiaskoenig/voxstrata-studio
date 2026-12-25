//! A lost device: the renderer comes back on a new one with the same picture, once the bricks
//! it held are uploaded again.

mod common;

use glam::Vec3;
use voxstrata_render::volume::{Brick, VolumeGrid};
use voxstrata_render::{
    Budgets, Camera, Colormap, Layer, LayerKind, RenderScene, Scale, View, VolumeLayer, VolumeMode,
};

const VOLUME: u64 = 3;

fn grid() -> VolumeGrid {
    VolumeGrid::new([48, 40, 36], 1, 1.0, Vec3::new(-24.0, -20.0, -18.0))
}

fn ball(v: [u32; 3]) -> f32 {
    let p = Vec3::new(v[0] as f32 - 24.0, v[1] as f32 - 20.0, v[2] as f32 - 18.0);
    (1.0 - p.length() / 18.0).max(0.0)
}

fn scene() -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: Camera::orbit(Vec3::ZERO, 110.0, 0.7, 0.4),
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
                density: 0.2,
                opacity: [0.05, 1.0],
                mode: VolumeMode::Composite,
                step: 0.5,
                clip: None,
            }),
        }],
    }
}

#[test]
fn a_lost_device_comes_back_with_the_same_picture() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, VOLUME, grid(), 0, &ball);
    let budgets: Budgets = r.budgets();
    let before = pollster::block_on(r.capture(&gpu, &scene(), 1, (96, 96)));
    assert!(before.pixels().any(|p| p.0[1] > 40), "the ball is drawn");
    gpu.device.destroy();
    let gpu = common::gpu();
    // what the renderer held is asked for again: every brick it had
    let again = r.recover(&gpu);
    assert_eq!(r.budgets(), budgets);
    let [bx, by, bz] = grid().bricks(0);
    assert_eq!(again.len() as u32, bx * by * bz);
    for (volume, key) in again {
        assert_eq!(volume, VOLUME);
        assert!(r.upload_brick(
            &gpu,
            volume,
            key,
            &Brick::new(common::brick_of(&grid(), key, &ball))
        ));
    }
    let after = pollster::block_on(r.capture(&gpu, &scene(), 1, (96, 96)));
    assert_eq!(before.dimensions(), after.dimensions());
    let worst = before
        .pixels()
        .zip(after.pixels())
        .flat_map(|(a, b)| (0..4).map(move |c| a.0[c].abs_diff(b.0[c])))
        .max()
        .unwrap_or(0);
    assert!(worst <= 1, "the pictures differ by up to {worst}");
}

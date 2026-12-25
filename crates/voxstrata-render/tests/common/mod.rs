//! Shared helpers of the renderer's GPU tests: a headless GPU and golden-image comparison.
#![allow(dead_code)]

use std::path::PathBuf;

use voxstrata_render::Gpu;

/// A headless GPU for a test: `WGPU_ADAPTER_NAME` picks the adapter (CI and the golden images
/// use lavapipe, `WGPU_ADAPTER_NAME=llvmpipe`).
pub fn gpu() -> Gpu {
    pollster::block_on(Gpu::headless()).expect("a GPU adapter (install lavapipe for CI)")
}

/// What the golden-image tests do, from `VOXSTRATA_GOLDEN`: `compare` (default; only on a
/// software adapter, where the images were made), `update` (write the images), `skip`.
fn mode() -> String {
    std::env::var("VOXSTRATA_GOLDEN").unwrap_or_else(|_| "compare".into())
}

/// By how much a channel may differ, of 255.
const LEVELS: u8 = 3;
/// How many pixels may differ by more: a few on an edge fall to the other side with another
/// rasterizer. A share of the picture would let an outline change.
const PIXELS: usize = 12;

/// Compare `image` with `tests/golden/<name>.png`: at most [`PIXELS`] may differ by more than
/// [`LEVELS`] in a channel. Writes `<name>.new.png` next to it when they differ.
pub fn assert_golden(gpu: &Gpu, name: &str, image: &image::RgbaImage) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    match mode().as_str() {
        "skip" => return,
        "update" => {
            image.save(&path).expect("golden image written");
            return;
        }
        _ => {}
    }
    if !gpu.caps.is_software() {
        eprintln!(
            "golden {name}: not compared on {} (images are made on lavapipe)",
            gpu.caps.adapter_name
        );
        return;
    }
    let golden = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .to_rgba8();
    assert_eq!(
        golden.dimensions(),
        image.dimensions(),
        "golden {name}: size"
    );
    let bad = golden
        .pixels()
        .zip(image.pixels())
        .filter(|(a, b)| {
            a.0.iter()
                .zip(b.0.iter())
                .any(|(x, y)| x.abs_diff(*y) > LEVELS)
        })
        .count();
    if bad > PIXELS {
        let new = path.with_extension("new.png");
        image.save(&new).expect("new image written");
        panic!(
            "golden {name}: {bad} pixels differ (allowed {PIXELS}); see {}",
            new.display()
        );
    }
}

use voxstrata_render::volume::{BRICK, Brick, BrickKey, CORE, VolumeGrid};
use voxstrata_render::{Budgets, Renderer};

/// The texels of brick `key` of `grid` (core plus apron, x fastest) of the voxel values `f`.
pub fn brick_of(grid: &VolumeGrid, key: BrickKey, f: &dyn Fn([u32; 3]) -> f32) -> Vec<f32> {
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

/// A renderer holding every brick of `level` of `grid` as volume `volume`, of values `f`.
pub fn resident(
    gpu: &Gpu,
    volume: u64,
    grid: VolumeGrid,
    level: u8,
    f: &dyn Fn([u32; 3]) -> f32,
) -> Renderer {
    let mut renderer = Renderer::with_budgets(gpu, Budgets::for_caps(&gpu.caps, false));
    renderer
        .add_volume(gpu, volume, grid)
        .expect("a grid the device holds");
    let [bx, by, bz] = grid.bricks(level.into());
    for z in 0..bz {
        for y in 0..by {
            for x in 0..bx {
                let key = BrickKey {
                    time: 0,
                    level,
                    brick: [x, y, z],
                };
                assert!(renderer.upload_brick(
                    gpu,
                    volume,
                    key,
                    &Brick::new(brick_of(&grid, key, f))
                ));
            }
        }
    }
    renderer
}

/// The linear value of an 8-bit sRGB channel.
pub fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The 8-bit sRGB channel of a linear value.
pub fn srgb(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

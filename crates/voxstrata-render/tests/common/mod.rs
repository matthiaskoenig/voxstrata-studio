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

/// Compare `image` with `tests/golden/<name>.png`: at most `max_bad` of the pixels may differ by
/// more than `tolerance` in a channel. Writes `<name>.new.png` next to it when they differ.
pub fn assert_golden(gpu: &Gpu, name: &str, image: &image::RgbaImage, tolerance: u8, max_bad: f64) {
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
                .any(|(x, y)| x.abs_diff(*y) > tolerance)
        })
        .count();
    let fraction = bad as f64 / (image.width() * image.height()) as f64;
    if fraction > max_bad {
        let new = path.with_extension("new.png");
        image.save(&new).expect("new image written");
        panic!(
            "golden {name}: {:.3}% of the pixels differ (allowed {:.3}%); see {}",
            fraction * 100.0,
            max_bad * 100.0,
            new.display()
        );
    }
}

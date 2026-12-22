//! The volume of a mesh measured headless: a variable of a result/4 store resampled into the
//! bricks of its grid ([`voxstrata_studio::mesh_bricks`]) and drawn by the volume pass.
//!
//! `mesh_volume <result.zarr> [<variable>] [--png <file>] [--step <voxels>]` (the store's first
//! field by default, rays stepping half a voxel as Studio's do by default) prints:
//! - the grid (voxels of the median edge, levels, bricks) and the time to open the store;
//! - the time to make the mesh's copy for the kernels and the locator of its cells (once);
//! - the time to resample each level's bricks, and per brick, at the last time written;
//! - the time from nothing to the first picture of the volume (the bricks its rays ask for
//!   made here, one after another);
//! - the frame time orbiting at 2560 x 1440, at full and at half resolution (what the window
//!   draws while the camera moves), GPU work included;
//! - the bytes the atlas holds of the volume.
//!
//! Run on a chosen adapter with `WGPU_ADAPTER_NAME` (e.g. llvmpipe). With `--png <file>` it
//! saves the last frame to look at.

use std::sync::Arc;
use std::time::{Duration, Instant};

use voxstrata_data::mesh::MeshSource;
use voxstrata_data::volume::BrickSource;
use voxstrata_io::result4::Result4Store;
use voxstrata_io::zarr3::FsStore;
use voxstrata_render::volume::{BRICK, BrickKey};
use voxstrata_render::{
    Camera, Colormap, Gpu, Layer, LayerKind, RenderScene, Renderer, Scale, View, VolumeLayer,
    VolumeMode,
};
use voxstrata_studio::mesh_bricks::{MeshBricks, MeshVolume, Resampler};

const SIZE: (u32, u32) = (2560, 1440);
const FRAMES: u32 = 120;
const VOLUME: u64 = 1;

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn scene(bricks: &MeshBricks, yaw: f32, time: u32, volume_scale: f32, step: f32) -> RenderScene {
    let (lo, hi) = bricks.grid().bounds();
    let centre = (lo + hi) * 0.5;
    let radius = (hi - lo).length() * 0.5;
    let [vlo, vhi] = bricks.value_range();
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: Camera::orbit(centre, radius * 2.2, yaw, 0.45),
            background: [0.008, 0.009, 0.011, 1.0],
            layers: vec![1],
            volume_scale,
        }],
        layers: vec![Layer {
            id: 1,
            visible: true,
            kind: LayerKind::Volume(VolumeLayer {
                min_level: 0,
                volume: VOLUME,
                time,
                scale: Scale::Linear { lo: vlo, hi: vhi },
                colormap: Colormap::Viridis,
                density: voxstrata_doc::present::volume_density(&bricks.grid()),
                opacity: [0.04, 0.9],
                mode: VolumeMode::Composite,
                step,
                clip: None,
            }),
        }],
    }
}

fn wait(gpu: &Gpu) {
    let _ = gpu.device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
}

fn main() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let png = args
        .iter()
        .position(|a| a == "--png")
        .and_then(|i| args.drain(i..(i + 2).min(args.len())).nth(1));
    let step = match args.iter().position(|a| a == "--step") {
        Some(i) => args
            .drain(i..(i + 2).min(args.len()))
            .nth(1)
            .and_then(|v| v.parse().ok())
            .ok_or("--step takes the rays' step in voxels")?,
        None => 0.5,
    };
    let Some(path) = args.first().cloned() else {
        println!("skipped: no store given");
        return Ok(());
    };
    if !std::path::Path::new(&path).exists() {
        println!("skipped: no store at {path}");
        return Ok(());
    }
    let start = Instant::now();
    let store = pollster::block_on(Result4Store::open(Arc::new(FsStore::new(&path))))
        .map_err(|e| e.to_string())?;
    let source: Arc<dyn MeshSource> = Arc::new(store);
    let opened = start.elapsed();
    let var = match args.get(1) {
        Some(name) => source
            .variables()
            .into_iter()
            .find(|v| v.name == *name)
            .ok_or(format!("no variable {name}"))?,
        None => source
            .variables()
            .into_iter()
            .find(|v| v.timed())
            .ok_or("no field")?,
    };
    let volume = MeshVolume::new(source.clone());
    let bricks = MeshBricks::new(source.clone(), &var, Resampler::Here(volume.clone()))
        .ok_or("a mesh of triangles has no volume")?;
    let grid = bricks.grid();
    let summary = source.summary();
    println!(
        "{path} {} | {} cells, median edge {:.2} um | grid {:?}, {} levels, bricks {:?} | opened in {:.0} ms",
        var.name,
        summary.cells,
        summary.edge,
        grid.dims,
        grid.levels,
        (0..grid.levels).map(|l| grid.bricks(l)).collect::<Vec<_>>(),
        ms(opened),
    );
    let t = Instant::now();
    let _ = volume.maker();
    let maker = t.elapsed();
    let time = bricks.written().saturating_sub(1);
    // the locator and the values are made by the first brick
    let first = BrickKey {
        time,
        level: (grid.levels - 1) as u8,
        brick: [0; 3],
    };
    let t = Instant::now();
    bricks.brick(first).map_err(|e| e.to_string())?;
    println!(
        "mesh copy {:.0} ms | first brick (locator, values) {:.0} ms",
        ms(maker),
        ms(t.elapsed())
    );
    for level in 0..grid.levels {
        let [bx, by, bz] = grid.bricks(level);
        let t = Instant::now();
        let mut n = 0;
        for k in 0..bz {
            for j in 0..by {
                for i in 0..bx {
                    let key = BrickKey {
                        time,
                        level: level as u8,
                        brick: [i, j, k],
                    };
                    bricks.brick(key).map_err(|e| e.to_string())?;
                    n += 1;
                }
            }
        }
        let took = t.elapsed();
        println!(
            "level {level}: {n} bricks in {:.0} ms ({:.1} ms per brick)",
            ms(took),
            ms(took) / f64::from(n)
        );
    }

    // from nothing to the first picture: a fresh volume, the bricks its rays ask for made here
    let fresh = MeshVolume::new(source.clone());
    let bricks = MeshBricks::new(source, &var, Resampler::Here(fresh)).ok_or("no volume")?;
    let gpu = pollster::block_on(Gpu::headless()).map_err(|e| e.to_string())?;
    let mut renderer = Renderer::new(&gpu);
    let start = Instant::now();
    renderer
        .add_volume(
            &gpu,
            VOLUME,
            bricks.grid().with_values(bricks.value_range()),
        )
        .map_err(|e| e.to_string())?;
    let s = scene(&bricks, 0.6, time, 1.0, step);
    let mut first_picture = None;
    let mut loaded = 0;
    for _ in 0..64 {
        renderer.render_view(&gpu, &s, 1, SIZE);
        wait(&gpu);
        renderer.collect_feedback(&gpu, true);
        if loaded > 0 && first_picture.is_none() {
            first_picture = Some(start.elapsed());
        }
        let requests = renderer.volume_requests(&gpu, &s, 1, SIZE);
        if requests.is_empty() {
            break;
        }
        for (_, key) in &requests {
            let brick = voxstrata_render::volume::Brick::new(
                bricks.brick(*key).map_err(|e| e.to_string())?,
            );
            renderer.upload_brick(&gpu, VOLUME, *key, &brick);
            loaded += 1;
        }
    }
    println!(
        "{:?} {} | first picture {:.0} ms | all {loaded} bricks the view asks for in {:.0} ms | atlas {} bricks held, {:.1} MiB",
        gpu.caps.class,
        gpu.caps.adapter_name,
        ms(first_picture.unwrap_or_default()),
        ms(start.elapsed()),
        loaded,
        (loaded as f64) * f64::from(BRICK).powi(3) * 2.0 / f64::from(1 << 20),
    );
    for volume_scale in [1.0, 0.5] {
        let mut times: Vec<f64> = (0..FRAMES)
            .map(|i| {
                let s = scene(&bricks, 0.6 + i as f32 * 0.02, time, volume_scale, step);
                let t = Instant::now();
                renderer.render_view(&gpu, &s, 1, SIZE);
                wait(&gpu);
                ms(t.elapsed())
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        println!(
            "orbit at {} x {}, volume scale {volume_scale}: median {:.1} ms, mean {mean:.1} ms, p95 {:.1} ms",
            SIZE.0,
            SIZE.1,
            times[times.len() / 2],
            times[times.len() * 95 / 100],
        );
    }
    if let Some(png) = png {
        let img = pollster::block_on(renderer.capture(&gpu, &s, 1, SIZE));
        img.save(&png).map_err(|e| e.to_string())?;
    }
    Ok(())
}

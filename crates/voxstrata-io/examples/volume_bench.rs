//! Measure brick-pool volume rendering headless: the time to the first picture and to the full
//! picture, then the frame time while orbiting and while playing the time course.
//!
//! ```text
//! cargo run --release -p voxstrata-io --example volume_bench -- synthetic [options]
//! cargo run --release -p voxstrata-io --example volume_bench -- <result.zarr> <field> [options]
//!   --size WxH      view size (default 2560x1440)
//!   --frames N      frames per measured phase (default 120)
//!   --time T        the output time shown first (default 0)
//!   --out DIR       where the pictures go (default: none)
//! ```
//! Run on a chosen adapter with `WGPU_ADAPTER_NAME` (e.g. llvmpipe).

use std::time::{Duration, Instant};

use rayon::prelude::*;
use std::sync::Arc;

use voxstrata_data::volume::{BrickSource, Synthetic};
use voxstrata_io::result5::ResultStore;
use voxstrata_io::zarr3::FsStore;
use voxstrata_render::volume::{BRICK, Brick, BrickKey};
use voxstrata_render::{
    Camera, Colormap, Gpu, Layer, LayerKind, RenderScene, Renderer, Scale, View, VolumeLayer,
    VolumeMode,
};

const VOLUME: u64 = 1;

struct Options {
    source: Arc<dyn BrickSource>,
    label: String,
    size: (u32, u32),
    frames: u32,
    time: u32,
    out: Option<std::path::PathBuf>,
}

fn options() -> Options {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .map(|i| args[i + 1].clone())
    };
    let (source, label): (Arc<dyn BrickSource>, String) = match args.first().map(String::as_str) {
        Some("synthetic") | None => (
            Arc::new(Synthetic::new(1170, 6, 50)),
            "synthetic 1170^3".into(),
        ),
        Some(path) => {
            let field = args.get(1).expect("a field name after the store");
            let store = pollster::block_on(ResultStore::open(Arc::new(FsStore::new(path))))
                .expect("the store opens");
            let f = pollster::block_on(store.field(field)).expect("the field opens");
            (f, format!("{path} {field}"))
        }
    };
    let size = flag("--size").map_or((2560, 1440), |s| {
        let (w, h) = s.split_once('x').expect("--size WxH");
        (w.parse().expect("a width"), h.parse().expect("a height"))
    });
    Options {
        source,
        label,
        size,
        frames: flag("--frames").map_or(120, |f| f.parse().expect("a frame count")),
        time: flag("--time").map_or(0, |t| t.parse().expect("a time index")),
        out: flag("--out").map(Into::into),
    }
}

fn scene(source: &dyn BrickSource, yaw: f32, time: u32, volume_scale: f32) -> RenderScene {
    let (lo, hi) = source.grid().bounds();
    let centre = (lo + hi) * 0.5;
    let radius = (hi - lo).length() * 0.5;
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
                scale: {
                    let [lo, hi] = source.value_range();
                    Scale::Linear { lo, hi }
                },
                colormap: Colormap::Viridis,
                density: 0.02,
                opacity: [0.04, 0.9],
                mode: VolumeMode::Composite,
                step: 0.5,
                clip: None,
            }),
        }],
    }
}

/// Fetch `keys` in parallel and upload them; returns the fetch time.
fn load(
    gpu: &Gpu,
    renderer: &mut Renderer,
    source: &dyn BrickSource,
    keys: &[(u64, BrickKey)],
) -> Duration {
    let start = Instant::now();
    let bricks: Vec<(BrickKey, Brick)> = keys
        .par_iter()
        .map(|(_, key)| {
            (
                *key,
                Brick::new(source.brick(*key).expect("the brick reads")),
            )
        })
        .collect();
    let fetched = start.elapsed();
    for (key, brick) in &bricks {
        renderer.upload_brick(gpu, VOLUME, *key, brick);
    }
    fetched
}

fn wait(gpu: &Gpu) {
    let _ = gpu.device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
}

fn stats(label: &str, frames: &[Duration]) {
    let mut ms: Vec<f64> = frames.iter().map(|d| d.as_secs_f64() * 1e3).collect();
    ms.sort_by(f64::total_cmp);
    let mean = ms.iter().sum::<f64>() / ms.len().max(1) as f64;
    let p95 = ms[((ms.len() as f64 * 0.95) as usize).min(ms.len() - 1)];
    println!(
        "{label}: mean {mean:.1} ms ({:.0} fps), p95 {p95:.1} ms",
        1e3 / mean
    );
}

fn save(renderer: &mut Renderer, gpu: &Gpu, o: &Options, scene: &RenderScene, name: &str) {
    if let Some(dir) = &o.out {
        std::fs::create_dir_all(dir).expect("the output directory");
        let img = pollster::block_on(renderer.capture(gpu, scene, 1, o.size));
        img.save(dir.join(name)).expect("the picture saves");
    }
}

fn main() {
    let o = options();
    let gpu = pollster::block_on(Gpu::headless()).expect("a GPU");
    let mut renderer = Renderer::new(&gpu);
    let grid = o.source.grid().with_values(o.source.value_range());
    renderer
        .add_volume(&gpu, VOLUME, grid)
        .expect("a grid the device holds");
    let voxels: u64 = grid.dims.iter().map(|&d| u64::from(d)).product();
    let b = renderer.budgets();
    println!(
        "{} | {:?} {} | {} x {} | {:.2e} voxels, {} levels | atlas {} bricks ({} MiB), upload {} MiB/frame",
        o.label,
        gpu.caps.class,
        gpu.caps.adapter_name,
        o.size.0,
        o.size.1,
        voxels as f64,
        grid.levels,
        renderer.atlas_slots(),
        (u64::from(renderer.atlas_slots()) * u64::from(BRICK).pow(3) * 2) >> 20,
        b.upload_bytes_per_frame >> 20,
    );

    // 1. from nothing to the first and to the full picture
    let start = Instant::now();
    let mut first_picture = None;
    let mut fetch = Duration::ZERO;
    let mut loaded = 0;
    let mut frames = 0;
    let scene0 = scene(o.source.as_ref(), 0.6, o.time, 1.0);
    loop {
        let rendered = renderer.render_view(&gpu, &scene0, 1, o.size);
        renderer.collect_feedback(&gpu, true);
        frames += 1;
        if loaded > 0 && first_picture.is_none() && rendered.redrawn {
            first_picture = Some(start.elapsed());
        }
        let requests = renderer.volume_requests(&gpu, &scene0, 1, o.size);
        if requests.is_empty() || frames > 400 {
            break;
        }
        fetch += load(&gpu, &mut renderer, o.source.as_ref(), &requests);
        loaded += requests.len();
    }
    let full = start.elapsed();
    println!(
        "first picture {:.0} ms | full picture {:.0} ms in {frames} frames, {loaded} bricks ({:.0} ms fetching)",
        first_picture.unwrap_or_default().as_secs_f64() * 1e3,
        full.as_secs_f64() * 1e3,
        fetch.as_secs_f64() * 1e3,
    );
    save(&mut renderer, &gpu, &o, &scene0, "full.png");

    // 2. orbiting: every frame redraws; missing bricks stream in between frames; the volume at
    // full and at half resolution (what a host draws while the camera moves)
    for volume_scale in [1.0, 0.5] {
        let mut times = Vec::new();
        let mut fetch = Duration::ZERO;
        for i in 0..o.frames {
            let s = scene(
                o.source.as_ref(),
                0.6 + i as f32 * 0.02,
                o.time,
                volume_scale,
            );
            let t = Instant::now();
            renderer.render_view(&gpu, &s, 1, o.size);
            wait(&gpu);
            times.push(t.elapsed());
            renderer.collect_feedback(&gpu, false);
            let requests = renderer.volume_requests(&gpu, &s, 1, o.size);
            fetch += load(&gpu, &mut renderer, o.source.as_ref(), &requests);
        }
        stats(&format!("orbit at volume scale {volume_scale}"), &times);
        println!(
            "  fetching between frames {:.0} ms",
            fetch.as_secs_f64() * 1e3
        );
    }

    // 3. playing the time course at half resolution: a new time every frame
    let mut times = Vec::new();
    let mut fetch = Duration::ZERO;
    let mut bricks = 0;
    let steps = o
        .frames
        .min(o.source.times().saturating_sub(o.time + 1))
        .max(1);
    for i in 0..steps {
        let s = scene(
            o.source.as_ref(),
            0.6,
            (o.time + 1 + i).min(o.source.times() - 1),
            0.5,
        );
        let requests = renderer.volume_requests(&gpu, &s, 1, o.size);
        bricks += requests.len();
        fetch += load(&gpu, &mut renderer, o.source.as_ref(), &requests);
        let t = Instant::now();
        renderer.render_view(&gpu, &s, 1, o.size);
        wait(&gpu);
        times.push(t.elapsed());
        renderer.collect_feedback(&gpu, false);
    }
    stats("play at volume scale 0.5", &times);
    println!(
        "  {steps} times, {bricks} bricks fetched ({:.1} ms per time)",
        fetch.as_secs_f64() * 1e3 / f64::from(steps)
    );
    let last = scene(
        o.source.as_ref(),
        0.6,
        (o.time + steps).min(o.source.times() - 1),
        1.0,
    );
    save(&mut renderer, &gpu, &o, &last, "played.png");
}

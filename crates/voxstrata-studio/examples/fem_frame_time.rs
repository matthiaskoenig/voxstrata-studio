//! The frame time of a FEM surface: the boundary of a result/4 store's mesh (with its walls
//! hidden), lit, with its feature edges, drawn at 2560 x 1440 while the camera turns; and the
//! host's work laying a surface out for the GPU.
//!
//! `fem_frame_time [<result.zarr>] [--png <file>] [--copies <k>,...]` takes the store from its
//! argument or from `VOXSTRATA_FEM_STORE` (and does nothing without one). It prints:
//! - the time and the peak of the process's resident memory above its level before (Linux)
//!   of `Renderer::add_fem` laying the boundary out, `k` copies of it side by side for each
//!   `k` of `--copies` (1 alone by default), on a budget which then refuses it, so no GPU
//!   memory is counted;
//! - the adapter, the surface's triangles and the least, tenth-percentile, median and mean
//!   time per frame, GPU work included (the GPU's clocks make the median vary between runs;
//!   the least and the tenth percentile hold).
//!
//! With `--png <file>` it saves the last frame to look at.

use std::sync::Arc;
use std::time::Instant;

use glam::Vec3;
use voxstrata_data::mesh::MeshSource;
use voxstrata_io::result4::Result4Store;
use voxstrata_io::zarr3::FsStore;
use voxstrata_render::{
    Budgets, Camera, Colormap, EdgeStyle, FemGeometry, FemLayer, FemValues, Gpu, Layer, LayerKind,
    RenderScene, Renderer, Scale, View,
};

const SIZE: (u32, u32) = (2560, 1440);
const FRAMES: usize = 300;

fn main() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut option = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.drain(i..(i + 2).min(args.len())).nth(1))
    };
    let png = option("--png");
    let copies: Vec<usize> = match option("--copies") {
        Some(list) => list
            .split(',')
            .map(|k| k.parse().map_err(|e| format!("--copies {k}: {e}")))
            .collect::<Result<_, _>>()?,
        None => vec![1],
    };
    let Some(path) = args
        .first()
        .cloned()
        .or_else(|| std::env::var("VOXSTRATA_FEM_STORE").ok())
    else {
        println!("skipped: no store given (an argument or VOXSTRATA_FEM_STORE)");
        return Ok(());
    };
    if !std::path::Path::new(&path).exists() {
        println!("skipped: no store at {path}");
        return Ok(());
    }
    let store = pollster::block_on(Result4Store::open(Arc::new(FsStore::new(path))))
        .map_err(|e| e.to_string())?;
    let mesh = store.mesh();
    let vertices: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| v.map(|x| x as f32)).collect();
    let walls: Vec<(u8, &[[u32; 3]])> = mesh
        .facet_tags
        .iter()
        .enumerate()
        .map(|(k, (_, faces))| (k as u8, faces.as_slice()))
        .collect();
    let surface =
        voxstrata_kernels::boundary(&vertices, &mesh.cells, &walls).map_err(|e| e.to_string())?;
    let [lo, hi] = mesh.bounds();
    let geometry = FemGeometry {
        triangles: surface.triangles.clone(),
        cell_of: surface.cell_of.clone(),
        tags: surface.tags.clone(),
        boundary: surface.boundary,
        edges: surface
            .edges
            .iter()
            .zip(&surface.feature)
            .filter(|(_, f)| **f)
            .map(|(e, _)| *e)
            .collect(),
        positions: vertices,
    };
    let values: Vec<f32> = geometry
        .positions
        .iter()
        .map(|p| (f64::from(p[0]) - lo[0]) as f32 / (hi[0] - lo[0]).max(1e-9) as f32)
        .collect();
    let gpu = pollster::block_on(Gpu::headless()).map_err(|e| e.to_string())?;
    for &k in &copies {
        prepare(&gpu, &side_by_side(&geometry, k));
    }
    let mut renderer = Renderer::new(&gpu);
    renderer
        .add_fem(&gpu, 1, &geometry)
        .map_err(|e| e.to_string())?;
    renderer
        .set_fem_values(&gpu, 1, FemValues::Nodal(&values))
        .map_err(|e| e.to_string())?;
    let centre = Vec3::new(
        ((lo[0] + hi[0]) / 2.0) as f32,
        ((lo[1] + hi[1]) / 2.0) as f32,
        ((lo[2] + hi[2]) / 2.0) as f32,
    );
    let radius = ((hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2])) as f32;
    let layer = Layer {
        id: 2,
        visible: true,
        kind: LayerKind::Fem(FemLayer {
            fem: 1,
            scale: Scale::Linear { lo: 0.0, hi: 1.0 },
            colormap: Colormap::Viridis,
            edges: EdgeStyle::Boundary,
            tags_shown: 0,
            tag_tint: false,
            tag_colours: Vec::new(),
            lit: true,
            opacity: 1.0,
            clip: None,
            missing: [0.0; 4],
            on_surface: false,
        }),
    };
    let scene = |yaw: f32| RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: Camera::orbit(centre, 1.6 * radius, yaw, 0.4),
            background: [0.0, 0.0, 0.0, 1.0],
            layers: vec![2],
            volume_scale: 1.0,
        }],
        layers: vec![layer.clone()],
    };
    let wait = || {
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .expect("the GPU finishes");
    };
    for k in 0..100 {
        renderer.render_view(&gpu, &scene(k as f32 * 0.01), 1, SIZE);
        wait();
    }
    let mut times = Vec::with_capacity(FRAMES);
    for k in 0..FRAMES {
        let start = Instant::now();
        renderer.render_view(&gpu, &scene(0.1 + k as f32 * 0.01), 1, SIZE);
        wait();
        times.push(start.elapsed().as_secs_f64() * 1e3);
    }
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    times.sort_by(f64::total_cmp);
    println!(
        "adapter {}; {} triangles ({} boundary); {}x{}: least {:.2} ms, tenth {:.2} ms, median \
         {:.2} ms, mean {:.2} ms per frame",
        gpu.caps.adapter_name,
        geometry.triangles.len(),
        geometry.boundary,
        SIZE.0,
        SIZE.1,
        times[0],
        times[times.len() / 10],
        times[times.len() / 2],
        mean,
    );
    if let Some(png) = png {
        let last = scene(0.1 + (FRAMES - 1) as f32 * 0.01);
        pollster::block_on(renderer.capture(&gpu, &last, 1, SIZE))
            .save(&png)
            .map_err(|e| format!("{png}: {e}"))?;
    }
    Ok(())
}

/// Time `Renderer::add_fem` laying `geometry` out, on a budget which then refuses it (so it
/// makes no GPU buffer), and the peak of the resident memory above its level before.
fn prepare(gpu: &Gpu, geometry: &FemGeometry) {
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 0;
    let mut renderer = Renderer::with_budgets(gpu, budgets);
    // the peak resident memory starts again from the level now (Linux)
    let reset = std::fs::write("/proc/self/clear_refs", "5").is_ok();
    let before = status_kib("VmRSS:");
    let start = Instant::now();
    let refused = renderer.add_fem(gpu, 1, geometry).is_err();
    let elapsed = start.elapsed().as_secs_f64() * 1e3;
    let peak = status_kib("VmHWM:");
    let memory = match (reset, before, peak) {
        (true, Some(before), Some(peak)) => {
            format!("{:.1} MiB", peak.saturating_sub(before) as f64 / 1024.0)
        }
        _ => "unknown".to_owned(),
    };
    println!(
        "laying out {} triangles: {elapsed:.1} ms, peak resident memory {memory} above before{}",
        geometry.triangles.len(),
        if refused {
            ""
        } else {
            " (not refused: GPU buffers made too)"
        },
    );
}

/// The line `key` of /proc/self/status, KiB.
fn status_kib(key: &str) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with(key))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// `k` copies of `geometry` side by side along x, its boundary triangles first.
fn side_by_side(geometry: &FemGeometry, k: usize) -> FemGeometry {
    if k <= 1 {
        return geometry.clone();
    }
    let width = geometry
        .positions
        .iter()
        .fold([f32::INFINITY, f32::NEG_INFINITY], |[lo, hi], p| {
            [lo.min(p[0]), hi.max(p[0])]
        });
    let step = 1.1 * (width[1] - width[0]).max(1.0);
    let vertices = geometry.positions.len() as u32;
    let cells = geometry.cell_of.iter().max().map_or(0, |&c| c + 1);
    let boundary = geometry.boundary as usize;
    let mut out = FemGeometry {
        boundary: (boundary * k) as u32,
        ..FemGeometry::default()
    };
    for c in 0..k {
        out.positions.extend(
            geometry
                .positions
                .iter()
                .map(|p| [p[0] + c as f32 * step, p[1], p[2]]),
        );
        let shift = c as u32 * vertices;
        out.edges
            .extend(geometry.edges.iter().map(|e| e.map(|v| v + shift)));
    }
    for part in [0..boundary, boundary..geometry.triangles.len()] {
        for c in 0..k as u32 {
            for t in part.clone() {
                out.triangles
                    .push(geometry.triangles[t].map(|v| v + c * vertices));
                out.cell_of.push(geometry.cell_of[t] + c * cells);
                if let Some(&tag) = geometry.tags.get(t) {
                    out.tags.push(tag);
                }
            }
        }
    }
    out
}

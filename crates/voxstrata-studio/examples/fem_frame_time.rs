//! The frame time of a FEM surface: the boundary of a result/4 store's mesh (with its walls
//! hidden), lit, with its feature edges, drawn at 2560 x 1440 while the camera turns.
//!
//! `fem_frame_time [<result.zarr>]` (the vessel example store by default) prints the adapter,
//! the surface's triangles and the least, tenth-percentile, median and mean time per frame,
//! GPU work included (the GPU's clocks make the median vary between runs; the least and the
//! tenth percentile hold). With `--png <file>` it saves the last frame to look at.

use std::sync::Arc;
use std::time::Instant;

use glam::Vec3;
use voxstrata_data::mesh::MeshSource;
use voxstrata_io::result4::Result4Store;
use voxstrata_io::zarr3::FsStore;
use voxstrata_render::{
    Camera, Colormap, EdgeStyle, FemGeometry, FemLayer, FemValues, Gpu, Layer, LayerKind,
    RenderScene, Renderer, Scale, View,
};

const STORE: &str =
    "/datam2/workspaces/voxstrata-examples/example-vessels-ged-308f3c9/run/result.zarr";
const SIZE: (u32, u32) = (2560, 1440);
const FRAMES: usize = 300;

fn main() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let png = args
        .iter()
        .position(|a| a == "--png")
        .map(|i| args.drain(i..(i + 2).min(args.len())).nth(1));
    let png = png.flatten();
    let path = args.first().cloned().unwrap_or_else(|| STORE.to_owned());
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
        }),
    };
    let scene = |yaw: f32| RenderScene {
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

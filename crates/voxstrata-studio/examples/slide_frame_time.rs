//! The frame time of a slide under a mesh: the boundary of a result/4 store's mesh, lit and
//! see-through ([`voxstrata_studio::slide::OPACITY_OVER_SLIDE`]), over an OME-Zarr slide, seen
//! from above at 2560 x 1440 while the view pans across the mesh and zooms from the whole of it
//! to the slide's own pixels and back, as one reads a slide.
//!
//! `slide_frame_time <result.zarr> <slide.zarr> [--png <file>] [--frames <n>]`. The slide's
//! tiles are read as the window reads them: off the drawing thread, by six readers, the
//! tiles each frame shows and does not hold asked for, and put on the GPU between frames as
//! they arrive, at most [`voxstrata_studio::tiles::TILE_UPLOADS_PER_FRAME`] a frame. It prints the adapter, the least, median, 90th and 99th percentile and longest
//! frame (the tiles put on the GPU in it included, the GPU's work too), the frames per second,
//! the tiles read, and the frames which drew a part of the slide from another level than the
//! one they show (their tiles not yet there). With `--png <file>` it saves the last frame.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Instant;

use glam::Vec3;
use voxstrata_data::mesh::MeshSource;
use voxstrata_io::result4::Result4Store;
use voxstrata_io::slide::Slide;
use voxstrata_io::zarr3::FsStore;
use voxstrata_render::{
    Axis, Camera, Colormap, EdgeStyle, FemGeometry, FemLayer, FemValues, Gpu, Layer, LayerKind,
    RenderScene, Renderer, Rgba8Tile, Scale, SlideLayer, TileKey, View,
};

const SIZE: (u32, u32) = (2560, 1440);
const READERS: usize = 6;

fn main() -> Result<(), String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut option = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.drain(i..(i + 2).min(args.len())).nth(1))
    };
    let png = option("--png");
    let frames: usize = option("--frames").map_or(Ok(600), |n| {
        n.parse().map_err(|e| format!("--frames {n}: {e}"))
    })?;
    let [result, slide] = args.as_slice() else {
        return Err("usage: slide_frame_time <result.zarr> <slide.zarr> [--png <file>]".into());
    };
    let store = pollster::block_on(Result4Store::open(Arc::new(FsStore::new(result))))
        .map_err(|e| e.to_string())?;
    let slide = Arc::new(
        pollster::block_on(Slide::open(Arc::new(FsStore::new(slide))))
            .map_err(|e| e.to_string())?,
    );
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
    renderer.add_slide(1, slide.pyramid());
    let layers = vec![
        Layer {
            id: 1,
            visible: true,
            kind: LayerKind::Slide(SlideLayer {
                slide: 1,
                brightness: 0.0,
                contrast: 1.0,
                opacity: 1.0,
            }),
        },
        Layer {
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
                opacity: voxstrata_studio::slide::OPACITY_OVER_SLIDE,
                clip: None,
                missing: [0.0; 4],
                on_surface: false,
            }),
        },
    ];
    // the path: across the mesh and back, zoomed from the whole of it (its larger side 1.2
    // times the view's height) to the slide's pixels 1:1 and back, twice
    let whole = (((hi[0] - lo[0]).max(hi[1] - lo[1])) * 1.2) as f32;
    let one_to_one = SIZE.1 as f32 * slide.um_per_px as f32;
    let at = |k: usize| {
        let t = k as f32 / frames as f32 * std::f32::consts::TAU;
        let x = lo[0] as f32 + (hi[0] - lo[0]) as f32 * (0.5 - 0.35 * t.cos());
        let y = lo[1] as f32 + (hi[1] - lo[1]) as f32 * (0.5 + 0.35 * (2.0 * t).sin());
        let zoom = 0.5 - 0.5 * (2.0 * t).cos();
        let height = whole * (one_to_one / whole).powf(zoom);
        RenderScene {
            views: vec![View {
                id: 1,
                camera: Camera::slice(Axis::Z, Vec3::new(x, y, 0.0), height),
                background: [0.05, 0.05, 0.06, 1.0],
                layers: vec![1, 2],
                volume_scale: 1.0,
            }],
            layers: layers.clone(),
        }
    };
    // the readers: the tiles asked for, read off this thread
    let (ask, asked) = mpsc::channel::<TileKey>();
    let asked = Arc::new(Mutex::new(asked));
    let (send, read) = mpsc::channel::<(TileKey, Result<Rgba8Tile, String>)>();
    for _ in 0..READERS {
        let (asked, send, slide) = (asked.clone(), send.clone(), slide.clone());
        std::thread::spawn(move || {
            loop {
                let key = match asked.lock().expect("the queue").recv() {
                    Ok(key) => key,
                    Err(_) => return,
                };
                let tile =
                    pollster::block_on(slide.tile(key.level, key.tile)).map_err(|e| e.to_string());
                if send.send((key, tile)).is_err() {
                    return;
                }
            }
        });
    }
    let wait = || {
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .expect("the GPU finishes");
    };
    let mut in_flight: HashSet<TileKey> = HashSet::new();
    let (mut tiles, mut failed, mut stand_in) = (0usize, 0usize, 0usize);
    let mut times = Vec::with_capacity(frames);
    // the first picture settled: every tile of it there
    let first = Instant::now();
    loop {
        let scene = at(0);
        let wished = renderer.slide_requests(&scene, 1, SIZE);
        if wished.is_empty() && in_flight.is_empty() {
            break;
        }
        for (_, key) in wished {
            if in_flight.insert(key) {
                ask.send(key).map_err(|e| e.to_string())?;
            }
        }
        let (key, tile) = read.recv().map_err(|e| e.to_string())?;
        in_flight.remove(&key);
        match tile {
            Ok(tile) => {
                renderer.upload_slide_tile(&gpu, 1, key, &tile);
            }
            Err(why) => return Err(format!("{key:?}: {why}")),
        }
        renderer.render_view(&gpu, &scene, 1, SIZE);
        wait();
    }
    let settled = first.elapsed().as_secs_f64();
    let started = Instant::now();
    for k in 0..frames {
        let start = Instant::now();
        // as the window does: a few of those which arrived a frame
        for (key, tile) in read
            .try_iter()
            .take(voxstrata_studio::tiles::TILE_UPLOADS_PER_FRAME)
            .collect::<Vec<_>>()
        {
            in_flight.remove(&key);
            match tile {
                Ok(tile) => {
                    renderer.upload_slide_tile(&gpu, 1, key, &tile);
                    tiles += 1;
                }
                Err(_) => failed += 1,
            }
        }
        let scene = at(k);
        let drawn = renderer.render_view(&gpu, &scene, 1, SIZE);
        wait();
        times.push(start.elapsed().as_secs_f64() * 1e3);
        if drawn.slides.iter().any(|(_, s)| s.resident < s.tiles) {
            stand_in += 1;
        }
        for (_, key) in renderer.slide_requests(&scene, 1, SIZE) {
            if in_flight.insert(key) {
                ask.send(key).map_err(|e| e.to_string())?;
            }
        }
    }
    let seconds = started.elapsed().as_secs_f64();
    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    let q = |p: f64| sorted[((sorted.len() - 1) as f64 * p).round() as usize];
    println!(
        "adapter {}; {} triangles under 0.6 opacity over the slide {} ({} levels); {}x{}; the \
         first picture with every tile {:.2} s; {} frames panning and zooming: least {:.2} ms, \
         median {:.2} ms, p90 {:.2} ms, p99 {:.2} ms, longest {:.2} ms; {:.1} fps; {} tiles \
         read ({} failed); {} frames drew a part from another level; the slides' tiles {} MiB",
        gpu.caps.adapter_name,
        geometry.triangles.len(),
        slide.name,
        slide.levels.len(),
        SIZE.0,
        SIZE.1,
        settled,
        frames,
        q(0.0),
        q(0.5),
        q(0.9),
        q(0.99),
        q(1.0),
        frames as f64 / seconds,
        tiles,
        failed,
        stand_in,
        renderer.slide_bytes() >> 20,
    );
    if let Some(png) = png {
        let last = at(frames - 1);
        pollster::block_on(renderer.capture(&gpu, &last, 1, SIZE))
            .save(&png)
            .map_err(|e| format!("{png}: {e}"))?;
    }
    Ok(())
}

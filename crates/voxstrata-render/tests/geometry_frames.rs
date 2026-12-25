//! The frame times of a geometry's points and of a raster's image plane at 2560 x 1440: a
//! measurement on the GPU at hand, not a check (`cargo test --release -p voxstrata-render --test
//! geometry_frames -- --ignored --nocapture`).

mod common;

use std::time::Instant;

use glam::Vec3;
use voxstrata_render::volume::VolumeGrid;
use voxstrata_render::{
    Axis, Camera, Colormap, Gpu, Layer, LayerKind, Point, PointColour, PointsLayer, RenderScene,
    Renderer, Scale, SliceLayer, View,
};

const SIZE: (u32, u32) = (2560, 1440);
const RASTER: u64 = 3;
const POINTS: u64 = 9;

/// A raster of 288 x 288 pixels of 1.77 um (the slide fixture's), one level.
fn raster_grid() -> VolumeGrid {
    VolumeGrid::new([288, 288, 1], 1, 1.768_584, Vec3::new(0.0, 0.0, -0.884))
}

/// `n` points spread over the raster, four labels.
fn points(n: u32) -> Vec<Point> {
    let side = (n as f32).sqrt().ceil() as u32;
    (0..n)
        .map(|i| Point {
            at: Vec3::new(
                (i % side) as f32 / side as f32 * 509.0,
                (i / side) as f32 / side as f32 * 509.0,
                0.0,
            ),
            label: i % 4,
            value: 0.0,
        })
        .collect()
}

fn scene(camera: Camera, slice: bool, points: bool) -> RenderScene {
    let mut layers = Vec::new();
    if slice {
        layers.push(Layer {
            id: 1,
            visible: true,
            kind: LayerKind::Slice(SliceLayer {
                volume: RASTER,
                time: 0,
                axis: Axis::Z,
                position: 0.0,
                level: 0,
                scale: Scale::Linear { lo: 0.0, hi: 1.0 },
                colormap: Colormap::Viridis,
                edges: false,
                opacity: 1.0,
            }),
        });
    }
    if points {
        layers.push(Layer {
            id: 2,
            visible: true,
            kind: LayerKind::Points(PointsLayer {
                points: POINTS,
                radius_px: 4.5,
                labels_shown: u32::MAX,
                colour: PointColour::Label(vec![
                    [0.8, 0.1, 0.1, 1.0],
                    [0.1, 0.8, 0.1, 1.0],
                    [0.6, 0.1, 0.8, 1.0],
                    [0.1, 0.2, 0.9, 1.0],
                ]),
                opacity: 1.0,
                clip: None,
            }),
        });
    }
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera,
            background: [0.0, 0.0, 0.0, 1.0],
            layers: layers.iter().map(|l| l.id).collect(),
            volume_scale: 1.0,
        }],
        layers,
    }
}

/// The median and 95th percentile of 120 frames (each waited for), the camera moved a little
/// each frame so that each is drawn, ms.
fn frames(gpu: &Gpu, r: &mut Renderer, slice: bool, points: bool) -> [f64; 2] {
    let mut ms = Vec::new();
    for i in 0..140 {
        let centre = Vec3::new(254.0 + (i as f32 * 0.37).sin() * 20.0, 254.0, 0.0);
        let camera = Camera::slice(Axis::Z, centre, 560.0);
        let start = Instant::now();
        r.render_view(gpu, &scene(camera, slice, points), 1, SIZE);
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .expect("the GPU finishes the frame");
        // the first frames warm the pipelines up
        if i >= 20 {
            ms.push(start.elapsed().as_secs_f64() * 1000.0);
        }
    }
    ms.sort_by(f64::total_cmp);
    [ms[ms.len() / 2], ms[(ms.len() - 1) * 95 / 100]]
}

#[test]
#[ignore = "a measurement on the GPU at hand: run with --ignored --nocapture"]
fn frame_times_of_points_and_a_raster_plane_at_1440p() {
    let gpu = common::gpu();
    let mut r = common::resident(&gpu, RASTER, raster_grid(), 0, &|[x, y, _]| {
        ((x + y) % 64) as f32 / 64.0
    });
    let adapter = gpu.caps.adapter_name.clone();
    let [m, p] = frames(&gpu, &mut r, true, false);
    println!("{adapter}: a raster's plane, 2560 x 1440: {m:.2} ms median, {p:.2} ms p95");
    for n in [44, 10_000, 100_000] {
        r.add_points(&gpu, POINTS, &points(n));
        let [m, p] = frames(&gpu, &mut r, false, true);
        println!("{adapter}: {n} points, 2560 x 1440: {m:.2} ms median, {p:.2} ms p95");
        let [m, p] = frames(&gpu, &mut r, true, true);
        println!(
            "{adapter}: {n} points over a raster's plane, 2560 x 1440: {m:.2} ms median, {p:.2} ms p95"
        );
    }
}

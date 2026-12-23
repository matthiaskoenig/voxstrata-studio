//! The renderer's core: capabilities, budgets, cameras, offscreen rendering and capture.

mod common;

use glam::Vec3;
use voxstrata_render::{
    AdapterClass, BoxLayer, Budgets, Camera, Caps, Layer, LayerKind, Projection, RenderScene,
    Renderer, View,
};

fn caps(class: wgpu::DeviceType, dim3d: u32) -> Caps {
    let info = wgpu::AdapterInfo::new(class, wgpu::Backend::Vulkan);
    let limits = wgpu::Limits {
        max_texture_dimension_3d: dim3d,
        ..wgpu::Limits::default()
    };
    Caps::new(&info, &limits, wgpu::Features::empty())
}

#[test]
fn adapter_classes_come_from_the_device_type() {
    assert_eq!(
        caps(wgpu::DeviceType::DiscreteGpu, 2048).class,
        AdapterClass::Discrete
    );
    assert_eq!(
        caps(wgpu::DeviceType::IntegratedGpu, 2048).class,
        AdapterClass::Integrated
    );
    assert!(caps(wgpu::DeviceType::Cpu, 2048).is_software());
}

#[test]
fn budgets_follow_the_adapter_and_the_target() {
    let mib = 1 << 20;
    let discrete = Budgets::for_caps(&caps(wgpu::DeviceType::DiscreteGpu, 2048), false);
    assert_eq!(discrete.gpu_atlas_bytes, 1024 * mib);
    assert_eq!(discrete.host_cache_bytes, 2048 * mib);
    let integrated = Budgets::for_caps(&caps(wgpu::DeviceType::IntegratedGpu, 2048), false);
    assert_eq!(integrated.gpu_atlas_bytes, 512 * mib);
    let web = Budgets::for_caps(&caps(wgpu::DeviceType::DiscreteGpu, 2048), true);
    assert_eq!(web.gpu_atlas_bytes, 512 * mib);
    assert_eq!(web.host_cache_bytes, 1024 * mib);
}

#[test]
fn the_atlas_budget_never_exceeds_the_largest_3d_texture() {
    // 256^3 voxels of r16float = 32 MiB
    let b = Budgets::for_caps(&caps(wgpu::DeviceType::DiscreteGpu, 256), false);
    assert_eq!(b.gpu_atlas_bytes, 256u64.pow(3) * 2);
}

#[test]
fn the_camera_target_projects_to_the_centre_of_the_view() {
    let cam = Camera::orbit(Vec3::new(1.0, 2.0, 3.0), 10.0, 0.4, 0.3);
    let clip = cam.view_proj(1.5) * Vec3::new(1.0, 2.0, 3.0).extend(1.0);
    let ndc = clip.truncate() / clip.w;
    assert!(ndc.x.abs() < 1e-5 && ndc.y.abs() < 1e-5, "{ndc}");
    assert!(
        ndc.z > 0.0 && ndc.z < 1.0,
        "depth in wgpu's 0..1: {}",
        ndc.z
    );
    assert!((cam.eye - Vec3::new(1.0, 2.0, 3.0)).length() - 10.0 < 1e-4);
}

fn scene_with_box(background: [f32; 4]) -> RenderScene {
    RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: Camera {
                projection: Projection::Perspective {
                    fov_y: 0.8,
                    near: 0.1,
                    far: 100.0,
                },
                ..Camera::orbit(Vec3::ZERO, 4.0, 0.6, 0.45)
            },
            background,
            layers: vec![7],
            volume_scale: 1.0,
        }],
        layers: vec![Layer {
            id: 7,
            visible: true,
            kind: LayerKind::Box(BoxLayer {
                min: Vec3::splat(-1.0),
                max: Vec3::splat(1.0),
                color: [0.9, 0.9, 0.9, 1.0],
                fill: Default::default(),
            }),
        }],
    }
}

#[test]
fn an_empty_view_captures_its_background() {
    let gpu = common::gpu();
    let mut r = Renderer::new(&gpu);
    let mut scene = scene_with_box([1.0, 0.0, 0.0, 1.0]);
    scene.layers[0].visible = false;
    let img = pollster::block_on(r.capture(&gpu, &scene, 1, (64, 48)));
    assert_eq!(img.dimensions(), (64, 48));
    assert!(
        img.pixels().all(|p| p.0 == [255, 0, 0, 255]),
        "{:?}",
        img.get_pixel(0, 0)
    );
}

#[test]
fn a_box_outline_matches_its_golden_image() {
    let gpu = common::gpu();
    let mut r = Renderer::new(&gpu);
    let img = pollster::block_on(r.capture(
        &gpu,
        &scene_with_box([0.043, 0.047, 0.055, 1.0]),
        1,
        (256, 256),
    ));
    let lit = img.pixels().filter(|p| p.0[0] > 128).count();
    assert!(lit > 500, "the box's edges are drawn: {lit} bright pixels");
    common::assert_golden(&gpu, "box_outline", &img);
}

#[test]
fn rendering_a_view_twice_reuses_its_texture_when_nothing_changed() {
    let gpu = common::gpu();
    let mut r = Renderer::new(&gpu);
    let scene = scene_with_box([0.0, 0.0, 0.0, 1.0]);
    assert!(r.render_view(&gpu, &scene, 1, (32, 32)).redrawn);
    assert!(!r.render_view(&gpu, &scene, 1, (32, 32)).redrawn);
    let mut moved = scene.clone();
    moved.views[0].camera = Camera::orbit(Vec3::ZERO, 5.0, 0.1, 0.2);
    assert!(r.render_view(&gpu, &moved, 1, (32, 32)).redrawn);
}

#[test]
fn colormaps_run_from_dark_to_light() {
    use voxstrata_render::Colormap;
    let lum = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    for map in Colormap::ALL {
        if map == Colormap::Categorical {
            // of categories, not a ramp: its own test (colour.rs)
            continue;
        }
        if map == Colormap::Diverging {
            // light in the middle, darker to either end
            let mid = lum(map.sample(0.5));
            assert!(mid > lum(map.sample(0.0)) + 0.3 && mid > lum(map.sample(1.0)) + 0.3);
            continue;
        }
        let (lo, hi) = (map.sample(0.0), map.sample(1.0));
        assert!(lum(hi) > lum(lo) + 0.5, "{map:?}: {lo:?} to {hi:?}");
        assert!(map.sample(0.5).iter().all(|v| (0.0..=1.0).contains(v)));
    }
    // viridis ends in its yellow
    let end = Colormap::Viridis.sample(1.0);
    assert!(end[0] > 0.9 && end[1] > 0.85 && end[2] < 0.25, "{end:?}");
}

#[test]
fn a_host_device_serves_the_renderer() {
    let headless = common::gpu();
    let info = wgpu::AdapterInfo::new(wgpu::DeviceType::IntegratedGpu, wgpu::Backend::Vulkan);
    let gpu =
        voxstrata_render::Gpu::from_device(&info, headless.device.clone(), headless.queue.clone());
    assert_eq!(gpu.caps.class, voxstrata_render::AdapterClass::Integrated);
    assert_eq!(
        gpu.caps.limits.max_texture_dimension_3d,
        headless.device.limits().max_texture_dimension_3d
    );
}

#[test]
fn a_view_held_back_by_frames_in_flight_is_drawn_once_they_finish() {
    // A slow rasterizer (WARP on Windows CI) fell many frames behind: views are not drawn
    // again while two frames per view are still on the GPU.
    let gpu = common::gpu();
    let mut r = Renderer::new(&gpu);
    let mut scene = scene_with_box([0.0, 0.0, 0.0, 1.0]);
    let mut last_redrawn = true;
    for k in 0..16 {
        scene.views[0].camera = Camera::orbit(Vec3::ZERO, 4.0 + k as f32 * 0.1, 0.6, 0.45);
        last_redrawn = r.render_view(&gpu, &scene, 1, (128, 128)).redrawn;
        assert!(
            r.frames_in_flight() <= 2,
            "{} frames in flight",
            r.frames_in_flight()
        );
        if !last_redrawn {
            assert!(!r.settled(), "a view held back is not settled");
        }
    }
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("the GPU finishes");
    let again = r.render_view(&gpu, &scene, 1, (128, 128));
    assert_eq!(
        again.redrawn, !last_redrawn,
        "the last camera is drawn exactly once"
    );
    assert!(r.settled());
}

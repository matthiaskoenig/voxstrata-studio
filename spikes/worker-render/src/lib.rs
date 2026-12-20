//! M0 spike (e): voxstrata-render in a dedicated worker, drawing into an
//! OffscreenCanvas the page transferred, with its own frame loop.
use std::cell::RefCell;
use std::rc::Rc;

use voxstrata_data::volume::{BrickSource, Synthetic};

use voxstrata_render::{
    Camera, Colormap, Gpu, Layer, LayerKind, RenderScene, Renderer, View, VolumeLayer, VolumeMode,
};
use wasm_bindgen::prelude::*;

const BLIT: &str = r#"
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
struct Out { @builtin(position) p: vec4f, @location(0) uv: vec2f };
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Out(vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}
@fragment fn fs(o: Out) -> @location(0) vec4f { return textureSample(t, s, o.uv); }
"#;

fn scope() -> web_sys::DedicatedWorkerGlobalScope {
    js_sys::global().unchecked_into()
}

fn post(text: &str) {
    let _ = scope().post_message(&JsValue::from_str(text));
}

/// Draw a spinning synthetic volume of `edge`^3 voxels into `canvas` from this worker.
#[wasm_bindgen]
pub async fn run(canvas: web_sys::OffscreenCanvas, edge: u32) -> Result<(), JsValue> {
    let (width, height) = (canvas.width(), canvas.height());
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::BROWSER_WEBGPU,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let surface = instance
        .create_surface(wgpu::SurfaceTarget::OffscreenCanvas(canvas))
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })
        .await
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    let (device, queue) = adapter
        .request_device(&Gpu::device_descriptor(&adapter))
        .await
        .map_err(|e| JsValue::from_str(&e.to_string()))?;
    let info = adapter.get_info();
    let mut config = surface
        .get_default_config(&adapter, width, height)
        .ok_or("no surface config")?;
    let srgb = config.format.add_srgb_suffix();
    config.view_formats = vec![srgb];
    surface.configure(&device, &config);
    post(&format!(
        "adapter: {:?} {} surface {:?}",
        info.backend, info.name, config.format
    ));

    let gpu = Gpu::from_device(&info, device.clone(), queue.clone());
    let mut renderer = Renderer::new(&gpu);
    let source = Synthetic::new(edge, 3, 4);
    let grid = source.grid();
    let volume = 0;
    renderer.add_volume(&gpu, volume, grid);

    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("blit"),
        source: wgpu::ShaderSource::Wgsl(BLIT.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("blit"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(srgb.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());

    let state = Rc::new(RefCell::new((
        0u32,
        0.0f64,
        js_sys::Date::now(),
        0.0f64,
        0usize,
    )));
    let frame: Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>> = Rc::new(RefCell::new(None));
    let again = frame.clone();
    let (lo, hi) = grid.bounds();
    let center = (lo + hi) * 0.5;
    let radius = (hi - lo).length();
    let mut uploaded = 0usize;
    *frame.borrow_mut() = Some(Closure::new(move |now: f64| {
        let start = js_sys::Date::now();
        let yaw = (now / 1000.0 * 0.5) as f32;
        let scene = RenderScene {
            views: vec![View {
                id: 0,
                camera: Camera::orbit(center, radius * 1.2, yaw, 0.5),
                background: [0.08, 0.085, 0.095, 1.0],
                layers: vec![0],
                volume_scale: 1.0,
            }],
            layers: vec![Layer {
                id: 0,
                visible: true,
                kind: LayerKind::Volume(VolumeLayer {
                    volume,
                    time: 0,
                    range: [0.0, 1.0],
                    colormap: Colormap::Viridis,
                    density: 8.0 / edge as f32,
                    opacity: [0.04, 0.9],
                    mode: VolumeMode::Composite,
                    step: 0.5,
                }),
            }],
        };
        renderer.collect_feedback(&gpu, false);
        // bricks made in the worker, a few a frame: the decode would run here too
        for (_, key) in renderer
            .volume_requests(&gpu, &scene, 0, (width, height))
            .into_iter()
            .take(16)
        {
            if let Ok(texels) = source.brick(key) {
                renderer.upload_brick(&gpu, volume, key, &texels);
                uploaded += 1;
            }
        }
        let rendered = renderer.render_view(&gpu, &scene, 0, (width, height));
        let output = surface.get_current_texture();
        let wgpu::CurrentSurfaceTexture::Success(output) = output else {
            return;
        };
        let target = output.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(srgb),
            ..Default::default()
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&rendered.texture),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blit"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        queue.submit([encoder.finish()]);
        queue.present(output);
        let mut s = state.borrow_mut();
        s.0 += 1;
        s.1 += js_sys::Date::now() - start;
        if s.3 > 0.0 {
            s.4 = s.4.max(((now - s.3) * 1000.0) as usize);
        }
        s.3 = now;
        if js_sys::Date::now() - s.2 >= 1000.0 {
            let seconds = (js_sys::Date::now() - s.2) / 1000.0;
            post(&format!(
                "{:.1} fps, {:.2} ms cpu/frame, worst gap {:.1} ms, bricks {} uploaded, atlas {}",
                f64::from(s.0) / seconds,
                s.1 / f64::from(s.0),
                s.4 as f64 / 1000.0,
                uploaded,
                renderer.atlas_used()
            ));
            *s = (0, 0.0, js_sys::Date::now(), now, 0);
        }
        drop(s);
        let _ = scope()
            .request_animation_frame(again.borrow().as_ref().unwrap().as_ref().unchecked_ref());
    }));
    scope()
        .request_animation_frame(frame.borrow().as_ref().unwrap().as_ref().unchecked_ref())
        .map_err(|e| e)?;
    std::mem::forget(frame);
    Ok(())
}

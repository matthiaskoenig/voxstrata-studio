//! The render worker: its own WebGPU device, Studio's renderer and brick loader
//! ([`voxstrata_studio::host::Host`]), drawing each panel into the panel's canvas (an
//! OffscreenCanvas the page transferred) on the worker's own frame clock, so that a busy page
//! (layout, a long task) holds up no picture. Its loader reads through a decode pool of its own.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use js_sys::{Array, Object, Reflect, Uint8Array};
use voxstrata_render::{COLOR_FORMAT, Gpu};
use voxstrata_studio::bridge::{FromWorker, ToWorker, decode, encode};
use voxstrata_studio::host::{Host, described_opener_with_mesh};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// Copies a panel's picture onto its canvas.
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

/// How often the worker tells the page how regular its frame clock was, ms.
const TICKS_EVERY_MS: f64 = 1000.0;

/// A panel's canvas.
struct Canvas {
    canvas: web_sys::OffscreenCanvas,
    surface: wgpu::Surface<'static>,
    config: Option<wgpu::SurfaceConfiguration>,
    /// It shows nothing yet (new, or resized): draw the panel's picture onto it.
    stale: bool,
}

struct Blit {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    /// The canvases' format (as sRGB).
    format: wgpu::TextureFormat,
}

struct Worker {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    gpu: Gpu,
    host: Host,
    canvases: HashMap<u64, Canvas>,
    blit: Option<Blit>,
    inbox: VecDeque<ToWorker>,
    /// The frame clock: the last tick, the largest gap since the last report, ticks.
    last_tick: Option<f64>,
    max_gap: f64,
    ticks: u32,
    ticks_told: f64,
    /// Its device was lost and a new one is asked for.
    recovering: bool,
}

thread_local! {
    static WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) };
    /// The messages that came before the worker was ready.
    static EARLY: RefCell<Vec<JsValue>> = const { RefCell::new(Vec::new()) };
}

fn scope() -> web_sys::DedicatedWorkerGlobalScope {
    js_sys::global().unchecked_into()
}

fn now() -> f64 {
    scope().performance().map_or(0.0, |p| p.now())
}

fn post(message: &FromWorker) {
    let bytes = Uint8Array::from(&encode(message)[..]);
    let data = Object::new();
    let _ = Reflect::set(&data, &"bytes".into(), &bytes);
    let _ = scope().post_message_with_transfer(&data, &Array::of1(&bytes.buffer()));
}

/// Start the render worker: its decode pool (`pool` workers of the wasm `module`), its device
/// and renderer. Answers the page with [`FromWorker::Ready`] or [`FromWorker::Failed`].
#[wasm_bindgen]
pub async fn render_worker_start(module: JsValue, pool: u32) {
    console_error_panic_hook();
    crate::errors::in_a_worker();
    match device().await {
        Ok((instance, adapter, gpu)) => {
            let decode = format!("{}/decode-worker.js", base_url());
            if let Err(e) = crate::pool::start(&module, pool, &decode) {
                web_sys::console::error_2(&"the decode pool could not start".into(), &e);
            }
            let host = Host::new(
                gpu.clone(),
                1,
                described_opener_with_mesh(crate::mesh_port::ask),
            );
            post(&host.ready());
            WORKER.with(|w| {
                *w.borrow_mut() = Some(Worker {
                    instance,
                    adapter,
                    gpu,
                    host,
                    canvases: HashMap::new(),
                    blit: None,
                    inbox: VecDeque::new(),
                    last_tick: None,
                    max_gap: 0.0,
                    ticks: 0,
                    ticks_told: now(),
                    recovering: false,
                })
            });
            for data in EARLY.with(|e| std::mem::take(&mut *e.borrow_mut())) {
                render_worker_message(data);
            }
            schedule();
        }
        Err(why) => post(&FromWorker::Failed { why }),
    }
}

/// The directory the worker's script is served from.
fn base_url() -> String {
    let href = scope().location().href();
    href.rsplit_once('/')
        .map_or(href.clone(), |(dir, _)| dir.to_owned())
}

fn console_error_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&format!("the render worker panicked: {info}").into());
    }));
}

/// A WebGPU device of this worker's (and its instance and adapter).
pub(crate) async fn device() -> Result<(wgpu::Instance, wgpu::Adapter, Gpu), String> {
    let has_gpu = Reflect::has(&scope().navigator(), &"gpu".into()).unwrap_or(false);
    if !has_gpu {
        return Err("no WebGPU in workers".to_owned());
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::BROWSER_WEBGPU,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let (adapter, gpu) = device_on(&instance).await?;
    Ok((instance, adapter, gpu))
}

/// An adapter and a device of `instance`'s (the canvases' surfaces are of it).
async fn device_on(instance: &wgpu::Instance) -> Result<(wgpu::Adapter, Gpu), String> {
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })
        .await
        .map_err(|e| format!("no adapter: {e}"))?;
    let (device, queue) = adapter
        .request_device(&Gpu::device_descriptor(&adapter))
        .await
        .map_err(|e| format!("no device: {e}"))?;
    let gpu = Gpu::from_device(&adapter.get_info(), device, queue)
        .with_downlevel(adapter.get_downlevel_capabilities().flags);
    Ok((adapter, gpu))
}

/// A message of the page's: the bridge's bytes, or a panel's canvas.
#[wasm_bindgen]
pub fn render_worker_message(data: JsValue) {
    // the page's link to the mesh worker: at once, ready or not
    if let Ok(port) = Reflect::get(&data, &"meshPort".into())
        && let Ok(port) = port.dyn_into::<web_sys::MessagePort>()
    {
        crate::mesh_port::attach(port);
        return;
    }
    let ready = WORKER.with(|w| w.borrow().is_some());
    if !ready {
        EARLY.with(|e| e.borrow_mut().push(data));
        return;
    }
    WORKER.with(|w| {
        let mut w = w.borrow_mut();
        let w = w.as_mut().expect("the worker");
        if let Ok(bytes) = Reflect::get(&data, &"bytes".into())
            && let Ok(bytes) = bytes.dyn_into::<Uint8Array>()
        {
            match decode::<ToWorker>(&bytes.to_vec()) {
                Ok(message) => w.inbox.push_back(message),
                Err(e) => web_sys::console::error_1(&e.into()),
            }
        }
        if let Ok(canvas) = Reflect::get(&data, &"canvas".into())
            && let Ok(canvas) = canvas.dyn_into::<web_sys::OffscreenCanvas>()
            && let Some(key) = Reflect::get(&data, &"key".into())
                .ok()
                .and_then(|k| k.as_f64())
        {
            match w
                .instance
                .create_surface(wgpu::SurfaceTarget::OffscreenCanvas(canvas.clone()))
            {
                Ok(surface) => {
                    w.canvases.insert(
                        key as u64,
                        Canvas {
                            canvas,
                            surface,
                            config: None,
                            stale: true,
                        },
                    );
                }
                Err(e) => web_sys::console::error_1(&format!("a panel's canvas: {e}").into()),
            }
        }
    });
}

/// The next tick at the worker's next animation frame.
fn schedule() {
    let tick = Closure::once_into_js(move |_: f64| {
        WORKER.with(|w| {
            if let Some(w) = w.borrow_mut().as_mut() {
                w.tick();
            }
        });
        schedule();
    });
    if scope()
        .request_animation_frame(tick.unchecked_ref())
        .is_err()
    {
        let _ =
            scope().set_timeout_with_callback_and_timeout_and_arguments_0(tick.unchecked_ref(), 16);
    }
}

impl Worker {
    /// Back on device `gpu` of `adapter` after the last was lost: the canvases configured anew.
    fn come_back(&mut self, adapter: wgpu::Adapter, gpu: Gpu) {
        self.adapter = adapter;
        self.gpu = gpu.clone();
        self.host.recover(gpu);
        self.blit = None;
        for canvas in self.canvases.values_mut() {
            canvas.config = None;
            canvas.stale = true;
        }
        self.recovering = false;
    }

    fn tick(&mut self) {
        let now = now();
        if let Some(last) = self.last_tick {
            self.max_gap = self.max_gap.max(now - last);
        }
        self.last_tick = Some(now);
        self.ticks += 1;
        // a lost device (a tab put away, a driver reset): a new one, then the same picture
        if self.host.device_lost() {
            if !self.recovering {
                self.recovering = true;
                let instance = self.instance.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    match device_on(&instance).await {
                        Ok((adapter, gpu)) => WORKER.with(|w| {
                            if let Some(w) = w.borrow_mut().as_mut() {
                                w.come_back(adapter, gpu);
                            }
                        }),
                        Err(why) => post(&FromWorker::Failed { why }),
                    }
                });
            }
            return;
        }
        while let Some(message) = self.inbox.pop_front() {
            if matches!(message, ToWorker::Reset) {
                for canvas in self.canvases.values_mut() {
                    canvas.stale = true;
                }
            }
            self.host.handle(message);
        }
        let Worker {
            host,
            canvases,
            blit,
            gpu,
            adapter,
            ..
        } = self;
        let out = host.frame(now, &mut |key, texture, size, redrawn| {
            if let Some(canvas) = canvases.get_mut(&key)
                && (redrawn
                    || canvas.stale
                    || canvas
                        .config
                        .as_ref()
                        .is_none_or(|c| (c.width, c.height) != size))
            {
                let blit = blit.get_or_insert_with(|| Blit::new(gpu, adapter, &canvas.surface));
                canvas.present(gpu, blit, texture, size);
            }
        });
        for message in &out {
            post(message);
        }
        if now - self.ticks_told >= TICKS_EVERY_MS {
            let data = Object::new();
            let ticks = Object::new();
            let origin = scope().performance().map_or(0.0, |p| p.time_origin());
            let _ = Reflect::set(&ticks, &"at_ms".into(), &(origin + now).into());
            let _ = Reflect::set(&ticks, &"max_gap_ms".into(), &self.max_gap.into());
            let _ = Reflect::set(&ticks, &"ticks".into(), &self.ticks.into());
            let _ = Reflect::set(&data, &"ticks".into(), &ticks);
            let _ = scope().post_message(&data);
            self.ticks_told = now;
            self.max_gap = 0.0;
            self.ticks = 0;
        }
    }
}

impl Blit {
    fn new(gpu: &Gpu, adapter: &wgpu::Adapter, surface: &wgpu::Surface<'static>) -> Blit {
        let caps = surface.get_capabilities(adapter);
        let format = caps
            .formats
            .first()
            .copied()
            .unwrap_or(wgpu::TextureFormat::Bgra8Unorm)
            .add_srgb_suffix();
        let device = &gpu.device;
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
                targets: &[Some(format.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        // the panel's picture is drawn at the canvas's size: a texel per pixel
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
        debug_assert_eq!(COLOR_FORMAT, wgpu::TextureFormat::Rgba8UnormSrgb);
        Blit {
            pipeline,
            sampler,
            format,
        }
    }
}

impl Canvas {
    /// Show `texture` (`size` pixels) on the canvas.
    fn present(&mut self, gpu: &Gpu, blit: &Blit, texture: &wgpu::TextureView, size: (u32, u32)) {
        if self
            .config
            .as_ref()
            .is_none_or(|c| (c.width, c.height) != size)
        {
            self.canvas.set_width(size.0);
            self.canvas.set_height(size.1);
            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: blit.format.remove_srgb_suffix(),
                width: size.0,
                height: size.1,
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 2,
                alpha_mode: wgpu::CompositeAlphaMode::Opaque,
                view_formats: vec![blit.format],
                color_space: wgpu::SurfaceColorSpace::Auto,
            };
            self.surface.configure(&gpu.device, &config);
            self.config = Some(config);
        }
        let wgpu::CurrentSurfaceTexture::Success(output) = self.surface.get_current_texture()
        else {
            return;
        };
        let target = output.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(blit.format),
            ..Default::default()
        });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blit"),
            layout: &blit.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(texture),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&blit.sampler),
                },
            ],
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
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
            pass.set_pipeline(&blit.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        gpu.queue.submit([encoder.finish()]);
        gpu.queue.present(output);
        self.stale = false;
    }
}

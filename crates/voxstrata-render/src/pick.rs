//! Picks: the nearest layer under a pixel of a view, and its point there.
//!
//! A slice's point is its plane's under the pixel, computed. The others are drawn again, each
//! alone and opaque, into a target of the view's size cut to the one pixel, and their depths
//! there read back: a volume's is that of its first opacity, a cutaway's that of its faces, a
//! mesh's that of its triangles. A FEM surface writes the cell of its triangle under the pixel
//! too, read back with the depths as the hit's item. The nearest depth wins.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use glam::{Mat4, Vec3, Vec4};

use crate::Gpu;
use crate::scene::{Layer, LayerId, LayerKind, SliceLayer};
use crate::volume::VolumeGrid;

/// What a pick found.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Hit {
    /// The layer.
    pub layer: LayerId,
    /// The point, world units.
    pub position: Vec3,
    /// The part of the layer: a FEM surface's cell, a piece of tubes; 0 for the others.
    pub item: u32,
    /// How far the point may lie from the layer's surface by the pick's own error, world units:
    /// of a point unprojected from the depth read back, that depth's float32 error carried
    /// along the ray (which grows with the camera's distance); 0 for a point computed (a
    /// slice's, a piece of tubes').
    pub error: f32,
}

/// The float32 steps of a depth read back that a pick's point may be off by: its rasterizer's
/// rounding of the depth it interpolates (measured at about 1.5 steps) with room to spare.
const DEPTH_STEPS: f32 = 8.0;

/// The format of the row of depths a pick reads back.
const PROBE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// Reads the depth of a pixel of a depth texture into a pixel of a row of them.
pub(crate) struct DepthProbe {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

impl DepthProbe {
    pub(crate) fn new(device: &wgpu::Device) -> DepthProbe {
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/depth_probe.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("depth probe"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("depth probe"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("depth probe"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(PROBE_FORMAT.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        DepthProbe { pipeline, layout }
    }

    /// The row of `n` depths a pick's layers are read into.
    pub(crate) fn row(&self, device: &wgpu::Device, n: u32) -> wgpu::Texture {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("pick depths"),
            size: wgpu::Extent3d {
                width: n,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PROBE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// Record the read of `depth` at `pixel` into pixel `i` of `row`.
    pub(crate) fn read(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        pixel: [u32; 2],
        row: &wgpu::TextureView,
        i: u32,
    ) {
        use wgpu::util::DeviceExt;
        let uniforms = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("depth probe"),
                contents: bytemuck::cast_slice(&[pixel[0], pixel[1], 0, 0]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("depth probe"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniforms.as_entire_binding(),
                },
            ],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth probe"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: row,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_viewport(i as f32, 0.0, 1.0, 1.0, 0.0, 1.0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[derive(Default)]
pub(crate) struct Mapped {
    done: Option<Result<(), wgpu::BufferAsyncError>>,
    waker: Option<Waker>,
}

/// A pick on its way: the depths of the layers drawn, being read back.
pub struct PickFuture {
    /// The device polled natively (the browser maps by itself).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    gpu: Option<Gpu>,
    readback: Option<(wgpu::Buffer, Arc<Mutex<Mapped>>)>,
    /// The layers whose depths the readback holds, in its order.
    drawn: Vec<LayerId>,
    /// The hits computed (slices): their depth and hit.
    computed: Vec<(f32, Hit)>,
    inverse: Mat4,
    ndc: [f32; 2],
}

impl PickFuture {
    /// A pick which found `hit`, at once.
    pub(crate) fn ready(hit: Option<Hit>) -> PickFuture {
        PickFuture {
            gpu: None,
            readback: None,
            drawn: Vec::new(),
            computed: hit.map(|h| (0.0, h)).into_iter().collect(),
            inverse: Mat4::IDENTITY,
            ndc: [0.0; 2],
        }
    }

    /// Add the hits computed (with their depths).
    pub(crate) fn set_computed(&mut self, computed: Vec<(f32, Hit)>) {
        self.computed = computed;
    }

    /// The pick, without waiting: none while the GPU has not answered.
    pub fn try_get(&mut self) -> Option<Option<Hit>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(gpu) = &self.gpu {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
        self.resolve()
    }

    fn resolve(&mut self) -> Option<Option<Hit>> {
        let mut found = self.computed.clone();
        if let Some((buffer, state)) = &self.readback {
            let done = state
                .lock()
                .expect("the pick's state is not poisoned")
                .done
                .take();
            match done {
                None => return None,
                Some(Err(_)) => {}
                Some(Ok(())) => {
                    {
                        let data = buffer
                            .slice(..)
                            .get_mapped_range()
                            .expect("the mapped range is readable");
                        let n = self.drawn.len();
                        let word = |at: usize| -> [u8; 4] {
                            data[at..at + 4].try_into().expect("four bytes")
                        };
                        for (i, &layer) in self.drawn.iter().enumerate() {
                            let depth = f32::from_le_bytes(word(4 * i));
                            let item = u32::from_le_bytes(word(4 * (n + i)));
                            if depth < 1.0 {
                                let (position, error) = unproject(self.inverse, self.ndc, depth);
                                found.push((
                                    depth,
                                    Hit {
                                        layer,
                                        position,
                                        item,
                                        error,
                                    },
                                ));
                            }
                        }
                    }
                    buffer.unmap();
                }
            }
            self.readback = None;
        }
        self.computed.clear();
        Some(
            found
                .into_iter()
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, hit)| hit),
        )
    }
}

impl Future for PickFuture {
    type Output = Option<Hit>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Hit>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(gpu) = &self.gpu {
            let _ = gpu.device.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            });
        }
        if let Some((_, state)) = &self.readback {
            let mut s = state.lock().expect("the pick's state is not poisoned");
            if s.done.is_none() {
                s.waker = Some(cx.waker().clone());
                return Poll::Pending;
            }
        }
        match self.resolve() {
            Some(hit) => Poll::Ready(hit),
            None => Poll::Pending,
        }
    }
}

/// The point at `depth` under the pixel at `ndc` of a view whose clip space `inverse` maps back
/// to the world, and how far off it may lie by the depth's float32 error ([`DEPTH_STEPS`] of
/// it either way along the ray, unprojected in float64).
fn unproject(inverse: Mat4, ndc: [f32; 2], depth: f32) -> (Vec3, f32) {
    let p = inverse * Vec4::new(ndc[0], ndc[1], depth, 1.0);
    let position = p.truncate() / p.w;
    let inverse = inverse.as_dmat4();
    let at = |d: f64| {
        let p = inverse * glam::DVec4::new(f64::from(ndc[0]), f64::from(ndc[1]), d, 1.0);
        p.truncate() / p.w
    };
    let d = f64::from(depth);
    let step = f64::from(DEPTH_STEPS) * f64::from(f32::EPSILON) * d.abs().max(f64::MIN_POSITIVE);
    let here = at(d);
    let error = at((d - step).max(0.0))
        .distance(here)
        .max(at(d + step).distance(here));
    let error = if error.is_finite() { error as f32 } else { 0.0 };
    (position, error)
}

/// The pixel's centre in normalized device coordinates, for a view of `size` px.
pub(crate) fn ndc(pixel: [u32; 2], size: (u32, u32)) -> [f32; 2] {
    [
        (pixel[0] as f32 + 0.5) / size.0 as f32 * 2.0 - 1.0,
        1.0 - (pixel[1] as f32 + 0.5) / size.1 as f32 * 2.0,
    ]
}

/// The point of `slice`'s plane (within `grid`'s box) under normalized device point `ndc` and
/// its depth, in the view of projection `view_proj`.
pub(crate) fn on_slice(
    slice: &SliceLayer,
    grid: &VolumeGrid,
    view_proj: Mat4,
    ndc: [f32; 2],
) -> Option<(f32, Vec3)> {
    let inverse = view_proj.inverse();
    let at = |z: f32| {
        let p = inverse * Vec4::new(ndc[0], ndc[1], z, 1.0);
        p.truncate() / p.w
    };
    let (near, far) = (at(0.0), at(1.0));
    let a = slice.axis as usize;
    let (lo, hi) = grid.bounds();
    let plane = slice.position.clamp(lo[a], hi[a]);
    let along = far[a] - near[a];
    if along.abs() < f32::EPSILON {
        return None;
    }
    let s = (plane - near[a]) / along;
    if !(0.0..=1.0).contains(&s) {
        return None;
    }
    let mut p = near + (far - near) * s;
    p[a] = plane;
    let inside = (0..3).all(|i| i == a || (lo[i]..=hi[i]).contains(&p[i]));
    let clip = view_proj * p.extend(1.0);
    inside.then_some((clip.z / clip.w, p))
}

/// `layer` as a pick draws it: opaque, so that it writes its depth.
pub(crate) fn opaque(layer: &Layer) -> Option<Layer> {
    let kind = match &layer.kind {
        LayerKind::Volume(v) => LayerKind::Volume(*v),
        LayerKind::Cutaway(c) => {
            let mut c = *c;
            c.opacity = 1.0;
            LayerKind::Cutaway(c)
        }
        LayerKind::Mesh(m) => {
            let mut m = *m;
            m.colour[3] = 1.0;
            LayerKind::Mesh(m)
        }
        LayerKind::Fem(f) => LayerKind::Fem(crate::FemLayer {
            opacity: 1.0,
            ..f.clone()
        }),
        // a slice's and tubes' points are computed on the CPU; a slide is never picked
        LayerKind::Slice(_)
        | LayerKind::Box(_)
        | LayerKind::Tubes(_)
        | LayerKind::Points(_)
        | LayerKind::Glyphs(_)
        | LayerKind::Lines(_)
        | LayerKind::Slide(_) => return None,
    };
    Some(Layer {
        id: layer.id,
        visible: true,
        kind,
    })
}

/// Map `buffer` for reading; its state for a [`PickFuture`].
pub(crate) fn map(buffer: &wgpu::Buffer) -> Arc<Mutex<Mapped>> {
    let state = Arc::new(Mutex::new(Mapped::default()));
    let callback = state.clone();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let mut s = callback.lock().expect("the pick's state is not poisoned");
        s.done = Some(r);
        if let Some(w) = s.waker.take() {
            w.wake();
        }
    });
    state
}

/// A pick of the layers `drawn`, read back into `buffer` (their depths, then their items), and
/// the slices' points `computed`.
pub(crate) fn pending(
    gpu: &Gpu,
    buffer: wgpu::Buffer,
    drawn: Vec<LayerId>,
    computed: Vec<(f32, Hit)>,
    inverse: Mat4,
    ndc: [f32; 2],
) -> PickFuture {
    let state = map(&buffer);
    PickFuture {
        gpu: Some(gpu.clone()),
        readback: Some((buffer, state)),
        drawn,
        computed,
        inverse,
        ndc,
    }
}

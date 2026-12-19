//! The renderer: draws views of a scene into textures it owns.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::{Gpu, Layer, LayerKind, RenderScene, View, ViewId};

/// The format of a view's colour texture: what hosts show and captures read.
pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The result of rendering a view.
#[derive(Debug, Clone)]
pub struct RenderedView {
    /// The view's colour texture ([`COLOR_FORMAT`]), for the host to show.
    pub texture: wgpu::TextureView,
    /// Whether it was drawn this time (false: nothing changed since the last frame).
    pub redrawn: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LineVertex {
    position: [f32; 3],
    color: [f32; 4],
}

/// What a view's texture last showed: the view and the layers it drew, compared by value.
#[derive(PartialEq)]
struct Drawn {
    view: View,
    layers: Vec<Layer>,
    size: (u32, u32),
}

struct ViewTarget {
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    size: (u32, u32),
    drawn: Option<Drawn>,
}

/// Draws the views of a [`RenderScene`].
pub struct Renderer {
    lines: wgpu::RenderPipeline,
    view_layout: wgpu::BindGroupLayout,
    targets: HashMap<ViewId, ViewTarget>,
}

impl Renderer {
    /// A renderer for a GPU.
    pub fn new(gpu: &Gpu) -> Renderer {
        let device = &gpu.device;
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("view uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lines"),
            bind_group_layouts: &[Some(&view_layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/lines.wgsl"));
        let lines = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lines"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<LineVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Renderer {
            lines,
            view_layout,
            targets: HashMap::new(),
        }
    }

    /// Draw `view` of `scene` at `size` pixels into the view's texture, unless nothing changed.
    ///
    /// # Panics
    /// If `scene` has no view `view`.
    pub fn render_view(
        &mut self,
        gpu: &Gpu,
        scene: &RenderScene,
        view: ViewId,
        size: (u32, u32),
    ) -> RenderedView {
        let v = scene
            .views
            .iter()
            .find(|v| v.id == view)
            .expect("the scene has the view");
        let layers: Vec<Layer> = v
            .layers
            .iter()
            .filter_map(|id| scene.layers.iter().find(|l| l.id == *id))
            .cloned()
            .collect();
        let drawn = Drawn {
            view: v.clone(),
            layers,
            size,
        };
        let size = (size.0.max(1), size.1.max(1));
        let target = self
            .targets
            .entry(view)
            .or_insert_with(|| ViewTarget::new(gpu, size));
        if target.size != size {
            *target = ViewTarget::new(gpu, size);
        }
        if target.drawn.as_ref() == Some(&drawn) {
            return RenderedView {
                texture: target.color_view.clone(),
                redrawn: false,
            };
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        draw(
            &self.lines,
            &self.view_layout,
            gpu,
            &mut encoder,
            target,
            &drawn,
        );
        gpu.queue.submit([encoder.finish()]);
        target.drawn = Some(drawn);
        RenderedView {
            texture: target.color_view.clone(),
            redrawn: true,
        }
    }

    /// Draw `view` and read it back as an image.
    pub async fn capture(
        &mut self,
        gpu: &Gpu,
        scene: &RenderScene,
        view: ViewId,
        size: (u32, u32),
    ) -> image::RgbaImage {
        self.render_view(gpu, scene, view, size);
        let target = &self.targets[&view];
        read_back(gpu, &target.color, target.size).await
    }
}

impl ViewTarget {
    fn new(gpu: &Gpu, size: (u32, u32)) -> ViewTarget {
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let texture = |label, format, usage| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let color = texture(
            "view colour",
            COLOR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let depth = texture(
            "view depth",
            DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        ViewTarget {
            color_view: color.create_view(&Default::default()),
            depth_view: depth.create_view(&Default::default()),
            color,
            size,
            drawn: None,
        }
    }
}

fn draw(
    lines: &wgpu::RenderPipeline,
    view_layout: &wgpu::BindGroupLayout,
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    target: &ViewTarget,
    drawn: &Drawn,
) {
    let aspect = drawn.size.0 as f32 / drawn.size.1.max(1) as f32;
    let view_proj = drawn.view.camera.view_proj(aspect);
    let uniforms = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("view uniforms"),
            contents: bytemuck::cast_slice(&view_proj.to_cols_array()),
            usage: wgpu::BufferUsages::UNIFORM,
        });
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("view uniforms"),
        layout: view_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniforms.as_entire_binding(),
        }],
    });
    let vertices: Vec<LineVertex> = drawn
        .layers
        .iter()
        .filter(|l| l.visible)
        .flat_map(line_vertices)
        .collect();
    let vertex_buffer = (!vertices.is_empty()).then(|| {
        gpu.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lines"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            })
    });
    let [r, g, b, a] = drawn.view.background.map(f64::from);
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("view"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &target.color_view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &target.depth_view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: wgpu::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    if let Some(buffer) = &vertex_buffer {
        pass.set_pipeline(lines);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        pass.draw(0..vertices.len() as u32, 0..1);
    }
}

/// The twelve edges of a box layer as a line list.
fn line_vertices(layer: &Layer) -> Vec<LineVertex> {
    match &layer.kind {
        LayerKind::Box(b) => {
            let corner = |i: usize| {
                [
                    if i & 1 == 0 { b.min.x } else { b.max.x },
                    if i & 2 == 0 { b.min.y } else { b.max.y },
                    if i & 4 == 0 { b.min.z } else { b.max.z },
                ]
            };
            let mut out = Vec::with_capacity(24);
            for i in 0..8usize {
                for bit in [1usize, 2, 4] {
                    if i & bit == 0 {
                        out.push(LineVertex {
                            position: corner(i),
                            color: b.color,
                        });
                        out.push(LineVertex {
                            position: corner(i | bit),
                            color: b.color,
                        });
                    }
                }
            }
            out
        }
    }
}

/// Read an RGBA8 texture back to the host.
async fn read_back(gpu: &Gpu, texture: &wgpu::Texture, size: (u32, u32)) -> image::RgbaImage {
    let (width, height) = size;
    let unpadded = width * 4;
    let padded =
        unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read back"),
        size: u64::from(padded) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("the GPU finishes the copy");
    rx.recv()
        .expect("the map callback ran")
        .expect("the buffer maps");
    let data = buffer
        .slice(..)
        .get_mapped_range()
        .expect("the mapped range is readable");
    let mut pixels = Vec::with_capacity((unpadded * height) as usize);
    for row in data.chunks(padded as usize) {
        pixels.extend_from_slice(&row[..unpadded as usize]);
    }
    drop(data);
    buffer.unmap();
    image::RgbaImage::from_raw(width, height, pixels).expect("the pixels fill the image")
}

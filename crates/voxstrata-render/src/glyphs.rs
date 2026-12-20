//! Lines of a width in pixels and arrows: pressure lines over their halo, flow lines and flow
//! arrows coloured by the speed. Their segments are uploaded with each draw (a view redraws only
//! when its scene changed).

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::{Camera, GlyphLayer, Gpu, LineColour, LinesLayer, Segment};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: [f32; 16],
    viewport: [f32; 4],
    colour: [f32; 4],
    look: [f32; 4],
    look2: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    a: [f32; 3],
    b: [f32; 3],
    value: f32,
}

/// The width of an arrow's strokes, px.
pub const ARROW_WIDTH_PX: f32 = 1.5;

/// The pipeline drawing segments.
pub(crate) struct Glyphs {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    colormaps: wgpu::TextureView,
    sampler: wgpu::Sampler,
}

/// One draw of segments: their colour, width and opacity.
struct Look {
    colour: LineColour,
    width_px: f32,
    opacity: f32,
}

impl Glyphs {
    pub(crate) fn new(gpu: &Gpu) -> Glyphs {
        let device = &gpu.device;
        let entry = |binding: u32, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glyphs"),
            entries: &[
                entry(
                    0,
                    wgpu::ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::ShaderStages::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glyphs"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/glyphs.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("glyphs"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Float32x3, 2 => Float32
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::renderer::DEPTH_FORMAT,
                depth_write_enabled: Some(false),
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
                    format: crate::COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("glyphs colour maps"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Glyphs {
            pipeline,
            layout,
            colormaps: crate::volume::gpu::colormap_texture(gpu),
            sampler,
        }
    }

    /// Draw the lines of `layer`: their halo, then them.
    pub(crate) fn draw_lines(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        layer: &LinesLayer,
        camera: &Camera,
        size: (u32, u32),
    ) {
        if layer.opacity <= 0.0 || layer.segments.is_empty() {
            return;
        }
        let instances: Vec<Instance> = layer.segments.iter().map(instance).collect();
        let buffer = upload(gpu, &instances);
        if let Some((colour, width_px)) = layer.halo {
            self.draw(
                gpu,
                pass,
                &buffer,
                instances.len(),
                &Look {
                    colour: LineColour::Fixed(colour),
                    width_px,
                    opacity: layer.opacity,
                },
                camera,
                size,
            );
        }
        self.draw(
            gpu,
            pass,
            &buffer,
            instances.len(),
            &Look {
                colour: layer.colour,
                width_px: layer.width_px,
                opacity: layer.opacity,
            },
            camera,
            size,
        );
    }

    /// Draw the arrows of `layer`.
    pub(crate) fn draw_arrows(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        layer: &GlyphLayer,
        camera: &Camera,
        size: (u32, u32),
    ) {
        if layer.opacity <= 0.0 || layer.arrows.is_empty() {
            return;
        }
        let instances: Vec<Instance> = layer
            .arrows
            .iter()
            .flat_map(|arrow| {
                arrow.strokes(layer.normal).map(|[a, b]| {
                    instance(&Segment {
                        a,
                        b,
                        value: arrow.speed,
                    })
                })
            })
            .collect();
        let buffer = upload(gpu, &instances);
        self.draw(
            gpu,
            pass,
            &buffer,
            instances.len(),
            &Look {
                colour: LineColour::Value {
                    scale: layer.scale,
                    colormap: layer.colormap,
                    from: layer.from,
                },
                width_px: ARROW_WIDTH_PX,
                opacity: layer.opacity,
            },
            camera,
            size,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        instances: &wgpu::Buffer,
        count: usize,
        look: &Look,
        camera: &Camera,
        size: (u32, u32),
    ) {
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let (colour, look4, look2) = match look.colour {
            LineColour::Fixed(c) => (c, [0.0; 4], [0.0; 4]),
            LineColour::Value {
                scale,
                colormap,
                from,
            } => {
                let [lo, hi] = scale.ends();
                (
                    [1.0; 4],
                    [1.0, if scale.is_log() { 1.0 } else { 0.0 }, lo, hi],
                    [colormap.row() as f32, from.clamp(0.0, 1.0), 0.0, 0.0],
                )
            }
        };
        let uniforms = Uniforms {
            view_proj: camera.view_proj(aspect).to_cols_array(),
            viewport: [
                size.0 as f32,
                size.1 as f32,
                look.width_px,
                look.opacity.clamp(0.0, 1.0),
            ],
            colour,
            look: look4,
            look2,
        };
        let buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("glyph uniforms"),
                contents: bytemuck::bytes_of(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glyphs"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.colormaps),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, instances.slice(..));
        pass.draw(0..6, 0..count as u32);
    }
}

fn instance(s: &Segment) -> Instance {
    Instance {
        a: s.a.to_array(),
        b: s.b.to_array(),
        value: s.value,
    }
}

fn upload(gpu: &Gpu, instances: &[Instance]) -> wgpu::Buffer {
    gpu.device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("glyph segments"),
            contents: bytemuck::cast_slice(instances),
            usage: wgpu::BufferUsages::VERTEX,
        })
}

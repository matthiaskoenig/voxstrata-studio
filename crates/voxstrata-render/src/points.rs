//! Points: the host's point sets on the GPU (the terminals of vessel trees), drawn as sphere
//! impostors of a size on the screen, coloured by their label, their value or one colour.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::{Camera, Gpu, Point, PointColour, PointsId, PointsLayer, Projection};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: [f32; 16],
    eye: [f32; 4],
    clip: [f32; 4],
    size: [f32; 4],
    view: [f32; 4],
    scale: [f32; 4],
    forward: [f32; 4],
    labels: [u32; 4],
    colours: [[f32; 4]; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    at: [f32; 3],
    label: u32,
    value: f32,
}

/// The most labels points are coloured by: a label from this index on is grey.
pub const MAX_LABELS: usize = 32;

/// A point set on the GPU.
struct PointSet {
    instances: Option<wgpu::Buffer>,
    count: u32,
}

/// The part of a layer of points a pass draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    /// An opaque layer's insides, the pixels each point covers whole, writing depth.
    Inside,
    /// An opaque layer's antialiased rims, once everything opaque is drawn (so they blend over
    /// what lies behind them, whenever it was drawn): their depth first, then the colour of
    /// the nearest rim at each pixel alone (a point behind another at one place leaves no ring).
    Rims,
    /// A see-through layer, whole, writing no depth.
    Whole,
}

/// The point sets the host added and the pipelines drawing them ([`Part`]).
pub(crate) struct Points {
    /// The insides, the rims' depth, the rims' colour, see-through.
    pipelines: [wgpu::RenderPipeline; 4],
    layout: wgpu::BindGroupLayout,
    colormaps: wgpu::TextureView,
    sampler: wgpu::Sampler,
    sets: HashMap<PointsId, PointSet>,
}

impl Points {
    pub(crate) fn new(gpu: &Gpu) -> Points {
        let device = &gpu.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("points"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("points"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/points.wgsl"));
        let buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: size_of::<Instance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32, 2 => Float32],
        })];
        let pipeline = |write: bool, entry: &str, colour: wgpu::ColorWrites| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("points"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_point"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: crate::renderer::DEPTH_FORMAT,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: crate::COLOR_FORMAT,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: colour,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("points colour maps"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Points {
            pipelines: [
                pipeline(true, "fs_inside", wgpu::ColorWrites::ALL),
                pipeline(true, "fs_edge", wgpu::ColorWrites::empty()),
                pipeline(false, "fs_edge", wgpu::ColorWrites::ALL),
                pipeline(false, "fs_point", wgpu::ColorWrites::ALL),
            ],
            layout,
            colormaps: crate::volume::gpu::colormap_texture(gpu),
            sampler,
            sets: HashMap::new(),
        }
    }

    /// Upload `points` as `id`, replacing the points of that id.
    pub(crate) fn add(&mut self, gpu: &Gpu, id: PointsId, points: &[Point]) {
        let instances: Vec<Instance> = points
            .iter()
            .map(|p| Instance {
                at: p.at.to_array(),
                label: p.label,
                value: p.value,
            })
            .collect();
        let buffer = (!instances.is_empty()).then(|| {
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("points"),
                    contents: bytemuck::cast_slice(&instances),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        });
        self.sets.insert(
            id,
            PointSet {
                instances: buffer,
                count: instances.len() as u32,
            },
        );
    }

    /// Forget points `id`; whether there were any.
    pub(crate) fn remove(&mut self, id: PointsId) -> bool {
        self.sets.remove(&id).is_some()
    }

    /// Whether `layer` is drawn see-through.
    pub(crate) fn see_through(layer: &PointsLayer) -> bool {
        layer.opacity < 1.0
    }

    /// Record `part` of `layer` into `pass`.
    pub(crate) fn draw(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        layer: &PointsLayer,
        part: Part,
        camera: &Camera,
        size: (u32, u32),
    ) {
        let Some(PointSet {
            instances: Some(instances),
            count,
        }) = self.sets.get(&layer.points)
        else {
            return;
        };
        if layer.opacity <= 0.0 || layer.radius_px <= 0.0 {
            return;
        }
        let (width, height) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let aspect = width / height;
        let forward = (camera.target - camera.eye).normalize_or_zero();
        let (eye, per_px) = match camera.projection {
            Projection::Perspective { fov_y, .. } => {
                (camera.eye.extend(1.0), 2.0 * (0.5 * fov_y).tan() / height)
            }
            Projection::Orthographic { height: h, .. } => (forward.extend(0.0), h / height),
        };
        let (by, row, log, ends, given) = match &layer.colour {
            PointColour::Label(colours) => (0.0, 0.0, false, [0.0, 1.0], colours.as_slice()),
            PointColour::Value { scale, colormap } => (
                1.0,
                colormap.row() as f32,
                scale.is_log(),
                scale.ends(),
                &[][..],
            ),
            PointColour::One(colour) => (2.0, 0.0, false, [0.0, 1.0], std::slice::from_ref(colour)),
        };
        let mut colours = [[0.25, 0.25, 0.25, 1.0]; MAX_LABELS];
        for (c, g) in colours.iter_mut().zip(given) {
            *c = *g;
        }
        let uniforms = Uniforms {
            view_proj: camera.view_proj(aspect).to_cols_array(),
            eye: eye.to_array(),
            clip: layer.clip.map_or([0.0; 4], |c| c.half_space()),
            size: [
                layer.radius_px,
                per_px,
                if layer.clip.is_some() { 1.0 } else { 0.0 },
                layer.opacity.min(1.0),
            ],
            view: [2.0 / width, 2.0 / height, by, row],
            scale: [if log { 1.0 } else { 0.0 }, ends[0], ends[1], 0.0],
            forward: forward.extend(0.0).to_array(),
            labels: [layer.labels_shown, 0, 0, 0],
            colours,
        };
        let buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("point uniforms"),
                contents: bytemuck::bytes_of(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("points"),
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
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, instances.slice(..));
        let pipelines: &[wgpu::RenderPipeline] = match part {
            Part::Inside => &self.pipelines[..1],
            Part::Rims => &self.pipelines[1..3],
            Part::Whole => &self.pipelines[3..],
        };
        for pipeline in pipelines {
            pass.set_pipeline(pipeline);
            pass.draw(0..6, 0..*count);
        }
    }
}

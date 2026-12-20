//! Meshes: the host's triangles on the GPU, drawn in one colour per layer.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::{Camera, Gpu, MeshId, MeshLayer, Projection, TriMesh};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: [f32; 16],
    eye: [f32; 4],
    colour: [f32; 4],
    clip: [f32; 4],
    flags: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
}

/// A mesh on the GPU: its vertices and triangles (none for an empty mesh).
struct GpuMesh {
    buffers: Option<(wgpu::Buffer, wgpu::Buffer)>,
    indices: u32,
}

/// The meshes the host added and the pipelines drawing them: opaque (writing depth) and
/// see-through (under the depth of what is opaque, writing none).
pub(crate) struct Meshes {
    opaque: wgpu::RenderPipeline,
    blended: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    meshes: HashMap<MeshId, GpuMesh>,
}

impl Meshes {
    pub(crate) fn new(gpu: &Gpu) -> Meshes {
        let device = &gpu.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mesh"),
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
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/mesh.wgsl"));
        let pipeline = |write: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(if write { "mesh" } else { "mesh see-through" }),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                    })],
                },
                primitive: Default::default(),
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
            })
        };
        Meshes {
            opaque: pipeline(true),
            blended: pipeline(false),
            layout,
            meshes: HashMap::new(),
        }
    }

    /// Upload `mesh` as `id`, replacing the mesh of that id.
    pub(crate) fn add(&mut self, gpu: &Gpu, id: MeshId, mesh: &TriMesh) {
        let indices = mesh.indices.len() as u32;
        let buffers = (indices > 0).then(|| {
            let vertices: Vec<Vertex> = mesh
                .positions
                .iter()
                .enumerate()
                .map(|(i, &position)| Vertex {
                    position,
                    normal: mesh.normals.get(i).copied().unwrap_or([0.0; 3]),
                })
                .collect();
            let vertex = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh vertices"),
                    contents: bytemuck::cast_slice(&vertices),
                    usage: wgpu::BufferUsages::VERTEX,
                });
            let index = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh triangles"),
                    contents: bytemuck::cast_slice(&mesh.indices),
                    usage: wgpu::BufferUsages::INDEX,
                });
            (vertex, index)
        });
        self.meshes.insert(id, GpuMesh { buffers, indices });
    }

    /// Forget mesh `id`; whether there was one.
    pub(crate) fn remove(&mut self, id: MeshId) -> bool {
        self.meshes.remove(&id).is_some()
    }

    /// Whether `layer` is drawn see-through.
    pub(crate) fn see_through(layer: &MeshLayer) -> bool {
        layer.colour[3] < 1.0
    }

    /// Record `layer` into `pass` (opaque or see-through by its colour's alpha).
    pub(crate) fn draw(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        layer: &MeshLayer,
        camera: &Camera,
        size: (u32, u32),
    ) {
        let Some(GpuMesh {
            buffers: Some((vertex, index)),
            indices,
        }) = self.meshes.get(&layer.mesh)
        else {
            return;
        };
        if layer.colour[3] <= 0.0 {
            return;
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let [r, g, b, a] = layer.colour;
        let eye = match camera.projection {
            Projection::Perspective { .. } => camera.eye.extend(1.0),
            Projection::Orthographic { .. } => {
                (camera.target - camera.eye).normalize_or_zero().extend(0.0)
            }
        };
        let uniforms = Uniforms {
            view_proj: camera.view_proj(aspect).to_cols_array(),
            eye: eye.to_array(),
            colour: [r * a, g * a, b * a, a],
            clip: layer.clip.map_or([0.0; 4], |c| c.half_space()),
            flags: [
                if layer.clip.is_some() { 1.0 } else { 0.0 },
                if layer.lit { 1.0 } else { 0.0 },
                0.0,
                0.0,
            ],
        };
        let buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh uniforms"),
                contents: bytemuck::bytes_of(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });
        pass.set_pipeline(if Self::see_through(layer) {
            &self.blended
        } else {
            &self.opaque
        });
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, vertex.slice(..));
        pass.set_index_buffer(index.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..*indices, 0, 0..1);
    }
}

//! The cutaway: the faces of the part of a volume's grid a clip keeps, drawn from the bricks of
//! the atlas with depth, so that what lies inside the part kept is hidden by them.

use bytemuck::{Pod, Zeroable};

use crate::volume::gpu::{Volumes, drawable_range};
use crate::{Camera, CutawayLayer, Gpu, Projection, Scale};

const MAX_LEVELS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    inv_view_proj: [f32; 16],
    view_proj: [f32; 16],
    eye: [f32; 4],
    origin: [f32; 4],
    dims: [u32; 4],
    atlas: [u32; 4],
    clip: [f32; 4],
    look: [f32; 4],
    scale: [f32; 4],
    lod: [f32; 4],
    lumen: [f32; 4],
    levels: [[u32; 4]; MAX_LEVELS],
}

/// The cutaway pipeline, over the bricks' bind group of [`Volumes`].
pub(crate) struct Cutaways {
    pipeline: wgpu::RenderPipeline,
}

impl Cutaways {
    pub(crate) fn new(gpu: &Gpu, volumes: &Volumes) -> Cutaways {
        let device = &gpu.device;
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cutaway"),
            bind_group_layouts: &[Some(volumes.layout())],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/cutaway.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cutaway"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::renderer::DEPTH_FORMAT,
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
                    format: crate::COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Cutaways { pipeline }
    }

    /// Record `layer` into `pass`.
    pub(crate) fn draw(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        volumes: &mut Volumes,
        layer: &CutawayLayer,
        camera: &Camera,
        size: (u32, u32),
    ) {
        let Some(g) = volumes.grid(layer.volume).copied() else {
            return;
        };
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let view_proj = camera.view_proj(aspect);
        let mut levels = [[0u32; 4]; MAX_LEVELS];
        for l in 0..g.levels.min(MAX_LEVELS as u32) {
            let [bx, by, bz] = g.bricks(l);
            levels[l as usize] = [bx, by, bz, g.level_offset(l)];
        }
        let (perspective, ppu) = match camera.projection {
            Projection::Perspective { fov_y, .. } => {
                (1.0, size.1 as f32 / (2.0 * (fov_y / 2.0).tan()))
            }
            Projection::Orthographic { height, .. } => {
                (0.0, size.1 as f32 / height.abs().max(1e-12))
            }
        };
        let slots = volumes.slots();
        let [lo, hi] = match layer.scale {
            Scale::Linear { lo, hi } => drawable_range([lo, hi]),
            Scale::Log { lo, hi } => [lo, hi],
        };
        let [r, gr, b, a] = layer.lumen_grey;
        let uniforms = Uniforms {
            inv_view_proj: view_proj.inverse().to_cols_array(),
            view_proj: view_proj.to_cols_array(),
            eye: camera.eye.extend(perspective).to_array(),
            origin: g.origin.extend(g.voxel_size).to_array(),
            dims: [g.dims[0], g.dims[1], g.dims[2], g.levels],
            atlas: [slots[0], slots[1], slots[2], g.page_count()],
            clip: layer.clip.map_or([0.0; 4], |c| c.half_space()),
            look: [
                lo,
                hi,
                layer.colormap.row() as f32,
                if layer.clip.is_some() { 1.0 } else { 0.0 },
            ],
            scale: [
                if layer.scale.is_log() { 1.0 } else { 0.0 },
                g.value_offset,
                1.0 / g.value_scale,
                if layer.edges { 1.0 } else { 0.0 },
            ],
            lod: [
                volumes.lod_bias(layer.volume),
                ppu,
                size.0 as f32,
                size.1.max(1) as f32,
            ],
            lumen: [r * a, gr * a, b * a, a],
            levels,
        };
        let Some(bind_group) = volumes.bind(gpu, layer.volume, bytemuck::bytes_of(&uniforms))
        else {
            return;
        };
        volumes.feedback_drawn(layer.volume);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

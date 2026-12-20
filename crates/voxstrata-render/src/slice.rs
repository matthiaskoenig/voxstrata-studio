//! Slices: a plane across a volume, its voxels drawn flat from the bricks of the atlas.

use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};

use crate::volume::gpu::Volumes;
use crate::volume::{BrickKey, CORE, VolumeGrid};
use crate::{Camera, Gpu, Projection, Scale, SliceLayer};

const MAX_LEVELS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    inv_view_proj: [f32; 16],
    origin: [f32; 4],
    dims: [u32; 4],
    atlas: [u32; 4],
    plane: [f32; 4],
    look: [f32; 4],
    scale: [f32; 4],
    levels: [[u32; 4]; MAX_LEVELS],
}

/// The slice pipeline, over the bricks' bind group of [`Volumes`].
pub(crate) struct Slices {
    pipeline: wgpu::RenderPipeline,
}

impl Slices {
    pub(crate) fn new(gpu: &Gpu, volumes: &Volumes) -> Slices {
        let device = &gpu.device;
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("slice"),
            bind_group_layouts: &[Some(volumes.layout())],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/slice.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("slice"),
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
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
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
        Slices { pipeline }
    }

    /// Record `layer` into `pass`.
    pub(crate) fn draw(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        volumes: &Volumes,
        layer: &SliceLayer,
        camera: &Camera,
        size: (u32, u32),
    ) {
        let Some(g) = volumes.grid(layer.volume).copied() else {
            return;
        };
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let mut levels = [[0u32; 4]; MAX_LEVELS];
        for l in 0..g.levels.min(MAX_LEVELS as u32) {
            let [bx, by, bz] = g.bricks(l);
            levels[l as usize] = [bx, by, bz, g.level_offset(l)];
        }
        let slots = volumes.slots();
        let [lo, hi] = layer.scale.ends();
        let uniforms = Uniforms {
            inv_view_proj: camera.view_proj(aspect).inverse().to_cols_array(),
            origin: g.origin.extend(g.voxel_size).to_array(),
            dims: [g.dims[0], g.dims[1], g.dims[2], g.levels],
            atlas: [slots[0], slots[1], slots[2], g.page_count()],
            plane: [
                layer.axis.index() as f32,
                clamp_position(&g, layer),
                f32::from(layer.level),
                pixels_per_unit(camera, size),
            ],
            look: {
                let [lo, hi] = match layer.scale {
                    Scale::Linear { .. } => crate::volume::gpu::drawable_range([lo, hi]),
                    Scale::Log { .. } => [lo, hi],
                };
                [lo, hi, layer.colormap.row() as f32, layer.opacity]
            },
            scale: [
                if layer.scale.is_log() { 1.0 } else { 0.0 },
                g.value_offset,
                1.0 / g.value_scale,
                if layer.edges { 1.0 } else { 0.0 },
            ],
            levels,
        };
        let Some(bind_group) = volumes.bind(gpu, layer.volume, bytemuck::bytes_of(&uniforms))
        else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The position of `layer` within the grid's bounds along its axis.
fn clamp_position(g: &VolumeGrid, layer: &SliceLayer) -> f32 {
    let (lo, hi) = g.bounds();
    let a = layer.axis.index();
    layer.position.clamp(lo[a], hi[a])
}

/// Pixels per world unit at the camera's target.
pub(crate) fn pixels_per_unit(camera: &Camera, size: (u32, u32)) -> f32 {
    match camera.projection {
        Projection::Perspective { fov_y, .. } => {
            let distance = (camera.target - camera.eye).length().max(1e-6);
            size.1 as f32 / (2.0 * distance * (fov_y / 2.0).tan())
        }
        Projection::Orthographic { height, .. } => size.1 as f32 / height.abs().max(1e-12),
    }
}

/// The bricks of `layer.level` on the part of the plane `camera` sees in a view of `size`, along
/// the plane's two axes in turn (the bricks the slice draws where every one is in the atlas).
pub fn plane_bricks(
    g: &VolumeGrid,
    camera: &Camera,
    size: (u32, u32),
    layer: &SliceLayer,
) -> Vec<BrickKey> {
    let a = layer.axis.index();
    let [u, v] = layer.axis.in_plane();
    let (lo, hi) = g.bounds();
    let position = clamp_position(g, layer);
    let aspect = size.0 as f32 / size.1.max(1) as f32;
    let inv = camera.view_proj(aspect).inverse();
    // the view's corners on the plane; the whole grid where a ray misses it
    let mut min = [lo[u], lo[v]];
    let mut max = [hi[u], hi[v]];
    let corners: Option<Vec<Vec3>> = [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]]
        .iter()
        .map(|&[x, y]| {
            let near = inv * Vec4::new(x, y, 0.0, 1.0);
            let far = inv * Vec4::new(x, y, 1.0, 1.0);
            let ro = near.truncate() / near.w;
            let rd = far.truncate() / far.w - ro;
            (rd[a].abs() > 1e-20).then(|| ro + rd * ((position - ro[a]) / rd[a]))
        })
        .collect();
    if let Some(corners) = corners {
        let fold = |axis: usize, f: fn(f32, f32) -> f32| {
            corners.iter().map(|p| p[axis]).fold(corners[0][axis], f)
        };
        min = [fold(u, f32::min).max(lo[u]), fold(v, f32::min).max(lo[v])];
        max = [fold(u, f32::max).min(hi[u]), fold(v, f32::max).min(hi[v])];
    }
    if min[0] >= max[0] || min[1] >= max[1] {
        return Vec::new();
    }
    let level = layer.level.min(g.levels.saturating_sub(1) as u8);
    let size = g.voxel_size_at(level.into());
    let dims = g.level_dims(level.into());
    let voxel = |axis: usize, x: f32| {
        (((x - g.origin[axis]) / size).floor().max(0.0) as u32).min(dims[axis] - 1)
    };
    let along = voxel(a, position) / CORE;
    let (u0, u1) = (voxel(u, min[0]) / CORE, voxel(u, max[0]) / CORE);
    let (v0, v1) = (voxel(v, min[1]) / CORE, voxel(v, max[1]) / CORE);
    let mut keys = Vec::new();
    for j in v0..=v1 {
        for i in u0..=u1 {
            let mut brick = [0; 3];
            brick[a] = along;
            brick[u] = i;
            brick[v] = j;
            keys.push(BrickKey {
                time: layer.time,
                level,
                brick,
            });
        }
    }
    keys
}

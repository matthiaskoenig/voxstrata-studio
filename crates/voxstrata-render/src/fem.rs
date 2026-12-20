//! FEM surfaces: the host's triangles of a mesh's boundary or of a cut on the GPU, their values
//! replaced per time, drawn by one pass that pulls each triangle from storage buffers (its cell,
//! its tags, which of its sides carry an edge) and colours it by P1 or cell values; and picked by
//! the same pass writing the cell under the pixel.

use std::collections::{HashMap, HashSet};

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::{
    Camera, EdgeStyle, FEM_TAGS, FemGeometry, FemId, FemLayer, FemValues, Gpu, Projection, Side,
};

/// The format of the target a pick writes the cell under its pixel into.
pub(crate) const PICK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;

/// The colour of a tag past those given (linear).
const NO_TAG: [f32; 4] = [0.25, 0.25, 0.25, 1.0];

/// The bit of a triangle that is a wall inside the mesh (fem.wgsl's `WALL`); bits 0 to 2 mark
/// the sides which are edges of the geometry, bits 3 to 5 the sides of this triangle alone.
const WALL: u32 = 1 << 6;

/// The `FLAG_*` bits of fem.wgsl.
const FLAG_CLIP: u32 = 1;
const FLAG_CLIP_KEEPS_PLANE: u32 = 2;
const FLAG_LIT: u32 = 4;
const FLAG_LOG: u32 = 8;
const FLAG_TINT: u32 = 16;
const FLAG_PER_CELL: u32 = 32;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: [f32; 16],
    eye: [f32; 4],
    clip: [f32; 4],
    missing: [f32; 4],
    look: [f32; 4],
    viewport: [f32; 4],
    flags: [u32; 4],
    tags: [[f32; 4]; FEM_TAGS as usize],
}

/// The values of a surface on the GPU.
struct Values {
    buffer: wgpu::Buffer,
    /// The number of values (the buffer holds at least one, for a binding).
    len: u32,
    per_cell: bool,
}

/// A surface on the GPU: its positions, its triangles (three positions and the cell each), their
/// tags and side bits, and its values.
struct Surface {
    positions: wgpu::Buffer,
    triangles: wgpu::Buffer,
    info: wgpu::Buffer,
    count: u32,
    values: Values,
}

impl Surface {
    /// The bytes of its data on the GPU.
    fn bytes(&self) -> u64 {
        self.positions.size()
            + self.triangles.size()
            + self.info.size()
            + 4 * u64::from(self.values.len)
    }
}

/// The FEM surfaces the host added and the pipelines drawing them: opaque (writing depth),
/// see-through (under the depth of what is opaque, writing none: the faces turned away first,
/// then those turned to the camera, so that a closed surface shows its far side under its near
/// one) and for picks (writing the cell).
pub(crate) struct Fems {
    opaque: wgpu::RenderPipeline,
    blended: [wgpu::RenderPipeline; 2],
    pick: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    colormaps: wgpu::TextureView,
    sampler: wgpu::Sampler,
    surfaces: HashMap<FemId, Surface>,
}

impl Fems {
    pub(crate) fn new(gpu: &Gpu) -> Fems {
        let device = &gpu.device;
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fem"),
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
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                storage(3),
                storage(4),
                storage(5),
                storage(6),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fem"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/fem.wgsl"));
        let pipeline = |label,
                        write: bool,
                        cull: Option<wgpu::Face>,
                        target: wgpu::ColorTargetState,
                        fragment| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                // opaque, both sides: a clip opens the boundary onto its inside (walls cull
                // their back in the shader)
                primitive: wgpu::PrimitiveState {
                    cull_mode: cull,
                    ..Default::default()
                },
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
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(target)],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let colour = wgpu::ColorTargetState {
            format: crate::COLOR_FORMAT,
            blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fem colour maps"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Fems {
            opaque: pipeline("fem", true, None, colour.clone(), "fs_main"),
            blended: [wgpu::Face::Front, wgpu::Face::Back].map(|cull| {
                pipeline(
                    "fem see-through",
                    false,
                    Some(cull),
                    colour.clone(),
                    "fs_main",
                )
            }),
            pick: pipeline("fem pick", true, None, PICK_FORMAT.into(), "fs_pick"),
            layout,
            colormaps: crate::volume::gpu::colormap_texture(gpu),
            sampler,
            surfaces: HashMap::new(),
        }
    }

    /// Upload `geometry` as `id`, replacing the surface of that id and its values (missing
    /// until given).
    ///
    /// # Panics
    /// If a triangle names a position past those given, if `cell_of` (or `tags`, unless empty)
    /// has not one entry per triangle, or if a buffer exceeds the device's limits.
    pub(crate) fn add(&mut self, gpu: &Gpu, id: FemId, geometry: &FemGeometry) {
        let n = geometry.triangles.len();
        assert_eq!(
            geometry.cell_of.len(),
            n,
            "a FEM surface has a cell per triangle"
        );
        assert!(
            geometry.tags.is_empty() || geometry.tags.len() == n,
            "a FEM surface has tags per triangle or none"
        );
        let vertices = geometry.positions.len();
        assert!(
            geometry
                .triangles
                .iter()
                .flatten()
                .all(|&i| (i as usize) < vertices),
            "a FEM triangle names a position past the {vertices} given"
        );
        if n == 0 {
            self.surfaces.remove(&id);
            return;
        }
        let triangles: Vec<[u32; 4]> = geometry
            .triangles
            .iter()
            .zip(&geometry.cell_of)
            .map(|(t, &cell)| [t[0], t[1], t[2], cell])
            .collect();
        let info: Vec<[u32; 2]> = side_bits(geometry)
            .into_iter()
            .enumerate()
            .map(|(t, bits)| [geometry.tags.get(t).copied().unwrap_or(0), bits])
            .collect();
        let limit = storage_limit(gpu);
        let buffer = |label: &str, contents: &[u8]| {
            assert!(
                contents.len() as u64 <= limit,
                "the FEM {label} take {} bytes, past the device's {limit}",
                contents.len()
            );
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage: wgpu::BufferUsages::STORAGE,
                })
        };
        let surface = Surface {
            positions: buffer("fem positions", bytemuck::cast_slice(&geometry.positions)),
            triangles: buffer("fem triangles", bytemuck::cast_slice(&triangles)),
            info: buffer("fem triangle bits", bytemuck::cast_slice(&info)),
            count: n as u32,
            values: Values::new(gpu, &[], false),
        };
        self.surfaces.insert(id, surface);
    }

    /// Give surface `id` the values `values` (a value past those given is missing).
    pub(crate) fn set_values(&mut self, gpu: &Gpu, id: FemId, values: FemValues<'_>) {
        let Some(surface) = self.surfaces.get_mut(&id) else {
            return;
        };
        let (values, per_cell) = match values {
            FemValues::Nodal(v) => (v, false),
            FemValues::PerCell(v) => (v, true),
        };
        let old = &surface.values;
        if old.len as usize == values.len() && !values.is_empty() {
            gpu.queue
                .write_buffer(&old.buffer, 0, bytemuck::cast_slice(values));
            surface.values.per_cell = per_cell;
        } else {
            surface.values = Values::new(gpu, values, per_cell);
        }
    }

    /// Forget surface `id`; whether there was one.
    pub(crate) fn remove(&mut self, id: FemId) -> bool {
        self.surfaces.remove(&id).is_some()
    }

    /// The bytes the surfaces hold on the GPU.
    pub(crate) fn bytes(&self) -> u64 {
        self.surfaces.values().map(Surface::bytes).sum()
    }

    /// Whether `layer` is drawn see-through.
    pub(crate) fn see_through(layer: &FemLayer) -> bool {
        layer.opacity < 1.0
    }

    /// Record `layer` into `pass`: opaque or see-through by its opacity, or for a pick (into a
    /// [`PICK_FORMAT`] target).
    pub(crate) fn draw(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        layer: &FemLayer,
        camera: &Camera,
        size: (u32, u32),
        pick: bool,
    ) {
        let Some(surface) = self.surfaces.get(&layer.fem) else {
            return;
        };
        if layer.opacity <= 0.0 {
            return;
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let eye = match camera.projection {
            Projection::Perspective { .. } => camera.eye.extend(1.0),
            Projection::Orthographic { .. } => {
                (camera.target - camera.eye).normalize_or_zero().extend(0.0)
            }
        };
        let mut tags = [NO_TAG; FEM_TAGS as usize];
        for (c, given) in tags.iter_mut().zip(&layer.tag_colours) {
            *c = *given;
        }
        let bit = |on: bool, flag: u32| if on { flag } else { 0 };
        let flags = bit(layer.clip.is_some(), FLAG_CLIP)
            | bit(
                layer.clip.is_some_and(|c| c.keep == Side::Above),
                FLAG_CLIP_KEEPS_PLANE,
            )
            | bit(layer.lit, FLAG_LIT)
            | bit(layer.scale.is_log(), FLAG_LOG)
            | bit(layer.tag_tint, FLAG_TINT)
            | bit(surface.values.per_cell, FLAG_PER_CELL);
        let [lo, hi] = layer.scale.ends();
        let uniforms = Uniforms {
            view_proj: camera.view_proj(aspect).to_cols_array(),
            eye: eye.to_array(),
            clip: layer.clip.map_or([0.0; 4], |c| c.half_space()),
            missing: layer.missing,
            look: [lo, hi, layer.colormap.row() as f32, layer.opacity.min(1.0)],
            viewport: [size.0 as f32, size.1 as f32, 0.0, 0.0],
            flags: [
                flags,
                layer.tags_shown,
                match layer.edges {
                    EdgeStyle::Off => 0,
                    EdgeStyle::Boundary => 1,
                    EdgeStyle::All => 2,
                },
                surface.values.len,
            ],
            tags,
        };
        let buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fem uniforms"),
                contents: bytemuck::bytes_of(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fem"),
            layout: &self.layout,
            entries: &[
                entry(0, buffer.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&self.colormaps)),
                entry(2, wgpu::BindingResource::Sampler(&self.sampler)),
                entry(3, surface.positions.as_entire_binding()),
                entry(4, surface.triangles.as_entire_binding()),
                entry(5, surface.info.as_entire_binding()),
                entry(6, surface.values.buffer.as_entire_binding()),
            ],
        });
        pass.set_bind_group(0, &bind_group, &[]);
        let pipelines: &[wgpu::RenderPipeline] = if pick {
            std::slice::from_ref(&self.pick)
        } else if Self::see_through(layer) {
            &self.blended
        } else {
            std::slice::from_ref(&self.opaque)
        };
        for pipeline in pipelines {
            pass.set_pipeline(pipeline);
            pass.draw(0..3 * surface.count, 0..1);
        }
    }
}

impl Values {
    /// `values` on the GPU (a buffer of one missing value for none: a binding is never empty).
    ///
    /// # Panics
    /// If they exceed the device's limits.
    fn new(gpu: &Gpu, values: &[f32], per_cell: bool) -> Values {
        let limit = storage_limit(gpu);
        assert!(
            4 * values.len() as u64 <= limit,
            "the FEM values take {} bytes, past the device's {limit}",
            4 * values.len()
        );
        let contents: &[f32] = if values.is_empty() {
            &[f32::NAN]
        } else {
            values
        };
        let buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("fem values"),
                contents: bytemuck::cast_slice(contents),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            });
        Values {
            buffer,
            len: values.len() as u32,
            per_cell,
        }
    }
}

/// The most bytes a storage buffer of the device binds.
fn storage_limit(gpu: &Gpu) -> u64 {
    let limits = &gpu.caps.limits;
    limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size)
}

/// Per triangle of `geometry`: bit `k` where its side `k` (opposite corner `k`) is one of the
/// geometry's edges, bit `3 + k` where no other triangle has that side, and [`WALL`] for a wall
/// inside the mesh.
fn side_bits(geometry: &FemGeometry) -> Vec<u32> {
    let key = |a: u32, b: u32| if a < b { (a, b) } else { (b, a) };
    let side = |t: &[u32; 3], k: usize| key(t[(k + 1) % 3], t[(k + 2) % 3]);
    let edges: HashSet<(u32, u32)> = geometry.edges.iter().map(|e| key(e[0], e[1])).collect();
    let mut shared: HashMap<(u32, u32), u32> = HashMap::with_capacity(geometry.triangles.len() * 2);
    for t in &geometry.triangles {
        for k in 0..3 {
            *shared.entry(side(t, k)).or_default() += 1;
        }
    }
    geometry
        .triangles
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut bits = if i as u64 >= u64::from(geometry.boundary) {
                WALL
            } else {
                0
            };
            for k in 0..3 {
                let s = side(t, k);
                if edges.contains(&s) {
                    bits |= 1 << k;
                }
                if shared[&s] == 1 {
                    bits |= 1 << (3 + k);
                }
            }
            bits
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_side_knows_whether_it_is_an_edge_and_whether_it_is_shared() {
        // two triangles sharing the side 0-2; the outline given is 0-1 and 2-3; the second
        // triangle is a wall
        let geometry = FemGeometry {
            positions: vec![[0.0; 3]; 4],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            cell_of: vec![0, 1],
            tags: vec![0, 1],
            boundary: 1,
            edges: vec![[1, 0], [2, 3]],
        };
        let bits = side_bits(&geometry);
        // triangle 0: side 0 is 1-2 (alone), side 1 is 2-0 (shared), side 2 is 0-1 (an edge,
        // alone)
        assert_eq!(bits[0], 1 << 2 | 1 << 3 | 1 << 5);
        // triangle 1: side 0 is 2-3 (an edge, alone), side 1 is 3-0 (alone), side 2 is 0-2
        assert_eq!(bits[1], WALL | 1 | 1 << 3 | 1 << 4);
    }
}

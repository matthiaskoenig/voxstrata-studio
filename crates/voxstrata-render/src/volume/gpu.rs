//! The GPU side of volumes: the brick atlas, the page tables, the feedback of missing bricks and
//! the ray-marching pass.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use bytemuck::{Pod, Zeroable};

use super::{BRICK, BrickKey, SlotAllocator, VolumeGrid};
use crate::renderer::COLOR_FORMAT;
use crate::{Budgets, Camera, Colormap, Gpu, Scale, VolumeId, VolumeLayer, VolumeMode};

const BRICK_TEXELS: u64 = (BRICK as u64) * (BRICK as u64) * (BRICK as u64);
/// Bytes of one brick in the atlas (r16float).
pub const BRICK_BYTES: u64 = BRICK_TEXELS * 2;
const MAX_LEVELS: usize = 16;
/// Feedback bits per page: the rays wanted the brick and it was missing.
const MISSING: u32 = 1;
/// Feedback bits per page: the rays sampled the brick.
const USED: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    inv_view_proj: [f32; 16],
    eye: [f32; 4],
    origin: [f32; 4],
    dims: [u32; 4],
    atlas: [u32; 4],
    params: [f32; 4],
    shading: [f32; 4],
    lod: [f32; 4],
    // x: 1 log, 0 linear; y: the value offset; z: 1 / the value scale (value = texel * z + y)
    scale: [f32; 4],
    // the half-space a clip keeps (m . p <= c)
    clip: [f32; 4],
    view_proj: [f32; 16],
    flat: [f32; 4],
    levels: [[u32; 4]; MAX_LEVELS],
}

/// One registered volume: its grid, the page table of the time shown and the feedback of the
/// bricks the rays missed.
struct VolumeState {
    grid: VolumeGrid,
    page_time: u32,
    pages: Vec<u32>,
    ranges: Vec<[f32; 2]>,
    page_buffer: wgpu::Buffer,
    range_buffer: wgpu::Buffer,
    feedback: wgpu::Buffer,
    readback: wgpu::Buffer,
    /// Set by the map callback: [`MAP_WAITING`], [`MAP_READY`] or [`MAP_FAILED`].
    readback_ready: Arc<AtomicU8>,
    readback_pending: bool,
    feedback_written: bool,
    /// The upload generation of the last frame written into the feedback, of the frames being
    /// read back, and of the feedback last read.
    written_generation: u64,
    readback_generation: u64,
    read_generation: u64,
    /// The pages the rays wanted but did not find, from the last feedback read.
    misses: Vec<u32>,
    /// Levels added to the one whose voxel is a pixel, raised while the bricks the view needs
    /// outgrow the atlas.
    lod_bias: f32,
}

/// The atlas, the pipeline and the registered volumes.
pub(crate) struct Volumes {
    pipeline: wgpu::RenderPipeline,
    blit: wgpu::RenderPipeline,
    blit_layout: wgpu::BindGroupLayout,
    layout: wgpu::BindGroupLayout,
    atlas: wgpu::Texture,
    atlas_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    colormaps: wgpu::TextureView,
    /// Bricks per atlas axis.
    slots: [u32; 3],
    allocator: SlotAllocator<(VolumeId, BrickKey)>,
    /// Feedback mappings the device refused (each is asked for again).
    failed_maps: u64,
    /// The value range of every resident brick (for skipping transparent bricks).
    brick_ranges: HashMap<(VolumeId, BrickKey), [f32; 2]>,
    volumes: HashMap<VolumeId, VolumeState>,
    /// The renderer's upload generation of the frame being drawn.
    pub(crate) generation: u64,
}

impl Volumes {
    pub(crate) fn new(gpu: &Gpu, budgets: &Budgets) -> Volumes {
        let device = &gpu.device;
        let slots = atlas_slots(
            budgets.gpu_atlas_bytes,
            gpu.caps.limits.max_texture_dimension_3d,
        );
        let atlas = atlas_texture(gpu, slots);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let colormaps = colormap_texture(gpu);
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("volume"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    3,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(4, storage(true)),
                entry(5, storage(true)),
                entry(6, storage(false)),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("volume"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("../shaders/volume.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("volume"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            // the depth of the first opacity, for what is drawn after
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::renderer::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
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
                    format: COLOR_FORMAT,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let (blit, blit_layout) = blit_pipeline(gpu);
        Volumes {
            pipeline,
            blit,
            blit_layout,
            layout,
            atlas_view: atlas.create_view(&Default::default()),
            atlas,
            sampler,
            colormaps,
            slots,
            allocator: SlotAllocator::new(slots.iter().product()),
            failed_maps: 0,
            brick_ranges: HashMap::new(),
            volumes: HashMap::new(),
            generation: 0,
        }
    }

    /// The number of atlas slots.
    pub(crate) fn capacity(&self) -> u32 {
        self.allocator.capacity()
    }

    /// The bytes of the atlas texture.
    pub(crate) fn atlas_bytes(&self) -> u64 {
        self.slots.iter().map(|&n| u64::from(n)).product::<u64>() * BRICK_BYTES
    }

    /// Make the atlas one of at most `bytes` (at least a brick): the bricks it held which fit,
    /// the most recently used first, are copied into it on the GPU, the others dropped (asked
    /// for again as any brick missing is); the page tables point at the new slots.
    pub(crate) fn resize(&mut self, gpu: &Gpu, bytes: u64) {
        let slots = atlas_slots(bytes, gpu.caps.limits.max_texture_dimension_3d);
        if slots == self.slots {
            return;
        }
        let atlas = atlas_texture(gpu, slots);
        let resized = self.allocator.resized(slots.iter().product());
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("atlas resize"),
            });
        let origin = |n: [u32; 3], slot: u32| wgpu::Origin3d {
            x: (slot % n[0]) * BRICK,
            y: ((slot / n[0]) % n[1]) * BRICK,
            z: (slot / (n[0] * n[1])) * BRICK,
        };
        for &(old, new) in &resized.moved {
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.atlas,
                    mip_level: 0,
                    origin: origin(self.slots, old),
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &atlas,
                    mip_level: 0,
                    origin: origin(slots, new),
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: BRICK,
                    height: BRICK,
                    depth_or_array_layers: BRICK,
                },
            );
        }
        gpu.queue.submit([encoder.finish()]);
        for key in &resized.dropped {
            self.brick_ranges.remove(key);
        }
        self.atlas_view = atlas.create_view(&Default::default());
        self.atlas = atlas;
        self.slots = slots;
        self.allocator = resized.allocator;
        // each page table written anew for the time it shows
        let shown: Vec<(VolumeId, u32)> = self
            .volumes
            .iter_mut()
            .filter(|(_, v)| v.page_time != u32::MAX)
            .map(|(&id, v)| {
                let time = v.page_time;
                v.page_time = u32::MAX;
                (id, time)
            })
            .collect();
        for (id, time) in shown {
            self.show_time(gpu, id, time);
        }
    }

    /// Take brick `key`, evicted from the atlas, out of its volume's page table.
    fn unmap(&mut self, gpu: &Gpu, (id, key): (VolumeId, BrickKey)) {
        self.brick_ranges.remove(&(id, key));
        if let Some(v) = self.volumes.get_mut(&id)
            && key.time == v.page_time
        {
            let page = v.grid.page_index(key.level, key.brick);
            v.pages[page as usize] = 0;
            gpu.queue.write_buffer(
                &v.page_buffer,
                u64::from(page) * 4,
                bytemuck::bytes_of(&0u32),
            );
        }
    }

    /// The number of atlas slots holding a brick.
    pub(crate) fn used(&self) -> u32 {
        self.allocator.resident().count() as u32
    }

    /// For each time of volume `id` with resident bricks, the finest level resident, by time.
    pub(crate) fn resident_times(&self, id: VolumeId) -> Vec<(u32, u8)> {
        let mut finest: std::collections::BTreeMap<u32, u8> = Default::default();
        for ((vid, key), _) in self.allocator.resident() {
            if vid == id {
                let level = finest.entry(key.time).or_insert(u8::MAX);
                *level = (*level).min(key.level);
            }
        }
        finest.into_iter().collect()
    }

    /// Every resident brick, by volume.
    pub(crate) fn resident_all(&self) -> Vec<(VolumeId, BrickKey)> {
        let mut keys: Vec<(VolumeId, BrickKey)> =
            self.allocator.resident().map(|(key, _)| key).collect();
        keys.sort();
        keys
    }

    /// The volumes and their grids.
    pub(crate) fn grids(&self) -> Vec<(VolumeId, VolumeGrid)> {
        let mut out: Vec<(VolumeId, VolumeGrid)> =
            self.volumes.iter().map(|(id, v)| (*id, v.grid)).collect();
        out.sort_by_key(|(id, _)| *id);
        out
    }

    /// The resident bricks of volume `id` at `time`.
    pub(crate) fn resident_keys(&self, id: VolumeId, time: u32) -> Vec<BrickKey> {
        let mut keys: Vec<BrickKey> = self
            .allocator
            .resident()
            .filter(|((vid, key), _)| *vid == id && key.time == time)
            .map(|((_, key), _)| key)
            .collect();
        keys.sort();
        keys
    }

    pub(crate) fn add(&mut self, gpu: &Gpu, id: VolumeId, grid: VolumeGrid) {
        assert!(
            grid.levels as usize <= MAX_LEVELS,
            "at most {MAX_LEVELS} levels"
        );
        let pages = grid.page_count() as u64;
        let buffer = |label, size: u64, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(4),
                usage,
                mapped_at_creation: false,
            })
        };
        let storage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let state = VolumeState {
            grid,
            page_time: 0,
            pages: vec![0; pages as usize],
            ranges: vec![[f32::INFINITY, f32::NEG_INFINITY]; pages as usize],
            page_buffer: buffer("pages", pages * 4, storage),
            range_buffer: buffer("ranges", pages * 8, storage),
            feedback: buffer(
                "feedback",
                pages * 4,
                storage | wgpu::BufferUsages::COPY_SRC,
            ),
            readback: buffer(
                "feedback read back",
                pages * 4,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
            readback_ready: Arc::new(AtomicU8::new(MAP_WAITING)),
            readback_pending: false,
            feedback_written: false,
            written_generation: 0,
            readback_generation: 0,
            read_generation: 0,
            misses: Vec::new(),
            lod_bias: 0.0,
        };
        gpu.queue
            .write_buffer(&state.range_buffer, 0, bytemuck::cast_slice(&state.ranges));
        self.volumes.insert(id, state);
    }

    pub(crate) fn grid(&self, id: VolumeId) -> Option<&VolumeGrid> {
        self.volumes.get(&id).map(|v| &v.grid)
    }

    pub(crate) fn is_resident(&self, id: VolumeId, key: BrickKey) -> bool {
        self.allocator.get((id, key)).is_some()
    }

    pub(crate) fn touch(&mut self, id: VolumeId, key: BrickKey, frame: u64) {
        self.allocator.touch((id, key), frame);
    }

    /// The bricks the rays of `id` missed in the last feedback read, at the time of its page table.
    pub(crate) fn misses(&self, id: VolumeId) -> Vec<BrickKey> {
        let Some(v) = self.volumes.get(&id) else {
            return Vec::new();
        };
        v.misses
            .iter()
            .filter_map(|&page| key_of_page(&v.grid, v.page_time, page))
            .collect()
    }

    /// Upload `texels` (BRICK^3, x fastest, core plus apron) as `key` of volume `id`.
    pub(crate) fn upload(
        &mut self,
        gpu: &Gpu,
        id: VolumeId,
        key: BrickKey,
        texels: &[f32],
        frame: u64,
    ) -> bool {
        assert_eq!(
            texels.len() as u64,
            BRICK_TEXELS,
            "a brick has {BRICK}^3 texels"
        );
        let Some(allocation) = self.allocator.insert((id, key), frame) else {
            return false;
        };
        if let Some(evicted) = allocation.evicted {
            self.unmap(gpu, evicted);
        }
        let [nx, ny, _] = self.slots;
        let slot = allocation.slot;
        let origin = wgpu::Origin3d {
            x: (slot % nx) * BRICK,
            y: ((slot / nx) % ny) * BRICK,
            z: (slot / (nx * ny)) * BRICK,
        };
        let grid = self.volumes.get(&id).expect("the volume was added").grid;
        let halves: Vec<half::f16> = texels
            .iter()
            .map(|&v| half::f16::from_f32(grid.texel(v)))
            .collect();
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas,
                mip_level: 0,
                origin,
                aspect: wgpu::TextureAspect::All,
            },
            bytemuck::cast_slice(&halves),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(BRICK * 2),
                rows_per_image: Some(BRICK),
            },
            wgpu::Extent3d {
                width: BRICK,
                height: BRICK,
                depth_or_array_layers: BRICK,
            },
        );
        let range = texels
            .iter()
            .filter(|v| !v.is_nan())
            .fold([f32::INFINITY, f32::NEG_INFINITY], |[lo, hi], &v| {
                [lo.min(v), hi.max(v)]
            });
        self.brick_ranges.insert((id, key), range);
        let v = self.volumes.get_mut(&id).expect("the volume was added");
        if key.time == v.page_time {
            let page = v.grid.page_index(key.level, key.brick);
            v.pages[page as usize] = slot + 1;
            v.ranges[page as usize] = range;
            gpu.queue.write_buffer(
                &v.page_buffer,
                u64::from(page) * 4,
                bytemuck::bytes_of(&(slot + 1)),
            );
            gpu.queue.write_buffer(
                &v.range_buffer,
                u64::from(page) * 8,
                bytemuck::cast_slice(&range),
            );
        }
        true
    }

    /// Drop the bricks of `id` at `time` (it was written further): its page table is built
    /// again when next shown. Whether any were resident.
    pub(crate) fn forget_time(&mut self, id: VolumeId, time: u32) -> bool {
        let keys: Vec<(VolumeId, BrickKey)> = self
            .allocator
            .resident()
            .filter(|((vid, key), _)| *vid == id && key.time == time)
            .map(|(key, _)| key)
            .collect();
        for key in &keys {
            self.allocator.remove(*key);
            self.brick_ranges.remove(key);
        }
        if let Some(v) = self.volumes.get_mut(&id)
            && v.page_time == time
        {
            // no time: the next show_time writes the table of `time` anew
            v.page_time = u32::MAX;
        }
        !keys.is_empty()
    }

    /// Point the page table of `id` at `time`: the bricks of that time already in the atlas.
    pub(crate) fn show_time(&mut self, gpu: &Gpu, id: VolumeId, time: u32) {
        let Some(v) = self.volumes.get_mut(&id) else {
            return;
        };
        if v.page_time == time {
            return;
        }
        v.page_time = time;
        v.pages.iter_mut().for_each(|p| *p = 0);
        v.ranges
            .iter_mut()
            .for_each(|r| *r = [f32::INFINITY, f32::NEG_INFINITY]);
        for ((vid, key), slot) in self.allocator.resident() {
            if vid == id && key.time == time {
                let page = v.grid.page_index(key.level, key.brick) as usize;
                v.pages[page] = slot + 1;
                v.ranges[page] = self.brick_ranges[&(vid, key)];
            }
        }
        // the misses stay: what the view needed at the last time predicts what it needs now
        gpu.queue
            .write_buffer(&v.page_buffer, 0, bytemuck::cast_slice(&v.pages));
        gpu.queue
            .write_buffer(&v.range_buffer, 0, bytemuck::cast_slice(&v.ranges));
    }

    /// Record the ray march of `layer` into `pass` (the view's colour and depth targets).
    pub(crate) fn draw(
        &mut self,
        gpu: &Gpu,
        encoder_pass: &mut wgpu::RenderPass<'_>,
        layer: &VolumeLayer,
        camera: &Camera,
        size: (u32, u32),
    ) {
        let Some(v) = self.volumes.get(&layer.volume) else {
            return;
        };
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let view_proj = camera.view_proj(aspect);
        let inv = view_proj.inverse();
        let ppu = match camera.projection {
            crate::Projection::Perspective { fov_y, .. } => {
                size.1 as f32 / (2.0 * (fov_y / 2.0).tan())
            }
            crate::Projection::Orthographic { height, .. } => size.1 as f32 / height,
        };
        let g = &v.grid;
        let mut levels = [[0u32; 4]; MAX_LEVELS];
        for l in 0..g.levels {
            let [bx, by, bz] = g.bricks(l);
            levels[l as usize] = [bx, by, bz, g.level_offset(l)];
        }
        let ([lo, hi], flat) = voxel_range(layer.scale, g);
        let uniforms = Uniforms {
            inv_view_proj: inv.to_cols_array(),
            eye: camera.eye.extend(1.0).to_array(),
            origin: g.origin.extend(g.voxel_size).to_array(),
            dims: [g.dims[0], g.dims[1], g.dims[2], g.levels],
            atlas: [self.slots[0], self.slots[1], self.slots[2], g.page_count()],
            params: [lo, hi, layer.density, ppu],
            shading: [
                layer.opacity[0],
                layer.opacity[1],
                layer.step.clamp(0.1, 4.0),
                layer.colormap.row() as f32,
            ],
            lod: [
                v.lod_bias,
                match layer.mode {
                    VolumeMode::Composite => 0.0,
                    VolumeMode::Mip => 1.0,
                },
                match camera.projection {
                    crate::Projection::Perspective { .. } => 1.0,
                    crate::Projection::Orthographic { .. } => 0.0,
                },
                if layer.clip.is_some() { 1.0 } else { 0.0 },
            ],
            scale: [
                if layer.scale.is_log() { 1.0 } else { 0.0 },
                g.value_offset,
                1.0 / g.value_scale,
                f32::from(layer.min_level),
            ],
            clip: layer.clip.map_or([0.0; 4], |c| c.half_space()),
            view_proj: view_proj.to_cols_array(),
            flat,
            levels,
        };
        let Some(bind_group) = self.bind(gpu, layer.volume, bytemuck::bytes_of(&uniforms)) else {
            return;
        };
        self.feedback_drawn(layer.volume);
        encoder_pass.set_pipeline(&self.pipeline);
        encoder_pass.set_bind_group(0, &bind_group, &[]);
        encoder_pass.draw(0..3, 0..1);
    }

    /// A pass which marks the feedback of volume `id` (the bricks its rays used and missed) was
    /// recorded: the feedback is read after the frame.
    pub(crate) fn feedback_drawn(&mut self, id: VolumeId) {
        if let Some(v) = self.volumes.get_mut(&id) {
            v.feedback_written = true;
            v.written_generation = self.generation;
        }
    }

    /// The levels a pass over volume `id` adds to the one whose voxel is a pixel (raised while
    /// the bricks its views need outgrow the atlas).
    pub(crate) fn lod_bias(&self, id: VolumeId) -> f32 {
        self.volumes.get(&id).map_or(0.0, |v| v.lod_bias)
    }

    /// The layout of the bind group of a pass over the bricks (the volume's and the slice's).
    pub(crate) fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.layout
    }

    /// Bricks per atlas axis.
    pub(crate) fn slots(&self) -> [u32; 3] {
        self.slots
    }

    /// The bind group of a pass over the bricks of volume `id` with `uniforms`, in the layout of
    /// [`Volumes::layout`]; none for a volume not registered.
    pub(crate) fn bind(&self, gpu: &Gpu, id: VolumeId, uniforms: &[u8]) -> Option<wgpu::BindGroup> {
        let v = self.volumes.get(&id)?;
        let uniform_buffer = wgpu::util::DeviceExt::create_buffer_init(
            &gpu.device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("brick pass uniforms"),
                contents: uniforms,
                usage: wgpu::BufferUsages::UNIFORM,
            },
        );
        Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("brick pass"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.colormaps),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: v.page_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: v.range_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: v.feedback.as_entire_binding(),
                },
            ],
        }))
    }

    /// Draw `source` (volumes marched at a lower resolution) over the view, with its depth.
    pub(crate) fn blit(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        source: &wgpu::TextureView,
        depth: &wgpu::TextureView,
    ) {
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("volume blit"),
            layout: &self.blit_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(depth),
                },
            ],
        });
        pass.set_pipeline(&self.blit);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }

    /// After a frame: copy the feedback written since the last copy for reading, and clear it
    /// (in the same encoder, after the copy) so the next copy holds only newer frames. While
    /// the last copy is still being read, the feedback of the frames drawn meanwhile adds up.
    pub(crate) fn end_frame(&mut self, encoder: &mut wgpu::CommandEncoder) {
        for v in self.volumes.values_mut() {
            if v.feedback_written && !v.readback_pending {
                encoder.copy_buffer_to_buffer(&v.feedback, 0, &v.readback, 0, v.feedback.size());
                encoder.clear_buffer(&v.feedback, 0, None);
            }
        }
    }

    /// After the frame was submitted: start mapping the copied feedback.
    pub(crate) fn after_submit(&mut self) {
        for v in self.volumes.values_mut() {
            if v.feedback_written && !v.readback_pending {
                v.feedback_written = false;
                v.readback_pending = true;
                v.readback_generation = v.written_generation;
                map_readback(v);
            }
        }
    }

    /// Read the feedback that has arrived (`wait`: block until it has).
    pub(crate) fn collect_feedback(&mut self, gpu: &Gpu, wait: bool, frame: u64) {
        if !self.volumes.values().any(|v| v.readback_pending) {
            return;
        }
        let poll = if wait {
            wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            }
        } else {
            wgpu::PollType::Poll
        };
        let _ = gpu.device.poll(poll);
        let capacity = self.allocator.capacity() as usize;
        for (&id, v) in self.volumes.iter_mut() {
            if !v.readback_pending {
                continue;
            }
            match v.readback_ready.swap(MAP_WAITING, Ordering::Acquire) {
                MAP_READY => {}
                MAP_FAILED => {
                    // the mapping was refused: the copy is still in the buffer, ask again
                    self.failed_maps += 1;
                    map_readback(v);
                    continue;
                }
                _ => continue,
            }
            let data = v
                .readback
                .slice(..)
                .get_mapped_range()
                .expect("the feedback is mapped");
            let flags: &[u32] = bytemuck::cast_slice(&data);
            v.misses.clear();
            let mut used = 0;
            for (page, &f) in flags.iter().enumerate() {
                if f & MISSING != 0 {
                    v.misses.push(page as u32);
                }
                if f & USED != 0 {
                    used += 1;
                    if let Some(key) = key_of_page(&v.grid, v.page_time, page as u32) {
                        self.allocator.touch((id, key), frame);
                    }
                }
            }
            // the bricks the view needs must fit the atlas: coarser while they do not,
            // finer again once they fit with room to spare
            let needed = used + v.misses.len();
            if needed * 100 > capacity * 85 {
                v.lod_bias = (v.lod_bias + 0.5).min(v.grid.levels as f32);
            } else if needed * 100 < capacity * 40 && v.lod_bias > 0.0 {
                v.lod_bias = (v.lod_bias - 0.25).max(0.0);
            }
            drop(data);
            v.readback.unmap();
            v.readback_pending = false;
            v.read_generation = v.readback_generation;
        }
        // feedback written while the last was read (another view of the frame) is sent now:
        // nothing may be drawn again to send it
        if self
            .volumes
            .values()
            .any(|v| v.feedback_written && !v.readback_pending)
        {
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            self.end_frame(&mut encoder);
            gpu.queue.submit([encoder.finish()]);
            self.after_submit();
        }
    }

    /// What the feedback of each volume waits for, for a report of why a view is not settled.
    pub(crate) fn feedback_report(&self) -> String {
        let mut out: Vec<String> = self
            .volumes
            .iter()
            .map(|(id, v)| {
                format!(
                    "volume {id}: pending {}, written {}, generations written {} read {}",
                    v.readback_pending, v.feedback_written, v.written_generation, v.read_generation
                )
            })
            .collect();
        out.push(format!("refused maps {}", self.failed_maps));
        out.join("; ")
    }

    /// Whether all feedback written has been read.
    pub(crate) fn feedback_idle(&self) -> bool {
        self.volumes.values().all(|v| {
            !v.readback_pending && !v.feedback_written && v.read_generation >= v.written_generation
        })
    }
}

/// A colour range of some width: a range of no width beside its magnitude (a constant field) is
/// widened about its value by 5e-4 of its magnitude (5e-4 about 0), so the field draws in the
/// middle colour. Ranges of tiny values (1e-9 mM) are as wide as their values and stay.
pub(crate) fn drawable_range([lo, hi]: [f32; 2]) -> [f32; 2] {
    let c = 0.5 * (lo + hi);
    let magnitude = lo.abs().max(hi.abs());
    if hi - lo > 1e-6 * magnitude {
        return [lo, hi];
    }
    let half = if magnitude > 0.0 {
        5e-4 * c.abs()
    } else {
        5e-4
    };
    [c - half, c + half]
}

/// The ends of `scale` as the voxel shaders take them, and their `flat` word. A linear range of
/// no width stays as it is, its `flat` `[1, lo's texel, a half float's step there, 0]`: the
/// shaders put a stored texel within that step of lo's in the middle of the map, one below it at
/// the start, one above it at the end, as [`Scale::map`] puts lo, a value below and one above
/// (the half floats hold lo only to their step). Another linear range of no width beside its
/// magnitude is widened ([`drawable_range`]); its `flat` and a log scale's are 0.
pub(crate) fn voxel_range(scale: Scale, grid: &VolumeGrid) -> ([f32; 2], [f32; 4]) {
    match scale {
        Scale::Linear { lo, hi } if lo == hi => {
            let texel = half::f16::from_f32(grid.texel(lo)).to_f32();
            let magnitude = texel.abs();
            // a half float's step: 2^-24 below the normal ones, else 2^(exponent - 10)
            let step = if magnitude < 2f32.powi(-14) {
                2f32.powi(-24)
            } else {
                (magnitude.log2().floor() - 10.0).exp2()
            };
            ([lo, hi], [1.0, texel, step, 0.0])
        }
        Scale::Linear { lo, hi } => (drawable_range([lo, hi]), [0.0; 4]),
        Scale::Log { lo, hi } => ([lo, hi], [0.0; 4]),
    }
}

/// The feedback copy has not been mapped yet.
const MAP_WAITING: u8 = 0;
/// The feedback copy is mapped and can be read.
const MAP_READY: u8 = 1;
/// The mapping was refused (it is asked for again).
const MAP_FAILED: u8 = 2;

/// Map the feedback copy of `v` for reading; the callback sets `v.readback_ready`.
fn map_readback(v: &VolumeState) {
    let ready = v.readback_ready.clone();
    v.readback
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |r| {
            let state = if r.is_ok() { MAP_READY } else { MAP_FAILED };
            ready.store(state, Ordering::Release);
        });
}

/// The pipeline drawing a texture over a view, premultiplied, and writing its depth.
fn blit_pipeline(gpu: &Gpu) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let device = &gpu.device;
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("volume blit"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("volume blit"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let module = device.create_shader_module(wgpu::include_wgsl!("../shaders/blit.wgsl"));
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("volume blit"),
        layout: Some(&pipeline_layout),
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
                format: COLOR_FORMAT,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    });
    (pipeline, layout)
}

/// The atlas texture of `slots` bricks per axis.
fn atlas_texture(gpu: &Gpu, slots: [u32; 3]) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("brick atlas"),
        size: wgpu::Extent3d {
            width: slots[0] * BRICK,
            height: slots[1] * BRICK,
            depth_or_array_layers: slots[2] * BRICK,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D3,
        format: wgpu::TextureFormat::R16Float,
        // copied from when it is made again at another size
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// Bricks per axis of an atlas of at most `bytes` whose edges are at most `max_edge` texels: a
/// square base and as many layers as the budget leaves.
pub(crate) fn atlas_slots(bytes: u64, max_edge: u32) -> [u32; 3] {
    let max_axis = (max_edge / BRICK).max(1);
    let total = (bytes / BRICK_BYTES).max(1);
    let base = ((total as f64).cbrt().floor() as u32).clamp(1, max_axis);
    let layers = (total / u64::from(base * base)).clamp(1, u64::from(max_axis)) as u32;
    [base, base, layers]
}

/// The brick of a page of `grid` at `time`.
fn key_of_page(grid: &VolumeGrid, time: u32, page: u32) -> Option<BrickKey> {
    (0..grid.levels)
        .rev()
        .find(|&l| grid.level_offset(l) <= page)
        .map(|l| {
            let [bx, by, _] = grid.bricks(l);
            let i = page - grid.level_offset(l);
            BrickKey {
                time,
                level: l as u8,
                brick: [i % bx, (i / bx) % by, i / (bx * by)],
            }
        })
}

/// The colour maps as rows of a 256-wide sRGB texture, in the order of [`Colormap::ALL`].
pub(crate) fn colormap_texture(gpu: &Gpu) -> wgpu::TextureView {
    let mut texels = Vec::with_capacity(256 * Colormap::ALL.len() * 4);
    for map in Colormap::ALL {
        for c in map.table() {
            texels.extend(c);
            texels.push(255);
        }
    }
    let texture = wgpu::util::DeviceExt::create_texture_with_data(
        &gpu.device,
        &gpu.queue,
        &wgpu::TextureDescriptor {
            label: Some("colour maps"),
            size: wgpu::Extent3d {
                width: 256,
                height: Colormap::ALL.len() as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &texels,
    );
    texture.create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_atlas_uses_the_budget_with_a_square_base() {
        assert_eq!(atlas_slots(16 * BRICK_BYTES, 2048), [2, 2, 4]);
        assert_eq!(atlas_slots(1 << 30, 2048), [12, 12, 14]);
        assert_eq!(atlas_slots(1, 2048), [1, 1, 1]);
        // a 256-texel limit holds 4 bricks per axis
        assert_eq!(atlas_slots(1 << 30, 256), [4, 4, 4]);
    }
}

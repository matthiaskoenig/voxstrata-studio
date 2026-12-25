//! The compute kernels of voxstrata-studio over wgpu, each with a CPU twin which gives the same
//! result: brick statistics (range, finite texels, occupancy), log histograms, marching cubes
//! and contour lines; and over finite element meshes the boundary, plane cuts, marching
//! tetrahedra, contours on triangles, cell-to-vertex averaging and resampling into bricks. The
//! GPU paths serve the app and voxstrata-batch; the CPU paths serve the tests, the web without a
//! GPU device and small inputs. The areas of polygon sets are triangulated on the CPU only
//! ([`triangulate`]).

mod contour;
mod mc;
mod mesh;
mod polygons;
mod readback;
mod stats;

use std::sync::OnceLock;

use voxstrata_render::Gpu;
use voxstrata_render::volume::{BRICK, CORE};
use wgpu::util::DeviceExt;

pub use contour::contour_lines;
pub use mc::{TRIANGLE_ENTRIES, TriMesh, marching_cubes, triangle_table};
pub use mesh::{
    CellBuckets, Cut, FEATURE_ANGLE, GpuMesh, IsoMesh, MeshError, MeshKernel, NO_INDEX,
    SURFACE_TAGS, Surface, boundary, cell_to_vertex, contours_on, cut, marching_tets, resample,
};
pub use polygons::{AreaRings, triangulate};
pub use stats::{BLOCK, BrickStats, LogHistogram, brick_stats, log_histogram};

/// The WGSL of the kernels' shaders by name, as their pipelines are made of them (for the
/// tests of the shaders: Chrome's WebGPU refuses some which naga takes).
pub fn shader_sources() -> Vec<(&'static str, String)> {
    let mut all = vec![
        ("stats", include_str!("shaders/stats.wgsl").to_owned()),
        ("mc", include_str!("shaders/mc.wgsl").to_owned()),
    ];
    all.extend(mesh::shader_sources());
    all
}

/// The texels of a brick.
const BRICK_TEXELS: u64 = (BRICK * BRICK * BRICK) as u64;
/// The blocks of [`BLOCK`]^3 texels of a brick.
const BLOCKS: u64 = ((BRICK / BLOCK) * (BRICK / BLOCK) * (BRICK / BLOCK)) as u64;
/// The cells of marching cubes over a brick's core.
const CELLS: u32 = CORE * CORE * CORE;
/// The cells of a workgroup of the prefix sum.
const SCAN: u32 = 1024;
/// The most bricks of one dispatch of the statistics (64 MiB of texels).
const STATS_BATCH: u64 = 64;

/// The pipelines of the kernels on one device.
pub struct Kernels {
    stats: wgpu::ComputePipeline,
    stats_layout: wgpu::BindGroupLayout,
    mc_layout: wgpu::BindGroupLayout,
    mc_out_layout: wgpu::BindGroupLayout,
    mc_count: wgpu::ComputePipeline,
    mc_scan_blocks: wgpu::ComputePipeline,
    mc_scan_sums: wgpu::ComputePipeline,
    mc_emit: wgpu::ComputePipeline,
    table: wgpu::Buffer,
    /// The mesh kernels, made on first use.
    mesh: OnceLock<mesh::Programs>,
}

/// A layout entry of a storage buffer seen by compute shaders.
fn storage(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn pipeline(
    device: &wgpu::Device,
    label: &str,
    layouts: &[&wgpu::BindGroupLayout],
    module: &wgpu::ShaderModule,
    entry: &str,
) -> wgpu::ComputePipeline {
    let layouts: Vec<Option<&wgpu::BindGroupLayout>> = layouts.iter().map(|l| Some(*l)).collect();
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &layouts,
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage,
        mapped_at_creation: false,
    })
}

/// The entry binding all of `buffer` at `binding`.
fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}

/// The bits of `texels`, as the shaders read them.
fn bits(texels: &[f32]) -> &[u8] {
    bytemuck::cast_slice(texels)
}

/// The block statistics the shader writes.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BlockStats {
    lo: f32,
    hi: f32,
    finite: u32,
    pad: u32,
}

/// The parameters of marching cubes.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct McParams {
    origin: [f32; 4],
    level: f32,
    pad: [f32; 3],
}

impl Kernels {
    /// The kernels on `gpu`'s device.
    pub fn new(gpu: &Gpu) -> Kernels {
        let device = &gpu.device;
        let stats_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("brick stats"),
            entries: &[storage(0, true), storage(1, false)],
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/stats.wgsl"));
        let stats = pipeline(device, "brick stats", &[&stats_layout], &module, "main");
        let mc_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("marching cubes"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(1, true),
                storage(2, true),
                storage(3, false),
                storage(4, false),
            ],
        });
        let mc_out_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("marching cubes out"),
            entries: &[storage(0, false), storage(1, false)],
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/mc.wgsl"));
        let mc = |entry: &str, layouts: &[&wgpu::BindGroupLayout]| {
            pipeline(
                device,
                &format!("marching cubes {entry}"),
                layouts,
                &module,
                entry,
            )
        };
        let mc_count = mc("count", &[&mc_layout]);
        let mc_scan_blocks = mc("scan_blocks", &[&mc_layout]);
        let mc_scan_sums = mc("scan_sums", &[&mc_layout]);
        let mc_emit = mc("emit", &[&mc_layout, &mc_out_layout]);
        let table = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("marching cubes table"),
            contents: bytemuck::cast_slice(triangle_table()),
            usage: wgpu::BufferUsages::STORAGE,
        });
        Kernels {
            stats,
            stats_layout,
            mc_layout,
            mc_out_layout,
            mc_count,
            mc_scan_blocks,
            mc_scan_sums,
            mc_emit,
            table,
            mesh: OnceLock::new(),
        }
    }

    /// The programs of the mesh kernels on `gpu`'s device.
    pub(crate) fn mesh_programs(&self, gpu: &Gpu) -> &mesh::Programs {
        self.mesh.get_or_init(|| mesh::Programs::new(&gpu.device))
    }

    /// The statistics of `bricks` ([`BRICK`]^3 texels each, x fastest), as [`brick_stats`]
    /// gives them: the GPU reduces each block, the blocks are folded here.
    pub async fn brick_stats(&self, gpu: &Gpu, bricks: &[&[f32]]) -> Vec<BrickStats> {
        let device = &gpu.device;
        let limit = device.limits().max_storage_buffer_binding_size;
        let batch = (limit / (BRICK_TEXELS * 4)).clamp(1, STATS_BATCH) as usize;
        let mut out = Vec::with_capacity(bricks.len());
        for chunk in bricks.chunks(batch) {
            let texels = buffer(
                device,
                "brick stats texels",
                chunk.len() as u64 * BRICK_TEXELS * 4,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            );
            for (n, brick) in chunk.iter().enumerate() {
                assert_eq!(
                    brick.len() as u64,
                    BRICK_TEXELS,
                    "a brick of BRICK^3 texels"
                );
                gpu.queue
                    .write_buffer(&texels, n as u64 * BRICK_TEXELS * 4, bits(brick));
            }
            let size = chunk.len() as u64 * BLOCKS * size_of::<BlockStats>() as u64;
            let blocks = buffer(
                device,
                "brick stats blocks",
                size,
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            );
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("brick stats"),
                layout: &self.stats_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: texels.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: blocks.as_entire_binding(),
                    },
                ],
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&self.stats);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(BLOCKS as u32, chunk.len() as u32, 1);
            }
            let len = chunk.len() * BLOCKS as usize;
            let read: Vec<BlockStats> = readback::read(gpu, encoder, &blocks, len).await;
            for brick in read.as_chunks::<{ BLOCKS as usize }>().0 {
                let mut s = BrickStats::empty();
                for (b, block) in brick.iter().enumerate() {
                    if block.finite == 0 {
                        continue;
                    }
                    s.occupancy[b / 64] |= 1 << (b % 64);
                    s.min = s.min.min(block.lo);
                    s.max = s.max.max(block.hi);
                    s.finite += block.finite;
                }
                out.push(s);
            }
        }
        out
    }

    /// The iso-surface of a brick as [`marching_cubes`] gives it, its vertices in the same
    /// order: a count pass, a prefix sum and an emit pass.
    pub async fn marching_cubes(
        &self,
        gpu: &Gpu,
        brick: &[f32],
        origin: [f32; 3],
        voxel: f32,
        level: f32,
    ) -> TriMesh {
        assert_eq!(
            brick.len() as u64,
            BRICK_TEXELS,
            "a brick of BRICK^3 texels"
        );
        let device = &gpu.device;
        let storage = wgpu::BufferUsages::STORAGE;
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("marching cubes params"),
            contents: bytemuck::bytes_of(&McParams {
                origin: [origin[0], origin[1], origin[2], voxel],
                level,
                pad: [0.0; 3],
            }),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let texels = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("marching cubes texels"),
            contents: bits(brick),
            usage: storage,
        });
        let offsets = buffer(
            device,
            "marching cubes offsets",
            u64::from(CELLS) * 4,
            storage,
        );
        let blocks = CELLS.div_ceil(SCAN);
        let sums = buffer(
            device,
            "marching cubes sums",
            u64::from(blocks + 1) * 4,
            storage | wgpu::BufferUsages::COPY_SRC,
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("marching cubes"),
            layout: &self.mc_layout,
            entries: &[
                entry(0, &params),
                entry(1, &texels),
                entry(2, &self.table),
                entry(3, &offsets),
                entry(4, &sums),
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &group, &[]);
            pass.set_pipeline(&self.mc_count);
            pass.dispatch_workgroups(CELLS.div_ceil(64), 1, 1);
            pass.set_pipeline(&self.mc_scan_blocks);
            pass.dispatch_workgroups(blocks, 1, 1);
            pass.set_pipeline(&self.mc_scan_sums);
            pass.dispatch_workgroups(1, 1, 1);
        }
        let total: Vec<u32> =
            readback::read_at(gpu, encoder, &sums, u64::from(blocks) * 4, 1).await;
        let total = u64::from(total[0]);
        if total == 0 {
            return TriMesh::default();
        }
        let size = total * 12;
        let out = storage | wgpu::BufferUsages::COPY_SRC;
        let positions = buffer(device, "marching cubes positions", size, out);
        let normals = buffer(device, "marching cubes normals", size, out);
        let out_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("marching cubes out"),
            layout: &self.mc_out_layout,
            entries: &[entry(0, &positions), entry(1, &normals)],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &group, &[]);
            pass.set_bind_group(1, &out_group, &[]);
            pass.set_pipeline(&self.mc_emit);
            pass.dispatch_workgroups(CELLS.div_ceil(64), 1, 1);
        }
        let len = total as usize;
        let positions: Vec<[f32; 3]> = readback::read(gpu, encoder, &positions, len).await;
        let encoder = device.create_command_encoder(&Default::default());
        let normals: Vec<[f32; 3]> = readback::read(gpu, encoder, &normals, len).await;
        TriMesh {
            positions,
            normals,
            indices: (0..total as u32).collect(),
        }
    }
}

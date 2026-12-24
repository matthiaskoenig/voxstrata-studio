//! The GPU plumbing of the mesh kernels: programs whose entry points each take the bindings they
//! use (so that none needs more storage buffers than the web allows), work recorded into one
//! encoder until it is read back, an exclusive prefix sum of any length, and grouping by key.
//!
//! Grouping is how the kernels find what is shared without sorting: items with a key of three
//! u32 (the first one below a number of buckets, a vertex) are counted per bucket, the counts
//! are summed into where each bucket's items start, the items are listed per bucket, and each
//! item then scans its bucket for the items of its key. Which of them is the least, how many
//! there are and which is the greatest do not depend on the order the GPU listed them in, so
//! every result built on them is the CPU's.

use std::collections::HashMap;
use std::io::Write;
use std::sync::OnceLock;

use voxstrata_render::Gpu;
use wgpu::util::DeviceExt;

use super::{MeshError, binding_limit};
use crate::readback;

/// The invocations of a workgroup of an item kernel (`flat` in common.wgsl).
const WORKGROUP: u32 = 64;
/// The most workgroups along one axis of a dispatch (WebGPU's least limit).
const MAX_GROUPS: u32 = 65535;
/// The items of a block of the prefix sum (256 invocations of 4).
const SCAN_BLOCK: u32 = 1024;
/// The key of an item without one.
pub(crate) const NONE: u32 = u32::MAX;

/// The usage of every buffer of the kernels: bound as storage, read back, written by the host.
const USAGE: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::COPY_SRC)
    .union(wgpu::BufferUsages::COPY_DST);

/// A buffer of `bytes` bytes fits a storage binding of `gpu`.
fn check_size(gpu: &Gpu, label: &'static str, bytes: u64) -> Result<(), MeshError> {
    let limit = binding_limit(gpu);
    if bytes <= limit {
        Ok(())
    } else {
        Err(MeshError::TooLarge {
            what: label,
            bytes,
            limit,
        })
    }
}

/// A buffer of `data`, at least 16 bytes (a binding is never empty); an error where the device
/// cannot bind it.
pub(crate) fn upload<T: bytemuck::Pod>(
    gpu: &Gpu,
    label: &'static str,
    data: &[T],
) -> Result<wgpu::Buffer, MeshError> {
    let bytes: &[u8] = bytemuck::cast_slice(data);
    check_size(gpu, label, bytes.len() as u64)?;
    if bytes.len() >= 16 {
        return Ok(gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytes,
                usage: USAGE,
            }));
    }
    let mut padded = [0u8; 16];
    padded[..bytes.len()].copy_from_slice(bytes);
    Ok(gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: &padded,
            usage: USAGE,
        }))
}

/// Say `stage` on the standard error where `VOXSTRATA_KERNEL_TRACE` is set: what the mesh kernels
/// begin, before they do, with the thread (a test's has its name). A driver which takes the
/// process down says nothing: the last line does. Written past the capture of the tests.
fn trace(stage: impl FnOnce() -> String) {
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("VOXSTRATA_KERNEL_TRACE").is_some()) {
        let thread = std::thread::current();
        let line = format!(
            "mesh kernels [{}]: {}\n",
            thread.name().unwrap_or("-"),
            stage()
        );
        let _ = std::io::stderr().write_all(line.as_bytes());
    }
}

/// The shared WGSL of the mesh shaders, before each.
const COMMON: &str = include_str!("common.wgsl");

/// The WGSL of a mesh shader whole: `source` after the shared WGSL.
pub(crate) fn whole(source: &str) -> String {
    format!("{COMMON}\n{source}")
}

/// The entry points of a shader, each with the layout of the bindings it uses.
pub(crate) struct Program {
    pipelines: HashMap<&'static str, wgpu::ComputePipeline>,
}

impl Program {
    /// The entry points `entries` of `source` (after the shared WGSL).
    pub(crate) fn new(
        device: &wgpu::Device,
        label: &str,
        source: &str,
        entries: &[&'static str],
    ) -> Program {
        trace(|| format!("shader module {label}"));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(whole(source).into()),
        });
        let pipelines = entries
            .iter()
            .map(|&entry| {
                trace(|| format!("pipeline {label} {entry}"));
                let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(&format!("{label} {entry}")),
                    layout: None,
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: None,
                });
                (entry, pipeline)
            })
            .collect();
        Program { pipelines }
    }

    fn pipeline(&self, entry: &str) -> &wgpu::ComputePipeline {
        self.pipelines
            .get(entry)
            .unwrap_or_else(|| panic!("no entry point {entry}"))
    }
}

/// The programs of the plumbing.
pub(crate) struct Plumbing {
    scan: Program,
    group: Program,
}

impl Plumbing {
    /// The WGSL of the plumbing's shaders by name (before the shared WGSL).
    pub(crate) fn sources() -> [(&'static str, String); 2] {
        [
            ("scan", include_str!("scan.wgsl").to_owned()),
            ("group", include_str!("group.wgsl").to_owned()),
        ]
    }

    pub(crate) fn new(device: &wgpu::Device) -> Plumbing {
        let [(_, scan), (_, group)] = Plumbing::sources();
        Plumbing {
            scan: Program::new(device, "scan", &scan, &["blocks", "add"]),
            group: Program::new(
                device,
                "group",
                &group,
                &["count", "scatter", "find", "lookup"],
            ),
        }
    }
}

/// Items grouped by key ([`Work::group`]), on the GPU.
pub(crate) struct Grouped {
    /// Per item: the least item of its key, how many items have it, the greatest, 0
    /// ([`NONE`], 0, [`NONE`], 0 for an item without a key).
    pub(crate) found: wgpu::Buffer,
    start: wgpu::Buffer,
    members: wgpu::Buffer,
    buckets: u32,
}

/// Kernels recorded into one encoder, submitted when something is read back; the buffers they
/// made live as long as the work.
pub(crate) struct Work<'g> {
    pub(crate) gpu: &'g Gpu,
    encoder: Option<wgpu::CommandEncoder>,
    keep: Vec<wgpu::Buffer>,
}

impl<'g> Work<'g> {
    pub(crate) fn new(gpu: &'g Gpu) -> Work<'g> {
        Work {
            gpu,
            encoder: Some(gpu.device.create_command_encoder(&Default::default())),
            keep: Vec::new(),
        }
    }

    fn encoder(&mut self) -> &mut wgpu::CommandEncoder {
        self.encoder.as_mut().expect("an encoder between reads")
    }

    fn kept(&mut self, buffer: wgpu::Buffer) -> wgpu::Buffer {
        self.keep.push(buffer.clone());
        buffer
    }

    /// A buffer of `len` zeroed values of `size` bytes each; an error where the device cannot
    /// bind it.
    pub(crate) fn zeros(
        &mut self,
        label: &'static str,
        len: u64,
        size: u64,
    ) -> Result<wgpu::Buffer, MeshError> {
        let bytes = len.saturating_mul(size);
        check_size(self.gpu, label, bytes)?;
        let buffer = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes.max(16),
            usage: USAGE,
            mapped_at_creation: false,
        });
        Ok(self.kept(buffer))
    }

    /// A buffer of `data`; an error where the device cannot bind it.
    pub(crate) fn upload<T: bytemuck::Pod>(
        &mut self,
        label: &'static str,
        data: &[T],
    ) -> Result<wgpu::Buffer, MeshError> {
        let buffer = upload(self.gpu, label, data)?;
        Ok(self.kept(buffer))
    }

    /// A uniform buffer of `value`.
    pub(crate) fn uniform<T: bytemuck::Pod>(&mut self, value: &T) -> wgpu::Buffer {
        let buffer = self
            .gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("mesh kernel params"),
                contents: bytemuck::bytes_of(value),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        self.kept(buffer)
    }

    /// Run `entry` of `program` over `items` items (one invocation each, in workgroups of 64)
    /// with `bindings` of group 0: (binding, buffer) for each binding the entry uses.
    pub(crate) fn run(
        &mut self,
        program: &Program,
        entry: &str,
        bindings: &[(u32, &wgpu::Buffer)],
        items: u32,
    ) {
        self.run_groups(program, entry, bindings, items.div_ceil(WORKGROUP));
    }

    /// Run `entry` of `program` in `groups` workgroups (laid out along x, then y).
    pub(crate) fn run_groups(
        &mut self,
        program: &Program,
        entry: &str,
        bindings: &[(u32, &wgpu::Buffer)],
        groups: u32,
    ) {
        if groups == 0 {
            return;
        }
        trace(|| format!("record {entry} in {groups} workgroups"));
        let pipeline = program.pipeline(entry);
        let entries: Vec<wgpu::BindGroupEntry> = bindings
            .iter()
            .map(|&(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let group = self
            .gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(entry),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            });
        let x = groups.min(MAX_GROUPS);
        let y = groups.div_ceil(x);
        let mut pass = self.encoder().begin_compute_pass(&Default::default());
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(x, y, 1);
    }

    /// Submit the work so far and read `len` values of `T` of `buffer` from value `at`.
    pub(crate) async fn read<T: bytemuck::Pod>(
        &mut self,
        buffer: &wgpu::Buffer,
        at: u64,
        len: usize,
    ) -> Vec<T> {
        let mut out = self
            .read_all(&[(buffer, at * size_of::<T>() as u64, len * size_of::<T>())])
            .await;
        readback::values(&out.remove(0))
    }

    /// Submit the work so far and read the byte ranges `(buffer, from, bytes)`.
    pub(crate) async fn read_all(
        &mut self,
        ranges: &[(&wgpu::Buffer, u64, usize)],
    ) -> Vec<Vec<u8>> {
        let encoder = self.encoder.take().expect("an encoder between reads");
        trace(|| format!("submit and read {} ranges", ranges.len()));
        let out = readback::read_ranges(self.gpu, encoder, ranges).await;
        trace(|| "read".to_owned());
        self.encoder = Some(self.gpu.device.create_command_encoder(&Default::default()));
        out
    }

    /// Submit the work so far without reading anything.
    pub(crate) fn submit(&mut self) {
        let encoder = self.encoder.take().expect("an encoder between reads");
        trace(|| "submit".to_owned());
        self.gpu.queue.submit([encoder.finish()]);
        self.encoder = Some(self.gpu.device.create_command_encoder(&Default::default()));
    }

    /// The exclusive prefix sum of the first `n` u32 of `data`, in place; where their total is:
    /// the buffer and the index of the u32.
    pub(crate) fn scan(
        &mut self,
        plumbing: &Plumbing,
        data: &wgpu::Buffer,
        n: u32,
    ) -> Result<(wgpu::Buffer, u64), MeshError> {
        let blocks = n.div_ceil(SCAN_BLOCK).max(1);
        let sums = self.zeros("scan sums", u64::from(blocks) + 1, 4)?;
        let params = self.uniform(&[n, 0, 0, 0]);
        let bindings = [(0, &params), (1, data), (2, &sums)];
        self.run_groups(&plumbing.scan, "blocks", &bindings, blocks);
        if blocks == 1 {
            return Ok((sums, 0));
        }
        let total = self.scan(plumbing, &sums, blocks)?;
        self.run_groups(&plumbing.scan, "add", &bindings, blocks);
        Ok(total)
    }

    /// The `n` items of `keys` (a `vec4<u32>` each: the key in x, y and z, x below `buckets` or
    /// [`NONE`]) grouped by key.
    pub(crate) fn group(
        &mut self,
        plumbing: &Plumbing,
        keys: &wgpu::Buffer,
        n: u32,
        buckets: u32,
    ) -> Result<Grouped, MeshError> {
        let start = self.zeros("group start", u64::from(buckets) + 1, 4)?;
        let cursor = self.zeros("group cursor", u64::from(buckets), 4)?;
        let members = self.zeros("group members", u64::from(n), 4)?;
        let found = self.zeros("group found", u64::from(n), 16)?;
        let params = self.uniform(&[n, buckets, 0, 0]);
        let g = &plumbing.group;
        self.run(g, "count", &[(0, &params), (1, keys), (2, &start)], n);
        self.scan(plumbing, &start, buckets + 1)?;
        let scatter = [
            (0, &params),
            (1, keys),
            (2, &start),
            (3, &cursor),
            (4, &members),
        ];
        self.run(g, "scatter", &scatter, n);
        let find = [
            (0, &params),
            (1, keys),
            (2, &start),
            (4, &members),
            (5, &found),
        ];
        self.run(g, "find", &find, n);
        Ok(Grouped {
            found,
            start,
            members,
            buckets,
        })
    }

    /// For each of the `n` keys of `asked` (as [`Work::group`]'s), the least item of `grouped`
    /// (of `keys`) with that key, [`NONE`] where none has it.
    pub(crate) fn lookup(
        &mut self,
        plumbing: &Plumbing,
        grouped: &Grouped,
        keys: &wgpu::Buffer,
        asked: &wgpu::Buffer,
        n: u32,
    ) -> Result<wgpu::Buffer, MeshError> {
        let hits = self.zeros("group hits", u64::from(n), 4)?;
        let params = self.uniform(&[0, grouped.buckets, n, 0]);
        let bindings = [
            (0, &params),
            (1, keys),
            (2, &grouped.start),
            (4, &grouped.members),
            (6, asked),
            (7, &hits),
        ];
        self.run(&plumbing.group, "lookup", &bindings, n);
        Ok(hits)
    }
}

/// The CPU twin of grouping: per item the least item of its key, how many items have it and
/// the greatest ([`NONE`], 0, [`NONE`] without a key); and a lookup of keys.
pub(crate) struct Groups {
    start: Vec<u32>,
    members: Vec<u32>,
    pub(crate) found: Vec<[u32; 3]>,
}

impl Groups {
    /// `keys` grouped, the first of each below `buckets` (or [`NONE`]).
    pub(crate) fn new(keys: &[[u32; 3]], buckets: usize) -> Groups {
        let mut start = vec![0u32; buckets + 1];
        for k in keys.iter().filter(|k| k[0] != NONE) {
            start[k[0] as usize + 1] += 1;
        }
        for b in 0..buckets {
            start[b + 1] += start[b];
        }
        let mut next = start.clone();
        let mut members = vec![0u32; start[buckets] as usize];
        for (i, k) in keys.iter().enumerate().filter(|(_, k)| k[0] != NONE) {
            members[next[k[0] as usize] as usize] = i as u32;
            next[k[0] as usize] += 1;
        }
        let mut found = vec![[NONE, 0, NONE]; keys.len()];
        let mut bucket: Vec<(u32, u32, u32)> = Vec::new();
        for b in 0..buckets {
            bucket.clear();
            bucket.extend(
                members[start[b] as usize..start[b + 1] as usize]
                    .iter()
                    .map(|&i| (keys[i as usize][1], keys[i as usize][2], i)),
            );
            bucket.sort_unstable();
            for run in bucket.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
                let first = run[0].2;
                let last = run[run.len() - 1].2;
                for &(_, _, i) in run {
                    found[i as usize] = [first, run.len() as u32, last];
                }
            }
        }
        Groups {
            start,
            members,
            found,
        }
    }

    /// The least item of key `key` among `keys` (those grouped), if any has it.
    pub(crate) fn lookup(&self, keys: &[[u32; 3]], key: [u32; 3]) -> Option<u32> {
        let b = key[0] as usize;
        if b + 1 >= self.start.len() {
            return None;
        }
        self.members[self.start[b] as usize..self.start[b + 1] as usize]
            .iter()
            .copied()
            .find(|&i| keys[i as usize] == key)
    }
}

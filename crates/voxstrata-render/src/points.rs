//! Points: the host's point sets on the GPU (the terminals of vessel trees), drawn as sphere
//! impostors of a size on the screen, coloured by their label, their value or one colour.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Mutex;

use bytemuck::{Pod, Zeroable};
use glam::{Vec3, Vec4};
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
    dense: [f32; 4],
    faces: [f32; 4],
    labels: [u32; 4],
    colours: [[f32; 4]; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    at: [f32; 3],
    label: u32,
    value: f32,
    rank: f32,
}

/// The most labels points are coloured by: a label from this index on is grey.
pub const MAX_LABELS: usize = 32;

/// How many of the points of a layer a view draws ([`crate::Renderer::points_drawn`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PointsDrawn {
    /// The points drawn: of a set which would cover more of the view than is kept free for what
    /// lies among them, a part, the same from frame to frame, which grows as the view nears.
    pub drawn: u32,
    /// The points of the set.
    pub of: u32,
}

/// The share of the place a set takes on the screen which its points may cover, their discs
/// added up: denser, the points are drawn smaller, down to [`LEAST_RADIUS`] of their radius,
/// and past that a part of them alone, so that what lies among them (the trees they end) shows.
const COVERED: f32 = 0.5;
/// The least radius of a point of a dense set, of the layer's (1 px of 5).
const LEAST_RADIUS: f32 = 0.2;
/// The radius, of the layer's, under which a point is drawn in one pass, without an antialiased
/// rim (2 px of 5): a rim around so small a disc shows as a blur, and costs two passes more.
const ONE_PASS: f32 = 0.4;
/// The points of a set which are not counted in how dense it is: a set of so few is drawn whole
/// at its size wherever its points lie (several at one place, as the ends of trees are), in the
/// host's order, and no number of points is a step in the picture. A set of more is put on the
/// GPU in a shuffled order, so that a part of it (the first so many) is spread over all of it.
const FREE: usize = 1024;
/// The points a part of such a set holds, about: its box is cut into as many parts along each
/// axis as give parts of this size, at most [`MAX_PARTS`] along an axis. A part out of the view
/// is not drawn, and of a part far away fewer points are than of one near by.
const PART_POINTS: usize = 2048;
const MAX_PARTS: usize = 8;

/// A part of a set: the points of a cell of its box, which follow each other in the set's
/// buffer, shuffled.
#[derive(Debug)]
struct CloudPart {
    start: u32,
    count: u32,
    /// The box around its points.
    lo: Vec3,
    hi: Vec3,
}

/// A view asked about: its layer, its camera and its size in pixels.
type Asked = (PointsLayer, Camera, (u32, u32));

/// A point set as it is drawn: its points in the order they are put on the GPU, and the box
/// around them. It says how many of them a view draws ([`PointCloud::drawn`]) without a device:
/// what a host asks which draws elsewhere (in a worker).
#[derive(Debug)]
pub struct PointCloud {
    /// The points in the buffer's order.
    cpu: Vec<Point>,
    /// Where each stands among the points of its part, 0 to 1: of a part of which a share is
    /// drawn, those below the share.
    ranks: Vec<f32>,
    /// The box around them.
    lo: Vec3,
    hi: Vec3,
    /// Whether a part of them may be drawn (a set of more than [`FREE`]): they lie by the
    /// cells of their box, shuffled in each.
    shuffled: bool,
    parts: Vec<CloudPart>,
    /// What the last view asked about drew.
    counted: Mutex<Option<(Asked, PointsDrawn)>>,
}

/// A point set on the GPU.
struct PointSet {
    instances: Option<wgpu::Buffer>,
    cloud: PointCloud,
}

/// How dense a set is drawn in a view: what the shader takes.
struct Dense {
    /// `dense` and `faces` of the uniforms.
    dense: [f32; 4],
    faces: [f32; 4],
}

/// What a view draws of a part of a set.
struct PartDrawn {
    /// The points of the buffer which may be drawn: none of the part past them is.
    range: Range<u32>,
    /// Whether a point of it may be large enough for a rim.
    rims: bool,
    /// Whether any of it may be in the view, on the side the clip keeps.
    in_view: bool,
}

/// The corners of the box `lo` to `hi`.
fn corners(lo: Vec3, hi: Vec3) -> [Vec3; 8] {
    [0u8, 1, 2, 3, 4, 5, 6, 7].map(|k| {
        Vec3::new(
            if k & 1 == 0 { lo.x } else { hi.x },
            if k & 2 == 0 { lo.y } else { hi.y },
            if k & 4 == 0 { lo.z } else { hi.z },
        )
    })
}

/// The box around `points` (those which have a place).
fn around<'a>(points: impl Iterator<Item = &'a Point>) -> (Vec3, Vec3) {
    points
        .filter(|p| p.at.is_finite())
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p.at), hi.max(p.at))
        })
}

impl PointCloud {
    /// The set of `points`: of more than a thousand, by the cells of its box and shuffled in
    /// each (the same set the same way every time).
    pub fn new(points: &[Point]) -> PointCloud {
        let n = points.len();
        let (lo, hi) = around(points.iter());
        if n <= FREE {
            return PointCloud {
                cpu: points.to_vec(),
                ranks: vec![0.0; n],
                lo,
                hi,
                shuffled: false,
                parts: vec![CloudPart {
                    start: 0,
                    count: n as u32,
                    lo,
                    hi,
                }],
                counted: Mutex::new(None),
            };
        }
        let along = ((n as f32 / PART_POINTS as f32).cbrt().ceil() as usize).clamp(1, MAX_PARTS);
        let cell = |p: &Point| {
            let at = ((p.at - lo) / (hi - lo)) * along as f32;
            // (a box of no depth along an axis, or a point of no place: the first cell)
            let k = at.to_array().map(|v| {
                if v.is_finite() {
                    (v as usize).min(along - 1)
                } else {
                    0
                }
            });
            ((k[2] * along + k[1]) * along + k[0]) as u32
        };
        // shuffled by a number made of each point's place in the host's order
        let mixed = |i: usize| {
            let mut z = (i as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        let cells: Vec<u32> = points.iter().map(cell).collect();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_unstable_by_key(|&i| (cells[i], mixed(i), i));
        let cpu: Vec<Point> = order.iter().map(|&i| points[i]).collect();
        let mut ranks = vec![0.0; n];
        let mut parts = Vec::new();
        let mut start = 0;
        while start < n {
            let of = cells[order[start]];
            let end = start + order[start..].partition_point(|&i| cells[i] == of);
            let (lo, hi) = around(cpu[start..end].iter());
            for (k, rank) in ranks[start..end].iter_mut().enumerate() {
                *rank = (k as f32 + 0.5) / (end - start) as f32;
            }
            parts.push(CloudPart {
                start: start as u32,
                count: (end - start) as u32,
                lo,
                hi,
            });
            start = end;
        }
        PointCloud {
            cpu,
            ranks,
            lo,
            hi,
            shuffled: true,
            parts,
            counted: Mutex::new(None),
        }
    }

    /// How many of the points of `layer` a view of `size` pixels through `camera` draws: those
    /// of the labels shown, on the side its clip keeps, of a dense set the part drawn, in the
    /// view or out of it (to the last few: the GPU parts them by the same sum, rounded its own
    /// way).
    pub fn drawn(&self, layer: &PointsLayer, camera: &Camera, size: (u32, u32)) -> PointsDrawn {
        let of = self.cpu.len() as u32;
        if layer.opacity <= 0.0 || layer.radius_px <= 0.0 {
            return PointsDrawn { drawn: 0, of };
        }
        let mut counted = self.counted.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((of_view, drawn)) = counted.as_ref()
            && of_view.0 == *layer
            && of_view.1 == *camera
            && of_view.2 == size
        {
            return *drawn;
        }
        let dense = self.dense(layer, camera, size.1.max(1) as f32);
        let [s1, s2, s3, least] = dense.dense;
        let faces = Vec3::new(dense.faces[0], dense.faces[1], dense.faces[2]);
        let forward = (camera.target - camera.eye).normalize_or_zero();
        let perspective = matches!(camera.projection, Projection::Perspective { .. });
        let clip = layer.clip.map(|c| c.half_space());
        let kept = |i: usize| {
            let p = &self.cpu[i];
            let hidden = p.label < 32 && (layer.labels_shown >> p.label) & 1 == 0;
            let cut = clip.is_some_and(|m| Vec3::new(m[0], m[1], m[2]).dot(p.at) > m[3]);
            if hidden || cut {
                return false;
            }
            if !self.shuffled {
                return true;
            }
            let (seen, far) = if perspective {
                let to = p.at - camera.eye;
                (to.normalize_or_zero().abs(), to.dot(forward).max(1e-6))
            } else {
                (forward.abs(), 1.0)
            };
            let fit = s1 * seen.dot(faces) / (far * far) + s2 / far + s3;
            self.ranks[i] < fit / (least * least)
        };
        let drawn = self
            .plan(layer, camera, size)
            .into_iter()
            .flat_map(|part| part.range)
            .filter(|&i| kept(i as usize))
            .count() as u32;
        let drawn = PointsDrawn { drawn, of };
        *counted = Some(((layer.clone(), *camera, size), drawn));
        drawn
    }

    /// The size of a pixel of a view `height` pixels high through `camera`: in the world, or
    /// per unit of distance along the view.
    fn per_px(camera: &Camera, height: f32) -> f32 {
        match camera.projection {
            Projection::Perspective { fov_y, .. } => 2.0 * (0.5 * fov_y).tan() / height,
            Projection::Orthographic { height: h, .. } => h / height,
        }
    }

    fn dense(&self, layer: &PointsLayer, camera: &Camera, height: f32) -> Dense {
        let n = self.cpu.len();
        let least = LEAST_RADIUS * layer.radius_px;
        let one_pass = ONE_PASS * layer.radius_px;
        let extent = (self.hi - self.lo).max(Vec3::ZERO);
        let per_px = Self::per_px(camera, height);
        if !self.shuffled || !extent.is_finite() || per_px.is_nan() || per_px <= 0.0 {
            // too few to be dense, or nowhere: every point at its size
            return Dense {
                dense: [0.0, 0.0, 1e30, least],
                faces: [0.0, 0.0, 0.0, one_pass],
            };
        }
        // the square of the radius at which the points cover `COVERED` of the set's place on
        // the screen, in a view which sees the box's faces by `seen` from as far as `far`:
        // the place is the box as seen and, whole, the rim of a point's radius about it (the
        // points of a set in a line or at one place are no denser for the box being flat)
        let faces = Vec3::new(
            extent.y * extent.z,
            extent.x * extent.z,
            extent.x * extent.y,
        );
        let around = 2.0 * (extent.x + extent.y + extent.z);
        let by = 1.0 / (std::f32::consts::PI * (n - FREE) as f32);
        let greatest = layer.radius_px;
        Dense {
            dense: [
                by * COVERED / (per_px * per_px),
                by * around * greatest / per_px,
                by * std::f32::consts::PI * greatest * greatest,
                least,
            ],
            faces: faces.extend(one_pass).to_array(),
        }
    }

    /// What a view of `size` pixels through `camera` draws of each part of the set as `layer`.
    fn plan(&self, layer: &PointsLayer, camera: &Camera, size: (u32, u32)) -> Vec<PartDrawn> {
        let (width, height) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let dense = self.dense(layer, camera, height);
        let [s1, s2, s3, least] = dense.dense;
        let faces = Vec3::new(dense.faces[0], dense.faces[1], dense.faces[2]).length();
        let one_pass = dense.faces[3];
        let forward = (camera.target - camera.eye).normalize_or_zero();
        let perspective = matches!(camera.projection, Projection::Perspective { .. });
        let view_proj = camera.view_proj(width / height);
        // a point reaches its radius past its place, and its rim a little more
        let reach = 2.0 * (1.5 * layer.radius_px + 1.0);
        let margin = [1.0 + reach / width, 1.0 + reach / height];
        let clip = layer.clip.map(|c| c.half_space());
        self.parts
            .iter()
            .map(|part| {
                let all = part.start..part.start + part.count;
                if !(part.lo.is_finite() && part.hi.is_finite()) {
                    // (no point of it has a place: the shader draws none)
                    return PartDrawn {
                        range: all,
                        rims: true,
                        in_view: true,
                    };
                }
                let corners = corners(part.lo, part.hi);
                let seen = corners.map(|c| view_proj * c.extend(1.0));
                let out = |past: &dyn Fn(Vec4) -> bool| seen.iter().all(|&c| past(c));
                let out_of_view = out(&|c| c.x < -c.w * margin[0])
                    || out(&|c| c.x > c.w * margin[0])
                    || out(&|c| c.y < -c.w * margin[1])
                    || out(&|c| c.y > c.w * margin[1])
                    || out(&|c| c.z < 0.0)
                    || out(&|c| c.z > c.w);
                let cut_away = clip.is_some_and(|m| {
                    corners
                        .iter()
                        .all(|c| Vec3::new(m[0], m[1], m[2]).dot(*c) > m[3])
                });
                // the largest a point of the part may be: at its nearest along the view
                let nearest = if perspective {
                    corners
                        .iter()
                        .map(|c| (*c - camera.eye).dot(forward))
                        .fold(f32::INFINITY, f32::min)
                        .max(1e-6)
                } else {
                    1.0
                };
                let fit = s1 * faces / (nearest * nearest) + s2 / nearest + s3;
                let share = fit / (least * least);
                let first = if self.shuffled && share < 1.0 {
                    ((share * part.count as f32).ceil() as u32 + 1).min(part.count)
                } else {
                    part.count
                };
                PartDrawn {
                    range: part.start..part.start + first,
                    rims: fit.sqrt() >= one_pass,
                    in_view: !(out_of_view || cut_away),
                }
            })
            .collect()
    }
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
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3, 1 => Uint32, 2 => Float32, 3 => Float32
            ],
        })];
        let pipeline = |write: bool, entry: &str, colour: wgpu::ColorWrites| {
            let rim = entry == "fs_edge";
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("points"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(if rim { "vs_rim" } else { "vs_point" }),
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
        let cloud = PointCloud::new(points);
        let instances: Vec<Instance> = cloud
            .cpu
            .iter()
            .zip(&cloud.ranks)
            .map(|(p, &rank)| Instance {
                at: p.at.to_array(),
                label: p.label,
                value: p.value,
                rank,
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
                cloud,
            },
        );
    }

    /// Forget points `id`; whether there were any.
    pub(crate) fn remove(&mut self, id: PointsId) -> bool {
        self.sets.remove(&id).is_some()
    }

    /// How many of the points of `layer` a view of `size` pixels through `camera` draws
    /// ([`PointCloud::drawn`]); none of a set which is not there.
    pub(crate) fn drawn(
        &self,
        layer: &PointsLayer,
        camera: &Camera,
        size: (u32, u32),
    ) -> PointsDrawn {
        self.sets
            .get(&layer.points)
            .map_or_else(PointsDrawn::default, |set| {
                set.cloud.drawn(layer, camera, size)
            })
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
        let Some(set) = self.sets.get(&layer.points) else {
            return;
        };
        let Some(instances) = &set.instances else {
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
        let dense = set.cloud.dense(layer, camera, height);
        // what is in view of it; of a part none of whose points is large enough for a rim, none
        let mut ranges: Vec<Range<u32>> = Vec::new();
        for of in set.cloud.plan(layer, camera, size) {
            if of.in_view && (of.rims || part != Part::Rims) && !of.range.is_empty() {
                match ranges.last_mut() {
                    Some(last) if last.end == of.range.start => last.end = of.range.end,
                    _ => ranges.push(of.range),
                }
            }
        }
        if ranges.is_empty() {
            return;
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
            scale: [
                if log { 1.0 } else { 0.0 },
                ends[0],
                ends[1],
                if set.cloud.shuffled { 1.0 } else { 0.0 },
            ],
            forward: forward.extend(0.0).to_array(),
            dense: dense.dense,
            faces: dense.faces,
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
            for range in &ranges {
                pass.draw(0..6, range.clone());
            }
        }
    }
}

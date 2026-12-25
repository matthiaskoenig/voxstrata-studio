//! Tubes: the host's pieces of trees on the GPU, drawn as ray-cast capsules or as lines; their
//! values (a lumen concentration) replaced without the pieces; picked on the CPU.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{DVec4, Mat4, Vec3, Vec4};
use wgpu::util::DeviceExt;

use crate::{Camera, Gpu, MAX_TREES, Projection, Tube, TubeColour, TubeStyle, TubesId, TubesLayer};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: [f32; 16],
    eye: [f32; 4],
    clip: [f32; 4],
    lo: [f32; 4],
    hi: [f32; 4],
    look: [f32; 4],
    look2: [f32; 4],
    trees: [u32; 4],
    cuts: [[f32; 4]; 7],
    colours: [[f32; 4]; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Piece {
    a: [f32; 3],
    radius: f32,
    b: [f32; 3],
    tree: u32,
}

/// The corners of the box around a piece (bit 0: the end, bit 1 and 2: the sides), as twelve
/// triangles turning counter-clockwise seen from outside.
const CUBE: [u16; 36] = [
    0, 4, 6, 0, 6, 2, 3, 7, 5, 3, 5, 1, 1, 5, 4, 1, 4, 0, 2, 6, 7, 2, 7, 3, 0, 2, 3, 0, 3, 1, 5, 7,
    6, 5, 6, 4,
];

/// How a pipeline draws pieces.
#[derive(Clone, Copy)]
enum How {
    /// Ray cast capsules.
    Capsules,
    /// Ray cast capsules, of the pieces a plane may cut alone.
    Cut,
    /// Flat strips facing the camera, of the pieces no plane may cut.
    Flat,
    /// Lines from end to end.
    Lines,
}

/// The colour of a tree past those given (linear).
const NO_TREE: [f32; 4] = [0.25, 0.25, 0.25, 1.0];

/// The depth of the plane `plane` (m . p = c as (m, c)) on a view of `size` pixels through
/// `view_proj`, which is linear on the screen: at pixel p it is xyz . (p.x, p.y, 1); w 1, or 0
/// for a plane seen edge on, which has none.
fn depth_of(plane: Vec4, view_proj: Mat4, size: (u32, u32)) -> [f32; 4] {
    let m = DVec4::new(
        plane.x.into(),
        plane.y.into(),
        plane.z.into(),
        -f64::from(plane.w),
    );
    // the plane in clip space
    let m = view_proj.as_dmat4().inverse().transpose() * m;
    let [x, y, c] = [m.x, m.y, m.w].map(|v| -v / m.z);
    let (px, py) = (
        2.0 / f64::from(size.0.max(1)),
        -2.0 / f64::from(size.1.max(1)),
    );
    let out = [x * px, y * py, c - x + y].map(|v| v as f32);
    if out.iter().all(|v| v.is_finite()) {
        [out[0], out[1], out[2], 1.0]
    } else {
        [0.0; 4]
    }
}

/// How the pieces of a layer of tubes are drawn in a view ([`crate::Renderer::tubes_drawn`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TubesDrawn {
    /// The pieces ray cast as capsules: those wide enough on the screen to show their round.
    pub capsules: u32,
    /// The pieces drawn as flat strips facing the camera, shaded as cylinders: those of a large
    /// set too narrow on the screen to tell from capsules.
    pub flat: u32,
    /// The pieces of the parts of a large set which lie out of the view or wholly on the side
    /// a plane cuts away, not drawn. (A piece cut away in a part which is not is in none of the
    /// three.)
    pub out_of_view: u32,
}

/// The pieces up to which a set is small: all of it is drawn as capsules, in the host's order.
const SMALL_SET: usize = 20_000;
/// The pieces from which on a set's narrow pieces are drawn flat up to the whole of
/// [`FLAT_UNDER_PX`]: between the two the radius grows with the pieces, so no number of them is
/// a step in the picture.
const LARGE_SET: usize = 200_000;
/// The radius on the screen, px, under which the pieces of a large set are drawn flat, in a view
/// of [`FLAT_AT_PIXELS`] pixels: a capsule that narrow shows no more than a strip shaded as a
/// cylinder does, and costs several times as much.
const FLAT_UNDER_PX: f32 = 1.5;
/// The pixels of the view [`FLAT_UNDER_PX`] is of (1100 x 620). In a view of more pixels the
/// radius is larger (by the power [`FLAT_BY_PIXELS`] of the ratio): a pixel is smaller to the
/// eye there, and there are more of them to fill.
const FLAT_AT_PIXELS: f32 = 682_000.0;
const FLAT_BY_PIXELS: f32 = 0.4;
/// The pieces a part of a large set holds, about: the set's box is cut into as many parts along
/// each axis as give parts of this size, at most [`MAX_PARTS`] along an axis.
const PART_PIECES: usize = 2048;
const MAX_PARTS: usize = 8;
/// How far past the view, px, a part is still drawn: a piece is drawn a pixel wide at least,
/// and a narrow cap by its share of the pixels near it.
const VIEW_MARGIN_PX: f32 = 3.0;
/// The reach of a narrow cap, px (`REACH_PX` of the shader).
const CAP_REACH_PX: f32 = 1.0;

/// The radius on the screen, px, under which the pieces of a set of `pieces` are drawn flat in
/// a view of `size` pixels; 0 for a small set, none of whose pieces is.
fn flat_under_px(pieces: usize, size: (u32, u32)) -> f32 {
    let many =
        ((pieces as f32 - SMALL_SET as f32) / (LARGE_SET - SMALL_SET) as f32).clamp(0.0, 1.0);
    let pixels = (size.0.max(1) as f32) * (size.1.max(1) as f32);
    FLAT_UNDER_PX * (pixels / FLAT_AT_PIXELS).powf(FLAT_BY_PIXELS) * many
}

/// A part of a set: the pieces of a cell of its box, which follow each other in the set's
/// buffers from the widest to the narrowest.
struct Part {
    start: u32,
    count: u32,
    /// The box around its pieces, their radii in it.
    lo: Vec3,
    hi: Vec3,
}

/// How a set's pieces are put on the GPU: their order there, and their parts.
struct Arranged {
    /// The piece of the host at each place of the buffers; none where they are in the host's
    /// order (a small set).
    order: Option<Vec<u32>>,
    parts: Vec<Part>,
}

/// The box around `pieces`, their radii in it.
fn around<'a>(pieces: impl Iterator<Item = &'a Tube>) -> (Vec3, Vec3) {
    pieces.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), t| {
        let r = Vec3::splat(t.radius.abs());
        (lo.min(t.a.min(t.b) - r), hi.max(t.a.max(t.b) + r))
    })
}

/// Arrange `tubes`: a small set as it is, in one part; a large one by the cells of its box, in
/// each from the widest to the narrowest.
fn arrange(tubes: &[Tube]) -> Arranged {
    let (lo, hi) = around(tubes.iter());
    if tubes.len() <= SMALL_SET {
        return Arranged {
            order: None,
            parts: vec![Part {
                start: 0,
                count: tubes.len() as u32,
                lo,
                hi,
            }],
        };
    }
    let along =
        ((tubes.len() as f32 / PART_PIECES as f32).cbrt().ceil() as usize).clamp(1, MAX_PARTS);
    let cell = |t: &Tube| {
        let at = ((0.5 * (t.a + t.b) - lo) / (hi - lo)) * along as f32;
        // (a box of no depth along an axis, or a piece of no place: the first cell)
        let k = at.to_array().map(|v| {
            if v.is_finite() {
                (v as usize).min(along - 1)
            } else {
                0
            }
        });
        ((k[2] * along + k[1]) * along + k[0]) as u32
    };
    let cells: Vec<u32> = tubes.iter().map(cell).collect();
    let mut order: Vec<u32> = (0..tubes.len() as u32).collect();
    order.sort_unstable_by(|&i, &j| {
        let (i, j) = (i as usize, j as usize);
        cells[i]
            .cmp(&cells[j])
            .then(tubes[j].radius.total_cmp(&tubes[i].radius))
            .then(i.cmp(&j))
    });
    let mut parts = Vec::new();
    let mut start = 0;
    while start < order.len() {
        let of = cells[order[start] as usize];
        let end = start + order[start..].partition_point(|&i| cells[i as usize] == of);
        let (lo, hi) = around(order[start..end].iter().map(|&i| &tubes[i as usize]));
        parts.push(Part {
            start: start as u32,
            count: (end - start) as u32,
            lo,
            hi,
        });
        start = end;
    }
    Arranged {
        order: Some(order),
        parts,
    }
}

/// The eye of `camera` as the shaders take it (its place, w 1, in perspective; the view's
/// direction, w 0, orthographic) and the size of a pixel of a view `height` pixels high: in the
/// world, or per unit of distance from the eye.
fn eye_and_pixel(camera: &Camera, height: f32) -> (Vec4, f32) {
    match camera.projection {
        Projection::Perspective { fov_y, .. } => {
            (camera.eye.extend(1.0), 2.0 * (0.5 * fov_y).tan() / height)
        }
        Projection::Orthographic { height: h, .. } => (
            (camera.target - camera.eye).normalize_or_zero().extend(0.0),
            h / height,
        ),
    }
}

/// The ranges of a set's pieces a frame draws, each kind in the buffers' order.
#[derive(Default)]
struct Plan {
    /// As capsules.
    capsules: Vec<Range<u32>>,
    /// Flat: but those of them a plane may cut.
    flat: Vec<Range<u32>>,
    /// Of the flat ones, those in parts a plane crosses: the pieces among them which a plane
    /// may cut are capsules, with their caps.
    cut: Vec<Range<u32>>,
    /// The pieces of the parts out of the view or wholly cut away.
    out_of_view: u32,
}

/// Add `range` to `ranges`, as one with the last where it follows it.
fn push(ranges: &mut Vec<Range<u32>>, range: Range<u32>) {
    if range.is_empty() {
        return;
    }
    match ranges.last_mut() {
        Some(last) if last.end == range.start => last.end = range.end,
        _ => ranges.push(range),
    }
}

/// Tubes on the GPU, and a copy for picks.
struct TubeSet {
    /// The pieces and their values, as [`Arranged`].
    pieces: Option<wgpu::Buffer>,
    values: Option<wgpu::Buffer>,
    /// The pieces in the host's order.
    cpu: Vec<Tube>,
    arranged: Arranged,
    /// The radii in the buffers' order.
    radii: Vec<f32>,
}

impl TubeSet {
    /// What a view of `size` pixels through `camera` draws of the set as `layer`.
    fn plan(&self, layer: &TubesLayer, camera: &Camera, size: (u32, u32)) -> Plan {
        let mut plan = Plan::default();
        let (width, height) = (size.0.max(1) as f32, size.1.max(1) as f32);
        let (eye, per_px) = eye_and_pixel(camera, height);
        let view_proj = camera.view_proj(width / height);
        let flat_px = flat_under_px(self.cpu.len(), size);
        let margin = [
            1.0 + 2.0 * VIEW_MARGIN_PX / width,
            1.0 + 2.0 * VIEW_MARGIN_PX / height,
        ];
        let (lo, hi) = layer.bounds;
        let clip = layer.clip.map(|c| c.half_space());
        let past_clip = |p: Vec3, by: f32| {
            clip.is_some_and(|m| {
                let n = Vec3::new(m[0], m[1], m[2]);
                n.dot(p) + by * n.length() > m[3]
            })
        };
        for part in &self.arranged.parts {
            let all = part.start..part.start + part.count;
            let corners = [0u8, 1, 2, 3, 4, 5, 6, 7].map(|k| {
                Vec3::new(
                    if k & 1 == 0 { part.lo.x } else { part.hi.x },
                    if k & 2 == 0 { part.lo.y } else { part.hi.y },
                    if k & 4 == 0 { part.lo.z } else { part.hi.z },
                )
            });
            // (a part with a piece of no place has no box: the shaders decide piece by piece)
            let boxed = part.lo.is_finite() && part.hi.is_finite();
            if boxed {
                // out of the view: all of its box past one side of it
                let seen = corners.map(|c| view_proj * c.extend(1.0));
                let out = |past: &dyn Fn(Vec4) -> bool| seen.iter().all(|&c| past(c));
                let out_of_view = out(&|c| c.x < -c.w * margin[0])
                    || out(&|c| c.x > c.w * margin[0])
                    || out(&|c| c.y < -c.w * margin[1])
                    || out(&|c| c.y > c.w * margin[1])
                    || out(&|c| c.z < 0.0)
                    || out(&|c| c.z > c.w);
                // cut away: all of its box past a face of the layer's box, or the clip
                let cut_away = part.hi.cmplt(lo).any()
                    || part.lo.cmpgt(hi).any()
                    || corners.iter().all(|&c| past_clip(c, 0.0));
                if out_of_view || cut_away {
                    plan.out_of_view += part.count;
                    continue;
                }
            }
            if flat_px <= 0.0 || !boxed {
                push(&mut plan.capsules, all);
                continue;
            }
            // the size of a pixel at the part's nearest and farthest place
            let (near, far) = if eye.w > 0.5 {
                let e = eye.truncate();
                let nearest = e.clamp(part.lo, part.hi).distance(e);
                let farthest = corners.iter().map(|c| c.distance(e)).fold(0.0, f32::max);
                (per_px * nearest, per_px * farthest)
            } else {
                (per_px, per_px)
            };
            // wider than this somewhere in the part a piece may be: a capsule
            let radii = &self.radii[all.start as usize..all.end as usize];
            let capsules = radii.partition_point(|&r| r.is_nan() || r > flat_px * near) as u32;
            push(&mut plan.capsules, all.start..all.start + capsules);
            let rest = all.start + capsules..all.end;
            push(&mut plan.flat, rest.clone());
            // a plane crosses the part, as far out as a narrow cap reaches (and a little more:
            // what the shader takes for cut must be among these)
            let reach = CAP_REACH_PX * far * 1.5 + 1e-3 * (part.hi - part.lo).max_element();
            let crossed = (part.lo - reach).cmplt(lo).any()
                || (part.hi + reach).cmpgt(hi).any()
                || corners.iter().any(|&c| past_clip(c, reach));
            if crossed {
                push(&mut plan.cut, rest);
            }
        }
        plan
    }
}

/// The tubes the host added and the pipelines drawing them, opaque (writing depth) and
/// see-through (writing none), as capsules and as lines.
pub(crate) struct Tubes {
    tubes: [wgpu::RenderPipeline; 2],
    /// The capsules among the flat pieces: those a plane may cut.
    cut: [wgpu::RenderPipeline; 2],
    flat: [wgpu::RenderPipeline; 2],
    lines: [wgpu::RenderPipeline; 2],
    /// The corners of a piece's box, as twelve triangles.
    corners: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    colormaps: wgpu::TextureView,
    sampler: wgpu::Sampler,
    sets: HashMap<TubesId, TubeSet>,
}

impl Tubes {
    pub(crate) fn new(gpu: &Gpu) -> Tubes {
        let device = &gpu.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tubes"),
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
            label: Some("tubes"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/tubes.wgsl"));
        let buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Piece>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x4, 1 => Float32x3, 2 => Uint32
                ],
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 4,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![3 => Float32],
            }),
        ];
        let pipeline = |how: How, write: bool| {
            use wgpu::PrimitiveTopology::{LineList, TriangleList, TriangleStrip};
            let (label, vertex, fragment, topology) = match how {
                How::Capsules => ("tubes", "vs_tube", "fs_tube", TriangleList),
                How::Cut => ("tubes cut", "vs_tube_cut", "fs_tube", TriangleList),
                How::Flat => ("tubes flat", "vs_flat", "fs_flat", TriangleStrip),
                How::Lines => ("tube lines", "vs_line", "fs_line", LineList),
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    // the box's back faces: a camera inside it still sees the capsule
                    cull_mode: matches!(how, How::Capsules | How::Cut).then_some(wgpu::Face::Front),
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
        let both = |how: How| [pipeline(how, true), pipeline(how, false)];
        let corners = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("tube corners"),
            contents: bytemuck::cast_slice(&CUBE),
            usage: wgpu::BufferUsages::INDEX,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tubes colour maps"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Tubes {
            tubes: both(How::Capsules),
            cut: both(How::Cut),
            flat: both(How::Flat),
            lines: both(How::Lines),
            corners,
            layout,
            colormaps: crate::volume::gpu::colormap_texture(gpu),
            sampler,
            sets: HashMap::new(),
        }
    }

    /// Upload `tubes` as `id`, replacing the tubes of that id; the number of them in trees past
    /// [`MAX_TREES`], which are not drawn.
    pub(crate) fn add(&mut self, gpu: &Gpu, id: TubesId, tubes: &[Tube]) -> u32 {
        let arranged = arrange(tubes);
        let placed: Vec<&Tube> = match &arranged.order {
            Some(order) => order.iter().map(|&i| &tubes[i as usize]).collect(),
            None => tubes.iter().collect(),
        };
        let pieces: Vec<Piece> = placed
            .iter()
            .map(|t| Piece {
                a: t.a.to_array(),
                radius: t.radius,
                b: t.b.to_array(),
                tree: u32::from(t.tree),
            })
            .collect();
        let values: Vec<f32> = placed.iter().map(|t| t.value).collect();
        let buffer = |label: &str, contents: &[u8], usage: wgpu::BufferUsages| {
            (!contents.is_empty()).then(|| {
                gpu.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(label),
                        contents,
                        usage,
                    })
            })
        };
        self.sets.insert(
            id,
            TubeSet {
                pieces: buffer(
                    "tube pieces",
                    bytemuck::cast_slice(&pieces),
                    wgpu::BufferUsages::VERTEX,
                ),
                values: buffer(
                    "tube values",
                    bytemuck::cast_slice(&values),
                    wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                ),
                cpu: tubes.to_vec(),
                radii: placed.iter().map(|t| t.radius).collect(),
                arranged,
            },
        );
        tubes.iter().filter(|t| t.tree >= MAX_TREES).count() as u32
    }

    /// Give the tubes `id` the values `values`, one per piece in their order (missing ones: no
    /// value).
    pub(crate) fn set_values(&mut self, gpu: &Gpu, id: TubesId, values: &[f32]) {
        let Some(set) = self.sets.get_mut(&id) else {
            return;
        };
        let n = set.cpu.len();
        let values: Vec<f32> = (0..n)
            .map(|i| values.get(i).copied().unwrap_or(f32::NAN))
            .collect();
        for (t, &v) in set.cpu.iter_mut().zip(&values) {
            t.value = v;
        }
        if let Some(buffer) = &set.values {
            let placed: Vec<f32>;
            let values = match &set.arranged.order {
                Some(order) => {
                    placed = order.iter().map(|&i| values[i as usize]).collect();
                    &placed
                }
                None => &values,
            };
            gpu.queue
                .write_buffer(buffer, 0, bytemuck::cast_slice(values));
        }
    }

    /// Forget tubes `id`; whether there were any.
    pub(crate) fn remove(&mut self, id: TubesId) -> bool {
        self.sets.remove(&id).is_some()
    }

    /// How the pieces of `layer` are drawn in a view of `size` pixels through `camera`.
    pub(crate) fn drawn(
        &self,
        layer: &TubesLayer,
        camera: &Camera,
        size: (u32, u32),
    ) -> TubesDrawn {
        let Some(set) = self.sets.get(&layer.tubes) else {
            return TubesDrawn::default();
        };
        let plan = set.plan(layer, camera, size);
        let count = |ranges: &[Range<u32>]| ranges.iter().map(|r| r.end - r.start).sum::<u32>();
        // of the flat pieces in parts a plane crosses, those it may cut are capsules
        let (eye, per_px) = eye_and_pixel(camera, size.1.max(1) as f32);
        let (lo, hi) = layer.bounds;
        let clip = layer.clip.map(|c| c.half_space());
        let host = |at: u32| match &set.arranged.order {
            Some(order) => order[at as usize] as usize,
            None => at as usize,
        };
        let (mut cut, mut away) = (0, 0);
        for at in plan.cut.iter().flat_map(|r| r.clone()) {
            let t = &set.cpu[host(at)];
            let px = if eye.w > 0.5 {
                let e = eye.truncate();
                per_px * t.a.distance(e).max(t.b.distance(e))
            } else {
                per_px
            };
            let past = |r: f32, all: bool| {
                let (least, most) = (t.a.min(t.b), t.a.max(t.b));
                let by_clip = clip.is_some_and(|m| {
                    let n = Vec3::new(m[0], m[1], m[2]);
                    let (da, db) = (n.dot(t.a), n.dot(t.b));
                    if all {
                        da.min(db) - r * n.length() > m[3]
                    } else {
                        da.max(db) + r * n.length() > m[3]
                    }
                });
                by_clip
                    || if all {
                        (most + r).cmplt(lo).any() || (least - r).cmpgt(hi).any()
                    } else {
                        (least - r).cmplt(lo).any() || (most + r).cmpgt(hi).any()
                    }
            };
            let reach = t.radius + CAP_REACH_PX * px;
            if past(reach, true) {
                away += 1;
            } else if past(reach, false) {
                cut += 1;
            }
        }
        TubesDrawn {
            capsules: count(&plan.capsules) + cut,
            flat: count(&plan.flat) - cut - away,
            out_of_view: plan.out_of_view,
        }
    }

    /// Whether `layer` is drawn see-through.
    pub(crate) fn see_through(layer: &TubesLayer) -> bool {
        layer.opacity < 1.0
    }

    /// Record `layer` into `pass` (opaque or see-through by its opacity).
    pub(crate) fn draw(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        layer: &TubesLayer,
        camera: &Camera,
        size: (u32, u32),
    ) {
        let Some(set) = self.sets.get(&layer.tubes) else {
            return;
        };
        let (Some(pieces), Some(values)) = (&set.pieces, &set.values) else {
            return;
        };
        if layer.opacity <= 0.0 || layer.visible_trees == 0 {
            return;
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let height = size.1.max(1) as f32;
        let (eye, per_px) = eye_and_pixel(camera, height);
        let (by_value, log, ends, row, colours) = match &layer.colour {
            TubeColour::Tree(colours) => (false, false, [0.0, 1.0], 0.0, colours.as_slice()),
            TubeColour::Value {
                scale,
                colormap,
                trees,
            } => (
                true,
                scale.is_log(),
                scale.ends(),
                colormap.row() as f32,
                trees.as_slice(),
            ),
        };
        let mut tree_colours = [NO_TREE; 32];
        for (c, given) in tree_colours.iter_mut().zip(colours) {
            *c = *given;
        }
        let (lo, hi) = layer.bounds;
        let view_proj = camera.view_proj(aspect);
        let planes = [0, 1, 2]
            .map(|k| Vec3::AXES[k].extend(lo[k]))
            .into_iter()
            .chain([0, 1, 2].map(|k| Vec3::AXES[k].extend(hi[k])))
            .chain([layer.clip.map_or(Vec4::ZERO, |c| c.half_space().into())]);
        let mut cuts = [[0.0; 4]; 7];
        for (cut, plane) in cuts.iter_mut().zip(planes) {
            *cut = depth_of(plane, view_proj, size);
        }
        let uniforms = Uniforms {
            view_proj: view_proj.to_cols_array(),
            eye: eye.to_array(),
            clip: layer.clip.map_or([0.0; 4], |c| c.half_space()),
            lo: lo
                .extend(if layer.clip.is_some() { 1.0 } else { 0.0 })
                .to_array(),
            hi: hi.extend(layer.opacity.min(1.0)).to_array(),
            look: [
                if by_value { 1.0 } else { 0.0 },
                if log { 1.0 } else { 0.0 },
                ends[0],
                ends[1],
            ],
            look2: [row, 0.0, per_px, 0.0],
            trees: [layer.visible_trees, 0, 0, 0],
            cuts,
            colours: tree_colours,
        };
        let buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("tube uniforms"),
                contents: bytemuck::bytes_of(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tubes"),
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
        let blended = usize::from(Self::see_through(layer));
        let plan = set.plan(layer, camera, size);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, pieces.slice(..));
        pass.set_vertex_buffer(1, values.slice(..));
        if layer.style == TubeStyle::Lines {
            pass.set_pipeline(&self.lines[blended]);
            // every piece in view, however wide
            let mut ranges: Vec<&Range<u32>> = plan.capsules.iter().chain(&plan.flat).collect();
            ranges.sort_unstable_by_key(|r| r.start);
            let mut all = Vec::new();
            for range in ranges {
                push(&mut all, range.clone());
            }
            for range in all {
                pass.draw(0..2, range);
            }
            return;
        }
        // the flat pieces first: a cap is drawn by its share of a pixel over what lies behind
        // it, which must be there by then
        if !plan.flat.is_empty() {
            pass.set_pipeline(&self.flat[blended]);
            for range in &plan.flat {
                pass.draw(0..4, range.clone());
            }
        }
        pass.set_index_buffer(self.corners.slice(..), wgpu::IndexFormat::Uint16);
        for (pipelines, ranges) in [(&self.tubes, &plan.capsules), (&self.cut, &plan.cut)] {
            if !ranges.is_empty() {
                pass.set_pipeline(&pipelines[blended]);
                for range in ranges {
                    pass.draw_indexed(0..CUBE.len() as u32, 0, range.clone());
                }
            }
        }
    }

    /// The nearest piece of `layer` under normalized device point `ndc` of a view of projection
    /// `view_proj`: its depth, its point and its index.
    pub(crate) fn pick(
        &self,
        layer: &TubesLayer,
        view_proj: Mat4,
        ndc: [f32; 2],
    ) -> Option<(f32, Vec3, u32)> {
        let set = self.sets.get(&layer.tubes)?;
        if layer.opacity <= 0.0 {
            return None;
        }
        let inverse = view_proj.inverse();
        let at = |z: f32| {
            let p = inverse * Vec4::new(ndc[0], ndc[1], z, 1.0);
            p.truncate() / p.w
        };
        let (near, far) = (at(0.0), at(1.0));
        let rd = (far - near).normalize_or_zero();
        if rd == Vec3::ZERO {
            return None;
        }
        let mut best: Option<(f32, u32)> = None;
        for (i, t) in set.cpu.iter().enumerate() {
            if t.tree >= MAX_TREES || (layer.visible_trees >> t.tree) & 1 == 0 {
                continue;
            }
            if let Some(s) = first_kept(near, rd, t, layer)
                && best.is_none_or(|(b, _)| s < b)
            {
                best = Some((s, i as u32));
            }
        }
        let (s, i) = best?;
        let p = near + rd * s;
        let clip = view_proj * p.extend(1.0);
        Some((clip.z / clip.w, p, i))
    }
}

/// Where the ray `ro + s rd` (`rd` of length 1) first meets the part of piece `t` that `layer`
/// keeps: on the capsule or on a cut face.
fn first_kept(ro: Vec3, rd: Vec3, t: &Tube, layer: &TubesLayer) -> Option<f32> {
    let t0 = capsule(ro, rd, t.a, t.b, t.radius)?;
    let far = t0 + (t.b - t.a).length() + 2.0 * t.radius + 1.0;
    let t1 = far - capsule(ro + rd * far, -rd, t.a, t.b, t.radius)?;
    let (mut ta, mut tb) = (t0, t1);
    let (lo, hi) = layer.bounds;
    for k in 0..3 {
        if rd[k].abs() < 1e-12 {
            if ro[k] < lo[k] || ro[k] > hi[k] {
                return None;
            }
        } else {
            let (s0, s1) = ((lo[k] - ro[k]) / rd[k], (hi[k] - ro[k]) / rd[k]);
            ta = ta.max(s0.min(s1));
            tb = tb.min(s0.max(s1));
        }
    }
    if let Some(clip) = layer.clip {
        let [mx, my, mz, c] = clip.half_space();
        let m = Vec3::new(mx, my, mz);
        let (d0, dd) = (m.dot(ro) - c, m.dot(rd));
        if dd.abs() < 1e-12 {
            if d0 > 0.0 {
                return None;
            }
        } else if dd > 0.0 {
            tb = tb.min(-d0 / dd);
        } else {
            ta = ta.max(-d0 / dd);
        }
    }
    (ta <= tb).then_some(ta)
}

/// The first point of the capsule `pa`-`pb` of radius `r` along the ray (`rd` of length 1).
fn capsule(ro: Vec3, rd: Vec3, pa: Vec3, pb: Vec3, r: f32) -> Option<f32> {
    let ba = pb - pa;
    let oa = ro - pa;
    let baba = ba.dot(ba);
    let bard = ba.dot(rd);
    let baoa = ba.dot(oa);
    let a = baba - bard * bard;
    let oc = if a > 1e-9 * baba.max(1e-12) {
        let b = baba * rd.dot(oa) - baoa * bard;
        let c = baba * oa.dot(oa) - baoa * baoa - r * r * baba;
        let h = b * b - a * c;
        if h < 0.0 {
            return None;
        }
        let s = (-b - h.sqrt()) / a;
        let y = baoa + s * bard;
        if y > 0.0 && y < baba {
            return (s >= 0.0).then_some(s);
        }
        if y <= 0.0 { oa } else { ro - pb }
    } else if bard > 0.0 {
        oa
    } else {
        ro - pb
    };
    let b = rd.dot(oc);
    let h = b * b - (oc.dot(oc) - r * r);
    if h < 0.0 {
        return None;
    }
    let s = -b - h.sqrt();
    (s >= 0.0).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ray_meets_a_capsule_on_its_body_and_its_caps() {
        let (a, b) = (Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
        let down = Vec3::new(0.0, 0.0, -1.0);
        let s = capsule(Vec3::new(0.0, 0.0, 100.0), down, a, b, 5.0).expect("the body");
        assert!((s - 95.0).abs() < 1e-3);
        let s = capsule(Vec3::new(13.0, 0.0, 100.0), down, a, b, 5.0).expect("a cap");
        assert!((s - 96.0).abs() < 1e-3);
        assert!(capsule(Vec3::new(16.0, 0.0, 100.0), down, a, b, 5.0).is_none());
        // along the axis, the nearer cap
        let s = capsule(Vec3::new(100.0, 0.0, 0.0), Vec3::NEG_X, a, b, 5.0).expect("the cap");
        assert!((s - 85.0).abs() < 1e-3);
    }
}

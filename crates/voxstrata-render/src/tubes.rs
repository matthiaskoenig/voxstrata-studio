//! Tubes: the host's pieces of trees on the GPU, drawn as ray-cast capsules or as lines; their
//! values (a lumen concentration) replaced without the pieces; picked on the CPU.

use std::collections::HashMap;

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

/// Tubes on the GPU, and a copy for picks.
struct TubeSet {
    pieces: Option<wgpu::Buffer>,
    values: Option<wgpu::Buffer>,
    cpu: Vec<Tube>,
}

/// The tubes the host added and the pipelines drawing them, opaque (writing depth) and
/// see-through (writing none), as capsules and as lines.
pub(crate) struct Tubes {
    tubes: [wgpu::RenderPipeline; 2],
    lines: [wgpu::RenderPipeline; 2],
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
        let pipeline = |lines: bool, write: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(if lines { "tube lines" } else { "tubes" }),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(if lines { "vs_line" } else { "vs_tube" }),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: if lines {
                        wgpu::PrimitiveTopology::LineList
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    // the box's back faces: a camera inside it still sees the capsule
                    cull_mode: (!lines).then_some(wgpu::Face::Front),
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
                    entry_point: Some(if lines { "fs_line" } else { "fs_tube" }),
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
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("tubes colour maps"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Tubes {
            tubes: [pipeline(false, true), pipeline(false, false)],
            lines: [pipeline(true, true), pipeline(true, false)],
            layout,
            colormaps: crate::volume::gpu::colormap_texture(gpu),
            sampler,
            sets: HashMap::new(),
        }
    }

    /// Upload `tubes` as `id`, replacing the tubes of that id; the number of them in trees past
    /// [`MAX_TREES`], which are not drawn.
    pub(crate) fn add(&mut self, gpu: &Gpu, id: TubesId, tubes: &[Tube]) -> u32 {
        let pieces: Vec<Piece> = tubes
            .iter()
            .map(|t| Piece {
                a: t.a.to_array(),
                radius: t.radius,
                b: t.b.to_array(),
                tree: u32::from(t.tree),
            })
            .collect();
        let values: Vec<f32> = tubes.iter().map(|t| t.value).collect();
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
            gpu.queue
                .write_buffer(buffer, 0, bytemuck::cast_slice(&values));
        }
    }

    /// Forget tubes `id`; whether there were any.
    pub(crate) fn remove(&mut self, id: TubesId) -> bool {
        self.sets.remove(&id).is_some()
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
        let Some(TubeSet {
            pieces: Some(pieces),
            values: Some(values),
            cpu,
        }) = self.sets.get(&layer.tubes)
        else {
            return;
        };
        if layer.opacity <= 0.0 || layer.visible_trees == 0 {
            return;
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let height = size.1.max(1) as f32;
        // the eye and the size of a pixel: in the world, or per unit of distance from the eye
        let (eye, per_px) = match camera.projection {
            Projection::Perspective { fov_y, .. } => {
                (camera.eye.extend(1.0), 2.0 * (0.5 * fov_y).tan() / height)
            }
            Projection::Orthographic { height: h, .. } => (
                (camera.target - camera.eye).normalize_or_zero().extend(0.0),
                h / height,
            ),
        };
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
        // the ray of an orthographic view starts before every piece
        let reach = cpu
            .iter()
            .map(|t| (t.b - t.a).length() + 2.0 * t.radius)
            .fold(0.0f32, f32::max)
            * 2.0
            + 1.0
            // a piece drawn a pixel wide (`MIN_WIDTH_PX`)
            + 4.0 * per_px;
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
            look2: [row, reach, per_px, 0.0],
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
        let (pipeline, vertices) = match layer.style {
            TubeStyle::Tubes => (&self.tubes[blended], 36),
            TubeStyle::Lines => (&self.lines[blended], 2),
        };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, pieces.slice(..));
        pass.set_vertex_buffer(1, values.slice(..));
        pass.draw(0..vertices, 0..cpu.len() as u32);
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

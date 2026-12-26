//! FEM surfaces: the host's triangles of a mesh's boundary or of a cut on the GPU, their values
//! replaced per time, drawn by one pass that pulls each triangle from storage buffers (its cell,
//! its tags, which of its sides carry an edge) and colours it by P1 or cell values; and picked by
//! the same pass writing the cell under the pixel.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::budgets::Ledger;
use crate::{
    Camera, EdgeStyle, FEM_TAGS, FemGeometry, FemId, FemLayer, FemValues, Gpu, Projection, Side,
};

/// The format of the target a pick writes the cell under its pixel into.
pub(crate) const PICK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;

/// The bit of a triangle that is a wall inside the mesh (fem.wgsl's `WALL`); bits 0 to 2 mark
/// the sides which are edges of the geometry.
const WALL: u32 = 1 << 6;

/// No triangle across a side (fem.wgsl's `NONE`).
const NONE: u32 = u32::MAX;

/// The `u32`s per triangle in its info: its tags, its bits and the triangles across its sides.
const INFO: usize = 5;

/// The `FLAG_*` bits of fem.wgsl.
const FLAG_CLIP: u32 = 1;
const FLAG_CLIP_KEEPS_PLANE: u32 = 2;
const FLAG_LIT: u32 = 4;
const FLAG_LOG: u32 = 8;
const FLAG_TINT: u32 = 16;
const FLAG_PER_CELL: u32 = 32;
const FLAG_ON_SURFACE: u32 = 64;

/// Why a FEM surface or its values were refused. The renderer is as before the call.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FemError {
    /// The adapter's vertex shaders cannot read storage buffers (as some GL ones), which the FEM
    /// pass pulls its triangles from; the other layers draw.
    #[error(
        "the adapter {adapter} cannot read storage buffers in vertex shaders, which FEM surfaces \
         need"
    )]
    NoVertexStorage {
        /// The adapter's name.
        adapter: String,
    },
    /// A buffer of the surface is larger than the device binds.
    #[error("the FEM {what} take {bytes} bytes, past the device's {limit} a buffer")]
    TooLarge {
        /// What the buffer holds.
        what: &'static str,
        /// Its size.
        bytes: u64,
        /// The most the device binds.
        limit: u64,
    },
    /// The surfaces would leave the brick atlas less than its least (a quarter of its budget),
    /// which a volume or voxel layer drawn beside them needs.
    #[error(
        "the FEM surfaces would take {bytes} bytes of the GPU's atlas budget, past the {available} \
         they may"
    )]
    OverBudget {
        /// The bytes all surfaces would take.
        bytes: u64,
        /// The most they may take.
        available: u64,
    },
    /// The geometry does not hold together.
    #[error("an invalid FEM surface: {0}")]
    Invalid(String),
}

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
    coloured: [u32; 4],
    tags: [[f32; 4]; FEM_TAGS as usize],
}

/// The values of a surface on the GPU.
struct Values {
    buffer: wgpu::Buffer,
    /// The number of values.
    len: u32,
    per_cell: bool,
    /// Whether a value a triangle reads is missing (not finite, or past those given).
    has_missing: bool,
}

/// A surface on the GPU: its positions, its triangles (three positions and the cell each), their
/// info ([`INFO`]), its values, and what decides how it is drawn.
struct Surface {
    positions: wgpu::Buffer,
    triangles: wgpu::Buffer,
    info: wgpu::Buffer,
    count: u32,
    /// The triangles of the boundary, the first: the rest are walls.
    boundary: u32,
    /// The tags of the walls.
    wall_tags: u32,
    /// The number of positions, and of cells (the largest named, plus one).
    vertices: u32,
    cells: u32,
    /// How the boundary closes: `Some(true)` closed and wound outwards (its triangles' fronts
    /// face out), `Some(false)` closed and wound inwards, `None` open.
    closed: Option<bool>,
    /// The corners of the positions' box.
    bounds: [glam::Vec3; 2],
    /// None until given.
    values: Option<Values>,
}

impl Surface {
    /// Destroy its buffers, giving their bytes back to `ledger`.
    fn destroy(self, ledger: &mut Ledger) {
        ledger.give(self.bytes());
        for buffer in [&self.positions, &self.triangles, &self.info] {
            buffer.destroy();
        }
        if let Some(v) = &self.values {
            v.buffer.destroy();
        }
    }

    /// The bytes of its data on the GPU.
    fn bytes(&self) -> u64 {
        self.positions.size()
            + self.triangles.size()
            + self.info.size()
            + self.values.as_ref().map_or(0, |v| v.buffer.size())
    }
}

/// How the triangles of a surface lie together: what lies across each side, and whether its boundary
/// closes. It is most of the work of taking a surface ([`crate::Renderer::add_fem`]), so a large one
/// is laid out where that holds nothing up, and taken with it
/// ([`crate::Renderer::add_fem_laid_out`]).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct FemLayout {
    #[cfg_attr(feature = "serde", serde(with = "crate::whole"))]
    info: Vec<u32>,
    closes: bool,
    /// How many positions and boundary triangles the surface has that it is of: with the number
    /// of triangles, what is held against a surface it is given with.
    of: [u32; 2],
}

impl FemLayout {
    /// The layout of `geometry`; none of one that is not taken either.
    pub fn of(geometry: &FemGeometry) -> Option<FemLayout> {
        check(geometry).ok()?;
        let boundary = geometry.boundary.min(geometry.triangles.len() as u32);
        let (info, closes) = layout(geometry, boundary as usize);
        Some(FemLayout {
            info,
            closes,
            of: [geometry.positions.len() as u32, boundary],
        })
    }

    /// Whether it can be that of `geometry`: as many triangles, positions and boundary triangles.
    /// One of another surface would draw wrong neighbours without a word, so one that does not
    /// fit is left and the surface laid out anew. (Two surfaces of the same three counts are
    /// not told apart: that the layout is the surface's own stays the caller's to see to.)
    pub fn fits(&self, geometry: &FemGeometry) -> bool {
        let n = geometry.triangles.len();
        let boundary = geometry.boundary.min(n as u32);
        self.info.len() == INFO * n && self.of == [geometry.positions.len() as u32, boundary]
    }
}

/// Whether the lists of `geometry` fit together.
fn check(geometry: &FemGeometry) -> Result<(), FemError> {
    let n = geometry.triangles.len();
    if geometry.cell_of.len() != n {
        return Err(FemError::Invalid(format!(
            "{} cells for {n} triangles (one each)",
            geometry.cell_of.len()
        )));
    }
    if !(geometry.tags.is_empty() || geometry.tags.len() == n) {
        return Err(FemError::Invalid(format!(
            "{} tags for {n} triangles (one each, or none)",
            geometry.tags.len()
        )));
    }
    let vertices = geometry.positions.len();
    if let Some(i) = geometry
        .triangles
        .iter()
        .flatten()
        .find(|&&i| i as usize >= vertices)
    {
        return Err(FemError::Invalid(format!(
            "a triangle names position {i}, past the {vertices} given"
        )));
    }
    // the sides are numbered below DOWN: three a triangle
    if 3 * n as u64 >= u64::from(DOWN) {
        return Err(FemError::Invalid(format!(
            "{n} triangles, past the {} a surface may have",
            (DOWN - 1) / 3
        )));
    }
    Ok(())
}

/// A surface checked and laid out for the GPU, before it is uploaded (its positions those
/// given).
pub(crate) struct Prepared<'a> {
    positions: &'a [[f32; 3]],
    triangles: Vec<[u32; 4]>,
    info: std::borrow::Cow<'a, [u32]>,
    boundary: u32,
    wall_tags: u32,
    cells: u32,
    closed: Option<bool>,
    bounds: [glam::Vec3; 2],
}

impl Prepared<'_> {
    /// The bytes it takes on the GPU: none without triangles, which upload nothing.
    pub(crate) fn bytes(&self) -> u64 {
        if self.triangles.is_empty() {
            return 0;
        }
        (std::mem::size_of_val(self.positions)
            + std::mem::size_of_val(self.triangles.as_slice())
            + std::mem::size_of_val(&*self.info)) as u64
    }
}

/// The pipelines of the FEM pass, made with the first surface: opaque with the checks of what
/// is kept (writing depth), opaque solid (all of a closed or open boundary, no fragment
/// discarded: both sides, or the front of a closed one wound outwards or inwards), see-through
/// (under the depth of what is opaque, writing none: the faces turned away first, then those
/// turned to the camera, so that a closed surface shows its far side under its near one) and
/// for picks (writing the cell).
struct Pipelines {
    opaque: wgpu::RenderPipeline,
    solid: wgpu::RenderPipeline,
    culled: [wgpu::RenderPipeline; 2],
    blended: [wgpu::RenderPipeline; 2],
    pick: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    colormaps: wgpu::TextureView,
    sampler: wgpu::Sampler,
}

/// The FEM surfaces the host added and the pipelines drawing them (none before the first).
#[derive(Default)]
pub(crate) struct Fems {
    pipelines: Option<Pipelines>,
    surfaces: HashMap<FemId, Surface>,
}

impl Pipelines {
    fn new(gpu: &Gpu) -> Pipelines {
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
                // fronts wound counter-clockwise on the screen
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
        Pipelines {
            opaque: pipeline("fem", true, None, colour.clone(), "fs_main"),
            solid: pipeline("fem solid", true, None, colour.clone(), "fs_solid"),
            culled: [wgpu::Face::Back, wgpu::Face::Front]
                .map(|cull| pipeline("fem culled", true, Some(cull), colour.clone(), "fs_solid")),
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
        }
    }
}

impl Fems {
    /// Make the pipelines now (a host about to add its first surface, before the frame that
    /// draws it); nothing where the adapter cannot draw surfaces.
    pub(crate) fn make_pipelines(&mut self, gpu: &Gpu) {
        if gpu.caps.vertex_storage {
            self.pipelines.get_or_insert_with(|| Pipelines::new(gpu));
        }
    }

    /// Check `geometry` for the GPU of `gpu` and lay it out for it.
    pub(crate) fn prepare<'a>(
        gpu: &Gpu,
        geometry: &'a FemGeometry,
        laid_out: Option<&'a FemLayout>,
    ) -> Result<Prepared<'a>, FemError> {
        if !gpu.caps.vertex_storage {
            return Err(FemError::NoVertexStorage {
                adapter: gpu.caps.adapter_name.clone(),
            });
        }
        check(geometry)?;
        let n = geometry.triangles.len();
        let boundary = geometry.boundary.min(n as u32);
        // laid out before the triangles are copied, so that its sides are dropped first
        let laid_out = laid_out.filter(|of| of.fits(geometry));
        let (info, closes) = match laid_out {
            Some(of) => ((&of.info).into(), of.closes),
            None => {
                let (info, closes) = layout(geometry, boundary as usize);
                (info.into(), closes)
            }
        };
        let triangles: Vec<[u32; 4]> = geometry
            .triangles
            .iter()
            .zip(&geometry.cell_of)
            .map(|(t, &cell)| [t[0], t[1], t[2], cell])
            .collect();
        let tag = |t: usize| geometry.tags.get(t).copied().unwrap_or(0);
        let prepared = Prepared {
            positions: &geometry.positions,
            triangles,
            info,
            boundary,
            wall_tags: (boundary as usize..n).fold(0, |all, t| all | tag(t)),
            cells: geometry
                .cell_of
                .iter()
                .max()
                .map_or(0, |&c| c.saturating_add(1)),
            closed: closes.then(|| outwards(geometry, boundary as usize)),
            bounds: geometry.positions.iter().fold(
                [glam::Vec3::INFINITY, glam::Vec3::NEG_INFINITY],
                |[lo, hi], &p| [lo.min(p.into()), hi.max(p.into())],
            ),
        };
        let limit = storage_limit(gpu);
        for (what, bytes) in [
            ("positions", std::mem::size_of_val(prepared.positions)),
            (
                "triangles",
                std::mem::size_of_val(prepared.triangles.as_slice()),
            ),
            ("triangle info", std::mem::size_of_val(&*prepared.info)),
        ] {
            if bytes as u64 > limit {
                return Err(FemError::TooLarge {
                    what,
                    bytes: bytes as u64,
                    limit,
                });
            }
        }
        Ok(prepared)
    }

    /// Upload `prepared` as `id`, replacing the surface of that id and its values (missing
    /// until given): the old one is destroyed first. The pipelines are made with the first
    /// surface.
    pub(crate) fn insert(
        &mut self,
        gpu: &Gpu,
        id: FemId,
        prepared: Prepared<'_>,
        ledger: &mut Ledger,
    ) {
        self.remove(id, ledger);
        if prepared.triangles.is_empty() {
            return;
        }
        self.pipelines.get_or_insert_with(|| Pipelines::new(gpu));
        let buffer = |label: &str, contents: &[u8]| {
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage: wgpu::BufferUsages::STORAGE,
                })
        };
        ledger.take(prepared.bytes());
        let surface = Surface {
            positions: buffer("fem positions", bytemuck::cast_slice(prepared.positions)),
            triangles: buffer("fem triangles", bytemuck::cast_slice(&prepared.triangles)),
            info: buffer("fem triangle info", bytemuck::cast_slice(&prepared.info)),
            count: prepared.triangles.len() as u32,
            boundary: prepared.boundary,
            wall_tags: prepared.wall_tags,
            vertices: prepared.positions.len() as u32,
            cells: prepared.cells,
            closed: prepared.closed,
            bounds: prepared.bounds,
            values: None,
        };
        self.surfaces.insert(id, surface);
    }

    /// Whether there is a surface `id`.
    pub(crate) fn contains(&self, id: FemId) -> bool {
        self.surfaces.contains_key(&id)
    }

    /// The bytes surface `id` holds on the GPU (0 for none).
    pub(crate) fn bytes_of(&self, id: FemId) -> u64 {
        self.surfaces.get(&id).map_or(0, Surface::bytes)
    }

    /// The bytes of the values of surface `id` on the GPU (0 for none).
    pub(crate) fn value_bytes_of(&self, id: FemId) -> u64 {
        self.surfaces
            .get(&id)
            .and_then(|s| s.values.as_ref())
            .map_or(0, |v| v.buffer.size())
    }

    /// Check `values` for surface `id` on the GPU of `gpu`: the bytes they take there, or why
    /// they are refused.
    pub(crate) fn check_values(gpu: &Gpu, values: &FemValues<'_>) -> Result<u64, FemError> {
        let (FemValues::Nodal(v) | FemValues::PerCell(v)) = values;
        let bytes = std::mem::size_of_val(*v) as u64;
        let limit = storage_limit(gpu);
        if bytes > limit {
            return Err(FemError::TooLarge {
                what: "values",
                bytes,
                limit,
            });
        }
        Ok(bytes)
    }

    /// Give surface `id` the values `values` (a value past those given is missing), checked
    /// with [`Fems::check_values`].
    /// Values of another length replace the buffer, the old one destroyed first.
    pub(crate) fn set_values(
        &mut self,
        gpu: &Gpu,
        id: FemId,
        values: FemValues<'_>,
        ledger: &mut Ledger,
    ) {
        let Some(surface) = self.surfaces.get_mut(&id) else {
            return;
        };
        let (values, per_cell) = match values {
            FemValues::Nodal(v) => (v, false),
            FemValues::PerCell(v) => (v, true),
        };
        let needed = if per_cell {
            surface.cells
        } else {
            surface.vertices
        };
        let has_missing =
            (values.len() as u64) < u64::from(needed) || values.iter().any(|v| !v.is_finite());
        let same = surface
            .values
            .as_ref()
            .is_some_and(|v| v.len as usize == values.len());
        if !same && let Some(old) = surface.values.take() {
            ledger.give(old.buffer.size());
            old.buffer.destroy();
        }
        if values.is_empty() {
            return;
        }
        match &mut surface.values {
            Some(old) if old.len as usize == values.len() => {
                gpu.queue
                    .write_buffer(&old.buffer, 0, bytemuck::cast_slice(values));
                old.per_cell = per_cell;
                old.has_missing = has_missing;
            }
            slot => {
                ledger.take(std::mem::size_of_val(values) as u64);
                let buffer = gpu
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("fem values"),
                        contents: bytemuck::cast_slice(values),
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                    });
                *slot = Some(Values {
                    buffer,
                    len: values.len() as u32,
                    per_cell,
                    has_missing,
                });
            }
        }
    }

    /// Forget surface `id`, destroying its buffers; whether there was one.
    pub(crate) fn remove(&mut self, id: FemId, ledger: &mut Ledger) -> bool {
        match self.surfaces.remove(&id) {
            Some(surface) => {
                surface.destroy(ledger);
                true
            }
            None => false,
        }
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
    /// [`PICK_FORMAT`] target). The walls are drawn only while a tag of theirs is shown; a
    /// boundary drawn whole (no clip, no wall shown, no value missing drawn in no colour) is
    /// drawn with no fragment discarded, and only its fronts where it is closed and wholly in
    /// front of the camera.
    pub(crate) fn draw(
        &self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        layer: &FemLayer,
        camera: &Camera,
        size: (u32, u32),
        pick: bool,
    ) {
        let (Some(surface), Some(p)) = (self.surfaces.get(&layer.fem), &self.pipelines) else {
            return;
        };
        if layer.opacity <= 0.0 {
            return;
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let view_proj = camera.view_proj(aspect);
        let eye = match camera.projection {
            Projection::Perspective { .. } => camera.eye.extend(1.0),
            Projection::Orthographic { .. } => {
                (camera.target - camera.eye).normalize_or_zero().extend(0.0)
            }
        };
        let mut tags = [[0.0; 4]; FEM_TAGS as usize];
        for (c, given) in tags.iter_mut().zip(&layer.tag_colours) {
            *c = *given;
        }
        let coloured = match layer.tag_colours.len() {
            0 => 0,
            n if n >= FEM_TAGS as usize => u32::MAX,
            n => (1u32 << n) - 1,
        };
        let (values_len, per_cell, has_missing) = surface
            .values
            .as_ref()
            .map_or((0, false, true), |v| (v.len, v.per_cell, v.has_missing));
        let bit = |on: bool, flag: u32| if on { flag } else { 0 };
        let flags = bit(layer.clip.is_some(), FLAG_CLIP)
            | bit(
                layer.clip.is_some_and(|c| c.keep == Side::Above),
                FLAG_CLIP_KEEPS_PLANE,
            )
            | bit(layer.lit, FLAG_LIT)
            | bit(layer.scale.is_log(), FLAG_LOG)
            | bit(layer.tag_tint, FLAG_TINT)
            | bit(per_cell, FLAG_PER_CELL)
            | bit(layer.on_surface, FLAG_ON_SURFACE);
        let [lo, hi] = layer.scale.ends();
        let uniforms = Uniforms {
            view_proj: view_proj.to_cols_array(),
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
                values_len,
            ],
            coloured: [coloured, 0, 0, 0],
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
        // without values, the positions stand in for them (none is read)
        let values = surface
            .values
            .as_ref()
            .map_or(&surface.positions, |v| &v.buffer);
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fem"),
            layout: &p.layout,
            entries: &[
                entry(0, buffer.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&p.colormaps)),
                entry(2, wgpu::BindingResource::Sampler(&p.sampler)),
                entry(3, surface.positions.as_entire_binding()),
                entry(4, surface.triangles.as_entire_binding()),
                entry(5, surface.info.as_entire_binding()),
                entry(6, values.as_entire_binding()),
            ],
        });
        pass.set_bind_group(0, &bind_group, &[]);
        let walls_shown = layer.tags_shown & surface.wall_tags != 0;
        let drawn = if walls_shown {
            surface.count
        } else {
            surface.boundary
        };
        let whole =
            layer.clip.is_none() && !walls_shown && !(layer.missing[3] <= 0.0 && has_missing);
        let pipelines: &[wgpu::RenderPipeline] = if pick {
            std::slice::from_ref(&p.pick)
        } else if Self::see_through(layer) {
            &p.blended
        } else if !whole {
            std::slice::from_ref(&p.opaque)
        } else {
            match surface.closed {
                Some(outwards) if in_front(view_proj, surface.bounds) => {
                    std::slice::from_ref(&p.culled[usize::from(!outwards)])
                }
                _ => std::slice::from_ref(&p.solid),
            }
        };
        for pipeline in pipelines {
            pass.set_pipeline(pipeline);
            pass.draw(0..3 * drawn, 0..1);
        }
    }
}

/// Whether the box `[lo, hi]` lies wholly in front of the near plane of `view_proj`: no
/// triangle in it is cut by the plane, and a perspective camera is outside it.
fn in_front(view_proj: glam::Mat4, [lo, hi]: [glam::Vec3; 2]) -> bool {
    (0..8).all(|i| {
        let corner = glam::Vec3::new(
            if i & 1 == 0 { lo.x } else { hi.x },
            if i & 2 == 0 { lo.y } else { hi.y },
            if i & 4 == 0 { lo.z } else { hi.z },
        );
        let c = view_proj * corner.extend(1.0);
        c.w > 0.0 && c.z > 0.0
    })
}

/// The most bytes a storage buffer of the device binds.
fn storage_limit(gpu: &Gpu) -> u64 {
    let limits = &gpu.caps.limits;
    limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size)
}

/// Side `k` of triangle `t` (opposite its corner `k`) as it runs: from corner `k + 1` to `k + 2`.
fn side(t: &[u32; 3], k: usize) -> (u32, u32) {
    (t[(k + 1) % 3], t[(k + 2) % 3])
}

/// A side running from its smaller position to its larger (0), or the other way ([`DOWN`]),
/// in the top bit of a side's number.
const DOWN: u32 = 1 << 31;

/// Per triangle of `geometry`, [`INFO`] words: its tags; its bits (bit `k` where its side `k`
/// is one of the geometry's edges, [`WALL`] for a wall inside the mesh); and per side the
/// triangle across it ([`NONE`] for none). The triangle across a side runs along it the other
/// way (as the next of a surface wound one way), is not the triangle's twin (a wall's other
/// face) and, of several, is a boundary triangle for one of the boundary and a wall for a wall
/// (else the first); with none running the other way, one running the same way stands in (a
/// surface not wound one way). And whether the first `boundary` triangles close: each side
/// among them run once each way among them.
///
/// The sides are grouped by their smaller position (counted, no allocation per side), each as
/// its larger position, the corner off it and its number `3 t + k` (side `k` of triangle `t`,
/// with [`DOWN`]); sorted in each group by the larger position, the sides along one line lie
/// next to each other, so neither a side's neighbours nor the edges are looked up elsewhere.
/// Their numbers must stay below [`DOWN`].
fn layout(geometry: &FemGeometry, boundary: usize) -> (Vec<u32>, bool) {
    let triangles = &geometry.triangles;
    let vertices = geometry.positions.len();
    let mut start = vec![0u32; vertices + 1];
    for t in triangles {
        for k in 0..3 {
            let (a, b) = side(t, k);
            start[a.min(b) as usize + 1] += 1;
        }
    }
    for p in 0..vertices {
        start[p + 1] += start[p];
    }
    let mut sides = vec![[0u32; 3]; 3 * triangles.len()];
    {
        let mut next = start.clone();
        for (i, t) in triangles.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = side(t, k);
                let number = 3 * i as u32 + k as u32;
                let at = &mut next[a.min(b) as usize];
                sides[*at as usize] = [a.max(b), t[k], number | if a > b { DOWN } else { 0 }];
                *at += 1;
            }
        }
    }
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let mut edges: Vec<(u32, u32)> = geometry.edges.iter().map(|e| key(e[0], e[1])).collect();
    edges.sort_unstable();
    edges.dedup();
    let mut edges = edges.into_iter().peekable();
    let wall = |t: u32| u64::from(t) >= u64::from(geometry.boundary);
    let mut info = Vec::with_capacity(INFO * triangles.len());
    for (i, _) in triangles.iter().enumerate() {
        let tags = geometry.tags.get(i).copied().unwrap_or(0);
        info.extend([
            tags,
            if wall(i as u32) { WALL } else { 0 },
            NONE,
            NONE,
            NONE,
        ]);
    }
    let mut closes = boundary > 0;
    for a in 0..vertices {
        let group = &mut sides[start[a] as usize..start[a + 1] as usize];
        // by the larger position, then in the triangles' order
        group.sort_unstable_by_key(|s| (s[0], s[2] & !DOWN));
        for line in group.chunk_by(|x, y| x[0] == y[0]) {
            let here = (a as u32, line[0][0]);
            while edges.next_if(|&e| e < here).is_some() {}
            let edge = edges.peek() == Some(&here);
            let mut runs = [0u32; 2];
            for s in line {
                let (t, k) = ((s[2] & !DOWN) / 3, (s[2] & !DOWN) % 3);
                if (t as usize) < boundary {
                    runs[usize::from(s[2] & DOWN != 0)] += 1;
                }
                let at = INFO * t as usize;
                if edge {
                    info[at + 1] |= 1 << k;
                }
                // of the others along the line running `down` or not: one as much a wall,
                // else the first (not the triangle itself nor its twin, with the same corner
                // off the line)
                let pick = |down: bool| {
                    let mut first = None;
                    for o in line {
                        let other = (o[2] & !DOWN) / 3;
                        if (o[2] & DOWN != 0) != down || other == t || o[1] == s[1] {
                            continue;
                        }
                        if wall(other) == wall(t) {
                            return Some(other);
                        }
                        first.get_or_insert(other);
                    }
                    first
                };
                let down = s[2] & DOWN != 0;
                info[at + 2 + k as usize] = pick(!down).or_else(|| pick(down)).unwrap_or(NONE);
            }
            if runs != [0, 0] && runs != [1, 1] {
                closes = false;
            }
        }
    }
    (info, closes)
}

/// Whether the first `boundary` triangles of `geometry`, closing, are wound outwards (their
/// volume positive).
fn outwards(geometry: &FemGeometry, boundary: usize) -> bool {
    let p = |i: u32| glam::DVec3::from(geometry.positions[i as usize].map(f64::from));
    let volume: f64 = geometry.triangles[..boundary]
        .iter()
        .map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))))
        .sum();
    volume > 0.0
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;

    /// The neighbours by hash maps, as first written (for [`info`]'s test).
    ///
    /// Per triangle of `geometry`, [`INFO`] words: its tags; its bits (bit `k` where its side `k`
    /// is one of the geometry's edges, [`WALL`] for a wall inside the mesh); and per side the
    /// triangle across it ([`NONE`] for none). The triangle across a side runs along it the other
    /// way (as the next of a surface wound one way), is not the triangle's twin (a wall's other
    /// face) and, of several, is a boundary triangle for one of the boundary and a wall for a wall;
    /// with none running the other way, one running the same way stands in (a surface not wound
    /// one way).
    fn reference_info(geometry: &FemGeometry) -> Vec<u32> {
        let key = |(a, b): (u32, u32)| if a < b { (a, b) } else { (b, a) };
        let edges: HashSet<(u32, u32)> = geometry.edges.iter().map(|e| key((e[0], e[1]))).collect();
        let triangles = &geometry.triangles;
        let mut running: HashMap<(u32, u32), Vec<u32>> =
            HashMap::with_capacity(3 * triangles.len());
        for (i, t) in triangles.iter().enumerate() {
            for k in 0..3 {
                running.entry(side(t, k)).or_default().push(i as u32);
            }
        }
        let wall = |i: usize| i as u64 >= u64::from(geometry.boundary);
        let mut out = Vec::with_capacity(INFO * triangles.len());
        for (i, t) in triangles.iter().enumerate() {
            let mut bits = if wall(i) { WALL } else { 0 };
            let mut across = [NONE; 3];
            for (k, n) in across.iter_mut().enumerate() {
                let (a, b) = side(t, k);
                if edges.contains(&key((a, b))) {
                    bits |= 1 << k;
                }
                let others = |run: (u32, u32)| {
                    running
                        .get(&run)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|&o| o as usize != i && !twins(t, &triangles[o as usize]))
                        .collect::<Vec<u32>>()
                };
                let mut found = others((b, a));
                if found.is_empty() {
                    found = others((a, b));
                }
                *n = found
                    .iter()
                    .copied()
                    .find(|&o| wall(o as usize) == wall(i))
                    .or(found.first().copied())
                    .unwrap_or(NONE);
            }
            out.extend([geometry.tags.get(i).copied().unwrap_or(0), bits]);
            out.extend(across);
        }
        out
    }

    /// Whether the first `boundary` triangles of `geometry` close (each side run once each way),
    /// and then whether they are wound outwards (their volume positive).
    fn reference_closed(geometry: &FemGeometry, boundary: usize) -> Option<bool> {
        let triangles = &geometry.triangles[..boundary];
        if triangles.is_empty() {
            return None;
        }
        let mut runs: HashMap<(u32, u32), u32> = HashMap::with_capacity(3 * triangles.len());
        for t in triangles {
            for k in 0..3 {
                *runs.entry(side(t, k)).or_default() += 1;
            }
        }
        let closes = runs
            .iter()
            .all(|(&(a, b), &n)| n == 1 && runs.get(&(b, a)) == Some(&1));
        if !closes {
            return None;
        }
        let p = |i: u32| glam::DVec3::from(geometry.positions[i as usize].map(f64::from));
        let volume: f64 = triangles
            .iter()
            .map(|t| p(t[0]).dot(p(t[1]).cross(p(t[2]))))
            .sum();
        Some(volume > 0.0)
    }

    fn info_of(geometry: &FemGeometry) -> Vec<u32> {
        layout(geometry, geometry.boundary as usize).0
    }

    fn closed_of(geometry: &FemGeometry, boundary: usize) -> Option<bool> {
        layout(geometry, boundary)
            .1
            .then(|| outwards(geometry, boundary))
    }

    /// Whether triangles `a` and `b` have the same corners (a wall's two faces).
    fn twins(a: &[u32; 3], b: &[u32; 3]) -> bool {
        let mut a = *a;
        let mut b = *b;
        a.sort_unstable();
        b.sort_unstable();
        a == b
    }

    /// A surface of `n` triangles over `vertices` positions drawn by a fixed pseudo-random
    /// sequence (sides shared by several triangles, either way, twins), the last third walls.
    fn tangle(n: usize, vertices: u32, seed: u64) -> FemGeometry {
        let mut state = seed;
        let mut next = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as u32
        };
        let mut triangles: Vec<[u32; 3]> = Vec::with_capacity(n);
        while triangles.len() < n {
            let t = [next() % vertices, next() % vertices, next() % vertices];
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                continue;
            }
            triangles.push(t);
            // now and then the triangle's twin, a wall's other face
            if next() % 5 == 0 && triangles.len() < n {
                triangles.push([t[0], t[2], t[1]]);
            }
        }
        let positions = (0..vertices)
            .map(|i| [i as f32, (i * i % 7) as f32, (i % 3) as f32])
            .collect();
        let edges = (0..n / 4)
            .map(|_| [next() % vertices, next() % vertices])
            .collect();
        FemGeometry {
            positions,
            cell_of: (0..n as u32).collect(),
            tags: (0..n as u32).map(|t| 1 << (t % 4)).collect(),
            boundary: (2 * n / 3) as u32,
            triangles,
            edges,
        }
    }

    /// A closed surface: the boundary of a grid of `n`^3 unit cubes, two triangles a face,
    /// wound outwards.
    fn closed_box(n: u32) -> FemGeometry {
        let at = |x: u32, y: u32, z: u32| x + (n + 1) * (y + (n + 1) * z);
        let mut triangles = Vec::new();
        for i in 0..n {
            for j in 0..n {
                // the faces z = 0 and z = n, y = 0 and y = n, x = 0 and x = n
                let quads = [
                    [
                        at(i, j, 0),
                        at(i, j + 1, 0),
                        at(i + 1, j + 1, 0),
                        at(i + 1, j, 0),
                    ],
                    [
                        at(i, j, n),
                        at(i + 1, j, n),
                        at(i + 1, j + 1, n),
                        at(i, j + 1, n),
                    ],
                    [
                        at(i, 0, j),
                        at(i + 1, 0, j),
                        at(i + 1, 0, j + 1),
                        at(i, 0, j + 1),
                    ],
                    [
                        at(i, n, j),
                        at(i, n, j + 1),
                        at(i + 1, n, j + 1),
                        at(i + 1, n, j),
                    ],
                    [
                        at(0, i, j),
                        at(0, i, j + 1),
                        at(0, i + 1, j + 1),
                        at(0, i + 1, j),
                    ],
                    [
                        at(n, i, j),
                        at(n, i + 1, j),
                        at(n, i + 1, j + 1),
                        at(n, i, j + 1),
                    ],
                ];
                for q in quads {
                    triangles.push([q[0], q[1], q[2]]);
                    triangles.push([q[0], q[2], q[3]]);
                }
            }
        }
        let count = triangles.len();
        FemGeometry {
            positions: (0..(n + 1).pow(3))
                .map(|i| {
                    let (x, y, z) = (i % (n + 1), (i / (n + 1)) % (n + 1), i / (n + 1).pow(2));
                    [x as f32, y as f32, z as f32]
                })
                .collect(),
            cell_of: (0..count as u32).collect(),
            tags: Vec::new(),
            boundary: count as u32,
            triangles,
            edges: Vec::new(),
        }
    }

    #[test]
    fn the_sides_by_sorting_find_what_the_hash_maps_found() {
        let mut meshes = vec![closed_box(1), closed_box(3)];
        for (n, vertices, seed) in [(40, 12, 1), (300, 30, 2), (2000, 200, 3), (500, 9, 4)] {
            meshes.push(tangle(n, vertices, seed));
        }
        for (m, geometry) in meshes.iter().enumerate() {
            assert_eq!(info_of(geometry), reference_info(geometry), "mesh {m}");
            for boundary in [
                0,
                1,
                geometry.triangles.len() / 2,
                geometry.boundary as usize,
            ] {
                assert_eq!(
                    closed_of(geometry, boundary),
                    reference_closed(geometry, boundary),
                    "mesh {m}, {boundary} boundary triangles"
                );
            }
        }
        // the boxes close, wound outwards; the tangles do not
        assert_eq!(closed_of(&meshes[1], meshes[1].triangles.len()), Some(true));
        assert_eq!(closed_of(&meshes[2], meshes[2].boundary as usize), None);
    }

    #[test]
    fn each_side_knows_whether_it_is_an_edge_and_what_lies_across_it() {
        // two triangles sharing the side 0-2; the outline given is 0-1 and 2-3; the second
        // triangle is a wall, its twin (the wall's other face) the third
        let geometry = FemGeometry {
            positions: vec![[0.0; 3]; 4],
            triangles: vec![[0, 1, 2], [0, 2, 3], [0, 3, 2]],
            cell_of: vec![0, 1, 2],
            tags: vec![0, 1, 1],
            boundary: 1,
            edges: vec![[1, 0], [2, 3]],
        };
        let info = info_of(&geometry);
        // triangle 0: side 0 is 1-2 (none across), side 1 is 2-0 (the wall face running 0-2),
        // side 2 is 0-1 (an edge, none across)
        assert_eq!(info[..5], [0, 1 << 2, NONE, 1, NONE]);
        // triangle 1: side 0 is 2-3 (an edge), side 1 is 3-0 (only its twin across), side 2
        // is 0-2 (triangle 0, the boundary standing in for a wall across it)
        assert_eq!(info[5..10], [1, WALL | 1, NONE, NONE, 0]);
        // its twin: side 0 is 3-2 (an edge), side 1 is 2-0 (triangle 0 runs it the same way,
        // standing in), side 2 is 0-3
        assert_eq!(info[10..15], [1, WALL | 1, NONE, 0, NONE]);
    }

    #[test]
    fn a_surface_is_laid_out_apart_from_the_renderer() {
        let mut geometry = closed_box(3);
        let made = FemLayout::of(&geometry).unwrap();
        let (info, closes) = layout(&geometry, geometry.boundary as usize);
        assert_eq!((made.info, made.closes), (info, closes));
        // it is taken with its own surface, and not with one of as many triangles alone
        let made = FemLayout::of(&geometry).unwrap();
        assert!(made.fits(&geometry));
        let mut another = geometry.clone();
        another.positions.push([9.0, 9.0, 9.0]);
        assert!(!made.fits(&another), "a position more");
        another = geometry.clone();
        another.boundary -= 1;
        assert!(!made.fits(&another), "another boundary");
        another = geometry.clone();
        another.triangles.pop();
        another.cell_of.pop();
        assert!(!made.fits(&another), "a triangle less");
        geometry.triangles[0][0] = u32::MAX;
        assert_eq!(FemLayout::of(&geometry), None, "it names no position");
        geometry = closed_box(3);
        geometry.cell_of.pop();
        assert_eq!(FemLayout::of(&geometry), None, "a triangle has no cell");
    }

    #[test]
    fn a_closed_boundary_knows_its_winding() {
        // a tetrahedron wound outwards, then inwards, then with a face missing
        let mut geometry = FemGeometry {
            positions: vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
            ],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
            cell_of: vec![0; 4],
            tags: Vec::new(),
            boundary: 4,
            edges: Vec::new(),
        };
        assert_eq!(closed_of(&geometry, 4), Some(true));
        for t in &mut geometry.triangles {
            t.swap(1, 2);
        }
        assert_eq!(closed_of(&geometry, 4), Some(false));
        assert_eq!(closed_of(&geometry, 3), None);
    }
}

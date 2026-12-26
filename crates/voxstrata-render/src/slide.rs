//! Slides: the tiles of a pyramid of 2D images (a whole-slide image) on the plane z = 0 of the
//! world, drawn under everything else.
//!
//! A host registers a slide's pyramid ([`crate::Renderer::add_slide`]): per level its size, the
//! size of its tiles, its pixel size and where its pixel (0, 0) is centred. Each frame the
//! renderer plans what a view shows of a slide layer ([`Plan`]): the level whose pixel is the
//! coarsest not coarser than a device pixel (coarser while the view's share of the budget
//! cannot hold that level's tiles in view) and its tiles in view, nearest the view's centre
//! first ([`crate::Renderer::slide_requests`]: the host reads those missing). A tile not there
//! yet is drawn from a coarser one which is, else from the finer ones of the level below.
//!
//! The tiles live on the GPU as textures with an apron of one texel on every side holding the
//! edge texels of their neighbours (copied in as each arrives, the image's own edge repeated at
//! its border), so that filtering across tile borders is that of one image: no seams. They are
//! kept within the slide budget ([`crate::Budgets::gpu_slide_bytes`]), shared by the views and
//! split among those showing a slide, the least recently used out first and never one drawn in
//! the frame.
//!
//! Magnified, each pixel of the slide is drawn flat with an edge of one device pixel; minified,
//! filtered linearly. Brightness and contrast act on its colours as stored (sRGB), then its
//! opacity. Seen along z by an orthographic camera (a 2D view) a slide lies under everything
//! drawn; in other views it is a plane depth tested as such, behind any surface on z = 0.

use std::collections::{HashMap, HashSet};

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, Vec3, Vec4};
use wgpu::util::DeviceExt;

use crate::{Camera, Gpu, Projection, SlideLayer};

/// The id of a slide the host added to the renderer.
pub type SlideId = u64;

/// One level of a slide's pyramid.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SlideLevel {
    /// Its pixels, `[rows, cols]`.
    pub size: [u32; 2],
    /// The pixels of a tile (the last row and column of tiles may be smaller), `[rows, cols]`.
    pub tile: [u32; 2],
    /// The size of its (square) pixels, world units.
    pub um_per_px: f64,
    /// The centre of its pixel (row 0, col 0), world `[x, y]`: x along the columns, y along the
    /// rows.
    pub origin_um: [f64; 2],
}

impl SlideLevel {
    /// Its tiles, `[rows, cols]`.
    pub fn tiles(&self) -> [u32; 2] {
        [
            self.size[0].div_ceil(self.tile[0].max(1)),
            self.size[1].div_ceil(self.tile[1].max(1)),
        ]
    }

    /// The pixels of tile `[row, col]`, `[rows, cols]` (less at the last row and column).
    pub fn tile_size(&self, tile: [u32; 2]) -> [u32; 2] {
        [
            self.tile[0].min(self.size[0].saturating_sub(tile[0] * self.tile[0])),
            self.tile[1].min(self.size[1].saturating_sub(tile[1] * self.tile[1])),
        ]
    }

    /// The part of the world tile `[row, col]` covers: `[x0, y0, x1, y1]`, from the edge of its
    /// first pixel to that of its last.
    pub fn tile_box(&self, tile: [u32; 2]) -> [f64; 4] {
        let [rows, cols] = self.tile_size(tile);
        let s = self.um_per_px;
        let r0 = f64::from(tile[0] * self.tile[0]);
        let c0 = f64::from(tile[1] * self.tile[1]);
        [
            self.origin_um[0] + (c0 - 0.5) * s,
            self.origin_um[1] + (r0 - 0.5) * s,
            self.origin_um[0] + (c0 + f64::from(cols) - 0.5) * s,
            self.origin_um[1] + (r0 + f64::from(rows) - 0.5) * s,
        ]
    }

    /// The part of the world the level covers, `[x0, y0, x1, y1]`.
    pub fn bounds(&self) -> [f64; 4] {
        let s = self.um_per_px;
        [
            self.origin_um[0] - 0.5 * s,
            self.origin_um[1] - 0.5 * s,
            self.origin_um[0] + (f64::from(self.size[1]) - 0.5) * s,
            self.origin_um[1] + (f64::from(self.size[0]) - 0.5) * s,
        ]
    }

    /// The pixel coordinates (pixel `j` spans `[j, j + 1)`) of world point `p`.
    fn texel_of(&self, p: DVec2) -> DVec2 {
        (p - DVec2::from(self.origin_um)) / self.um_per_px + 0.5
    }

    /// The tiles which the part of the world `area` (`[x0, y0, x1, y1]`) touches: rows and
    /// columns `[first, end)`.
    pub(crate) fn tiles_in(&self, area: [f64; 4]) -> ([u32; 2], [u32; 2]) {
        let range = |lo: f64, hi: f64, origin: f64, n: u32, t: u32| -> [u32; 2] {
            let s = self.um_per_px;
            // pixel j covers [o + (j - 1/2) s, o + (j + 1/2) s); the area's end is not in it
            let first = ((lo - origin) / s + 0.5).floor().max(0.0);
            let last = (((hi - origin) / s + 0.5).ceil() - 1.0).min(f64::from(n) - 1.0);
            if last < first || n == 0 {
                return [0, 0];
            }
            [first as u32 / t.max(1), last as u32 / t.max(1) + 1]
        };
        (
            range(
                area[1],
                area[3],
                self.origin_um[1],
                self.size[0],
                self.tile[0],
            ),
            range(
                area[0],
                area[2],
                self.origin_um[0],
                self.size[1],
                self.tile[1],
            ),
        )
    }
}

/// A slide's pyramid: its levels, the finest (level 0) first, each coarser than the one before.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SlidePyramid {
    /// The levels.
    pub levels: Vec<SlideLevel>,
}

/// A tile of a slide's pyramid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TileKey {
    /// Its level (0 the finest).
    pub level: u8,
    /// Its place in the level's tiles, `[row, col]`.
    pub tile: [u32; 2],
}

/// The pixels of a tile: RGBA bytes as stored (sRGB), row by row. The alpha of a pixel is 0 or 255,
/// nothing between: a pixel of alpha 0 is clear, and its colour is 0 as well, as it is filtered
/// with those beside it and the colour of what is filtered is divided by its alpha. (A pixel
/// stored with an alpha between the two would be drawn too bright. The readers of slides and of
/// maps write only the two.)
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Rgba8Tile {
    /// Its pixels, `[rows, cols]`.
    pub size: [u32; 2],
    /// `4 rows cols` bytes.
    pub pixels: Vec<u8>,
}

/// The relative difference of pixel sizes taken as equal.
pub const PIXEL_SIZE_TOLERANCE: f64 = 1e-6;

/// The tile of `pyramid` (`[rows, cols]`) too large for the textures of a GPU of at most
/// `max_side` pixels a side (with the texel of its neighbours around it), if any: the slide is
/// then not drawn, its tiles never read.
pub fn oversized_tile(pyramid: &SlidePyramid, max_side: u32) -> Option<[u32; 2]> {
    pyramid
        .levels
        .iter()
        .map(|l| l.tile)
        .find(|t| t[0].saturating_add(2) > max_side || t[1].saturating_add(2) > max_side)
}

/// The most pixels a side of a slide's tile on a GPU of at most `max_side` pixels a side.
pub fn most_tile_side(max_side: u32) -> u32 {
    max_side.saturating_sub(2)
}

/// The level of `pyramid` drawn at `um_per_px` world units per device pixel: the coarsest whose
/// pixel is not coarser than the screen's (never magnified while a finer level is there); level 0
/// where even its pixel is coarser.
pub fn choose_level(pyramid: &SlidePyramid, um_per_px: f64) -> u8 {
    let mut chosen = 0;
    for (k, level) in pyramid.levels.iter().enumerate() {
        if level.um_per_px <= um_per_px * (1.0 + PIXEL_SIZE_TOLERANCE) {
            chosen = k;
        }
    }
    chosen as u8
}

/// What a view of `camera` at `size` px sees of the plane z = 0: the box of it in view
/// (`[x0, y0, x1, y1]`), its centre, and the world units of a device pixel there; none where
/// the plane is not in view (or edge on).
pub fn footprint(camera: &Camera, size: (u32, u32)) -> Option<([f64; 4], DVec2, f64)> {
    let aspect = size.0 as f32 / size.1.max(1) as f32;
    let inv = camera.view_proj(aspect).inverse();
    let at = |x: f32, y: f32, z: f32| {
        let p = inv * Vec4::new(x, y, z, 1.0);
        p.truncate() / p.w
    };
    let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    let near: Vec<Vec3> = corners.iter().map(|&[x, y]| at(x, y, 0.0)).collect();
    let far: Vec<Vec3> = corners.iter().map(|&[x, y]| at(x, y, 1.0)).collect();
    let mut points = Vec::new();
    // where the frustum's edges meet the plane
    let mut cross = |a: Vec3, b: Vec3| {
        if a.z == 0.0 && b.z == 0.0 {
            points.push(DVec2::new(f64::from(a.x), f64::from(a.y)));
            points.push(DVec2::new(f64::from(b.x), f64::from(b.y)));
        } else if (a.z <= 0.0) != (b.z <= 0.0) || a.z == 0.0 || b.z == 0.0 {
            let p = a + (b - a) * (a.z / (a.z - b.z));
            points.push(DVec2::new(f64::from(p.x), f64::from(p.y)));
        }
    };
    for i in 0..4 {
        let j = (i + 1) % 4;
        cross(near[i], near[j]);
        cross(far[i], far[j]);
        cross(near[i], far[i]);
    }
    if points.len() < 3 {
        return None;
    }
    let min = points.iter().fold(points[0], |m, p| m.min(*p));
    let max = points.iter().fold(points[0], |m, p| m.max(*p));
    if !(max.x > min.x && max.y > min.y) {
        return None;
    }
    // the centre of the view on the plane, where its middle ray meets it (else the box's)
    let (n, f) = (at(0.0, 0.0, 0.0), at(0.0, 0.0, 1.0));
    let centre = if (n.z - f.z).abs() > 1e-30 && n.z * f.z <= 0.0 {
        let p = n + (f - n) * (n.z / (n.z - f.z));
        DVec2::new(f64::from(p.x), f64::from(p.y))
    } else {
        (min + max) / 2.0
    };
    let um_per_px = match camera.projection {
        Projection::Orthographic { height, .. } => {
            f64::from(height.abs()) / f64::from(size.1.max(1))
        }
        Projection::Perspective { .. } => {
            let eye = camera.eye;
            let d = ((f64::from(eye.x) - centre.x).powi(2)
                + (f64::from(eye.y) - centre.y).powi(2)
                + f64::from(eye.z).powi(2))
            .sqrt();
            let along = (camera.target - camera.eye).length().max(1e-6);
            f64::from(1.0 / crate::slice::pixels_per_unit(camera, size)) * d / f64::from(along)
        }
    };
    Some(([min.x, min.y, max.x, max.y], centre, um_per_px))
}

/// Whether `camera` sees the plane z = 0 face on without perspective: a 2D view, where a slide
/// lies under everything drawn.
pub fn is_backdrop(camera: &Camera) -> bool {
    let forward = (camera.target - camera.eye).normalize_or_zero();
    matches!(camera.projection, Projection::Orthographic { .. }) && forward.z.abs() > 0.999
}

/// A part of a tile to draw: the part of the world it covers (`[x0, y0, x1, y1]`) and the
/// tile's pixel coordinates there (pixel `j` spans `[j, j + 1)`, without the apron).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    /// The tile.
    pub key: TileKey,
    /// The part of the world.
    pub area: [f64; 4],
    /// The tile's pixel coordinates at its corners, `[u0, v0, u1, v1]`.
    pub texels: [f64; 4],
}

/// What a view draws of a slide.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    /// The level of the view.
    pub level: u8,
    /// Its tiles in view, nearest the view's centre first.
    pub visible: Vec<TileKey>,
    /// What is drawn of them now (their own tiles, or coarser or finer ones standing in).
    pub quads: Vec<Quad>,
}

/// The intersection of two areas, where they overlap.
fn intersect(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let out = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (out[0] < out[2] && out[1] < out[3]).then_some(out)
}

/// `area` of tile `key` of `level` as a quad.
fn quad(level: &SlideLevel, key: TileKey, area: [f64; 4]) -> Quad {
    let r0 = f64::from(key.tile[0] * level.tile[0]);
    let c0 = f64::from(key.tile[1] * level.tile[1]);
    let a = level.texel_of(DVec2::new(area[0], area[1]));
    let b = level.texel_of(DVec2::new(area[2], area[3]));
    Quad {
        key,
        area,
        texels: [a.x - c0, a.y - r0, b.x - c0, b.y - r0],
    }
}

/// The plan of `pyramid` in a view seeing `area` of the plane around `centre` at `um_per_px`
/// world units a device pixel, of at most `most` tiles; `resident` says which tiles are there.
pub fn plan(
    pyramid: &SlidePyramid,
    area: [f64; 4],
    centre: DVec2,
    um_per_px: f64,
    most: usize,
    resident: impl Fn(&TileKey) -> bool,
) -> Plan {
    let Some(top) = pyramid.levels.len().checked_sub(1) else {
        return Plan::default();
    };
    let mut k = usize::from(choose_level(pyramid, um_per_px));
    let mut shown = None;
    // coarser while the view's share holds fewer tiles than it shows
    while k <= top {
        let level = &pyramid.levels[k];
        let Some(area) = intersect(area, level.bounds()) else {
            return Plan {
                level: k as u8,
                ..Plan::default()
            };
        };
        let (rows, cols) = level.tiles_in(area);
        let n = (rows[1] - rows[0]) as usize * (cols[1] - cols[0]) as usize;
        if n <= most.max(1) || k == top {
            shown = Some((area, rows, cols));
            break;
        }
        k += 1;
    }
    let Some((area, rows, cols)) = shown else {
        return Plan::default();
    };
    let level = &pyramid.levels[k];
    let mut visible = Vec::new();
    for row in rows[0]..rows[1] {
        for col in cols[0]..cols[1] {
            visible.push(TileKey {
                level: k as u8,
                tile: [row, col],
            });
        }
    }
    let distance = |t: &TileKey| {
        let b = level.tile_box(t.tile);
        DVec2::new((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0).distance_squared(centre)
    };
    visible.sort_by(|a, b| distance(a).total_cmp(&distance(b)).then(a.cmp(b)));
    let mut quads = Vec::new();
    for key in &visible {
        let Some(part) = intersect(level.tile_box(key.tile), area) else {
            continue;
        };
        if resident(key) {
            quads.push(quad(level, *key, part));
            continue;
        }
        // the coarser tiles over the part, where all of them are there
        let mut stood_in = false;
        for (m, coarse) in pyramid.levels.iter().enumerate().skip(k + 1) {
            let (rows, cols) = coarse.tiles_in(part);
            let keys: Vec<TileKey> = (rows[0]..rows[1])
                .flat_map(|r| {
                    (cols[0]..cols[1]).map(move |c| TileKey {
                        level: m as u8,
                        tile: [r, c],
                    })
                })
                .collect();
            if !keys.is_empty() && keys.iter().all(&resident) {
                for c in keys {
                    if let Some(p) = intersect(coarse.tile_box(c.tile), part) {
                        quads.push(quad(coarse, c, p));
                    }
                }
                stood_in = true;
                break;
            }
        }
        if stood_in || k == 0 {
            continue;
        }
        // else the finer tiles of the level below that are there
        let fine = &pyramid.levels[k - 1];
        let (rows, cols) = fine.tiles_in(part);
        for r in rows[0]..rows[1] {
            for c in cols[0]..cols[1] {
                let child = TileKey {
                    level: (k - 1) as u8,
                    tile: [r, c],
                };
                if resident(&child)
                    && let Some(p) = intersect(fine.tile_box(child.tile), part)
                {
                    quads.push(quad(fine, child, p));
                }
            }
        }
    }
    Plan {
        level: k as u8,
        visible,
        quads,
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Uniforms {
    view_proj: [f32; 16],
    /// brightness, contrast, opacity, the push of the plane's depth (clip z per w).
    look: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 2],
    texel: [f32; 2],
}

/// The push of a slide's depth behind what lies on z = 0 with it, clip z per w (the FEM
/// surfaces lying on another are pulled 1e-5 in front, lines 2e-5).
const DEPTH_PUSH: f32 = 3e-5;

/// A tile on the GPU.
struct Resident {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    size: [u32; 2],
    bytes: u64,
    /// The frame it was last drawn in.
    used: u64,
}

/// The slides' pyramids, their tiles on the GPU and the pass drawing them.
pub(crate) struct Slides {
    pyramids: HashMap<SlideId, SlidePyramid>,
    tiles: HashMap<(SlideId, TileKey), Resident>,
    bytes: u64,
    budget: u64,
    backdrop: wgpu::RenderPipeline,
    plane: wgpu::RenderPipeline,
    uniforms_layout: wgpu::BindGroupLayout,
    tile_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// The views whose last picture showed a slide, with the tiles it drew: they share the
    /// budget, and those tiles are kept.
    views: HashMap<u64, Vec<(SlideId, TileKey)>>,
}

/// The bytes of a tile of `size` on the GPU, with its apron.
fn tile_bytes(size: [u32; 2]) -> u64 {
    u64::from(size[0] + 2) * u64::from(size[1] + 2) * 4
}

impl Slides {
    pub(crate) fn new(gpu: &Gpu, budget: u64) -> Slides {
        let device = &gpu.device;
        let uniforms_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("slide uniforms"),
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
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let tile_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("slide tile"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("slide"),
            bind_group_layouts: &[Some(&uniforms_layout), Some(&tile_layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/slide.wgsl"));
        let pipeline = |label, depth: wgpu::DepthStencilState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2],
                    })],
                },
                primitive: Default::default(),
                depth_stencil: Some(depth),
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
            })
        };
        let backdrop = pipeline(
            "slide under all",
            wgpu::DepthStencilState {
                format: crate::renderer::DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            },
        );
        let plane = pipeline(
            "slide plane",
            wgpu::DepthStencilState {
                format: crate::renderer::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            },
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("slide tiles"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        Slides {
            pyramids: HashMap::new(),
            tiles: HashMap::new(),
            bytes: 0,
            budget,
            backdrop,
            plane,
            uniforms_layout,
            tile_layout,
            sampler,
            views: HashMap::new(),
        }
    }

    pub(crate) fn add(&mut self, id: SlideId, pyramid: SlidePyramid) {
        if self.pyramids.get(&id) != Some(&pyramid) {
            self.drop_tiles(id);
        }
        self.pyramids.insert(id, pyramid);
    }

    /// Forget slide `id` and its tiles; whether it was there.
    pub(crate) fn remove(&mut self, id: SlideId) -> bool {
        self.drop_tiles(id);
        self.pyramids.remove(&id).is_some()
    }

    fn drop_tiles(&mut self, id: SlideId) {
        let bytes = &mut self.bytes;
        self.tiles.retain(|(s, _), r| {
            let keep = *s != id;
            if !keep {
                *bytes -= r.bytes;
                r.texture.destroy();
            }
            keep
        });
    }

    pub(crate) fn pyramids(&self) -> &HashMap<SlideId, SlidePyramid> {
        &self.pyramids
    }

    pub(crate) fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(crate) fn is_resident(&self, id: SlideId, key: TileKey) -> bool {
        self.tiles.contains_key(&(id, key))
    }

    pub(crate) fn resident(&self, id: SlideId) -> Vec<TileKey> {
        let mut keys: Vec<TileKey> = self
            .tiles
            .keys()
            .filter(|(s, _)| *s == id)
            .map(|(_, k)| *k)
            .collect();
        keys.sort();
        keys
    }

    /// The most tiles of `pyramid` view `view` may show at once: its share of the budget (split
    /// among the views which drew a slide lately) in tiles of the pyramid's size.
    fn most(&self, pyramid: &SlidePyramid, view: u64) -> usize {
        let views = (self.views.len() + usize::from(!self.views.contains_key(&view))) as u64;
        let tile = pyramid
            .levels
            .first()
            .map_or(1, |l| tile_bytes(l.tile))
            .max(1);
        ((self.budget / views) / tile).max(1) as usize
    }

    /// The plan of `layer` in view `view` of `camera` at `size`; none where the plane is not
    /// in view or the slide is not registered.
    pub(crate) fn plan(
        &self,
        layer: &SlideLayer,
        view: u64,
        camera: &Camera,
        size: (u32, u32),
    ) -> Option<Plan> {
        let pyramid = self.pyramids.get(&layer.slide)?;
        let (area, centre, um_per_px) = footprint(camera, size)?;
        let most = self.most(pyramid, view);
        Some(plan(pyramid, area, centre, um_per_px, most, |k| {
            self.is_resident(layer.slide, *k)
        }))
    }

    /// Put `tile` of slide `id` on the GPU as `key` (replacing it), its apron filled from its
    /// neighbours there and theirs from it; then out with the least recently used tiles down to
    /// the budget, but for those drawn in frame `frame`. False where the slide or the tile is
    /// not known.
    pub(crate) fn upload(
        &mut self,
        gpu: &Gpu,
        id: SlideId,
        key: TileKey,
        tile: &Rgba8Tile,
        frame: u64,
    ) -> bool {
        let Some(level) = self
            .pyramids
            .get(&id)
            .and_then(|p| p.levels.get(usize::from(key.level)))
        else {
            return false;
        };
        let [tiles_r, tiles_c] = level.tiles();
        let [rows, cols] = tile.size;
        if key.tile[0] >= tiles_r
            || key.tile[1] >= tiles_c
            || rows == 0
            || cols == 0
            || tile.pixels.len() != (rows * cols * 4) as usize
            || rows + 2 > gpu.caps.limits.max_texture_dimension_2d
            || cols + 2 > gpu.caps.limits.max_texture_dimension_2d
        {
            return false;
        }
        if let Some(old) = self.tiles.remove(&(id, key)) {
            self.bytes -= old.bytes;
            old.texture.destroy();
        }
        let (w, h) = (cols + 2, rows + 2);
        // the tile with its edges repeated into the apron, until its neighbours are there
        let mut padded = vec![0u8; (w * h * 4) as usize];
        for i in 0..h {
            let si = i.saturating_sub(1).min(rows - 1);
            let src = &tile.pixels[(si * cols * 4) as usize..((si + 1) * cols * 4) as usize];
            let at = (i * w * 4) as usize;
            padded[at + 4..at + 4 + src.len()].copy_from_slice(src);
            padded[at..at + 4].copy_from_slice(&src[..4]);
            let end = at + ((cols + 1) * 4) as usize;
            padded[end..end + 4].copy_from_slice(&src[src.len() - 4..]);
        }
        let texture = gpu.device.create_texture_with_data(
            &gpu.queue,
            &wgpu::TextureDescriptor {
                label: Some("slide tile"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &padded,
        );
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("slide tile"),
            layout: &self.tile_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &texture.create_view(&Default::default()),
                ),
            }],
        });
        let mine = Resident {
            texture,
            bind_group,
            size: [rows, cols],
            bytes: tile_bytes([rows, cols]),
            used: frame,
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for dr in -1i64..=1 {
            for dc in -1i64..=1 {
                if dr == 0 && dc == 0 {
                    continue;
                }
                let (r, c) = (i64::from(key.tile[0]) + dr, i64::from(key.tile[1]) + dc);
                if r < 0 || c < 0 {
                    continue;
                }
                let other = TileKey {
                    level: key.level,
                    tile: [r as u32, c as u32],
                };
                if let Some(other) = self.tiles.get(&(id, other)) {
                    apron(&mut encoder, other, &mine, -dr, -dc);
                    apron(&mut encoder, &mine, other, dr, dc);
                }
            }
        }
        gpu.queue.submit([encoder.finish()]);
        self.bytes += mine.bytes;
        self.tiles.insert((id, key), mine);
        self.evict((id, key));
        true
    }

    /// View `view` was drawn without a slide: it no longer shares the budget.
    pub(crate) fn forget_view(&mut self, view: u64) {
        self.views.remove(&view);
    }

    /// How many views share the budget.
    pub(crate) fn view_count(&self) -> usize {
        self.views.len()
    }

    /// Only the views `views` are drawn still: the others no longer share the budget.
    pub(crate) fn keep_views(&mut self, views: &[u64]) {
        self.views.retain(|v, _| views.contains(v));
    }

    /// Out with the least recently used tiles while over the budget, but for those the views
    /// showing a slide drew last and the one just uploaded, `keep`.
    fn evict(&mut self, keep: (SlideId, TileKey)) {
        if self.bytes <= self.budget {
            return;
        }
        let kept: HashSet<(SlideId, TileKey)> = self.views.values().flatten().copied().collect();
        let mut old: Vec<((SlideId, TileKey), u64)> = self
            .tiles
            .iter()
            .filter(|(k, _)| **k != keep && !kept.contains(k))
            .map(|(k, r)| (*k, r.used))
            .collect();
        old.sort_by_key(|(k, used)| (*used, *k));
        for (k, _) in old {
            if self.bytes <= self.budget {
                break;
            }
            if let Some(r) = self.tiles.remove(&k) {
                self.bytes -= r.bytes;
                r.texture.destroy();
            }
        }
    }

    /// Draw `layer` of view `view` into `pass`: the quads of its plan, under everything (a 2D
    /// view) or as a plane at z = 0; the tiles drawn kept from eviction in frame `frame`. The
    /// plan drawn.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        gpu: &Gpu,
        pass: &mut wgpu::RenderPass<'_>,
        layer: &SlideLayer,
        view: u64,
        frame: u64,
        camera: &Camera,
        size: (u32, u32),
    ) -> Option<Plan> {
        let drawn = self.views.entry(view).or_default();
        drawn.retain(|(s, _)| *s != layer.slide);
        let plan = self.plan(layer, view, camera, size)?;
        let mut keys = Vec::with_capacity(plan.quads.len());
        for q in &plan.quads {
            if let Some(r) = self.tiles.get_mut(&(layer.slide, q.key)) {
                r.used = frame;
                keys.push((layer.slide, q.key));
            }
        }
        self.views.entry(view).or_default().extend(keys);
        if plan.quads.is_empty() || layer.opacity <= 0.0 {
            return Some(plan);
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let backdrop = is_backdrop(camera);
        let uniforms = Uniforms {
            view_proj: camera.view_proj(aspect).to_cols_array(),
            look: [
                layer.brightness.clamp(-1.0, 1.0),
                layer.contrast.max(0.0),
                layer.opacity.clamp(0.0, 1.0),
                if backdrop { 0.0 } else { DEPTH_PUSH },
            ],
        };
        let buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("slide uniforms"),
                contents: bytemuck::bytes_of(&uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("slide uniforms"),
            layout: &self.uniforms_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        let mut vertices = Vec::with_capacity(plan.quads.len() * 6);
        for q in &plan.quads {
            let [x0, y0, x1, y1] = q.area.map(|v| v as f32);
            // the apron's texel first
            let [u0, v0, u1, v1] = q.texels.map(|v| (v + 1.0) as f32);
            let corner = |x, y, u, v| Vertex {
                position: [x, y],
                texel: [u, v],
            };
            let (a, b, c, d) = (
                corner(x0, y0, u0, v0),
                corner(x1, y0, u1, v0),
                corner(x1, y1, u1, v1),
                corner(x0, y1, u0, v1),
            );
            vertices.extend([a, b, c, a, c, d]);
        }
        let vertex_buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("slide quads"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        pass.set_pipeline(if backdrop {
            &self.backdrop
        } else {
            &self.plane
        });
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, vertex_buffer.slice(..));
        for (i, q) in plan.quads.iter().enumerate() {
            let Some(r) = self.tiles.get(&(layer.slide, q.key)) else {
                continue;
            };
            pass.set_bind_group(1, &r.bind_group, &[]);
            let first = (i * 6) as u32;
            pass.draw(first..first + 6, 0..1);
        }
        Some(plan)
    }
}

/// Copy the edge of tile `from` facing its neighbour `to` (`dr` rows and `dc` columns from it)
/// into the apron of `to` on the side facing `from`.
fn apron(encoder: &mut wgpu::CommandEncoder, from: &Resident, to: &Resident, dr: i64, dc: i64) {
    let ([fr, fc], [tr, tc]) = (from.size, to.size);
    // (where in `from`, where in `to`, how much) along one axis: rows for `d` = `dr`
    let span = |d: i64, f: u32, t: u32| -> Option<(u32, u32, u32)> {
        match d {
            1 => Some((f, 0, 1)),
            -1 => Some((1, t + 1, 1)),
            _ => (f == t).then_some((1, 1, f)),
        }
    };
    let (Some((fy, ty, h)), Some((fx, tx, w))) = (span(dr, fr, tr), span(dc, fc, tc)) else {
        return;
    };
    encoder.copy_texture_to_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &from.texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: fx, y: fy, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyTextureInfo {
            texture: &to.texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: tx, y: ty, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
}

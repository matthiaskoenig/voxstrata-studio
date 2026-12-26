//! The renderer: draws views of a scene into textures it owns.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::budgets::Ledger;
use crate::cutaway::{Cutaways, Faces};
use crate::fem::{FemError, FemLayout, Fems};
use crate::glyphs::Glyphs;
use crate::mesh::Meshes;
use crate::pick::{DepthProbe, PickFuture};
use crate::points::{Part, Points};
use crate::slice::{Slices, plane_bricks};
use crate::slide::{Plan, Rgba8Tile, SlideId, SlidePyramid, Slides, TileKey};
use crate::tubes::Tubes;
use crate::volume::gpu::{BRICK_BYTES, Seen, Volumes};
use crate::volume::{Brick, BrickKey, VolumeGrid, VolumeLimits, VolumeRefused, select_bricks};
use crate::{
    Budgets, CutawayLayer, FemGeometry, FemId, FemValues, Gpu, Hit, Layer, LayerId, LayerKind,
    MeshId, Point, PointsId, RenderScene, TriMesh, Tube, TubesId, View, ViewId, VolumeId,
    VolumeLayer,
};

/// The format of a view's colour texture: what hosts show and captures read.
pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The format of [`RenderedView::display`]: [`COLOR_FORMAT`]'s texels read as stored.
pub const DISPLAY_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The result of rendering a view.
#[derive(Debug, Clone)]
pub struct RenderedView {
    /// The view's colour texture ([`COLOR_FORMAT`]): sampled, its colours read decoded (linear),
    /// as a blit to an sRGB surface wants them.
    pub texture: wgpu::TextureView,
    /// The same texels as [`DISPLAY_FORMAT`]: sampled, its colours read as stored (sRGB
    /// encoded), as egui, whose textures hold sRGB-encoded colours, wants them.
    pub display: wgpu::TextureView,
    /// Whether it was drawn this time (false: nothing changed since the last frame).
    pub redrawn: bool,
    /// Per slice layer of the view: the coarsest level it draws from on the part of the plane
    /// shown (its own level where every brick of it is in the atlas).
    pub levels: Vec<(LayerId, u8)>,
    /// Whether a part of a slice shown has no brick in the atlas at any level (drawn empty).
    pub missing: bool,
    /// Per slide layer of the view: the level it shows and whether every tile of it in view is
    /// there (else coarser or finer tiles stand in, or nothing is drawn yet).
    pub slides: Vec<(LayerId, SlideShown)>,
}

/// What a view shows of a slide layer ([`RenderedView::slides`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlideShown {
    /// The level drawn (0 the finest).
    pub level: u8,
    /// Its tiles in view.
    pub tiles: u32,
    /// Of them those there, drawn at the level.
    pub resident: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct LineVertex {
    position: [f32; 3],
    color: [f32; 4],
}

/// What a view's texture last showed: the view and the layers it drew, compared by value.
#[derive(PartialEq)]
struct Drawn {
    view: View,
    layers: Vec<Layer>,
    size: (u32, u32),
    /// The renderer's generation of brick uploads.
    generation: u64,
}

struct ViewTarget {
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    display_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    size: (u32, u32),
    drawn: Option<Drawn>,
    /// The levels and gaps of the slices last drawn ([`RenderedView`]).
    levels: Vec<(LayerId, u8)>,
    missing: bool,
    slides: Vec<(LayerId, SlideShown)>,
    /// The lower-resolution target volumes are marched into when the view's volume scale is
    /// below 1.
    volume: Option<Box<ViewTarget>>,
}

/// The pipelines of a view's passes but the volume's (which [`Volumes`] holds).
struct Passes {
    lines: wgpu::RenderPipeline,
    view_layout: wgpu::BindGroupLayout,
    slices: Slices,
    cutaways: Cutaways,
}

/// Draws the views of a [`RenderScene`].
pub struct Renderer {
    passes: Passes,
    meshes: Meshes,
    fems: Fems,
    /// The bytes held against the atlas's budget.
    ledger: Ledger,
    tubes: Tubes,
    points: Points,
    glyphs: Glyphs,
    slides: Slides,
    targets: HashMap<ViewId, ViewTarget>,
    budgets: Budgets,
    volumes: Volumes,
    /// Counts rendered views: bricks used in the current frame are not evicted.
    frame: u64,
    /// Counts brick uploads: a view showing volumes is redrawn when it changes.
    generation: u64,
    /// The generation the last view showing volumes was drawn at.
    drawn_generation: u64,
    /// Frames submitted, and frames the GPU finished (counted by the queue's callback).
    submitted: u64,
    finished: Arc<AtomicU64>,
    /// Views whose new picture waits for the GPU to catch up.
    held: HashSet<ViewId>,
    /// The target picks draw into, and the reader of its depths.
    pick_target: Option<ViewTarget>,
    /// The target a pick of a FEM surface writes its cell into (the pick target's size).
    pick_cells: Option<wgpu::Texture>,
    probe: DepthProbe,
}

/// Frames per view the GPU may be behind before views wait to be drawn again: a slow GPU
/// shows recent pictures instead of working through a queue of old ones.
const FRAMES_IN_FLIGHT_PER_VIEW: u64 = 2;

impl Renderer {
    /// A renderer for a GPU with the default budgets of its adapter.
    pub fn new(gpu: &Gpu) -> Renderer {
        Renderer::with_budgets(
            gpu,
            Budgets::for_caps(&gpu.caps, cfg!(target_arch = "wasm32")),
        )
    }

    /// Come back on `gpu` after the device was lost: every GPU resource made again (the
    /// pipelines, the atlas, the views' targets), the volumes registered again with their grids
    /// and the slides with their pyramids. The meshes, tubes and FEM surfaces are gone (their
    /// owner adds them again), and the slides' tiles (asked for again by
    /// [`Renderer::slide_requests`]). Returns the bricks the atlas held, to be uploaded again;
    /// the next frames draw them as they arrive.
    pub fn recover(&mut self, gpu: &Gpu) -> Vec<(VolumeId, BrickKey)> {
        let held = self.volumes.resident_all();
        let grids = self.volumes.grids();
        let mut fresh = Renderer::with_budgets(gpu, self.budgets);
        for (id, grid) in grids {
            // each was held before: the new device's limits are the adapter's again
            let _ = fresh.add_volume(gpu, id, grid);
        }
        for (id, pyramid) in self.slides.pyramids() {
            fresh.slides.add(*id, pyramid.clone());
        }
        // the generations go on, so a view drawn before is drawn again
        fresh.generation = self.generation + 1;
        fresh.frame = self.frame;
        *self = fresh;
        held
    }

    /// The budgets the renderer works within.
    pub fn budgets(&self) -> Budgets {
        self.budgets
    }

    /// Why the renderer is not settled: the upload generation drawn and the state of the
    /// feedback of each volume (for diagnostics).
    pub fn settle_report(&self) -> String {
        format!(
            "generation {} drawn {}, frames in flight {}, views held {}; {}",
            self.generation,
            self.drawn_generation,
            self.frames_in_flight(),
            self.held.len(),
            self.volumes.feedback_report()
        )
    }

    /// The number of bricks the atlas holds: its budget less the FEM surfaces'
    /// ([`Renderer::fem_bytes`]), in bricks.
    pub fn atlas_slots(&self) -> u32 {
        self.volumes.capacity()
    }

    /// Whether every upload has been drawn and the rays' feedback on it read.
    pub fn settled(&self) -> bool {
        self.held.is_empty()
            && self.drawn_generation == self.generation
            && self.volumes.feedback_idle()
    }

    /// Frames submitted that the GPU has not finished (as of the last poll of the device).
    pub fn frames_in_flight(&self) -> u64 {
        self.submitted - self.finished.load(Ordering::Acquire)
    }

    /// The number of bricks in the atlas now.
    pub fn atlas_used(&self) -> u32 {
        self.volumes.used()
    }

    /// For each time of volume `id` with bricks in the atlas, the finest level among them (for a
    /// timeline that shows what is ready).
    pub fn resident_times(&self, id: VolumeId) -> Vec<(u32, u8)> {
        self.volumes.resident_times(id)
    }

    /// The bricks of volume `id` at `time` in the atlas.
    pub fn resident_keys(&self, id: VolumeId, time: u32) -> Vec<BrickKey> {
        self.volumes.resident_keys(id, time)
    }

    /// Whether brick `key` of volume `id` is in the atlas.
    pub fn is_resident(&self, id: VolumeId, key: BrickKey) -> bool {
        self.volumes.is_resident(id, key)
    }

    /// Register a volume: its bricks can then be uploaded and drawn by volume layers. A grid
    /// beyond the device ([`VolumeGrid::refusal`]) is refused, with why.
    pub fn add_volume(
        &mut self,
        gpu: &Gpu,
        id: VolumeId,
        grid: VolumeGrid,
    ) -> Result<(), VolumeRefused> {
        if let Some(why) = grid.refusal(&VolumeLimits::of(&gpu.caps.limits)) {
            return Err(why);
        }
        self.volumes.add(gpu, id, grid);
        Ok(())
    }

    /// Upload `mesh` as `id` for [`crate::MeshLayer`]s (replacing the mesh of that id).
    pub fn add_mesh(&mut self, gpu: &Gpu, id: MeshId, mesh: &TriMesh) {
        self.meshes.add(gpu, id, mesh);
        self.generation += 1;
    }

    /// Upload `tubes` as tubes `id`, replacing the tubes of that id; the number of pieces in
    /// trees past [`crate::MAX_TREES`], which are not drawn (the host says so).
    pub fn add_tubes(&mut self, gpu: &Gpu, id: TubesId, tubes: &[Tube]) -> u32 {
        self.generation += 1;
        self.tubes.add(gpu, id, tubes)
    }

    /// Give tubes `id` new values (one per piece, in their order), as a time's lumen
    /// concentrations.
    pub fn set_tube_values(&mut self, gpu: &Gpu, id: TubesId, values: &[f32]) {
        self.tubes.set_values(gpu, id, values);
        self.generation += 1;
    }

    /// How the pieces of `layer` are drawn in a view of `size` pixels through `camera`: as
    /// capsules, flat, or not at all where they lie out of the view.
    pub fn tubes_drawn(
        &self,
        layer: &crate::TubesLayer,
        camera: &crate::Camera,
        size: (u32, u32),
    ) -> crate::TubesDrawn {
        self.tubes.drawn(layer, camera, size)
    }

    /// Forget tubes `id`: their layers draw nothing.
    pub fn remove_tubes(&mut self, id: TubesId) {
        if self.tubes.remove(id) {
            self.generation += 1;
        }
    }

    /// Upload `points` as points `id`, replacing the points of that id.
    pub fn add_points(&mut self, gpu: &Gpu, id: PointsId, points: &[Point]) {
        self.points.add(gpu, id, points);
        self.generation += 1;
    }

    /// How many of the points of `layer` a view of `size` pixels through `camera` draws: all
    /// of them, or of a dense set a part.
    pub fn points_drawn(
        &self,
        layer: &crate::PointsLayer,
        camera: &crate::Camera,
        size: (u32, u32),
    ) -> crate::PointsDrawn {
        self.points.drawn(layer, camera, size)
    }

    /// Forget points `id`: their layers draw nothing.
    pub fn remove_points(&mut self, id: PointsId) {
        if self.points.remove(id) {
            self.generation += 1;
        }
    }

    /// Forget mesh `id`: its layers draw nothing.
    pub fn remove_mesh(&mut self, id: MeshId) {
        if self.meshes.remove(id) {
            self.generation += 1;
        }
    }

    /// Upload `geometry` as FEM surface `id` for [`crate::FemLayer`]s, replacing the surface of
    /// that id and its values (missing until [`Renderer::set_fem_values`] gives them). Which
    /// sides of its triangles carry an edge, and what lies across each, is decided here. The
    /// surfaces take their bytes from the atlas's budget: the atlas is made again smaller
    /// ([`Renderer::atlas_bytes`]), its bricks dropped to be uploaded again as after a lost
    /// device ([`Renderer::is_resident`] says which are missing).
    ///
    /// # Errors
    /// Refused, with nothing changed, if the adapter's vertex shaders cannot read storage
    /// buffers, if a triangle names a position past those given or `cell_of` (or `tags`, unless
    /// empty) has not one entry per triangle, if a buffer exceeds the device's limits, or if the
    /// surfaces would leave the atlas less than a quarter of its budget.
    pub fn add_fem(
        &mut self,
        gpu: &Gpu,
        id: FemId,
        geometry: &FemGeometry,
    ) -> Result<(), FemError> {
        self.take_fem(gpu, id, geometry, None)
    }

    /// The same of one that was laid out before: `layout` is that of `geometry`. One that does not
    /// fit it ([`FemLayout::fits`]) is left, and the surface laid out here.
    ///
    /// # Errors
    /// Those of [`Renderer::add_fem`].
    pub fn add_fem_laid_out(
        &mut self,
        gpu: &Gpu,
        id: FemId,
        geometry: &FemGeometry,
        layout: &FemLayout,
    ) -> Result<(), FemError> {
        self.take_fem(gpu, id, geometry, Some(layout))
    }

    fn take_fem(
        &mut self,
        gpu: &Gpu,
        id: FemId,
        geometry: &FemGeometry,
        layout: Option<&FemLayout>,
    ) -> Result<(), FemError> {
        let prepared = Fems::prepare(gpu, geometry, layout)?;
        let after = self.fems.bytes() - self.fems.bytes_of(id) + prepared.bytes();
        self.fem_budget(after)?;
        self.change_fems(gpu, after, |fems, ledger| {
            fems.insert(gpu, id, prepared, ledger)
        });
        Ok(())
    }

    /// Make the FEM pass's pipelines now, as a host does when it opens a mesh: the frame that
    /// draws its first surface does not compile them (tens of ms on a software rasterizer).
    /// Nothing where the adapter cannot draw surfaces ([`FemError::NoVertexStorage`]).
    pub fn prepare_fems(&mut self, gpu: &Gpu) {
        self.fems.make_pipelines(gpu);
    }

    /// Give FEM surface `id` its values at a time (a position or cell past those given has
    /// none). Values for no surface of that id are dropped.
    ///
    /// # Errors
    /// Refused, with nothing changed, if they exceed the device's limits or the atlas's budget
    /// ([`Renderer::add_fem`]).
    pub fn set_fem_values(
        &mut self,
        gpu: &Gpu,
        id: FemId,
        values: FemValues<'_>,
    ) -> Result<(), FemError> {
        let bytes = Fems::check_values(gpu, &values)?;
        if !self.fems.contains(id) {
            return Ok(());
        }
        let after = self.fems.bytes() - self.fems.value_bytes_of(id) + bytes;
        self.fem_budget(after)?;
        self.change_fems(gpu, after, |fems, ledger| {
            fems.set_values(gpu, id, values, ledger)
        });
        Ok(())
    }

    /// Forget FEM surface `id`: its layers draw nothing.
    pub fn remove_fem(&mut self, gpu: &Gpu, id: FemId) {
        // (a surface of no triangles holds no bytes and is forgotten too)
        if self.fems.contains(id) {
            let after = self.fems.bytes() - self.fems.bytes_of(id);
            self.change_fems(gpu, after, |fems, ledger| {
                fems.remove(id, ledger);
            });
        }
    }

    /// The bytes the FEM surfaces hold on the GPU: taken from the atlas's budget, the atlas as
    /// much smaller ([`Renderer::atlas_bytes`]).
    pub fn fem_bytes(&self) -> u64 {
        self.fems.bytes()
    }

    /// The bytes of the brick atlas on the GPU: its budget less the FEM surfaces', in whole
    /// bricks.
    pub fn atlas_bytes(&self) -> u64 {
        self.volumes.atlas_bytes()
    }

    /// The most bytes the atlas and the FEM surfaces held on the GPU at once since the renderer
    /// was made: within the atlas's budget, the atlas made smaller before a surface is uploaded
    /// and larger only after one is dropped.
    pub fn peak_bytes(&self) -> u64 {
        self.ledger.peak()
    }

    /// Make the atlas of a budget of `bytes` (none: its adapter's own), less what the FEM
    /// surfaces hold, as [`Renderer::change_fems`] does: an atlas of another size is made anew,
    /// its bricks read again as the views ask for them. A budget past the largest 3D texture is
    /// that texture's.
    pub fn set_atlas_budget(&mut self, gpu: &Gpu, bytes: Option<u64>) {
        let own = Budgets::for_caps(&gpu.caps, cfg!(target_arch = "wasm32")).gpu_atlas_bytes;
        let dim = u64::from(gpu.caps.limits.max_texture_dimension_3d);
        let budget = bytes.unwrap_or(own).clamp(BRICK_BYTES, dim * dim * dim * 2);
        if budget == self.budgets.gpu_atlas_bytes {
            return;
        }
        self.budgets.gpu_atlas_bytes = budget;
        let atlas = budget
            .saturating_sub(self.fems.bytes())
            .max(self.least_atlas_bytes());
        self.volumes.resize(gpu, atlas, &mut self.ledger);
        self.generation += 1;
    }

    /// The least the atlas keeps of its budget while FEM surfaces take the rest: a quarter (at
    /// least a brick), so that a volume or voxel layer drawn beside a mesh still has its bricks
    /// of a view (a quarter of 1 GiB holds 512 bricks: the planes and the coarse levels of a
    /// view). A surface past the other three quarters is a mesh of millions of cells, past
    /// what the kernels make.
    fn least_atlas_bytes(&self) -> u64 {
        (self.budgets.gpu_atlas_bytes / 4).max(BRICK_BYTES)
    }

    /// Whether FEM surfaces of `bytes` in all fit the atlas's budget.
    fn fem_budget(&self, bytes: u64) -> Result<(), FemError> {
        let available = self
            .budgets
            .gpu_atlas_bytes
            .saturating_sub(self.least_atlas_bytes());
        if bytes > available {
            return Err(FemError::OverBudget { bytes, available });
        }
        Ok(())
    }

    /// Change the FEM surfaces by `change`, which leaves them `after` bytes in all at most, the
    /// atlas made the size of its budget less what they hold: smaller before they grow (by
    /// `after`), then the size of what they hold after the change, so that the two never hold
    /// more than the budget at once (a surface or values replaced are destroyed before their
    /// successors are made) and an atlas of the same size keeps its bricks. The views are
    /// drawn again.
    fn change_fems(&mut self, gpu: &Gpu, after: u64, change: impl FnOnce(&mut Fems, &mut Ledger)) {
        let (budget, least) = (self.budgets.gpu_atlas_bytes, self.least_atlas_bytes());
        let atlas = |fem: u64| budget.saturating_sub(fem).max(least);
        if after > self.fems.bytes() {
            let smaller = atlas(after);
            self.volumes.resize(gpu, smaller, &mut self.ledger);
        }
        change(&mut self.fems, &mut self.ledger);
        // the atlas of the bytes the surfaces hold now: an atlas of the same size keeps its
        // bricks
        let now = atlas(self.fems.bytes());
        self.volumes.resize(gpu, now, &mut self.ledger);
        self.generation += 1;
    }

    /// Upload brick `key` of volume `id`: its [`crate::volume::BRICK`]^3 texels (x fastest, core
    /// plus apron) and its guide, made with it where it was made ([`Brick::new`]: the upload
    /// copies them, and builds nothing on the thread drawing the frames). Returns false when
    /// the atlas is full of bricks of the current frame.
    pub fn upload_brick(&mut self, gpu: &Gpu, id: VolumeId, key: BrickKey, brick: &Brick) -> bool {
        let uploaded = self.volumes.upload(gpu, id, key, brick, self.frame);
        if uploaded {
            self.generation += 1;
        }
        uploaded
    }

    /// Drop the bricks of volume `id` at `time` (written further since they were read), so that
    /// none of them stands in for what the store holds now; views showing it are drawn again.
    pub fn forget_time(&mut self, id: VolumeId, time: u32) {
        if self.volumes.forget_time(id, time) {
            self.generation += 1;
        }
    }

    /// Read the bricks the rays missed (`wait`: block until the last frame's feedback arrived).
    pub fn collect_feedback(&mut self, gpu: &Gpu, wait: bool) {
        // (a volume its rays read at other levels now is drawn again)
        if self.volumes.collect_feedback(gpu, wait, self.frame) {
            self.generation += 1;
        }
    }

    /// How many of the open views ([`Renderer::keep_views`]) drew volume `id` by its rays.
    pub fn volume_views(&self, id: VolumeId) -> usize {
        self.volumes.views_of(id)
    }

    /// The volumes their rays draw from coarser levels than a voxel a pixel, so that the bricks
    /// they need fit in their share of the atlas ([`RenderScene::volume_bricks`]), with by how
    /// many levels; by id.
    pub fn volumes_coarser(&self) -> Vec<(VolumeId, u8)> {
        self.volumes.coarser()
    }

    /// The bricks `view` needs and the atlas lacks, coarse first, at most a frame's upload budget:
    /// the coarsest bricks in view, then the bricks the rays of the last frame missed.
    pub fn volume_requests(
        &mut self,
        gpu: &Gpu,
        scene: &RenderScene,
        view: ViewId,
        size: (u32, u32),
    ) -> Vec<(VolumeId, BrickKey)> {
        let Some(v) = scene.views.iter().find(|v| v.id == view) else {
            return Vec::new();
        };
        let mut out: Vec<(VolumeId, BrickKey)> = Vec::new();
        for layer in v
            .layers
            .iter()
            .filter_map(|id| scene.layers.iter().find(|l| l.id == *id))
        {
            let (volume, time) = match &layer.kind {
                LayerKind::Volume(v) => (v.volume, v.time),
                LayerKind::Cutaway(c) => (c.volume, c.time),
                _ => continue,
            };
            if !layer.visible {
                continue;
            }
            let Some(grid) = self.volumes.grid(volume).copied() else {
                continue;
            };
            self.volumes.show_time(gpu, volume, time);
            let top = grid.levels.saturating_sub(1) as u8;
            let selected = select_bricks(
                &grid,
                &v.camera,
                size,
                time,
                self.volumes.share(scene.volume_bricks) as usize,
            );
            for key in &selected {
                if self.volumes.is_resident(volume, *key) {
                    self.volumes.touch(volume, *key, self.frame);
                } else if key.level == top {
                    out.push((volume, *key));
                }
            }
            for key in self.volumes.misses(volume) {
                if !self.volumes.is_resident(volume, key) {
                    out.push((volume, key));
                }
            }
        }
        // coarse first, then by brick; no duplicates
        out.sort_by(|a, b| b.1.level.cmp(&a.1.level).then(a.cmp(b)));
        out.dedup();
        out.truncate((self.budgets.upload_bytes_per_frame / BRICK_BYTES).max(1) as usize);
        out
    }

    /// Register slide `id` by its pyramid (replacing one of the id, its tiles dropped where the
    /// pyramid differs). Its tiles come by [`Renderer::upload_slide_tile`].
    pub fn add_slide(&mut self, id: SlideId, pyramid: SlidePyramid) {
        self.slides.add(id, pyramid);
        self.generation += 1;
    }

    /// Forget slide `id` and its tiles.
    pub fn remove_slide(&mut self, id: SlideId) {
        if self.slides.remove(id) {
            self.generation += 1;
        }
    }

    /// Put `tile` of slide `id` on the GPU as `key`, filtered seamlessly with its neighbours
    /// there; the least recently used tiles out down to the budget, never one drawn in the
    /// frame. False where the slide, the tile or its size is not that of the pyramid.
    pub fn upload_slide_tile(
        &mut self,
        gpu: &Gpu,
        id: SlideId,
        key: TileKey,
        tile: &Rgba8Tile,
    ) -> bool {
        let uploaded = self.slides.upload(gpu, id, key, tile, self.frame);
        if uploaded {
            self.generation += 1;
        }
        uploaded
    }

    /// The tiles of slide `id` on the GPU.
    pub fn slide_tiles(&self, id: SlideId) -> Vec<TileKey> {
        self.slides.resident(id)
    }

    /// The number of the slides' tiles on the GPU.
    pub fn slide_tile_count(&self) -> usize {
        self.slides.tile_count()
    }

    /// The bytes of the slides' tiles on the GPU.
    pub fn slide_bytes(&self) -> u64 {
        self.slides.bytes()
    }

    /// The tiles the visible slide layers of `view` of `scene` at `size` pixels show and are
    /// not on the GPU: first the coarsest level's tiles under those in view (a few, which
    /// stand in for the rest while they come, so that no part of the view is empty), then
    /// those of the level the view shows, nearest the view's centre first.
    pub fn slide_requests(
        &self,
        scene: &RenderScene,
        view: ViewId,
        size: (u32, u32),
    ) -> Vec<(SlideId, TileKey)> {
        let Some(v) = scene.views.iter().find(|v| v.id == view) else {
            return Vec::new();
        };
        let size = (size.0.max(1), size.1.max(1));
        let mut out = Vec::new();
        for id in &v.layers {
            let Some(layer) = scene.layers.iter().find(|l| l.id == *id && l.visible) else {
                continue;
            };
            let LayerKind::Slide(slide) = &layer.kind else {
                continue;
            };
            let Some(plan) = self.slides.plan(slide, view, &v.camera, size) else {
                continue;
            };
            // first the coarsest level's tiles under them (few, often one): they stand in for
            // the rest at once until those come, so that a part of the view is never empty
            let mut wanted = Vec::new();
            if let Some(pyramid) = self.slides.pyramids().get(&slide.slide)
                && let Some(top) = pyramid.levels.len().checked_sub(1)
                && usize::from(plan.level) < top
            {
                let (level, coarsest) = (
                    &pyramid.levels[usize::from(plan.level)],
                    &pyramid.levels[top],
                );
                for key in &plan.visible {
                    let (rows, cols) = coarsest.tiles_in(level.tile_box(key.tile));
                    for row in rows[0]..rows[1] {
                        for col in cols[0]..cols[1] {
                            let coarse = TileKey {
                                level: top as u8,
                                tile: [row, col],
                            };
                            if !wanted.contains(&coarse) {
                                wanted.push(coarse);
                            }
                        }
                    }
                }
            }
            wanted.extend(plan.visible);
            for key in wanted {
                if !self.slides.is_resident(slide.slide, key) && !out.contains(&(slide.slide, key))
                {
                    out.push((slide.slide, key));
                }
            }
        }
        out
    }

    /// What view `view` of `scene` at `size` pixels draws of slide layer `layer`; none where it
    /// shows no part of a slide.
    pub fn slide_plan(
        &self,
        scene: &RenderScene,
        view: ViewId,
        layer: LayerId,
        size: (u32, u32),
    ) -> Option<Plan> {
        let v = scene.views.iter().find(|v| v.id == view)?;
        let LayerKind::Slide(slide) = &scene.layers.iter().find(|l| l.id == layer)?.kind else {
            return None;
        };
        self.slides
            .plan(slide, view, &v.camera, (size.0.max(1), size.1.max(1)))
    }

    /// How many views share the slide budget (those whose last picture showed a slide).
    pub fn slide_views(&self) -> usize {
        self.slides.view_count()
    }

    /// Only the views `views` are drawn from now on (the panels open): the others' pictures
    /// are let go, and their shares of the slide budget go to the views kept.
    pub fn keep_views(&mut self, views: &[ViewId]) {
        self.targets.retain(|v, _| views.contains(v));
        self.held.retain(|v| views.contains(v));
        self.slides.keep_views(views);
        self.volumes.keep_views(views);
    }

    /// A renderer for a GPU with explicit budgets.
    pub fn with_budgets(gpu: &Gpu, budgets: Budgets) -> Renderer {
        let device = &gpu.device;
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("view uniforms"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lines"),
            bind_group_layouts: &[Some(&view_layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::include_wgsl!("shaders/lines.wgsl"));
        let lines = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lines"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<LineVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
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
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let mut ledger = Ledger::default();
        let volumes = Volumes::new(gpu, &budgets, &mut ledger);
        Renderer {
            meshes: Meshes::new(gpu),
            fems: Fems::default(),
            tubes: Tubes::new(gpu),
            points: Points::new(gpu),
            glyphs: Glyphs::new(gpu),
            slides: Slides::new(gpu, budgets.gpu_slide_bytes),
            passes: Passes {
                slices: Slices::new(gpu, &volumes),
                cutaways: Cutaways::new(gpu, &volumes),
                lines,
                view_layout,
            },
            targets: HashMap::new(),
            budgets,
            volumes,
            ledger,
            frame: 0,
            generation: 0,
            drawn_generation: 0,
            submitted: 0,
            finished: Arc::new(AtomicU64::new(0)),
            held: HashSet::new(),
            pick_target: None,
            pick_cells: None,
            probe: DepthProbe::new(&gpu.device),
        }
    }

    /// Draw `view` of `scene` at `size` pixels into the view's texture, unless nothing changed.
    ///
    /// # Panics
    /// If `scene` has no view `view`.
    pub fn render_view(
        &mut self,
        gpu: &Gpu,
        scene: &RenderScene,
        view: ViewId,
        size: (u32, u32),
    ) -> RenderedView {
        self.draw_view(gpu, scene, view, size, false)
    }

    /// Draw `view` unless its picture is current; unless `force`, wait (return the last picture)
    /// while the GPU is [`FRAMES_IN_FLIGHT_PER_VIEW`] frames per view behind.
    fn draw_view(
        &mut self,
        gpu: &Gpu,
        scene: &RenderScene,
        view: ViewId,
        size: (u32, u32),
        force: bool,
    ) -> RenderedView {
        let v = scene
            .views
            .iter()
            .find(|v| v.id == view)
            .expect("the scene has the view");
        let layers: Vec<Layer> = v
            .layers
            .iter()
            .filter_map(|id| scene.layers.iter().find(|l| l.id == *id))
            .cloned()
            .collect();
        let generation = if layers.iter().any(|l| {
            matches!(
                l.kind,
                LayerKind::Volume(_)
                    | LayerKind::Slice(_)
                    | LayerKind::Cutaway(_)
                    | LayerKind::Mesh(_)
                    | LayerKind::Fem(_)
                    | LayerKind::Tubes(_)
                    | LayerKind::Points(_)
                    | LayerKind::Glyphs(_)
                    | LayerKind::Lines(_)
                    | LayerKind::Slide(_)
            )
        }) {
            self.generation
        } else {
            0
        };
        let drawn = Drawn {
            view: v.clone(),
            layers,
            size,
            generation,
        };
        let size = (size.0.max(1), size.1.max(1));
        let views = self.targets.len() as u64 + u64::from(!self.targets.contains_key(&view));
        let limit = FRAMES_IN_FLIGHT_PER_VIEW * views;
        let target = self
            .targets
            .entry(view)
            .or_insert_with(|| ViewTarget::new(gpu, size));
        if target.size != size {
            *target = ViewTarget::new(gpu, size);
        }
        if target.drawn.as_ref() == Some(&drawn) {
            self.held.remove(&view);
            return RenderedView {
                texture: target.color_view.clone(),
                display: target.display_view.clone(),
                redrawn: false,
                levels: target.levels.clone(),
                missing: target.missing,
                slides: target.slides.clone(),
            };
        }
        if self.submitted - self.finished.load(Ordering::Acquire) >= limit {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
        let behind = self.submitted - self.finished.load(Ordering::Acquire) >= limit;
        if !force && target.drawn.is_some() && behind {
            self.held.insert(view);
            return RenderedView {
                texture: target.color_view.clone(),
                display: target.display_view.clone(),
                redrawn: false,
                levels: target.levels.clone(),
                missing: target.missing,
                slides: target.slides.clone(),
            };
        }
        self.held.remove(&view);
        self.frame += 1;
        let mut levels = Vec::new();
        let mut missing = false;
        for layer in drawn.layers.iter().filter(|l| l.visible) {
            match &layer.kind {
                LayerKind::Volume(VolumeLayer { volume, time, .. })
                | LayerKind::Cutaway(CutawayLayer { volume, time, .. }) => {
                    self.volumes.show_time(gpu, *volume, *time);
                    let seen = Seen {
                        view,
                        camera: drawn.view.camera,
                        size,
                        layer: layer.kind.clone(),
                    };
                    self.volumes.see(*volume, scene.volume_bricks, seen);
                }
                LayerKind::Mesh(_) | LayerKind::Fem(_) => {}
                LayerKind::Slice(slice) => {
                    self.volumes.show_time(gpu, slice.volume, slice.time);
                    let Some(grid) = self.volumes.grid(slice.volume).copied() else {
                        continue;
                    };
                    // the bricks the slice draws are kept: the level of each part shown
                    let mut coarsest = None;
                    for key in plane_bricks(&grid, &drawn.view.camera, size, slice) {
                        let mut at = Some(key);
                        while let Some(k) = at {
                            if self.volumes.is_resident(slice.volume, k) {
                                self.volumes.touch(slice.volume, k, self.frame);
                                break;
                            }
                            at = (u32::from(k.level) + 1 < grid.levels).then(|| k.parent());
                        }
                        match at {
                            Some(k) => coarsest = coarsest.max(Some(k.level)),
                            None => missing = true,
                        }
                    }
                    levels.push((layer.id, coarsest.unwrap_or(slice.level)));
                }
                LayerKind::Box(_)
                | LayerKind::Tubes(_)
                | LayerKind::Points(_)
                | LayerKind::Glyphs(_)
                | LayerKind::Lines(_)
                | LayerKind::Slide(_) => {}
            }
        }
        if !drawn
            .layers
            .iter()
            .any(|l| l.visible && matches!(l.kind, LayerKind::Slide(_)))
        {
            self.slides.forget_view(view);
        }
        if generation != 0 {
            self.drawn_generation = generation;
        }
        self.volumes.generation = self.generation;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let plans = draw(
            &self.passes,
            &self.meshes,
            &self.fems,
            &self.tubes,
            &self.points,
            &self.glyphs,
            &mut self.volumes,
            Some((&mut self.slides, view, self.frame)),
            gpu,
            &mut encoder,
            target,
            &drawn,
            None,
        );
        let slides: Vec<(LayerId, SlideShown)> = plans
            .into_iter()
            .map(|(id, plan)| {
                let resident = plan
                    .quads
                    .iter()
                    .filter(|q| q.key.level == plan.level)
                    .count();
                (
                    id,
                    SlideShown {
                        level: plan.level,
                        tiles: plan.visible.len() as u32,
                        resident: resident.min(plan.visible.len()) as u32,
                    },
                )
            })
            .collect();
        self.volumes.end_frame(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        self.submitted += 1;
        let finished = self.finished.clone();
        gpu.queue.on_submitted_work_done(move || {
            finished.fetch_add(1, Ordering::AcqRel);
        });
        self.volumes.after_submit();
        let texture = target.color_view.clone();
        let display = target.display_view.clone();
        target.drawn = Some(drawn);
        target.levels = levels.clone();
        target.missing = missing;
        target.slides = slides.clone();
        RenderedView {
            texture,
            display,
            redrawn: true,
            levels,
            missing,
            slides,
        }
    }

    /// The nearest layer of `view` under `pixel` (from its top left) as last drawn, and its point
    /// there: of a slice the plane's, of a volume that of its first opacity, of a cutaway that
    /// of its faces (see-through or not), of a mesh that of its triangles, of a FEM surface that
    /// of its triangles with their cell as the hit's item; nothing where no layer is (or the
    /// view was not drawn). Only the layers `among` are picked, when given.
    pub fn pick(
        &mut self,
        gpu: &Gpu,
        view: ViewId,
        pixel: [u32; 2],
        among: Option<&[LayerId]>,
    ) -> PickFuture {
        let Some(target) = self.targets.get(&view) else {
            return PickFuture::ready(None);
        };
        let Some(drawn) = target.drawn.as_ref() else {
            return PickFuture::ready(None);
        };
        let size = target.size;
        if pixel[0] >= size.0 || pixel[1] >= size.1 {
            return PickFuture::ready(None);
        }
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let view_proj = drawn.view.camera.view_proj(aspect);
        let ndc = crate::pick::ndc(pixel, size);
        let wanted = |l: &&Layer| l.visible && among.is_none_or(|a| a.contains(&l.id));
        let mut computed = Vec::new();
        let mut layers = Vec::new();
        for layer in drawn.layers.iter().filter(wanted) {
            if let LayerKind::Slice(slice) = &layer.kind {
                let Some(grid) = self.volumes.grid(slice.volume) else {
                    continue;
                };
                if let Some((depth, position)) = crate::pick::on_slice(slice, grid, view_proj, ndc)
                {
                    computed.push((
                        depth,
                        Hit {
                            layer: layer.id,
                            position,
                            item: 0,
                            error: 0.0,
                        },
                    ));
                }
            } else if let LayerKind::Tubes(t) = &layer.kind {
                if let Some((depth, position, item)) = self.tubes.pick(t, view_proj, ndc) {
                    computed.push((
                        depth,
                        Hit {
                            layer: layer.id,
                            position,
                            item,
                            error: 0.0,
                        },
                    ));
                }
            } else if let Some(opaque) = crate::pick::opaque(layer) {
                layers.push(opaque);
            }
        }
        let mut view_drawn = drawn.view.clone();
        view_drawn.volume_scale = 1.0;
        if layers.is_empty() {
            let mut future = PickFuture::ready(None);
            future.set_computed(computed);
            return future;
        }
        let pick_target = match self.pick_target.take() {
            Some(t) if t.size == size => t,
            _ => ViewTarget::new(gpu, size),
        };
        let mut pick_target = pick_target;
        let row = self.probe.row(&gpu.device, layers.len() as u32);
        let row_view = row.create_view(&Default::default());
        // the layers' depths, then the items of those which name one (a FEM surface's cell)
        let n = layers.len() as u64;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pick"),
            size: 8 * n,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for (i, layer) in layers.iter().enumerate() {
            match &layer.kind {
                LayerKind::Volume(v) => self.volumes.show_time(gpu, v.volume, v.time),
                LayerKind::Cutaway(c) => self.volumes.show_time(gpu, c.volume, c.time),
                _ => {}
            }
            if let LayerKind::Fem(fem) = &layer.kind {
                let cells = match self.pick_cells.take() {
                    Some(t) if (t.width(), t.height()) == size => t,
                    _ => pick_cells(gpu, size),
                };
                let cells_view = cells.create_view(&Default::default());
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("fem pick"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &cells_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &pick_target.depth_view,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(1.0),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_scissor_rect(pixel[0], pixel[1], 1, 1);
                    self.fems
                        .draw(gpu, &mut pass, fem, &view_drawn.camera, size, true);
                }
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &cells,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: pixel[0],
                            y: pixel[1],
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &buffer,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 4 * (n + i as u64),
                            bytes_per_row: None,
                            rows_per_image: None,
                        },
                    },
                    wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                );
                self.pick_cells = Some(cells);
            } else {
                let alone = Drawn {
                    view: View {
                        layers: vec![layer.id],
                        ..view_drawn.clone()
                    },
                    layers: vec![layer.clone()],
                    size,
                    generation: 0,
                };
                draw(
                    &self.passes,
                    &self.meshes,
                    &self.fems,
                    &self.tubes,
                    &self.points,
                    &self.glyphs,
                    &mut self.volumes,
                    None,
                    gpu,
                    &mut encoder,
                    &mut pick_target,
                    &alone,
                    Some(pixel),
                );
            }
            self.probe.read(
                gpu,
                &mut encoder,
                &pick_target.depth_view,
                pixel,
                &row_view,
                i as u32,
            );
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &row,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: None,
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: layers.len() as u32,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        // the pick's rays marked the bricks they used: read like a frame's feedback
        self.volumes.end_frame(&mut encoder);
        gpu.queue.submit([encoder.finish()]);
        self.volumes.after_submit();
        self.pick_target = Some(pick_target);
        crate::pick::pending(
            gpu,
            buffer,
            layers.iter().map(|l| l.id).collect(),
            computed,
            view_proj.inverse(),
            ndc,
        )
    }

    /// Draw `view` and read it back as an image.
    pub async fn capture(
        &mut self,
        gpu: &Gpu,
        scene: &RenderScene,
        view: ViewId,
        size: (u32, u32),
    ) -> image::RgbaImage {
        self.draw_view(gpu, scene, view, size, true);
        let target = &self.targets[&view];
        read_back(gpu, &target.color, target.size).await
    }
}

impl ViewTarget {
    fn new(gpu: &Gpu, size: (u32, u32)) -> ViewTarget {
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let texture = |label, format: wgpu::TextureFormat, usage| {
            let display = [DISPLAY_FORMAT];
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: if format == COLOR_FORMAT {
                    &display
                } else {
                    &[]
                },
            })
        };
        let color = texture(
            "view colour",
            COLOR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let depth = texture(
            "view depth",
            DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        ViewTarget {
            color_view: color.create_view(&Default::default()),
            display_view: color.create_view(&wgpu::TextureViewDescriptor {
                format: Some(DISPLAY_FORMAT),
                ..Default::default()
            }),
            depth_view: depth.create_view(&Default::default()),
            color,
            size,
            drawn: None,
            levels: Vec::new(),
            missing: false,
            slides: Vec::new(),
            volume: None,
        }
    }
}

/// Draw `drawn` into `target`; for a pick only at pixel `pick`, keeping the depth. The slides
/// are drawn where `slides` (with the view and the frame) is given: the plans drawn, per
/// slide layer.
#[allow(clippy::too_many_arguments)]
fn draw(
    passes: &Passes,
    meshes: &Meshes,
    fems: &Fems,
    tubes: &Tubes,
    points: &Points,
    glyphs: &Glyphs,
    volumes: &mut Volumes,
    slides: Option<(&mut Slides, ViewId, u64)>,
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    target: &mut ViewTarget,
    drawn: &Drawn,
    pick: Option<[u32; 2]>,
) -> Vec<(LayerId, Plan)> {
    let aspect = drawn.size.0 as f32 / drawn.size.1.max(1) as f32;
    let view_proj = drawn.view.camera.view_proj(aspect);
    let uniforms = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("view uniforms"),
            contents: bytemuck::cast_slice(&view_proj.to_cols_array()),
            usage: wgpu::BufferUsages::UNIFORM,
        });
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("view uniforms"),
        layout: &passes.view_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniforms.as_entire_binding(),
        }],
    });
    let vertices: Vec<LineVertex> = drawn
        .layers
        .iter()
        .filter(|l| l.visible)
        .flat_map(line_vertices)
        .collect();
    let vertex_buffer = (!vertices.is_empty()).then(|| {
        gpu.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lines"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            })
    });
    let volume_layers: Vec<_> = drawn
        .layers
        .iter()
        .filter(|l| l.visible)
        .filter_map(|l| match &l.kind {
            LayerKind::Volume(v) => Some(*v),
            _ => None,
        })
        .collect();
    let scale = drawn.view.volume_scale.clamp(0.05, 1.0);
    let low_res = !volume_layers.is_empty() && scale < 1.0;
    if low_res {
        let size = (
            ((drawn.size.0 as f32 * scale).round() as u32).max(1),
            ((drawn.size.1 as f32 * scale).round() as u32).max(1),
        );
        if target.volume.as_ref().is_none_or(|v| v.size != size) {
            target.volume = Some(Box::new(ViewTarget::new(gpu, size)));
        }
        let low = target.volume.as_ref().expect("the volume target");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("volumes"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &low.color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &low.depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    // the depth of the first opacity, for the blit
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        for vol in &volume_layers {
            volumes.draw(gpu, &mut pass, vol, &drawn.view.camera, size);
        }
    }
    let [r, g, b, a] = drawn.view.background.map(f64::from);
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("view"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &target.color_view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: &target.depth_view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(1.0),
                store: if pick.is_some() {
                    wgpu::StoreOp::Store
                } else {
                    wgpu::StoreOp::Discard
                },
            }),
            stencil_ops: None,
        }),
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    if let Some([x, y]) = pick {
        pass.set_scissor_rect(x, y, 1, 1);
    }
    // the slides first, under all (a 2D view) or as a plane behind what lies on it; the opaque
    // faces, meshes and FEM surfaces, with depth; the flat slices; the volumes, writing the
    // depth of their first opacity; the lines, under the depth test; what is see-through last,
    // over all of it: a boundary's far side, then its near side, then see-through meshes and
    // FEM surfaces; and at the very last the lines that are on top
    let camera = &drawn.view.camera;
    let mut plans = Vec::new();
    if let Some((slides, view, frame)) = slides {
        for layer in drawn.layers.iter().filter(|l| l.visible) {
            if let LayerKind::Slide(slide) = &layer.kind
                && let Some(plan) =
                    slides.draw(gpu, &mut pass, slide, view, frame, camera, drawn.size)
            {
                plans.push((layer.id, plan));
            }
        }
    }
    for layer in drawn.layers.iter().filter(|l| l.visible) {
        match &layer.kind {
            LayerKind::Cutaway(cut) if !Cutaways::see_through(cut) => {
                // without a cut face the opening the clip makes shows the box's far side
                let faces: &[Faces] = if cut.cut_face || cut.clip.is_none() {
                    &[Faces::Near]
                } else {
                    &[Faces::Far, Faces::Near]
                };
                for &faces in faces {
                    passes
                        .cutaways
                        .draw(gpu, &mut pass, volumes, cut, faces, camera, drawn.size);
                }
            }
            LayerKind::Mesh(mesh) if !Meshes::see_through(mesh) => {
                meshes.draw(gpu, &mut pass, mesh, camera, drawn.size)
            }
            LayerKind::Fem(fem) if !Fems::see_through(fem) => {
                fems.draw(gpu, &mut pass, fem, camera, drawn.size, false)
            }
            _ => {}
        }
    }
    for layer in drawn.layers.iter().filter(|l| l.visible) {
        if let LayerKind::Slice(slice) = &layer.kind {
            passes.slices.draw(
                gpu,
                &mut pass,
                volumes,
                slice,
                &drawn.view.camera,
                drawn.size,
            );
        }
    }
    if low_res {
        let low = target.volume.as_ref().expect("the volume target");
        volumes.blit(gpu, &mut pass, &low.color_view, &low.depth_view);
    } else {
        for vol in &volume_layers {
            volumes.draw(gpu, &mut pass, vol, &drawn.view.camera, drawn.size);
        }
    }
    // the opaque tubes and points, under the depth of what is opaque and of the volumes' first
    // opacity
    for layer in drawn.layers.iter().filter(|l| l.visible) {
        match &layer.kind {
            LayerKind::Tubes(t) if !Tubes::see_through(t) => {
                tubes.draw(gpu, &mut pass, t, camera, drawn.size)
            }
            LayerKind::Points(p) if !Points::see_through(p) => {
                points.draw(gpu, &mut pass, p, Part::Inside, camera, drawn.size)
            }
            _ => {}
        }
    }
    // the opaque points' antialiased rims over all that is opaque
    for layer in drawn.layers.iter().filter(|l| l.visible) {
        if let LayerKind::Points(p) = &layer.kind
            && !Points::see_through(p)
        {
            points.draw(gpu, &mut pass, p, Part::Rims, camera, drawn.size);
        }
    }
    if let Some(buffer) = &vertex_buffer {
        pass.set_pipeline(&passes.lines);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        pass.draw(0..vertices.len() as u32, 0..1);
    }
    // the lines and arrows over what is opaque, under the depth of its faces
    for layer in drawn.layers.iter().filter(|l| l.visible) {
        match &layer.kind {
            LayerKind::Lines(l) if !l.on_top => {
                glyphs.draw_lines(gpu, &mut pass, l, camera, drawn.size)
            }
            LayerKind::Glyphs(g) => glyphs.draw_arrows(gpu, &mut pass, g, camera, drawn.size),
            _ => {}
        }
    }
    for layer in drawn.layers.iter().filter(|l| l.visible) {
        match &layer.kind {
            LayerKind::Cutaway(cut) if Cutaways::see_through(cut) => {
                for faces in [Faces::Far, Faces::Near] {
                    passes
                        .cutaways
                        .draw(gpu, &mut pass, volumes, cut, faces, camera, drawn.size);
                }
            }
            LayerKind::Mesh(mesh) if Meshes::see_through(mesh) => {
                meshes.draw(gpu, &mut pass, mesh, camera, drawn.size)
            }
            LayerKind::Fem(fem) if Fems::see_through(fem) => {
                fems.draw(gpu, &mut pass, fem, camera, drawn.size, false)
            }
            LayerKind::Tubes(t) if Tubes::see_through(t) => {
                tubes.draw(gpu, &mut pass, t, camera, drawn.size)
            }
            LayerKind::Points(p) if Points::see_through(p) => {
                points.draw(gpu, &mut pass, p, Part::Whole, camera, drawn.size)
            }
            _ => {}
        }
    }
    for layer in drawn.layers.iter().filter(|l| l.visible) {
        if let LayerKind::Lines(l) = &layer.kind
            && l.on_top
        {
            glyphs.draw_lines(gpu, &mut pass, l, camera, drawn.size);
        }
    }
    plans
}

/// The twelve edges of a box layer as a line list.
fn line_vertices(layer: &Layer) -> Vec<LineVertex> {
    match &layer.kind {
        LayerKind::Volume(_)
        | LayerKind::Slice(_)
        | LayerKind::Cutaway(_)
        | LayerKind::Mesh(_)
        | LayerKind::Fem(_)
        | LayerKind::Tubes(_)
        | LayerKind::Points(_)
        | LayerKind::Glyphs(_)
        | LayerKind::Lines(_)
        | LayerKind::Slide(_) => Vec::new(),
        LayerKind::Box(b) => {
            let corner = |i: usize| {
                [
                    if i & 1 == 0 { b.min.x } else { b.max.x },
                    if i & 2 == 0 { b.min.y } else { b.max.y },
                    if i & 4 == 0 { b.min.z } else { b.max.z },
                ]
            };
            // the part of the edge `from`-`to` which nothing fills
            let free = |from: [f32; 3], to: [f32; 3]| match b.fill {
                crate::BoxFill::Nothing => Some((from, to)),
                crate::BoxFill::Whole => None,
                crate::BoxFill::Kept(clip) => {
                    // how far each end is past the plane, on the side cut away
                    let m = clip.half_space();
                    let normal = glam::Vec3::new(m[0], m[1], m[2]);
                    let (a, b) = (glam::Vec3::from(from), glam::Vec3::from(to));
                    let (da, db) = (normal.dot(a) - m[3], normal.dot(b) - m[3]);
                    match (da > 0.0, db > 0.0) {
                        (false, false) => None,
                        (true, true) => Some((from, to)),
                        (past_a, _) => {
                            let on = (a + (b - a) * (da / (da - db))).to_array();
                            Some(if past_a { (from, on) } else { (on, to) })
                        }
                    }
                }
            };
            let mut out = Vec::with_capacity(24);
            for i in 0..8usize {
                for bit in [1usize, 2, 4] {
                    if i & bit == 0
                        && let Some((from, to)) = free(corner(i), corner(i | bit))
                    {
                        out.push(LineVertex {
                            position: from,
                            color: b.color,
                        });
                        out.push(LineVertex {
                            position: to,
                            color: b.color,
                        });
                    }
                }
            }
            out
        }
    }
}

/// The target a pick of a FEM surface writes the cell under its pixel into, of `size` px.
fn pick_cells(gpu: &Gpu, size: (u32, u32)) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("pick cells"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: crate::fem::PICK_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// Read an RGBA8 texture back to the host.
async fn read_back(gpu: &Gpu, texture: &wgpu::Texture, size: (u32, u32)) -> image::RgbaImage {
    let (width, height) = size;
    let unpadded = width * 4;
    let padded =
        unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read back"),
        size: u64::from(padded) * u64::from(height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("the GPU finishes the copy");
    rx.recv()
        .expect("the map callback ran")
        .expect("the buffer maps");
    let data = buffer
        .slice(..)
        .get_mapped_range()
        .expect("the mapped range is readable");
    let mut pixels = Vec::with_capacity((unpadded * height) as usize);
    for row in data.chunks(padded as usize) {
        pixels.extend_from_slice(&row[..unpadded as usize]);
    }
    drop(data);
    buffer.unmap();
    image::RgbaImage::from_raw(width, height, pixels).expect("the pixels fill the image")
}

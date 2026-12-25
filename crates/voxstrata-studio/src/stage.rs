//! Where the window's panels are drawn and their bricks read: on the window's own thread (its
//! renderer on eframe's device, its loader), or in a render worker over the [`crate::bridge`].
//!
//! With a worker the window keeps everything but the drawing: it sends the worker the volumes,
//! meshes and tubes, and each frame the panels' scenes with the bricks it wishes for; the worker
//! draws each panel into a canvas under the window's own (egui clears the panel's rect to
//! transparent there) and answers with which bricks its atlas holds, what failed and whether it
//! rests, which the window shows as it shows its own renderer's.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use voxstrata_data::schedule::{Priority, Request};
use voxstrata_data::volume::BrickSource;
use voxstrata_render::volume::{BrickKey, VolumeGrid, VolumeRefused};
use voxstrata_render::{
    FemGeometry, FemId, Gpu, Hit, LayerId, MAX_TREES, MeshId, PickFuture, Point, PointsId,
    RenderScene, Renderer, SlideId, TileKey, TriMesh, Tube, ViewId, VolumeId,
};

use crate::bridge::{
    FemData, FrameTime, FromWorker, SlideRefusal, SlideSpec, SourceDesc, SourceSpec, Status,
    ToWorker, ViewFrame, Wish, WorkerFrame,
};
use crate::loader::Loader;
use crate::tiles::TileLoader;

/// Where a panel's canvas goes under the window, as egui placed it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The panel's canvas.
    pub key: u64,
    /// Its rect (the page's CSS pixels).
    pub rect: egui::Rect,
    /// The part of it shown.
    pub visible: egui::Rect,
    /// Its order among the canvases.
    pub z_index: usize,
    /// The radius of its corners (points).
    pub radius: f32,
}

/// The window's end of the bridge to a render worker.
pub trait Link {
    /// Send `message` to the worker.
    fn send(&self, message: &ToWorker);
    /// The messages that arrived since the last call.
    fn receive(&self) -> Vec<FromWorker>;
    /// Show the panels' canvases at `views` and hide the others.
    fn place(&self, views: &[Placement]);
    /// The worker's adapter, as the status bar names it.
    fn adapter(&self) -> String;
    /// The bricks the worker's atlas holds.
    fn atlas_slots(&self) -> u32;
}

/// A pick on its way, on the window's device or in the worker.
pub enum PendingPick {
    /// Read back from the window's device.
    Local(Box<PickFuture>),
    /// Answered by the worker.
    Remote(Rc<RefCell<Option<Option<Hit>>>>),
}

impl PendingPick {
    /// The pick, without waiting: none while it has not been answered.
    pub fn try_get(&mut self) -> Option<Option<Hit>> {
        match self {
            PendingPick::Local(pick) => pick.try_get(),
            PendingPick::Remote(slot) => *slot.borrow(),
        }
    }
}

/// What drawing a panel gave the window.
pub struct Drawn {
    /// The panel's picture for egui to show, its colours read as stored (none: its canvas
    /// under the window shows it).
    pub texture: Option<wgpu::TextureView>,
    /// Whether the picture changed.
    pub redrawn: bool,
    /// The bricks its rays asked for (drawn on the window's thread).
    pub requests: Vec<(VolumeId, BrickKey)>,
}

struct Local {
    renderer: Renderer,
    loader: Loader,
    /// The slides' tile reader, and the tiles the panels of this frame wish for.
    tiles: TileLoader,
    tile_wishes: Vec<(SlideId, TileKey)>,
    /// The FEM surfaces refused, with why.
    refused: Vec<(FemId, String)>,
    /// The volumes refused, with why.
    volumes_refused: Vec<(VolumeId, VolumeRefused)>,
}

struct Remote {
    link: Rc<dyn Link>,
    adapter: String,
    status: Status,
    resident: HashMap<VolumeId, BTreeSet<BrickKey>>,
    /// The panels of this frame, and the bricks wished for.
    views: Vec<ViewFrame>,
    three_d: Vec<u64>,
    wishes: Vec<Wish>,
    written: Vec<(VolumeId, u32)>,
    /// The last frame sent (its seq, and what it held).
    seq: u64,
    sent: Option<WorkerFrame>,
    /// The picks asked for, by id.
    picks: HashMap<u64, Rc<RefCell<Option<Option<Hit>>>>>,
    next_pick: u64,
    /// The worker's uploads counted so far, and its frames since the last look.
    uploads_seen: u64,
    frames: Vec<FrameTime>,
    /// The panels' rects this frame (egui's ids, their canvases).
    shown: Vec<(egui::Id, u64, f32)>,
    /// Whether the worker stopped answering (its device failed).
    failed: Option<String>,
    /// The FEM surfaces the worker refused, with why.
    refused: Vec<(FemId, String)>,
    /// The slides the worker does not show, with why.
    slides_refused: Vec<(SlideId, u64, SlideRefusal)>,
    /// The views last said to be open ([`Stage::keep_views`]).
    views_kept: Option<Vec<ViewId>>,
    /// The volumes the worker refused, with why.
    volumes_refused: Vec<(VolumeId, VolumeRefused)>,
}

enum Kind {
    Local(Box<Local>),
    Remote(Box<Remote>),
}

/// The window's panels' pictures and bricks.
pub struct Stage {
    gpu: Gpu,
    kind: Kind,
    /// Each panel's last scene (its view and size), for a picture of it.
    last: HashMap<u64, (ViewId, (u32, u32), RenderScene)>,
    /// The slides added so far: each add's generation, which a late refusal names.
    slides_added: u64,
}

impl Stage {
    /// Draw on the window's own thread, reading with `workers` threads.
    pub fn local(gpu: &Gpu, workers: usize) -> Stage {
        Stage {
            gpu: gpu.clone(),
            kind: Kind::Local(Box::new(Local {
                renderer: Renderer::new(gpu),
                loader: Loader::new(workers),
                tiles: TileLoader::new(),
                tile_wishes: Vec::new(),
                refused: Vec::new(),
                volumes_refused: Vec::new(),
            })),
            last: HashMap::new(),
            slides_added: 0,
        }
    }

    /// Draw in the worker at the other end of `link` (it forgets what it held).
    pub fn remote(gpu: &Gpu, link: Rc<dyn Link>) -> Stage {
        link.send(&ToWorker::Reset);
        let adapter = link.adapter();
        let status = Status {
            atlas_slots: link.atlas_slots(),
            ..Status::default()
        };
        Stage {
            gpu: gpu.clone(),
            kind: Kind::Remote(Box::new(Remote {
                link,
                adapter,
                status,
                resident: HashMap::new(),
                views: Vec::new(),
                three_d: Vec::new(),
                wishes: Vec::new(),
                written: Vec::new(),
                seq: 0,
                sent: None,
                picks: HashMap::new(),
                next_pick: 1,
                uploads_seen: 0,
                frames: Vec::new(),
                shown: Vec::new(),
                failed: None,
                refused: Vec::new(),
                slides_refused: Vec::new(),
                views_kept: None,
                volumes_refused: Vec::new(),
            })),
            last: HashMap::new(),
            slides_added: 0,
        }
    }

    /// Whether the panels are drawn in a worker.
    pub fn is_remote(&self) -> bool {
        matches!(self.kind, Kind::Remote(_))
    }

    /// The worker's adapter (none: the window's own).
    pub fn worker_adapter(&self) -> Option<&str> {
        match &self.kind {
            Kind::Local(_) => None,
            Kind::Remote(r) => Some(&r.adapter),
        }
    }

    /// The renderer on the window's thread with the browser's budgets (tests of a page).
    pub fn use_web_budgets(&mut self) {
        if let Kind::Local(l) = &mut self.kind {
            let budgets = voxstrata_render::Budgets::for_caps(&self.gpu.caps, true);
            l.renderer = Renderer::with_budgets(&self.gpu, budgets);
        }
    }

    /// A volume of `grid` (the values' scale on the GPU) read from `source`, which `spec` says
    /// where to find again (a worker reads it there). Fails where a worker draws and nothing
    /// says where the source is.
    pub fn add_volume(
        &mut self,
        id: VolumeId,
        grid: VolumeGrid,
        source: Arc<dyn BrickSource>,
        spec: Option<SourceSpec>,
    ) -> Result<(), String> {
        let desc = spec.map(|spec| SourceDesc {
            spec,
            grid: source.grid(),
            times: source.times(),
            written: source.written(),
            value_range: source.value_range(),
        });
        match &mut self.kind {
            Kind::Local(l) => {
                // a grid beyond the device is not read: its panels say why
                match l.renderer.add_volume(&self.gpu, id, grid) {
                    Ok(()) => l.loader.add_source(id, source, desc),
                    Err(why) => l.volumes_refused.push((id, why)),
                }
                Ok(())
            }
            Kind::Remote(r) => {
                let source = desc.ok_or("the render worker cannot read this source")?;
                r.link.send(&ToWorker::Volume { id, grid, source });
                Ok(())
            }
        }
    }

    /// Read no more bricks of volume `id`.
    pub fn remove_volume(&mut self, id: VolumeId) {
        match &mut self.kind {
            Kind::Local(l) => l.loader.remove_source(id),
            Kind::Remote(r) => {
                r.resident.remove(&id);
                r.link.send(&ToWorker::RemoveVolume { id });
            }
        }
    }

    /// The tubes of volume `id`; the pieces not drawn (in trees past [`MAX_TREES`]).
    pub fn add_tubes(&mut self, id: VolumeId, tubes: &[Tube]) -> u32 {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.add_tubes(&self.gpu, id, tubes),
            Kind::Remote(r) => {
                r.link.send(&ToWorker::Tubes {
                    id,
                    tubes: tubes.to_vec(),
                });
                tubes.iter().filter(|t| t.tree >= MAX_TREES).count() as u32
            }
        }
    }

    /// New values of volume `id`'s tubes.
    pub fn set_tube_values(&mut self, id: VolumeId, values: &[f32]) {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.set_tube_values(&self.gpu, id, values),
            Kind::Remote(r) => r.link.send(&ToWorker::TubeValues {
                id,
                values: values.to_vec(),
            }),
        }
    }

    /// Forget volume `id`'s tubes.
    pub fn remove_tubes(&mut self, id: VolumeId) {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.remove_tubes(id),
            Kind::Remote(r) => r.link.send(&ToWorker::RemoveTubes { id }),
        }
    }

    /// Point set `id`, replacing the one of that id.
    pub fn add_points(&mut self, id: PointsId, points: &[Point]) {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.add_points(&self.gpu, id, points),
            Kind::Remote(r) => r.link.send(&ToWorker::Points {
                id,
                points: points.to_vec(),
            }),
        }
    }

    /// Forget point set `id`.
    pub fn remove_points(&mut self, id: PointsId) {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.remove_points(id),
            Kind::Remote(r) => r.link.send(&ToWorker::RemovePoints { id }),
        }
    }

    /// Mesh `id`, replacing the one of that id.
    pub fn add_mesh(&mut self, id: MeshId, mesh: &TriMesh) {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.add_mesh(&self.gpu, id, mesh),
            Kind::Remote(r) => r.link.send(&ToWorker::Mesh {
                id,
                mesh: mesh.clone(),
            }),
        }
    }

    /// Forget mesh `id`.
    pub fn remove_mesh(&mut self, id: MeshId) {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.remove_mesh(id),
            Kind::Remote(r) => r.link.send(&ToWorker::RemoveMesh { id }),
        }
    }

    /// Make the FEM pass ready before a mesh's first surface (where the panels are drawn: in
    /// a worker, it does so with the first surface, off the window's thread).
    pub fn prepare_fems(&mut self) {
        if let Kind::Local(l) = &mut self.kind {
            l.renderer.prepare_fems(&self.gpu);
        }
    }

    /// FEM surface `id` of `geometry`, replacing the one of that id. A refusal is kept for
    /// [`Stage::take_fem_refusals`].
    pub fn add_fem(&mut self, id: FemId, geometry: &FemGeometry) {
        match &mut self.kind {
            Kind::Local(l) => {
                if let Err(e) = l.renderer.add_fem(&self.gpu, id, geometry) {
                    l.refused
                        .push((id, voxstrata_doc::present::fem_refusal(&e)));
                }
            }
            Kind::Remote(r) => r.link.send(&ToWorker::Fem {
                id,
                geometry: geometry.clone(),
            }),
        }
    }

    /// The values of FEM surface `id` at a time. A refusal is kept for
    /// [`Stage::take_fem_refusals`].
    pub fn set_fem_values(&mut self, id: FemId, values: FemData) {
        match &mut self.kind {
            Kind::Local(l) => {
                if let Err(e) = l.renderer.set_fem_values(&self.gpu, id, values.as_values()) {
                    l.refused
                        .push((id, voxstrata_doc::present::fem_refusal(&e)));
                }
            }
            Kind::Remote(r) => r.link.send(&ToWorker::FemValues { id, values }),
        }
    }

    /// Forget FEM surface `id`.
    pub fn remove_fem(&mut self, id: FemId) {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.remove_fem(&self.gpu, id),
            Kind::Remote(r) => r.link.send(&ToWorker::RemoveFem { id }),
        }
    }

    /// The FEM surfaces refused since the last call, with why (as a panel says it).
    pub fn take_fem_refusals(&mut self) -> Vec<(FemId, String)> {
        match &mut self.kind {
            Kind::Local(l) => std::mem::take(&mut l.refused),
            Kind::Remote(r) => std::mem::take(&mut r.refused),
        }
    }

    /// Only the views `views` are open (the panels' views): the pictures of the others and
    /// their shares of the slide budget are let go. A view open but not drawn in a frame (its
    /// variable opening) is kept.
    pub fn keep_views(&mut self, views: &[ViewId]) {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.keep_views(views),
            Kind::Remote(r) => {
                if r.views_kept.as_deref() != Some(views) {
                    r.link.send(&ToWorker::KeepViews {
                        views: views.to_vec(),
                    });
                    r.views_kept = Some(views.to_vec());
                }
            }
        }
    }

    /// The slides the worker does not show since the last call, with why (none on the
    /// window's thread, which says so as it adds one).
    pub fn take_slide_refusals(&mut self) -> Vec<(SlideId, u64, SlideRefusal)> {
        match &mut self.kind {
            Kind::Local(_) => Vec::new(),
            Kind::Remote(r) => std::mem::take(&mut r.slides_refused),
        }
    }

    /// The volumes refused since the last call, with why.
    pub fn take_volume_refusals(&mut self) -> Vec<(VolumeId, VolumeRefused)> {
        match &mut self.kind {
            Kind::Local(l) => std::mem::take(&mut l.volumes_refused),
            Kind::Remote(r) => std::mem::take(&mut r.volumes_refused),
        }
    }

    /// Drop volume `id`'s bricks of `time` (written further since they were read).
    pub fn forget_time(&mut self, id: VolumeId, time: u32) {
        match &mut self.kind {
            Kind::Local(l) => l.renderer.forget_time(id, time),
            Kind::Remote(r) => {
                if let Some(keys) = r.resident.get_mut(&id) {
                    keys.retain(|k| k.time != time);
                }
                r.link.send(&ToWorker::ForgetTime { id, time });
            }
        }
    }

    /// Make the atlas of a budget of `mib` MiB (none: the adapter's own), its bricks read again
    /// as the views ask for them (`?budget=`).
    pub fn set_atlas_budget(&mut self, mib: Option<u32>) {
        let bytes = mib.map(|m| u64::from(m) << 20);
        match &mut self.kind {
            Kind::Local(l) => l.renderer.set_atlas_budget(&self.gpu, bytes),
            Kind::Remote(r) => {
                // the worker's atlas is made anew: it holds none of the bricks it held
                r.resident.clear();
                r.link.send(&ToWorker::AtlasBudget { bytes });
            }
        }
    }

    /// The bytes of the atlas's budget on the window's device (none where a worker draws).
    pub fn atlas_budget(&self) -> Option<u64> {
        match &self.kind {
            Kind::Local(l) => Some(l.renderer.budgets().gpu_atlas_bytes),
            Kind::Remote(_) => None,
        }
    }

    /// The bricks the atlas holds.
    pub fn atlas_slots(&self) -> u32 {
        match &self.kind {
            Kind::Local(l) => l.renderer.atlas_slots(),
            Kind::Remote(r) => r.status.atlas_slots,
        }
    }

    /// The bytes the FEM surfaces hold on the device now (geometry and values).
    pub fn fem_bytes(&self) -> u64 {
        match &self.kind {
            Kind::Local(l) => l.renderer.fem_bytes(),
            Kind::Remote(r) => r.status.fem_bytes,
        }
    }

    /// The bricks in the atlas now.
    pub fn atlas_used(&self) -> u32 {
        match &self.kind {
            Kind::Local(l) => l.renderer.atlas_used(),
            Kind::Remote(r) => r.status.atlas_used,
        }
    }

    /// The volumes the 3D views draw from coarser levels than a voxel a pixel, with by how many.
    pub fn volumes_coarser(&self) -> Vec<(VolumeId, u8)> {
        match &self.kind {
            Kind::Local(l) => l.renderer.volumes_coarser(),
            Kind::Remote(r) => r.status.coarser.clone(),
        }
    }

    /// Whether brick `key` of volume `id` is in the atlas (as the worker last said).
    pub fn is_resident(&self, id: VolumeId, key: BrickKey) -> bool {
        match &self.kind {
            Kind::Local(l) => l.renderer.is_resident(id, key),
            Kind::Remote(r) => r.resident.get(&id).is_some_and(|keys| keys.contains(&key)),
        }
    }

    /// The bricks of volume `id` at `time` in the atlas.
    pub fn resident_keys(&self, id: VolumeId, time: u32) -> Vec<BrickKey> {
        match &self.kind {
            Kind::Local(l) => l.renderer.resident_keys(id, time),
            Kind::Remote(r) => r.resident.get(&id).map_or_else(Vec::new, |keys| {
                keys.iter().filter(|k| k.time == time).copied().collect()
            }),
        }
    }

    /// For each time of volume `id` with bricks in the atlas, the finest level among them.
    pub fn resident_times(&self, id: VolumeId) -> Vec<(u32, u8)> {
        match &self.kind {
            Kind::Local(l) => l.renderer.resident_times(id),
            Kind::Remote(r) => {
                let mut finest: std::collections::BTreeMap<u32, u8> = Default::default();
                for k in r.resident.get(&id).into_iter().flatten() {
                    let level = finest.entry(k.time).or_insert(k.level);
                    *level = (*level).min(k.level);
                }
                finest.into_iter().collect()
            }
        }
    }

    /// Slide `id` of `slide`'s pyramid, its tiles read from `slide` here or (in a worker) where
    /// `spec` says, replacing the slide of that id. Fails where its tiles do not fit this GPU's
    /// textures, or a worker draws and nothing says where the slide is; a worker which does
    /// not show it says so later ([`Stage::take_slide_refusals`]), naming this add by the
    /// generation returned.
    pub fn add_slide(
        &mut self,
        id: SlideId,
        slide: Arc<voxstrata_io::slide::Slide>,
        spec: Option<SlideSpec>,
    ) -> Result<u64, SlideRefusal> {
        let pyramid = slide.pyramid();
        self.slides_added += 1;
        let generation = self.slides_added;
        match &mut self.kind {
            Kind::Local(l) => {
                let max_side = self.gpu.caps.limits.max_texture_dimension_2d;
                if let Some(tile) = voxstrata_render::slide::oversized_tile(&pyramid, max_side) {
                    let most = voxstrata_render::slide::most_tile_side(max_side);
                    return Err(SlideRefusal::TooLarge { tile, most });
                }
                l.renderer.add_slide(id, pyramid);
                l.tiles.add_slide(id, Some(slide), spec);
                Ok(generation)
            }
            Kind::Remote(r) => {
                let spec = spec.ok_or_else(|| {
                    SlideRefusal::Unopened("the render worker cannot read this slide".into())
                })?;
                r.link.send(&ToWorker::Slide {
                    id,
                    generation,
                    pyramid,
                    spec,
                });
                Ok(generation)
            }
        }
    }

    /// Forget slide `id` and its tiles.
    pub fn remove_slide(&mut self, id: SlideId) {
        match &mut self.kind {
            Kind::Local(l) => {
                l.renderer.remove_slide(id);
                l.tiles.remove_slide(id);
            }
            Kind::Remote(r) => r.link.send(&ToWorker::RemoveSlide { id }),
        }
    }

    /// Ask again for the slides' tiles that failed for good.
    pub fn retry_tiles(&mut self) {
        match &mut self.kind {
            Kind::Local(l) => l.tiles.retry_failed(),
            Kind::Remote(r) => r.link.send(&ToWorker::RetrySlides),
        }
    }

    /// The slides' tiles wished for and not arrived.
    pub fn tiles_pending(&self) -> usize {
        match &self.kind {
            Kind::Local(l) => l.tiles.pending(),
            Kind::Remote(r) => r.status.tiles_pending as usize,
        }
    }

    /// The slides' tiles that failed for good, with why.
    pub fn tiles_failed(&self) -> Vec<(SlideId, TileKey, voxstrata_data::DataError)> {
        match &self.kind {
            Kind::Local(l) => l.tiles.failed(),
            Kind::Remote(r) => r.status.tiles_failed.clone(),
        }
    }

    /// How many tiles of the slides are on the device which draws them (the window's, or the
    /// worker's).
    pub fn tiles_resident(&self) -> usize {
        match &self.kind {
            Kind::Local(l) => l.renderer.slide_tile_count(),
            Kind::Remote(r) => r.status.tiles_resident as usize,
        }
    }

    /// How many views share the slide budget on the window's device (none where a worker
    /// draws).
    pub fn slide_views(&self) -> usize {
        match &self.kind {
            Kind::Local(l) => l.renderer.slide_views(),
            Kind::Remote(_) => 0,
        }
    }

    /// The tiles of slide `id` on the window's device (none where a worker draws).
    pub fn slide_tiles(&self, id: SlideId) -> Vec<TileKey> {
        match &self.kind {
            Kind::Local(l) => l.renderer.slide_tiles(id),
            Kind::Remote(_) => Vec::new(),
        }
    }

    /// The bricks wished for and not arrived.
    pub fn pending(&self) -> usize {
        match &self.kind {
            Kind::Local(l) => l.loader.pending(),
            Kind::Remote(r) => r.status.pending as usize,
        }
    }

    /// The bricks that failed for good, with why.
    pub fn failed(&self) -> Vec<(VolumeId, BrickKey, voxstrata_data::DataError)> {
        match &self.kind {
            Kind::Local(l) => l.loader.failed(),
            Kind::Remote(r) => r.status.failed.clone(),
        }
    }

    /// Lose the render worker's device, as a browser does where a tab is put away (for tests:
    /// the worker comes back on a new one). The window's own device is not touched.
    pub fn lose_worker_device(&mut self) {
        if let Kind::Remote(r) = &mut self.kind {
            r.link.send(&ToWorker::LoseDevice);
        }
    }

    /// Ask again for the bricks that failed for good.
    pub fn retry_failed(&mut self) {
        match &mut self.kind {
            Kind::Local(l) => l.loader.retry_failed(),
            Kind::Remote(r) => r.link.send(&ToWorker::RetryFailed),
        }
    }

    /// How long until a retry or a timeout is due.
    pub fn next_due(&self) -> Option<Duration> {
        match &self.kind {
            Kind::Local(l) => match (l.loader.next_due(), l.tiles.next_due()) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
            Kind::Remote(r) => r
                .status
                .next_due_ms
                .map(|ms| Duration::from_millis(u64::from(ms))),
        }
    }

    /// Whether every brick asked for arrived and was drawn (and, with a worker, it drew the
    /// last frame sent).
    pub fn settled(&self) -> bool {
        match &self.kind {
            Kind::Local(l) => {
                l.loader.pending() == 0
                    && l.tiles.pending() == 0
                    && l.tile_wishes.is_empty()
                    && l.renderer.settled()
            }
            Kind::Remote(r) => {
                r.failed.is_some()
                    || (r.status.settled
                        && r.status.frame == r.seq
                        && r.picks.values().all(|p| p.borrow().is_some()))
            }
        }
    }

    /// Why it does not rest (for diagnostics).
    pub fn report(&self) -> String {
        match &self.kind {
            Kind::Local(l) => format!(
                "loader pending {}, renderer settled {} ({})",
                l.loader.pending(),
                l.renderer.settled(),
                l.renderer.settle_report()
            ),
            Kind::Remote(r) => format!(
                "worker: frame {} of {}, settled {}, pending {}, picks {} ({})",
                r.status.frame,
                r.seq,
                r.status.settled,
                r.status.pending,
                r.picks.len(),
                r.status.report
            ),
        }
    }

    /// What failed in the worker (it draws no more).
    pub fn worker_failed(&self) -> Option<&str> {
        match &self.kind {
            Kind::Remote(r) => r.failed.as_deref(),
            Kind::Local(_) => None,
        }
    }

    /// Start a frame: read the bricks that arrived (on the window's thread, uploaded) or the
    /// worker's messages; the bricks uploaded since the last frame.
    pub fn receive(&mut self) -> u32 {
        match &mut self.kind {
            Kind::Local(l) => {
                l.renderer.collect_feedback(&self.gpu, false);
                let mut uploads = 0;
                for (volume, key, result) in l.loader.poll() {
                    // a failure counts towards the brick's retries in the loader's scheduler
                    if let Ok(brick) = result {
                        l.renderer.upload_brick(&self.gpu, volume, key, &brick);
                        uploads += 1;
                    }
                }
                for (slide, key, result) in l.tiles.poll() {
                    let Ok(tile) = result else { continue };
                    if l.renderer.upload_slide_tile(&self.gpu, slide, key, &tile) {
                        uploads += 1;
                    } else {
                        // said with the tiles which failed
                        l.tiles.refuse(slide, key, crate::tiles::malformed());
                    }
                }
                uploads
            }
            Kind::Remote(r) => {
                for message in r.link.receive() {
                    match message {
                        FromWorker::Status(status) => {
                            if let Some(resident) = &status.resident {
                                r.resident = resident
                                    .iter()
                                    .map(|(id, keys)| (*id, keys.iter().copied().collect()))
                                    .collect();
                            }
                            r.status = Status {
                                resident: None,
                                ..status
                            };
                        }
                        FromWorker::Picked { id, hit } => {
                            if let Some(slot) = r.picks.remove(&id) {
                                *slot.borrow_mut() = Some(hit);
                            }
                        }
                        FromWorker::Frames(frames) => r.frames.extend(frames),
                        FromWorker::Failed { why } => r.failed = Some(why),
                        FromWorker::Ready { adapter, .. } => r.adapter = adapter,
                        FromWorker::FemRefused { id, why } => r.refused.push((id, why)),
                        FromWorker::SlideRefused {
                            id,
                            generation,
                            why,
                        } => {
                            r.slides_refused.push((id, generation, why));
                        }
                        FromWorker::VolumeRefused { id, why } => {
                            r.volumes_refused.push((id, why));
                        }
                    }
                }
                let uploads = r.status.uploads.saturating_sub(r.uploads_seen);
                r.uploads_seen = r.status.uploads;
                uploads as u32
            }
        }
    }

    /// The frames the worker drew since the last call (none on the window's thread).
    pub fn take_frames(&mut self) -> Vec<FrameTime> {
        match &mut self.kind {
            Kind::Local(_) => Vec::new(),
            Kind::Remote(r) => std::mem::take(&mut r.frames),
        }
    }

    /// Draw `view` of `scene` at `size` (device pixels) for panel `key`; `three_d`: its rays
    /// ask for their bricks.
    pub fn draw(
        &mut self,
        key: u64,
        scene: RenderScene,
        view: ViewId,
        size: (u32, u32),
        three_d: bool,
    ) -> Drawn {
        let drawn = match &mut self.kind {
            Kind::Local(l) => {
                let requests = if three_d {
                    l.renderer.volume_requests(&self.gpu, &scene, view, size)
                } else {
                    Vec::new()
                };
                for wish in l.renderer.slide_requests(&scene, view, size) {
                    if !l.tile_wishes.contains(&wish) {
                        l.tile_wishes.push(wish);
                    }
                }
                let rendered = l.renderer.render_view(&self.gpu, &scene, view, size);
                Drawn {
                    texture: Some(rendered.display),
                    redrawn: rendered.redrawn,
                    requests,
                }
            }
            Kind::Remote(r) => {
                let frame = ViewFrame {
                    key,
                    view,
                    size: [size.0, size.1],
                    scene: scene.clone(),
                };
                let redrawn = r
                    .sent
                    .as_ref()
                    .is_none_or(|sent| !sent.views.contains(&frame));
                r.views.push(frame);
                if three_d {
                    r.three_d.push(key);
                }
                Drawn {
                    texture: None,
                    redrawn,
                    requests: Vec::new(),
                }
            }
        };
        self.last.insert(key, (view, size, scene));
        drawn
    }

    /// Panel `key`'s size as last drawn (device pixels).
    pub fn size_of(&self, key: u64) -> Option<(u32, u32)> {
        self.last.get(&key).map(|(_, size, _)| *size)
    }

    /// Panel `key`'s canvas goes under the window at `rect` (egui's `id`), its corners of
    /// `radius`.
    pub fn show_below(&mut self, id: egui::Id, key: u64, radius: f32) {
        if let Kind::Remote(r) = &mut self.kind {
            r.shown.push((id, key, radius));
        }
    }

    /// The bricks wished for this frame (most needed first), replacing the last frame's;
    /// `written`: the times written so far by volume.
    pub fn request(&mut self, requests: Vec<Request>, written: Vec<(VolumeId, u32)>) {
        match &mut self.kind {
            Kind::Local(l) => l.loader.request(requests),
            Kind::Remote(r) => {
                r.wishes = requests
                    .into_iter()
                    .map(|q| Wish {
                        volume: q.source,
                        key: q.key,
                        prefetch: match q.priority {
                            Priority::Prefetch(n) => Some(n),
                            Priority::Visible | Priority::NearFocus => None,
                        },
                    })
                    .collect();
                r.written = written;
            }
        }
    }

    /// End the frame: ask for the tiles the panels wish for, or send the worker what to draw, if
    /// it changed.
    pub fn end_frame(&mut self) {
        if let Kind::Local(l) = &mut self.kind {
            let wishes = std::mem::take(&mut l.tile_wishes);
            l.tiles.request(&wishes);
        }
        if let Kind::Remote(r) = &mut self.kind {
            let frame = WorkerFrame {
                seq: r.seq,
                views: std::mem::take(&mut r.views),
                wishes: std::mem::take(&mut r.wishes),
                written: std::mem::take(&mut r.written),
                three_d: std::mem::take(&mut r.three_d),
            };
            let same = r.sent.as_ref().is_some_and(|sent| {
                sent.views == frame.views
                    && sent.wishes == frame.wishes
                    && sent.written == frame.written
                    && sent.three_d == frame.three_d
            });
            if !same {
                r.seq += 1;
                let frame = WorkerFrame {
                    seq: r.seq,
                    ..frame
                };
                r.link.send(&ToWorker::Frame(frame.clone()));
                r.sent = Some(frame);
            }
        }
    }

    /// Move the panels' canvases to where egui put them this pass (`zoom`: the page's pixels
    /// per point of egui's).
    pub fn place(&mut self, outputs: &[egui::EmbeddedViewOutput], zoom: f32) {
        if let Kind::Remote(r) = &mut self.kind {
            let placements: Vec<Placement> = r
                .shown
                .drain(..)
                .filter_map(|(id, key, radius)| {
                    let out = outputs.iter().find(|o| o.id == id)?;
                    let scale = |r: egui::Rect| {
                        egui::Rect::from_min_max(
                            (r.min.to_vec2() * zoom).to_pos2(),
                            (r.max.to_vec2() * zoom).to_pos2(),
                        )
                    };
                    Some(Placement {
                        key,
                        rect: scale(out.rect),
                        visible: scale(out.visible),
                        z_index: out.z_index,
                        radius: radius * zoom,
                    })
                })
                .collect();
            r.link.place(&placements);
        }
    }

    /// What is under `pixel` of `view`, among the layers `among` (none: all).
    pub fn pick(
        &mut self,
        view: ViewId,
        pixel: [u32; 2],
        among: Option<&[LayerId]>,
    ) -> PendingPick {
        match &mut self.kind {
            Kind::Local(l) => {
                PendingPick::Local(Box::new(l.renderer.pick(&self.gpu, view, pixel, among)))
            }
            Kind::Remote(r) => {
                let id = r.next_pick;
                r.next_pick += 1;
                let slot = Rc::new(RefCell::new(None));
                if r.failed.is_some() {
                    *slot.borrow_mut() = Some(None);
                } else {
                    r.picks.insert(id, slot.clone());
                    r.link.send(&ToWorker::Pick {
                        id,
                        view,
                        pixel,
                        among: among.map(<[LayerId]>::to_vec),
                    });
                }
                PendingPick::Remote(slot)
            }
        }
    }

    /// Panel `key`'s last picture, drawn again and read back (on the window's thread).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture(&mut self, key: u64) -> Option<image::RgbaImage> {
        let (view, size, scene) = self.last.get(&key)?.clone();
        match &mut self.kind {
            Kind::Local(l) => Some(pollster::block_on(
                l.renderer.capture(&self.gpu, &scene, view, size),
            )),
            Kind::Remote(_) => None,
        }
    }
}

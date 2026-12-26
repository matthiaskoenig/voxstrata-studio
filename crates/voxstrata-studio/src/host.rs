//! The render worker's end of the [`crate::bridge`]: its device, renderer and brick loader. It
//! takes the window's messages, and each frame of its own clock reads the bricks that arrived,
//! asks for the ones the panels wish for (and its 3D views' rays miss), draws the panels whose
//! picture changed and hands each to the canvas it goes to; it answers with what the window
//! shows of it.
//!
//! The web build runs it in a dedicated worker, drawing into the panels' OffscreenCanvases;
//! natively [`InProcess`] runs it on the window's thread over the same bytes (tests).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use voxstrata_data::DataError;
use voxstrata_data::schedule::{Priority, Request};
use voxstrata_data::volume::BrickSource;
use voxstrata_render::volume::BrickKey;
use voxstrata_render::{
    FemGeometry, FemId, Gpu, MeshId, PickFuture, Point, PointsId, Renderer, SlideId, TileKey,
    TriMesh, Tube, VolumeId,
};

use crate::bridge::{
    FemData, FrameTime, FromWorker, SlideRefusal, SlideSpec, SourceDesc, SourceSpec, Status,
    ToWorker, WorkerFrame,
};
use crate::loader::Loader;
use crate::tiles::TileLoader;

/// Opens the source a description names, where the worker reads its bricks.
pub type Opener = Box<dyn Fn(&SourceDesc) -> Result<Arc<dyn BrickSource>, String>>;

/// Shows a panel's picture on its canvas: the panel's key, its picture and size, and whether the
/// picture changed since the last frame.
pub type Present<'a> = dyn FnMut(u64, &wgpu::TextureView, (u32, u32), bool) + 'a;

/// How often the worker tells its frame times, ms.
const FRAMES_EVERY_MS: f64 = 250.0;

/// The render worker's renderer and loader.
pub struct Host {
    gpu: Gpu,
    /// Set when its device is lost (a browser tab put away, a driver reset).
    lost: Arc<AtomicBool>,
    /// The window's messages while the device is lost, for the device it comes back on.
    held_back: Vec<ToWorker>,
    /// The meshes and tubes (with their values) as the window sent them: a device it comes back
    /// on gets them again.
    meshes: HashMap<MeshId, TriMesh>,
    tubes: HashMap<VolumeId, (Vec<Tube>, Option<Vec<f32>>)>,
    /// The point sets as the window sent them.
    points: HashMap<PointsId, Vec<Point>>,
    /// The FEM surfaces with their last values, as the window sent them.
    fems: HashMap<FemId, (FemGeometry, Option<FemData>)>,
    /// The volumes and surfaces refused since the last frame, for the window.
    refused: Vec<FromWorker>,
    renderer: Renderer,
    loader: Loader,
    /// The slides' tile reader, and the slides as the window sent them.
    tiles: TileLoader,
    slides: HashMap<SlideId, SlideSpec>,
    /// The tiles the panels of the frame wish for and do not hold.
    tile_requests: usize,
    workers: usize,
    opener: Opener,
    volumes: HashSet<VolumeId>,
    frame: Option<WorkerFrame>,
    /// The wishes of the frame not met yet (the panels' and the rays').
    requests: usize,
    picks: Vec<(u64, PickFuture)>,
    status: Option<Status>,
    resident_changed: bool,
    uploads: u64,
    frames: Vec<FrameTime>,
    last_frame_ms: Option<f64>,
    frames_told_ms: f64,
}

impl Host {
    /// A host on `gpu` reading with `workers` threads (natively; the browser's reads go to its
    /// decode workers), opening sources with `opener`.
    pub fn new(gpu: Gpu, workers: usize, opener: Opener) -> Host {
        Host {
            renderer: Renderer::new(&gpu),
            loader: Loader::new(workers),
            tiles: TileLoader::new(),
            slides: HashMap::new(),
            tile_requests: 0,
            lost: watch(&gpu),
            held_back: Vec::new(),
            meshes: HashMap::new(),
            tubes: HashMap::new(),
            points: HashMap::new(),
            fems: HashMap::new(),
            refused: Vec::new(),
            gpu,
            workers,
            opener,
            volumes: HashSet::new(),
            frame: None,
            requests: 0,
            picks: Vec::new(),
            status: None,
            resident_changed: true,
            uploads: 0,
            frames: Vec::new(),
            last_frame_ms: None,
            frames_told_ms: 0.0,
        }
    }

    /// Its first message: its adapter and atlas.
    pub fn ready(&self) -> FromWorker {
        FromWorker::Ready {
            adapter: crate::app::adapter_label(&self.gpu.caps.adapter_name, self.gpu.caps.backend),
            atlas_slots: self.renderer.atlas_slots(),
        }
    }

    /// Its device.
    pub fn gpu(&self) -> &Gpu {
        &self.gpu
    }

    /// Whether its device was lost (and it has not come back on another yet).
    pub fn device_lost(&self) -> bool {
        // (a device's loss is told as it is polled)
        if !self.lost.load(Ordering::Acquire) {
            let _ = self.gpu.device.poll(wgpu::PollType::Poll);
        }
        self.lost.load(Ordering::Acquire)
    }

    /// Come back on `gpu` after the device was lost: the renderer made again on it with the
    /// volumes, slides, meshes and tubes it had; the bricks and tiles are read again as the
    /// panels ask for them, and the messages that came meanwhile are taken.
    pub fn recover(&mut self, gpu: Gpu) {
        self.lost = watch(&gpu);
        self.gpu = gpu;
        // the atlas is new: its bricks are asked for again by the panels' wishes and the rays
        let _ = self.renderer.recover(&self.gpu);
        for (&id, mesh) in &self.meshes {
            self.renderer.add_mesh(&self.gpu, id, mesh);
        }
        for (&id, (tubes, values)) in &self.tubes {
            self.renderer.add_tubes(&self.gpu, id, tubes);
            if let Some(values) = values {
                self.renderer.set_tube_values(&self.gpu, id, values);
            }
        }
        for (&id, points) in &self.points {
            self.renderer.add_points(&self.gpu, id, points);
        }
        let fems: Vec<FemId> = self.fems.keys().copied().collect();
        for id in fems {
            self.put_fem(id);
        }
        self.picks.clear();
        self.resident_changed = true;
        for message in std::mem::take(&mut self.held_back) {
            self.handle(message);
        }
    }

    /// Put FEM surface `id` and its values as kept on the renderer; a refusal is told to the
    /// window.
    fn put_fem(&mut self, id: FemId) {
        let Some((geometry, values)) = self.fems.get(&id) else {
            return;
        };
        let mut put = self.renderer.add_fem(&self.gpu, id, geometry);
        if let (Ok(()), Some(values)) = (&put, values) {
            put = self
                .renderer
                .set_fem_values(&self.gpu, id, values.as_values());
        }
        if let Err(e) = put {
            let why = voxstrata_doc::present::fem_refusal(&e);
            self.refused.push(FromWorker::FemRefused { id, why });
        }
    }

    /// The bricks uploaded since it started.
    pub fn uploads(&self) -> u64 {
        self.uploads
    }

    /// The bytes of its renderer's atlas budget.
    pub fn atlas_budget(&self) -> u64 {
        self.renderer.budgets().gpu_atlas_bytes
    }

    /// Take a message of the window's.
    pub fn handle(&mut self, message: ToWorker) {
        if self.lost.load(Ordering::Acquire) {
            self.held_back.push(message);
            return;
        }
        match message {
            ToWorker::Reset => {
                self.meshes.clear();
                self.tubes.clear();
                self.points.clear();
                self.fems.clear();
                self.refused.clear();
                self.renderer = Renderer::new(&self.gpu);
                self.loader = Loader::new(self.workers);
                self.tiles = TileLoader::new();
                self.slides.clear();
                self.volumes.clear();
                self.frame = None;
                self.picks.clear();
                self.resident_changed = true;
            }
            ToWorker::Volume { id, grid, source } => match (self.opener)(&source) {
                Ok(opened) => match self.renderer.add_volume(&self.gpu, id, grid) {
                    Ok(()) => {
                        self.loader.add_source(id, opened, Some(source));
                        self.volumes.insert(id);
                    }
                    // the window's panels say why
                    Err(why) => self.refused.push(FromWorker::VolumeRefused { id, why }),
                },
                Err(e) => eprintln!("the render worker could not open a source: {e}"),
            },
            ToWorker::RemoveVolume { id } => {
                self.loader.remove_source(id);
                self.volumes.remove(&id);
            }
            ToWorker::Mesh { id, mesh } => {
                self.renderer.add_mesh(&self.gpu, id, &mesh);
                self.meshes.insert(id, mesh);
            }
            ToWorker::RemoveMesh { id } => {
                self.renderer.remove_mesh(id);
                self.meshes.remove(&id);
            }
            ToWorker::Fem { id, geometry } => {
                self.fems.insert(id, (geometry, None));
                self.put_fem(id);
            }
            ToWorker::FemValues { id, values } => {
                let Some(fem) = self.fems.get_mut(&id) else {
                    return;
                };
                let set = self
                    .renderer
                    .set_fem_values(&self.gpu, id, values.as_values());
                fem.1 = Some(values);
                if let Err(e) = set {
                    let why = voxstrata_doc::present::fem_refusal(&e);
                    self.refused.push(FromWorker::FemRefused { id, why });
                }
            }
            ToWorker::RemoveFem { id } => {
                self.renderer.remove_fem(&self.gpu, id);
                self.fems.remove(&id);
            }
            ToWorker::Tubes { id, tubes } => {
                self.renderer.add_tubes(&self.gpu, id, &tubes);
                self.tubes.insert(id, (tubes, None));
            }
            ToWorker::TubeValues { id, values } => {
                self.renderer.set_tube_values(&self.gpu, id, &values);
                if let Some(t) = self.tubes.get_mut(&id) {
                    t.1 = Some(values);
                }
            }
            ToWorker::RemoveTubes { id } => {
                self.renderer.remove_tubes(id);
                self.tubes.remove(&id);
            }
            ToWorker::Points { id, points } => {
                self.renderer.add_points(&self.gpu, id, &points);
                self.points.insert(id, points);
            }
            ToWorker::RemovePoints { id } => {
                self.renderer.remove_points(id);
                self.points.remove(&id);
            }
            ToWorker::ForgetTime { id, time } => {
                self.renderer.forget_time(id, time);
                self.resident_changed = true;
            }
            ToWorker::RetryFailed => self.loader.retry_failed(),
            ToWorker::Slide {
                id,
                generation,
                pyramid,
                spec,
            } => {
                // it replaces the slide of its id, if it is drawn or not
                self.renderer.remove_slide(id);
                self.tiles.remove_slide(id);
                self.slides.remove(&id);
                // the window opened it, and the window is told where it is not drawn here
                let max_side = self.gpu.caps.limits.max_texture_dimension_2d;
                if let Some(tile) = voxstrata_render::slide::oversized_tile(&pyramid, max_side) {
                    let most = voxstrata_render::slide::most_tile_side(max_side);
                    let why = SlideRefusal::TooLarge { tile, most };
                    self.refused.push(FromWorker::SlideRefused {
                        id,
                        generation,
                        why,
                    });
                    return;
                }
                // natively the slide is opened here; in the browser the decode workers read it
                #[cfg(not(target_arch = "wasm32"))]
                let slide = match pollster::block_on(crate::slide::open_spec(&spec)) {
                    Ok(slide) => Some(Arc::new(slide) as Arc<dyn crate::tiles::TileSource>),
                    Err(why) => {
                        let why = SlideRefusal::Unopened(why.to_string());
                        self.refused.push(FromWorker::SlideRefused {
                            id,
                            generation,
                            why,
                        });
                        return;
                    }
                };
                #[cfg(target_arch = "wasm32")]
                let slide = None;
                self.renderer.add_slide(id, pyramid);
                self.tiles.add_slide(id, slide, Some(spec.clone()));
                self.slides.insert(id, spec);
            }
            ToWorker::RemoveSlide { id } => {
                self.renderer.remove_slide(id);
                self.tiles.remove_slide(id);
                self.slides.remove(&id);
            }
            ToWorker::RetrySlides => self.tiles.retry_failed(),
            ToWorker::KeepViews { views } => self.renderer.keep_views(&views),
            ToWorker::LoseDevice => self.gpu.device.destroy(),
            ToWorker::AtlasBudget { bytes } => {
                self.renderer.set_atlas_budget(&self.gpu, bytes);
                self.resident_changed = true;
            }
            ToWorker::Frame(frame) => self.frame = Some(frame),
            ToWorker::Pick {
                id,
                view,
                pixel,
                among,
            } => {
                let pick = self.renderer.pick(&self.gpu, view, pixel, among.as_deref());
                self.picks.push((id, pick));
            }
        }
    }

    /// One frame at `now_ms` (the worker's clock): read, ask, draw; `present` gets each panel
    /// (its key, picture and size, and whether the picture changed). The messages for the
    /// window.
    pub fn frame(&mut self, now_ms: f64, present: &mut Present<'_>) -> Vec<FromWorker> {
        let start = web_time::Instant::now();
        let mut out = std::mem::take(&mut self.refused);
        // nothing is drawn on a lost device: the worker comes back on another first
        if self.device_lost() {
            return out;
        }
        self.renderer.collect_feedback(&self.gpu, false);
        for (volume, key, result) in self.loader.poll() {
            // a failure counts towards the brick's retries in the loader's scheduler
            if let Ok(brick) = result {
                self.renderer.upload_brick(&self.gpu, volume, key, &brick);
                self.uploads += 1;
                self.resident_changed = true;
            }
        }
        for (slide, key, result) in self.tiles.poll() {
            let Ok(tile) = result else { continue };
            if self
                .renderer
                .upload_slide_tile(&self.gpu, slide, key, &tile)
            {
                self.uploads += 1;
            } else {
                // said with the tiles which failed
                self.tiles.refuse(slide, key, crate::tiles::malformed());
            }
        }
        let mut presented = false;
        if let Some(frame) = &self.frame {
            // the tiles the panels show and do not hold, nearest their centres first
            let mut tiles: Vec<(SlideId, TileKey)> = Vec::new();
            for v in &frame.views {
                for wish in self
                    .renderer
                    .slide_requests(&v.scene, v.view, (v.size[0], v.size[1]))
                {
                    if self.slides.contains_key(&wish.0) && !tiles.contains(&wish) {
                        tiles.push(wish);
                    }
                }
            }
            let failed: HashSet<(SlideId, TileKey)> = self
                .tiles
                .failed()
                .into_iter()
                .map(|(s, k, _)| (s, k))
                .collect();
            self.tile_requests = tiles.iter().filter(|t| !failed.contains(t)).count();
            self.tiles.request(&tiles);
            let failed: HashSet<(VolumeId, BrickKey)> = self
                .loader
                .failed()
                .into_iter()
                .map(|(v, k, _)| (v, k))
                .collect();
            let written: HashMap<VolumeId, u32> = frame.written.iter().copied().collect();
            // the bricks the 3D views' rays ask for
            let mut rays: Vec<(VolumeId, BrickKey)> = Vec::new();
            for v in frame
                .views
                .iter()
                .filter(|v| frame.three_d.contains(&v.key))
            {
                let size = (v.size[0], v.size[1]);
                rays.extend(
                    self.renderer
                        .volume_requests(&self.gpu, &v.scene, v.view, size),
                );
            }
            let wanted = |volume: VolumeId, key: BrickKey| {
                self.volumes.contains(&volume)
                    && written.get(&volume).is_none_or(|&w| key.time < w)
                    && !failed.contains(&(volume, key))
                    && !self.renderer.is_resident(volume, key)
            };
            // the panels' wishes and the rays', coarse first; then playback's
            let mut visible: Vec<(VolumeId, BrickKey)> = frame
                .wishes
                .iter()
                .filter(|w| w.prefetch.is_none())
                .map(|w| (w.volume, w.key))
                .collect();
            visible.extend(rays);
            let mut keys: Vec<(VolumeId, BrickKey)> = Vec::new();
            for (volume, key) in visible {
                if !keys.contains(&(volume, key)) && wanted(volume, key) {
                    keys.push((volume, key));
                }
            }
            keys.sort_by_key(|(_, k)| std::cmp::Reverse(k.level));
            self.requests = keys.len();
            let mut requests: Vec<Request> = keys
                .into_iter()
                .map(|(volume, key)| Request {
                    key,
                    source: volume,
                    priority: Priority::Visible,
                })
                .collect();
            for w in &frame.wishes {
                if let Some(n) = w.prefetch
                    && wanted(w.volume, w.key)
                {
                    requests.push(Request {
                        key: w.key,
                        source: w.volume,
                        priority: Priority::Prefetch(n),
                    });
                }
            }
            self.loader.request(requests);
            for v in &frame.views {
                let size = (v.size[0], v.size[1]);
                let rendered = self.renderer.render_view(&self.gpu, &v.scene, v.view, size);
                present(v.key, &rendered.texture, size, rendered.redrawn);
                presented |= rendered.redrawn;
            }
        }
        let mut answered = Vec::new();
        self.picks.retain_mut(|(id, pick)| match pick.try_get() {
            Some(hit) => {
                answered.push(FromWorker::Picked { id: *id, hit });
                false
            }
            None => true,
        });
        out.extend(answered);
        if presented {
            let cpu_ms = start.elapsed().as_secs_f32() * 1000.0;
            let interval = frame_interval(self.last_frame_ms, now_ms);
            self.last_frame_ms = Some(now_ms);
            self.frames.push(FrameTime {
                cpu_ms,
                interval_ms: interval,
            });
        }
        if !self.frames.is_empty() && now_ms - self.frames_told_ms >= FRAMES_EVERY_MS {
            self.frames_told_ms = now_ms;
            out.push(FromWorker::Frames(std::mem::take(&mut self.frames)));
        }
        let status = self.status();
        if self.status.as_ref() != Some(&status) || self.resident_changed {
            let resident = std::mem::take(&mut self.resident_changed).then(|| {
                self.volumes
                    .iter()
                    .map(|&id| {
                        let keys = self
                            .renderer
                            .resident_times(id)
                            .into_iter()
                            .flat_map(|(t, _)| self.renderer.resident_keys(id, t))
                            .collect();
                        (id, keys)
                    })
                    .collect()
            });
            out.push(FromWorker::Status(Status {
                resident,
                ..status.clone()
            }));
            self.status = Some(status);
        }
        out
    }

    /// The worker's state, without the bricks it holds.
    fn status(&self) -> Status {
        let pending = self.loader.pending();
        let tiles_pending = self.tiles.pending();
        let next_due = match (self.loader.next_due(), self.tiles.next_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Status {
            frame: self.frame.as_ref().map_or(0, |f| f.seq),
            settled: self.requests == 0
                && pending == 0
                && self.tile_requests == 0
                && tiles_pending == 0
                && self.renderer.settled()
                && self.picks.is_empty(),
            pending: pending as u32,
            failed: self.loader.failed(),
            atlas_used: self.renderer.atlas_used(),
            atlas_slots: self.renderer.atlas_slots(),
            fem_bytes: self.renderer.fem_bytes(),
            uploads: self.uploads,
            next_due_ms: next_due.map(|d| d.as_millis().min(u128::from(u32::MAX)) as u32),
            coarser: self.renderer.volumes_coarser(),
            report: if self.renderer.settled() {
                String::new()
            } else {
                self.renderer.settle_report()
            },
            resident: None,
            tiles_pending: tiles_pending as u32,
            tiles_failed: self.tiles.failed(),
            tiles_resident: self.renderer.slide_tile_count() as u32,
        }
    }

    /// Panel `key`'s picture as the last frame drew it, read back.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn capture(&mut self, key: u64) -> Option<image::RgbaImage> {
        let v = self
            .frame
            .as_ref()?
            .views
            .iter()
            .find(|v| v.key == key)?
            .clone();
        Some(pollster::block_on(self.renderer.capture(
            &self.gpu,
            &v.scene,
            v.view,
            (v.size[0], v.size[1]),
        )))
    }
}

/// A flag set when `gpu`'s device is lost.
fn watch(gpu: &Gpu) -> Arc<AtomicBool> {
    let lost = Arc::new(AtomicBool::new(false));
    let flag = lost.clone();
    gpu.device
        .set_device_lost_callback(move |_, _| flag.store(true, Ordering::Release));
    lost
}

/// The gap between two frames past which the view rested, ms: the first frame after it has no
/// frame time. 200 ms is 5 fps: a page of a moving view asks frames far more often (one slower
/// than the worker asks every other tick or so, 33 ms at 30 fps, and one loaded down 100 ms),
/// while a view at rest asks none until something changes, which a person sees as a pause.
pub(crate) const REST_MS: f64 = 200.0;

/// The time a drawn frame took, ms: since the frame before, drawn on any tick before (the view
/// moves, at the page's pace); none for the first frame after a rest of [`REST_MS`] or more,
/// whose time since the frame before counts the rest, and whose drawing alone is not a frame's
/// time (a frame of a moving view waits for the display).
fn frame_interval(last_frame_ms: Option<f64>, now_ms: f64) -> Option<f32> {
    let gap = now_ms - last_frame_ms?;
    (gap < REST_MS).then_some(gap as f32)
}

/// A source known by its description only: the worker's loader reads its bricks where the
/// description says (in the decode workers, [`crate::loader`]'s reader).
struct Described(SourceDesc);

impl BrickSource for Described {
    fn grid(&self) -> voxstrata_render::volume::VolumeGrid {
        self.0.grid
    }

    fn times(&self) -> u32 {
        self.0.times
    }

    fn written(&self) -> u32 {
        self.0.written
    }

    fn value_range(&self) -> [f32; 2] {
        self.0.value_range
    }

    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, voxstrata_data::DataError> {
        Err(voxstrata_data::DataError::Metadata(
            "the bricks of this source are read in a decode worker".into(),
        ))
    }
}

/// Opens each source as its description: the web build's render worker, whose decode workers
/// read the bricks.
pub fn described_opener() -> Opener {
    Box::new(|desc: &SourceDesc| Ok(Arc::new(Described(desc.clone())) as Arc<dyn BrickSource>))
}

/// Opens each source as its description ([`described_opener`]), the volumes of a mesh as the
/// bricks the mesh worker `ask` reaches makes ([`crate::mesh_bricks`]): the web build's render
/// worker, which the page links to the mesh worker directly.
pub fn described_opener_with_mesh(ask: crate::mesh_worker::AskFn) -> Opener {
    Box::new(move |desc: &SourceDesc| match &desc.spec {
        SourceSpec::Mesh { var } => Ok(Arc::new(MeshDescribed {
            desc: desc.clone(),
            var: var.clone(),
            ask,
        }) as Arc<dyn BrickSource>),
        SourceSpec::Live { run, field } => Ok(Arc::new(LiveDescribed {
            desc: desc.clone(),
            run: *run,
            field: field.clone(),
            ask,
        }) as Arc<dyn BrickSource>),
        _ => Ok(Arc::new(Described(desc.clone())) as Arc<dyn BrickSource>),
    })
}

/// A field of the voxel store of the page's run, known by its description: its bricks read by
/// the mesh worker from the page, asked directly.
struct LiveDescribed {
    desc: SourceDesc,
    run: u32,
    field: String,
    ask: crate::mesh_worker::AskFn,
}

impl BrickSource for LiveDescribed {
    fn grid(&self) -> voxstrata_render::volume::VolumeGrid {
        self.desc.grid
    }

    fn times(&self) -> u32 {
        self.desc.times
    }

    fn written(&self) -> u32 {
        self.desc.written
    }

    fn value_range(&self) -> [f32; 2] {
        self.desc.value_range
    }

    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, voxstrata_data::DataError> {
        Err(voxstrata_data::DataError::Metadata(
            "the bricks of the page's run are read without blocking".into(),
        ))
    }

    fn brick_async(
        &self,
        key: BrickKey,
    ) -> voxstrata_data::BoxFuture<'_, Result<Vec<f32>, voxstrata_data::DataError>> {
        Box::pin(async move { self.brick_made(key).await.map(|b| b.texels) })
    }

    /// The brick with its guide, both made in the mesh worker.
    fn brick_made(
        &self,
        key: BrickKey,
    ) -> voxstrata_data::BoxFuture<
        '_,
        Result<voxstrata_render::volume::Brick, voxstrata_data::DataError>,
    > {
        let (ask, run, field) = (self.ask, self.run, self.field.clone());
        Box::pin(async move { crate::mesh_worker::ask_live_brick(ask, run, &field, key).await })
    }
}

/// The volume of a variable of a mesh, known by its description: its bricks made by the mesh
/// worker, asked directly (no frame of the page's waits for them).
struct MeshDescribed {
    desc: SourceDesc,
    var: String,
    ask: crate::mesh_worker::AskFn,
}

impl BrickSource for MeshDescribed {
    fn grid(&self) -> voxstrata_render::volume::VolumeGrid {
        self.desc.grid
    }

    fn times(&self) -> u32 {
        self.desc.times
    }

    fn written(&self) -> u32 {
        self.desc.written
    }

    fn resampled(&self) -> bool {
        true
    }

    fn value_range(&self) -> [f32; 2] {
        self.desc.value_range
    }

    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, voxstrata_data::DataError> {
        Err(voxstrata_data::DataError::Metadata(
            "the bricks of a mesh are made without blocking".into(),
        ))
    }

    fn brick_async(
        &self,
        key: BrickKey,
    ) -> voxstrata_data::BoxFuture<'_, Result<Vec<f32>, voxstrata_data::DataError>> {
        Box::pin(async move { self.brick_made(key).await.map(|b| b.texels) })
    }

    /// The brick with its guide, both made in the mesh worker.
    fn brick_made(
        &self,
        key: BrickKey,
    ) -> voxstrata_data::BoxFuture<
        '_,
        Result<voxstrata_render::volume::Brick, voxstrata_data::DataError>,
    > {
        let (ask, var, grid) = (self.ask, self.var.clone(), self.desc.grid);
        Box::pin(async move { crate::mesh_worker::ask_brick(ask, &var, grid, key).await })
    }
}

/// A source opened where its spec says.
pub type Opened = Arc<dyn BrickSource>;

/// Open the source `spec` names: the synthetic field, or a store's field over HTTP (which the
/// window opened before: what fails now is said by its cause, as a read is).
pub async fn open_spec(spec: &SourceSpec) -> Result<Opened, DataError> {
    match spec {
        SourceSpec::Synthetic {
            edge,
            levels,
            times,
        } => Ok(Arc::new(voxstrata_data::volume::Synthetic::new(
            *edge, *levels, *times,
        )) as Opened),
        SourceSpec::Store { url, token, field } => {
            let http = voxstrata_io::zarr3::store_at(url, token.clone());
            let changed = |why: String| DataError::Metadata(format!("{url}: {why}"));
            let store = match voxstrata_io::open_any(http).await {
                Ok(voxstrata_io::Opened::Voxels(store)) => store,
                // (it held voxels when the window opened it)
                Ok(voxstrata_io::Opened::Mesh(_)) => {
                    return Err(changed("it holds a mesh now".to_owned()));
                }
                Ok(voxstrata_io::Opened::Geometry(_)) => {
                    return Err(changed("it holds a geometry now".to_owned()));
                }
                Err(voxstrata_io::IoError::Data(e)) => return Err(e),
                Err(voxstrata_io::IoError::Contract(why)) => return Err(changed(why)),
            };
            store.field(field).await.map_err(|e| match e {
                voxstrata_io::IoError::Data(e) => e,
                voxstrata_io::IoError::Contract(why) => changed(why),
            })
        }
        SourceSpec::Raster { url, token, raster } => {
            // the raster alone: the window opened the store and checked it
            let http = voxstrata_io::zarr3::store_at(url, token.clone());
            let changed = |why: String| DataError::Metadata(format!("{url}: {why}"));
            let raster =
                match voxstrata_io::geometry::GeometryStore::open_raster(http, raster).await {
                    Ok(raster) => raster,
                    Err(voxstrata_io::IoError::Data(e)) => return Err(e),
                    Err(voxstrata_io::IoError::Contract(why)) => return Err(changed(why)),
                };
            Ok(raster.bricks().map_err(changed)? as Opened)
        }
        // (never asked of a decode worker: the mesh worker makes it)
        SourceSpec::Mesh { var } => Err(DataError::Failed(format!(
            "the volume of {var} is made by the mesh worker of the page that shows it"
        ))),
        // the instance holding the page's store (a native window's host) reads it itself
        SourceSpec::Live { run, field } => crate::live_voxels::field(*run, field, None)
            .await
            .map(|f| Arc::new(f) as Opened),
    }
}

/// Brick `key` of `source`, read and decoded, its guide made with it (here: a decode worker).
pub async fn read_brick(
    source: &Opened,
    key: BrickKey,
) -> Result<voxstrata_render::volume::Brick, voxstrata_data::DataError> {
    source.brick_made(key).await
}

/// Opens the sources a native host reads: the synthetic field, and stores over HTTP.
#[cfg(not(target_arch = "wasm32"))]
pub fn native_opener() -> Opener {
    Box::new(|desc: &SourceDesc| {
        pollster::block_on(open_spec(&desc.spec)).map_err(|e| e.to_string())
    })
}

/// A worker on the window's own thread, over the bridge's bytes: the native stand-in for the
/// web build's render worker (tests).
#[cfg(not(target_arch = "wasm32"))]
pub struct InProcess {
    host: std::rc::Rc<std::cell::RefCell<Host>>,
    inbox: std::cell::RefCell<Vec<FromWorker>>,
    start: std::time::Instant,
}

#[cfg(not(target_arch = "wasm32"))]
impl InProcess {
    /// A host on a device of its own, of the adapter the window's tests draw on
    /// ([`crate::test_adapter`]).
    pub fn new() -> InProcess {
        InProcess::on(crate::test_adapter::gpu())
    }

    /// A host on `gpu` (of tighter limits than its device's, for a test of a refusal).
    pub fn on(gpu: Gpu) -> InProcess {
        InProcess {
            host: std::rc::Rc::new(std::cell::RefCell::new(Host::new(gpu, 4, native_opener()))),
            inbox: std::cell::RefCell::new(Vec::new()),
            start: std::time::Instant::now(),
        }
    }

    /// The device the tests' workers draw on.
    pub fn gpu() -> Gpu {
        crate::test_adapter::gpu()
    }

    /// The host, to look at.
    pub fn host(&self) -> std::rc::Rc<std::cell::RefCell<Host>> {
        self.host.clone()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for InProcess {
    fn default() -> InProcess {
        InProcess::new()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl crate::stage::Link for InProcess {
    fn send(&self, message: &ToWorker) {
        let bytes = crate::bridge::encode(message);
        let message = crate::bridge::decode(&bytes).expect("the bridge's bytes");
        self.host.borrow_mut().handle(message);
    }

    fn receive(&self) -> Vec<FromWorker> {
        // a lost device: the worker comes back on a new one of its own
        if self.host.borrow().device_lost() {
            self.host.borrow_mut().recover(crate::test_adapter::gpu());
        }
        let now = self.start.elapsed().as_secs_f64() * 1000.0;
        let out = self.host.borrow_mut().frame(now, &mut |_, _, _, _| {});
        let mut inbox = std::mem::take(&mut *self.inbox.borrow_mut());
        inbox.extend(out.iter().map(|m| {
            crate::bridge::decode(&crate::bridge::encode(m)).expect("the bridge's bytes")
        }));
        inbox
    }

    fn place(&self, _views: &[crate::stage::Placement]) {}

    fn adapter(&self) -> String {
        match self.host.borrow().ready() {
            FromWorker::Ready { adapter, .. } => adapter,
            _ => String::new(),
        }
    }

    fn atlas_slots(&self) -> u32 {
        match self.host.borrow().ready() {
            FromWorker::Ready { atlas_slots, .. } => atlas_slots,
            _ => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{REST_MS, frame_interval};

    #[test]
    fn a_frame_is_timed_from_the_frame_before_unless_after_a_rest() {
        // frames on consecutive ticks: the time between them
        assert_eq!(frame_interval(Some(1000.0), 1016.7), Some(16.7));
        // frames on alternate ticks (a page slower than the worker asks a frame every other
        // tick): still frames of a moving view, timed from the one before
        assert_eq!(frame_interval(Some(1000.0), 1033.3), Some(33.3));
        // up to the rest
        assert_eq!(
            frame_interval(Some(1000.0), 1000.0 + REST_MS - 1.0),
            Some(REST_MS as f32 - 1.0)
        );
        // the first frame after the view rested 5 s: no time (neither the rest nor its drawing)
        assert_eq!(frame_interval(Some(1000.0), 6016.7), None);
        assert_eq!(frame_interval(Some(1000.0), 1000.0 + REST_MS), None);
        assert_eq!(frame_interval(None, 0.0), None);
    }
}

#[cfg(test)]
mod opening {
    use super::*;

    #[test]
    fn a_decode_worker_whose_store_does_not_answer_says_so_in_plain_words() {
        let spec = SourceSpec::Store {
            url: "http://127.0.0.1:9/run/result.zarr".to_owned(),
            token: None,
            field: "glucose".to_owned(),
        };
        let e = pollster::block_on(open_spec(&spec))
            .err()
            .expect("not opened");
        // as the decode pool says it: the window's toast
        assert!(matches!(e, DataError::Unreachable(_)), "{e:?}");
        let said = crate::said::unread("Some bricks", &e);
        assert_eq!(
            said,
            format!(
                "Some bricks could not be read: {}",
                crate::said::UNREACHABLE
            )
        );
    }
}

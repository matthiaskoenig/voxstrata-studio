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

use voxstrata_data::schedule::{Priority, Request};
use voxstrata_data::volume::BrickSource;
use voxstrata_render::volume::BrickKey;
use voxstrata_render::{Gpu, PickFuture, Renderer, VolumeId};

use crate::bridge::{FrameTime, FromWorker, SourceDesc, SourceSpec, Status, ToWorker, WorkerFrame};
use crate::loader::Loader;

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
    renderer: Renderer,
    loader: Loader,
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
    /// When the last frame ran, drawn or not.
    last_tick_ms: Option<f64>,
    frames_told_ms: f64,
}

impl Host {
    /// A host on `gpu` reading with `workers` threads (natively; the browser's reads go to its
    /// decode workers), opening sources with `opener`.
    pub fn new(gpu: Gpu, workers: usize, opener: Opener) -> Host {
        Host {
            renderer: Renderer::new(&gpu),
            loader: Loader::new(workers),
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
            last_tick_ms: None,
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

    /// The bricks uploaded since it started.
    pub fn uploads(&self) -> u64 {
        self.uploads
    }

    /// Take a message of the window's.
    pub fn handle(&mut self, message: ToWorker) {
        match message {
            ToWorker::Reset => {
                self.renderer = Renderer::new(&self.gpu);
                self.loader = Loader::new(self.workers);
                self.volumes.clear();
                self.frame = None;
                self.picks.clear();
                self.resident_changed = true;
            }
            ToWorker::Volume { id, grid, source } => match (self.opener)(&source) {
                Ok(opened) => {
                    self.renderer.add_volume(&self.gpu, id, grid);
                    self.loader.add_source(id, opened, Some(source));
                    self.volumes.insert(id);
                }
                Err(e) => eprintln!("the render worker could not open a source: {e}"),
            },
            ToWorker::RemoveVolume { id } => {
                self.loader.remove_source(id);
                self.volumes.remove(&id);
            }
            ToWorker::Mesh { id, mesh } => self.renderer.add_mesh(&self.gpu, id, &mesh),
            ToWorker::RemoveMesh { id } => self.renderer.remove_mesh(id),
            ToWorker::Tubes { id, tubes } => {
                self.renderer.add_tubes(&self.gpu, id, &tubes);
            }
            ToWorker::TubeValues { id, values } => {
                self.renderer.set_tube_values(&self.gpu, id, &values);
            }
            ToWorker::RemoveTubes { id } => self.renderer.remove_tubes(id),
            ToWorker::ForgetTime { id, time } => {
                self.renderer.forget_time(id, time);
                self.resident_changed = true;
            }
            ToWorker::RetryFailed => self.loader.retry_failed(),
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
        let mut out = Vec::new();
        self.renderer.collect_feedback(&self.gpu, false);
        for (volume, key, result) in self.loader.poll() {
            // a failure counts towards the brick's retries in the loader's scheduler
            if let Ok(texels) = result {
                self.renderer.upload_brick(&self.gpu, volume, key, &texels);
                self.uploads += 1;
                self.resident_changed = true;
            }
        }
        let mut presented = false;
        if let Some(frame) = &self.frame {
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
            let interval = frame_interval(self.last_frame_ms, self.last_tick_ms, now_ms, cpu_ms);
            self.last_frame_ms = Some(now_ms);
            self.frames.push(FrameTime {
                cpu_ms,
                interval_ms: interval,
            });
        }
        self.last_tick_ms = Some(now_ms);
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
        Status {
            frame: self.frame.as_ref().map_or(0, |f| f.seq),
            settled: self.requests == 0
                && pending == 0
                && self.renderer.settled()
                && self.picks.is_empty(),
            pending: pending as u32,
            failed: self.loader.failed(),
            atlas_used: self.renderer.atlas_used(),
            atlas_slots: self.renderer.atlas_slots(),
            uploads: self.uploads,
            next_due_ms: self
                .loader
                .next_due()
                .map(|d| d.as_millis().min(u128::from(u32::MAX)) as u32),
            report: if self.renderer.settled() {
                String::new()
            } else {
                self.renderer.settle_report()
            },
            resident: None,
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

/// The time a drawn frame took, ms: since the frame before where that one was drawn on the
/// tick before (the view moves); otherwise (the first frame after a rest) what drawing it cost,
/// as a window's frame after a rest counts no time for the rest.
fn frame_interval(
    last_frame_ms: Option<f64>,
    last_tick_ms: Option<f64>,
    now_ms: f64,
    cpu_ms: f32,
) -> f32 {
    match (last_frame_ms, last_tick_ms) {
        (Some(frame), Some(tick)) if frame == tick => (now_ms - frame) as f32,
        _ => cpu_ms,
    }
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

    fn finest_level(&self, time: u32) -> u8 {
        self.0.finest.get(time as usize).copied().unwrap_or(0)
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

/// A source opened where its spec says.
pub type Opened = Arc<dyn BrickSource>;

/// Open the source `spec` names: the synthetic field, or a store's field over HTTP.
pub async fn open_spec(spec: &SourceSpec) -> Result<Opened, String> {
    match spec {
        SourceSpec::Synthetic {
            edge,
            levels,
            times,
        } => Ok(Arc::new(voxstrata_data::volume::Synthetic::new(
            *edge, *levels, *times,
        )) as Opened),
        SourceSpec::Store { url, token, field } => {
            crate::Dataset::open_url(url, token.clone(), Some(field.clone()))
                .await
                .map(|d| d.source)
        }
    }
}

/// Brick `key` of `source`, read and decoded.
pub async fn read_brick(source: &Opened, key: BrickKey) -> Result<Vec<f32>, String> {
    source.brick_async(key).await.map_err(|e| e.to_string())
}

/// Opens the sources a native host reads: the synthetic field, and stores over HTTP.
#[cfg(not(target_arch = "wasm32"))]
pub fn native_opener() -> Opener {
    Box::new(|desc: &SourceDesc| pollster::block_on(open_spec(&desc.spec)))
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
    /// A host on a device of its own.
    pub fn new() -> InProcess {
        let gpu = pollster::block_on(Gpu::headless()).expect("a device for the worker");
        InProcess {
            host: std::rc::Rc::new(std::cell::RefCell::new(Host::new(gpu, 4, native_opener()))),
            inbox: std::cell::RefCell::new(Vec::new()),
            start: std::time::Instant::now(),
        }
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
    use super::frame_interval;

    #[test]
    fn a_frame_after_a_rest_counts_its_own_time_not_the_rest() {
        // frames on consecutive ticks: the time between them
        assert_eq!(
            frame_interval(Some(1000.0), Some(1000.0), 1016.7, 2.0),
            16.7
        );
        // the first frame after the view rested 5 s: what it cost, not the rest
        assert_eq!(frame_interval(Some(1000.0), Some(6000.0), 6016.7, 2.0), 2.0);
        assert_eq!(frame_interval(None, None, 0.0, 3.0), 3.0);
    }
}

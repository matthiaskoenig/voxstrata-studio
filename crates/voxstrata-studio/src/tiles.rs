//! Reads the tiles of the slides shown off the window's thread, in the order of one
//! [`Scheduler`] for all of them (a source per slide, by its id): each frame's wishes (the tiles
//! the views show and do not hold, nearest the views' centres first) replace the last's, a hung
//! read ends with the store's timeout and a failed one is asked for again later, then fails for
//! good until it is asked for again ([`TileLoader::retry_failed`]). Natively threads of their own
//! read and decode them; in the browser the page's decode workers do ([`set_tile_reader`]),
//! [`TILES_IN_FLIGHT`] at once. Finished tiles wait for the next frame, which takes at most
//! [`TILE_UPLOADS_PER_FRAME`] of them (the rest the frames after, due at once).

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use voxstrata_data::schedule::{Priority, Request, Scheduler};
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_io::slide::Slide;
use voxstrata_render::volume::BrickKey;
use voxstrata_render::{Rgba8Tile, SlideId, TileKey};

use crate::bridge::SlideSpec;
use crate::loader::READ_TIMEOUT;

/// The tiles read at once: a slide's chunks are large, each a request of its own.
pub const TILES_IN_FLIGHT: usize = 6;

/// The tiles a frame takes at most: each is put on the GPU (4 MiB a tile of 1024), and a burst
/// of them in one frame would stall it.
pub const TILE_UPLOADS_PER_FRAME: usize = 2;

/// A tile of a slide that arrived, or why it did not.
pub type FetchedTile = (SlideId, TileKey, Result<Rgba8Tile, String>);

/// The scheduler's key of a tile (its level and place).
fn brick_of(key: TileKey) -> BrickKey {
    BrickKey {
        time: 0,
        level: key.level,
        brick: [key.tile[0], key.tile[1], 0],
    }
}

/// The tile of a scheduler's key.
fn tile_of(key: BrickKey) -> TileKey {
    TileKey {
        level: key.level,
        tile: [key.brick[0], key.brick[1]],
    }
}

/// Reads tile `key` of the slide `spec` names elsewhere: in a decode worker.
pub type TileReadFn =
    fn(
        &SlideSpec,
        TileKey,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Rgba8Tile, DataError>>>>;

#[cfg(target_arch = "wasm32")]
thread_local! {
    static TILE_READER: std::cell::Cell<Option<TileReadFn>> = const { std::cell::Cell::new(None) };
}

/// Read the slides' tiles through `read` (the page's decode workers) rather than on this
/// thread.
pub fn set_tile_reader(read: TileReadFn) {
    #[cfg(target_arch = "wasm32")]
    TILE_READER.with(|r| r.set(Some(read)));
    #[cfg(not(target_arch = "wasm32"))]
    let _ = read;
}

/// Read the slides' tiles on this thread again (the decode workers were let go): a page's
/// instance used again by another element starts as a new one does.
pub fn unset_tile_reader() {
    #[cfg(target_arch = "wasm32")]
    TILE_READER.with(|r| r.set(None));
}

/// What the tiles of a slide are read from.
pub trait TileSource: Send + Sync {
    /// The tile `key`.
    fn tile(&self, key: TileKey) -> BoxFuture<'_, Result<Rgba8Tile, DataError>>;
}

impl TileSource for Slide {
    fn tile(&self, key: TileKey) -> BoxFuture<'_, Result<Rgba8Tile, DataError>> {
        Box::pin(async move {
            let tile = Slide::tile(self, key.level, key.tile).await;
            tile.map_err(read_error)
        })
    }
}

/// A slide read: the slide itself (where it was opened here) and where another reader opens it.
#[derive(Clone)]
struct Source {
    slide: Option<Arc<dyn TileSource>>,
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    spec: Option<SlideSpec>,
}

struct Shared {
    scheduler: Scheduler,
    slides: HashMap<SlideId, Source>,
    closed: bool,
}

/// The tile reader of the slides shown.
pub struct TileLoader {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    results: Receiver<FetchedTile>,
    /// The tiles arrived and not yet taken by a frame.
    arrived: Mutex<VecDeque<FetchedTile>>,
    frame: u64,
    #[cfg(target_arch = "wasm32")]
    sender: Sender<FetchedTile>,
}

/// Report the end of the read of `key` of `slide` to the scheduler; the result for the frame.
fn finish(
    shared: &(Mutex<Shared>, Condvar),
    slide: SlideId,
    key: TileKey,
    result: Result<Rgba8Tile, DataError>,
) -> FetchedTile {
    let (lock, ready) = shared;
    let mut s = lock.lock().expect("the tile scheduler");
    let fetched = match result {
        Ok(tile) => {
            s.scheduler.done(slide, brick_of(key), Ok(()));
            (slide, key, Ok(tile))
        }
        Err(e) => {
            let message = e.to_string();
            s.scheduler.done(slide, brick_of(key), Err(e));
            (slide, key, Err(message))
        }
    };
    ready.notify_one();
    fetched
}

/// A slide's read failure as the scheduler keeps it.
pub(crate) fn read_error(e: voxstrata_io::IoError) -> DataError {
    match e {
        voxstrata_io::IoError::Data(e) => e,
        voxstrata_io::IoError::Contract(why) => DataError::Failed(why),
    }
}

/// Why a tile read could not be put on the GPU: it is not of the size the slide's pyramid gives
/// it (a reader's fault).
pub fn malformed() -> DataError {
    DataError::Failed("a tile read is not of the size the slide's levels give it".into())
}

impl Default for TileLoader {
    fn default() -> TileLoader {
        TileLoader::new()
    }
}

impl TileLoader {
    /// A tile loader of no slide yet: natively [`TILES_IN_FLIGHT`] threads of its own.
    pub fn new() -> TileLoader {
        let scheduler = Scheduler::with_slots(TILES_IN_FLIGHT, READ_TIMEOUT);
        let shared = Arc::new((
            Mutex::new(Shared {
                scheduler,
                slides: HashMap::new(),
                closed: false,
            }),
            Condvar::new(),
        ));
        let (sender, results) = channel::<FetchedTile>();
        #[cfg(not(target_arch = "wasm32"))]
        for i in 0..TILES_IN_FLIGHT {
            let shared = shared.clone();
            let sender: Sender<FetchedTile> = sender.clone();
            std::thread::Builder::new()
                .name(format!("slide-tile-{i}"))
                .spawn(move || read_tiles(&shared, &sender))
                .expect("a tile thread");
        }
        TileLoader {
            shared,
            results,
            arrived: Mutex::new(VecDeque::new()),
            frame: 0,
            #[cfg(target_arch = "wasm32")]
            sender,
        }
    }

    /// Read the tiles of slide `id`: `slide` where it is open here, `spec` where another reader
    /// opens it (the browser's decode workers).
    pub fn add_slide(
        &self,
        id: SlideId,
        slide: Option<Arc<dyn TileSource>>,
        spec: Option<SlideSpec>,
    ) {
        let mut s = self.shared.0.lock().expect("the tile scheduler");
        s.scheduler.forget(id);
        s.slides.insert(id, Source { slide, spec });
    }

    /// Read no more of slide `id`.
    pub fn remove_slide(&self, id: SlideId) {
        let mut s = self.shared.0.lock().expect("the tile scheduler");
        s.slides.remove(&id);
        s.scheduler.forget(id);
        drop(s);
        self.arrived
            .lock()
            .expect("the tiles arrived")
            .retain(|(slide, _, _)| *slide != id);
    }

    /// The tiles wished for this frame, most needed first, replacing the last frame's.
    pub fn request(&mut self, tiles: &[(SlideId, TileKey)]) {
        self.frame += 1;
        let requests = tiles
            .iter()
            .map(|&(slide, key)| Request {
                key: brick_of(key),
                source: slide,
                priority: Priority::Visible,
            })
            .collect();
        let (lock, ready) = &*self.shared;
        lock.lock()
            .expect("the tile scheduler")
            .scheduler
            .submit(self.frame, requests);
        ready.notify_all();
    }

    /// The tiles wished for and not arrived.
    pub fn pending(&self) -> usize {
        let waiting = self.arrived.lock().expect("the tiles arrived").len();
        self.shared
            .0
            .lock()
            .expect("the tile scheduler")
            .scheduler
            .pending()
            + waiting
    }

    /// The tiles that failed for good, of which slide, with why.
    pub fn failed(&self) -> Vec<(SlideId, TileKey, DataError)> {
        self.shared
            .0
            .lock()
            .expect("the tile scheduler")
            .scheduler
            .failed()
            .into_iter()
            .map(|(s, k, e)| (s, tile_of(k), e))
            .collect()
    }

    /// Tile `key` of slide `id`, read, could not be put on the GPU (it is not of the size the
    /// slide's pyramid gives it): it failed for good, for `why`, and is not read again (until
    /// [`TileLoader::retry_failed`]).
    pub fn refuse(&self, id: SlideId, key: TileKey, why: DataError) {
        self.shared
            .0
            .lock()
            .expect("the tile scheduler")
            .scheduler
            .refuse(id, brick_of(key), why);
    }

    /// Ask for the tiles that failed for good again.
    pub fn retry_failed(&self) {
        let (lock, ready) = &*self.shared;
        lock.lock()
            .expect("the tile scheduler")
            .scheduler
            .retry_failed();
        ready.notify_all();
    }

    /// How long until a retry or a timeout is due.
    pub fn next_due(&self) -> Option<Duration> {
        if !self.arrived.lock().expect("the tiles arrived").is_empty() {
            // tiles wait for a frame: the next one at once
            return Some(Duration::ZERO);
        }
        self.shared
            .0
            .lock()
            .expect("the tile scheduler")
            .scheduler
            .next_due()
    }

    /// The tiles which arrived for this frame: at most [`TILE_UPLOADS_PER_FRAME`], the first
    /// to arrive first (and, in the browser, the next reads started).
    pub fn poll(&self) -> Vec<FetchedTile> {
        #[cfg(target_arch = "wasm32")]
        {
            let reader = TILE_READER.with(std::cell::Cell::get);
            let taken: Vec<(Request, Option<Source>)> = {
                let mut s = self.shared.0.lock().expect("the tile scheduler");
                let next: Vec<Request> = std::iter::from_fn(|| s.scheduler.next()).collect();
                next.into_iter()
                    .map(|r| {
                        let source = s.slides.get(&r.source).cloned();
                        (r, source)
                    })
                    .collect()
            };
            for (request, source) in taken {
                let (shared, sender) = (self.shared.clone(), self.sender.clone());
                let key = tile_of(request.key);
                wasm_bindgen_futures::spawn_local(async move {
                    let result = match (reader, source) {
                        (
                            Some(read),
                            Some(Source {
                                spec: Some(spec), ..
                            }),
                        ) => read(&spec, key).await,
                        (
                            _,
                            Some(Source {
                                slide: Some(slide), ..
                            }),
                        ) => slide.tile(key).await,
                        (_, Some(_)) => Err(DataError::Failed(
                            "this page has no reader of the slide's tiles; reload the page".into(),
                        )),
                        (_, None) => Err(DataError::Metadata("the slide was closed".into())),
                    };
                    let _ = sender.send(finish(&shared, request.source, key, result));
                });
            }
        }
        self.gather();
        let mut arrived = self.arrived.lock().expect("the tiles arrived");
        let n = arrived.len().min(TILE_UPLOADS_PER_FRAME);
        arrived.drain(..n).collect()
    }

    /// The tiles read (or failed) and not yet taken by a frame ([`TileLoader::poll`]).
    pub fn ready(&self) -> usize {
        self.gather();
        self.arrived.lock().expect("the tiles arrived").len()
    }

    /// The tiles the readers finished, to the backlog the frames take them from.
    fn gather(&self) {
        let fetched: Vec<FetchedTile> = self.results.try_iter().collect();
        if !fetched.is_empty() {
            let mut s = self.shared.0.lock().expect("the tile scheduler");
            for (slide, key, _) in &fetched {
                s.scheduler.delivered(*slide, brick_of(*key));
            }
        }
        self.arrived
            .lock()
            .expect("the tiles arrived")
            .extend(fetched);
    }
}

/// A tile thread: read the scheduler's next tile, until the loader is dropped.
#[cfg(not(target_arch = "wasm32"))]
fn read_tiles(shared: &Arc<(Mutex<Shared>, Condvar)>, sender: &Sender<FetchedTile>) {
    loop {
        let (request, slide) = {
            let (lock, ready) = &**shared;
            let mut s = lock.lock().expect("the tile scheduler");
            loop {
                if s.closed {
                    return;
                }
                if let Some(r) = s.scheduler.next() {
                    match s.slides.get(&r.source).and_then(|src| src.slide.clone()) {
                        Some(slide) => break (r, slide),
                        // a slide closed since it was asked for
                        None => {
                            s.scheduler.done(
                                r.source,
                                r.key,
                                Err(DataError::Metadata("the slide was closed".into())),
                            );
                            continue;
                        }
                    }
                }
                let wait = s
                    .scheduler
                    .next_due()
                    .unwrap_or(Duration::from_millis(250))
                    .clamp(Duration::from_millis(1), Duration::from_millis(250));
                s = ready.wait_timeout(s, wait).expect("the tile scheduler").0;
            }
        };
        let key = tile_of(request.key);
        let result = pollster::block_on(slide.tile(key));
        if sender
            .send(finish(shared, request.source, key, result))
            .is_err()
        {
            return;
        }
    }
}

impl Drop for TileLoader {
    fn drop(&mut self) {
        self.shared.0.lock().expect("the tile scheduler").closed = true;
        self.shared.1.notify_all();
    }
}

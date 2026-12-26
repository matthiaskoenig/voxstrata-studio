//! A mesh store held by another thread than the window's: in the browser, the page's mesh
//! worker. The worker opens the store, holds its mesh and its copy for the kernels and makes
//! the pieces the panels want ([`MeshServer`]); the window knows the store by what the worker
//! tells of it ([`RemoteMesh`], a [`MeshSource`] without the mesh) and asks it for each piece
//! ([`RemoteMesh::make`]). The messages cross as the bridge's bytes ([`ToMesh`], [`FromMesh`]).
//!
//! Where the worker has a device its kernels run on it; where the device is lost the worker
//! makes another (and the copy's buffers on it) and makes the piece again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use voxstrata_data::Credential;

use serde::{Deserialize, Serialize};
use voxstrata_data::mesh::{FemMesh, MeshSource, MeshSummary, MeshVar};
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_doc::present::{MeshKept, MeshMade, MeshWant, PointsRead, PointsWant};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::result5::Totals;
use voxstrata_pipeline::mesh::{MeshInput, MeshMaker};
use voxstrata_render::Gpu;
use voxstrata_render::volume::{Brick, BrickKey, VolumeGrid};

use crate::bridge::{decode, encode};
use crate::mesh_bricks::MeshVolumes;

/// The answer of the mesh worker ([`FromMesh`], its bytes), or why there is none.
pub type Answered = BoxFuture<'static, Result<Vec<u8>, String>>;

/// Sends a message of the window's ([`ToMesh`], its bytes) to the mesh worker.
pub type AskFn = fn(Vec<u8>) -> Answered;

/// A new device for the kernels, once made; none where there is no device to be had.
pub type NewGpu = BoxFuture<'static, Option<Gpu>>;

#[cfg(target_arch = "wasm32")]
thread_local! {
    static LINK: std::cell::Cell<Option<AskFn>> = const { std::cell::Cell::new(None) };
}

/// Hold the mesh stores the window opens in the mesh worker `ask` reaches (the page's), not on
/// this thread.
#[cfg(target_arch = "wasm32")]
pub fn set_mesh_link(ask: AskFn) {
    LINK.with(|l| l.set(Some(ask)));
}

/// The mesh worker's link, where the page started one.
#[cfg(target_arch = "wasm32")]
pub(crate) fn mesh_link() -> Option<AskFn> {
    LINK.with(std::cell::Cell::get)
}

thread_local! {
    static LIVE: std::cell::RefCell<
        std::collections::BTreeMap<u32, voxstrata_io::zarr3::MemoryStore>,
    > = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// Have the mesh worker read the store `store` of the page's run `run` through the page,
/// beside the other runs' ([`ToMesh::OpenLive`]), until it is released ([`release_live`]).
pub fn set_live_store(run: u32, store: voxstrata_io::zarr3::MemoryStore) {
    LIVE.with(|l| l.borrow_mut().insert(run, store));
}

/// The store of the page's run `run`, while the mesh worker may read it.
pub fn live_store(run: u32) -> Option<voxstrata_io::zarr3::MemoryStore> {
    LIVE.with(|l| l.borrow().get(&run).cloned())
}

/// Let the mesh worker's reads of run `run`'s store go ([`crate::live_voxels::release`]).
pub fn release_live(run: u32) {
    LIVE.with(|l| l.borrow_mut().remove(&run));
}

/// The runs whose stores the mesh worker may read.
pub fn live_runs() -> Vec<u32> {
    LIVE.with(|l| l.borrow().keys().copied().collect())
}

/// What of a key the mesh worker reads from the page's run's store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LiveRange {
    /// All its bytes.
    All,
    /// `len` bytes from `start`.
    At {
        /// The first byte.
        start: u64,
        /// How many.
        len: u64,
    },
    /// The last `n` bytes.
    Suffix(u64),
    /// When it was set.
    Modified,
}

/// A read of the mesh worker's of a key of the page's run's store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveAsk {
    /// The page's run.
    pub run: u32,
    /// The key.
    pub key: String,
    /// What of it.
    pub range: LiveRange,
}

/// The page's answer to a [`LiveAsk`].
#[derive(Clone, Debug, PartialEq)]
pub enum LiveRead {
    /// Its bytes.
    Bytes(Vec<u8>),
    /// When it was set, s since 1970-01-01 UTC.
    At(f64),
    /// The store has no such key.
    Missing,
    /// Why it could not be read.
    Failed(String),
}

/// Answer `ask` from the page's run's store ([`set_live_store`]).
pub fn answer_live(ask: &LiveAsk) -> LiveRead {
    use voxstrata_io::zarr3::ByteRange;
    let Some(store) = live_store(ask.run) else {
        return LiveRead::Failed("the run's store is gone: run it again".to_owned());
    };
    let range = match ask.range {
        LiveRange::Modified => {
            return store
                .set_at(&ask.key)
                .map_or(LiveRead::Missing, LiveRead::At);
        }
        LiveRange::All => ByteRange::All,
        LiveRange::At { start, len } => ByteRange::At { start, len },
        LiveRange::Suffix(n) => ByteRange::Suffix(n),
    };
    match store.read(&ask.key, range) {
        Ok(Some(bytes)) => LiveRead::Bytes(bytes),
        Ok(None) => LiveRead::Missing,
        Err(e) => LiveRead::Failed(e.to_string()),
    }
}

/// The page's answer to a [`LiveAsk`], once there.
pub type LiveReading = BoxFuture<'static, LiveRead>;

/// Sends a read of the mesh worker's to the page ([`answer_live`] there); its answer.
pub type ReadFn = fn(LiveAsk) -> LiveReading;

/// The page's run's store `run`, as the mesh worker reads it: each key asked of the page.
pub struct PageStore {
    run: u32,
    read: ReadFn,
}

impl PageStore {
    /// The store of the page's run `run`, each key read through `read`.
    pub fn new(run: u32, read: ReadFn) -> PageStore {
        PageStore { run, read }
    }

    async fn ask(&self, key: &str, range: LiveRange) -> Result<LiveRead, DataError> {
        let read = (self.read)(LiveAsk {
            run: self.run,
            key: key.to_owned(),
            range,
        })
        .await;
        match read {
            LiveRead::Failed(message) => Err(DataError::Store {
                what: key.to_owned(),
                message,
            }),
            read => Ok(read),
        }
    }
}

impl voxstrata_io::zarr3::Store for PageStore {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: voxstrata_io::zarr3::ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        use voxstrata_io::zarr3::ByteRange;
        let range = match range {
            ByteRange::All => LiveRange::All,
            ByteRange::At { start, len } => LiveRange::At { start, len },
            ByteRange::Suffix(n) => LiveRange::Suffix(n),
        };
        Box::pin(async move {
            Ok(match self.ask(key, range).await? {
                LiveRead::Bytes(bytes) => Some(bytes),
                _ => None,
            })
        })
    }

    fn modified<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<f64>, DataError>> {
        Box::pin(async move {
            Ok(match self.ask(key, LiveRange::Modified).await? {
                LiveRead::At(at) => Some(at),
                _ => None,
            })
        })
    }
}

/// Makes a device for the kernels.
pub type GpuFn = fn() -> NewGpu;

/// What the window asks the mesh worker.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ToMesh {
    /// Open the result/4 store at `url`, read with `token`.
    Open {
        /// Where the store is.
        url: String,
        /// The bearer token of `voxstrata serve`.
        token: Option<Credential>,
    },
    /// Open the store of the page's run `run`, which the page holds as it is written: the
    /// worker reads its keys from the page ([`live_store`]).
    OpenLive {
        /// The page's run.
        run: u32,
    },
    /// Make a piece.
    Make(MeshWant),
    /// Read again what the store has written.
    Refresh,
    /// Lose the device of the kernels, as the browser does (for the page's tests).
    LoseDevice,
    /// Resample a brick of the volume of a variable ([`voxstrata_doc::present::make_brick`]).
    Brick {
        /// The variable's key.
        var: String,
        /// The grid of the volume.
        grid: VolumeGrid,
        /// The brick.
        key: BrickKey,
    },
    /// Read what the store holds at points ([`voxstrata_doc::present::read_points`]): the
    /// probe's point, the pinned points' courses.
    Points(PointsWant),
    /// Tell the store's vessel trees.
    Vessels,
    /// Read the store's totals as written so far.
    Totals,
    /// Read the information of the store's run.
    Run,
    /// Tell when the store wrote its last output.
    WrittenAt,
    /// Read a brick of a field of the voxel store of the page's run, asking the page for its
    /// keys ([`crate::live_voxels`]).
    LiveBrick {
        /// The page's run.
        run: u32,
        /// The field.
        field: String,
        /// The brick.
        key: BrickKey,
    },
    /// Close what the worker opened of the store of the page's run `run`: its owner let it go
    /// ([`crate::live_voxels::release`]).
    CloseLive {
        /// The page's run.
        run: u32,
    },
    /// Check a study of the builder's: the JSON text of a
    /// [`CheckAsk`](crate::builder::checks::CheckAsk) (postcard cannot read a JSON value back).
    Check(Vec<u8>),
    /// Read a `mesh.json` that is supplied for the scene of a study of the builder's, and make it
    /// ready to be drawn ([`crate::builder::supplied`]).
    Supplied {
        /// Its bytes.
        #[serde(with = "crate::bridge::whole")]
        bytes: Arc<[u8]>,
        /// The scene, as JSON.
        #[serde(with = "crate::bridge::whole")]
        of: Arc<[u8]>,
    },
}

impl ToMesh {
    /// Whether `bytes` (a message's) are a [`ToMesh::Open`] or a [`ToMesh::OpenLive`], told by
    /// the variant's tag alone (postcard writes it first): a piece's message need not be decoded
    /// to tell.
    pub fn is_open(bytes: &[u8]) -> bool {
        matches!(bytes.first(), Some(0 | 1))
    }

    /// Whether `bytes` (a message's) are a [`ToMesh::CloseLive`]: where no worker runs, there is
    /// nothing to close, and none is started for it (answered [`FromMesh::Done`] at once).
    pub fn is_idle_close(bytes: &[u8]) -> bool {
        matches!(
            crate::bridge::decode::<ToMesh>(bytes),
            Ok(ToMesh::CloseLive { .. })
        )
    }
}

/// How long the page waits for the mesh worker's answer to a message, since it was sent or the
/// worker last said it was alive (later of the two), before it takes the worker for stopped:
/// hung, or stopped by a fault which never reached the page. A worker busy for longer says it
/// is alive every [`ALIVE_EVERY_MS`] while it has messages to answer.
pub const ANSWER_DEADLINE_MS: f64 = 60_000.0;

/// How many deadlines ([`ANSWER_DEADLINE_MS`]) the page waits for the answer to a message at
/// most, since it was last sent, even while the worker says it is alive: then it sends the
/// message again, and past it again the message fails ([`Unanswered::capped`]). A worker alive
/// whose answer never comes (lost, or a task which never ends) is not waited for forever.
pub const ANSWER_CAP: f64 = 10.0;

/// How often the mesh worker says it is alive while it has messages to answer, ms.
pub const ALIVE_EVERY_MS: i32 = 1000;

/// How often a message is sent (to the worker, then to the workers started again after it
/// stopped) before it fails.
pub const SENDS: u32 = 2;

/// How the page found the mesh worker stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// An error ended it (the browser's words go to the console).
    Ended,
    /// It neither answered nor said it was alive in time.
    Silent,
}

impl Stopped {
    /// Why a message failed whose workers, each of the [`SENDS`] it was sent to, stopped this
    /// way: what happened, and what to do.
    pub fn failed_why(self) -> String {
        let what = match self {
            Stopped::Ended => "the mesh worker stopped while it worked on this",
            Stopped::Silent => "the mesh worker stopped answering",
        };
        format!("{what}, asked twice; reload the page to start it again")
    }
}

/// Why a message failed whose worker stopped and no other could be started to ask it again:
/// what happened, and what to do.
pub const NOT_STARTED: &str = "the mesh worker stopped and another could not be started to ask \
     again; reload the page to try again";

/// Why a message failed whose worker stopped, where the worker started in its place did not
/// take the message: what happened, and what to do.
pub const NOT_TAKEN: &str = "the mesh worker stopped, and the one started in its place did not \
     take this to work on it again; reload the page to try again";

/// The messages which fail as a worker is started in place of one which stopped: by what
/// happened to each.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spawned {
    /// Asked [`SENDS`] times, of workers which stopped ([`Restart::failed`]).
    pub asked_out: Vec<u32>,
    /// Not asked again: no worker could be started.
    pub not_started: Vec<u32>,
    /// Not asked again: the worker started did not take the message.
    pub not_taken: Vec<u32>,
}

impl Spawned {
    /// Each message which failed with why, where the worker before stopped as `how`: what
    /// happened to that message, and what to do. The store's opening (id 0) is not among them:
    /// nothing waits for its answer.
    pub fn failed(&self, how: Stopped) -> Vec<(u32, String)> {
        let asked_out = self.asked_out.iter().map(|id| (*id, how.failed_why()));
        let not_started = self
            .not_started
            .iter()
            .map(|id| (*id, NOT_STARTED.to_owned()));
        let not_taken = self.not_taken.iter().map(|id| (*id, NOT_TAKEN.to_owned()));
        asked_out
            .chain(not_started)
            .chain(not_taken)
            .filter(|(id, _)| *id != 0)
            .collect()
    }
}

/// A message sent to the mesh worker and not answered.
#[derive(Clone, Debug)]
struct Sent {
    bytes: Vec<u8>,
    /// When it was last sent, ms.
    at: f64,
    /// How often it was sent.
    sends: u32,
}

/// What a worker started again is sent, and the messages which fail.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Restart {
    /// The messages to post, by id, in order: the store's opening first (id 0: its answer is
    /// not waited for), then each message not answered.
    pub post: Vec<(u32, Vec<u8>)>,
    /// The messages which fail: sent [`SENDS`] times.
    pub failed: Vec<u32>,
}

/// The messages waiting past the cap ([`ANSWER_CAP`]) though the worker is alive.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capped {
    /// The messages to post again to the worker running, by id.
    pub again: Vec<(u32, Vec<u8>)>,
    /// The messages which fail: sent [`SENDS`] times.
    pub failed: Vec<u32>,
}

/// The page's book of the messages it sent the mesh worker: those not answered, and the store's
/// opening, which every worker started is given first ([`Unanswered::restart`]). A worker which
/// stopped, or neither answered a message nor said it was alive in time
/// ([`Unanswered::overdue`]), is started again and sent each message again.
#[derive(Clone, Debug)]
pub struct Unanswered {
    open: Option<Vec<u8>>,
    sent: std::collections::BTreeMap<u32, Sent>,
    next: u32,
    deadline_ms: f64,
    /// The cap set for a test, ms (none: [`ANSWER_CAP`] deadlines).
    cap_ms: Option<f64>,
    /// When the worker last said it was alive (or was started), ms.
    life: f64,
    /// Since when the render worker has waited for the worker's answers over its port, ms
    /// (none: it waits for none).
    port: Option<f64>,
}

impl Default for Unanswered {
    fn default() -> Unanswered {
        Unanswered::new(ANSWER_DEADLINE_MS)
    }
}

impl Unanswered {
    /// Nothing sent; a message is overdue after `deadline_ms`.
    pub fn new(deadline_ms: f64) -> Unanswered {
        Unanswered {
            open: None,
            sent: std::collections::BTreeMap::new(),
            next: 1,
            deadline_ms,
            cap_ms: None,
            life: f64::NEG_INFINITY,
            port: None,
        }
    }

    /// Wait `deadline_ms` for an answer from now on (for the page's tests).
    pub fn set_deadline(&mut self, deadline_ms: f64) {
        self.deadline_ms = deadline_ms;
    }

    /// Note `bytes` (a [`ToMesh`]'s) sent at `now` (ms): the message's id (never 0).
    pub fn send(&mut self, bytes: Vec<u8>, now: f64) -> u32 {
        if ToMesh::is_open(&bytes) {
            self.open = Some(bytes.clone());
        }
        let id = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        self.sent.insert(
            id,
            Sent {
                bytes,
                at: now,
                sends: 1,
            },
        );
        id
    }

    /// Message `id` was answered: whether it was waited for.
    pub fn answered(&mut self, id: u32) -> bool {
        self.sent.remove(&id).is_some()
    }

    /// The worker said at `now` that it is alive (or answered): busy, not hung.
    pub fn alive(&mut self, now: f64) {
        self.life = self.life.max(now);
    }

    /// Whether a message waits past the deadline at `now` (the page's, or the render worker's
    /// over its port), counted from its sending or the worker's last sign of life (the later):
    /// the worker is taken for stopped.
    pub fn overdue(&self, now: f64) -> bool {
        let late = |at: f64| now - at.max(self.life) > self.deadline_ms;
        self.sent.values().any(|s| late(s.at)) || self.port.is_some_and(late)
    }

    /// The messages waiting at `now` (ms) past the cap ([`ANSWER_CAP`] deadlines since they
    /// were last sent), whether or not the worker says it is alive: those sent fewer than
    /// [`SENDS`] times are sent again (from now), the others fail and are forgotten.
    pub fn capped(&mut self, now: f64) -> Capped {
        let cap = self.cap_ms();
        let mut capped = Capped::default();
        let late: Vec<u32> = self
            .sent
            .iter()
            .filter(|(_, s)| now - s.at > cap)
            .map(|(id, _)| *id)
            .collect();
        for id in late {
            let Some(s) = self.sent.get_mut(&id) else {
                continue;
            };
            if s.sends < SENDS {
                s.at = now;
                s.sends += 1;
                capped.again.push((id, s.bytes.clone()));
            } else {
                self.sent.remove(&id);
                capped.failed.push(id);
            }
        }
        capped
    }

    /// How long a message is waited for at most since it was last sent, ms: [`ANSWER_CAP`]
    /// deadlines, or the cap set ([`Unanswered::set_cap`]).
    pub fn cap_ms(&self) -> f64 {
        self.cap_ms.unwrap_or(ANSWER_CAP * self.deadline_ms)
    }

    /// Wait `cap_ms` at most for an answer since a message was last sent, rather than
    /// [`ANSWER_CAP`] deadlines (for the page's tests: a cap reached in seconds); none:
    /// [`ANSWER_CAP`] deadlines again.
    pub fn set_cap(&mut self, cap_ms: Option<f64>) {
        self.cap_ms = cap_ms;
    }

    /// Why a message past the cap failed ([`Unanswered::capped`]): what happened, and what to
    /// do.
    pub fn capped_why(&self) -> String {
        let cap_ms = self.cap_ms();
        let waited = if cap_ms >= 60_000.0 {
            format!("{:.0} min", cap_ms / 60_000.0)
        } else {
            format!("{:.0} s", cap_ms / 1000.0)
        };
        format!(
            "the mesh worker is running but did not answer in {waited}, asked twice; reload the \
             page to start it again"
        )
    }

    /// Whether messages wait for an answer.
    pub fn waiting(&self) -> bool {
        !self.sent.is_empty()
    }

    /// The render worker has waited since `since` (ms; none: it waits for nothing) for the
    /// worker's answers over its port, which the page does not see: a worker silent to it is
    /// taken for stopped as one silent to the page.
    pub fn port_waiting(&mut self, since: Option<f64>) {
        self.port = since;
    }

    /// Whether the render worker waits for an answer over its port.
    pub fn port_waits(&self) -> bool {
        self.port.is_some()
    }

    /// A worker is started at `now` (after one stopped, or for the first message after one
    /// stopped while it waited for nothing): what it is sent (the store's opening first where
    /// one was sent and it is not among the messages sent again), and the messages which fail.
    pub fn restart(&mut self, now: f64) -> Restart {
        self.life = now;
        // the render worker's asks fail with its port, and are asked anew
        self.port = None;
        let mut restart = Restart::default();
        let (again, failed): (Vec<_>, Vec<_>) = std::mem::take(&mut self.sent)
            .into_iter()
            .partition(|(_, s)| s.sends < SENDS);
        restart.failed = failed.into_iter().map(|(id, _)| id).collect();
        let open_again = again.iter().any(|(_, s)| ToMesh::is_open(&s.bytes));
        if let Some(open) = self.open.clone().filter(|_| !open_again) {
            restart.post.push((0, open));
        }
        for (id, mut s) in again {
            s.at = now;
            s.sends += 1;
            restart.post.push((id, s.bytes.clone()));
            self.sent.insert(id, s);
        }
        restart
    }
}
/// What the mesh worker answers.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum FromMesh {
    /// The store opened: what the window knows of it.
    Opened(Result<MeshState, String>),
    /// A piece made, or why it could not be, and the extents of its variable as they are now
    /// (a variable's are known once its values were read).
    Made {
        /// The piece.
        made: Result<MeshMade, String>,
        /// The extents of its variable.
        extents: Option<(String, Extents)>,
    },
    /// The store read again: whether it has more times, what the window knows of it now.
    Refreshed(Result<(bool, MeshState), DataError>),
    /// Done.
    Done,
    /// A brick of a volume resampled, with its guide made in the worker, or why it could not
    /// be.
    Brick(Result<Brick, DataError>),
    /// What the store holds at points, or why it could not be read.
    Points(Result<PointsRead, String>),
    /// The store's vessel trees (none: it has none).
    Vessels(Option<VesselPieces>),
    /// The store's totals (none: it has none), or why they could not be read.
    Totals(Result<Option<Totals>, String>),
    /// The information of the store's run as JSON text (none: it has none), or why it could
    /// not be read.
    Run(Result<Option<String>, String>),
    /// When the store wrote its last output, s since 1970-01-01 UTC (none: it does not tell),
    /// or why it could not be read.
    WrittenAt(Result<Option<f64>, String>),
    /// What a check found: the JSON text of a
    /// [`CheckSaid`](crate::builder::checks::CheckSaid).
    Checked(Vec<u8>),
    /// The mesh that was supplied, as [`crate::builder::supplied`] reads it back, or why it is not
    /// used.
    Supplied(#[serde(with = "crate::bridge::whole")] Arc<[u8]>),
}

impl FromMesh {
    /// What the answer is, in a word or two.
    fn what(&self) -> &'static str {
        match self {
            FromMesh::Opened(_) => "an opening",
            FromMesh::Made { .. } => "a piece",
            FromMesh::Refreshed(_) => "a refresh",
            FromMesh::Done => "done",
            FromMesh::Brick(_) => "a brick",
            FromMesh::Points(_) => "values at points",
            FromMesh::Vessels(_) => "the vessel trees",
            FromMesh::Totals(_) => "the totals",
            FromMesh::Run(_) => "the record of the run",
            FromMesh::WrittenAt(_) => "the time of the last output",
            FromMesh::Checked(_) => "a check",
            FromMesh::Supplied(_) => "a mesh",
        }
    }
}

/// The extents of a variable: over the times written, and at each time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Extents {
    /// Over the times written.
    pub written: Option<[f64; 2]>,
    /// At each output time.
    pub at: Vec<Option<[f64; 2]>>,
}

/// What the window knows of a mesh store the worker holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MeshState {
    /// The mesh's summary.
    pub summary: MeshSummary,
    /// The output times.
    pub times: Vec<f64>,
    /// The unit of the output times.
    pub time_unit: String,
    /// The leading times written.
    pub written: u32,
    /// The variables.
    pub variables: Vec<MeshVar>,
    /// The extents of each variable, by key.
    pub extents: Vec<(String, Extents)>,
    /// The largest speed of the perfusion's velocity, um/s (none: no perfusion).
    pub peak_speed: Option<f64>,
    /// Whether the store has totals.
    pub totals: bool,
    /// Whether the store keeps the information of its run.
    pub run: bool,
    /// The slide whose frame the store's um are (none: of no slide).
    pub slide: Option<contracts::Slide>,
}

/// The vessel trees of a store, as the window draws and probes them: the pieces of
/// [`voxstrata_io::result5::Vessels`] without their flow.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VesselPieces {
    /// The end of each piece towards its tree's root in um.
    pub start: Vec<[f32; 3]>,
    /// The other end of each piece in um.
    pub end: Vec<[f32; 3]>,
    /// The radius of each piece in um.
    pub radius: Vec<f32>,
    /// The tree of each piece: an index into `trees`.
    pub tree: Vec<u16>,
    /// The letters of the trees.
    pub trees: Vec<String>,
}

impl VesselPieces {
    /// The pieces of `v`.
    pub fn of(v: &voxstrata_io::result5::Vessels) -> VesselPieces {
        VesselPieces {
            start: v.start.clone(),
            end: v.end.clone(),
            radius: v.radius.clone(),
            tree: v.tree.clone(),
            trees: v.trees.clone(),
        }
    }
}

impl MeshState {
    /// What the window knows of `source`.
    pub fn of(source: &dyn MeshSource) -> MeshState {
        let variables = source.variables();
        MeshState {
            summary: source.summary(),
            times: source.times(),
            time_unit: source.time_unit(),
            written: source.written(),
            extents: variables
                .iter()
                .map(|v| (v.key(), extents_of(source, &v.key())))
                .collect(),
            variables,
            peak_speed: source.peak_speed(),
            totals: false,
            run: false,
            slide: None,
        }
    }

    /// What the window knows of the result/4 store `store`.
    pub fn of_store(store: &Result4Store) -> MeshState {
        let meta = store.meta();
        MeshState {
            totals: meta.totals,
            run: meta.run,
            slide: meta.slide,
            ..MeshState::of(store)
        }
    }
}

/// The extents of the variable `key` of `source`.
fn extents_of(source: &dyn MeshSource, key: &str) -> Extents {
    Extents {
        written: source.extent(key, None),
        at: (0..source.times().len() as u32)
            .map(|t| source.extent(key, Some(t)))
            .collect(),
    }
}

/// The key of the variable `want` reads; none for a geometry and the velocity's arrows and
/// lines.
fn var_of(want: &MeshWant) -> Option<&str> {
    match want {
        MeshWant::Geometry(_)
        | MeshWant::Arrows { .. }
        | MeshWant::FaceArrows { .. }
        | MeshWant::FlowLines { .. } => None,
        MeshWant::Values { var, .. }
        | MeshWant::OnGeometry { var, .. }
        | MeshWant::Iso { var, .. } => Some(var),
        MeshWant::PressureLines { .. } => Some(PRESSURE),
    }
}

/// The key of the perfusion's pressure ([`MeshVar::key`] of a [`MeshVarKind::Pressure`]).
const PRESSURE: &str = "flow/pressure";

/// A mesh store the mesh worker holds: what the window knows of it, kept up to date by the
/// worker's answers. It holds no mesh ([`MeshSource::summary`] says what is known of it) and
/// reads no values: the worker makes the pieces of both.
pub struct RemoteMesh {
    state: RwLock<MeshState>,
    ask: AskFn,
    /// The store's vessel trees, told once it opened.
    vessels: Option<VesselPieces>,
}

impl RemoteMesh {
    /// Open the store at `url` (read with `token`) in the worker `ask` reaches.
    pub async fn open(
        url: &str,
        token: Option<Credential>,
        ask: AskFn,
    ) -> Result<RemoteMesh, String> {
        let open = ToMesh::Open {
            url: url.to_owned(),
            token,
        };
        RemoteMesh::opened(open, ask).await
    }

    /// Open the store of the page's run `run` in the worker `ask` reaches ([`ToMesh::OpenLive`]).
    pub async fn open_live(run: u32, ask: AskFn) -> Result<RemoteMesh, String> {
        RemoteMesh::opened(ToMesh::OpenLive { run }, ask).await
    }

    /// The store `open` opens in the worker `ask` reaches.
    async fn opened(open: ToMesh, ask: AskFn) -> Result<RemoteMesh, String> {
        let state = match decode::<FromMesh>(&ask(encode(&open)).await?)? {
            FromMesh::Opened(state) => state?,
            other => {
                return Err(format!(
                    "the mesh worker answered {} to the opening",
                    other.what()
                ));
            }
        };
        let vessels = match decode::<FromMesh>(&ask(encode(&ToMesh::Vessels)).await?)? {
            FromMesh::Vessels(vessels) => vessels,
            other => {
                return Err(format!(
                    "the mesh worker answered {} to the vessel trees",
                    other.what()
                ));
            }
        };
        Ok(RemoteMesh {
            state: RwLock::new(state),
            ask,
            vessels,
        })
    }

    /// The store's vessel trees (none: it has none).
    pub fn vessels(&self) -> Option<&VesselPieces> {
        self.vessels.as_ref()
    }

    /// Whether the store has totals.
    pub fn has_totals(&self) -> bool {
        self.state().totals
    }

    /// The slide whose frame the store's um are (none: of no slide).
    pub fn slide(&self) -> Option<contracts::Slide> {
        self.state.read().expect("the mesh's state").slide.clone()
    }

    /// Whether the store keeps the information of its run.
    pub fn has_run(&self) -> bool {
        self.state().run
    }

    /// The store's totals as written so far, read in the worker (none: it has none).
    pub async fn totals(&self) -> Result<Option<Totals>, String> {
        let answer = (self.ask)(encode(&ToMesh::Totals)).await?;
        match decode::<FromMesh>(&answer)? {
            FromMesh::Totals(totals) => totals,
            other => Err(format!(
                "the mesh worker answered {} to the totals",
                other.what()
            )),
        }
    }

    /// The information of the store's run, read in the worker (none: it has none).
    pub async fn run(&self) -> Result<Option<serde_json::Value>, String> {
        let answer = (self.ask)(encode(&ToMesh::Run)).await?;
        match decode::<FromMesh>(&answer)? {
            FromMesh::Run(Ok(Some(text))) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| format!("the record of the run is not JSON ({e})")),
            FromMesh::Run(Ok(None)) => Ok(None),
            FromMesh::Run(Err(why)) => Err(why),
            other => Err(format!(
                "the mesh worker answered {} to the record of the run",
                other.what()
            )),
        }
    }

    /// When the store wrote its last output, read in the worker, s since 1970-01-01 UTC (none:
    /// it does not tell).
    pub async fn written_at(&self) -> Result<Option<f64>, String> {
        let answer = (self.ask)(encode(&ToMesh::WrittenAt)).await?;
        match decode::<FromMesh>(&answer)? {
            FromMesh::WrittenAt(at) => at,
            other => Err(format!(
                "the mesh worker answered {} to the time of the last output",
                other.what()
            )),
        }
    }

    /// Make `want` in the worker, which holds the pieces it names.
    pub async fn make(&self, want: &MeshWant) -> Result<MeshMade, String> {
        // what failed on the way is said as a failed read of what the panel wanted
        let said = |why: String| self.unmade(want, why);
        let answer = (self.ask)(encode(&ToMesh::Make(want.clone())))
            .await
            .map_err(said)?;
        match decode::<FromMesh>(&answer).map_err(said)? {
            FromMesh::Made { made, extents } => {
                if let Some((key, extents)) = extents {
                    let mut state = self.state.write().expect("the mesh's state");
                    if let Some(e) = state.extents.iter_mut().find(|(k, _)| *k == key) {
                        e.1 = extents;
                    }
                }
                made
            }
            other => Err(said(format!(
                "the mesh worker answered {} to a piece",
                other.what()
            ))),
        }
    }

    /// What a panel says of `want`, which failed on its way to the worker or back for `why`
    /// ([`voxstrata_doc::said`]): of the values of its variable, else of the mesh.
    fn unmade(&self, want: &MeshWant, why: String) -> String {
        let e = DataError::Failed(why);
        let name = var_of(want).map(|key| {
            self.variables()
                .into_iter()
                .find(|v| v.key() == key)
                .map_or_else(|| key.to_owned(), |v| v.name)
        });
        match (name, want) {
            (Some(name), _) => voxstrata_doc::said::values_unread(&name, &e),
            (
                None,
                MeshWant::Arrows { .. } | MeshWant::FaceArrows { .. } | MeshWant::FlowLines { .. },
            ) => voxstrata_doc::said::unread("The perfusion", &e),
            (None, _) => voxstrata_doc::said::unread("The mesh", &e),
        }
    }

    /// Brick `key` of the volume on `grid` of the variable of key `var`, resampled in the
    /// worker.
    pub async fn brick(
        &self,
        var: &str,
        grid: VolumeGrid,
        key: BrickKey,
    ) -> Result<Brick, DataError> {
        ask_brick(self.ask, var, grid, key).await
    }

    /// What the store holds at the points of `want`, read in the worker; what failed on the
    /// way (the worker, its answer) said in the worker's words.
    pub async fn read_points(&self, want: &PointsWant) -> Result<PointsRead, DataError> {
        let ask = ToMesh::Points(want.clone());
        let answer = (self.ask)(encode(&ask)).await.map_err(DataError::Failed)?;
        match decode::<FromMesh>(&answer).map_err(DataError::Failed)? {
            FromMesh::Points(read) => read.map_err(DataError::Failed),
            other => Err(DataError::Failed(format!(
                "the mesh worker answered {} to values at points",
                other.what()
            ))),
        }
    }

    /// Lose the worker's device (for the page's tests).
    pub async fn lose_device(&self) -> Result<(), String> {
        (self.ask)(encode(&ToMesh::LoseDevice)).await.map(|_| ())
    }

    fn state(&self) -> std::sync::RwLockReadGuard<'_, MeshState> {
        self.state.read().expect("the mesh's state")
    }
}

impl MeshSource for RemoteMesh {
    /// None: the worker holds it ([`RemoteMesh::summary`] says what is known of it).
    fn mesh(&self) -> Arc<FemMesh> {
        Arc::new(FemMesh::default())
    }

    fn summary(&self) -> MeshSummary {
        self.state().summary.clone()
    }

    fn times(&self) -> Vec<f64> {
        self.state().times.clone()
    }

    fn time_unit(&self) -> String {
        self.state().time_unit.clone()
    }

    fn written(&self) -> u32 {
        self.state().written
    }

    fn variables(&self) -> Vec<MeshVar> {
        self.state().variables.clone()
    }

    fn values(&self, _var: &str, _time: u32) -> BoxFuture<'_, Result<Arc<[f64]>, DataError>> {
        Box::pin(std::future::ready(Err(DataError::Failed(
            "the values of this mesh are read in its worker".into(),
        ))))
    }

    fn extent(&self, var: &str, time: Option<u32>) -> Option<[f64; 2]> {
        let state = self.state();
        let (_, e) = state.extents.iter().find(|(k, _)| k == var)?;
        match time {
            None => e.written,
            Some(t) => e.at.get(t as usize).copied().flatten(),
        }
    }

    fn cell_of_value(&self) -> Arc<[u32]> {
        Arc::from([])
    }

    fn peak_speed(&self) -> Option<f64> {
        self.state().peak_speed
    }

    fn refresh(&self) -> BoxFuture<'_, Result<bool, DataError>> {
        Box::pin(async move {
            let answer = (self.ask)(encode(&ToMesh::Refresh))
                .await
                .map_err(DataError::Failed)?;
            match decode::<FromMesh>(&answer).map_err(DataError::Failed)? {
                FromMesh::Refreshed(Ok((more, state))) => {
                    *self.state.write().expect("the mesh's state") = state;
                    Ok(more)
                }
                FromMesh::Refreshed(Err(why)) => Err(why),
                other => Err(DataError::Failed(format!(
                    "the mesh worker answered {} to a refresh",
                    other.what()
                ))),
            }
        })
    }
}

/// Brick `key` of field `field` of the voxel store of the page's run `run`, asked of the mesh
/// worker through `ask` (the render worker's port): the mesh worker reads it from the page.
pub async fn ask_live_brick(
    ask: AskFn,
    run: u32,
    field: &str,
    key: BrickKey,
) -> Result<Brick, DataError> {
    let request = ToMesh::LiveBrick {
        run,
        field: field.to_owned(),
        key,
    };
    let answer = ask(encode(&request)).await.map_err(DataError::Failed)?;
    match decode::<FromMesh>(&answer).map_err(DataError::Failed)? {
        FromMesh::Brick(made) => made,
        other => Err(DataError::Failed(format!(
            "the mesh worker answered {} to a brick",
            other.what()
        ))),
    }
}

/// Have the mesh worker read the voxel store of the page's run `run` (its first brick of
/// `field`, at the first time), asked through the page's link `ask`: the worker started, and the
/// render worker linked to it, before the store's bricks are asked over the render worker's
/// port. What it read is let go (a time not yet written is no failure).
pub async fn start_for_live_voxels(ask: AskFn, run: u32, field: &str) -> Result<(), String> {
    let key = BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    };
    match ask_live_brick(ask, run, field, key).await {
        Ok(_) | Err(DataError::NotWritten) => Ok(()),
        Err(why) => Err(why.to_string()),
    }
}

/// Brick `key` of the volume on `grid` of the variable of key `var`, asked of the mesh worker
/// through `ask` (the window's link to it, or the render worker's port).
pub async fn ask_brick(
    ask: AskFn,
    var: &str,
    grid: VolumeGrid,
    key: BrickKey,
) -> Result<Brick, DataError> {
    let request = ToMesh::Brick {
        var: var.to_owned(),
        grid,
        key,
    };
    let answer = ask(encode(&request)).await.map_err(DataError::Failed)?;
    match decode::<FromMesh>(&answer).map_err(DataError::Failed)? {
        FromMesh::Brick(made) => made,
        other => Err(DataError::Failed(format!(
            "the mesh worker answered {} to a brick",
            other.what()
        ))),
    }
}

/// The kernels' maker and the device it runs on.
struct Kernels {
    maker: Arc<MeshMaker>,
    gpu: Option<Gpu>,
    lost: Arc<AtomicBool>,
}

/// A mesh store held where its pieces are made (the mesh worker): the store, the mesh's copy
/// for the kernels and their maker, and the pieces it made which a want names.
pub struct MeshServer {
    store: Arc<Result4Store>,
    input: Arc<MeshInput>,
    kernels: Mutex<Kernels>,
    new_gpu: Option<GpuFn>,
    kept: Arc<MeshKept>,
    /// The volumes of its variables.
    volumes: MeshVolumes,
}

impl MeshServer {
    /// Hold `store`: the mesh's copy for the kernels made, their maker on a device of
    /// `new_gpu`'s where it makes one, else on this thread.
    pub async fn new(store: Arc<Result4Store>, new_gpu: Option<GpuFn>) -> MeshServer {
        let input = Arc::new(MeshInput::new(&store.mesh()));
        let kernels = Self::kernels(&input, new_gpu).await;
        let kept = Arc::new(MeshKept::new());
        MeshServer {
            volumes: MeshVolumes::new(store.clone(), kept.clone()),
            store,
            input,
            kernels: Mutex::new(kernels),
            new_gpu,
            kept,
        }
    }

    /// The store at `url`, read with `token`, held ([`MeshServer::new`]).
    pub async fn open_url(
        url: &str,
        token: Option<Credential>,
        new_gpu: Option<GpuFn>,
    ) -> Result<MeshServer, String> {
        let store = voxstrata_io::zarr3::store_at(url, token);
        MeshServer::open_store(store, new_gpu)
            .await
            .map_err(|_| format!("the store at {url} holds no mesh"))
    }

    /// The store of the page's run `run`, its keys asked of the page with `read`, held
    /// ([`MeshServer::new`]).
    pub async fn open_live(
        run: u32,
        read: ReadFn,
        new_gpu: Option<GpuFn>,
    ) -> Result<MeshServer, String> {
        MeshServer::open_store(Arc::new(PageStore { run, read }), new_gpu)
            .await
            .map_err(|why| format!("the run's store could not be read: {why}"))
    }

    /// The mesh store `store` holds, held ([`MeshServer::new`]); why not, where it holds none
    /// or cannot be read.
    pub async fn open_store(
        store: Arc<dyn voxstrata_io::zarr3::Store>,
        new_gpu: Option<GpuFn>,
    ) -> Result<MeshServer, String> {
        match voxstrata_io::open_any(store)
            .await
            .map_err(|e| e.to_string())?
        {
            voxstrata_io::Opened::Mesh(store) => Ok(MeshServer::new(store, new_gpu).await),
            voxstrata_io::Opened::Voxels(_) | voxstrata_io::Opened::Geometry(_) => {
                Err("the store holds no mesh".to_owned())
            }
        }
    }

    /// The maker on a new device of `new_gpu`'s, else on this thread.
    async fn kernels(input: &Arc<MeshInput>, new_gpu: Option<GpuFn>) -> Kernels {
        let gpu = match new_gpu {
            Some(new_gpu) => new_gpu().await,
            None => None,
        };
        let lost = Arc::new(AtomicBool::new(false));
        let maker = match &gpu {
            Some(gpu) => {
                let flag = lost.clone();
                gpu.device
                    .set_device_lost_callback(move |_, _| flag.store(true, Ordering::Release));
                let kernels = Arc::new(voxstrata_kernels::Kernels::new(gpu));
                MeshMaker::with_gpu(input.clone(), gpu.clone(), kernels)
            }
            None => MeshMaker::new(input.clone()),
        };
        Kernels {
            maker: Arc::new(maker),
            gpu,
            lost,
        }
    }

    /// The store held.
    pub fn store(&self) -> &Arc<Result4Store> {
        &self.store
    }

    /// What the window knows of the store.
    pub fn state(&self) -> MeshState {
        MeshState::of_store(self.store.as_ref())
    }

    /// Whether the device of the kernels was lost (its callbacks delivered first).
    fn lost(&self) -> bool {
        let kernels = self.kernels.lock().expect("the kernels");
        if let Some(gpu) = &kernels.gpu {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
        kernels.lost.load(Ordering::Acquire)
    }

    /// The maker: on a new device where the last was lost.
    async fn maker(&self) -> Arc<MeshMaker> {
        if self.lost() {
            let kernels = Self::kernels(&self.input, self.new_gpu).await;
            *self.kernels.lock().expect("the kernels") = kernels;
        }
        self.kernels.lock().expect("the kernels").maker.clone()
    }

    /// Make `want` of the pieces kept: again on a new device where the device was lost while
    /// it was made.
    pub async fn make(&self, want: &MeshWant) -> Result<MeshMade, String> {
        let maker = self.maker().await;
        let store = self.store.as_ref();
        let made = voxstrata_doc::present::make(&maker, store, &self.kept, want).await;
        if made.is_err() && self.lost() {
            let maker = self.maker().await;
            return voxstrata_doc::present::make(&maker, store, &self.kept, want).await;
        }
        made
    }

    /// Brick `key` of the volume on `grid` of the variable of key `var`: again on a new device
    /// where the device was lost while it was made.
    pub async fn brick(
        &self,
        var: &str,
        grid: &VolumeGrid,
        key: BrickKey,
    ) -> Result<Brick, DataError> {
        let maker = self.maker().await;
        let mut made = self.volumes.brick(&maker, var, grid, key).await;
        if made.is_err() && self.lost() {
            let maker = self.maker().await;
            made = self.volumes.brick(&maker, var, grid, key).await;
        }
        // its guide made here, in the worker: the window only copies it
        made.map(Brick::new)
    }

    /// Answer `request` (any but [`ToMesh::Open`], which the worker answers by holding the
    /// store).
    pub async fn answer(&self, request: ToMesh) -> FromMesh {
        match request {
            ToMesh::Open { .. } | ToMesh::OpenLive { .. } => FromMesh::Opened(Ok(self.state())),
            ToMesh::Make(want) => {
                let made = self.make(&want).await;
                let extents =
                    var_of(&want).map(|k| (k.to_owned(), extents_of(self.store.as_ref(), k)));
                FromMesh::Made { made, extents }
            }
            ToMesh::Refresh => {
                FromMesh::Refreshed(self.store.refresh().await.map(|more| (more, self.state())))
            }
            ToMesh::Brick { var, grid, key } => FromMesh::Brick(self.brick(&var, &grid, key).await),
            // (answered before a mesh store is asked: the page's voxels are not a mesh's)
            ToMesh::LiveBrick { run, field, key } => {
                FromMesh::Brick(crate::live_voxels::brick(run, &field, key, None).await)
            }
            ToMesh::CloseLive { run } => {
                crate::live_voxels::close(run);
                FromMesh::Done
            }
            ToMesh::Check(ask) => FromMesh::Checked(crate::builder::checks::answer(&ask)),
            ToMesh::Supplied { bytes, of } => {
                FromMesh::Supplied(crate::builder::supplied::answer(&bytes, &of).await)
            }
            // read on the CPU: no device to lose
            ToMesh::Points(want) => FromMesh::Points(self.volumes.read_points(&want).await),
            ToMesh::Vessels => FromMesh::Vessels(self.store.vessels().map(VesselPieces::of)),
            ToMesh::Totals => {
                FromMesh::Totals(self.store.totals().await.map_err(|e| e.to_string()))
            }
            ToMesh::Run => FromMesh::Run(
                self.store
                    .run()
                    .await
                    .map(|run| run.map(|v| v.to_string()))
                    .map_err(|e| e.to_string()),
            ),
            ToMesh::WrittenAt => {
                FromMesh::WrittenAt(self.store.written_at().await.map_err(|e| e.to_string()))
            }
            ToMesh::LoseDevice => {
                if let Some(gpu) = &self.kernels.lock().expect("the kernels").gpu {
                    gpu.device.destroy();
                }
                FromMesh::Done
            }
        }
    }
}

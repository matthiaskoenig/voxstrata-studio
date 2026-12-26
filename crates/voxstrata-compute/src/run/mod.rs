//! Running a study: what a run is asked for, what it tells, and the [`Runner`] each target has.
//! This machine is [`local`] (native only), the page's own engine is [`browser`], a
//! `voxstrata serve` is [`server`].
//!
//! A runner has one run at a time. It tells `State(Starting)` first and one [`RunEvent::Ended`]
//! last, whatever happens in between.

pub mod browser;
#[cfg(not(target_arch = "wasm32"))]
pub mod local;
pub mod server;

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use voxstrata_data::Credential;
use voxstrata_doc::builder::check::Engine;
use voxstrata_doc::builder::check::place::place;
use voxstrata_doc::command::{At, Part};

use browser::{Broken, Isolation, Meshed, Progress, VoxelFrame, VoxelPlan, VoxelSetup};

/// A study to run.
#[derive(Clone, Debug)]
pub struct RunRequest {
    /// What the run is called. The name of its folder is made of it.
    pub name: String,
    /// The study, as `StudyDoc::absolute` gives it: its scene is `scene.json`.
    pub study: Value,
    /// Its scene.
    pub scene: Value,
    /// The files the two name, for a target that does not read them where they are. Empty
    /// natively, where their paths are absolute.
    pub files: Vec<RunFile>,
    /// Where it runs, and how.
    pub options: TargetOptions,
}

/// A file a study or its scene names.
#[derive(Clone, Debug)]
pub struct RunFile {
    /// Its path as the study or the scene gives it.
    pub path: String,
    /// What it holds.
    pub bytes: Arc<[u8]>,
}

/// Where a study runs, and how.
#[derive(Clone, Debug)]
pub enum TargetOptions {
    /// On this machine.
    Local(LocalOptions),
    /// In the page, by its own engine.
    Browser(BrowserOptions),
    /// On a `voxstrata serve`, which runs a file of its own.
    Server(ServerOptions),
}

/// How a server runs a study: one that lies in the directory it serves. What is `None` is left to
/// the study and the server. It is all the server is told ([`ServerOptions::request`]).
#[derive(Clone, Debug)]
pub struct ServerOptions {
    /// The address of the server (`http://host:8787/`).
    pub address: String,
    /// The token given for that server; one given for another is not sent.
    pub token: Option<Credential>,
    /// The study's file, as a path in the served directory.
    pub study: String,
    /// The folder that gets the result, as a path in the served directory. It is not there yet.
    pub out: String,
    /// The engine, where it is not the study's own.
    pub engine: Option<Engine>,
    /// The voxel edge in um a lobule study is mapped to; with [`Engine::Voxel`] alone.
    pub voxel_um: Option<f64>,
    /// The number of threads.
    pub threads: Option<u32>,
}

/// How a study runs in the page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BrowserOptions {
    /// The kernel workers beside the run's own: one less than the cores it is on.
    pub workers: u32,
    /// The most memory the engine takes, in pages of 64 KiB; else all that wasm32 has
    /// ([`browser::WASM32_PAGES`]).
    pub memory_pages: Option<u32>,
}

/// How a study runs on this machine. What is `None` is left to the simulator.
#[derive(Clone, Debug)]
pub struct LocalOptions {
    /// The simulator, as it was found.
    pub simulator: PathBuf,
    /// The folder that gets a folder for each run. It is made if it is missing.
    pub runs: PathBuf,
    /// The engine, where it is not the study's own.
    pub engine: Option<Engine>,
    /// The voxel edge in um that a lobule study of the finite elements is mapped to. The
    /// simulator takes it with [`Engine::Voxel`] for such a study, and needs it then.
    pub voxel_um: Option<f64>,
    /// The number of threads.
    pub threads: Option<u32>,
    /// The device of the voxel engine.
    pub device: Device,
}

/// The device the voxel engine runs on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Device {
    /// A CUDA device where one opens, else the CPU.
    #[default]
    Auto,
    /// The CPU.
    Cpu,
    /// A CUDA device.
    Cuda,
}

/// Runs studies on one target. Nothing here waits: the work is done elsewhere, and what comes of
/// it is taken as events.
pub trait Runner {
    /// Start a run. While another one goes, none is started: a [`RunEvent::Log`] says so, and the
    /// one that goes is not touched.
    fn start(&mut self, request: RunRequest);

    /// Stop the run; its end comes as an event. Does nothing where none goes or it is being
    /// stopped.
    fn stop(&mut self);

    /// What happened since the last call, in its order.
    fn take(&mut self) -> Vec<RunEvent>;

    /// Go on with a run that told its plan and waits for this.
    fn proceed(&mut self) {}

    /// Save `parts`, joined, as the file `name` that the user downloads; or why that is not
    /// possible.
    fn save(&mut self, name: &str, parts: &[Arc<[u8]>]) -> Result<(), String> {
        let _ = (name, parts);
        Err("this window cannot save files".to_owned())
    }
}

/// What a run tells.
#[derive(Clone, Debug, PartialEq)]
pub enum RunEvent {
    /// It got to this state.
    State(RunState),
    /// The folder of the disk it has for itself, once that is made. It is told once, and also for a
    /// run that then fails. (Only of a run on this machine.)
    Folder(PathBuf),
    /// A line for the log, as text alone. Of many that are not taken the oldest are let go.
    Log(String),
    /// Its store can be opened. It is told once.
    Store(StoreAt),
    /// Whether the page is cross-origin isolated is known. (Like all that follow but the end, only
    /// of a run in the page.)
    Settled(Isolation),
    /// The mesh is made; its chunks follow.
    Meshed(Meshed),
    /// An output time is computed; its chunks follow.
    Progress(Progress),
    /// Keys of its store and their bytes, written since the last.
    Chunks(Vec<(String, Vec<u8>)>),
    /// The store holds this many output times, its chunks told above.
    Written(u32),
    /// What a run of voxels will write. Nothing of it is started: the runner waits for
    /// [`Runner::proceed`], or for the stop.
    Planned(Arc<VoxelPlan>),
    /// The run of voxels is set up: its store may be made.
    VoxelSetup(Box<VoxelSetup>),
    /// An output time of a run of voxels, whole.
    VoxelFrame(Box<VoxelFrame>),
    /// It ended: the last event of a run.
    Ended(RunEnd),
}

/// What a run is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// It is being prepared.
    Starting,
    /// Its scene is meshed. (A run on this machine does not tell it: the log does.)
    Meshing,
    /// Its voxels and their cells are set up. (Only of a run in the page.)
    SettingUp,
    /// The simulator runs.
    Running,
    /// It was asked to stop.
    Stopping,
}

/// Where the store of a run is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreAt {
    /// In this folder of the disk.
    Path(PathBuf),
    /// At this address.
    Url(String),
    /// In the page, under the number of its run.
    Page(u32),
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq)]
pub enum RunEnd {
    /// It reached its end. A [`RunEvent::Store`] may not have come: a simulator that ends without
    /// an error and without a result is done too, and the log says that there is none.
    Done {
        /// How long the simulator ran.
        seconds: f64,
    },
    /// It was stopped. A store it told of stays, and is incomplete.
    Stopped,
    /// It failed, or did not start.
    Failed {
        /// Why, in one line.
        message: String,
        /// The place of the study the message is about, if it names one.
        at: Option<At>,
    },
    /// It could not go on, and not by a fault of the study. (Only of a run in the page.)
    Broken(Broken),
}

/// The place that `message`, an error of the simulator without the paths of files, names; none
/// where it names none.
///
/// The simulator puts what it was doing before the words of the contracts (`the cell model:
/// cells.parameters[0] 'k': ...`), so what follows each colon is looked at too, for a place inside
/// the one found so far.
fn place_named(message: &str, study: &Value, scene: &Value) -> Option<At> {
    let found = |origin| {
        let mut at = place(message, study, scene, origin);
        for (colon, _) in message.match_indices(": ") {
            let inner = place(&message[colon + 2..], study, scene, origin);
            let deeper = at.pointer.is_empty() || (inner != at && inner.is_in(&at));
            if deeper && !inner.pointer.is_empty() {
                at = inner;
            }
        }
        (!at.pointer.is_empty()).then_some(at)
    };
    found(Part::Study).or_else(|| found(Part::Scene))
}

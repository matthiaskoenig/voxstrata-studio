//! The panel of a run in the browser (the page of `?scene=`, `docs/url.md`): the lobule demo's
//! scene and parameters, or the HCC demo's form ([`crate::hcc_form`]); Run and Stop, where the
//! run is and on how many cores, and the store the run writes, which the window opens at its
//! mesh (or its voxel grid) and follows as the output times come.
//!
//! The run itself is a [`Runner`]'s (on the web the run worker, `voxstrata-studio-web`'s
//! `run::LiveRun`): the panel asks it to start and to stop, and takes what its worker posted
//! ([`RunMessage`]) once a frame. The chunks of the run's `result/4` store go into a
//! [`MemoryStore`] here; how far the store is written comes after them, and only then does the
//! panel show the output time (its progress and timings held until then): a run stopped between
//! two messages keeps what its store holds, and the panel claims no more. The store's mesh opens
//! in the window at the first `written` ([`RunAction::Open`]); each later one, and a stop, has
//! the window read it again ([`RunAction::Refresh`]).
//!
//! An HCC run posts its output times whole ([`VoxelFrame`]: its images, its exact lineage, its
//! events), which the panel writes into its `result/5` store ([`HccStore`]) and counts at once:
//! a run stopped between two messages keeps every output time it posted.
//!
//! The store is held in this page's memory: all of a run's output times, up to the host budget
//! of the web ([`KEEP_BYTES`], the 1 GiB of `voxstrata_render::Budgets`): a run which would keep
//! more is refused once its mesh is made (or its simulation set up), before it computes.

mod view;
mod voxels;

use std::sync::Arc;

use egui::{Color32, Rect, RichText, Sense, Ui, vec2};
use serde_json::{Value, json};
use voxstrata_doc::BrowserRun;
use voxstrata_doc::lobule::LobuleRun;
use voxstrata_io::zarr3::MemoryStore;
use voxstrata_ui::widgets::{primary_button, section, segmented};
use voxstrata_ui::{icons, text, theme_in, weight};

use crate::about::format_bytes;
use crate::app::PageLink;
use crate::hcc_plan::{HccPlan, HccSettings, STATES};
use crate::hcc_store::{FrameSummary, HccStore, InitialTumour, now_s};

/// The bytes of output times a run in the browser keeps at most: the host budget of the web.
pub const KEEP_BYTES: u64 = 1 << 30;

/// The boundary tag of the portal veins in every scene of a run: its totals show what flows in
/// through it.
pub const PORTAL_TAG: &str = "portal_wall";

/// Why a run's worker is on one core, by the word it posts: `not-isolated` (its page is not
/// cross-origin isolated), `pool-failed` (its kernel workers did not start); none for another.
pub fn worker_why(word: &str) -> Option<String> {
    match word {
        "not-isolated" => Some("the page is not cross-origin isolated".to_owned()),
        "pool-failed" => Some("the kernel workers did not start; Run tries them again".to_owned()),
        _ => None,
    }
}

/// The scene of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    /// The lobule of the panel's parameters in the plane, in triangles.
    Lobule2d,
    /// A slab of one lobule 75 um high, in tetrahedra.
    Slab3d,
    /// A slab of one lobule 150 um high, in tetrahedra.
    Slab3d150,
    /// The HCC demo: a tumour in a box of liver voxels, given lenvatinib.
    Hcc,
}

impl Scene {
    /// The scenes of the lobule demo, in the order of the panel's control.
    pub const LOBULE: [Scene; 3] = [Scene::Lobule2d, Scene::Slab3d, Scene::Slab3d150];

    /// Every scene.
    pub const ALL: [Scene; 4] = [Scene::Lobule2d, Scene::Slab3d, Scene::Slab3d150, Scene::Hcc];

    /// Its name in a link (`scene=`).
    pub fn id(self) -> &'static str {
        match self {
            Scene::Lobule2d => "lobule2d",
            Scene::Slab3d => "slab3d",
            Scene::Slab3d150 => "slab3d150",
            Scene::Hcc => "hcc",
        }
    }

    /// The scene named `id` in a link.
    pub fn of(id: &str) -> Option<Scene> {
        Scene::ALL.into_iter().find(|s| s.id() == id.trim())
    }

    /// Its label on the panel's control.
    pub fn label(self) -> &'static str {
        match self {
            Scene::Lobule2d => "2D",
            Scene::Slab3d => "3D 75 µm",
            Scene::Slab3d150 => "3D 150 µm",
            Scene::Hcc => "HCC",
        }
    }

    /// The name of its run's store, in the title bar.
    pub fn title(self) -> &'static str {
        match self {
            Scene::Lobule2d => "2D lobule",
            Scene::Slab3d => "3D slab 75 µm",
            Scene::Slab3d150 => "3D slab 150 µm",
            Scene::Hcc => "HCC tumour",
        }
    }

    /// Whether it is a slab, its lobule fixed (and shown in 3D).
    pub fn is_slab(self) -> bool {
        matches!(self, Scene::Slab3d | Scene::Slab3d150)
    }

    /// Whether it is the HCC demo's: its form is the panel's, its store one of voxels.
    pub fn is_hcc(self) -> bool {
        self == Scene::Hcc
    }

    /// Whether its run's store opens in the 3D view.
    pub fn in_3d(self) -> bool {
        self != Scene::Lobule2d
    }

    /// What is meshed: "lobule" or "slab".
    fn noun(self) -> &'static str {
        if self.is_slab() { "slab" } else { "lobule" }
    }

    /// What a run of the scene which would keep too much may change.
    fn smaller(self) -> &'static str {
        match self {
            Scene::Lobule2d => "choose fewer rings, coarser mesh sizes or a shorter duration",
            Scene::Slab3d => "choose a shorter duration",
            Scene::Slab3d150 => "choose the 75 µm slab or a shorter duration",
            Scene::Hcc => "choose a smaller grid or a shorter duration",
        }
    }

    /// What the panel says of a slab: its size and the memory its run takes.
    fn hint(self) -> Option<&'static str> {
        match self {
            Scene::Lobule2d | Scene::Hcc => None,
            Scene::Slab3d => Some(
                "One lobule 75 µm high: 32,035 tetrahedra. Its run takes about 1.8 GiB of \
                 memory and a minute or two.",
            ),
            Scene::Slab3d150 => Some(
                "One lobule 150 µm high: 63,974 tetrahedra. Its run takes about 3.6 GiB of \
                 memory, which some phones and tablets refuse.",
            ),
        }
    }
}

/// The lobule of a run: the parameters of voxstrata's `lobuleScene`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lobule {
    /// The radius of the hexagonal lobule, um.
    pub radius_um: f64,
    /// The rings of neighbouring lobules, 0 to 4.
    pub rings: u32,
    /// How far the veins are moved, a fraction of the radius.
    pub jitter: f64,
    /// The seed of the jitter.
    pub seed: u32,
    /// The radius of the central vein, um.
    pub central_um: f64,
    /// The radius of the portal veins at the corners, um.
    pub portal_um: f64,
    /// The size of the elements at the walls of the veins, um.
    pub wall_um: f64,
    /// The size of the elements in the interior, um.
    pub interior_um: f64,
}

impl Lobule {
    /// The 2D lobule the panel starts with: light, about 3,500 triangles.
    pub const DEMO: Lobule = Lobule {
        radius_um: 300.0,
        rings: 0,
        jitter: 0.0,
        seed: 0,
        central_um: 30.0,
        portal_um: 25.0,
        wall_um: 8.0,
        interior_um: 30.0,
    };

    /// The lobule of both slabs (fixed: their scenes are voxstrata's).
    pub const SLAB: Lobule = Lobule {
        radius_um: 300.0,
        rings: 0,
        jitter: 0.1,
        seed: 0,
        central_um: 30.0,
        portal_um: 25.0,
        wall_um: 20.0,
        interior_um: 50.0,
    };

    /// The 2D lobule of a link's `lobule.*`: the demo's where it names none.
    pub fn of(run: &LobuleRun) -> Lobule {
        let d = Lobule::DEMO;
        Lobule {
            radius_um: run.radius_um.unwrap_or(d.radius_um),
            rings: run.rings.unwrap_or(d.rings),
            jitter: run.jitter.unwrap_or(d.jitter),
            seed: run.seed.unwrap_or(d.seed),
            central_um: run.central_um.unwrap_or(d.central_um),
            portal_um: run.portal_um.unwrap_or(d.portal_um),
            wall_um: run.wall_um.unwrap_or(d.wall_um),
            interior_um: run.interior_um.unwrap_or(d.interior_um),
        }
    }

    /// The link's `lobule.*` of the lobule and the duration `minutes`: each away from the
    /// demo's, a length to whole um and the jitter to a hundredth (as the panel shows them).
    pub fn link(&self, minutes: u32) -> LobuleRun {
        let d = Lobule::DEMO;
        let at = |v: f64, decimals: i32| {
            let scale = 10f64.powi(decimals);
            (v * scale).round() / scale
        };
        let away =
            |v: f64, of: f64, decimals: i32| (at(v, decimals) != of).then(|| at(v, decimals));
        LobuleRun {
            radius_um: away(self.radius_um, d.radius_um, 0),
            rings: (self.rings != d.rings).then_some(self.rings),
            jitter: away(self.jitter, d.jitter, 2),
            seed: (self.seed != d.seed).then_some(self.seed),
            central_um: away(self.central_um, d.central_um, 0),
            portal_um: away(self.portal_um, d.portal_um, 0),
            wall_um: away(self.wall_um, d.wall_um, 0),
            interior_um: away(self.interior_um, d.interior_um, 0),
            minutes: (minutes != DEMO_MINUTES).then_some(minutes),
        }
    }
}

/// The minutes a lobule run simulates where a link names none.
pub const DEMO_MINUTES: u32 = 30;

/// What a run is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub struct RunRequest {
    /// The scene.
    pub scene: Scene,
    /// The lobule of the 2D scene ([`Lobule::SLAB`] for a slab).
    pub lobule: Lobule,
    /// The time simulated, min.
    pub minutes: u32,
    /// The cores it runs on: its worker and `cores - 1` kernel workers.
    pub cores: u32,
    /// The HCC demo's inputs (of a run of [`Scene::Hcc`]).
    pub hcc: HccSettings,
}

/// Whether the page is cross-origin isolated, which the kernel workers need, and why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Isolation {
    /// Whether it is.
    pub isolated: bool,
    /// Why not, in a few words.
    pub why: Option<String>,
}

impl Isolation {
    /// The isolation of a page that is `isolated` or not, by what it `found` of it (its
    /// `index.html`): `off` (the link's `coi=0`), `unsupported` (no service workers), `element`
    /// (a `<voxstrata-studio>` in a page not isolated), else its service worker did not start.
    pub fn found(isolated: bool, found: &str) -> Isolation {
        let why = match found {
            "off" => "the link turns cross-origin isolation off (coi=0)",
            "unsupported" => "this browser cannot isolate the page (it has no service workers)",
            "element" => "the page this view is in is not cross-origin isolated",
            _ => {
                "the page could not be isolated (its service worker did not start); reload to \
                 try again"
            }
        };
        Isolation {
            isolated,
            why: (!isolated).then(|| why.to_owned()),
        }
    }
}

/// The cores a run is on, and why only one where it could be on more.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mode {
    /// The cores: the run's worker and its kernel workers.
    pub cores: u32,
    /// Why one core where more were asked for.
    pub why: Option<String>,
}

impl Mode {
    /// "4 cores", "1 core: why".
    pub fn line(&self) -> String {
        let cores = if self.cores == 1 {
            "1 core".to_owned()
        } else {
            format!("{} cores", self.cores)
        };
        match &self.why {
            Some(why) => format!("{cores}: {why}"),
            None => cores,
        }
    }
}

/// The run's mesh, made.
#[derive(Clone, Debug, PartialEq)]
pub struct Meshed {
    /// Its triangles or tetrahedra.
    pub elements: u64,
    /// 2 or 3.
    pub dimension: u8,
    /// Its quality: the smallest angle of a triangle, or the smallest dihedral angle of a
    /// tetrahedron, degrees.
    pub quality_deg: f64,
    /// Since the run started, s.
    pub seconds: f64,
    /// The bytes the store keeps of an output time.
    pub bytes_per_time: u64,
    /// The output times.
    pub times: u32,
    /// The cores it runs on.
    pub mode: Mode,
}

/// An output time computed.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// Its index.
    pub index: u32,
    /// Its time, s.
    pub time_s: f64,
    /// The wall time of the run in the cells so far, s.
    pub cells_s: f64,
    /// The wall time of the run in the transport so far, s.
    pub transport_s: f64,
    /// Since the run started, s.
    pub seconds: f64,
    /// The flow into the lobule through its portal veins ([`PORTAL_TAG`]), steady over the run:
    /// um^2/s in 2D (per um of the lobule's thickness), um^3/s in 3D; none without a perfusion.
    pub portal_inflow: Option<f64>,
    /// The cores it runs on.
    pub mode: Mode,
}

/// A voxel run set up (the HCC demo's): what its store holds and what the engine took.
#[derive(Clone, Debug, PartialEq)]
pub struct VoxelSetup {
    /// The run asked for: its study, its images, its inputs (the page's, not the worker's).
    pub plan: Arc<HccPlan>,
    /// The output times, s.
    pub times: Vec<f64>,
    /// The bytes of the engine's memory now.
    pub memory_bytes: u64,
    /// The distinct points of the cell model (the cells grouped).
    pub grouped_cells: u64,
    /// The engine's build (`buildInfo()`: `EngineRecord`).
    pub engine: Value,
    /// The study as the engine resolved it (`resolvedStudy()`).
    pub resolved: Value,
    /// Since the run started, when voxstrata was loaded, s.
    pub loaded_s: f64,
    /// Since the run started, s.
    pub seconds: f64,
    /// The cores it runs on.
    pub mode: Mode,
}

/// An output time of a voxel run, whole.
#[derive(Clone, Debug, PartialEq)]
pub struct VoxelFrame {
    /// Its index.
    pub index: u32,
    /// Its time, s.
    pub time_s: f64,
    /// The values of each image of the plan, in its order (x fastest).
    pub images: Vec<Vec<f32>>,
    /// The exact lineage of each id of the plan, in its order.
    pub lineage: Vec<Vec<u32>>,
    /// The exclusive model's events since the output time before (none: `[]`).
    pub events: Value,
    /// The exclusive model's balance of material and fluid (none: `null`).
    pub balance: Value,
    /// The bytes of the engine's memory now.
    pub memory_bytes: u64,
    /// The wall time of the simulation's steps so far, s.
    pub simulation_s: f64,
    /// Since the run started, s.
    pub seconds: f64,
    /// The cores it runs on.
    pub mode: Mode,
}

/// Why a run could not go on which is not voxstrata's (whose errors are
/// [`RunMessage::Failed`]): each its own advice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Broken {
    /// The demo's files of the bundle could not be read, or are not what Studio reads.
    Bundle(String),
    /// The run's worker could not be started, took no message, or stopped.
    Worker(String),
}

/// What a run's worker posted, in its order.
#[derive(Clone, Debug, PartialEq)]
pub enum RunMessage {
    /// The page's isolation is known: the panel is ready.
    Settled(Isolation),
    /// voxstrata is loaded: the run meshes and sets up.
    Meshing,
    /// The mesh is made; its chunks follow.
    Meshed(Meshed),
    /// An output time computed; its chunks follow.
    Progress(Progress),
    /// Keys of the run's store and their bytes, written since the last.
    Chunks(Vec<(String, Vec<u8>)>),
    /// The store holds this many output times, its chunks above.
    Written(u32),
    /// The voxel run is made of the bundle's files (its worker not started): the page keeps
    /// what it keeps, or refuses it ([`Runner::proceed`]).
    Planned(Arc<HccPlan>),
    /// voxstrata is loaded: the voxel run sets up.
    SettingUp,
    /// The voxel run is set up: its store may be made.
    VoxelSetup(Box<VoxelSetup>),
    /// An output time of the voxel run, whole: the store holds it once taken.
    VoxelFrame(Box<VoxelFrame>),
    /// The run ended, s since it started.
    Done {
        /// Since the run started, s.
        seconds: f64,
    },
    /// The run failed: voxstrata's message.
    Failed(String),
    /// The run could not go on, not by voxstrata.
    Broken(Broken),
}

/// A run: on the web the run worker.
pub trait Runner {
    /// Start a run of `request` (the panel starts one only when none runs).
    fn start(&mut self, request: &RunRequest);
    /// End the run at once (its worker ended: nothing more is posted).
    fn stop(&mut self);
    /// What the worker posted since the last call, in its order.
    fn take(&mut self) -> Vec<RunMessage>;
    /// Start the worker of the run planned ([`RunMessage::Planned`]): the page keeps what it
    /// will keep.
    fn proceed(&mut self) {}
    /// Save `parts`, joined, as the file `name` the reader downloads (a run's archive); why
    /// not, where it cannot.
    fn save(&mut self, name: &str, parts: &[crate::zip::Part]) -> Result<(), String> {
        let _ = (name, parts);
        Err("this window cannot save files".to_owned())
    }
}

/// Where a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The page's isolation is not known yet.
    Settling,
    /// Nothing runs: a run may start.
    Ready,
    /// voxstrata is fetched and compiled.
    Loading,
    /// The scene is meshed and the simulation set up.
    Meshing,
    /// The voxel simulation is set up.
    SettingUp,
    /// The output times come.
    Running,
    /// The run reached its end.
    Done,
    /// The run was stopped.
    Stopped,
    /// The run failed.
    Failed,
}

impl Phase {
    /// Its name (in the window's stats).
    pub fn name(self) -> &'static str {
        match self {
            Phase::Settling => "settling",
            Phase::Ready => "ready",
            Phase::Loading => "loading",
            Phase::Meshing => "meshing",
            Phase::SettingUp => "setting up",
            Phase::Running => "running",
            Phase::Done => "done",
            Phase::Stopped => "stopped",
            Phase::Failed => "failed",
        }
    }

    /// Whether a run goes on: Stop may end it, the inputs wait.
    pub fn running(self) -> bool {
        matches!(
            self,
            Phase::Loading | Phase::Meshing | Phase::SettingUp | Phase::Running
        )
    }
}

/// What the window does for the panel.
pub enum RunAction {
    /// Open the run's store (its mesh written, no output time yet).
    Open {
        /// The store.
        store: MemoryStore,
        /// The scene run.
        scene: Scene,
        /// The run's number: a later run's store replaces it.
        run: u32,
    },
    /// Read the run's store again: it holds more.
    Refresh,
}

pub(crate) use view::{input, number, row, whole};
use voxels::VoxelRun;

/// Where the panel's buttons and the panel are, for a page's tests.
#[derive(Clone, Copy, Debug)]
struct Places {
    run: Rect,
    stop: Rect,
    download: Rect,
    dose: Rect,
    panel: Rect,
}

/// The panel of a run in the browser: its inputs, the run's phase, progress, mode and timings,
/// and the store it writes.
pub struct RunPanel {
    runner: Box<dyn Runner>,
    scene: Scene,
    lobule: Lobule,
    minutes: u32,
    cores: u32,
    max_cores: u32,
    /// The machine's hardware threads: the cores of a run where the link names none.
    threads: u32,
    isolation: Option<Isolation>,
    phase: Phase,
    /// The cores of the next run, or of the run.
    mode: Mode,
    status: String,
    progress: Option<(u32, u32)>,
    /// The cells, transport and total wall times of the run, s.
    timings: Option<[f64; 3]>,
    /// The flow in through the portal veins ([`Progress::portal_inflow`]).
    portal_inflow: Option<f64>,
    /// What the panel shows of an output time once the store holds it.
    held: Option<Progress>,
    /// The run's mesh.
    meshed: Option<Meshed>,
    /// The run's store.
    store: Option<MemoryStore>,
    /// Whether the window was given the run's store.
    opened: bool,
    /// The run's number.
    run: u32,
    /// The scene and minutes of the run.
    asked: Option<RunRequest>,
    /// The bytes of output times a run may keep.
    keep_bytes: u64,
    /// What the link held that the panel does not know, to say.
    notes: Vec<String>,
    actions: Vec<RunAction>,
    places: Places,
    /// The HCC demo's inputs.
    hcc: HccSettings,
    /// The voxel run's store, once set up.
    voxels: Option<VoxelRun>,
    /// When the run started, s since the Unix epoch.
    started_at: f64,
    /// Whether a stop takes what the worker posted before it: a run planned then is not let go
    /// on ([`RunMessage::Planned`]).
    stopping: bool,
    /// The run's inputs the page's link (its element's attributes) named last: a change of the
    /// link takes those it changed alone ([`RunPanel::take_inputs`]).
    named: (LobuleRun, voxstrata_doc::hcc::HccRun),
    /// A change of the link's run inputs while a run went: taken as the run ends.
    waiting: Option<(LobuleRun, voxstrata_doc::hcc::HccRun)>,
    /// What the last download said (none: none was asked for).
    saved: Option<Result<String, String>>,
    /// Where the inputs' scroll area was drawn last (for tests).
    pub(crate) inputs_rect: Option<egui::Rect>,
}

/// The number of the next run in this page (in this process): each past every earlier one's,
/// whichever panel runs it, so that what the page holds of a run is never taken for another's.
fn next_run() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The status of a panel ready to run `scene`.
fn ready_status(scene: Scene) -> String {
    if scene.is_hcc() {
        return "Ready: Run sets up the tumour's voxels and simulates them in this browser."
            .to_owned();
    }
    format!(
        "Ready: Run meshes the {} and simulates it in this browser.",
        scene.noun()
    )
}

/// A time of the run, as the panel says it: "0 s", "45 s", "2 min", "2.5 min", "6 h",
/// "3 days".
fn time_text(seconds: f64) -> String {
    if seconds < 60.0 {
        format!("{} s", trimmed(seconds))
    } else if seconds < 3600.0 {
        format!("{} min", trimmed(seconds / 60.0))
    } else if seconds < 86_400.0 {
        format!("{} h", trimmed(seconds / 3600.0))
    } else if seconds == 86_400.0 {
        "1 day".to_owned()
    } else {
        format!("{} days", trimmed(seconds / 86_400.0))
    }
}

/// `v` with one decimal, none where it is whole.
fn trimmed(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

/// `n` with a comma between its thousands.
pub(crate) fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// `shown` (the inputs the form shows, as a link names them) with what `to` changed of `was`
/// (the link's last): each field `to` names anew, or no longer, taken; the rest kept.
fn changed<T>(shown: &T, was: &T, to: &T) -> T
where
    T: serde::Serialize + serde::de::DeserializeOwned + Clone,
{
    let object = |v: &T| match serde_json::to_value(v) {
        Ok(Value::Object(o)) => o,
        _ => serde_json::Map::new(),
    };
    let (mut taken, was, to_names) = (object(shown), object(was), object(to));
    let keys: std::collections::BTreeSet<&String> = was.keys().chain(to_names.keys()).collect();
    for key in keys {
        let (before, after) = (was.get(key), to_names.get(key));
        if before.filter(|v| !v.is_null()) != after.filter(|v| !v.is_null()) {
            match after {
                Some(v) => taken.insert(key.clone(), v.clone()),
                None => taken.remove(key),
            };
        }
    }
    serde_json::from_value(Value::Object(taken)).unwrap_or_else(|_| to.clone())
}

/// `settings` within what a page of `page_bytes` holds ([`HccSettings::within`]): what the
/// form shows and the run asks; a limit of the link's lowered is said in `notes`.
fn held_by_the_page(
    settings: HccSettings,
    page_bytes: u64,
    notes: &mut Vec<String>,
) -> HccSettings {
    let held = settings.within(page_bytes);
    let page = page_bytes >> 20;
    for (name, asked, kept, what) in [
        (
            "memory",
            settings.engine_mib,
            held.engine_mib,
            "the engine may use",
        ),
        (
            "keep",
            settings.keep_mib,
            held.keep_mib,
            "the result may take",
        ),
    ] {
        if kept != asked {
            notes.push(format!(
                "The link's hcc.{name}={asked} is more than the {page} MiB this page holds, so \
                 {what} {kept} MiB."
            ));
        }
    }
    held
}

/// `message` as the end of a sentence: no stop of its own.
pub(crate) fn clause(message: &str) -> &str {
    message.trim().trim_end_matches('.')
}

impl RunPanel {
    /// Where the inputs' scroll area was drawn last.
    pub fn inputs_rect(&self) -> Option<egui::Rect> {
        self.inputs_rect
    }

    /// The panel of a page of `link` (its `scene` and `workers`), on a machine of `threads`
    /// hardware threads, whose runs are `runner`'s.
    pub fn new(runner: Box<dyn Runner>, link: &PageLink, threads: u32) -> RunPanel {
        let mut notes = Vec::new();
        let asked = link.view.run.scene.as_deref();
        let scene = match asked.map(|id| (id, Scene::of(id))) {
            Some((_, Some(scene))) => scene,
            Some((id, None)) => {
                notes.push(format!(
                    "The link's scene={id} is not lobule2d, slab3d, slab3d150 or hcc, so the 2D \
                     lobule is shown."
                ));
                Scene::Lobule2d
            }
            None => Scene::Lobule2d,
        };
        let hcc = held_by_the_page(HccSettings::of(&link.view.run.hcc), KEEP_BYTES, &mut notes);
        let threads = threads.max(1);
        let cores = link.view.run.workers.map_or(threads, |w| w + 1);
        RunPanel {
            inputs_rect: None,
            runner,
            scene,
            // (a slab's own lobule is fixed: this is the 2D lobule's, for the panel's choice)
            lobule: Lobule::of(&link.view.run.lobule),
            minutes: link.view.run.lobule.minutes.unwrap_or(DEMO_MINUTES),
            cores,
            max_cores: threads.max(cores),
            threads,
            isolation: None,
            phase: Phase::Settling,
            mode: Mode { cores, why: None },
            status: "Setting up the page…".to_owned(),
            progress: None,
            timings: None,
            portal_inflow: None,
            held: None,
            meshed: None,
            store: None,
            opened: false,
            run: 0,
            asked: None,
            keep_bytes: KEEP_BYTES,
            notes,
            actions: Vec::new(),
            places: Places {
                run: Rect::NOTHING,
                stop: Rect::NOTHING,
                download: Rect::NOTHING,
                dose: Rect::NOTHING,
                panel: Rect::NOTHING,
            },
            hcc,
            voxels: None,
            started_at: 0.0,
            stopping: false,
            named: (link.view.run.lobule.clone(), link.view.run.hcc.clone()),
            waiting: None,
            saved: None,
        }
    }

    /// What the page's run asks for, as a link names it: the scene, the workers, and the HCC
    /// demo's inputs away from its defaults.
    pub fn browser_run(&self) -> BrowserRun {
        BrowserRun {
            scene: Some(self.scene.id().to_owned()),
            workers: self.workers(),
            hcc: if self.scene.is_hcc() {
                self.hcc.link()
            } else {
                Default::default()
            },
            lobule: if self.scene.is_hcc() {
                Default::default()
            } else if self.scene.is_slab() {
                self.lobule.link(self.minutes).of_slab()
            } else {
                self.lobule.link(self.minutes)
            },
        }
    }

    /// The output times the time bar holds before the run's store opens, s: those the run
    /// asks for, as far as the panel knows them.
    pub fn waiting_times(&self) -> Vec<f64> {
        if self.scene.is_hcc() {
            // the continuous model's come with its study: its end until then
            self.hcc
                .outputs(&[0.0, f64::from(self.hcc.days) * crate::hcc_plan::DAY_S])
        } else {
            (0..=self.minutes).map(|m| f64::from(m) * 60.0).collect()
        }
    }

    /// Where the run is.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The minutes the next run simulates.
    pub fn minutes(&self) -> u32 {
        self.minutes
    }

    /// The scene chosen.
    pub fn scene(&self) -> Scene {
        self.scene
    }

    /// The workers of the next run's pool as a link names them (`workers=`, 0 for a run on
    /// one core): none where the cores are the machine's.
    pub fn workers(&self) -> Option<u32> {
        (self.cores != self.threads).then(|| self.cores.saturating_sub(1))
    }

    /// Choose the cores of the next run, as the Cores input does (at least one, at most the
    /// machine's or the link's).
    pub fn choose_cores(&mut self, cores: u32) {
        self.cores = cores.clamp(1, self.max_cores);
        if !self.phase.running() {
            self.mode = self.planned();
        }
    }

    /// One sentence of where the run is.
    pub fn status(&self) -> &str {
        &self.status
    }

    /// The output times the run's store holds, of all; none before its mesh.
    pub fn progress(&self) -> Option<(u32, u32)> {
        self.progress
    }

    /// The cores of the run (or of the next), and why one where more were asked for.
    pub fn mode_line(&self) -> String {
        self.mode.line()
    }

    /// The wall time of the run in the cells, in the transport and in all; empty before the
    /// first output time.
    pub fn timings_line(&self) -> String {
        self.timings
            .map_or(String::new(), |[cells, transport, total]| {
                if transport.is_nan() {
                    // a voxel run's steps, cells and transport together
                    format!("Simulation {cells:.1} s · Total {total:.1} s")
                } else {
                    format!("Cells {cells:.1} s · Transport {transport:.1} s · Total {total:.1} s")
                }
            })
    }

    /// What flows into the lobule through its portal veins; empty before the first output time.
    pub fn inflow_line(&self) -> String {
        self.portal_inflow.map_or(String::new(), |inflow| {
            let units = match self.meshed.as_ref().map(|m| m.dimension) {
                Some(3) => "um^3/s",
                _ => "um^2/s",
            };
            format!(
                "Portal inflow {}",
                voxstrata_doc::format::format_quantity(inflow, units, 3)
            )
        })
    }

    /// What the link held that the panel does not know, once: to say in the window.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// What the window is to do for the run: open its store, read it again.
    pub fn take_actions(&mut self) -> Vec<RunAction> {
        std::mem::take(&mut self.actions)
    }

    /// Take the run inputs of `link` (an element's attributes changed, its scene the same) for
    /// the next run: of the lobule's, the duration and the HCC demo's, those whose attributes
    /// changed alone, the reader's other edits kept; while a run goes, as it ends (the run
    /// keeps its own).
    pub fn take_inputs(&mut self, link: &PageLink) {
        let named = (link.view.run.lobule.clone(), link.view.run.hcc.clone());
        if self.phase.running() {
            self.waiting = Some(named);
        } else {
            self.follow(named);
        }
    }

    /// Take the run inputs `named` of the page's link, those changed since it named them last.
    fn follow(&mut self, (lobule, hcc): (LobuleRun, voxstrata_doc::hcc::HccRun)) {
        let shown = self.lobule.link(self.minutes);
        let taken = changed(&shown, &self.named.0, &lobule);
        if taken != shown {
            self.lobule = Lobule::of(&taken);
            self.minutes = taken.minutes.unwrap_or(DEMO_MINUTES);
        }
        let shown = self.hcc.link();
        let taken = changed(&shown, &self.named.1, &hcc);
        if taken != shown {
            let held = held_by_the_page(HccSettings::of(&taken), self.keep_bytes, &mut self.notes);
            self.set_hcc(held);
        }
        self.named = (lobule, hcc);
    }

    /// The number of the panel's last run (0: none yet); a page's runs are numbered apart from
    /// every other's.
    pub fn run(&self) -> u32 {
        self.run
    }

    /// Whether the run's store is the run `run`'s (a later run replaced it).
    pub fn is_current(&self, run: u32) -> bool {
        self.run == run
    }

    /// Hold the run's store to `bytes` (tests: less than [`KEEP_BYTES`]).
    pub fn keep_at_most(&mut self, bytes: u64) {
        self.keep_bytes = bytes;
        if !self.phase.running() {
            self.hcc = self.hcc.within(bytes);
        }
    }

    /// The mode of a run of the cores chosen.
    fn planned(&self) -> Mode {
        match &self.isolation {
            Some(Isolation {
                isolated: false,
                why,
            }) => Mode {
                cores: 1,
                why: why.clone(),
            },
            _ => Mode {
                cores: self.cores,
                why: None,
            },
        }
    }

    /// The mode a run says it is on, with why it is on one core where it says nothing of it
    /// and the panel knows (the page is not isolated, so its worker was asked for one core).
    fn why_kept(&self, mode: Mode) -> Mode {
        match (&mode.why, &self.mode.why) {
            (None, Some(why)) if mode.cores == 1 && self.mode.cores == 1 => Mode {
                cores: 1,
                why: Some(why.clone()),
            },
            _ => mode,
        }
    }

    /// The request of the next run.
    fn request(&self) -> RunRequest {
        RunRequest {
            scene: self.scene,
            lobule: if self.scene.is_slab() {
                Lobule::SLAB
            } else {
                self.lobule
            },
            minutes: self.minutes,
            cores: self.planned().cores,
            // the limits within what the page holds (the link keeps the reader's)
            hcc: self.hcc.within(self.keep_bytes),
        }
    }

    /// Start a run (none while one goes on, nor before the page settled).
    pub fn start(&mut self) {
        if self.phase == Phase::Settling || self.phase.running() {
            return;
        }
        let request = self.request();
        self.run = next_run();
        self.store = Some(MemoryStore::new());
        self.opened = false;
        self.progress = None;
        self.timings = None;
        self.portal_inflow = None;
        self.held = None;
        self.meshed = None;
        self.voxels = None;
        self.saved = None;
        self.started_at = now_s();
        self.mode = self.planned();
        self.phase = Phase::Loading;
        self.status = "Loading voxstrata…".to_owned();
        self.runner.start(&request);
        self.asked = Some(request);
    }

    /// Stop the run: what its worker posted before is kept, its store read again.
    pub fn stop(&mut self) {
        if !self.phase.running() {
            return;
        }
        // what the worker posted before the stop is the run's (but a plan: its worker never
        // starts)
        self.stopping = true;
        self.take_messages();
        self.stopping = false;
        if !self.phase.running() {
            return;
        }
        self.runner.stop();
        let loading = self.phase == Phase::Loading;
        self.phase = Phase::Stopped;
        self.finish("stopped", None);
        let (written, times) = self.store_written();
        if written > 0 {
            if let Some((_, total)) = self.progress {
                self.progress = Some((written, total));
            }
            if !self.opened {
                self.open();
            } else {
                self.actions.push(RunAction::Refresh);
            }
            let at = times
                .get(written as usize - 1)
                .map_or(String::new(), |t| time_text(*t));
            self.status = if written == 1 {
                format!("Stopped at {at}: the 1 output time computed stays.")
            } else {
                format!("Stopped at {at}: the {written} output times computed stay.")
            };
        } else {
            if !self.opened {
                self.progress = None;
            }
            self.status = if loading {
                "Stopped while voxstrata loaded: nothing was computed.".to_owned()
            } else {
                "Stopped before the first output time: nothing was computed.".to_owned()
            };
        }
    }

    /// How far the run's store is written as it says itself (its root's `written`), and its
    /// output times.
    fn store_written(&self) -> (u32, Vec<f64>) {
        let root = self
            .store
            .as_ref()
            .and_then(|s| s.bytes("zarr.json"))
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        let Some(mut attributes) = root.as_ref().map(|r| &r["attributes"]) else {
            return (0, Vec::new());
        };
        // a store of voxels (result/5) holds its root's under `voxstrata`
        if attributes.get("voxstrata").is_some() {
            attributes = &attributes["voxstrata"];
        }
        let written = attributes["written"].as_u64().unwrap_or(0) as u32;
        let times = attributes["times"]
            .as_array()
            .map(|t| t.iter().filter_map(serde_json::Value::as_f64).collect())
            .unwrap_or_default();
        (written, times)
    }

    /// Give the window the run's store.
    fn open(&mut self) {
        if let Some(store) = &self.store {
            self.opened = true;
            self.actions.push(RunAction::Open {
                store: store.clone(),
                scene: self.asked.as_ref().map_or(self.scene, |a| a.scene),
                run: self.run,
            });
        }
    }

    /// Take what the run's worker posted: the panel's state, the store's chunks, what the
    /// window is to do.
    pub fn update(&mut self) {
        self.take_messages();
        // the link's inputs changed while the run went: the next run's
        if !self.phase.running()
            && let Some(named) = self.waiting.take()
        {
            self.follow(named);
        }
    }

    fn take_messages(&mut self) {
        for message in self.runner.take() {
            self.take(message);
        }
    }

    fn take(&mut self, message: RunMessage) {
        if let RunMessage::Settled(isolation) = message {
            self.isolation = Some(isolation);
            if !self.phase.running() {
                self.mode = self.planned();
            }
            if self.phase == Phase::Settling {
                self.phase = Phase::Ready;
                self.status = ready_status(self.scene);
            }
            return;
        }
        // a stopped or ended run's messages are not the panel's
        if !self.phase.running() {
            return;
        }
        let noun = self.asked.as_ref().map_or(self.scene, |a| a.scene).noun();
        match message {
            RunMessage::Settled(_) => {}
            RunMessage::Meshing => {
                self.phase = Phase::Meshing;
                self.status = format!("Meshing the {noun} and setting up the simulation…");
            }
            RunMessage::Meshed(meshed) => {
                let keeps = meshed
                    .bytes_per_time
                    .saturating_mul(u64::from(meshed.times));
                if keeps > self.keep_bytes {
                    let scene = self.asked.as_ref().map_or(self.scene, |a| a.scene);
                    self.end(format!(
                        "The run would keep {} of output times, more than the {} this page \
                         keeps: {}.",
                        format_bytes(keeps),
                        format_bytes(self.keep_bytes),
                        scene.smaller()
                    ));
                    return;
                }
                let (shape, angle) = if meshed.dimension == 2 {
                    ("triangles", "the smallest angle")
                } else {
                    ("tetrahedra", "the smallest dihedral angle")
                };
                self.status = format!(
                    "Meshed in {:.1} s: {} {shape}, {angle} {:.1}°. Running…",
                    meshed.seconds,
                    grouped(meshed.elements),
                    meshed.quality_deg
                );
                self.phase = Phase::Running;
                self.progress = Some((0, meshed.times));
                self.mode = self.why_kept(meshed.mode.clone());
                self.meshed = Some(meshed);
            }
            RunMessage::Progress(progress) => self.held = Some(progress),
            RunMessage::Planned(plan) => self.keep_or_refuse(&plan),
            RunMessage::Broken(broken) => self.broken(&broken),
            RunMessage::SettingUp => {
                self.phase = Phase::SettingUp;
                let grid = self.asked.as_ref().map_or(self.hcc, |a| a.hcc).grid;
                self.status = format!("Setting up the simulation of {grid}³ voxels…");
            }
            RunMessage::VoxelSetup(setup) => self.set_up(*setup),
            RunMessage::VoxelFrame(frame) => self.frame(&frame),
            RunMessage::Chunks(chunks) => {
                if let Some(store) = &self.store {
                    for (key, bytes) in chunks {
                        store.insert(&key, bytes);
                    }
                }
            }
            RunMessage::Written(written) => {
                if !self.opened {
                    self.open();
                } else {
                    self.actions.push(RunAction::Refresh);
                }
                if let Some((_, total)) = self.progress {
                    self.progress = Some((written, total));
                }
                // the output time the store now holds: what the panel shows of it
                if let Some(held) = self.held.take_if(|h| h.index < written) {
                    self.timings = Some([held.cells_s, held.transport_s, held.seconds]);
                    self.portal_inflow = held.portal_inflow;
                    self.mode = self.why_kept(held.mode);
                }
            }
            RunMessage::Done { seconds } => {
                // its worker idle holds the memory of its run: it ends
                self.runner.stop();
                self.phase = Phase::Done;
                if let Some(t) = &mut self.timings {
                    t[2] = seconds;
                }
                self.finish("done", Some(seconds));
                let simulated = match &self.asked {
                    Some(a) if a.scene.is_hcc() => {
                        let days = a.hcc.days;
                        if days == 1 {
                            "1 day".to_owned()
                        } else {
                            format!("{days} days")
                        }
                    }
                    Some(a) => format!("{} min", a.minutes),
                    None => format!("{} min", self.minutes),
                };
                self.status = format!("Done: {simulated} simulated in {seconds:.1} s.");
                if self.opened {
                    self.actions.push(RunAction::Refresh);
                }
            }
            RunMessage::Failed(why) => self.fail(&why),
        }
    }

    /// End the run with `why` (voxstrata's message, or the worker's).
    fn fail(&mut self, why: &str) {
        let scene = self.asked.as_ref().map_or(self.scene, |a| a.scene);
        let then = if scene.is_hcc() {
            if why.contains("memory.maximumPages") || why.contains("out of memory") {
                // the engine's memory: more, where the page allows it, or less to hold
                let most = HccSettings {
                    engine_mib: u32::MAX,
                    ..HccSettings::DEMO
                }
                .bounded()
                .within(self.keep_bytes)
                .engine_mib;
                let asked = self
                    .asked
                    .as_ref()
                    .map_or(self.hcc.engine_mib, |a| a.hcc.engine_mib);
                if asked < most {
                    format!(
                        "Raise the engine memory (up to {}), or choose a smaller grid.",
                        crate::hcc_form::mib(most)
                    )
                } else {
                    format!(
                        "Its engine memory is the most this page allows ({}): choose a smaller \
                         grid.",
                        crate::hcc_form::mib(most)
                    )
                }
            } else {
                "Change the inputs and run again.".to_owned()
            }
        } else if scene.is_slab() {
            "Run it again, or choose another scene.".to_owned()
        } else {
            "Change the lobule and run again.".to_owned()
        };
        self.end(format!("The run failed: {}. {then}", clause(why)));
    }

    /// The run could not go on, not by voxstrata: said, with what to do about it.
    fn broken(&mut self, broken: &Broken) {
        self.end(match broken {
            Broken::Bundle(why) => format!(
                "The run could not start: {}. Reload the page to read the demo's files again.",
                clause(why)
            ),
            Broken::Worker(why) => format!(
                "The run failed: {}. Run it again; if it fails again, reload the page.",
                clause(why)
            ),
        });
    }

    /// End the run as failed, saying `status`: its worker (and its kernel workers) ended, what
    /// its store holds kept.
    fn end(&mut self, status: String) {
        self.runner.stop();
        self.phase = Phase::Failed;
        self.finish("failed", None);
        self.status = status;
        if self.opened {
            self.actions.push(RunAction::Refresh);
        }
    }

    /// What the panel shows, for a page's tests (`stats().run`), its places in the page's
    /// CSS pixels (`zoom`: CSS pixels a point).
    pub fn report(&self, zoom: f32) -> serde_json::Value {
        let css = |r: Rect| {
            [
                r.min.x * zoom,
                r.min.y * zoom,
                r.max.x * zoom,
                r.max.y * zoom,
            ]
        };
        let hcc = self.scene.is_hcc().then(|| {
            let asked = self.asked.as_ref().map_or(self.hcc, |a| a.hcc);
            json!({
                "settings": {
                    "model": if asked.exclusive() { "exclusive" } else { "continuous" },
                    "grid": asked.grid,
                    "dose_nm": asked.dose_nm,
                    "days": asked.days,
                    "engine_mib": asked.engine_mib,
                    "keep_mib": asked.keep_mib,
                },
                "form": {"dose_nm": self.hcc.dose_nm, "grid": self.hcc.grid},
                "runtime": self.runtime_line(),
                "states": self.states_line(),
                "counts": self.state_counts().into_iter().map(|(s, n)| json!({"state": s, "voxels": n})).collect::<Vec<_>>(),
                "initial": self.initial_tumour(),
                "memory_bytes": self.voxels.as_ref().map(|v| v.memory_bytes),
                "grouped_cells": self.voxels.as_ref().map(|v| v.grouped_cells),
                "events": self.voxels.as_ref().map(|v| v.writer.events()),
                "saved": self.saved.as_ref().map(|s| match s {
                    Ok(name) => json!({"name": name}),
                    Err(why) => json!({"error": why}),
                }),
            })
        });
        json!({
            "phase": self.phase.name(),
            "scene": self.scene.id(),
            "status": self.status,
            "mode": self.mode_line(),
            "progress": self.progress,
            "timings": self.timings_line(),
            "inflow": self.inflow_line(),
            "store_bytes": self.store.as_ref().map(MemoryStore::size),
            "hcc": hcc,
            "places": {
                "run": css(self.places.run),
                "stop": css(self.places.stop),
                "download": css(self.places.download),
                "dose": css(self.places.dose),
                "panel": css(self.places.panel),
            },
        })
    }
}

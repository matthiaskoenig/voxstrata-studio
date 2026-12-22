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

use std::sync::Arc;

use egui::{Color32, Rect, RichText, Sense, Ui, vec2};
use serde_json::{Value, json};
use voxstrata_doc::BrowserRun;
use voxstrata_io::zarr3::MemoryStore;
use voxstrata_ui::widgets::{primary_button, section, segmented};
use voxstrata_ui::{icons, text, theme_in, weight};

use crate::about::format_bytes;
use crate::app::PageLink;
use crate::hcc_form::{HccPlan, HccSettings, STATES};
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
}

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
    /// The run failed: voxstrata's message, or why the worker stopped.
    Failed(String),
}

/// A run: on the web the run worker.
pub trait Runner {
    /// Start a run of `request` (the panel starts one only when none runs).
    fn start(&mut self, request: &RunRequest);
    /// End the run at once (its worker ended: nothing more is posted).
    fn stop(&mut self);
    /// What the worker posted since the last call, in its order.
    fn take(&mut self) -> Vec<RunMessage>;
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

/// Where the panel's buttons and the panel are, for a page's tests.
#[derive(Clone, Copy, Debug)]
struct Places {
    run: Rect,
    stop: Rect,
    download: Rect,
    dose: Rect,
    panel: Rect,
}

/// A voxel run's store and what the panel shows of it.
struct VoxelRun {
    writer: HccStore,
    /// The distinct points of its cell model.
    grouped_cells: u64,
    /// The bytes of the engine's memory, as last said.
    memory_bytes: u64,
    /// Since the run started, when voxstrata was loaded and when the run was set up, s.
    loaded_s: f64,
    set_up_s: f64,
    /// The wall time of its steps so far, s.
    simulation_s: f64,
    /// What the last output time held.
    last: FrameSummary,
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
    /// What the last download said (none: none was asked for).
    saved: Option<Result<String, String>>,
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
fn grouped(n: u64) -> String {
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

/// `message` as the end of a sentence: no stop of its own.
pub(crate) fn clause(message: &str) -> &str {
    message.trim().trim_end_matches('.')
}

impl RunPanel {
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
        let threads = threads.max(1);
        let cores = link.view.run.workers.map_or(threads, |w| w + 1);
        RunPanel {
            runner,
            scene,
            lobule: if scene.is_slab() {
                Lobule::SLAB
            } else {
                Lobule::DEMO
            },
            minutes: 30,
            cores,
            max_cores: threads.max(cores),
            threads,
            isolation: None,
            phase: Phase::Settling,
            mode: Mode { cores, why: None },
            status: "Setting up the page…".to_owned(),
            progress: None,
            timings: None,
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
            hcc: HccSettings::of(&link.view.run.hcc),
            voxels: None,
            started_at: 0.0,
            saved: None,
        }
    }

    /// The HCC demo's inputs.
    pub fn hcc(&self) -> &HccSettings {
        &self.hcc
    }

    /// Change the HCC demo's inputs, as the form does (within their bounds; not while a run
    /// goes on).
    pub fn set_hcc(&mut self, settings: HccSettings) {
        if !self.phase.running() {
            self.hcc = settings.bounded();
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
        }
    }

    /// The output times the time bar holds before the run's store opens, s: those the run
    /// asks for, as far as the panel knows them.
    pub fn waiting_times(&self) -> Vec<f64> {
        if self.scene.is_hcc() {
            // the continuous model's come with its study: its end until then
            self.hcc
                .outputs(&[0.0, f64::from(self.hcc.days) * crate::hcc_form::DAY_S])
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

    /// What the link held that the panel does not know, once: to say in the window.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// What the window is to do for the run: open its store, read it again.
    pub fn take_actions(&mut self) -> Vec<RunAction> {
        std::mem::take(&mut self.actions)
    }

    /// Whether the run's store is the run `run`'s (a later run replaced it).
    pub fn is_current(&self, run: u32) -> bool {
        self.run == run
    }

    /// Hold the run's store to `bytes` (tests: less than [`KEEP_BYTES`]).
    pub fn keep_at_most(&mut self, bytes: u64) {
        self.keep_bytes = bytes;
    }

    /// The store of the run (none before a run).
    pub fn store(&self) -> Option<&MemoryStore> {
        self.store.as_ref()
    }

    /// The exclusive HCC tumour as the run's first output time holds it.
    pub fn initial_tumour(&self) -> Option<&InitialTumour> {
        self.voxels.as_ref().and_then(|v| v.writer.initial())
    }

    /// The voxels in each state of the exclusive HCC model at the last output time, with the
    /// state's name.
    pub fn state_counts(&self) -> Vec<(&'static str, u64)> {
        self.voxels.as_ref().map_or_else(Vec::new, |v| {
            STATES
                .iter()
                .copied()
                .zip(v.last.counts.iter().copied())
                .collect()
        })
    }

    /// The name of the run's archive.
    fn archive_name(&self) -> String {
        let s = self.asked.as_ref().map_or(self.hcc, |a| a.hcc);
        let model = if s.exclusive() {
            "exclusive"
        } else {
            "continuous"
        };
        format!("hcc-{model}-{}.zip", s.grid)
    }

    /// The archive of the voxel run's store (`result.zarr/` and its files, ZIP): its parts;
    /// none before the run's store is made.
    pub fn archive(&self) -> Option<Result<Vec<crate::zip::Part>, String>> {
        let store = self.voxels.as_ref()?.writer.store();
        let files: Vec<(String, crate::zip::Part)> = store
            .entries()
            .into_iter()
            .map(|(k, v)| (format!("result.zarr/{k}"), v))
            .collect();
        Some(crate::zip::archive(&files, now_s()))
    }

    /// Download the voxel run's store as a ZIP, through the page (once its first output time
    /// is written); what the panel then says.
    pub fn download(&mut self) {
        let Some(parts) = self.archive() else {
            return;
        };
        let name = self.archive_name();
        let said = parts.and_then(|parts| self.runner.save(&name, &parts).map(|()| name));
        self.saved = Some(said.map_err(|why| {
            format!(
                "The archive could not be saved: {}. Try again.",
                clause(&why)
            )
        }));
    }

    /// What the last download said: the archive's name, or why it failed.
    pub fn saved(&self) -> Option<&Result<String, String>> {
        self.saved.as_ref()
    }

    /// The engine's memory, its limit and the cell model's groups of the voxel run: "412 MiB of
    /// 1 GiB engine memory · 37 cell groups"; empty before it is set up.
    pub fn runtime_line(&self) -> String {
        let Some(v) = &self.voxels else {
            return String::new();
        };
        let limit = self.asked.as_ref().map_or(self.hcc, |a| a.hcc).engine_mib;
        format!(
            "{} of {} engine memory · {} cell groups",
            format_bytes(v.memory_bytes),
            crate::hcc_form::mib(limit),
            grouped(v.grouped_cells)
        )
    }

    /// The voxels in each state of the exclusive model (the liver's but) and the events so far:
    /// "Sensitive 120 · Resistant 65 · Dead 3 · Cleared 0 · 41 events"; empty before.
    pub fn states_line(&self) -> String {
        let Some(v) = &self.voxels else {
            return String::new();
        };
        let mut parts: Vec<String> = self
            .state_counts()
            .into_iter()
            .skip(1)
            // (the first word: the line is a panel's width)
            .map(|(state, n)| {
                let short = state.split(' ').next().unwrap_or(state);
                format!("{short} {}", grouped(n))
            })
            .collect();
        if !parts.is_empty() {
            let events = v.writer.events();
            parts.push(if events == 1 {
                "1 event".to_owned()
            } else {
                format!("{} events", grouped(events))
            });
        }
        parts.join(" · ")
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
            hcc: self.hcc,
        }
    }

    /// Start a run (none while one goes on, nor before the page settled).
    pub fn start(&mut self) {
        if self.phase == Phase::Settling || self.phase.running() {
            return;
        }
        let request = self.request();
        self.run += 1;
        self.store = Some(MemoryStore::new());
        self.opened = false;
        self.progress = None;
        self.timings = None;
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
        // what the worker posted before the stop is the run's
        self.take_messages();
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

    /// Write the end of the voxel run into its store, as `status` (`done`, `stopped`,
    /// `failed`): what it took, and where it ran to its end (`seconds` since it started), when
    /// it ended.
    fn finish(&mut self, status: &str, seconds: Option<f64>) {
        let threads = self.mode.cores;
        let why = self.mode.why.clone();
        let Some(v) = &mut self.voxels else {
            return;
        };
        let total = seconds.unwrap_or(v.set_up_s + v.simulation_s);
        let mut phases = std::collections::BTreeMap::new();
        phases.insert("module_loading".to_owned(), v.loaded_s);
        phases.insert("model_setup".to_owned(), (v.set_up_s - v.loaded_s).max(0.0));
        phases.insert("numerical_simulation".to_owned(), v.simulation_s);
        phases.insert("total".to_owned(), total);
        let runtime = json!({
            "status": status,
            "threads": threads,
            "one_core_why": why,
            "engine_memory_bytes": v.memory_bytes,
            "grouped_cells": v.grouped_cells,
            "output_times": v.writer.written(),
            "events": v.writer.events(),
            "phases_s": phases,
        });
        let ended = seconds.map(|_| (now_s(), phases.clone()));
        v.writer.finish(&runtime, ended);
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

    /// The voxel run is set up: refused where its store would keep more than the page (or its
    /// result limit) holds, else its store made and opened.
    fn set_up(&mut self, setup: VoxelSetup) {
        let plan = setup.plan.clone();
        let keeps = plan.bytes_kept();
        let limit = plan.settings.keep_bytes();
        if keeps > self.keep_bytes.min(limit) {
            self.end(if limit < self.keep_bytes {
                format!(
                    "The run would keep {} of output times, more than its result limit of {}: \
                     raise the limit (up to {}), or choose a smaller grid or a shorter duration.",
                    format_bytes(keeps),
                    format_bytes(limit),
                    format_bytes(self.keep_bytes)
                )
            } else {
                format!(
                    "The run would keep {} of output times, more than the {} this page keeps: \
                     {}.",
                    format_bytes(keeps),
                    format_bytes(self.keep_bytes),
                    Scene::Hcc.smaller()
                )
            });
            return;
        }
        let Some(store) = self.store.clone() else {
            return;
        };
        let resources = json!({
            "threads": self.asked.as_ref().map_or(self.cores, |a| a.cores),
            "engine_memory_mib": plan.settings.engine_mib,
            "result_memory_mib": plan.settings.keep_mib,
            "page_keeps_bytes": self.keep_bytes,
        });
        let writer = match HccStore::create(store, &setup, &resources, self.started_at) {
            Ok(writer) => writer,
            Err(why) => {
                self.fail(&why);
                return;
            }
        };
        let s = plan.settings;
        self.status = format!(
            "Set up in {:.1} s: {}³ voxels of {} µm, {} cell groups. Running…",
            setup.seconds,
            s.grid,
            voxstrata_doc::hcc::tenth(s.voxel_um()),
            grouped(setup.grouped_cells)
        );
        self.phase = Phase::Running;
        self.progress = Some((0, plan.times.len() as u32));
        self.mode = self.why_kept(setup.mode.clone());
        self.voxels = Some(VoxelRun {
            writer,
            grouped_cells: setup.grouped_cells,
            memory_bytes: setup.memory_bytes,
            loaded_s: setup.loaded_s,
            set_up_s: setup.seconds,
            simulation_s: 0.0,
            last: FrameSummary::default(),
        });
        self.open();
    }

    /// An output time of the voxel run: written into its store, counted, and read again.
    fn frame(&mut self, frame: &VoxelFrame) {
        let Some(v) = &mut self.voxels else {
            return;
        };
        match v.writer.append(frame) {
            Ok(summary) => {
                v.last = summary;
                v.memory_bytes = frame.memory_bytes;
                v.simulation_s = frame.simulation_s;
                let written = v.writer.written();
                if let Some((_, total)) = self.progress {
                    self.progress = Some((written, total));
                }
                self.timings = Some([frame.simulation_s, f64::NAN, frame.seconds]);
                self.mode = self.why_kept(frame.mode.clone());
                self.actions.push(RunAction::Refresh);
            }
            Err(why) => self.fail(&why),
        }
    }

    /// End the run with `why` (voxstrata's message, or the worker's).
    fn fail(&mut self, why: &str) {
        let scene = self.asked.as_ref().map_or(self.scene, |a| a.scene);
        let then = if scene.is_hcc() {
            "Change the inputs and run again."
        } else if scene.is_slab() {
            "Run it again, or choose another scene."
        } else {
            "Change the lobule and run again."
        };
        self.end(format!("The run failed: {}. {then}", clause(why)));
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

    /// The panel, in a side panel of the window.
    pub fn ui(&mut self, ui: &mut Ui) {
        let top = ui.cursor().min;
        self.inputs_ui(ui);
        ui.add_space(10.0);
        self.actions_ui(ui);
        self.places.panel = Rect::from_min_max(top, ui.min_rect().max);
    }

    /// Whether the panel's actions (Run and Stop, the run's status) stay in view under its
    /// inputs, which scroll ([`RunPanel::inputs_ui`], [`RunPanel::actions_ui`]): a form of
    /// more inputs than a window's height holds, the HCC demo's.
    pub fn pins_actions(&self) -> bool {
        self.scene.is_hcc()
    }

    /// Where the panel is, its inputs and its actions apart ([`RunPanel::pins_actions`]).
    pub fn hold_place(&mut self, rect: Rect) {
        self.places.panel = rect;
    }

    /// The panel's title and its inputs.
    pub fn inputs_ui(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let idle = !self.phase.running() && self.phase != Phase::Settling;
        let title = if self.scene.is_hcc() {
            "HCC demo"
        } else {
            "Lobule demo"
        };
        ui.horizontal(|ui| {
            ui.label(text(title, weight::SEMIBOLD).size(t.text.title));
        });
        ui.add_space(6.0);
        if self.scene.is_hcc() {
            self.hcc_inputs_ui(ui, idle);
        } else {
            self.lobule_inputs_ui(ui, idle);
        }
    }

    /// Run and Stop, the progress, the run's status and what it took, and for a voxel run its
    /// download.
    pub fn actions_ui(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            self.buttons(ui);
        });
        ui.add_space(8.0);
        self.progress_bar(ui);
        ui.add_space(6.0);
        let status_colour = if self.phase == Phase::Failed {
            p.error
        } else {
            p.text
        };
        // three lines kept for the status, whatever it says, so that nothing under it moves as
        // the run goes (a message of voxstrata's may take more)
        let rows = 3.0 * ui.text_style_height(&egui::TextStyle::Body);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), rows),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_min_height(rows);
                ui.add(egui::Label::new(RichText::new(&self.status).color(status_colour)).wrap());
            },
        );
        ui.add_space(4.0);
        // each line is there before the run says it, so that nothing moves as it comes
        for line in [self.mode_line(), self.timings_line()] {
            ui.add(
                egui::Label::new(
                    RichText::new(if line.is_empty() { " " } else { &line })
                        .color(p.muted)
                        .size(t.text.small),
                )
                .truncate(),
            );
        }
        if self.scene.is_hcc() {
            // the engine's memory and groups, and the states, in two lines kept each, whatever
            // they say
            for line in [self.runtime_line(), self.states_line()] {
                let rows = 2.0
                    * ui.text_style_height(&egui::TextStyle::Small)
                        .max(t.text.small + 3.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), rows),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_height(rows);
                        ui.add(
                            egui::Label::new(RichText::new(line).color(p.muted).size(t.text.small))
                                .wrap(),
                        );
                    },
                );
            }
            ui.add_space(8.0);
            self.download_ui(ui);
        }
        if !self.pins_actions() {
            ui.add_space(8.0);
            leaving_note(ui);
        }
    }

    /// The HCC demo's inputs, enabled where `idle`: its form, the threads and the memory's
    /// limits.
    fn hcc_inputs_ui(&mut self, ui: &mut Ui, idle: bool) {
        let t = theme_in(ui);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "A tumour of liver cancer in a 3 mm box of liver, given lenvatinib through \
                     its inlet face, simulated in this browser.",
                )
                .color(t.palette.muted)
                .size(t.text.small),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        leaving_note(ui);
        let mut hcc = self.hcc;
        // where the dose's slider is seen whole (none: scrolled out of the inputs' view)
        let dose = crate::hcc_form::inputs_ui(ui, &mut hcc, idle);
        self.places.dose = if ui.clip_rect().contains_rect(dose) {
            dose
        } else {
            Rect::NOTHING
        };
        ui.add_enabled_ui(idle, |ui| {
            section(ui, "Resources");
            self.cores_ui(ui, "CPU threads");
            crate::hcc_form::limits_ui(ui, &mut hcc, idle, self.keep_bytes);
        });
        if idle {
            self.hcc = hcc;
        }
    }

    /// Download, once the voxel run's store holds an output time, and what it said.
    fn download_ui(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let written = self.voxels.as_ref().map_or(0, |v| v.writer.written());
        let can = written > 0 && !self.phase.running();
        let response = ui
            .add_enabled(
                can,
                egui::Button::new(format!("{}  Download ZIP", icons::DOWNLOAD_SIMPLE))
                    .min_size(vec2(0.0, t.sizes.control)),
            )
            .on_disabled_hover_text(if written == 0 {
                "No output time is computed yet"
            } else {
                "Stop the run, or wait for its end"
            });
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can, "Download ZIP"));
        self.places.download = response.rect;
        if response.clicked() {
            self.download();
        }
        let (said, colour) = match &self.saved {
            Some(Ok(name)) => (format!("Saved {name}."), t.palette.muted),
            Some(Err(why)) => (why.clone(), t.palette.error),
            None => (
                "The images, the exact lineage, the events and the inputs, as result.zarr."
                    .to_owned(),
                t.palette.muted,
            ),
        };
        ui.add(egui::Label::new(RichText::new(said).color(colour).size(t.text.small)).wrap());
    }

    /// The cores of the next run, as `label` names them: at most the machine's, one where the
    /// page is not isolated (and why on hover).
    fn cores_ui(&mut self, ui: &mut Ui, label: &str) {
        let isolated = self.isolation.as_ref().is_none_or(|i| i.isolated);
        let mut cores = if isolated { self.cores } else { 1 };
        let response = ui
            .add_enabled_ui(isolated, |ui| {
                whole(ui, label, &mut cores, 1..=self.max_cores)
            })
            .inner;
        let response = match &self.isolation {
            Some(Isolation { why: Some(why), .. }) => {
                response.on_disabled_hover_text(format!("One core: {why}."))
            }
            _ => response,
        };
        if isolated && response.changed() {
            self.cores = cores;
            self.mode = self.planned();
        }
    }

    /// The lobule demo's inputs, enabled where `idle`: the scene, the lobule, its mesh, the
    /// duration and the cores.
    fn lobule_inputs_ui(&mut self, ui: &mut Ui, idle: bool) {
        let t = theme_in(ui);
        let p = t.palette;
        let mut index = Scene::LOBULE
            .iter()
            .position(|s| *s == self.scene)
            .unwrap_or(0);
        let labels: Vec<&str> = Scene::LOBULE.iter().map(|s| s.label()).collect();
        let changed = ui
            .add_enabled_ui(idle, |ui| segmented(ui, &mut index, &labels, None))
            .inner
            .changed();
        if changed {
            self.choose(Scene::LOBULE[index]);
        }
        if let Some(hint) = self.scene.hint() {
            ui.add_space(4.0);
            ui.label(RichText::new(hint).color(p.muted).size(t.text.small));
        }
        let free = idle && !self.scene.is_slab();
        let mut lobule = if self.scene.is_slab() {
            Lobule::SLAB
        } else {
            self.lobule
        };
        ui.add_enabled_ui(free, |ui| {
            section(ui, "Lobule");
            number(ui, "Radius (µm)", &mut lobule.radius_um, 100.0..=600.0, 0);
            whole(ui, "Rings", &mut lobule.rings, 0..=4);
            number(ui, "Jitter", &mut lobule.jitter, 0.0..=0.25, 2);
            whole(ui, "Seed", &mut lobule.seed, 0..=9999);
            number(
                ui,
                "Central vein (µm)",
                &mut lobule.central_um,
                1.0..=200.0,
                0,
            );
            number(
                ui,
                "Portal veins (µm)",
                &mut lobule.portal_um,
                1.0..=200.0,
                0,
            );
            section(ui, "Mesh");
            number(ui, "Wall size (µm)", &mut lobule.wall_um, 2.0..=100.0, 0);
            number(
                ui,
                "Interior size (µm)",
                &mut lobule.interior_um,
                2.0..=200.0,
                0,
            );
        });
        if free {
            self.lobule = lobule;
        }
        ui.add_enabled_ui(idle, |ui| {
            section(ui, "Simulation");
            whole(ui, "Duration (min)", &mut self.minutes, 1..=1440);
            self.cores_ui(ui, "Cores");
        });
    }

    /// The panel's bar where the window is narrow: Run, Stop and the progress (the inputs in
    /// the side panel, which the title bar opens).
    pub fn bar_ui(&mut self, ui: &mut Ui) {
        let top = ui.max_rect();
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            self.buttons(ui);
            let room = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(vec2(room, 18.0), Sense::hover());
            self.paint_progress(ui, rect);
        });
        self.places.panel = top;
    }

    /// Run and Stop.
    fn buttons(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let can_run = !self.phase.running() && self.phase != Phase::Settling;
        let run = ui
            .add_enabled_ui(can_run, |ui| {
                primary_button(ui, &format!("{}  Run", icons::PLAY))
            })
            .inner;
        run.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_run, "Run"));
        self.places.run = run.rect;
        if run.clicked() {
            self.start();
        }
        let can_stop = self.phase.running();
        let stop = ui
            .add_enabled(
                can_stop,
                egui::Button::new(format!("{}  Stop", icons::STOP))
                    .min_size(vec2(0.0, t.sizes.control_large)),
            )
            .on_disabled_hover_text("No run goes on");
        stop.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_stop, "Stop"));
        self.places.stop = stop.rect;
        if stop.clicked() {
            self.stop();
        }
    }

    /// The progress: a bar of the output times the store holds, and their count.
    fn progress_bar(&self, ui: &mut Ui) {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        self.paint_progress(ui, rect);
    }

    fn paint_progress(&self, ui: &Ui, rect: Rect) {
        let t = theme_in(ui);
        let p = t.palette;
        let label = self
            .progress
            .map_or(String::new(), |(w, n)| format!("{w} / {n}"));
        let font = egui::FontId::monospace(t.text.small);
        let g = ui.painter().layout_no_wrap(label.clone(), font, p.muted);
        // the count's room is that of the longest it can be, so the bar keeps its length
        let room = ui
            .painter()
            .layout_no_wrap(
                "9999 / 9999".to_owned(),
                egui::FontId::monospace(t.text.small),
                p.muted,
            )
            .size()
            .x;
        let track = Rect::from_min_max(
            rect.left_center() - vec2(0.0, 3.0),
            egui::pos2(rect.right() - room - 8.0, rect.center().y + 3.0),
        );
        ui.painter().rect_filled(track, 3.0, p.control);
        if let Some((w, n)) = self.progress.filter(|(_, n)| *n > 0) {
            let f = (w as f32 / n as f32).clamp(0.0, 1.0);
            let mut done = track;
            done.set_width(track.width() * f);
            let fill: Color32 = if self.phase == Phase::Failed {
                p.error
            } else {
                p.accent
            };
            ui.painter().rect_filled(done, 3.0, fill);
        }
        ui.painter().galley(
            egui::pos2(
                rect.right() - g.size().x,
                rect.center().y - g.size().y / 2.0,
            ),
            g,
            p.muted,
        );
        let said = self
            .progress
            .map_or("No output time yet".to_owned(), |(w, n)| {
                format!("{w} of {n} output times")
            });
        let response = ui.interact(rect, ui.scope_id().with("run-progress"), Sense::hover());
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, &said));
    }

    /// Choose `scene` for the next run.
    fn choose(&mut self, scene: Scene) {
        self.scene = scene;
        if matches!(self.phase, Phase::Ready) {
            self.status = ready_status(scene);
        }
    }
}

/// A row of a decimal input `value` within `range`, shown with `decimals`.
pub(crate) fn number(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    decimals: usize,
) -> egui::Response {
    let step = 10f64.powi(-(decimals as i32));
    input(ui, label, |ui| {
        ui.add(
            egui::DragValue::new(value)
                .range(range)
                .speed(step)
                .fixed_decimals(decimals),
        )
    })
}

/// A row of a whole-number input `value` within `range`.
pub(crate) fn whole(
    ui: &mut Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
) -> egui::Response {
    input(ui, label, |ui| {
        ui.add(egui::DragValue::new(value).range(range).speed(0.1))
    })
}

/// A row of the panel: `label`, then its input, at the row's right, read out by its label.
pub(crate) fn input(
    ui: &mut Ui,
    label: &str,
    add: impl FnOnce(&mut Ui) -> egui::Response,
) -> egui::Response {
    let t = theme_in(ui);
    let response = ui
        .horizontal(|ui| {
            ui.set_min_height(t.sizes.control);
            ui.label(RichText::new(label).color(t.palette.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_sized([72.0, t.sizes.control], |ui: &mut Ui| add(ui))
            })
            .inner
        })
        .inner;
    let name = label.to_owned();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, &name));
    response
}

/// That the run is the page's: it goes with the page.
fn leaving_note(ui: &mut Ui) {
    let t = theme_in(ui);
    ui.add(
        egui::Label::new(
            RichText::new(
                "The run is in this page: leaving the page stops it, and its output times go \
                 with it.",
            )
            .color(t.palette.muted)
            .size(t.text.small),
        )
        .wrap(),
    );
}

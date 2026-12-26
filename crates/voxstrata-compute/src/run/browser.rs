//! Runs in the page itself, by the engine of `@voxstrata/wasm`: which studies it takes
//! ([`browser_refusal`]), what a run of voxels writes ([`voxel_plan`]) and what the page keeps of it
//! ([`keep_refusal`]), and what its worker tells. The worker is the page's
//! (`voxstrata-studio-web`), so this module has no runner.
//!
//! The engine reads no files, so it takes three kinds of study: a lobule it meshes itself, a scene
//! that is meshed elsewhere and comes with its `mesh.json`, and a box of voxels without vessels
//! whose one solute passes the cells. The refusal follows the engine's own checks (`voxel.rs` and
//! `lib.rs` of voxstrata's `crates/voxstrata-wasm`, 0.3.0-rc.1), and the cases in
//! `tests/browser_cases` hold the two together.
//!
//! What only the mathematics of the cell model or its compiler can tell is left to the run: an
//! initial share of a compartment that is not the porosity's, an uptake no reaction names, a model
//! with events or delays, a tumour smaller than a voxel, and the options given to PETSc. The
//! engine's message is then shown at the field it is about ([`named`]).

use std::collections::BTreeSet;
use std::sync::Arc;

use contracts::{Derivation, ImageInfo, ImageKind, grid_dims, level_dims};
use serde_json::Value;
use voxstrata_data::sbml::{CellModel, Rule};
use voxstrata_doc::builder::check::{Checked, Engine, Layer, Level, MAX_MESSAGES, Message, cut};
use voxstrata_doc::builder::facts::Facts;
use voxstrata_doc::command::{At, Part};

use super::{RunFile, RunRequest, place_named};

/// The bytes of output times the page keeps of a run at most: the host budget of the web.
pub const KEEP_BYTES: u64 = 1 << 30;

/// The most a wasm32 memory holds, in pages of 64 KiB (4 GiB): the engine's limit at most.
pub const WASM32_PAGES: u32 = 65_536;

/// The most voxels along an axis of a grid the engine takes in the page.
pub const MAX_VOXELS_PER_AXIS: usize = 128;

/// The most voxels of a grid of the exclusive model, which has a cell in each.
pub const MAX_EXCLUSIVE_VOXELS: u64 = 90 * 90 * 90;

/// The names of the exclusive model's states, value `k` the `k`-th: the categories of its image
/// `cells.state`.
pub const STATES: [&str; 5] = [
    "Liver",
    "Sensitive tumour",
    "Resistant tumour",
    "Dead",
    "Cleared",
];

/// The cell outputs the engine has of the exclusive model besides those the study asks for: its
/// state and lineage, and the share of the living cells and of the debris.
pub const EXCLUSIVE_CELLS: [&str; 7] = [
    "state",
    "clone",
    "parent",
    "cell_id",
    "birth_s",
    "phi_cells",
    "phi_debris",
];

/// The lineage of the exclusive model exported exactly (uint32): its images are float32 previews,
/// exact only below 2^24.
pub const LINEAGE: [&str; 3] = ["clone", "parent", "cell_id"];

/// The parameters of the cell model that the exclusive model reads: the state it sets, and the
/// clocks it takes the hazards from.
const EXCLUSIVE_STATE: &str = "state_code";
const EXCLUSIVE_CLOCKS: [&str; 6] = [
    "integral_hazard_sensitive_divide",
    "integral_hazard_sensitive_death",
    "integral_hazard_sensitive_resistance",
    "integral_hazard_resistant_divide",
    "integral_hazard_resistant_death",
    "integral_hazard_clear_dead",
];

/// The axes of the vectors, x y z.
const AXES: [&str; 3] = ["x", "y", "z"];

// --- what the worker tells ---------------------------------------------------------------------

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
    /// `index.html`): `off` (the link's `coi=0`), `insecure` (a page not served safely, which has
    /// neither service workers nor Web Locks), `unsupported` (no service workers), `element`
    /// (a `<voxstrata-studio>` in a page not isolated), `none` (a page opened to show a store or
    /// the model editor, which is not isolated as it is opened), else its service worker did not start.
    pub fn found(isolated: bool, found: &str) -> Isolation {
        let why = match found {
            "off" => "the link turns cross-origin isolation off (coi=0)",
            "unsupported" => "this browser cannot isolate the page (it has no service workers)",
            // (a page read over http from another machine has no Web Locks either, by which the
            // page hears that a run's worker is gone)
            "insecure" => {
                "this page is not served safely (over https, or from this machine), so the \
                 browser does not isolate it; it does not tell either when the run's worker \
                 dies: the run then says that it is running until Stop"
            }
            "element" => "the page this view is in is not cross-origin isolated",
            // (a page opened to show a store or the model editor, on which a study was opened; a
            // page that a reload would not isolate has another reason. Its address has
            // `builder` since then, so it is isolated once it is loaded again; the study is not
            // in the address, so it is opened again from where it was saved)
            "none" => {
                "this page was not opened for a study and is not cross-origin isolated; save \
                 the study, reload the page and open the study again for all cores"
            }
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
    /// The flow into the lobule through its portal veins (their tag `portal_wall`), steady over the run:
    /// um^2/s in 2D (per um of the lobule's thickness), um^3/s in 3D; none without a perfusion.
    pub portal_inflow: Option<f64>,
    /// The cores it runs on.
    pub mode: Mode,
}

/// A run of voxels set up: what its store holds and what the engine took.
#[derive(Clone, Debug, PartialEq)]
pub struct VoxelSetup {
    /// What the run writes (the page's own plan, not the worker's).
    pub plan: Arc<VoxelPlan>,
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
/// [`RunEnd::Failed`]): each its own advice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Broken {
    /// The files of the engine could not be read, or are not what Studio reads.
    Bundle(String),
    /// The run's worker could not be started, took no message, or stopped.
    Worker(String),
}

// --- what a run of voxels writes ---------------------------------------------------------------

/// How the run worker reads an image of the run at an output time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageRead {
    /// A field of the study (`field(id)`).
    Field(String),
    /// A cell output (`cellValues(id)`).
    Cell(String),
    /// The pressure (`pressure`) or a component of the velocity (`vx`, `vy`, `vz`)
    /// (`property(id)`).
    Property(String),
    /// A component of a field's flux (`flux(id, axis)`).
    Flux(String, u8),
}

/// An image the run writes.
#[derive(Clone, Debug, PartialEq)]
pub struct PlannedImage {
    /// Its name in the store (`lenvatinib`, `cells.state`, `velocity_x`).
    pub name: String,
    /// How the worker reads it.
    pub read: ImageRead,
    /// Whether it is written at each output time (`fields/`), else once (`properties/`).
    pub timed: bool,
    /// What it is.
    pub info: ImageInfo,
    /// The names of its values, where they are categories.
    pub categories: Vec<String>,
}

/// What a run of voxels in the page writes.
#[derive(Clone, Debug, PartialEq)]
pub struct VoxelPlan {
    /// The images written.
    pub images: Vec<PlannedImage>,
    /// The cell outputs exported exactly as uint32 (the exclusive model's lineage).
    pub lineage: Vec<String>,
    /// The output times, s.
    pub times: Vec<f64>,
    /// The names and the bytes of the files the run reads: the scene, the study and the cell model.
    pub inputs: Vec<(String, Arc<[u8]>)>,
}

/// The voxels of an avascular scene.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// The voxels along x, y and z.
    pub dims: [usize; 3],
    /// The lower corner of the box, um.
    pub min_um: [f64; 3],
    /// The edge of a voxel, um.
    pub voxel_um: f64,
}

impl Grid {
    /// How many voxels there are; none past what 64 bits count.
    pub fn voxels(&self) -> Option<u64> {
        count(self.dims)
    }
}

/// The voxels of a grid of `dims`.
fn count(dims: [usize; 3]) -> Option<u64> {
    dims.iter().try_fold(1u64, |n, &d| n.checked_mul(d as u64))
}

/// The voxels of `scene`; none where it is not avascular, or its box is no grid.
pub fn grid(scene: &Value) -> Option<Grid> {
    let mesh = &scene["mesh"];
    if mesh["format"] != "avascular" {
        return None;
    }
    let corner = |k: usize| {
        let corner = mesh["bounds_um"][k].as_array()?;
        let values: Vec<f64> = corner.iter().map(Value::as_f64).collect::<Option<_>>()?;
        <[f64; 3]>::try_from(values).ok()
    };
    let (min_um, max_um) = (corner(0)?, corner(1)?);
    let voxel_um = mesh["voxel_um"].as_f64()?;
    let dims = grid_dims([min_um, max_um], voxel_um).ok()?;
    Some(Grid {
        dims,
        min_um,
        voxel_um,
    })
}

/// The items of a list; of anything else none.
fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn is_exclusive(study: &Value) -> bool {
    !study["voxel"]["exclusive"].is_null()
}

/// The image of `name` the run reads by `read`.
fn planned(name: &str, read: ImageRead, timed: bool, info: ImageInfo) -> PlannedImage {
    PlannedImage {
        name: name.to_owned(),
        read,
        timed,
        info,
        categories: Vec::new(),
    }
}

/// An image's description.
fn info(
    kind: ImageKind,
    long_name: &str,
    units: &str,
    description: &str,
    method: &str,
) -> ImageInfo {
    ImageInfo {
        long_name: long_name.to_owned(),
        units: units.to_owned(),
        kind,
        description: description.to_owned(),
        derivation: Derivation {
            method: method.to_owned(),
            inputs: Vec::new(),
            parameters: Vec::new(),
            level: None,
        },
    }
}

/// The description of the cell output `id`.
fn cell_image(id: &str) -> PlannedImage {
    let (long_name, units, description) = match id {
        "state" => (
            "Tissue state",
            "",
            "The state of each voxel: liver, sensitive or resistant tumour, dead, or cleared.",
        ),
        "clone" => (
            "Cell lineage: clone",
            "",
            "The founder clone of each voxel's cell, kept as it divides. A float32 preview, exact \
             below 2^24; the exact ids are in diagnostics/clone.",
        ),
        "parent" => (
            "Cell lineage: parent",
            "",
            "The parent of each voxel's cell (0: a founder, or no cell). A float32 preview, exact \
             below 2^24; the exact ids are in diagnostics/parent.",
        ),
        "cell_id" => (
            "Cell lineage: cell_id",
            "",
            "The id of each voxel's cell (0: no cell). A float32 preview, exact below 2^24; the \
             exact ids are in diagnostics/cell_id.",
        ),
        "birth_s" => (
            "Birth time",
            "s",
            "When each voxel's cell was born (0: an initial cell, or no cell).",
        ),
        "phi_cells" => (
            "Living cells",
            "",
            "The share of each voxel living cells fill.",
        ),
        "phi_debris" => (
            "Debris",
            "",
            "The share of each voxel dead cells' debris fills.",
        ),
        id => (id, "", "The value of the cell model in each voxel."),
    };
    let method = "The cell model at each output time.";
    let info = info(ImageKind::CellState, long_name, units, description, method);
    let read = ImageRead::Cell(id.to_owned());
    let mut image = planned(&format!("cells.{id}"), read, true, info);
    if id == "state" {
        image.categories = STATES.map(str::to_owned).to_vec();
    }
    image
}

/// The images a run of `study` writes: its fields, the cell outputs it asks for (with the state and
/// the lineage of the exclusive model), the fluxes it asks for, and the flow, which stays over a run
/// unless the exclusive model moves the fluid.
fn images(study: &Value) -> Vec<PlannedImage> {
    let exclusive = is_exclusive(study);
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let mut images = Vec::new();
    for id in items(&study["fields"])
        .iter()
        .filter_map(|f| text(&f["id"]))
    {
        let description = format!("The concentration of {id} in the fluid of each voxel.");
        let method = "Diffusion and Darcy advection between the two pressure faces; the other \
                      faces are sealed.";
        let info = info(ImageKind::Field, &id, "mM", &description, method);
        images.push(planned(&id, ImageRead::Field(id.clone()), true, info));
    }
    let voxel = &study["voxel"];
    images.extend(
        items(&voxel["cell_outputs"])
            .iter()
            .filter_map(Value::as_str)
            .map(cell_image),
    );
    if exclusive {
        images.extend(EXCLUSIVE_CELLS.map(cell_image));
    }
    for id in items(&voxel["fluxes"]).iter().filter_map(text) {
        for (k, axis) in AXES.iter().enumerate() {
            let info = info(
                ImageKind::Observation,
                &format!("Flux of {id} along {axis}"),
                "mM um/s",
                &format!("The flux of {id} along +{axis}, by advection and diffusion."),
                "The mean of the flux densities of a voxel's two faces along the axis.",
            );
            let read = ImageRead::Flux(id.clone(), k as u8);
            images.push(planned(&format!("flux.{id}.{axis}"), read, true, info));
        }
    }
    let kind = match exclusive {
        true => ImageKind::Field,
        false => ImageKind::Property,
    };
    let of_flow = |name: &str, id: &str, info| {
        planned(name, ImageRead::Property(id.to_owned()), exclusive, info)
    };
    let pressure = info(
        kind,
        "Pressure",
        "Pa",
        "The fluid's pressure at each voxel's centre.",
        "Darcy flow between the two pressure faces.",
    );
    images.push(of_flow("pressure", "pressure", pressure));
    for axis in AXES {
        let velocity = info(
            kind,
            &format!("Velocity along {axis}"),
            "um/s",
            &format!("The fluid's Darcy velocity along +{axis} at each voxel's centre."),
            "Darcy flow per unit of the whole area.",
        );
        let (name, id) = (format!("velocity_{axis}"), format!("v{axis}"));
        images.push(of_flow(&name, &id, velocity));
    }
    // (a study may ask for what the exclusive model has anyway)
    let mut names = BTreeSet::new();
    images.retain(|image| names.insert(image.name.clone()));
    images
}

/// The ids exported exactly by a run of `study`.
fn lineage(study: &Value) -> Vec<String> {
    match is_exclusive(study) {
        true => LINEAGE.map(str::to_owned).to_vec(),
        false => Vec::new(),
    }
}

/// What the run `request` of an avascular study writes; or a sentence that says why it has no plan.
pub fn voxel_plan(request: &RunRequest) -> Result<VoxelPlan, String> {
    let (study, scene) = (&request.study, &request.scene);
    if grid(scene).is_none() {
        return Err(
            "Only an avascular scene with a whole number of voxels is run as voxels.".into(),
        );
    }
    let times: Option<Vec<f64>> = items(&study["time"]["outputs"])
        .iter()
        .map(Value::as_f64)
        .collect();
    let times = times
        .filter(|times| !times.is_empty())
        .ok_or("The study gives no output times.")?;
    let model = study["cells"]["model"].as_str().unwrap_or_default();
    let file = file(&request.files, model).ok_or_else(|| {
        let model = cut(model);
        format!("The cell model {model} is not among the files of the study.")
    })?;
    let written = |value: &Value| -> Arc<[u8]> { format!("{value:#}\n").into_bytes().into() };
    let name = model.rsplit(['/', '\\']).next().unwrap_or(model);
    Ok(VoxelPlan {
        images: images(study),
        lineage: lineage(study),
        times,
        inputs: vec![
            ("scene.json".to_owned(), written(scene)),
            ("study.json".to_owned(), written(study)),
            (name.to_owned(), file.bytes.clone()),
        ],
    })
}

/// The file of `files` that the study or the scene names by `path`.
pub fn file<'a>(files: &'a [RunFile], path: &str) -> Option<&'a RunFile> {
    files.iter().find(|file| file.path == path)
}

/// The bytes the page keeps of all output times of a run of voxels: 4 for each voxel of an image at
/// each time (once for one that stays) and of each level of it, and of each id of the lineage. None
/// where the scene is no grid of voxels, or the number is past what 64 bits count.
pub fn kept_bytes(study: &Value, scene: &Value) -> Option<u64> {
    let grid = grid(scene)?;
    let level = |sum: u64, dims| sum.checked_add(count(dims)?);
    let voxels = level_dims(grid.dims).into_iter().try_fold(0, level)?;
    let images = images(study);
    let timed = images.iter().filter(|image| image.timed).count() as u64;
    let stays = images.len() as u64 - timed;
    let times = items(&study["time"]["outputs"]).len() as u64;
    let of_images = times.checked_mul(timed)?.checked_add(stays)?;
    let of_ids = times.checked_mul(lineage(study).len() as u64)?;
    let whole = voxels.checked_mul(of_images)?;
    let ids = grid.voxels()?.checked_mul(of_ids)?;
    whole.checked_add(ids)?.checked_mul(4)
}

/// Why the page does not keep the output times of a run of voxels, of which it keeps `most` bytes;
/// none where it does. This is the page's own limit and not the engine's.
pub fn keep_refusal(study: &Value, scene: &Value, most: u64) -> Option<Message> {
    grid(scene)?;
    let kept = kept_bytes(study, scene);
    if kept.is_some_and(|kept| kept <= most) {
        return None;
    }
    let kept = kept.map_or("more than can be counted".to_owned(), gib);
    let elsewhere = match is_exclusive(study) {
        true => "",
        false => ELSEWHERE,
    };
    let text = format!(
        "The run would keep {kept} of output times, and the browser keeps {} of a run. Give fewer \
         output times, ask for fewer images (voxel.cell_outputs, voxel.fluxes), or choose larger \
         voxels.{elsewhere}",
        gib(most)
    );
    Some(refused(Part::Study, "/time/outputs", text))
}

/// The same for a run on a mesh, whose size is known once it is made. `less` says, in a sentence, what
/// to change for fewer; none: what does so in any study.
pub fn mesh_keep_refusal(meshed: &Meshed, most: u64, less: Option<&str>) -> Option<Message> {
    let kept = meshed.bytes_per_time.checked_mul(meshed.times.into());
    if kept.is_some_and(|kept| kept <= most) {
        return None;
    }
    let kept = kept.map_or("more than can be counted".to_owned(), gib);
    let less = less.unwrap_or("Give fewer output times, or make the mesh coarser.");
    let text = format!(
        "The run would keep {kept} of output times, and the browser keeps {} of a run. \
         {less}{ELSEWHERE}",
        gib(most)
    );
    Some(refused(Part::Study, "/time/outputs", text))
}

/// `bytes` as a reader takes them in.
fn gib(bytes: u64) -> String {
    const GIB: f64 = (1u64 << 30) as f64;
    let bytes = bytes as f64;
    match bytes / GIB {
        gib if gib >= 0.95 => format!("{gib:.1} GiB"),
        gib if gib * 1024.0 >= 0.95 => format!("{:.1} MiB", gib * 1024.0),
        gib => format!("{:.1} KiB", gib * 1024.0 * 1024.0),
    }
}

// --- what the engine refuses --------------------------------------------------------------------

/// Where a study runs that the browser refuses.
const ELSEWHERE: &str = " Studio on this machine runs it.";

fn refused(part: Part, pointer: impl Into<String>, text: String) -> Message {
    Message {
        level: Level::Error,
        at: At::new(part, pointer.into()),
        text,
        layer: Layer::Target,
    }
}

/// The reasons found so far, no more of them than a check lists.
struct Reasons {
    found: Vec<Message>,
    /// Whether Studio runs the study on this machine, so far as the contracts let it.
    elsewhere: bool,
}

impl Reasons {
    fn add(&mut self, part: Part, pointer: impl Into<String>, text: impl Into<String>) {
        if self.found.len() < MAX_MESSAGES {
            self.found.push(refused(part, pointer, text.into()));
        }
    }

    /// Adds a reason that is only the browser's: the study may run elsewhere.
    fn here(&mut self, part: Part, pointer: impl Into<String>, text: &str) {
        let elsewhere = if self.elsewhere { ELSEWHERE } else { "" };
        self.add(part, pointer, format!("{text}{elsewhere}"));
    }
}

/// Why the browser does not run a study that was `checked`, given what is known of its files; every
/// reason, each at its field, and none for a study the engine starts. `mesh_json` says whether the
/// `mesh.json` of a scene that is meshed elsewhere is supplied.
///
/// Nothing is said of the names in the cell model until it is read, nor of a scene whose format is
/// not known: the check has said that. What needs the mathematics of the model is left to the run
/// (see the module).
pub fn browser_refusal(
    study: &Value,
    scene: &Value,
    checked: &Checked,
    facts: &Facts,
    mesh_json: bool,
) -> Vec<Message> {
    let format = scene["mesh"]["format"].as_str().unwrap_or_default();
    let mut reasons = Reasons {
        found: Vec::new(),
        // (the native engine does not run the exclusive model in a box)
        elsewhere: format != "avascular" || !is_exclusive(study),
    };
    match format {
        "avascular" => {
            of_grid(study, scene, &mut reasons);
            of_channel(study, &mut reasons);
        }
        "voxels" => reasons.here(
            Part::Scene,
            "/mesh/format",
            "The browser does not run a scene of vessels in voxels (mesh.format voxels): it runs \
             lobules, meshed scenes with their mesh.json, and boxes without vessels.",
        ),
        "gmsh" | "polygons" | "vessels" if !mesh_json => reasons.here(
            Part::Scene,
            "/mesh/path",
            "The browser reads no files and does not mesh this scene. Supply its mesh.json, which \
             voxstrata mesh writes.",
        ),
        _ => {}
    }
    for (i, map) in items(&scene["maps"]).iter().enumerate().take(MAX_MESSAGES) {
        let id = cut(map["id"].as_str().unwrap_or_default());
        let text = format!(
            "The browser reads no files, and the map '{id}' is one. It takes numbers and, on \
             lobules, tables over the zonation."
        );
        reasons.here(Part::Scene, format!("/maps/{i}"), &text);
    }
    if format != "avascular" && format != "voxels" && checked.engine == Some(Engine::Voxel) {
        reasons.here(
            Part::Study,
            "/voxel",
            "The browser runs this scene on the finite elements only, which take no voxel options: \
             leave voxel out.",
        );
    }
    let cells = &study["cells"];
    if cells["solver"] == "engine" {
        reasons.here(
            Part::Study,
            "/cells/solver",
            "The browser runs the cells with the solver batched only: choose it.",
        );
    }
    if format == "avascular" && !cells.is_null() {
        of_cells(study, facts.model.as_deref(), &mut reasons);
    }
    reasons.found
}

/// The sizes of the grid.
fn of_grid(study: &Value, scene: &Value, reasons: &mut Reasons) {
    let at = "/mesh/voxel_um";
    let Some(grid) = grid(scene) else {
        return;
    };
    let [x, y, z] = grid.dims;
    if grid.dims.iter().any(|&n| n > MAX_VOXELS_PER_AXIS) {
        let text = format!(
            "The browser runs at most {MAX_VOXELS_PER_AXIS} voxels along an axis, and this grid has \
             {x} x {y} x {z}: choose larger voxels or a smaller box."
        );
        reasons.here(Part::Scene, at, &text);
    } else if is_exclusive(study) && grid.voxels().is_none_or(|n| n > MAX_EXCLUSIVE_VOXELS) {
        let text = format!(
            "The browser runs voxel.exclusive on at most {MAX_EXCLUSIVE_VOXELS} voxels in all, and \
             this grid has {x} x {y} x {z}: choose larger voxels or a smaller box."
        );
        reasons.add(Part::Scene, at, text);
    }
}

/// What the box, its flow and its fields are to be.
fn of_channel(study: &Value, reasons: &mut Reasons) {
    let fields = items(&study["fields"]);
    if fields.len() > 1 {
        let text = format!(
            "The browser runs one field in a box without vessels, and this study has {}: keep one.",
            fields.len()
        );
        reasons.here(Part::Study, "/fields/1", &text);
    }
    let faces = items(&study["perfusion"]["boundaries"]).len();
    if faces == 0 {
        reasons.here(
            Part::Study,
            "/perfusion",
            "The browser runs a box without vessels only with a flow through it: give perfusion a \
             pressure on two opposite faces.",
        );
    }
    if study["time"]["adaptive"] == true {
        reasons.here(
            Part::Study,
            "/time/adaptive",
            "The browser runs a box without vessels with a fixed time step only: turn adaptive off.",
        );
    }
    let voxel = &study["voxel"];
    if voxel.is_null() {
        reasons.here(
            Part::Study,
            "/voxel",
            "The browser runs a box without vessels only with a voxel section, which may be empty: \
             add it.",
        );
    }
    for (key, what) in [
        ("images", "writes every image at every output time"),
        ("mri", "simulates no MRI"),
        ("ct", "simulates no CT"),
        ("regions", "writes no time courses of regions"),
        (
            "curve_dt",
            "writes no time courses between the output times",
        ),
        (
            "neighborhoods",
            "runs cells that do not see their neighbours",
        ),
    ] {
        let given = match &voxel[key] {
            Value::Null => false,
            Value::Array(items) => !items.is_empty(),
            _ => true,
        };
        if given {
            let text = format!("The browser {what}: remove voxel.{key}.");
            reasons.here(Part::Study, format!("/voxel/{key}"), &text);
        }
    }
    if study["cells"].is_null() {
        reasons.here(
            Part::Study,
            "/cells",
            "The browser runs a box without vessels only with a cell model: add cells.",
        );
    }
    let boundaries = &fields.first().unwrap_or(&Value::Null)["boundaries"];
    if is_exclusive(study) && faces == 2 && items(boundaries).len() < 2 {
        reasons.add(
            Part::Study,
            "/fields/0/boundaries",
            "The browser runs voxel.exclusive with a concentration on both pressure faces: give one \
             on the other face too.",
        );
    }
}

/// What the cells of a box without vessels are to be. The names of the `model` are looked at once it
/// is read.
fn of_cells(study: &Value, model: Option<&CellModel>, reasons: &mut Reasons) {
    let (cells, voxel) = (&study["cells"], &study["voxel"]);
    let links = items(&cells["species"]);
    if links.len() > 1 {
        let text = format!(
            "The browser runs one species linked to a field, and this study links {}: keep one.",
            links.len()
        );
        reasons.here(Part::Study, "/cells/species/1", &text);
    }
    if cells["volumes"]["blood"].is_null() {
        reasons.add(
            Part::Study,
            "/cells/volumes/blood",
            "The browser needs the compartment of the fluid the cells are in: give \
             cells.volumes.blood.",
        );
    }
    if let Some(model) = model {
        of_names(study, model, reasons);
    }
    if !cells["areas"].is_null() {
        reasons.add(
            Part::Study,
            "/cells/areas",
            "The browser runs a cell in every voxel of a box without vessels: remove cells.areas.",
        );
    }
    for (i, parameter) in items(&cells["parameters"]).iter().enumerate() {
        let at = format!("/cells/parameters/{i}");
        let shown = cut(parameter["id"].as_str().unwrap_or_default());
        if parameter["value"].is_object() {
            let text = format!(
                "The browser takes a number for '{shown}' in a box without vessels, which has no \
                 map for a table."
            );
            reasons.add(Part::Study, format!("{at}/value"), text);
        }
        if !parameter["replace"].is_null() {
            let text = format!(
                "The browser reads no map, by which '{shown}' would be replaced: remove replace."
            );
            reasons.add(Part::Study, format!("{at}/replace"), text);
        }
        let id = parameter["id"].as_str().unwrap_or_default();
        let is_compartment = |model: &CellModel| model.compartments.iter().any(|c| c.id == id);
        if model.is_some_and(is_compartment) {
            let text = format!(
                "The browser sets the parameters of a cell model alone, and '{shown}' is a \
                 compartment: set its size in the model."
            );
            reasons.here(Part::Study, format!("{at}/id"), &text);
        }
    }
    let dimensionless = |id: &Value, rule| {
        let Some(model) = model else { return true };
        let parameters = model.parameters.iter();
        let units = Some("dimensionless");
        let mut found = parameters.filter(|p| p.rule == Some(rule) && p.units.as_deref() == units);
        id.as_str().is_none_or(|id| found.any(|p| p.id == id))
    };
    for (i, id) in items(&voxel["cell_outputs"]).iter().enumerate() {
        if !dimensionless(id, Rule::Assignment) {
            let text = format!(
                "The browser writes dimensionless parameters with an assignment rule, and '{}' is \
                 none: choose another.",
                cut(id.as_str().unwrap_or_default())
            );
            reasons.add(Part::Study, format!("/voxel/cell_outputs/{i}"), text);
        }
    }
    for (i, state) in items(&voxel["initial_states"]).iter().enumerate() {
        if !dimensionless(&state["id"], Rule::Rate) {
            let text = format!(
                "The browser starts dimensionless parameters with a rate rule, and '{}' is none: \
                 choose another.",
                cut(state["id"].as_str().unwrap_or_default())
            );
            reasons.add(Part::Study, format!("/voxel/initial_states/{i}/id"), text);
        }
    }
}

/// What the species of a field is to be in the `model`, and what the exclusive model needs in it.
fn of_names(study: &Value, model: &CellModel, reasons: &mut Reasons) {
    let links = items(&study["cells"]["species"]);
    for (i, link) in links.iter().enumerate() {
        let id = link["species"].as_str().unwrap_or_default();
        let Some(species) = model.species.iter().find(|species| species.id == id) else {
            continue;
        };
        let why = match species.rule {
            Some(Rule::Rate) => "a rate rule",
            _ if species.reacts => "a reaction",
            _ => continue,
        };
        let text = format!(
            "The browser runs a solute that passes the cells unchanged, and {why} of the cell model \
             changes '{}'.",
            cut(id)
        );
        reasons.here(Part::Study, format!("/cells/species/{i}/species"), &text);
    }
    if !is_exclusive(study) {
        return;
    }
    let states = |id: &str| {
        let by_rate = |rule| rule == Some(Rule::Rate);
        model
            .parameters
            .iter()
            .any(|p| p.id == id && by_rate(p.rule))
            || model.species.iter().any(|s| s.id == id)
            || model
                .compartments
                .iter()
                .any(|c| c.id == id && by_rate(c.rule))
    };
    let mut missing: Vec<&str> = EXCLUSIVE_CLOCKS
        .into_iter()
        .filter(|id| !states(id))
        .collect();
    let mut parameters = model.parameters.iter();
    if !parameters.any(|p| p.id == EXCLUSIVE_STATE && p.rule.is_none()) {
        missing.insert(0, EXCLUSIVE_STATE);
    }
    if !missing.is_empty() {
        let text = format!(
            "The browser runs voxel.exclusive with a cell model made for it, which has the parameter \
             {EXCLUSIVE_STATE} and a rate rule for each hazard. This one lacks {}.",
            missing.join(", ")
        );
        reasons.add(Part::Study, "/cells/model", text);
    }
}

/// What the engine says of a study without naming its field, and the field. (Its own words, as
/// `tests/browser_cases` has them of it: web-e2e holds each against `@voxstrata/wasm`.)
const SAID: [(&str, Part, &str); 13] = [
    (
        "disagrees with field porosity",
        Part::Study,
        "/fields/0/porosity",
    ),
    (
        "passive extracellular solute",
        Part::Study,
        "/cells/species/0/species",
    ),
    (
        "exclusive channels require passive",
        Part::Study,
        "/cells/species/0/species",
    ),
    (
        "the seed contains no voxel centers",
        Part::Study,
        "/voxel/exclusive",
    ),
    ("no seeded tumor voxels", Part::Study, "/voxel/exclusive"),
    (
        "the seed is not face connected",
        Part::Study,
        "/voxel/exclusive",
    ),
    ("SBML hazard increment", Part::Study, "/cells/model"),
    (" in a kernel, which", Part::Study, "/cells/model"),
    ("the cell model failed", Part::Study, "/cells/model"),
    ("cannot load the mesh", Part::Scene, "/mesh"),
    ("the mesh is not a mesh.json", Part::Scene, "/mesh"),
    ("the mesh of the inputs is", Part::Scene, "/mesh"),
    ("inverted element", Part::Scene, "/mesh"),
];

/// Where a study sets how PETSc solves it, which nothing else of it does.
const PETSC_OPTIONS: &str = "/solver/petsc_options";

/// What PETSc says of options it cannot follow, by its numbers: not supported, called in the wrong
/// order, of a wrong size, a wrong argument, one out of its range, a wrong state, arguments that do
/// not go together, the user's error, a type it does not know, and no solver of that kind. (Another
/// one, such as no memory, is no fault of theirs.)
const OPTION_ERRORS: [&str; 10] = ["56", "58", "60", "62", "63", "73", "75", "83", "86", "92"];

/// Whether `message` is about the options of PETSc.
fn is_of_options(message: &str) -> bool {
    if message.starts_with("PETSc options of the study") {
        return true;
    }
    let error = message.split_once("PETSc error ");
    let number = error.and_then(|(_, rest)| rest.split_once(':'));
    number.is_some_and(|(number, _)| OPTION_ERRORS.contains(&number))
}

/// The link of the cells whose species `message` refuses to drive: `driving the target of an
/// assignment rule is not supported (D_blood)`.
fn undriven(message: &str, study: &Value) -> Option<At> {
    let (_, what) = message.split_once("driving ")?;
    let (_, id) = what.split_once("is not supported (")?;
    let id = id.split_once(')')?.0;
    let links = study.pointer("/cells/species")?.as_array()?;
    let link = links.iter().position(|link| link["species"] == id)?;
    let pointer = format!("/cells/species/{link}/species");
    Some(At::new(Part::Study, pointer))
}

/// What the window shows of `message`, an error of the engine: its first line. (PETSc writes all it
/// knows after that.)
pub fn first_line(message: &str) -> &str {
    let mut lines = message.lines().map(str::trim);
    lines
        .find(|line| !line.is_empty())
        .unwrap_or("The engine stopped without a word.")
}

/// The place that `message`, an error of the engine, is about: the study as a whole where it names
/// none that Studio knows.
pub fn named(message: &str, study: &Value, scene: &Value) -> At {
    let known = SAID
        .iter()
        .find(|(said, ..)| message.contains(said))
        .map(|(_, part, pointer)| At::new(*part, *pointer))
        .or_else(|| undriven(message, study))
        .or_else(|| is_of_options(message).then(|| At::new(Part::Study, PETSC_OPTIONS)));
    if let Some(mut at) = known {
        let file = match at.part {
            Part::Study => study,
            Part::Scene => scene,
        };
        // (what is not written there is shown at what holds it)
        while file.pointer(&at.pointer).is_none() {
            let holds = at.pointer.rfind('/').unwrap_or(0);
            at.pointer.truncate(holds);
        }
        return at;
    }
    // (that it is one of time is no word of the study's times)
    let message = message
        .strip_prefix("time integration of ")
        .unwrap_or(message);
    place_named(message, study, scene).unwrap_or_else(|| At::new(Part::Study, ""))
}

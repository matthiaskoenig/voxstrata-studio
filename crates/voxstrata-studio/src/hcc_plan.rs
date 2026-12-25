//! What the HCC demo (the page of `?scene=hcc`, `docs/url.md`) runs: a tumour of hepatocellular
//! carcinoma in a 3 mm box of liver, given lenvatinib through its inlet face, simulated by
//! voxstrata's voxel engine in the browser ([`HccSettings`], the form's values within bounds);
//! and the run they ask for, made of the bundle's study and scene ([`HccPlan::configure`]): the
//! study and scene changed by the settings, the images the run writes, the lineage it exports
//! exactly and its input files. The form itself is [`crate::hcc_form`].

use contracts::{Derivation, ImageInfo, ImageKind};
use serde_json::{Value, json};
use voxstrata_doc::hcc::{
    AXIS_UM, DAYS, DOSE_NM, ENGINE_MIB, EVENT_MINUTES, GRIDS, HccFlow, HccInit, HccModel, HccRun,
    KEEP_MIB, PRESSURE_PA, ROTATION_DEG,
};

/// The edge of the demo's box, um.
pub const BOX_UM: f64 = 3000.0;

/// The tumour's centre, um: the box's.
pub const CENTRE_UM: [f64; 3] = [1500.0, 1500.0, 1500.0];

/// A day, s.
pub const DAY_S: f64 = 86_400.0;

/// The drug, the study's field.
pub const DRUG: &str = "lenvatinib";

/// The names of the exclusive model's states, value `k` the `k`-th: the categories of its
/// image `cells.state`.
pub const STATES: [&str; 5] = [
    "Liver",
    "Sensitive tumour",
    "Resistant tumour",
    "Dead",
    "Cleared",
];

/// The cell outputs of the exclusive model the run writes besides its study's: its state and
/// lineage, the living cells' and the debris' share.
const EXCLUSIVE_CELLS: [&str; 7] = [
    "state",
    "clone",
    "parent",
    "cell_id",
    "birth_s",
    "phi_cells",
    "phi_debris",
];

/// The lineage of the exclusive model exported exactly (uint32, `diagnostics/<id>`): its
/// images are float32 previews, exact only below 2^24.
pub const LINEAGE: [&str; 3] = ["clone", "parent", "cell_id"];

/// The most a wasm32 memory holds, in pages of 64 KiB (4 GiB): the engine's limit at most.
pub const WASM32_PAGES: u32 = 65_536;

/// The axes of the vectors, x y z.
const AXES: [&str; 3] = ["x", "y", "z"];

/// What the HCC demo runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HccSettings {
    /// The model of the tumour.
    pub model: HccModel,
    /// The voxels a side of the box, one of [`GRIDS`].
    pub grid: u32,
    /// The tumour's semi-axes, um.
    pub axes_um: [f64; 3],
    /// The tumour's rotation about x, y and z, degrees.
    pub rotation_deg: [f64; 3],
    /// The drug at the inlet face, nM.
    pub dose_nm: f64,
    /// How the drug comes.
    pub flow: HccFlow,
    /// The pressure at the inlet face with convection, Pa.
    pub pressure_pa: f64,
    /// The time simulated, days.
    pub days: u32,
    /// The seed of the exclusive model's events.
    pub seed: u32,
    /// The interval of the exclusive model's events, min, one of [`EVENT_MINUTES`].
    pub event_min: u32,
    /// How the exclusive model's tumour starts.
    pub init: HccInit,
    /// The limit of the engine's memory, MiB, one of [`ENGINE_MIB`].
    pub engine_mib: u32,
    /// The limit of the result kept in the page, MiB, one of [`KEEP_MIB`].
    pub keep_mib: u32,
}

impl Default for HccSettings {
    fn default() -> HccSettings {
        HccSettings::DEMO
    }
}

/// The choice of `choices` nearest `v` (the first of two as near).
fn nearest(v: u32, choices: &[u32]) -> u32 {
    choices
        .iter()
        .copied()
        .min_by_key(|c| c.abs_diff(v))
        .unwrap_or(v)
}

/// `v` within `(lo, hi)`; NaN the low end.
fn clamped(v: f64, (lo, hi): (f64, f64)) -> f64 {
    if v.is_nan() { lo } else { v.clamp(lo, hi) }
}

impl HccSettings {
    /// The demo as the page starts it: the exclusive model on a grid of 20 (150 um voxels),
    /// 4 nM by convection at 60 Pa for 28 days.
    pub const DEMO: HccSettings = HccSettings {
        model: HccModel::Exclusive,
        grid: 20,
        axes_um: [600.0, 400.0, 500.0],
        rotation_deg: [0.0, 0.0, 30.0],
        dose_nm: 4.0,
        flow: HccFlow::Convection,
        pressure_pa: 60.0,
        days: 28,
        seed: 42,
        event_min: 60,
        init: HccInit::Burden,
        engine_mib: 1024,
        keep_mib: 1024,
    };

    /// The settings of a link's `hcc.*` (the demo's where it names none), within bounds.
    pub fn of(run: &HccRun) -> HccSettings {
        let d = HccSettings::DEMO;
        HccSettings {
            model: run.model.unwrap_or(d.model),
            grid: run.grid.unwrap_or(d.grid),
            axes_um: run.axes_um.unwrap_or(d.axes_um),
            rotation_deg: run.rotation_deg.unwrap_or(d.rotation_deg),
            dose_nm: run.dose_nm.unwrap_or(d.dose_nm),
            flow: run.flow.unwrap_or(d.flow),
            pressure_pa: run.pressure_pa.unwrap_or(d.pressure_pa),
            days: run.days.unwrap_or(d.days),
            seed: run.seed.unwrap_or(d.seed),
            event_min: run.event_min.unwrap_or(d.event_min),
            init: run.init.unwrap_or(d.init),
            engine_mib: run.engine_mib.unwrap_or(d.engine_mib),
            keep_mib: run.keep_mib.unwrap_or(d.keep_mib),
        }
        .bounded()
    }

    /// The link's `hcc.*` of the settings: each away from the demo's.
    pub fn link(&self) -> HccRun {
        fn away<T: PartialEq>(v: T, of: T) -> Option<T> {
            (v != of).then_some(v)
        }
        let d = HccSettings::DEMO;
        HccRun {
            model: away(self.model, d.model),
            grid: away(self.grid, d.grid),
            axes_um: away(self.axes_um, d.axes_um),
            rotation_deg: away(self.rotation_deg, d.rotation_deg),
            dose_nm: away(self.dose_nm, d.dose_nm),
            flow: away(self.flow, d.flow),
            pressure_pa: away(self.pressure_pa, d.pressure_pa),
            days: away(self.days, d.days),
            seed: away(self.seed, d.seed),
            event_min: away(self.event_min, d.event_min),
            init: away(self.init, d.init),
            engine_mib: away(self.engine_mib, d.engine_mib),
            keep_mib: away(self.keep_mib, d.keep_mib),
        }
    }

    /// The settings within their bounds: a choice the nearest of its list, a number clamped
    /// to its range, the dose and the angles to a tenth.
    pub fn bounded(self) -> HccSettings {
        let tenth = |v: f64| (v * 10.0).round() / 10.0;
        HccSettings {
            grid: nearest(self.grid, &GRIDS),
            axes_um: self.axes_um.map(|a| tenth(clamped(a, AXIS_UM))),
            rotation_deg: self.rotation_deg.map(|r| tenth(clamped(r, ROTATION_DEG))),
            dose_nm: tenth(clamped(self.dose_nm, DOSE_NM)),
            pressure_pa: tenth(clamped(self.pressure_pa, PRESSURE_PA)),
            days: self.days.clamp(DAYS.0, DAYS.1),
            event_min: nearest(self.event_min, &EVENT_MINUTES),
            engine_mib: nearest(self.engine_mib, &ENGINE_MIB),
            keep_mib: nearest(self.keep_mib, &KEEP_MIB),
            ..self
        }
    }

    /// Whether the model is the exclusive one.
    pub fn exclusive(&self) -> bool {
        self.model == HccModel::Exclusive
    }

    /// The edge of a voxel, um.
    pub fn voxel_um(&self) -> f64 {
        BOX_UM / f64::from(self.grid)
    }

    /// The bytes of the result the run may keep: its limit.
    pub fn keep_bytes(&self) -> u64 {
        u64::from(self.keep_mib) << 20
    }

    /// The engine's memory in pages of 64 KiB (`memory.maximumPages`), at most wasm32's.
    pub fn engine_pages(&self) -> u32 {
        self.engine_mib.saturating_mul(16).min(WASM32_PAGES)
    }

    /// The settings a run asks for in a page which holds `page_bytes` (the web's host budget):
    /// the engine's memory and the result's each at most that, the largest of its list within
    /// it (the list's least where none is).
    pub fn within(self, page_bytes: u64) -> HccSettings {
        let page = u32::try_from(page_bytes >> 20).unwrap_or(u32::MAX);
        let at_most = |v: u32, list: &[u32]| {
            if v <= page {
                v
            } else {
                list.iter()
                    .copied()
                    .filter(|c| *c <= page)
                    .max()
                    .unwrap_or(list[0])
            }
        };
        HccSettings {
            engine_mib: at_most(self.engine_mib, &ENGINE_MIB),
            keep_mib: at_most(self.keep_mib, &KEEP_MIB),
            ..self
        }
    }

    /// The files of the bundle the run is made of (under its `live/hcc/`): the study, the
    /// scene, the cell model and the tissue's composition.
    pub fn template_files(&self) -> [&'static str; 4] {
        if self.exclusive() {
            [
                "exclusive/4nM.study.json",
                "exclusive/scene.json",
                "exclusive/hcc_exclusive.xml",
                "exclusive/composition.json",
            ]
        } else {
            [
                "4nM.study.json",
                "scene.json",
                "hcc_lenvatinib.xml",
                "composition.json",
            ]
        }
    }

    /// The output times of a run of the settings, of the study's `outputs` (s): the exclusive
    /// model's at 0, 6 h and each day; the continuous model's those of its study before the
    /// end, and the end.
    pub fn outputs(&self, study: &[f64]) -> Vec<f64> {
        let end = f64::from(self.days) * DAY_S;
        if self.exclusive() {
            let mut times = vec![0.0, DAY_S / 4.0];
            times.extend((1..=self.days).map(|d| f64::from(d) * DAY_S));
            times
        } else {
            let mut times: Vec<f64> = study.iter().copied().filter(|t| *t < end).collect();
            times.push(end);
            times
        }
    }
}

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

/// An input file of the run, kept in its store (`inputs/<name>`).
#[derive(Clone, Debug, PartialEq)]
pub struct InputFile {
    /// Its name.
    pub name: String,
    /// Its bytes.
    pub bytes: Vec<u8>,
}

/// The input files of a run, kept in its store (`inputs/`).
#[derive(Clone, Debug, PartialEq)]
pub struct HccInputs {
    /// The scene run (`scene.json`).
    pub scene: InputFile,
    /// The study run (`hcc.study.json`).
    pub study: InputFile,
    /// The cell model (SBML), by the study's name of it.
    pub model: InputFile,
    /// The tissue's composition (`composition.json`).
    pub composition: InputFile,
}

impl HccInputs {
    /// Each of the files.
    pub fn all(&self) -> [&InputFile; 4] {
        [&self.scene, &self.study, &self.model, &self.composition]
    }
}

/// The run the form asks for, made of the bundle's study and scene.
#[derive(Clone, Debug, PartialEq)]
pub struct HccPlan {
    /// The form's settings.
    pub settings: HccSettings,
    /// The study run (`study/1`).
    pub study: Value,
    /// The scene run (`scene/1`): the box at the settings' voxel size.
    pub scene: Value,
    /// The input files: the scene, the study, the cell model and the composition.
    pub inputs: HccInputs,
    /// The images written, those of each output time first.
    pub images: Vec<PlannedImage>,
    /// The cell outputs exported exactly as uint32 (the exclusive model's lineage).
    pub lineage: Vec<String>,
    /// The output times, s.
    pub times: Vec<f64>,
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
fn cell_info(id: &str) -> ImageInfo {
    fn population(p: &str) -> &str {
        match p {
            "ext" => "extracellular fluid",
            "liver" => "liver",
            "sensitive" => "sensitive tumour",
            "resistant" => "resistant tumour",
            "dead" => "dead tumour",
            "vacant" => "fluid where cleared debris was",
            other => other,
        }
    }
    let own = |long: &str, units: &str, description: &str| {
        info(
            ImageKind::CellState,
            long,
            units,
            description,
            "The cell model at each output time.",
        )
    };
    match id {
        "state" => own(
            "Tissue state",
            "",
            "The state of each voxel: liver, sensitive or resistant tumour, dead, or cleared.",
        ),
        "clone" | "parent" | "cell_id" => {
            let what = match id {
                "clone" => "The founder clone of each voxel's cell, kept as it divides",
                "parent" => "The parent of each voxel's cell (0: a founder, or no cell)",
                _ => "The id of each voxel's cell (0: no cell)",
            };
            own(
                &format!("Cell lineage: {id}"),
                "",
                &format!(
                    "{what}. A float32 preview, exact below 2^24; the exact ids are in \
                     diagnostics/{id}."
                ),
            )
        }
        "birth_s" => own(
            "Birth time",
            "s",
            "When each voxel's cell was born (0: an initial cell, or no cell).",
        ),
        "phi_cells" => own(
            "Living cells",
            "",
            "The share of each voxel living cells fill.",
        ),
        "phi_debris" => own(
            "Debris",
            "",
            "The share of each voxel dead cells' debris fills.",
        ),
        "phi_mobile" => own(
            "Mobile fluid",
            "",
            "The share of each voxel mobile fluid fills.",
        ),
        "I_lvn" => own(
            "Lenvatinib inhibition",
            "",
            "How much lenvatinib inhibits the tumour's growth in each voxel, 0 to 1.",
        ),
        _ => {
            if let Some(p) = id.strip_prefix("f_voxel_") {
                let p = population(p);
                own(
                    &format!("Share of {p}"),
                    "",
                    &format!("The share of each voxel's volume the {p} fills."),
                )
            } else if let Some(p) = id.strip_prefix("is_") {
                let p = population(p);
                own(
                    &format!("Where {p}"),
                    "",
                    &format!("1 in a voxel of {p}, 0 elsewhere."),
                )
            } else {
                own(id, "", "")
            }
        }
    }
}

/// The value at `path` of `value`, an object, to change.
fn at<'a>(value: &'a mut Value, path: &[&str]) -> Result<&'a mut Value, String> {
    let mut v = value;
    for key in path {
        v = v
            .get_mut(*key)
            .ok_or_else(|| format!("the HCC study has no {}", path.join(".")))?;
    }
    Ok(v)
}

/// The boundary of `tag` among `boundaries`, to change.
fn boundary<'a>(boundaries: &'a mut Value, tag: &str) -> Result<&'a mut Value, String> {
    boundaries
        .as_array_mut()
        .and_then(|b| b.iter_mut().find(|b| b["tag"] == tag))
        .ok_or_else(|| format!("the HCC study has no boundary {tag}"))
}

impl HccPlan {
    /// The run of `settings` made of the bundle's `study` and `scene` (of
    /// [`HccSettings::template_files`]), its cell model `sbml` and the tissue's `composition`:
    /// the box at the grid's voxel size, the dose and the inlet's pressure, the end and the
    /// output times, the exclusive model's events and tumour, or the continuous model's
    /// tumour of the form's axes.
    pub fn configure(
        settings: HccSettings,
        study: &Value,
        scene: &Value,
        sbml: &str,
        composition: &str,
    ) -> Result<HccPlan, String> {
        let s = settings.bounded();
        let mut scene = scene.clone();
        *at(&mut scene, &["mesh", "voxel_um"])? = json!(s.voxel_um());
        let mut study = study.clone();
        let fields = at(&mut study, &["fields"])?
            .as_array_mut()
            .ok_or("the HCC study's fields are not a list")?;
        let drug = fields
            .iter_mut()
            .find(|f| f["id"] == DRUG)
            .ok_or("the HCC study has no lenvatinib")?;
        // nM to mM
        boundary(at(drug, &["boundaries"])?, "x_min")?["dirichlet"] = json!(s.dose_nm / 1e6);
        let inlet = match s.flow {
            HccFlow::Convection => s.pressure_pa,
            HccFlow::Diffusion => 0.0,
        };
        boundary(at(&mut study, &["perfusion", "boundaries"])?, "x_min")?["pressure"] =
            json!(inlet);
        let template: Vec<f64> = study["time"]["outputs"]
            .as_array()
            .map(|t| t.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default();
        let times = s.outputs(&template);
        *at(&mut study, &["time", "end"])? = json!(f64::from(s.days) * DAY_S);
        *at(&mut study, &["time", "outputs"])? = json!(times);
        let has_exclusive = study["voxel"].get("exclusive").is_some();
        if has_exclusive != s.exclusive() {
            return Err("the HCC study is not of the model chosen".to_owned());
        }
        if s.exclusive() {
            let step_s = f64::from(s.event_min) * 60.0;
            let exclusive = at(&mut study, &["voxel", "exclusive"])?;
            exclusive["seed"] = json!(s.seed);
            exclusive["step_s"] = json!(step_s);
            if s.init == HccInit::Dense {
                exclusive["tumor_fraction"] = json!(1.0);
            }
            exclusive["semiaxes_um"] = json!(s.axes_um);
            exclusive["rotation_deg"] = json!(s.rotation_deg);
            *at(&mut study, &["cells", "split_step"])? = json!(step_s);
            *at(&mut study, &["time", "dt"])? = json!(step_s / 2.0);
        } else if let Some(states) = study["voxel"]
            .get_mut("initial_states")
            .and_then(Value::as_array_mut)
        {
            // the tumour of the form's axes and rotation, in place of the study's sphere
            for state in states {
                if let Some(o) = state.as_object_mut() {
                    o.remove("radius_um");
                    o.insert("semiaxes_um".into(), json!(s.axes_um));
                    o.insert("rotation_deg".into(), json!(s.rotation_deg));
                }
            }
        }
        let cell_outputs: Vec<String> = study["voxel"]["cell_outputs"]
            .as_array()
            .map(|o| {
                o.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let model = study["cells"]["model"]
            .as_str()
            .unwrap_or("hcc.xml")
            .to_owned();
        let images = images(&s, &cell_outputs);
        let lineage = if s.exclusive() {
            LINEAGE.iter().map(|id| (*id).to_owned()).collect()
        } else {
            Vec::new()
        };
        let json_bytes = |v: &Value| serde_json::to_vec_pretty(v).unwrap_or_default();
        let inputs = HccInputs {
            scene: InputFile {
                name: "scene.json".to_owned(),
                bytes: json_bytes(&scene),
            },
            study: InputFile {
                name: "hcc.study.json".to_owned(),
                bytes: json_bytes(&study),
            },
            model: InputFile {
                name: model,
                bytes: sbml.as_bytes().to_vec(),
            },
            composition: InputFile {
                name: "composition.json".to_owned(),
                bytes: composition.as_bytes().to_vec(),
            },
        };
        Ok(HccPlan {
            settings: s,
            study,
            scene,
            inputs,
            images,
            lineage,
            times,
        })
    }

    /// The voxels a side.
    pub fn grid(&self) -> usize {
        self.settings.grid as usize
    }

    /// The voxels of the grid.
    pub fn voxels(&self) -> u64 {
        (self.settings.grid as u64).pow(3)
    }

    /// The bytes the store keeps of all output times: each image's float32 voxels at each
    /// time (once for one fixed over the run), and the uint32 lineage.
    pub fn bytes_kept(&self) -> u64 {
        let t = self.times.len() as u64;
        let per_time =
            self.images.iter().filter(|i| i.timed).count() as u64 + self.lineage.len() as u64;
        let fixed = self.images.iter().filter(|i| !i.timed).count() as u64;
        4 * self.voxels() * (per_time * t + fixed)
    }
}

/// The images a run of `s` writes, its study's cell outputs `cell_outputs`: the drug, the
/// flow (at each time in the exclusive model, whose material moves the fluid; else fixed),
/// the cells' outputs (with the exclusive model's state and lineage), the drug's flux.
fn images(s: &HccSettings, cell_outputs: &[String]) -> Vec<PlannedImage> {
    let exclusive = s.exclusive();
    let mut timed = vec![planned(
        DRUG,
        ImageRead::Field(DRUG.to_owned()),
        true,
        info(
            ImageKind::Field,
            "Lenvatinib",
            "mM",
            "The lenvatinib in the extracellular fluid of each voxel.",
            "Diffusion and Darcy advection from the inlet face x_min to x_max; the other faces \
             sealed.",
        ),
    )];
    let flow_kind = if exclusive {
        ImageKind::Field
    } else {
        ImageKind::Property
    };
    let mut flow = vec![planned(
        "pressure",
        ImageRead::Property("pressure".to_owned()),
        exclusive,
        info(
            flow_kind,
            "Pressure",
            "Pa",
            "The interstitial fluid's pressure at each voxel's centre.",
            "Darcy flow between the inlet and the outlet face.",
        ),
    )];
    for axis in AXES {
        flow.push(planned(
            &format!("velocity_{axis}"),
            ImageRead::Property(format!("v{axis}")),
            exclusive,
            info(
                flow_kind,
                &format!("Velocity along {axis}"),
                "um/s",
                &format!("The fluid's Darcy velocity along +{axis} at each voxel's centre."),
                "Darcy flow per unit of the whole area.",
            ),
        ));
    }
    if exclusive {
        timed.extend(flow.clone());
    }
    let mut cells: Vec<String> = cell_outputs.to_vec();
    if exclusive {
        cells.extend(EXCLUSIVE_CELLS.iter().map(|c| (*c).to_owned()));
    }
    for id in &cells {
        let mut image = planned(
            &format!("cells.{id}"),
            ImageRead::Cell(id.clone()),
            true,
            cell_info(id),
        );
        if id == "state" {
            image.categories = STATES.iter().map(|s| (*s).to_owned()).collect();
        }
        timed.push(image);
    }
    for (k, axis) in AXES.iter().enumerate() {
        timed.push(planned(
            &format!("flux.{DRUG}.{axis}"),
            ImageRead::Flux(DRUG.to_owned(), k as u8),
            true,
            info(
                ImageKind::Observation,
                &format!("Lenvatinib flux along {axis}"),
                "mM um/s",
                &format!("The flux of lenvatinib along +{axis}, by advection and diffusion."),
                "The mean of the flux densities of a voxel's two faces along the axis.",
            ),
        ));
    }
    if !exclusive {
        timed.extend(flow);
    }
    timed
}

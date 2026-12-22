//! The HCC demo's form (the page of `?scene=hcc`, `docs/url.md`): a tumour of hepatocellular
//! carcinoma in a 3 mm box of liver, given lenvatinib through its inlet face, simulated by
//! voxstrata's voxel engine in the browser ([`HccSettings`]); and the run it asks for, made of
//! the bundle's study and scene ([`HccPlan::configure`]): the study and scene changed by the
//! form, the images the run writes and the lineage it exports exactly.

use contracts::{Derivation, ImageInfo, ImageKind};
use egui::Ui;
use serde_json::{Value, json};
use voxstrata_doc::hcc::{
    AXIS_UM, DAYS, DOSE_NM, ENGINE_MIB, EVENT_MINUTES, GRIDS, HccFlow, HccInit, HccModel, HccRun,
    KEEP_MIB, PRESSURE_PA, ROTATION_DEG,
};
use voxstrata_ui::widgets::{ValueSlider, section, segmented};

use crate::run_panel::{input, number, whole};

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

    /// The engine's memory in pages of 64 KiB (`memory.maximumPages`).
    pub fn engine_pages(&self) -> u32 {
        self.engine_mib * 16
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
    pub inputs: Vec<InputFile>,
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
        let inputs = vec![
            InputFile {
                name: "scene.json".to_owned(),
                bytes: json_bytes(&scene),
            },
            InputFile {
                name: "hcc.study.json".to_owned(),
                bytes: json_bytes(&study),
            },
            InputFile {
                name: model,
                bytes: sbml.as_bytes().to_vec(),
            },
            InputFile {
                name: "composition.json".to_owned(),
                bytes: composition.as_bytes().to_vec(),
            },
        ];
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

/// The model's segments, in the order of the control.
const MODELS: [(HccModel, &str); 2] = [
    (HccModel::Exclusive, "Exclusive"),
    (HccModel::Continuous, "Continuous"),
];

/// A segmented row of `options` for `value` (each option a tab, read out by its label).
fn choose<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    let mut index = options.iter().position(|(v, _)| v == value).unwrap_or(0);
    let labels: Vec<&str> = options.iter().map(|(_, l)| *l).collect();
    if segmented(ui, &mut index, &labels, None).changed() {
        *value = options[index].0;
    }
}

/// A row of `label` and a list of `choices` of `value`, each said by `text`.
fn pick(ui: &mut Ui, label: &str, value: &mut u32, choices: &[u32], text: impl Fn(u32) -> String) {
    let id = ui.scope_id().with(label);
    input(ui, label, |ui| {
        egui::ComboBox::from_id_salt(id)
            .width(72.0)
            .selected_text(text(*value))
            .show_ui(ui, |ui| {
                for c in choices {
                    ui.selectable_value(value, *c, text(*c));
                }
            })
            .response
    });
}

/// The form of the HCC demo's inputs, enabled where `idle`: the model, the tissue, the drug,
/// the time and the exclusive model's events; where the dose's slider is.
pub fn inputs_ui(ui: &mut Ui, s: &mut HccSettings, idle: bool) -> egui::Rect {
    let mut dose_at = egui::Rect::NOTHING;
    ui.add_enabled_ui(idle, |ui| {
        model_ui(ui, s);
        dose_at = drug_ui(ui, s);
        time_ui(ui, s);
        tissue_ui(ui, s);
    });
    *s = s.bounded();
    dose_at
}

/// A note of the form under its control.
fn note(ui: &mut Ui, text: &str) {
    let t = voxstrata_ui::theme_in(ui);
    ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .color(t.palette.muted)
                .size(t.text.small),
        )
        .wrap(),
    );
}

/// The model, and what it is.
fn model_ui(ui: &mut Ui, s: &mut HccSettings) {
    section(ui, "Model");
    choose(ui, &mut s.model, &MODELS);
    ui.add_space(4.0);
    note(
        ui,
        if s.exclusive() {
            "One cell or state per voxel, with its lineage and events."
        } else {
            "The share of each population in each voxel."
        },
    );
}

/// The drug: its dose (the slider, where it is returned), how it comes and the inlet's
/// pressure.
fn drug_ui(ui: &mut Ui, s: &mut HccSettings) -> egui::Rect {
    let t = voxstrata_ui::theme_in(ui);
    section(ui, "Drug");
    ui.label(
        egui::RichText::new("Lenvatinib at the inlet face")
            .color(t.palette.text)
            .size(t.text.small),
    );
    let before = s.dose_nm as f32;
    let mut dose = before;
    let at = ValueSlider::new("Dose (nM)", &mut dose, DOSE_NM.0 as f32..=DOSE_NM.1 as f32)
        .unit("nM")
        .decimals(1)
        .fine_step(0.1)
        .box_width(72.0)
        .show(ui)
        .rect;
    if dose != before {
        s.dose_nm = (f64::from(dose) * 10.0).round() / 10.0;
    }
    ui.add_space(4.0);
    choose(
        ui,
        &mut s.flow,
        &[
            (HccFlow::Convection, "Convection"),
            (HccFlow::Diffusion, "Diffusion"),
        ],
    );
    ui.add_enabled_ui(s.flow == HccFlow::Convection, |ui| {
        number(
            ui,
            "Inlet pressure (Pa)",
            &mut s.pressure_pa,
            PRESSURE_PA.0..=PRESSURE_PA.1,
            0,
        );
    });
    at
}

/// The duration, and the exclusive model's events and start.
fn time_ui(ui: &mut Ui, s: &mut HccSettings) {
    section(ui, "Time");
    whole(ui, "Duration (days)", &mut s.days, DAYS.0..=DAYS.1);
    ui.add_enabled_ui(s.exclusive(), |ui| {
        pick(
            ui,
            "Event interval",
            &mut s.event_min,
            &EVENT_MINUTES,
            |m| format!("{m}\u{a0}min"),
        );
        input(ui, "Seed", |ui| {
            ui.add(egui::DragValue::new(&mut s.seed).speed(1.0))
        });
        note(
            ui,
            "The tumour at the start: the study's share of its cells, or all.",
        );
        choose(
            ui,
            &mut s.init,
            &[(HccInit::Burden, "Burden"), (HccInit::Dense, "Dense")],
        );
    });
}

/// The grid and the tumour's ellipsoid.
fn tissue_ui(ui: &mut Ui, s: &mut HccSettings) {
    section(ui, "Tissue");
    pick(ui, "Grid (voxels a side)", &mut s.grid, &GRIDS, |g| {
        format!("{g}³")
    });
    note(
        ui,
        &format!(
            "Voxels of {}\u{a0}µm in a box of 3\u{a0}mm.",
            voxstrata_doc::hcc::tenth(s.voxel_um())
        ),
    );
    for (k, axis) in AXES.iter().enumerate() {
        number(
            ui,
            &format!("Tumour axis {axis} (µm)"),
            &mut s.axes_um[k],
            AXIS_UM.0..=AXIS_UM.1,
            0,
        );
    }
    for (k, axis) in AXES.iter().enumerate() {
        number(
            ui,
            &format!("Rotation about {axis} (°)"),
            &mut s.rotation_deg[k],
            ROTATION_DEG.0..=ROTATION_DEG.1,
            0,
        );
    }
}

/// The limits of the engine's memory and of the result, enabled where `idle`; the result's at
/// most `keep_bytes` (the page's).
pub fn limits_ui(ui: &mut Ui, s: &mut HccSettings, idle: bool, keep_bytes: u64) {
    ui.add_enabled_ui(idle, |ui| {
        pick(ui, "Engine memory", &mut s.engine_mib, &ENGINE_MIB, mib);
        let page = (keep_bytes >> 20) as u32;
        let keep: Vec<u32> = KEEP_MIB
            .iter()
            .copied()
            .filter(|k| *k <= page.max(KEEP_MIB[0]))
            .collect();
        pick(ui, "Result memory", &mut s.keep_mib, &keep, mib);
    });
    *s = s.bounded();
}

/// `m` MiB as the form says it: "512 MiB", "2 GiB".
pub fn mib(m: u32) -> String {
    if m >= 1024 && m.is_multiple_of(1024) {
        format!("{}\u{a0}GiB", m / 1024)
    } else {
        format!("{m}\u{a0}MiB")
    }
}

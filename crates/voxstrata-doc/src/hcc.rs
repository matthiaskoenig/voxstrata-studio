//! The HCC demo's inputs as a link names them (`scene=hcc&hcc.dose=8&…`, `docs/url.md`): each
//! within its bounds, none of them the demo's default. The form of Studio's run panel holds the
//! values; this is what goes in the address, so that a reload runs the same.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The model of the tumour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HccModel {
    /// One cell or state per voxel, with lineage and events (the default).
    #[default]
    Exclusive,
    /// Fractions of each population per voxel.
    Continuous,
}

/// How the drug reaches the tumour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HccFlow {
    /// Darcy flow from the inlet face, with diffusion (the default).
    #[default]
    Convection,
    /// Diffusion alone: no pressure across the box.
    Diffusion,
}

/// How the exclusive model's tumour starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HccInit {
    /// The study's share of the ellipsoid is tumour (the default).
    #[default]
    Burden,
    /// The whole ellipsoid is tumour.
    Dense,
}

/// The grids the demo runs on, voxels a side of its 3 mm box (each a whole number of um a
/// voxel).
pub const GRIDS: [u32; 8] = [10, 15, 20, 25, 30, 40, 50, 60];

/// The intervals of the exclusive model's events, min.
pub const EVENT_MINUTES: [u32; 6] = [15, 30, 60, 120, 180, 360];

/// The limits of the engine's memory a run may choose, MiB (wasm32 has at most 4 GiB).
pub const ENGINE_MIB: [u32; 6] = [128, 256, 512, 1024, 2048, 4096];

/// The limits of the result a run may choose, MiB: at most the web's host budget, 1 GiB.
pub const KEEP_MIB: [u32; 5] = [64, 128, 256, 512, 1024];

/// The tumour's semi-axes, um: within the 3 mm box.
pub const AXIS_UM: (f64, f64) = (50.0, 1500.0);

/// The tumour's rotation about each axis, degrees.
pub const ROTATION_DEG: (f64, f64) = (-180.0, 180.0);

/// The drug's concentration at the inlet, nM.
pub const DOSE_NM: (f64, f64) = (0.0, 40.0);

/// The pressure at the inlet face, Pa.
pub const PRESSURE_PA: (f64, f64) = (0.0, 200.0);

/// The time simulated, days.
pub const DAYS: (u32, u32) = (1, 168);

/// The HCC demo's inputs a link names: each none at the demo's default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct HccRun {
    /// The model (`hcc.model`).
    pub model: Option<HccModel>,
    /// The voxels a side, one of [`GRIDS`] (`hcc.grid`).
    pub grid: Option<u32>,
    /// The tumour's semi-axes, um (`hcc.axes=600,400,500`).
    pub axes_um: Option<[f64; 3]>,
    /// The tumour's rotation about x, y and z, degrees (`hcc.rotation=0,0,30`).
    pub rotation_deg: Option<[f64; 3]>,
    /// The drug at the inlet, nM (`hcc.dose`).
    pub dose_nm: Option<f64>,
    /// How the drug comes (`hcc.flow`).
    pub flow: Option<HccFlow>,
    /// The pressure at the inlet, Pa (`hcc.pressure`).
    pub pressure_pa: Option<f64>,
    /// The time simulated, days (`hcc.days`).
    pub days: Option<u32>,
    /// The seed of the exclusive model's events (`hcc.seed`).
    pub seed: Option<u32>,
    /// The interval of the exclusive model's events, min, one of [`EVENT_MINUTES`]
    /// (`hcc.events`).
    pub event_min: Option<u32>,
    /// How the exclusive model's tumour starts (`hcc.init`).
    pub init: Option<HccInit>,
    /// The limit of the engine's memory, MiB, one of [`ENGINE_MIB`] (`hcc.memory`).
    pub engine_mib: Option<u32>,
    /// The limit of the result kept, MiB, one of [`KEEP_MIB`] (`hcc.keep`).
    pub keep_mib: Option<u32>,
}

impl HccRun {
    /// Whether it names nothing: every input at the demo's default.
    pub fn is_empty(&self) -> bool {
        *self == HccRun::default()
    }
}

/// The names of the HCC demo's inputs, in the order a query writes them.
pub const NAMES: &[&str] = &[
    "hcc.model",
    "hcc.grid",
    "hcc.axes",
    "hcc.rotation",
    "hcc.dose",
    "hcc.flow",
    "hcc.pressure",
    "hcc.days",
    "hcc.seed",
    "hcc.events",
    "hcc.init",
    "hcc.memory",
    "hcc.keep",
];

const MODELS: &[(&str, HccModel)] = &[
    ("exclusive", HccModel::Exclusive),
    ("continuous", HccModel::Continuous),
];
const FLOWS: &[(&str, HccFlow)] = &[
    ("convection", HccFlow::Convection),
    ("diffusion", HccFlow::Diffusion),
];
const INITS: &[(&str, HccInit)] = &[("burden", HccInit::Burden), ("dense", HccInit::Dense)];

/// The word of `value` among `words`.
fn word<T: Copy>(value: &str, words: &[(&str, T)]) -> Option<T> {
    words.iter().find(|(w, _)| *w == value).map(|&(_, v)| v)
}

fn word_of<T: PartialEq + Copy>(value: T, words: &[(&'static str, T)]) -> &'static str {
    words
        .iter()
        .find(|(_, v)| *v == value)
        .map_or("", |&(w, _)| w)
}

/// A finite number within `(lo, hi)`.
pub(crate) fn within(text: &str, (lo, hi): (f64, f64)) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && (lo..=hi).contains(v))
}

/// Three numbers within `bounds`, joined by `,`.
fn three(text: &str, bounds: (f64, f64)) -> Option<[f64; 3]> {
    let v: Vec<f64> = text
        .split(',')
        .map(|t| within(t, bounds))
        .collect::<Option<_>>()?;
    <[f64; 3]>::try_from(v).ok()
}

/// A whole number among `choices`.
fn among(text: &str, choices: &[u32]) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|v| choices.contains(v))
}

/// The list of `choices` as a sentence says it: "10, 15 or 20".
pub(crate) fn listed(choices: &[u32]) -> String {
    let words: Vec<String> = choices.iter().map(u32::to_string).collect();
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => words.join(""),
    }
}

/// `v` to a tenth, without a trailing `.0`.
pub fn tenth(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    format!("{}", if r == 0.0 { 0.0 } else { r })
}

/// Read the value of the HCC input `name` (one of [`NAMES`]) into `run`; else what it is not
/// and what is used instead, as a link's note says them.
pub(crate) fn read(run: &mut HccRun, name: &str, value: &str) -> Result<(), (String, String)> {
    let bad = |expected: String, instead: &str| Err((expected, instead.to_owned()));
    match name {
        "hcc.model" => match word(value, MODELS) {
            Some(m) => run.model = Some(m),
            None => return bad("exclusive or continuous".into(), "the exclusive model runs"),
        },
        "hcc.grid" => match among(value, &GRIDS) {
            Some(g) => run.grid = Some(g),
            None => {
                return bad(
                    format!("a grid of {} voxels a side", listed(&GRIDS)),
                    "the grid of 20 runs",
                );
            }
        },
        "hcc.axes" => match three(value, AXIS_UM) {
            Some(a) => run.axes_um = Some(a),
            None => {
                return bad(
                    "three semi-axes from 50 to 1500 um".into(),
                    "the tumour of 600, 400 and 500 um is used",
                );
            }
        },
        "hcc.rotation" => match three(value, ROTATION_DEG) {
            Some(r) => run.rotation_deg = Some(r),
            None => {
                return bad(
                    "three angles from -180 to 180 degrees".into(),
                    "the tumour is turned 30 degrees about z",
                );
            }
        },
        "hcc.dose" => match within(value, DOSE_NM) {
            Some(d) => run.dose_nm = Some(d),
            None => return bad("a dose from 0 to 40 nM".into(), "4 nM is given"),
        },
        "hcc.flow" => match word(value, FLOWS) {
            Some(f) => run.flow = Some(f),
            None => {
                return bad(
                    "convection or diffusion".into(),
                    "the drug comes by convection",
                );
            }
        },
        "hcc.pressure" => match within(value, PRESSURE_PA) {
            Some(p) => run.pressure_pa = Some(p),
            None => return bad("a pressure from 0 to 200 Pa".into(), "60 Pa is used"),
        },
        "hcc.days" => match value
            .trim()
            .parse::<u32>()
            .ok()
            .filter(|d| (DAYS.0..=DAYS.1).contains(d))
        {
            Some(d) => run.days = Some(d),
            None => return bad("a whole number of days from 1 to 168".into(), "28 days run"),
        },
        "hcc.seed" => match value.trim().parse::<u32>().ok() {
            Some(s) => run.seed = Some(s),
            None => {
                return bad(
                    "a whole number from 0 to 4294967295".into(),
                    "the seed 42 is used",
                );
            }
        },
        "hcc.events" => match among(value, &EVENT_MINUTES) {
            Some(e) => run.event_min = Some(e),
            None => {
                return bad(
                    format!("an interval of {} min", listed(&EVENT_MINUTES)),
                    "events come every 60 min",
                );
            }
        },
        "hcc.init" => match word(value, INITS) {
            Some(i) => run.init = Some(i),
            None => return bad("burden or dense".into(), "the study's burden is seeded"),
        },
        "hcc.memory" => match among(value, &ENGINE_MIB) {
            Some(m) => run.engine_mib = Some(m),
            None => {
                return bad(
                    format!("an engine memory of {} MiB", listed(&ENGINE_MIB)),
                    "the engine may use 1024 MiB",
                );
            }
        },
        "hcc.keep" => match among(value, &KEEP_MIB) {
            Some(k) => run.keep_mib = Some(k),
            None => {
                return bad(
                    format!("a result limit of {} MiB", listed(&KEEP_MIB)),
                    "the result may take 1024 MiB",
                );
            }
        },
        _ => {}
    }
    Ok(())
}

/// The names and values of `run`, in the order of [`NAMES`]: what it names.
pub(crate) fn written(run: &HccRun) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let tenths = |v: [f64; 3]| v.map(tenth).join(",");
    if let Some(m) = run.model {
        out.push(("hcc.model", word_of(m, MODELS).to_owned()));
    }
    if let Some(g) = run.grid {
        out.push(("hcc.grid", g.to_string()));
    }
    if let Some(a) = run.axes_um {
        out.push(("hcc.axes", tenths(a)));
    }
    if let Some(r) = run.rotation_deg {
        out.push(("hcc.rotation", tenths(r)));
    }
    if let Some(d) = run.dose_nm {
        out.push(("hcc.dose", tenth(d)));
    }
    if let Some(f) = run.flow {
        out.push(("hcc.flow", word_of(f, FLOWS).to_owned()));
    }
    if let Some(p) = run.pressure_pa {
        out.push(("hcc.pressure", tenth(p)));
    }
    if let Some(d) = run.days {
        out.push(("hcc.days", d.to_string()));
    }
    if let Some(s) = run.seed {
        out.push(("hcc.seed", s.to_string()));
    }
    if let Some(e) = run.event_min {
        out.push(("hcc.events", e.to_string()));
    }
    if let Some(i) = run.init {
        out.push(("hcc.init", word_of(i, INITS).to_owned()));
    }
    if let Some(m) = run.engine_mib {
        out.push(("hcc.memory", m.to_string()));
    }
    if let Some(k) = run.keep_mib {
        out.push(("hcc.keep", k.to_string()));
    }
    out
}

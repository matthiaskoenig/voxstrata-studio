//! The `result/5` store of an HCC run in the browser (voxstrata `docs/contracts.md`), written
//! into the page's [`MemoryStore`] as the run worker posts its output times: OME-Zarr 0.5
//! images of the voxel grid on Zarr v3, each level 0 alone (a grid of at most 64 voxels a side
//! is one chunk), float32 with the fill value NaN, the bytes uncompressed. An output time's
//! images, its exact lineage and its events are written before the root's `written` counts it,
//! so that a reader takes every time below `written` as final.
//!
//! Besides the contract's images, the store holds:
//! - `diagnostics/<id>` (`clone`, `parent`, `cell_id`): the exclusive model's lineage as
//!   uint32 `[T, z, y, x]`, exact where the float32 images are not (above 2^24);
//! - `diagnostics/events/<t>.json`: the events of output time `t` (since the one before), the
//!   balance of the model's material and fluid, and the voxels in each state;
//! - `inputs/`: the scene, the study, the cell model and the composition as the run read them,
//!   `study.resolved.json` (the record's `settings`), `resources.json` (the limits asked for)
//!   and, once the run ends, `runtime.json` (what it took);
//! - the attribute `categories` of the image `cells.state`, the names of its states.

use std::collections::BTreeMap;
use std::sync::Arc;

use contracts::{
    CompositionRecord, DeviceChoice, EngineRecord, InfrastructureRecord, Precision, Provenance,
    RunRecord, RuntimesRecord, SimulationRecord, VoxelDevice, VoxelsRecord,
};
use serde_json::{Value, json};
use sha2::Digest;
use voxstrata_io::zarr3::MemoryStore;

use crate::hcc_plan::{CENTRE_UM, HccPlan, STATES};
use crate::run_panel::{VoxelFrame, VoxelSetup};

/// The edge of a chunk of the contract, voxels: a level within it is one chunk.
const CHUNK: usize = 64;

/// What an output time held: the voxels in each state of the exclusive model, and its events.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameSummary {
    /// The voxels in each state ([`STATES`]); empty for the continuous model.
    pub counts: Vec<u64>,
    /// The events since the output time before.
    pub events: u64,
}

/// The exclusive model's tumour as it starts (output time 0), measured in the frame of its
/// ellipsoid: each voxel's normalized radius, 1 on the ellipsoid's surface.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct InitialTumour {
    /// The tumour's voxels (sensitive or resistant).
    pub voxels: u64,
    /// The resistant voxels.
    pub resistant: u64,
    /// The largest normalized radius of a tumour voxel: at most 1 inside the ellipsoid.
    pub outermost: f64,
    /// The mean normalized radius of the resistant voxels.
    pub resistant_radius: f64,
    /// The mean normalized radius of the sensitive voxels.
    pub sensitive_radius: f64,
}

/// The `result/5` store of an HCC run, written as its output times come.
pub struct HccStore {
    store: MemoryStore,
    plan: Arc<HccPlan>,
    /// The root's `voxstrata` attributes, as last written.
    root: Value,
    /// The range of each image's level 0 at each time written (one for an image fixed over
    /// the run).
    ranges: Vec<Vec<Option<[f32; 2]>>>,
    /// The events of the run so far.
    events: u64,
    /// The exclusive tumour as it started.
    initial: Option<InitialTumour>,
}

/// The JSON bytes of `value`.
pub(crate) fn bytes_of(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_default()
}

/// The time now, s since the Unix epoch.
pub fn now_s() -> f64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// The smallest and largest finite value of `values`.
pub(crate) fn range_of(values: &[f32]) -> Option<[f32; 2]> {
    let (lo, hi) = values
        .iter()
        .filter(|v| v.is_finite())
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(*v), hi.max(*v))
        });
    (lo <= hi).then_some([lo, hi])
}

/// The record of input file `name` of `bytes`, stored as `inputs/<name>`.
pub(crate) fn input_record(name: &str, bytes: &[u8]) -> contracts::InputFile {
    let digest = sha2::Sha256::digest(bytes);
    contracts::InputFile {
        name: name.to_owned(),
        sha256: digest.iter().map(|b| format!("{b:02x}")).collect(),
        bytes: bytes.len() as u64,
        stored: Some(format!("inputs/{name}")),
    }
}

/// The OME time axis of `times`: its step and its first where they are uniform, else the
/// index of the time (scale 1, translation 0, no unit).
pub(crate) fn time_axis(times: &[f64]) -> (f64, f64, bool) {
    match times {
        [] => (1.0, 0.0, false),
        [t] => (1.0, *t, true),
        [t0, t1, ..] => {
            let step = t1 - t0;
            let uniform = step > 0.0
                && times
                    .windows(2)
                    .all(|w| ((w[1] - w[0]) - step).abs() <= 1e-9 * step.abs());
            if uniform {
                (step, *t0, true)
            } else {
                (1.0, 0.0, false)
            }
        }
    }
}

impl HccStore {
    /// The store of the run of `setup` (its plan, its output times, its engine) in `store`:
    /// its inputs, its root (nothing written), each image's group and level, its lineage and
    /// its diagnostics, `resources` the limits asked for and `started` when it started (s
    /// since the Unix epoch).
    pub fn create(
        store: MemoryStore,
        setup: &VoxelSetup,
        resources: &Value,
        started: f64,
    ) -> Result<HccStore, String> {
        let plan = setup.plan.clone();
        let n = plan.grid();
        if n > CHUNK {
            return Err(format!(
                "a grid of {n} voxels a side is more than the {CHUNK} of one chunk"
            ));
        }
        if setup.times != plan.times {
            return Err("the run's output times are not those the form asked for".to_owned());
        }
        let times = plan.times.len();
        for input in plan.inputs.all() {
            store.insert(&format!("inputs/{}", input.name), input.bytes.clone());
        }
        store.insert("inputs/study.resolved.json", bytes_of(&setup.resolved));
        store.insert("inputs/resources.json", bytes_of(resources));
        let group = |path: &str, attributes: Value| {
            let key = if path.is_empty() {
                "zarr.json".to_owned()
            } else {
                format!("{path}/zarr.json")
            };
            store.insert(
                &key,
                bytes_of(
                    &json!({"zarr_format": 3, "node_type": "group", "attributes": attributes}),
                ),
            );
        };
        group("fields", json!({}));
        group("properties", json!({}));
        let h = plan.settings.voxel_um();
        let (step, first, seconds) = time_axis(&plan.times);
        let mut ranges = Vec::with_capacity(plan.images.len());
        for image in &plan.images {
            let path = image_path(image.timed, &image.name);
            let mut axes = vec![];
            let mut scale = vec![h, h, h];
            let mut translation = vec![h / 2.0; 3];
            if image.timed {
                axes.push(if seconds {
                    json!({"name": "t", "type": "time", "unit": "second"})
                } else {
                    json!({"name": "t", "type": "time"})
                });
                scale.insert(0, step);
                translation.insert(0, first);
            }
            for a in ["z", "y", "x"] {
                axes.push(json!({"name": a, "type": "space", "unit": "micrometer"}));
            }
            let mut attributes = json!({
                "voxstrata": image.info,
                "ome": {"version": "0.5", "multiscales": [{
                    "name": image.name,
                    "axes": axes,
                    "datasets": [{"path": "0", "coordinateTransformations": [
                        {"type": "scale", "scale": scale},
                        {"type": "translation", "translation": translation},
                    ]}],
                }]},
            });
            if !image.categories.is_empty() {
                attributes["categories"] = json!(image.categories);
            }
            group(&path, attributes);
            let (shape, chunks, names, range) = if image.timed {
                (
                    vec![times, n, n, n],
                    vec![1, n, n, n],
                    json!(["t", "z", "y", "x"]),
                    json!(vec![Value::Null; times]),
                )
            } else {
                (
                    vec![n, n, n],
                    vec![n, n, n],
                    json!(["z", "y", "x"]),
                    Value::Null,
                )
            };
            store.insert(
                &format!("{path}/0/zarr.json"),
                bytes_of(&array_meta(
                    &shape,
                    &chunks,
                    "float32",
                    json!("NaN"),
                    names,
                    json!({"units": image.info.units, "range": range}),
                )),
            );
            ranges.push(vec![None; if image.timed { times } else { 1 }]);
        }
        if !plan.lineage.is_empty() {
            group(
                "diagnostics",
                json!({
                    "lineage": plan.lineage,
                    "states": STATES,
                    "time_unit": "s",
                    "voxel_order": "x-fastest",
                }),
            );
            for id in &plan.lineage {
                store.insert(
                    &format!("diagnostics/{id}/zarr.json"),
                    bytes_of(&array_meta(
                        &[times, n, n, n],
                        &[1, n, n, n],
                        "uint32",
                        json!(0),
                        json!(["t", "z", "y", "x"]),
                        json!({}),
                    )),
                );
            }
        }
        let fields: Vec<&str> = plan
            .images
            .iter()
            .filter(|i| i.timed)
            .map(|i| i.name.as_str())
            .collect();
        let properties: Vec<&str> = plan
            .images
            .iter()
            .filter(|i| !i.timed)
            .map(|i| i.name.as_str())
            .collect();
        let dims = [n, n, n];
        let voxels = plan.voxels();
        let tissue_um3 = voxels as f64 * h.powi(3);
        let porosity = plan.study["fields"][0]["porosity"].as_f64().unwrap_or(0.0);
        let inputs = &plan.inputs;
        let input =
            |i: &crate::hcc_plan::InputFile| Ok::<_, String>(input_record(&i.name, &i.bytes));
        let provenance = Provenance {
            simulation: SimulationRecord {
                scene: input(&inputs.scene)?,
                study: input(&inputs.study)?,
                vessels: None,
                cell_model: Some(input(&inputs.model)?),
            },
            engine: serde_json::from_value::<EngineRecord>(setup.engine.clone()).unwrap_or(
                EngineRecord {
                    version: "unknown".to_owned(),
                    commit: None,
                    dirty: None,
                    profile: "unknown".to_owned(),
                    rustc: "unknown".to_owned(),
                    cuda: false,
                },
            ),
            voxels: VoxelsRecord {
                min_um: [0.0; 3],
                voxel_um: h,
                dims,
                levels: vec![dims],
                voxels,
            },
            composition: CompositionRecord {
                tissue_voxels: voxels,
                tissue_um3,
                blood_um3: tissue_um3 * porosity,
                bile_um3: None,
                lumen_um3: BTreeMap::new(),
                pieces: BTreeMap::new(),
                terminals: BTreeMap::new(),
                roots: BTreeMap::new(),
                held_voxels: 0,
                secreting_voxels: None,
            },
            settings: setup.resolved.clone(),
            run: RunRecord {
                started_utc: contracts::utc_text(started.max(0.0) as u64),
                ended_utc: None,
                command: Vec::new(),
                threads: setup.mode.cores as usize,
                ranks: 1,
                device_requested: DeviceChoice::Cpu,
                device_used: VoxelDevice::Cpu,
                precision_requested: Precision::Double,
                precision_used: Precision::Double,
            },
            runtimes: None,
            // the browser tells its cores and nothing of its machine
            infrastructure: InfrastructureRecord {
                host: "web browser".to_owned(),
                os: "unknown".to_owned(),
                kernel: "unknown".to_owned(),
                cpu: "unknown".to_owned(),
                cores: setup.mode.cores as usize,
                memory_bytes: 0,
                devices: Vec::new(),
            },
        };
        let root = json!({
            "contract": contracts::RESULT_VOXEL_CONTRACT,
            "grid": {"min_um": [0.0, 0.0, 0.0], "voxel_um": h, "dims": dims},
            "times": plan.times,
            "fields": fields,
            "properties": properties,
            "mri_level": null,
            "written": 0,
            "provenance": provenance,
        });
        let written = HccStore {
            store,
            plan,
            root,
            ranges,
            events: 0,
            initial: None,
        };
        written.put_root();
        Ok(written)
    }

    /// The store.
    pub fn store(&self) -> &MemoryStore {
        &self.store
    }

    /// The events of the run so far.
    pub fn events(&self) -> u64 {
        self.events
    }

    /// The exclusive tumour as it started, once output time 0 is written.
    pub fn initial(&self) -> Option<&InitialTumour> {
        self.initial.as_ref()
    }

    /// The output times written.
    pub fn written(&self) -> u32 {
        self.root["written"].as_u64().unwrap_or(0) as u32
    }

    fn put_root(&self) {
        self.store.insert(
            "zarr.json",
            bytes_of(&json!({
                "zarr_format": 3,
                "node_type": "group",
                "attributes": {"voxstrata": self.root},
            })),
        );
    }

    /// Write output time `frame`: its images (an image fixed over the run at the first), its
    /// lineage and its events, then raise `written` to count it.
    pub fn append(&mut self, frame: &VoxelFrame) -> Result<FrameSummary, String> {
        let plan = self.plan.clone();
        let t = frame.index as usize;
        if t != self.written() as usize || t >= plan.times.len() {
            return Err(format!(
                "the run posted output time {} where {} was next",
                frame.index,
                self.written()
            ));
        }
        let voxels = plan.voxels() as usize;
        if frame.images.len() != plan.images.len() || frame.lineage.len() != plan.lineage.len() {
            return Err("the run posted an output time of other images than asked".to_owned());
        }
        for (k, (image, values)) in plan.images.iter().zip(&frame.images).enumerate() {
            if !image.timed && t > 0 {
                continue;
            }
            if values.len() != voxels {
                return Err(format!(
                    "the run posted {} voxels of {}, not {voxels}",
                    values.len(),
                    image.name
                ));
            }
            let path = image_path(image.timed, &image.name);
            let key = if image.timed {
                format!("{path}/0/c/{t}/0/0/0")
            } else {
                format!("{path}/0/c/0/0/0")
            };
            let range = range_of(values);
            // a chunk of the fill value alone is not stored
            if range.is_some() || values.iter().any(|v| !v.is_nan()) {
                let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
                self.store.insert(&key, bytes);
            }
            let at = if image.timed { t } else { 0 };
            self.ranges[k][at] = range;
            let meta_key = format!("{path}/0/zarr.json");
            let mut meta: Value = self
                .store
                .bytes(&meta_key)
                .and_then(|b| serde_json::from_slice(&b).ok())
                .ok_or_else(|| format!("{} has no level 0", image.name))?;
            let json_range = |r: &Option<[f32; 2]>| r.map_or(Value::Null, |r| json!(r));
            meta["attributes"]["range"] = if image.timed {
                Value::Array(self.ranges[k].iter().map(json_range).collect())
            } else {
                json_range(&self.ranges[k][0])
            };
            self.store.insert(&meta_key, bytes_of(&meta));
        }
        for (id, ids) in plan.lineage.iter().zip(&frame.lineage) {
            if ids.len() != voxels {
                return Err(format!("the run posted {} lineage ids of {id}", ids.len()));
            }
            let bytes: Vec<u8> = ids.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.store
                .insert(&format!("diagnostics/{id}/c/{t}/0/0/0"), bytes);
        }
        let events = frame.events.as_array().map_or(0, Vec::len) as u64;
        self.events += events;
        let state = plan.images.iter().position(|i| !i.categories.is_empty());
        let counts = state.map_or_else(Vec::new, |k| {
            let mut counts = vec![0u64; STATES.len()];
            for v in &frame.images[k] {
                if let Some(c) = (v.is_finite() && *v >= 0.0)
                    .then(|| counts.get_mut(*v as usize))
                    .flatten()
                {
                    *c += 1;
                }
            }
            counts
        });
        if plan.settings.exclusive() {
            self.store.insert(
                &format!("diagnostics/events/{t}.json"),
                bytes_of(&json!({
                    "index": t,
                    "time_s": frame.time_s,
                    "events": frame.events,
                    "balance": frame.balance,
                    "counts": STATES.iter().zip(&counts).map(|(s, c)| json!({"state": s, "voxels": c})).collect::<Vec<_>>(),
                })),
            );
            if t == 0
                && let Some(k) = state
            {
                self.initial = Some(initial_tumour(&plan, &frame.images[k]));
            }
        }
        self.root["written"] = json!(t + 1);
        self.put_root();
        Ok(FrameSummary { counts, events })
    }

    /// Write the end of the run: `runtime` (`inputs/runtime.json`: what it took, its `status`)
    /// and, where it ran to its end, when it ended and its phases.
    pub fn finish(&mut self, runtime: &Value, ended: Option<(f64, BTreeMap<String, f64>)>) {
        self.store.insert("inputs/runtime.json", bytes_of(runtime));
        if let Some((at, phases)) = ended {
            let provenance = &mut self.root["provenance"];
            provenance["run"]["ended_utc"] = json!(contracts::utc_text(at.max(0.0) as u64));
            provenance["runtimes"] = json!(RuntimesRecord {
                phases,
                batches: Vec::new(),
                host_peak_bytes: None,
                device_peak_bytes: Vec::new(),
            });
            self.put_root();
        }
    }
}

/// The group of an image: `fields/<name>` at each time, else `properties/<name>`.
pub(crate) fn image_path(timed: bool, name: &str) -> String {
    if timed {
        format!("fields/{name}")
    } else {
        format!("properties/{name}")
    }
}

/// The metadata of a Zarr v3 array of `shape` in chunks of `chunks`, its values `dtype`
/// little endian, uncompressed.
pub(crate) fn array_meta(
    shape: &[usize],
    chunks: &[usize],
    dtype: &str,
    fill: Value,
    names: Value,
    attributes: Value,
) -> Value {
    json!({
        "zarr_format": 3,
        "node_type": "array",
        "shape": shape,
        "data_type": dtype,
        "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": chunks}},
        "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
        "fill_value": fill,
        "codecs": [{"name": "bytes", "configuration": {"endian": "little"}}],
        "dimension_names": names,
        "attributes": attributes,
    })
}

/// The tumour's ellipsoid of `axes_um` turned by `rotation_deg` (about the fixed x, then y,
/// then z) about the box's centre, as the engine places it: a point's normalized radius is at
/// most 1 inside.
pub fn tumour_region(axes_um: [f64; 3], rotation_deg: [f64; 3]) -> contracts::InitialRegion {
    contracts::InitialState {
        id: String::new(),
        center_um: CENTRE_UM,
        shape: contracts::InitialShape::Ellipsoid {
            semiaxes_um: axes_um,
            rotation_deg: Some(rotation_deg),
        },
        inside: 1.0,
        outside: 0.0,
    }
    .region()
}

/// The tumour of output time 0 of `states` (the image `cells.state`, x fastest).
fn initial_tumour(plan: &HccPlan, states: &[f32]) -> InitialTumour {
    let n = plan.grid();
    let h = plan.settings.voxel_um();
    let s = plan.settings;
    let mut out = InitialTumour::default();
    let (mut sensitive, mut resistant) = (0.0, 0.0);
    let mut sensitive_n = 0u64;
    let region = tumour_region(s.axes_um, s.rotation_deg);
    for (i, v) in states.iter().enumerate() {
        let state = *v as i64;
        if !(1..=2).contains(&state) {
            continue;
        }
        let (x, y, z) = (i % n, (i / n) % n, i / (n * n));
        let centre = [x, y, z].map(|c| (c as f64 + 0.5) * h);
        let r = region.normalized_radius(centre);
        out.voxels += 1;
        out.outermost = out.outermost.max(r);
        if state == 2 {
            out.resistant += 1;
            resistant += r;
        } else {
            sensitive_n += 1;
            sensitive += r;
        }
    }
    out.resistant_radius = if out.resistant > 0 {
        resistant / out.resistant as f64
    } else {
        f64::NAN
    };
    out.sensitive_radius = if sensitive_n > 0 {
        sensitive / sensitive_n as f64
    } else {
        f64::NAN
    };
    out
}

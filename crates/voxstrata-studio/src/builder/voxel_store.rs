//! The `result/5` store of a run of voxels in the page (voxstrata `docs/contracts.md`), written into
//! a [`MemoryStore`] as the run's output times come: OME-Zarr 0.5 images on Zarr v3 with the levels
//! the contract asks for, float32 with the fill value NaN, uncompressed. All of an output time is
//! written before the root's `written` counts it, so what is below `written` is final.
//!
//! A frame comes from the run's worker and is taken for nothing: its index and the length of each
//! of its lists are held against the plan before anything of it is written.
//!
//! Besides the images there are `diagnostics/<id>` (the exact lineage of the exclusive model, as
//! uint32), `diagnostics/events/<t>.json` (its events and its balance) and `inputs/` (the files as
//! the run read them).

use std::collections::BTreeMap;
use std::sync::Arc;

use contracts::{
    CompositionRecord, DeviceChoice, EngineRecord, InfrastructureRecord, Precision, Provenance,
    RunRecord, RuntimesRecord, SimulationRecord, VoxelDevice, VoxelsRecord, level_dims,
};
use serde_json::{Value, json};
use voxstrata_compute::run::browser::{Grid, PlannedImage, STATES, VoxelFrame, VoxelPlan};
use voxstrata_compute::run::browser::{Mode, VoxelSetup};
use voxstrata_io::zarr3::MemoryStore;

use crate::hcc_store::{array_meta, bytes_of, image_path, input_record, range_of, time_axis};

/// The most voxels of a chunk along an axis, by the contract.
const CHUNK: usize = 64;

/// The store of a run, written as its output times come.
pub(crate) struct VoxelStore {
    store: MemoryStore,
    plan: Arc<VoxelPlan>,
    /// The voxels of each level, x y z, the finest first.
    levels: Vec<[usize; 3]>,
    /// The `voxstrata` attributes of the root, as they were last written.
    root: Value,
    /// The metadata of each level of each image, whose ranges grow with the times.
    metas: Vec<Vec<Value>>,
}

/// The edge of the chunks along an axis of `n` voxels: an axis longer than a chunk is cut into
/// equal ones, so that nearly nothing is kept beside the voxels.
fn chunk(n: usize) -> usize {
    n.div_ceil(n.div_ceil(CHUNK).max(1)).max(1)
}

/// `[x, y, z]` as an array has its axes.
fn zyx([x, y, z]: [usize; 3]) -> [usize; 3] {
    [z, y, x]
}

/// Whether the values of `image` are names or numbers of something, of which there is no mean.
fn is_label(image: &PlannedImage) -> bool {
    let lineage = ["cells.clone", "cells.parent", "cells.cell_id"];
    !image.categories.is_empty() || lineage.contains(&image.name.as_str())
}

/// The next coarser level of `values`, of `dims` voxels: the mean of what is finite in each eight
/// voxels, or the first of them where they are labels.
fn coarser(values: &[f32], dims: [usize; 3], label: bool) -> Vec<f32> {
    let [nx, ny, nz] = dims;
    let half = dims.map(|n| n.div_ceil(2));
    let mut out = Vec::with_capacity(half.iter().product());
    for z in 0..half[2] {
        for y in 0..half[1] {
            for x in 0..half[0] {
                let (mut sum, mut count) = (0.0, 0u32);
                for (dz, dy, dx) in (0..8).map(|k| (k >> 2, k >> 1 & 1, k & 1)) {
                    let [i, j, k] = [2 * x + dx, 2 * y + dy, 2 * z + dz];
                    if i >= nx || j >= ny || k >= nz || label && count > 0 {
                        continue;
                    }
                    let value = values[i + nx * (j + ny * k)];
                    if value.is_finite() {
                        sum += f64::from(value);
                        count += 1;
                    }
                }
                out.push(match count {
                    0 => f32::NAN,
                    n => (sum / f64::from(n)) as f32,
                });
            }
        }
    }
    out
}

/// The chunks of `values`, of `dims` voxels, with the end of each one's key; one that sticks out of
/// the grid is filled up with `fill`, and one of nothing but NaN is left out.
fn chunks<T: Copy, const N: usize>(
    values: &[T],
    dims: [usize; 3],
    fill: T,
    bytes: impl Fn(T) -> [u8; N],
    is_nothing: impl Fn(T) -> bool,
) -> Vec<(String, Vec<u8>)> {
    let size = dims.map(chunk);
    let counts = [0, 1, 2].map(|a| dims[a].div_ceil(size[a]));
    let mut out = Vec::new();
    for cz in 0..counts[2] {
        for cy in 0..counts[1] {
            for cx in 0..counts[0] {
                let mut chunk = Vec::with_capacity(N * size.iter().product::<usize>());
                let mut holds = false;
                for z in cz * size[2]..(cz + 1) * size[2] {
                    for y in cy * size[1]..(cy + 1) * size[1] {
                        for x in cx * size[0]..(cx + 1) * size[0] {
                            let inside = x < dims[0] && y < dims[1] && z < dims[2];
                            let value = match inside {
                                true => values[x + dims[0] * (y + dims[1] * z)],
                                false => fill,
                            };
                            holds |= !is_nothing(value);
                            chunk.extend(bytes(value));
                        }
                    }
                }
                if holds {
                    out.push((format!("{cz}/{cy}/{cx}"), chunk));
                }
            }
        }
    }
    out
}

/// The name the input `name` is stored under, which is no other one's.
fn stored(name: &str, taken: &[String]) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let mut name: String = name
        .chars()
        .map(|c| if plain(c) { c } else { '_' })
        .collect();
    while name.trim_matches('.').is_empty() || taken.contains(&name) {
        name.insert_str(0, "model-");
    }
    name
}

impl VoxelStore {
    /// The store of the run of `setup` on `grid`, `study` as it was sent and `started` at that time
    /// (s since the Unix epoch): all but its output times.
    pub(crate) fn create(
        store: MemoryStore,
        setup: &VoxelSetup,
        grid: Grid,
        study: &Value,
        started: f64,
    ) -> Result<VoxelStore, String> {
        let plan = setup.plan.clone();
        if setup.times != plan.times {
            return Err("the engine's output times are not those of the study".to_owned());
        }
        let voxels = grid.voxels().ok_or("the grid has too many voxels")?;
        let levels = level_dims(grid.dims);
        let group = |path: &str, attributes: Value| {
            let key = match path {
                "" => "zarr.json".to_owned(),
                path => format!("{path}/zarr.json"),
            };
            let group = json!({"zarr_format": 3, "node_type": "group", "attributes": attributes});
            store.insert(&key, bytes_of(&group));
        };
        let mut records = Vec::new();
        let mut taken = ["study.resolved.json", "runtime.json"]
            .map(String::from)
            .to_vec();
        for (name, bytes) in &plan.inputs {
            let name = stored(name, &taken);
            store.insert(&format!("inputs/{name}"), bytes.clone());
            records.push(input_record(&name, bytes));
            taken.push(name);
        }
        store.insert("inputs/study.resolved.json", bytes_of(&setup.resolved));
        group("fields", json!({}));
        group("properties", json!({}));
        let metas = plan
            .images
            .iter()
            .map(|image| {
                let path = image_path(image.timed, &image.name);
                group(&path, image_attributes(image, &plan, grid, levels.len()));
                let metas = levels.iter().map(|dims| level_meta(image, &plan, *dims));
                let metas: Vec<Value> = metas.collect();
                for (level, meta) in metas.iter().enumerate() {
                    store.insert(&format!("{path}/{level}/zarr.json"), bytes_of(meta));
                }
                metas
            })
            .collect();
        if !plan.lineage.is_empty() {
            group(
                "diagnostics",
                json!({
                    "lineage": plan.lineage, "states": STATES, "time_unit": "s",
                    "voxel_order": "x-fastest",
                }),
            );
            let [z, y, x] = zyx(grid.dims);
            let [cz, cy, cx] = zyx(grid.dims.map(chunk));
            for id in &plan.lineage {
                let meta = array_meta(
                    &[plan.times.len(), z, y, x],
                    &[1, cz, cy, cx],
                    "uint32",
                    json!(0),
                    json!(["t", "z", "y", "x"]),
                    json!({}),
                );
                store.insert(&format!("diagnostics/{id}/zarr.json"), bytes_of(&meta));
            }
        }
        let names = |timed| -> Vec<&str> {
            let of = plan.images.iter().filter(|image| image.timed == timed);
            of.map(|image| image.name.as_str()).collect()
        };
        let mut records = records.into_iter();
        let mut record = || records.next().ok_or("the plan has too few files");
        let simulation = SimulationRecord {
            scene: record()?,
            study: record()?,
            vessels: None,
            cell_model: Some(record()?),
        };
        let provenance = provenance(simulation, setup, grid, voxels, &levels, study, started);
        let root = json!({
            "contract": contracts::RESULT_VOXEL_CONTRACT,
            "grid": {"min_um": grid.min_um, "voxel_um": grid.voxel_um, "dims": grid.dims},
            "times": plan.times,
            "fields": names(true),
            "properties": names(false),
            "mri_level": null,
            "written": 0,
            "provenance": provenance,
        });
        let made = VoxelStore {
            store,
            levels,
            root,
            metas,
            plan,
        };
        made.put_root();
        Ok(made)
    }

    /// The output times written.
    pub(crate) fn written(&self) -> u32 {
        self.root["written"].as_u64().unwrap_or(0) as u32
    }

    fn put_root(&self) {
        let root = json!({
            "zarr_format": 3, "node_type": "group", "attributes": {"voxstrata": self.root},
        });
        self.store.insert("zarr.json", bytes_of(&root));
    }

    /// Whether `frame` is the next output time, whole; else what is wrong with it.
    fn fits(&self, frame: &VoxelFrame) -> Result<(), String> {
        let (plan, next) = (&self.plan, self.written());
        if frame.index != next || next as usize >= plan.times.len() {
            let index = frame.index;
            return Err(format!("output time {index} came where {next} was next"));
        }
        if frame.images.len() != plan.images.len() || frame.lineage.len() != plan.lineage.len() {
            return Err("an output time came with other images than asked for".to_owned());
        }
        let voxels: usize = self.levels[0].iter().product();
        let of_images = plan.images.iter().map(|image| &image.name);
        let of_images = of_images.zip(frame.images.iter().map(Vec::len));
        let of_ids = plan.lineage.iter().zip(frame.lineage.iter().map(Vec::len));
        for (name, len) in of_images.chain(of_ids) {
            if len != voxels {
                return Err(format!("{len} voxels of {name} came, not {voxels}"));
            }
        }
        Ok(())
    }

    /// Writes the output time `frame` and counts it. One that is not the next, or not whole, is
    /// refused, and nothing of it is written.
    pub(crate) fn append(&mut self, frame: &VoxelFrame) -> Result<(), String> {
        self.fits(frame)?;
        let plan = self.plan.clone();
        let t = frame.index as usize;
        for ((image, values), metas) in plan.images.iter().zip(&frame.images).zip(&mut self.metas) {
            if !image.timed && t > 0 {
                continue;
            }
            let path = image_path(image.timed, &image.name);
            let mut made: Option<Vec<f32>> = None;
            for (level, dims) in self.levels.iter().enumerate() {
                if level > 0 {
                    let finer = made.as_deref().unwrap_or(values);
                    made = Some(coarser(finer, self.levels[level - 1], is_label(image)));
                }
                let values = made.as_deref().unwrap_or(values);
                let of_time = if image.timed {
                    format!("{t}/")
                } else {
                    String::new()
                };
                for (at, bytes) in chunks(values, *dims, f32::NAN, f32::to_le_bytes, |value| {
                    value.is_nan()
                }) {
                    let key = format!("{path}/{level}/c/{of_time}{at}");
                    self.store.insert(&key, bytes);
                }
                let range = range_of(values).map_or(Value::Null, |range| json!(range));
                let attributes = &mut metas[level]["attributes"];
                match image.timed {
                    true => attributes["range"][t] = range,
                    false => attributes["range"] = range,
                }
                let key = format!("{path}/{level}/zarr.json");
                self.store.insert(&key, bytes_of(&metas[level]));
            }
        }
        for (id, ids) in plan.lineage.iter().zip(&frame.lineage) {
            for (at, bytes) in chunks(ids, self.levels[0], 0, u32::to_le_bytes, |_| false) {
                self.store
                    .insert(&format!("diagnostics/{id}/c/{t}/{at}"), bytes);
            }
        }
        if !plan.lineage.is_empty() {
            let events = json!({
                "index": t, "time_s": plan.times[t], "events": frame.events,
                "balance": frame.balance,
            });
            let key = format!("diagnostics/events/{t}.json");
            self.store.insert(&key, bytes_of(&events));
        }
        self.root["written"] = json!(t + 1);
        self.put_root();
        Ok(())
    }

    /// Notes that the run reached its end `at` that time (s since the Unix epoch), after `seconds`.
    pub(crate) fn finish(&mut self, at: f64, seconds: f64) {
        let provenance = &mut self.root["provenance"];
        provenance["run"]["ended_utc"] = json!(contracts::utc_text(at.max(0.0) as u64));
        provenance["runtimes"] = json!(RuntimesRecord {
            phases: BTreeMap::from([("run".to_owned(), seconds)]),
            batches: Vec::new(),
            host_peak_bytes: None,
            device_peak_bytes: Vec::new(),
        });
        self.put_root();
    }
}

/// The attributes of the group of `image`: what it is, and where its `levels` levels are.
fn image_attributes(image: &PlannedImage, plan: &VoxelPlan, grid: Grid, levels: usize) -> Value {
    let (step, first, uniform) = time_axis(&plan.times);
    let mut axes: Vec<Value> = ["z", "y", "x"]
        .map(|axis| json!({"name": axis, "type": "space", "unit": "micrometer"}))
        .to_vec();
    if image.timed {
        let mut axis = json!({"name": "t", "type": "time"});
        if uniform {
            axis["unit"] = json!("second");
        }
        axes.insert(0, axis);
    }
    let datasets = (0..levels).map(|level| {
        let edge = grid.voxel_um * f64::from(1u32 << level);
        let mut scale = vec![edge; 3];
        let [x, y, z] = grid.min_um.map(|min| min + edge / 2.0);
        let mut translation = vec![z, y, x];
        if image.timed {
            scale.insert(0, step);
            translation.insert(0, first);
        }
        json!({"path": level.to_string(), "coordinateTransformations": [
            {"type": "scale", "scale": scale},
            {"type": "translation", "translation": translation},
        ]})
    });
    let datasets: Vec<Value> = datasets.collect();
    let mut attributes = json!({
        "voxstrata": image.info,
        "ome": {"version": "0.5", "multiscales": [
            {"name": image.name, "axes": axes, "datasets": datasets},
        ]},
    });
    if !image.categories.is_empty() {
        attributes["categories"] = json!(image.categories);
    }
    attributes
}

/// The metadata of the level of `image` that has `dims` voxels.
fn level_meta(image: &PlannedImage, plan: &VoxelPlan, dims: [usize; 3]) -> Value {
    let (mut shape, mut chunks) = (zyx(dims).to_vec(), zyx(dims.map(chunk)).to_vec());
    let mut names = vec!["z", "y", "x"];
    let mut range = Value::Null;
    if image.timed {
        shape.insert(0, plan.times.len());
        chunks.insert(0, 1);
        names.insert(0, "t");
        range = json!(vec![Value::Null; plan.times.len()]);
    }
    let attributes = json!({"units": image.info.units, "range": range});
    array_meta(
        &shape,
        &chunks,
        "float32",
        json!("NaN"),
        json!(names),
        attributes,
    )
}

/// The record of the run of `setup`.
fn provenance(
    simulation: SimulationRecord,
    setup: &VoxelSetup,
    grid: Grid,
    voxels: u64,
    levels: &[[usize; 3]],
    study: &Value,
    started: f64,
) -> Provenance {
    let Mode { cores, .. } = setup.mode;
    let unknown = || "unknown".to_owned();
    let tissue_um3 = voxels as f64 * grid.voxel_um.powi(3);
    let porosity = study["fields"][0]["porosity"].as_f64().unwrap_or(1.0);
    let precision = || match study["voxel"]["precision"].as_str() {
        Some("single") => Precision::Single,
        _ => Precision::Double,
    };
    Provenance {
        simulation,
        engine: serde_json::from_value(setup.engine.clone()).unwrap_or_else(|_| EngineRecord {
            version: unknown(),
            commit: None,
            dirty: None,
            profile: unknown(),
            rustc: unknown(),
            cuda: false,
        }),
        voxels: VoxelsRecord {
            min_um: grid.min_um,
            voxel_um: grid.voxel_um,
            dims: grid.dims,
            levels: levels.to_vec(),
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
            threads: cores as usize,
            ranks: 1,
            device_requested: DeviceChoice::Cpu,
            device_used: VoxelDevice::Cpu,
            precision_requested: precision(),
            precision_used: precision(),
        },
        runtimes: None,
        // (a browser tells its cores and nothing else of its machine)
        infrastructure: InfrastructureRecord {
            host: "web browser".to_owned(),
            os: unknown(),
            kernel: unknown(),
            cpu: unknown(),
            cores: cores as usize,
            memory_bytes: 0,
            devices: Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use pollster::block_on;
    use voxstrata_compute::run::browser::{grid, voxel_plan};
    use voxstrata_compute::run::{BrowserOptions, RunFile, RunRequest, TargetOptions};
    use voxstrata_io::result5::ResultStore;

    use super::*;

    /// The size of the box, voxels: more than a chunk along x, and no even number along y and z.
    const DIMS: [usize; 3] = [100, 3, 5];

    fn request(exclusive: bool) -> RunRequest {
        let mut study = json!({
            "scene": "scene.json",
            "fields": [{"id": "D", "porosity": 0.25}],
            "cells": {"model": "models/study.json"},
            "voxel": {},
            "time": {"outputs": [0, 10, 30]},
        });
        if exclusive {
            study["voxel"]["exclusive"] = json!({});
        }
        let [x, y, z] = DIMS.map(|n| 5.0 + n as f64 * 10.0);
        let scene = json!({"mesh": {
            "format": "avascular", "bounds_um": [[5, 5, 5], [x, y, z]], "voxel_um": 10,
        }});
        RunRequest {
            name: "box".into(),
            study,
            scene,
            files: vec![RunFile {
                path: "models/study.json".into(),
                bytes: b"<sbml/>".to_vec().into(),
            }],
            options: TargetOptions::Browser(BrowserOptions::default()),
        }
    }

    fn setup(plan: &Arc<VoxelPlan>) -> VoxelSetup {
        VoxelSetup {
            plan: plan.clone(),
            times: plan.times.clone(),
            memory_bytes: 0,
            grouped_cells: 1,
            engine: Value::Null,
            resolved: json!({"resolved": true}),
            loaded_s: 0.0,
            seconds: 0.0,
            mode: Mode {
                cores: 4,
                why: None,
            },
        }
    }

    /// The value of the voxel `i` at the time `t`.
    fn value(t: u32, i: usize) -> f32 {
        t as f32 * 10_000.0 + i as f32
    }

    fn frame(plan: &VoxelPlan, index: u32) -> VoxelFrame {
        let voxels: usize = DIMS.iter().product();
        let values: Vec<f32> = (0..voxels).map(|i| value(index, i)).collect();
        VoxelFrame {
            index,
            time_s: plan.times[index as usize],
            images: vec![values; plan.images.len()],
            lineage: vec![(0..voxels as u32).map(|i| u32::MAX - i).collect(); plan.lineage.len()],
            events: json!([{"event": 1}]),
            balance: Value::Null,
            memory_bytes: 0,
            simulation_s: 0.0,
            seconds: 0.0,
            mode: Mode {
                cores: 4,
                why: None,
            },
        }
    }

    fn made(exclusive: bool) -> (MemoryStore, VoxelStore, Arc<VoxelPlan>) {
        let request = request(exclusive);
        let plan = Arc::new(voxel_plan(&request).unwrap());
        let store = MemoryStore::new();
        let grid = grid(&request.scene).unwrap();
        assert_eq!(grid.dims, DIMS);
        let made = VoxelStore::create(store.clone(), &setup(&plan), grid, &request.study, 0.0);
        (store, made.unwrap(), plan)
    }

    /// The voxel (x, y, z) of `level` of the image `name` at the time `time`, as a reader has it.
    fn read(store: &MemoryStore, name: &str, time: u32, level: u8, at: [usize; 3]) -> f32 {
        let result = block_on(ResultStore::open(Arc::new(store.clone()))).unwrap();
        let field = block_on(result.field(name)).unwrap();
        let at = at.map(|v| v as u32);
        block_on(field.sample(time, level, at)).unwrap().unwrap()
    }

    #[test]
    fn a_box_of_any_size_is_read_back_at_each_level() {
        let (store, mut writer, plan) = made(false);
        let of = |x, y, z| x + DIMS[0] * (y + DIMS[1] * z);
        for t in 0..3 {
            assert_eq!(writer.written(), t);
            writer.append(&frame(&plan, t)).unwrap();
        }
        writer.finish(5.0, 2.0);
        for (t, at) in [
            (0, [0, 0, 0]),
            (1, [63, 2, 1]),
            (2, [64, 1, 4]),
            (2, [99, 2, 4]),
        ] {
            let [x, y, z] = at;
            assert_eq!(
                read(&store, "D", t, 0, at),
                value(t, of(x, y, z)),
                "{t} {at:?}"
            );
        }
        // (a voxel of the next level is the mean of those in it: at the end there are fewer)
        let whole = [(20, 0, 2), (21, 0, 2), (20, 1, 2), (21, 1, 2)];
        let whole = whole
            .iter()
            .flat_map(|&(x, y, z)| [of(x, y, z), of(x, y, z + 1)]);
        let mean = whole.map(|i| f64::from(value(1, i))).sum::<f64>() / 8.0;
        assert_eq!(read(&store, "D", 1, 1, [10, 0, 1]), mean as f32);
        let corner = (value(1, of(98, 2, 4)) + value(1, of(99, 2, 4))) / 2.0;
        assert_eq!(read(&store, "D", 1, 1, [49, 1, 2]), corner);
        // one that stays is there once
        assert_eq!(read(&store, "pressure", 0, 0, [7, 0, 0]), 7.0);
        let result = block_on(ResultStore::open(Arc::new(store.clone()))).unwrap();
        assert_eq!(result.written(), 3);
        // each input under a name of its own, whatever the study calls it
        let inputs = |key: &str| store.bytes(&format!("inputs/{key}")).unwrap();
        assert_eq!(&*inputs("model-study.json"), b"<sbml/>");
        let study: Value = serde_json::from_slice(&inputs("study.json")).unwrap();
        assert_eq!(study["cells"]["model"], "models/study.json");
        // it is about as large as it was said to be
        let request = request(false);
        let said = voxstrata_compute::run::browser::kept_bytes(&request.study, &request.scene);
        let chunks = store.entries().into_iter();
        let chunks = chunks.filter(|(key, _)| key.contains("/c/"));
        let kept: usize = chunks.map(|(_, bytes)| bytes.len()).sum();
        assert_eq!(Some(kept as u64), said);
    }

    #[test]
    fn labels_are_not_averaged_and_ids_are_kept_exactly() {
        let (store, mut writer, plan) = made(true);
        writer.append(&frame(&plan, 0)).unwrap();
        for name in ["cells.state", "cells.cell_id"] {
            assert_eq!(read(&store, name, 0, 1, [10, 0, 0]), 20.0, "{name}");
        }
        let ids = store.bytes("diagnostics/cell_id/c/0/0/0/1").unwrap();
        assert_eq!(ids[..4], (u32::MAX - 50).to_le_bytes());
        let events = store.bytes("diagnostics/events/0.json").unwrap();
        let events: Value = serde_json::from_slice(&events).unwrap();
        assert_eq!(events["events"][0]["event"], 1);
    }

    #[test]
    fn a_frame_that_is_not_the_next_or_not_whole_writes_nothing() {
        let (store, mut writer, plan) = made(true);
        let before = store.entries().len();
        let mut bad = vec![frame(&plan, 1)];
        for change in [
            |f: &mut VoxelFrame| f.images[3].truncate(1),
            |f: &mut VoxelFrame| f.images[0].push(1.0),
            |f: &mut VoxelFrame| f.lineage[2].clear(),
            |f: &mut VoxelFrame| drop(f.lineage.pop()),
            |f: &mut VoxelFrame| f.images.clear(),
            |f: &mut VoxelFrame| f.index = u32::MAX,
        ] {
            let mut frame = frame(&plan, 0);
            change(&mut frame);
            bad.push(frame);
        }
        for frame in bad {
            assert!(writer.append(&frame).is_err());
        }
        assert_eq!((store.entries().len(), writer.written()), (before, 0));
        for t in 0..3 {
            writer.append(&frame(&plan, t)).unwrap();
        }
        // (there is no time after the last)
        let mut after = frame(&plan, 0);
        after.index = 3;
        assert!(writer.append(&after).is_err());
    }
}

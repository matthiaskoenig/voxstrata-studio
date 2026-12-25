//! What the page holds of a run by its own engine: its store in memory, how far that is, and whether
//! what the run's worker tells is what was asked for.
//!
//! The worker is taken for a file from anywhere: its lists have the lengths the plan and the store's
//! own metadata give them, its times come one after another, and what it sends in all is bounded. A
//! run that tells anything else is stopped.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;
use voxstrata_compute::run::browser::{
    Broken, Meshed, Mode, Progress, VoxelPlan, grid, mesh_keep_refusal,
};
use voxstrata_compute::run::{RunEnd, RunEvent, RunRequest};
use voxstrata_io::zarr3::MemoryStore;

use super::voxel_store::VoxelStore;
use crate::hcc_store::now_s;

/// The most bytes a store holds beside its output times: the mesh and what is said of it.
const BESIDE: u64 = 256 << 20;

/// A run in the page.
pub(crate) struct Live {
    /// Its number among those of the page.
    pub(crate) number: u32,
    pub(crate) store: MemoryStore,
    /// The output times written.
    pub(crate) written: u32,
    /// The output times asked for, s.
    pub(crate) times: Vec<f64>,
    /// The cores it is on, once that is known.
    pub(crate) mode: Option<Mode>,
    /// Its mesh, once that is made.
    pub(crate) meshed: Option<Meshed>,
    /// What it told of the last output time written.
    pub(crate) last: Option<Progress>,
    /// What it told of one that is not written yet.
    next: Option<Progress>,
    /// Whether it told its plan and waits to go on.
    pub(crate) waits: bool,
    /// How it ends, whatever is told yet: it was stopped for that.
    pub(crate) ends: Option<RunEnd>,
    /// Whether its result is shown as a volume at first.
    pub(crate) in_3d: bool,
    study: Value,
    scene: Value,
    /// The most bytes of output times that are kept.
    most: u64,
    /// What makes the output times fewer, where it is a demo.
    less: Option<&'static str>,
    started: f64,
    plan: Option<Arc<VoxelPlan>>,
    writer: Option<VoxelStore>,
    /// The bytes of a chunk of each array of a store that comes in chunks.
    arrays: HashMap<String, u64>,
}

/// A run whose worker told what it was not to.
fn broken(why: impl Into<String>) -> RunEnd {
    RunEnd::Broken(Broken::Worker(format!(
        "its worker went wrong: {}",
        why.into()
    )))
}

/// The bytes of a chunk of the array of the metadata `bytes`, which is not packed; none for a group.
fn chunk_bytes(bytes: &[u8]) -> Result<Option<u64>, &'static str> {
    const WHY: &str = "it sent metadata that do not read";
    let meta: Value = serde_json::from_slice(bytes).map_err(|_| WHY)?;
    if meta["node_type"] == "group" {
        return Ok(None);
    }
    let codecs = meta["codecs"].as_array().ok_or(WHY)?;
    if codecs.len() != 1 || codecs[0]["name"] != "bytes" {
        return Err(WHY);
    }
    let size = match meta["data_type"].as_str() {
        Some("float64" | "uint64" | "int64") => 8u64,
        Some("float32" | "uint32" | "int32") => 4,
        Some("uint16" | "int16") => 2,
        Some("uint8" | "int8" | "bool") => 1,
        _ => return Err(WHY),
    };
    let shape = &meta["chunk_grid"]["configuration"]["chunk_shape"];
    let mut shape = shape.as_array().ok_or(WHY)?.iter();
    let bytes = shape.try_fold(size, |all, n| all.checked_mul(n.as_u64()?));
    bytes.map(Some).ok_or(WHY)
}

impl Live {
    /// The run `request`, of whose output times `most` bytes are kept; `less`: what makes them fewer,
    /// a sentence ([`mesh_keep_refusal`]).
    pub(crate) fn new(request: &RunRequest, most: u64, less: Option<&'static str>) -> Live {
        let times = request.study["time"]["outputs"].as_array();
        let times = times.into_iter().flatten().filter_map(Value::as_f64);
        Live {
            number: crate::run_panel::next_run(),
            store: MemoryStore::new(),
            written: 0,
            times: times.collect(),
            mode: None,
            meshed: None,
            last: None,
            next: None,
            waits: false,
            ends: None,
            in_3d: request.scene["dimension"] == 3,
            study: request.study.clone(),
            scene: request.scene.clone(),
            most,
            less,
            started: now_s(),
            plan: None,
            writer: None,
            arrays: HashMap::new(),
        }
    }

    /// Whether it is one of voxels, which tells its plan and makes no mesh.
    fn is_planned(&self) -> bool {
        self.plan.is_some() || self.scene["mesh"]["format"] == "avascular"
    }

    /// Takes what the run tells of its result; or how it ends, where it cannot go on.
    pub(crate) fn take(&mut self, event: RunEvent) -> Result<(), RunEnd> {
        match event {
            RunEvent::Meshed(meshed) => {
                if self.is_planned() {
                    return Err(broken("it made a mesh, and the study is a box of voxels"));
                }
                if meshed.times as usize != self.times.len() {
                    return Err(broken("it computes other output times than the study's"));
                }
                if let Some(refused) = mesh_keep_refusal(&meshed, self.most, self.less) {
                    return Err(RunEnd::Failed {
                        message: refused.text,
                        at: Some(refused.at),
                    });
                }
                self.mode = Some(meshed.mode.clone());
                self.meshed = Some(meshed);
            }
            RunEvent::Progress(progress) => {
                self.mode = Some(progress.mode.clone());
                self.next = Some(progress);
            }
            RunEvent::Chunks(chunks) => self.take_chunks(chunks).map_err(broken)?,
            RunEvent::Written(written) => {
                let is_next = written == self.written + 1 || written == 0 && self.written == 0;
                if self.meshed.is_none() || !is_next || written as usize > self.times.len() {
                    return Err(broken("it left out an output time"));
                }
                self.written = written;
                // (nothing is claimed of a time before the store holds it)
                self.last = self.next.take().or(self.last.take());
            }
            RunEvent::Planned(plan) => {
                if !self.is_planned() || self.meshed.is_some() {
                    return Err(broken("it planned voxels, and the study is on a mesh"));
                }
                self.waits = self.plan.is_none();
                self.plan = Some(plan);
            }
            RunEvent::VoxelSetup(setup) => {
                let grid = grid(&self.scene).filter(|_| self.writer.is_none());
                let is_planned = self.plan.as_ref().is_some_and(|plan| *plan == setup.plan);
                let Some(grid) = grid.filter(|_| is_planned && !self.waits) else {
                    return Err(broken("it set up a run that was not asked for"));
                };
                let store = self.store.clone();
                let writer = VoxelStore::create(store, &setup, grid, &self.study, self.started);
                self.writer = Some(writer.map_err(broken)?);
                self.mode = Some(setup.mode);
            }
            RunEvent::VoxelFrame(frame) => {
                let Some(writer) = &mut self.writer else {
                    return Err(broken("it sent an output time before the run was set up"));
                };
                writer.append(&frame).map_err(broken)?;
                self.written = writer.written();
                self.mode = Some(frame.mode);
            }
            _ => {}
        }
        Ok(())
    }

    fn take_chunks(&mut self, chunks: Vec<(String, Vec<u8>)>) -> Result<(), String> {
        if self.meshed.is_none() {
            return Err("it sent a result before its mesh was made".to_owned());
        }
        for (key, bytes) in chunks {
            if key == "zarr.json" {
                chunk_bytes(&bytes)?;
            } else if let Some(array) = key.strip_suffix("/zarr.json") {
                if let Some(size) = chunk_bytes(&bytes)? {
                    self.arrays.insert(array.to_owned(), size);
                }
            } else {
                let array = key.split_once("/c/").map_or(&*key, |(array, _)| array);
                let name = voxstrata_doc::builder::check::cut(array);
                let len = bytes.len() as u64;
                match self.arrays.get(array) {
                    Some(size) if *size == len => {}
                    Some(size) => {
                        return Err(format!("it sent {len} bytes of {name}, not {size}"));
                    }
                    None => return Err(format!("it sent {name}, of which nothing is known")),
                }
            }
            self.store.insert(&key, bytes);
        }
        if self.store.size() > self.most.saturating_add(BESIDE) {
            return Err("it sent more than the page keeps".to_owned());
        }
        Ok(())
    }

    /// Takes an output time that is in the store and was not told any more, as the run was stopped in
    /// between: the store says itself how far it is written.
    pub(crate) fn settle(&mut self) {
        let root = self.store.bytes("zarr.json");
        let root: Option<Value> = root.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let written = root.and_then(|root| root["attributes"]["written"].as_u64());
        if self.writer.is_none() && written == Some(u64::from(self.written) + 1) {
            let _ = self.take(RunEvent::Written(self.written + 1));
        }
    }

    /// Notes that the run reached its end after `seconds`; or how it ends, where it did not.
    pub(crate) fn finish(&mut self, seconds: f64) -> Result<(), RunEnd> {
        if self.written as usize != self.times.len() {
            return Err(broken("it ended before the last output time"));
        }
        if let Some(writer) = &mut self.writer {
            writer.finish(now_s(), seconds);
        }
        Ok(())
    }

    /// The store as the parts of a ZIP archive.
    pub(crate) fn archive(&self) -> Result<Vec<crate::zip::Part>, String> {
        let files = self.store.entries().into_iter();
        let files: Vec<_> = files
            .map(|(key, bytes)| (format!("result.zarr/{key}"), bytes))
            .collect();
        crate::zip::archive(&files, now_s())
    }
}

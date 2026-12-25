//! A voxel run's side of the panel (the HCC demo's): its store set up and written as its output
//! times come, refused where it would keep more than the page holds, what the panel says of it
//! (the engine's memory, the states), its record (`inputs/runtime.json`) and its archive.

use super::*;

/// A voxel run's store and what the panel shows of it.
pub(super) struct VoxelRun {
    pub(super) writer: HccStore,
    /// The distinct points of its cell model.
    pub(super) grouped_cells: u64,
    /// The bytes of the engine's memory, as last said.
    pub(super) memory_bytes: u64,
    /// Since the run started, when voxstrata was loaded and when the run was set up, s.
    pub(super) loaded_s: f64,
    pub(super) set_up_s: f64,
    /// The wall time of its steps so far, s.
    pub(super) simulation_s: f64,
    /// What the last output time held.
    pub(super) last: FrameSummary,
}

impl RunPanel {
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
    pub(super) fn archive_name(&self) -> String {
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

    /// Write the end of the voxel run into its store, as `status` (`done`, `stopped`,
    /// `failed`): what it took, and where it ran to its end (`seconds` since it started), when
    /// it ended.
    pub(super) fn finish(&mut self, status: &str, seconds: Option<f64>) {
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

    /// The voxel run planned, its worker not started: refused where its output times would
    /// take more than the result's limit or the page holds (before voxstrata loads), else let
    /// go on; never where it is being stopped.
    pub(super) fn keep_or_refuse(&mut self, plan: &HccPlan) {
        if self.phase != Phase::Loading || self.stopping {
            return;
        }
        if let Some(refusal) = self.refusal(plan) {
            self.end(refusal);
            return;
        }
        self.runner.proceed();
    }

    /// Why the page refuses to keep the output times of `plan` (none: it keeps them).
    fn refusal(&self, plan: &HccPlan) -> Option<String> {
        let keeps = plan.bytes_kept();
        let limit = plan.settings.keep_bytes();
        if keeps <= self.keep_bytes.min(limit) {
            return None;
        }
        Some(if limit < self.keep_bytes {
            format!(
                "The run would keep {} of output times, more than its result limit of {}: \
                 raise the limit (up to {}), or choose a smaller grid or a shorter duration.",
                format_bytes(keeps),
                format_bytes(limit),
                format_bytes(self.keep_bytes)
            )
        } else {
            format!(
                "The run would keep {} of output times, more than the {} this page keeps: {}.",
                format_bytes(keeps),
                format_bytes(self.keep_bytes),
                Scene::Hcc.smaller()
            )
        })
    }

    /// The voxel run is set up: its store made and opened, its first output time on the way;
    /// refused (as when it was planned) where its store would keep more than the page or its
    /// result limit holds.
    pub(super) fn set_up(&mut self, setup: VoxelSetup) {
        let plan = setup.plan.clone();
        // (planned and kept before its worker; a plan which is not that one is refused here)
        if let Some(refusal) = self.refusal(&plan) {
            self.end(refusal);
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
    pub(super) fn frame(&mut self, frame: &VoxelFrame) {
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
}

//! A folder with all that a run needs: the channel, a simulator that follows a script, the settings
//! that name it, and the folder of runs. Nothing of the user's is read or written.
#![allow(dead_code, reason = "not every test asks for all of it")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;
use voxstrata_compute::run::local::LocalRunner;
use voxstrata_devhost::fakes;
use voxstrata_io::testing::{Result5Builder, TotalSpec};
use voxstrata_studio::StudioApp;
use voxstrata_studio::settings::FILE;

use super::build::{Window, harness, settle, study::channel, until};
#[cfg(unix)]
use super::supervised::nothing_is_left_of;

/// The times of the channel, s.
pub const TIMES: [f64; 4] = [0.0, 5.0, 10.0, 20.0];

pub struct Bench {
    pub dir: TempDir,
    pub study: PathBuf,
    pub simulator: PathBuf,
}

/// The store of the channel with its first `n` times written, into the folder `to`; at its `end`
/// with the totals, which the simulator writes last. (S is the most at a time that is not the
/// last: a finished store opens there.)
fn frame(to: &Path, n: u32, end: bool) {
    let store = Result5Builder::new([8, 1, 1], 100.0, &TIMES)
        .field("S", "mM", |t, _, _, x| {
            [0.0, 2.0, 2.5, 1.0][t as usize] / (1.0 + x as f32)
        })
        .field("P", "mM", |t, _, _, x| 0.1 * (t * x) as f32)
        .provenance(json!({"run": {"started_utc": "2026-12-24T10:00:00Z"}}))
        .written(n);
    let store = match end {
        true => store.totals(
            TIMES.to_vec(),
            vec![TotalSpec {
                name: "S.amount".into(),
                long_name: Some("S in the channel".into()),
                units: "fmol".into(),
                values: vec![0.0, 1.0, 2.0, 1.5],
            }],
        ),
        false => store,
    };
    store.write(to);
}

/// Copies what is in the folder `from`, but the root of its store, into the folder `to`.
fn copy_all(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for held in std::fs::read_dir(from).unwrap() {
        let held = held.unwrap();
        let there = to.join(held.file_name());
        if held.path().is_dir() {
            copy_all(&held.path(), &there);
            let root = held.path().join("zarr.json");
            if root.exists() {
                std::fs::copy(root, there.join("zarr.json")).unwrap();
            }
        } else if held.file_name() != "zarr.json" {
            std::fs::copy(held.path(), there).unwrap();
        }
    }
}

impl Bench {
    /// One whose simulator follows `script`.
    pub fn new(mut script: Value) -> Bench {
        let dir = tempfile::tempdir().unwrap();
        let study = channel(dir.path());
        script["pids"] = "pids.txt".into();
        if script["version"].is_null() {
            script["version"] = voxstrata_compute::find::CONTRACTS_VERSION.into();
        }
        let simulator = dir.path().join("simulator");
        std::fs::create_dir(&simulator).unwrap();
        let simulator = fakes::simulator(&script, &simulator);
        let bench = Bench {
            dir,
            study,
            simulator,
        };
        bench.set(|settings| {
            settings["simulator"] = bench.simulator.display().to_string().into();
            settings["runs"] = bench.runs().display().to_string().into();
        });
        bench
    }

    /// One whose simulator writes the store of the channel, a time after each gate: the first
    /// opens to a store that is begun and holds nothing yet.
    pub fn gated(mut script: Value) -> Bench {
        script["frames"] = "frames".into();
        script["gates"] = "gate".into();
        let bench = Bench::new(script);
        let frames = bench.near("frames");
        for i in 0..=TIMES.len() {
            frame(&frames.join(i.to_string()), i as u32, false);
        }
        frame(
            &frames.join((TIMES.len() + 1).to_string()),
            TIMES.len() as u32,
            true,
        );
        // (as the simulator begins it: its root is there before the groups of its fields)
        for held in std::fs::read_dir(frames.join("0")).unwrap() {
            let held = held.unwrap().path();
            if held.is_dir() {
                std::fs::remove_dir_all(held).unwrap();
            }
        }
        bench
    }

    fn near(&self, name: &str) -> PathBuf {
        self.simulator.with_file_name(name)
    }

    /// Brings the store in the folder `to` to its first `n` times, as the simulator does: its root
    /// comes last.
    pub fn write_store(&self, to: &Path, n: u32) {
        let next = self.dir.path().join(format!("frame-{n}"));
        frame(&next, n, false);
        copy_all(&next, to);
        let new = to.with_extension("new");
        std::fs::copy(next.join("zarr.json"), &new).unwrap();
        std::fs::rename(new, to.join("zarr.json")).unwrap();
    }

    /// Lets the simulator go on past the gate `i`: 0 to the store begun, `n` to that with `n`
    /// times, the next to the store with its totals, and the last to its end.
    pub fn open(&self, i: usize) {
        std::fs::write(self.near(&format!("gate{i}")), "").unwrap();
    }

    pub fn runs(&self) -> PathBuf {
        self.dir.path().join("runs")
    }

    pub fn settings(&self) -> PathBuf {
        self.dir.path().join("settings")
    }

    /// The settings as they are kept.
    pub fn kept(&self) -> Value {
        let kept = std::fs::read(self.settings().join(FILE)).unwrap_or(b"{}".into());
        serde_json::from_slice(&kept).unwrap()
    }

    /// Changes the settings before a window reads them.
    pub fn set(&self, change: impl FnOnce(&mut Value)) {
        let mut settings = self.kept();
        change(&mut settings);
        std::fs::create_dir_all(self.settings()).unwrap();
        std::fs::write(self.settings().join(FILE), settings.to_string()).unwrap();
    }

    /// `app` with the settings and the environment of the bench, in which there is a compiler.
    pub fn app(&self) -> impl FnOnce(StudioApp) -> StudioApp + 'static {
        let folder = self.settings();
        move |app| {
            let here = std::env::current_exe().unwrap();
            app.with_settings(folder)
                // (the clock of a window under test goes on by a quarter of a second in each pass)
                .with_refresh_every(Duration::from_secs(2))
                .with_environment(Arc::new(move |name| {
                    matches!(name, "CC" | "CXX").then(|| here.clone().into())
                }))
        }
    }

    /// `app` as [`Bench::app`] has it, whose simulator is killed `after` a stop it does not obey.
    pub fn app_killing(&self, after: Duration) -> impl FnOnce(StudioApp) -> StudioApp + 'static {
        let with = self.app();
        move |app| {
            let make = move |wake| {
                let runner = LocalRunner::new(wake).with_kill_after(after);
                let here = std::env::current_exe().unwrap();
                Box::new(runner.with_env(Arc::new(move |name| {
                    matches!(name, "CC" | "CXX").then(|| here.clone().into())
                }))) as Box<_>
            };
            with(app).with_runner(Box::new(make))
        }
    }

    /// The window of the study at `path`.
    pub fn window(
        &self,
        path: Option<&Path>,
        with: impl FnOnce(StudioApp) -> StudioApp + 'static,
    ) -> Window {
        let path = path.map(|path| path.display().to_string());
        let mut h = harness([1440.0, 900.0], move |cc| {
            with(StudioApp::launch(cc, path.as_deref(), None).expect("the window opens"))
        });
        settle(&mut h);
        h
    }

    /// The window of the channel.
    pub fn channel(&self) -> Window {
        self.window(Some(&self.study.clone()), self.app())
    }

    /// The numbers of the processes started: those asked for their version among them.
    pub fn pids(&self) -> Vec<i32> {
        let pids = std::fs::read_to_string(self.near("pids.txt")).unwrap_or_default();
        pids.lines().map(|pid| pid.parse().unwrap()).collect()
    }

    /// The folder of the run `name`.
    pub fn sub(&self, name: &str) -> PathBuf {
        self.runs().join(name)
    }

    /// The names in the folder of runs.
    pub fn subs(&self) -> Vec<String> {
        let subs = std::fs::read_dir(self.runs()).into_iter().flatten();
        let mut subs: Vec<String> = subs
            .map(|sub| sub.unwrap().file_name().into_string().unwrap())
            .collect();
        subs.sort();
        subs
    }

    /// Checks that nothing is left of what was started: of each run, and of who was asked for its
    /// version before.
    pub fn nothing_is_left(&self) {
        let (pids, runs) = (self.pids(), self.subs().len());
        assert!(runs > 0 && pids.len() > runs, "{pids:?} of {runs} runs");
        #[cfg(unix)]
        for pid in pids {
            nothing_is_left_of(pid);
        }
    }
}

/// Steps until the run of the window says `done`.
pub fn run_until(
    h: &mut Window,
    what: &str,
    done: impl Fn(&voxstrata_studio::builder::run::BuilderRun) -> bool,
) {
    until(h, what, |h| h.state().study_run().is_some_and(&done));
}

//! This machine as the target of a run: `voxstrata run` as a supervised process
//! ([`crate::process`]) in a folder of its own.
//!
//! # The folder
//!
//! A run makes `<runs>/<name>-NNN`, with the first number from 001 that is free (past 999 it gets
//! longer), and has it alone: the folder is made in one step, which fails where it is there. In
//! it are `study.json` and `scene.json`, whole on the disk before the simulator starts, `out`, the
//! folder of the simulator's results, and `run.log`, all that it wrote.
//!
//! The name of the folder is that of the run with a `-` for each character that is not a letter,
//! a digit, `-`, `_` or `.`, without the `-` and `.` at its two ends, and of at most
//! [`LONGEST_NAME`] bytes. With nothing left it is `run`.
//!
//! # The threads
//!
//! [`LocalRunner::start`] and [`LocalRunner::stop`] only change what is under a lock that nobody
//! holds while waiting for something. Each run has a thread: it makes the folder, starts the
//! process, passes on what that says, looks for the store and tells the end, which is its last
//! act. A stop is seen before each step; one that comes while the system starts the simulator
//! stops it as soon as it is there.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use contracts::{check_fem, lobule_voxel_study};
use serde_json::Value;
use voxstrata_doc::builder::check::place::place;
use voxstrata_doc::builder::check::{self, Checked, Engine, Layer, Level, Message};
use voxstrata_doc::command::{At, Part};

use super::{
    Device, LocalOptions, RunEnd, RunEvent, RunRequest, RunState, Runner, StoreAt, TargetOptions,
};
use crate::find::{self, cut_at, plain};
use crate::process::{
    Ended, KEPT_LINES, KILL_AFTER, Launch, Process, ProcessEvent, StartError, Stream, Wake,
};

/// The most bytes of the name of a run in that of its folder.
pub const LONGEST_NAME: usize = 100;

/// How often the root of the store is looked for until it is there.
const LOOK_EVERY: Duration = Duration::from_millis(100);

/// The most characters of a message of the simulator that are repeated. (Those of the contracts
/// are up to some 400 long.)
const LONGEST_MESSAGE: usize = 1000;

/// Gives the value of a variable of the environment, on the thread of a run.
pub type LocalEnv = Arc<dyn Fn(&str) -> Option<OsString> + Send + Sync>;

/// Runs studies on this machine. Dropping it stops its run and returns at once.
pub struct LocalRunner {
    shared: Arc<Shared>,
    env: LocalEnv,
    kill_after: Duration,
}

impl LocalRunner {
    /// A runner that calls `wake` when there is something to take, from any thread. It must
    /// return soon.
    pub fn new(wake: Wake) -> LocalRunner {
        LocalRunner {
            shared: Arc::new(Shared {
                state: Mutex::default(),
                changed: Condvar::new(),
                wake,
            }),
            env: Arc::new(|name| std::env::var_os(name)),
            kill_after: KILL_AFTER,
        }
    }

    /// It looks for the compiler in this environment, for tests. The simulator itself gets
    /// Studio's.
    #[must_use]
    pub fn with_env(mut self, env: LocalEnv) -> LocalRunner {
        self.env = env;
        self
    }

    /// A simulator that does not obey a stop is killed after this time and not after
    /// [`KILL_AFTER`], for tests.
    #[must_use]
    pub fn with_kill_after(mut self, kill_after: Duration) -> LocalRunner {
        self.kill_after = kill_after;
        self
    }
}

impl Runner for LocalRunner {
    fn start(&mut self, request: RunRequest) {
        if !self.shared.begin() {
            return;
        }
        let shared = self.shared.clone();
        let (env, kill_after) = (self.env.clone(), self.kill_after);
        let thread = std::thread::Builder::new().name("local run".to_owned());
        let started = thread.spawn(move || {
            // whatever happens, the run ends
            let run = AssertUnwindSafe(|| run(&shared, &request, &env, kill_after));
            let end = catch_unwind(run).unwrap_or_else(|_| {
                failed("The run was given up, by a fault of Studio.".to_owned())
            });
            shared.end(end);
        });
        if let Err(e) = started {
            self.shared
                .end(failed(format!("The run does not start: {e}.")));
        }
    }

    fn stop(&mut self) {
        self.shared.stop();
    }

    fn take(&mut self) -> Vec<RunEvent> {
        let mut state = self.shared.lock();
        state.logs = 0;
        std::mem::take(&mut state.events).into()
    }
}

impl Drop for LocalRunner {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

/// A runner, shared with the thread of its run.
struct Shared {
    state: Mutex<State>,
    /// Told when the thread of the run is to look again.
    changed: Condvar,
    wake: Wake,
}

#[derive(Default)]
struct State {
    events: VecDeque<RunEvent>,
    /// How many of them are lines of the log.
    logs: usize,
    /// The run, until its end is among the events.
    going: Option<Going>,
    /// Whether the process said something since the thread of the run looked.
    said: bool,
}

/// The run that goes.
#[derive(Default)]
struct Going {
    stopping: bool,
    /// Its simulator, once it is started.
    process: Option<Arc<Process>>,
}

impl State {
    /// Keep `event` until it is taken, of the lines of the log no more than [`KEPT_LINES`].
    fn tell(&mut self, event: RunEvent) {
        let is_log = |event: &RunEvent| matches!(event, RunEvent::Log(_));
        if is_log(&event) {
            self.logs += 1;
        }
        self.events.push_back(event);
        if self.logs > KEPT_LINES
            && let Some(oldest) = self.events.iter().position(is_log)
        {
            self.events.remove(oldest);
            self.logs -= 1;
        }
    }
}

impl Shared {
    /// (Also after a panic of a thread that held it: a run must be stopped all the same.)
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begin a run, unless one goes; whether it is begun.
    fn begin(&self) -> bool {
        let mut state = self.lock();
        let begins = state.going.is_none();
        if begins {
            state.going = Some(Going::default());
            state.said = false;
            state.tell(RunEvent::State(RunState::Starting));
        } else {
            let text = "A run is still going, so no other one was started. Stop it first.";
            state.tell(RunEvent::Log(text.to_owned()));
        }
        drop(state);
        (self.wake)();
        begins
    }

    /// See [`Runner::stop`].
    fn stop(&self) {
        let process = {
            let mut state = self.lock();
            let Some(going) = state.going.as_mut().filter(|going| !going.stopping) else {
                return;
            };
            going.stopping = true;
            let process = going.process.clone();
            state.tell(RunEvent::State(RunState::Stopping));
            process
        };
        if let Some(process) = process {
            process.stop();
        }
        (self.wake)();
    }

    fn stopping(&self) -> bool {
        self.lock()
            .going
            .as_ref()
            .is_some_and(|going| going.stopping)
    }

    /// The simulator is there: it runs, or it is stopped where a stop came meanwhile.
    fn runs(&self, process: &Arc<Process>) {
        let stop = {
            let mut state = self.lock();
            let going = state.going.get_or_insert_default();
            going.process = Some(process.clone());
            let stop = going.stopping;
            if !stop {
                state.tell(RunEvent::State(RunState::Running));
            }
            stop
        };
        if stop {
            process.stop();
        }
        (self.wake)();
    }

    fn tell(&self, events: impl IntoIterator<Item = RunEvent>) {
        let mut state = self.lock();
        events.into_iter().for_each(|event| state.tell(event));
        drop(state);
        (self.wake)();
    }

    /// The process said something.
    fn said(&self) {
        self.lock().said = true;
        self.changed.notify_all();
    }

    /// Wait until the process said something, at most for the time `within` if one is given.
    fn wait(&self, within: Option<Duration>) {
        let state = self.lock();
        let quiet = |state: &mut State| !state.said;
        let mut state = match within {
            Some(within) => {
                let waited = self.changed.wait_timeout_while(state, within, quiet);
                waited.unwrap_or_else(PoisonError::into_inner).0
            }
            None => {
                let waited = self.changed.wait_while(state, quiet);
                waited.unwrap_or_else(PoisonError::into_inner)
            }
        };
        state.said = false;
    }

    /// The run ended: the next may start.
    fn end(&self, end: RunEnd) {
        let mut state = self.lock();
        let going = state.going.take();
        state.tell(RunEvent::Ended(end));
        drop(state);
        // (after a panic this stops its process)
        drop(going);
        (self.wake)();
    }
}

fn failed(message: String) -> RunEnd {
    RunEnd::Failed { message, at: None }
}

/// Do the run `request`: how it ended.
fn run(shared: &Arc<Shared>, request: &RunRequest, env: &LocalEnv, kill_after: Duration) -> RunEnd {
    let TargetOptions::Local(options) = &request.options;
    let (study, scene) = (&request.study, &request.scene);
    if shared.stopping() {
        return RunEnd::Stopped;
    }
    if let Some(engine) = compiler_needed(study, scene, options)
        && let Err(e) = find::compiler(engine, &|name| env(name))
    {
        return RunEnd::Failed {
            message: format!("{e} The simulator compiles the cell model with it."),
            at: Some(At::new(Part::Study, "/cells")),
        };
    }
    if shared.stopping() {
        return RunEnd::Stopped;
    }
    let folder = match prepare(request, options) {
        Ok(folder) => folder,
        Err(message) => return failed(message),
    };
    if shared.stopping() {
        return RunEnd::Stopped;
    }
    let line = format!("The run is in {}", folder.display());
    shared.tell([RunEvent::Log(line)]);
    let out = folder.join("out");
    let launch = Launch {
        program: options.simulator.clone(),
        args: arguments(&folder.join("study.json"), &out, options),
        dir: Some(folder.clone()),
        log: Some(folder.join("run.log")),
        kill_after,
    };
    let wake = {
        let shared = shared.clone();
        Arc::new(move || shared.said())
    };
    let process = match Process::start(launch, wake) {
        Ok(process) => Arc::new(process),
        Err(StartError::Closing) => return RunEnd::Stopped,
        Err(e) => return failed(format!("{e}.")),
    };
    let started = Instant::now();
    shared.runs(&process);
    let (ended, said) = follow(shared, &process, &out.join("result.zarr"));
    match ended {
        Ended::Stopped => RunEnd::Stopped,
        Ended::Code(0) => RunEnd::Done {
            seconds: started.elapsed().as_secs_f64(),
        },
        ended => said.failure(&ended, study, scene),
    }
}

/// Pass on what `process` says until it ended, and tell of its `store` once its root is there: how
/// it ended, and what it said of that.
fn follow(shared: &Shared, process: &Process, store: &Path) -> (Ended, Said) {
    let root = store.join("zarr.json");
    let mut said = Said::default();
    let mut told = false;
    let mut look_at = Instant::now();
    loop {
        let mut ended = None;
        let mut events = Vec::new();
        for event in process.take() {
            match event {
                ProcessEvent::Line { stream, text } => {
                    let text = plain(&text);
                    if stream == Stream::Stderr {
                        said.hear(&text);
                    }
                    events.push(RunEvent::Log(text));
                }
                ProcessEvent::Ended(how) => ended = Some(how),
            }
        }
        // (a last look once it ended: the store may have come since the one before)
        if !told && (ended.is_some() || Instant::now() >= look_at) {
            told = is_whole(&root);
            if told {
                events.push(RunEvent::Store(StoreAt::Path(store.to_owned())));
            }
            look_at = Instant::now() + LOOK_EVERY;
        }
        if !events.is_empty() {
            shared.tell(events);
        }
        if let Some(ended) = ended {
            return (ended, said);
        }
        shared.wait((!told).then(|| look_at.saturating_duration_since(Instant::now())));
    }
}

/// Whether the file at `path` is there and is whole JSON: the simulator may be writing it.
fn is_whole(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| serde_json::from_slice::<Value>(&bytes).is_ok())
}

/// What a simulator wrote to its standard error, as far as it tells why it failed.
#[derive(Default)]
struct Said {
    /// What follows `error:` in its last line that begins with that.
    error: Option<String>,
    /// Its last line that is not blank.
    last: Option<String>,
}

impl Said {
    fn hear(&mut self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let error = line.strip_prefix("error:").map(str::trim);
        if let Some(error) = error.filter(|error| !error.is_empty()) {
            self.error = Some(error.to_owned());
        }
        self.last = Some(line.to_owned());
    }

    /// The failure of a simulator that `ended` so.
    fn failure(self, ended: &Ended, study: &Value, scene: &Value) -> RunEnd {
        if let Some(error) = self.error {
            return RunEnd::Failed {
                message: cut_at(&error, LONGEST_MESSAGE),
                at: named(&error, study, scene),
            };
        }
        let how = match ended {
            Ended::Signal(signal) => {
                format!("The simulator was ended by signal {signal}, which Studio did not send.")
            }
            Ended::Code(code) => format!("The simulator failed with code {code}."),
            Ended::Stopped => "The simulator was stopped.".to_owned(),
        };
        failed(match self.last {
            Some(last) => format!("{how} Its last line: {}", cut_at(&last, LONGEST_MESSAGE)),
            None => how,
        })
    }
}

/// The place that `message`, an error of the simulator, names; none where it names none.
///
/// The simulator puts what it was doing before the words of the contracts (`the cell model:
/// cells.parameters[0] 'k': ...`), so what follows each colon is looked at too, for a place inside
/// the one found so far. The paths of files are left out: a folder may be called `cells`.
fn named(message: &str, study: &Value, scene: &Value) -> Option<At> {
    let is_path = |word: &&str| Path::new(word.trim_start_matches(['\'', '"', '('])).is_absolute();
    let words: Vec<&str> = message.split(' ').filter(|word| !is_path(word)).collect();
    let message = words.join(" ");
    let found = |origin| {
        let mut at = place(&message, study, scene, origin);
        for (colon, _) in message.match_indices(": ") {
            let inner = place(&message[colon + 2..], study, scene, origin);
            let deeper = at.pointer.is_empty() || (inner != at && inner.is_in(&at));
            if deeper && !inner.pointer.is_empty() {
                at = inner;
            }
        }
        (!at.pointer.is_empty()).then_some(at)
    };
    found(Part::Study).or_else(|| found(Part::Scene))
}

/// Make the folder of the run and write its study and scene there; or a sentence that says what
/// cannot be made.
fn prepare(request: &RunRequest, options: &LocalOptions) -> Result<PathBuf, String> {
    let folder = claim(&options.runs, &folder_name(&request.name))?;
    for (name, value) in [
        ("study.json", &request.study),
        ("scene.json", &request.scene),
    ] {
        let path = folder.join(name);
        write(&path, value).map_err(|e| format!("{} cannot be written: {e}.", path.display()))?;
    }
    Ok(folder)
}

/// Write `value` to the new file at `path`, down to the disk.
fn write(path: &Path, value: &Value) -> std::io::Result<()> {
    let mut file = std::fs::File::create_new(path)?;
    file.write_all(format!("{value:#}\n").as_bytes())?;
    file.sync_all()
}

/// Make the first folder `<name>-NNN` in `runs` that is not there. Making it is what claims it:
/// another window that looks at the same time gets the next one.
fn claim(runs: &Path, name: &str) -> Result<PathBuf, String> {
    let said = |path: &Path, e| format!("The folder {} cannot be made: {e}.", path.display());
    // (the simulator runs in another folder than Studio)
    let runs = std::path::absolute(runs).map_err(|e| said(runs, e))?;
    std::fs::create_dir_all(&runs).map_err(|e| said(&runs, e))?;
    let mut number = 1_u64;
    loop {
        let folder = runs.join(format!("{name}-{number:03}"));
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => number += 1,
            Err(e) => return Err(said(&folder, e)),
        }
    }
}

/// The name of a folder for the run `name`, as the module says.
fn folder_name(name: &str) -> String {
    let safe = |c: char| match c {
        '-' | '_' | '.' => c,
        c if c.is_alphanumeric() => c,
        _ => '-',
    };
    let name: String = name.chars().map(safe).collect();
    let ends = ['-', '.'];
    let name = name.trim_matches(ends);
    let name = name[..name.floor_char_boundary(LONGEST_NAME)].trim_end_matches(ends);
    match name {
        "" => "run".to_owned(),
        name => name.to_owned(),
    }
}

/// The command line of `voxstrata run`. What the options leave open is not on it.
fn arguments(study: &Path, out: &Path, options: &LocalOptions) -> Vec<OsString> {
    let mut args = vec!["run".into(), study.into(), "--out".into(), out.into()];
    let mut add = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            args.extend([name.into(), value.into()]);
        }
    };
    let engine = options.engine.map(|engine| match engine {
        Engine::Voxel => "voxel".to_owned(),
        Engine::Fem => "fem".to_owned(),
    });
    add("--engine", engine);
    add("--voxel-um", options.voxel_um.map(|um| um.to_string()));
    add("--threads", options.threads.map(|n| n.to_string()));
    // (`auto` is what the simulator does without it; the finite elements take none)
    let device = match options.device {
        Device::Auto => None,
        Device::Cpu => Some("cpu".to_owned()),
        Device::Cuda => Some("cuda".to_owned()),
    };
    add("--device", device);
    args
}

/// The engine whose compiler ([`find::compiler`]) the run needs, because it compiles the cell
/// model of the study; none where it has no cells, or where a GPU may run them, which compiles its
/// own. The runner looks for the compiler before it makes anything.
pub fn compiler_needed(study: &Value, scene: &Value, options: &LocalOptions) -> Option<Engine> {
    if study["cells"].is_null() {
        return None;
    }
    let engine = options.engine.or_else(|| check::engine(study, scene))?;
    let given = |key: &str| {
        study["voxel"][key]
            .as_array()
            .is_some_and(|v| !v.is_empty())
    };
    // what the voxel engine has for the CPU alone
    let cpu_only =
        scene["mesh"]["format"] == "avascular" || given("initial_states") || given("cell_outputs");
    let compiles = match (engine, options.device) {
        (Engine::Fem, _) | (Engine::Voxel, Device::Cpu) => true,
        (Engine::Voxel, Device::Auto) => cpu_only,
        (Engine::Voxel, Device::Cuda) => false,
    };
    compiles.then_some(engine)
}

/// Why this machine does not run a study that was `checked`, whatever the contracts say of it: the
/// exclusive model with a flow that changes, which the native engine lacks, and what `engine`
/// refuses where it is not the study's own.
///
/// What needs the mathematics or the sizes of the cell model is left to the run.
pub fn refusal(
    checked: &Checked,
    study: &Value,
    scene: &Value,
    engine: Option<Engine>,
) -> Vec<Message> {
    let refused = |at, text| Message {
        level: Level::Error,
        at,
        text,
        layer: Layer::Target,
    };
    let mut messages = Vec::new();
    let exclusive = &study["voxel"]["exclusive"];
    let on_trees = scene["mesh"]["format"] == "voxels" && scene["mesh"]["terminals"] == "trees";
    if !exclusive.is_null() && !(exclusive["coupling"] == "fixed_vascular" && on_trees) {
        let text = "This machine runs voxel.exclusive only with the coupling fixed_vascular, on a \
                    scene of voxels with vessel trees. With the coupling dynamic it runs in the \
                    browser.";
        let at = At::new(Part::Study, "/voxel/exclusive");
        messages.push(refused(at, text.to_owned()));
    }
    let other = engine.filter(|engine| checked.engine != Some(*engine));
    if let (Some(engine), Some(of_study), Some(of_scene)) = (other, &checked.study, &checked.scene)
    {
        let result = match engine {
            Engine::Fem => check_fem(of_study, of_scene),
            // The voxel engine runs a study of the finite elements mapped to its grid, and
            // `check_voxels` is for the mapped one. No rule depends on the edge of the voxels.
            Engine::Voxel => lobule_voxel_study(of_study, of_scene, 10.0, None).map(drop),
        };
        if let Err(error) = result {
            let text = error.to_string();
            messages.push(refused(place(&text, study, scene, Part::Study), text));
        }
    }
    messages
}

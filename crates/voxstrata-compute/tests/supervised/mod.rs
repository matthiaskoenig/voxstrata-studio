//! What the tests of supervised processes share: a process with what it said so far, waited for
//! by its wakes, and whether anything is left of its group. Every wait has a bound, and nothing
//! here signals anything.
#![allow(dead_code)] // (each test binary uses its part)

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;
use voxstrata_compute::process::{Ended, Launch, Process, ProcessEvent, StartError, Stream};
use voxstrata_compute::run::{RunEvent, Runner};
use voxstrata_devhost::fakes;

/// How long anything here is waited for before the test fails.
pub const BOUND: Duration = Duration::from_secs(60);

/// `program` with `args`, killed 100 s after a stop it does not obey: longer than any test waits,
/// so a test that sees such a process end saw it obey.
pub fn launch(program: impl Into<PathBuf>, args: &[&str]) -> Launch {
    Launch {
        program: program.into(),
        args: args.iter().map(OsString::from).collect(),
        dir: None,
        log: None,
        kill_after: Duration::from_secs(100),
    }
}

/// `script` run by the shell.
#[cfg(unix)]
pub fn shell(script: &str) -> Launch {
    launch("sh", &["-c", script])
}

/// A process of a test.
pub struct Watched {
    pub process: Process,
    woken: Receiver<()>,
    /// What it said so far.
    pub events: Vec<ProcessEvent>,
    /// The folder of its program, if it is a fake.
    _dir: Option<TempDir>,
}

impl Watched {
    pub fn try_start(launch: Launch) -> Result<Self, StartError> {
        let (wake, woken) = channel();
        let wake = Arc::new(move || {
            let _ = wake.send(());
        });
        Ok(Self {
            process: Process::start(launch, wake)?,
            woken,
            events: Vec::new(),
            _dir: None,
        })
    }

    pub fn start(launch: Launch) -> Self {
        Self::try_start(launch).unwrap_or_else(|e| panic!("{e}"))
    }

    /// The fake simulator led by `script`, killed `kill_after` a stop it does not obey.
    pub fn fake(script: &Value, kill_after: Duration) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let program = fakes::simulator(script, dir.path());
        let mut fake = Self::start(Launch {
            kill_after,
            ..launch(program, &["run"])
        });
        fake._dir = Some(dir);
        fake
    }

    /// Wait until what it said fulfils `done`, looking again at each wake.
    pub fn until(&mut self, what: &str, done: impl Fn(&[ProcessEvent]) -> bool) {
        let end = Instant::now() + BOUND;
        loop {
            self.events.extend(self.process.take());
            if done(&self.events) {
                return;
            }
            let left = end.saturating_duration_since(Instant::now());
            if self.woken.recv_timeout(left).is_err() {
                let last = &self.events[self.events.len().saturating_sub(5)..];
                panic!("{what} did not come; the last it said: {last:?}");
            }
        }
    }

    /// The numbers in its first line of stdout, waited for: `{pid} {child}` of the fake, `$$` of
    /// the shell. (Lines of stderr may come before it: the two outputs are read apart.)
    pub fn numbers(&mut self) -> Vec<i32> {
        self.until("its first line", |events| {
            !lines_of(events, Stream::Stdout).is_empty()
        });
        lines_of(&self.events, Stream::Stdout)[0]
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect()
    }

    /// Wait for its end, which is the last it says: how it ended.
    pub fn end(&mut self) -> Ended {
        self.until("its end", |events| {
            matches!(events.last(), Some(ProcessEvent::Ended(_)))
        });
        assert!(!self.process.running());
        let ends = self
            .events
            .iter()
            .filter(|e| matches!(e, ProcessEvent::Ended(_)))
            .count();
        assert_eq!(ends, 1, "it ended more than once");
        match self.events.last() {
            Some(ProcessEvent::Ended(ended)) => ended.clone(),
            _ => unreachable!(),
        }
    }
}

/// Add what `runner` tells to `events` until they fulfil `done`, looking again at each wake.
pub fn told_until(
    runner: &mut dyn Runner,
    woken: &Receiver<()>,
    events: &mut Vec<RunEvent>,
    what: &str,
    done: impl Fn(&[RunEvent]) -> bool,
) {
    let end = Instant::now() + BOUND;
    loop {
        events.extend(runner.take());
        if done(events) {
            return;
        }
        let left = end.saturating_duration_since(Instant::now());
        if woken.recv_timeout(left).is_err() {
            let last = &events[events.len().saturating_sub(5)..];
            panic!("{what} did not come; the last it told: {last:?}");
        }
    }
}

/// The lines of `events` of both streams.
pub fn lines(events: &[ProcessEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ProcessEvent::Line { text, .. } => Some(text.as_str()),
            ProcessEvent::Ended(_) => None,
        })
        .collect()
}

/// The lines of `events` of one stream.
pub fn lines_of(events: &[ProcessEvent], of: Stream) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ProcessEvent::Line { stream, text } if *stream == of => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Check that the process `leader`, which this test started and which lives, leads a group of its
/// own. (It asks with the signal 0, which reaches nobody.)
#[cfg(unix)]
pub fn leads_a_group(leader: i32) {
    let group = rustix::process::Pid::from_raw(leader).unwrap();
    assert_eq!(rustix::process::test_kill_process_group(group), Ok(()));
}

/// Wait until no process is left in the group `group`, which a process of this test led. (One
/// killed stays in it until the system took note of its end, so this looks again. It asks with
/// the signal 0, which reaches nobody.)
#[cfg(unix)]
pub fn nothing_is_left_of(group: i32) {
    let group = rustix::process::Pid::from_raw(group).unwrap();
    let end = Instant::now() + BOUND;
    while rustix::process::test_kill_process_group(group) != Err(rustix::io::Errno::SRCH) {
        assert!(Instant::now() < end, "{group:?} still has processes");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Wait until `path` holds a whole line: a file is there before its program wrote into it, and a
/// program stopped in between leaves it empty.
pub fn holds_a_line(path: &Path) {
    let end = Instant::now() + BOUND;
    while !std::fs::read_to_string(path).is_ok_and(|text| text.ends_with('\n')) {
        assert!(Instant::now() < end, "{} holds no line", path.display());
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Wait until `path` is there.
pub fn appears(path: &Path) {
    let end = Instant::now() + BOUND;
    while !path.exists() {
        assert!(Instant::now() < end, "{} did not come", path.display());
        std::thread::sleep(Duration::from_millis(2));
    }
}

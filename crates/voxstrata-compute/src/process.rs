//! The programs Studio starts on this machine (the simulator, the composition editor's service),
//! supervised: what they say comes line by line, they can be stopped, and none is left behind.
//!
//! On Unix a process leads a process group of its own, so what it starts in turn ends with it.
//! [`Process::stop`] asks the group to end (SIGTERM) and kills it (SIGKILL) when it has not after
//! [`Launch::kill_after`]. On Windows the process is killed.
//!
//! # No signal to a stranger
//!
//! The system gives the number of a process to another one once its end was taken note of (it was
//! reaped). So the end of a leader is first seen without that (`waitid` with `NOWAIT`: its number
//! stays taken); then what is left of its group is killed; and only then it is reaped. A signal is
//! sent only under the lock that these three steps hold, and never after them.
//!
//! # Threads
//!
//! Nothing here waits on the caller's thread but [`Process::wait`] and [`finish`], and
//! [`Process::start`] for the system to start the program. Each process has a thread for each of
//! its two outputs and one that waits for its end; a stop adds one that waits to kill it.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[cfg(unix)]
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};

/// What Studio gives as [`Launch::kill_after`]: how long a process has to end by itself.
pub const KILL_AFTER: Duration = Duration::from_secs(10);

/// The most lines kept until they are taken; the oldest go first. The log has all.
pub const KEPT_LINES: usize = 10_000;

/// The most bytes of a line that are kept. A longer one comes as soon as it is longer, cut there,
/// with a note that it was; the rest of it goes to the log only. (A line also ends where the
/// program goes back to its start with a `\r`, to draw over it.)
pub const LINE_LIMIT: usize = 4096;

/// How long the end waits for the outputs to close once the process and its group are gone. They
/// close at once, unless a process that left the group (a daemon) holds them. The thread that reads
/// such an output, and its pipe, stay until the daemon writes to it or ends: at most two threads
/// for each process.
const OUTPUTS_CLOSE: Duration = Duration::from_secs(3);

pub use crate::Wake;

/// A program to start.
#[derive(Debug, Clone)]
pub struct Launch {
    /// The program: a path, or a name looked for on `PATH`.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<OsString>,
    /// The folder it runs in; none: Studio's own.
    pub dir: Option<PathBuf>,
    /// The file that gets all it writes, to both outputs, as it wrote it. An earlier file there is
    /// emptied before the program is started, so also when it then does not start.
    pub log: Option<PathBuf>,
    /// How long after a stop it is killed if it has not ended ([`KILL_AFTER`]).
    pub kill_after: Duration,
}

/// Which output a line was written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// The standard output.
    Stdout,
    /// The standard error.
    Stderr,
}

/// What a process did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessEvent {
    /// It wrote a line.
    Line {
        /// To which output.
        stream: Stream,
        /// The line without its end. Bytes that are not UTF-8 are replaced by U+FFFD, and what
        /// is past [`LINE_LIMIT`] is left out.
        text: String,
    },
    /// It ended: the last event.
    Ended(Ended),
}

/// How a process ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// By itself, with this code (-1 where the system does not tell it).
    Code(i32),
    /// By this signal, which Studio did not send (Unix).
    Signal(i32),
    /// Because it was stopped, whatever it ended with.
    Stopped,
}

/// Why a program was not started.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The system does not start it: it is missing or not executable.
    #[error("{} does not start: {}", program.display(), reason(source))]
    Program {
        /// The program.
        program: PathBuf,
        /// The system's error.
        source: std::io::Error,
    },
    /// The folder it is to run in is not there.
    #[error("there is no folder {}", .0.display())]
    Folder(PathBuf),
    /// The file for what it writes cannot be made.
    #[error("the log {} cannot be written: {source}", log.display())]
    Log {
        /// The file.
        log: PathBuf,
        /// The system's error.
        source: std::io::Error,
    },
    /// Studio is closing ([`finish`]): what starts now would be left behind.
    #[error("Studio is closing")]
    Closing,
}

/// Why the system does not start a program, in plain words where it is one of the usual reasons.
fn reason(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "it was not found".to_owned(),
        std::io::ErrorKind::PermissionDenied => {
            "it is not a program, or you may not run it".to_owned()
        }
        _ => error.to_string(),
    }
}

/// A program Studio started. Dropping it stops it and returns at once.
pub struct Process(Arc<Supervised>);

impl Process {
    /// Start `launch`; `wake` is called whenever there is something to take. This waits for the
    /// system (a program on a slow disk), so it is not for the UI thread.
    pub fn start(launch: Launch, wake: Wake) -> Result<Self, StartError> {
        // Held until the process is in the list: `finish` either finds it there or comes first.
        let mut started = lock(&STARTED);
        if started.closing {
            return Err(StartError::Closing);
        }
        if let Some(dir) = launch.dir.as_ref().filter(|dir| !dir.is_dir()) {
            return Err(StartError::Folder(dir.clone()));
        }
        let log = match launch.log {
            Some(path) => match File::create(&path) {
                Ok(file) => Some(Log { path, file }),
                Err(source) => return Err(StartError::Log { log: path, source }),
            },
            None => None,
        };
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = &launch.dir {
            command.current_dir(dir);
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let failed = |source| StartError::Program {
            program: launch.program.clone(),
            source,
        };
        let mut child = command.spawn().map_err(failed)?;
        let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
        let process = Arc::new(Supervised {
            leader: Mutex::new(Leader {
                child,
                ended: false,
                stopping: false,
            }),
            leader_ended: Condvar::new(),
            output: Mutex::new(Output {
                events: VecDeque::new(),
                open: 2,
                ended: false,
            }),
            output_changed: Condvar::new(),
            log: Mutex::new(log),
            kill_after: launch.kill_after,
            wake,
        });
        let threads = process
            .read(Stream::Stdout, stdout)
            .and_then(|()| process.read(Stream::Stderr, stderr))
            .and_then(|()| process.thread("process end", |process| process.supervise()));
        if let Err(source) = threads {
            // nobody would see its end
            lock(&process.leader).kill();
            process.wait_for_leader();
            return Err(failed(source));
        }
        started.running.push(process.clone());
        Ok(Self(process))
    }

    /// What it did since the last call. The lines of an output are in its order, those of the two
    /// outputs as they were read (each by its own thread), and the end is last. At most
    /// [`KEPT_LINES`] lines are kept between two calls.
    pub fn take(&self) -> Vec<ProcessEvent> {
        std::mem::take(&mut lock(&self.0.output).events).into()
    }

    /// Stop it and return at once; its end comes as [`Ended::Stopped`]. Does nothing to one that is
    /// being stopped or has ended.
    pub fn stop(&self) {
        self.0.stop();
    }

    /// Whether it runs: until its end can be taken.
    pub fn running(&self) -> bool {
        !lock(&self.0.output).ended
    }

    /// Wait until it has ended. For a thread of its own and for tests: never on the UI thread.
    pub fn wait(&self) {
        self.0.wait();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Stop every process that still runs, those let go of too, and wait for the last. From then on
/// none starts ([`StartError::Closing`]). It is called on each way out of Studio: as the window
/// exits, as `main` ends (a panic too, [`FinishOnDrop`]) and before the watchdog ends it. With
/// nothing left it returns at once; called on two threads, both wait for the last.
pub fn finish() {
    let running = {
        let mut started = lock(&STARTED);
        started.closing = true;
        started.running.clone()
    };
    for process in &running {
        process.stop();
    }
    for process in &running {
        process.wait();
    }
}

/// Calls [`finish`] when it is dropped. `main` holds one, so a panic that unwinds it leaves no
/// process behind either.
pub struct FinishOnDrop;

impl Drop for FinishOnDrop {
    fn drop(&mut self) {
        finish();
    }
}

/// The processes of Studio that have not ended.
struct Started {
    closing: bool,
    running: Vec<Arc<Supervised>>,
}

static STARTED: Mutex<Started> = Mutex::new(Started {
    closing: false,
    running: Vec::new(),
});

/// Lock `mutex`, also after a panic of another thread that held it: a process must be stopped
/// all the same.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A process, shared by its [`Process`] and its threads.
struct Supervised {
    leader: Mutex<Leader>,
    /// Told when [`Leader::ended`] is set.
    leader_ended: Condvar,
    output: Mutex<Output>,
    /// Told when an output closed and when the end was said.
    output_changed: Condvar,
    log: Mutex<Option<Log>>,
    kill_after: Duration,
    wake: Wake,
}

/// The process itself, which on Unix leads its group.
struct Leader {
    child: Child,
    /// Whether it was reaped, or is about to be under the same lock: its number is no longer
    /// its own, and nothing is sent to it.
    ended: bool,
    /// Whether it was stopped before it ended.
    stopping: bool,
}

/// What a process said, until it is taken.
struct Output {
    events: VecDeque<ProcessEvent>,
    /// How many of its outputs are still read.
    open: usize,
    /// Whether its end is among the events, or was taken: nothing comes after it.
    ended: bool,
}

/// The file that gets what a process writes.
struct Log {
    path: PathBuf,
    file: File,
}

#[cfg(unix)]
impl Leader {
    /// Whether it has ended, reaped or not.
    fn has_ended(&mut self) -> bool {
        let look = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
        // (an error: there is no such child any more)
        self.ended || !matches!(waitid(WaitId::Pid(self.pid()), look), Ok(None))
    }

    fn pid(&self) -> Pid {
        Pid::from_child(&self.child)
    }

    /// Send `signal` to its group, unless its number may be another's.
    fn signal(&self, signal: Signal) {
        if !self.ended {
            // (it fails where none of the group is left to take it)
            let _ = kill_process_group(self.pid(), signal);
        }
    }

    /// Ask it to end.
    fn ask(&mut self) {
        self.signal(Signal::TERM);
    }

    /// End it, whatever it does.
    fn kill(&mut self) {
        self.signal(Signal::KILL);
    }
}

#[cfg(not(unix))]
impl Leader {
    /// Whether it has ended.
    fn has_ended(&mut self) -> bool {
        self.ended || !matches!(self.child.try_wait(), Ok(None))
    }

    /// End it: Windows has no signal to ask with.
    fn ask(&mut self) {
        self.kill();
    }

    /// End it, whatever it does.
    fn kill(&mut self) {
        // (it fails where it has ended)
        let _ = self.child.kill();
    }
}

impl Supervised {
    /// Run `work` on a thread of its own.
    fn thread(
        self: &Arc<Self>,
        name: &str,
        work: impl FnOnce(&Arc<Self>) + Send + 'static,
    ) -> std::io::Result<()> {
        let process = self.clone();
        std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || work(&process))
            .map(drop)
    }

    /// See [`Process::stop`].
    fn stop(self: &Arc<Self>) {
        {
            let mut leader = lock(&self.leader);
            if leader.stopping || leader.has_ended() {
                return;
            }
            leader.stopping = true;
            leader.ask();
        }
        let patient = self.thread("process stop", |process| {
            let (mut leader, _) = process
                .leader_ended
                .wait_timeout_while(lock(&process.leader), process.kill_after, |leader| {
                    !leader.ended
                })
                .unwrap_or_else(PoisonError::into_inner);
            leader.kill();
        });
        if patient.is_err() {
            // no thread to wait with: it gets no time
            lock(&self.leader).kill();
        }
    }

    /// See [`Process::wait`].
    fn wait(&self) {
        let ended = self
            .output_changed
            .wait_while(lock(&self.output), |output| !output.ended);
        drop(ended.unwrap_or_else(PoisonError::into_inner));
    }

    /// Wait for the end of the leader, end what is left of its group, and reap it: how it ended,
    /// none where the system does not tell.
    #[cfg(unix)]
    fn wait_for_leader(&self) -> Option<ExitStatus> {
        let pid = lock(&self.leader).pid();
        let see = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
        let seen = loop {
            match waitid(WaitId::Pid(pid), see) {
                Err(rustix::io::Errno::INTR) => {}
                seen => break seen.is_ok(),
            }
        };
        let mut leader = lock(&self.leader);
        if seen {
            leader.kill();
        }
        leader.ended = true;
        // (it ended: this returns at once)
        let status = leader.child.wait().ok();
        self.leader_ended.notify_all();
        status
    }

    /// Wait for the end of the process: how it ended, none where the system does not tell. It looks
    /// every now and then, since a wait would keep the process from being killed meanwhile.
    #[cfg(not(unix))]
    fn wait_for_leader(&self) -> Option<ExitStatus> {
        let mut leader = lock(&self.leader);
        loop {
            match leader.child.try_wait() {
                Ok(None) => {
                    drop(leader);
                    std::thread::sleep(Duration::from_millis(20));
                    leader = lock(&self.leader);
                }
                ended => {
                    leader.ended = true;
                    self.leader_ended.notify_all();
                    return ended.ok().flatten();
                }
            }
        }
    }

    /// Wait for the end and say it after all that was written.
    fn supervise(self: &Arc<Self>) {
        let status = self.wait_for_leader();
        let ended = if lock(&self.leader).stopping {
            Ended::Stopped
        } else {
            status.map_or(Ended::Code(-1), how)
        };
        let (mut output, _) = self
            .output_changed
            .wait_timeout_while(lock(&self.output), OUTPUTS_CLOSE, |output| output.open > 0)
            .unwrap_or_else(PoisonError::into_inner);
        // Its log is closed before its end is told: Windows gives a folder no other name, and
        // does not remove it, while a file in it is open, and who hears of the end does that
        // with the folder of a mesh. (Where an output is still open, a program that outlived
        // this one writes to it, and its log goes on.)
        if output.open == 0 {
            drop(output);
            *lock(&self.log) = None;
            output = lock(&self.output);
        }
        output.events.push_back(ProcessEvent::Ended(ended));
        output.ended = true;
        self.output_changed.notify_all();
        drop(output);
        // (before the list, which a start holds for as long as the system takes for it)
        (self.wake)();
        lock(&STARTED)
            .running
            .retain(|process| !Arc::ptr_eq(process, self));
    }

    /// Read the output `stream` from `pipe` on a thread of its own, to its end.
    fn read(
        self: &Arc<Self>,
        stream: Stream,
        pipe: Option<impl Read + Send + 'static>,
    ) -> std::io::Result<()> {
        self.thread("process output", move |process| {
            if let Some(pipe) = pipe {
                process.read_lines(stream, pipe);
            }
            lock(&process.output).open -= 1;
            process.output_changed.notify_all();
        })
    }

    fn read_lines(&self, stream: Stream, mut pipe: impl Read) {
        let mut lines = Lines::default();
        let mut bytes = vec![0; 64 * 1024];
        loop {
            let read = match pipe.read(&mut bytes) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            lines.feed(&bytes[..read]);
            if !self.say(stream, &mut lines) {
                return;
            }
        }
        lines.close();
        self.say(stream, &mut lines);
    }

    /// Write what `lines` has to the log and keep its lines to be taken; whether anybody still
    /// listens (not after the end).
    fn say(&self, stream: Stream, lines: &mut Lines) -> bool {
        let mut said: Vec<ProcessEvent> = lines
            .whole
            .drain(..)
            .map(|text| ProcessEvent::Line { stream, text })
            .collect();
        said.extend(self.write_log(&lines.log).map(|text| ProcessEvent::Line {
            stream: Stream::Stderr,
            text,
        }));
        lines.log.clear();
        let woken = !said.is_empty();
        {
            let mut output = lock(&self.output);
            if output.ended {
                return false;
            }
            output.events.extend(said);
            let over = output.events.len().saturating_sub(KEPT_LINES);
            output.events.drain(..over);
        }
        if woken {
            (self.wake)();
        }
        true
    }

    /// Write `bytes` to the log. A log that fails (a full disk) is given up, which is said once;
    /// the process goes on.
    fn write_log(&self, bytes: &[u8]) -> Option<String> {
        let mut log = lock(&self.log);
        let Log { path, file } = log.as_mut()?;
        let error = file.write_all(bytes).err()?;
        let said = format!(
            "The log {} is not written any more: {error}",
            path.display()
        );
        *log = None;
        Some(said)
    }
}

/// How a process that nobody stopped ended.
fn how(status: ExitStatus) -> Ended {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return Ended::Signal(signal);
    }
    Ended::Code(status.code().unwrap_or(-1))
}

/// The lines in the bytes of an output, however they come in parts.
#[derive(Default)]
struct Lines {
    /// The start of a line whose end has not come, at most [`LINE_LIMIT`] bytes.
    line: Vec<u8>,
    /// Whether the line under way was cut: the rest of it is only for the log.
    cut: bool,
    /// Whether the last byte was a `\r`: a `\n` right after it ends the same line.
    returned: bool,
    /// The lines that came.
    whole: Vec<String>,
    /// The bytes for the log: whole lines (so those of the two outputs do not mix) and the parts
    /// of a cut one.
    log: Vec<u8>,
}

impl Lines {
    /// Take in `bytes`. A line ends at its `\n`, and what is shown of it also at a `\r` alone: a
    /// program that draws its progress over itself goes back to the start of the line and never
    /// ends it, and each of its states is a line here.
    fn feed(&mut self, bytes: &[u8]) {
        for part in bytes.split_inclusive(|b| matches!(*b, b'\n' | b'\r')) {
            let (ends, returns) = (part.ends_with(b"\n"), part.ends_with(b"\r"));
            let over = ends || returns;
            if self.cut {
                self.log.extend_from_slice(part);
                (self.cut, self.returned) = (!over, returns);
                continue;
            }
            let piece = &part[..part.len() - usize::from(over)];
            let nothing = piece.is_empty() && self.line.is_empty();
            // (the `\n` of a line of Windows, or a return on a line with nothing on it)
            if nothing && (returns || (ends && self.returned)) {
                self.log.extend_from_slice(part);
                self.returned = returns;
                continue;
            }
            self.returned = returns;
            self.line.extend_from_slice(piece);
            self.cut = self.line.len() > LINE_LIMIT;
            if !self.cut && !over {
                continue;
            }
            self.whole.push(text(&self.line));
            self.log.append(&mut self.line);
            if over {
                self.log.extend_from_slice(&part[part.len() - 1..]);
                self.cut = false;
            }
        }
    }

    /// The output closed: what is left is a line too.
    fn close(&mut self) {
        if self.cut || !self.line.is_empty() {
            self.feed(b"\n");
        }
    }
}

/// The text of the line `bytes`, cut at [`LINE_LIMIT`] (not within a letter) with a note.
fn text(bytes: &[u8]) -> String {
    if bytes.len() <= LINE_LIMIT {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    // a letter has at most 3 bytes after its first
    let end = (LINE_LIMIT - 3..=LINE_LIMIT)
        .rev()
        .find(|at| bytes[*at] & 0xC0 != 0x80)
        .unwrap_or(LINE_LIMIT);
    format!(
        "{} [the rest of this line is left out]",
        String::from_utf8_lossy(&bytes[..end])
    )
}

/// `line` as text alone: without what a terminal takes for a command (colours, titles, links), and
/// without control characters. A tab is a space.
pub(crate) fn plain(line: &str) -> String {
    const ESCAPE: char = '\u{1b}';
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let command = match c {
            ESCAPE => chars.next(),
            // (the same as one character)
            '\u{9b}' => Some('['),
            '\u{9d}' => Some(']'),
            '\t' => {
                plain.push(' ');
                continue;
            }
            c => {
                if !c.is_control() {
                    plain.push(c);
                }
                continue;
            }
        };
        match command {
            // its numbers, then a letter
            Some('[') => {
                chars.find(|c| ('@'..='~').contains(c));
            }
            // a text up to a bell or `ESC \`
            Some(']' | 'P' | 'X' | '^' | '_') => {
                while let Some(c) = chars.next() {
                    if matches!(c, '\u{7}' | '\u{9c}') {
                        break;
                    }
                    if c == ESCAPE {
                        chars.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            // more of it, then its last
            Some(' '..='/') => {
                chars.find(|c| !(' '..='/').contains(c));
            }
            _ => {}
        }
    }
    plain
}

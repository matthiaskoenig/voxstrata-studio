//! The model editor's service as Studio starts it, watches it and stops it, or one that runs
//! already and that the user named.
//!
//! One that Studio starts is a process of its own ([`crate::process`]): it ends with what it started
//! (a simulation), and with Studio. It listens on a free port of this machine, which it says in a
//! line; one that listens where other machines reach it is stopped. It is not started again by
//! itself. A service that was named is never stopped. It is asked whether it is one, and asked again
//! where a call to it fails ([`Service::upstream`]) or whoever uses it wants to know
//! ([`Service::ask`]).
//!
//! No function here waits: each service has a thread that does.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use serde_json::Value;
use url::Url;

use crate::serve::is_loopback;

use super::upstream::{HttpUpstream, Page, Upstream, UpstreamError};
use crate::process::{
    Ended, KEPT_LINES, KILL_AFTER, Launch, Process, ProcessEvent, StartError, Stream, Wake, plain,
};
use crate::said::cut_at;

/// How long a service has to say where it listens, and a named one to answer.
pub const START_LIMIT: Duration = Duration::from_secs(60);

/// What the line begins with in which a service says where it listens.
const LISTENS: &str = "Serving ";

/// The most characters repeated of what a named service says.
const MOST_SAID: usize = 1000;

/// How the service is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceLaunch {
    /// The program and its arguments, to which those of what follows are added.
    pub command: Vec<String>,
    /// The folder it runs in; none: Studio's own.
    pub dir: Option<PathBuf>,
    /// The folder of the compositions; none: the service's own.
    pub root: Option<PathBuf>,
    /// The folder of its results; none: the service's own.
    pub results: Option<PathBuf>,
    /// The folder of the vessels of tree studies.
    pub vessels: Option<PathBuf>,
    /// This Studio: the editor offers to open results only where it knows of one.
    pub studio: PathBuf,
    /// The simulator, where there is one: without it the editor runs nothing.
    pub simulator: Option<PathBuf>,
}

impl ServiceLaunch {
    /// The process; none where no program is named.
    fn process(self) -> Option<Launch> {
        let mut command = self.command.into_iter().map(OsString::from);
        let program = command.next()?;
        let mut args: Vec<OsString> = command.collect();
        args.extend(["--host", "127.0.0.1", "--port", "0"].map(OsString::from));
        for (option, path) in [
            ("--root", self.root),
            ("--results", self.results),
            ("--vessels", self.vessels),
            ("--studio", Some(self.studio)),
            ("--simulator", self.simulator),
        ] {
            if let Some(path) = path {
                args.extend([option.into(), path.into_os_string()]);
            }
        }
        Some(Launch {
            program: program.into(),
            args,
            dir: self.dir,
            log: None,
            kill_after: KILL_AFTER,
        })
    }
}

/// How far a service is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceState {
    /// It did not say yet where it listens; a named one did not answer yet.
    Starting,
    /// It listens there.
    Listening(Url),
    /// It ended without being asked to, did not start or cannot be used, and nothing of it is left.
    /// (Of one that was named nothing is known here but that it is not used.)
    Ended {
        /// Why, in a sentence. Its last lines are in the log.
        why: String,
    },
    /// It was stopped, and nothing of it is left. One that was named is not used any more.
    Stopped,
}

impl ServiceState {
    /// Whether it is the last.
    pub fn is_over(&self) -> bool {
        matches!(self, ServiceState::Ended { .. } | ServiceState::Stopped)
    }
}

/// The service. Dropping it stops one that Studio started, and returns at once.
pub struct Service {
    shared: Arc<Shared>,
    own: bool,
}

/// A service as calls are passed to it. Where one that was named gives no answer, it is asked
/// whether it is still there. (Studio sees the end of its own.)
struct Watched {
    http: HttpUpstream,
    /// The one that was named, while it is used.
    named: Weak<Shared>,
}

impl Watched {
    fn seen<T>(&self, answer: Result<T, UpstreamError>) -> Result<T, UpstreamError> {
        if matches!(answer, Err(UpstreamError::Gone))
            && let Some(shared) = self.named.upgrade()
        {
            shared.ask();
        }
        answer
    }
}

impl Upstream for Watched {
    fn post(&self, body: &[u8]) -> Result<(u16, Vec<u8>), UpstreamError> {
        self.seen(self.http.post(body))
    }

    fn page(&self, path: &str) -> Result<Page, UpstreamError> {
        self.seen(self.http.page(path))
    }
}

struct Shared {
    inner: Mutex<Inner>,
    /// Told when the thread of the service is to look again.
    changed: Condvar,
    wake: Wake,
}

struct Inner {
    state: ServiceState,
    log: VecDeque<String>,
    /// Whether the process said something since the thread looked.
    said: bool,
    stopping: bool,
    /// Whether one that listens is asked again.
    asking: bool,
    /// Its process, once it is started and until it ended.
    process: Option<Arc<Process>>,
}

impl Inner {
    /// It is over with `state`, unless it was before: the first state that is over stays. Its
    /// process is given to be dropped once the lock is, which stops it (after a panic).
    fn over(&mut self, state: ServiceState) -> Option<Arc<Process>> {
        if !self.state.is_over() {
            self.state = state;
        }
        self.process.take()
    }
}

impl Service {
    /// Start one. `wake` is called, from any thread, when its state is another or it said something;
    /// it must return soon.
    pub fn start(launch: ServiceLaunch, wake: Wake) -> Service {
        Service::start_within(launch, START_LIMIT, wake)
    }

    /// [`Service::start`], stopped where it does not say `within` that time where it listens.
    pub fn start_within(launch: ServiceLaunch, within: Duration, wake: Wake) -> Service {
        Service::of(true, wake, move |shared| supervise(shared, launch, within))
    }

    /// The one that runs at `address` already. It is asked for its compositions, which only the
    /// model editor's service answers, and is never stopped.
    pub fn named(address: Url, wake: Wake) -> Service {
        Service::of(false, wake, move |_| probe(address))
    }

    /// A service whose thread does `work`, which gives the state it leaves.
    fn of(
        own: bool,
        wake: Wake,
        work: impl FnOnce(&Arc<Shared>) -> ServiceState + Send + 'static,
    ) -> Service {
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner {
                state: ServiceState::Starting,
                log: VecDeque::new(),
                said: false,
                stopping: false,
                asking: false,
                process: None,
            }),
            changed: Condvar::new(),
            wake,
        });
        let of = shared.clone();
        let thread = std::thread::Builder::new().name("model editor".to_owned());
        let started = thread.spawn(move || {
            // whatever happens, it ends
            let left = catch_unwind(AssertUnwindSafe(|| work(&of)));
            of.leave(left.unwrap_or_else(|_| {
                let why = "The model editor's service was given up, by a fault of Studio.";
                ended(why.to_owned())
            }));
        });
        if let Err(e) = started {
            let why = format!("The model editor's service does not start: {e}.");
            shared.leave(ended(why));
        }
        Service { shared, own }
    }

    /// How far it is. One that is being stopped is as it was until nothing of it is left
    /// ([`Service::stopping`]).
    pub fn state(&self) -> ServiceState {
        self.shared.lock().state.clone()
    }

    /// What passes calls to it; none where it does not listen. It knows no more of a service that was
    /// dropped.
    pub fn upstream(&self) -> Option<Arc<dyn Upstream>> {
        let ServiceState::Listening(address) = self.state() else {
            return None;
        };
        Some(Arc::new(Watched {
            http: HttpUpstream::new(address),
            named: match self.own {
                true => Weak::new(),
                false => Arc::downgrade(&self.shared),
            },
        }))
    }

    /// Ask one that was named and listens whether it is still there, and return at once. It listens
    /// meanwhile; where it does not answer, it has ended.
    pub fn ask(&self) {
        if !self.own {
            self.shared.ask();
        }
    }

    /// Whether it is asked again and did not answer yet.
    pub fn asking(&self) -> bool {
        self.shared.lock().asking
    }

    /// The lines it said since the last call, as text alone, at most [`KEPT_LINES`]. Those before a
    /// state are there once that is.
    pub fn take_log(&self) -> Vec<String> {
        std::mem::take(&mut self.shared.lock().log).into()
    }

    /// Stop it and return at once; its end comes as [`ServiceState::Stopped`]. One that was named
    /// goes on, and is only not used any more.
    pub fn stop(&self) {
        self.shared.stop();
        if !self.own {
            self.shared.leave(ServiceState::Stopped);
        }
    }

    /// Whether it was stopped and something of it is left.
    pub fn stopping(&self) -> bool {
        let inner = self.shared.lock();
        inner.stopping && !inner.state.is_over()
    }

    /// Whether Studio started it, and stops it.
    pub fn is_own(&self) -> bool {
        self.own
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

impl Shared {
    /// (Also after a panic of a thread that held it: a service must be stopped all the same.)
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stop(&self) {
        let process = {
            let mut inner = self.lock();
            inner.stopping = true;
            inner.process.clone()
        };
        if let Some(process) = process {
            process.stop();
        }
    }

    /// The process is there: it runs, or it is stopped where a stop came meanwhile.
    fn runs(&self, process: &Arc<Process>) {
        let stopping = {
            let mut inner = self.lock();
            inner.process = Some(process.clone());
            inner.stopping
        };
        if stopping {
            process.stop();
        }
    }

    /// The process said something.
    fn said(&self) {
        self.lock().said = true;
        self.changed.notify_all();
    }

    /// Wait until the process said something, or until `end`; whether it said something.
    fn wait(&self, end: Option<Instant>) -> bool {
        let silent = |inner: &mut Inner| !inner.said;
        let mut inner = match end {
            None => {
                let waited = self.changed.wait_while(self.lock(), silent);
                waited.unwrap_or_else(PoisonError::into_inner)
            }
            Some(end) => {
                let left = end.saturating_duration_since(Instant::now());
                let waited = self.changed.wait_timeout_while(self.lock(), left, silent);
                waited.unwrap_or_else(PoisonError::into_inner).0
            }
        };
        std::mem::take(&mut inner.said)
    }

    fn log(&self, lines: Vec<String>) {
        if lines.is_empty() {
            return;
        }
        let mut inner = self.lock();
        inner.log.extend(lines);
        let over = inner.log.len().saturating_sub(KEPT_LINES);
        inner.log.drain(..over);
        drop(inner);
        (self.wake)();
    }

    /// Ask it again, on a thread of its own, where it listens and is not asked already.
    fn ask(self: &Arc<Shared>) {
        let address = {
            let mut inner = self.lock();
            let ServiceState::Listening(address) = &inner.state else {
                return;
            };
            let address = address.clone();
            if std::mem::replace(&mut inner.asking, true) {
                return;
            }
            address
        };
        let of = self.clone();
        let thread = std::thread::Builder::new().name("model editor".to_owned());
        let asked = thread.spawn(move || {
            let found = catch_unwind(AssertUnwindSafe(|| probe(address)));
            let left = match found {
                Ok(left @ ServiceState::Ended { .. }) => Some(left),
                _ => None,
            };
            of.answered(left);
        });
        if asked.is_err() {
            // (there is no thread for it now: the next call asks again)
            self.lock().asking = false;
        }
    }

    fn listens(&self, address: Url) {
        self.lock().state = ServiceState::Listening(address);
        (self.wake)();
    }

    /// The last of the thread, and of a stop: the first state that is over stays.
    fn leave(&self, state: ServiceState) {
        let process = {
            let mut inner = self.lock();
            inner.over(state)
        };
        drop(process);
        (self.wake)();
    }

    /// The answer of one that was asked again: `left` where it has ended. Its end and that it is
    /// asked no more come in one step: who waits for either sees the other.
    fn answered(&self, left: Option<ServiceState>) {
        let process = {
            let mut inner = self.lock();
            inner.asking = false;
            left.and_then(|left| inner.over(left))
        };
        drop(process);
        (self.wake)();
    }
}

fn ended(why: String) -> ServiceState {
    ServiceState::Ended { why }
}

/// Start the process of `launch` and follow it to its end: the state it leaves.
fn supervise(shared: &Arc<Shared>, launch: ServiceLaunch, within: Duration) -> ServiceState {
    let Some(launch) = launch.process() else {
        return ended("No command is named that starts it.".to_owned());
    };
    if shared.lock().stopping {
        return ServiceState::Stopped;
    }
    let said = shared.clone();
    let process = match Process::start(launch, Arc::new(move || said.said())) {
        Ok(process) => Arc::new(process),
        Err(StartError::Folder(dir)) => {
            return ended(format!("There is no folder {}.", dir.display()));
        }
        Err(e) => return ended(format!("{e}.")),
    };
    shared.runs(&process);
    let mut listens_by = Some(Instant::now() + within);
    // why Studio stopped it, where nobody asked for that
    let mut given_up = None;
    loop {
        let (mut lines, mut end, mut address) = (Vec::new(), None, None);
        for event in process.take() {
            match event {
                ProcessEvent::Line { stream, text } => {
                    let text = plain(&text);
                    if stream == Stream::Stdout && listens_by.is_some() && address.is_none() {
                        address = address_in(&text);
                    }
                    lines.push(text);
                }
                ProcessEvent::Ended(how) => end = Some(how),
            }
        }
        // (whoever sees a state finds the lines before it)
        shared.log(lines);
        if let Some(address) = address {
            listens_by = None;
            if is_loopback(&address) {
                shared.listens(address);
            } else {
                given_up = Some(format!(
                    "The model editor's service listens at {address}, which is not on this machine \
                     alone, so Studio stopped it."
                ));
                process.stop();
            }
        }
        if let Some(how) = end {
            let stopped = shared.lock().stopping;
            return match (given_up, how) {
                _ if stopped => ServiceState::Stopped,
                (Some(why), _) => ended(why),
                // (Studio ends)
                (None, Ended::Stopped) => ServiceState::Stopped,
                (None, Ended::Code(code)) => ended(format!(
                    "The model editor's service ended with code {code}."
                )),
                (None, Ended::Signal(signal)) => ended(format!(
                    "The model editor's service was ended by signal {signal}, which Studio did not \
                     send."
                )),
            };
        }
        if !shared.wait(listens_by) && listens_by.take().is_some() {
            given_up = Some(format!(
                "The model editor's service did not say within {} s where it listens, so Studio \
                 stopped it.",
                within.as_secs_f64()
            ));
            process.stop();
        }
    }
}

/// The address the `line` of a service names, if it is the one that says where it listens: the last
/// in it, as the folder before it may be called anything.
fn address_in(line: &str) -> Option<Url> {
    let line = line.strip_prefix(LISTENS)?;
    let address = &line[line.rfind("http://")?..];
    let address = Url::parse(address.split_whitespace().next()?).ok()?;
    // (the host and the port, and nothing else it may hold)
    Url::parse(&address.origin().ascii_serialization()).ok()
}

/// Ask the service at `address` for its compositions: what it is.
fn probe(address: Url) -> ServiceState {
    let call = br#"{"jsonrpc": "2.0", "id": 1, "method": "composition.list", "params": {}}"#;
    let answer = HttpUpstream::within(address.clone(), START_LIMIT).post(call);
    let Ok((status, body)) = answer else {
        return ended(format!("No service answers at {address}."));
    };
    let answer: Value = serde_json::from_slice(&body).unwrap_or_default();
    if status == 200 && answer["result"].is_array() {
        return ServiceState::Listening(address);
    }
    ended(match answer["error"]["message"].as_str() {
        Some(message) => format!(
            "The service at {address} refuses: {}",
            cut_at(&plain(message), MOST_SAID)
        ),
        None => format!("What answers at {address} is not the model editor's service."),
    })
}

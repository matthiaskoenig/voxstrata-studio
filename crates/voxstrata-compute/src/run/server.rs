//! Studies run on a `voxstrata serve` server.
//!
//! The server runs the file it has: it is told the path of the study in the directory it serves,
//! the folder of the result there and the options of its simulator, and nothing else of the study.
//! The token goes to the server it was given for alone ([`ServeClient`]).
//!
//! The run is one of the server's: it goes on there when its runner is dropped, and only
//! [`Runner::stop`] ends it. What is told of it comes from the server's events. A server that is
//! lost is asked again by itself, and what happened meanwhile is told then.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use serde_json::Value;
use voxstrata_doc::builder::check::Engine;
use voxstrata_doc::command::At;

use super::{
    RunEnd, RunEvent, RunRequest, RunState, Runner, ServerOptions, StoreAt, TargetOptions,
    place_named,
};
use crate::said::Said;
use crate::serve::{
    self, EventStream, RunEngine, RunRecord, ServeClient, ServeError, ServeMessage, StoreEntry,
    StreamEvent, Url,
};

/// Called when there is something to [`Runner::take`].
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// What is said of a server that starts no runs.
pub const RUNS_NONE: &str =
    "it runs no studies. Start it with --max-runs 1 or more, or give another server";

/// The lines of its log that a server tells of a run (serve-1): what is before them is not known.
const TAIL: usize = 20;

impl ServerOptions {
    /// What the server is asked: all that it is told of the run.
    pub fn request(&self) -> serve::RunRequest {
        serve::RunRequest {
            study: self.study.trim().to_owned(),
            out: self.out.trim().to_owned(),
            engine: self.engine.map(|engine| match engine {
                Engine::Voxel => RunEngine::Voxel,
                Engine::Fem => RunEngine::Fem,
            }),
            voxel_um: self.voxel_um,
            threads: self.threads,
        }
    }

    /// The server at the address; none where it is no address of one.
    fn server(&self) -> Option<Url> {
        let url = Url::parse(self.address.trim()).ok()?;
        matches!(url.scheme(), "http" | "https").then_some(url)
    }
}

/// Whether `path` can be one in the directory a server serves.
fn is_inside(path: &str) -> bool {
    let is_rooted = path.starts_with('/') || path.as_bytes().get(1) == Some(&b':');
    !is_rooted && !path.contains('\\') && path.split('/').all(|part| part != "..")
}

/// Why no server runs a study with `options`, in a sentence that says what to do; none where that
/// is for the server to say.
pub fn refusal(options: &ServerOptions) -> Option<String> {
    let (study, out) = (options.study.trim(), options.out.trim());
    let why = if options.address.trim().is_empty() {
        "Give the address of the server."
    } else if options.server().is_none() {
        "The address is not one of a server: that starts with http:// or https://."
    } else if study.is_empty() {
        "Name the study's file on the server: its path in the served directory."
    } else if !is_inside(study) {
        "The study's path is one in the served directory: without a / at its start, a \\ or a .."
    } else if out.is_empty() {
        "Name the folder of the result: a path in the served directory."
    } else if !is_inside(out) {
        "The output's path is one in the served directory: without a / at its start, a \\ or a .."
    } else if options
        .voxel_um
        .is_some_and(|um| !(um.is_finite() && um > 0.0))
    {
        "The voxel edge is a length in \u{b5}m, more than 0."
    } else if options.voxel_um.is_some() && options.engine != Some(Engine::Voxel) {
        "A voxel edge goes with the engine Voxels: choose that, or leave the edge out."
    } else if options.threads == Some(0) {
        "The threads are a whole number, at least 1."
    } else {
        return None;
    };
    Some(why.to_owned())
}

/// `text` as a sentence: with a full stop where it has no end.
fn sentence(text: &str) -> String {
    let text = text.trim();
    match text.ends_with(['.', '!', '?']) {
        true => text.to_owned(),
        false => format!("{text}."),
    }
}

/// What `error` says of the server called `server`, in sentences.
pub fn said_of(server: &str, error: &ServeError) -> String {
    match error {
        ServeError::NoServer => format!("What answers at {server} is not voxstrata serve."),
        ServeError::Unreachable(why) => format!("No answer from {server}. {}", sentence(why)),
        ServeError::Unauthorized => format!("The server at {server} asks for its token."),
        ServeError::Refused { message, .. } => {
            format!("The server refused: {}", sentence(message))
        }
        ServeError::Network(why) => {
            format!(
                "The server at {server} could not be asked: {}",
                sentence(why)
            )
        }
    }
}

/// The server at `url` in words: its host and its port.
pub fn host_port(url: &Url) -> String {
    match (url.host_str(), url.port_or_known_default()) {
        (Some(host), Some(port)) => format!("{host}:{port}"),
        (Some(host), None) => host.to_owned(),
        _ => url.to_string(),
    }
}

/// Runs studies on a server. Dropped, it lets go of its run, which goes on there.
pub struct ServerRunner {
    wake: Wake,
    events: Vec<RunEvent>,
    going: Option<Going>,
}

impl ServerRunner {
    /// One that calls `wake` when there is something to take.
    pub fn new(wake: Wake) -> ServerRunner {
        ServerRunner {
            wake,
            events: Vec::new(),
            going: None,
        }
    }
}

impl Runner for ServerRunner {
    fn start(&mut self, request: RunRequest) {
        if self.going.is_some() {
            let word = "A run is going on the server already: this one is not started.";
            self.events.push(RunEvent::Log(word.to_owned()));
            return (self.wake)();
        }
        self.events.push(RunEvent::State(RunState::Starting));
        match Going::start(request, &self.wake) {
            Ok(going) => self.going = Some(going),
            Err(why) => {
                self.events.push(RunEvent::Ended(failed(why)));
                (self.wake)();
            }
        }
    }

    fn stop(&mut self) {
        if let Some(going) = self.going.as_mut().filter(|going| !going.is_stopping) {
            going.is_stopping = true;
            self.events.push(RunEvent::State(RunState::Stopping));
            going.ask_stop(&self.wake);
            (self.wake)();
        }
    }

    fn take(&mut self) -> Vec<RunEvent> {
        let mut events = std::mem::take(&mut self.events);
        if let Some(going) = &mut self.going
            && let Some(end) = going.follow(&self.wake, &mut events)
        {
            events.push(RunEvent::Ended(end));
            self.going = None;
        }
        events
    }
}

/// An answer of the server about a run, once it is there.
type Answer = Receiver<Result<RunRecord, ServeError>>;

/// Wakes who waits as it is dropped.
struct Wakes(Wake);

impl Drop for Wakes {
    fn drop(&mut self) {
        (self.0)();
    }
}

/// Runs `ask` off the window's thread. The answer is there, or it is known that none comes, before
/// `wake` is called.
#[cfg(not(target_arch = "wasm32"))]
fn ask(
    wake: &Wake,
    ask: impl Future<Output = Result<RunRecord, ServeError>> + Send + 'static,
) -> Answer {
    let (sender, answer) = channel();
    let wakes = Wakes(wake.clone());
    std::thread::spawn(move || {
        let _wakes = wakes;
        let sender = sender;
        let _ = sender.send(pollster::block_on(ask));
    });
    answer
}

/// Runs `ask` beside the page's other tasks, and calls `wake` once the answer is there.
#[cfg(target_arch = "wasm32")]
fn ask(wake: &Wake, ask: impl Future<Output = Result<RunRecord, ServeError>> + 'static) -> Answer {
    let (sender, answer) = channel();
    let wakes = Wakes(wake.clone());
    wasm_bindgen_futures::spawn_local(async move {
        let _wakes = wakes;
        let sender = sender;
        let _ = sender.send(ask.await);
    });
    answer
}

/// Starts the run `asks` on the server of `client`, once that said that it is one that runs studies.
async fn started(client: &ServeClient, asks: serve::RunRequest) -> Result<RunRecord, ServeError> {
    if !client.info().await?.runs {
        return Err(ServeError::Refused {
            status: 404,
            message: RUNS_NONE.to_owned(),
        });
    }
    client.start(asks).await
}

/// Takes the answer of `asked`, if it is there.
fn answered(asked: &mut Option<Answer>) -> Option<Result<RunRecord, ServeError>> {
    let answer = match asked.as_ref()?.try_recv() {
        Ok(answer) => answer,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => {
            Err(ServeError::Network("Studio failed while it asked".into()))
        }
    };
    *asked = None;
    Some(answer)
}

fn failed(message: String) -> RunEnd {
    RunEnd::Failed { message, at: None }
}

/// A run that goes.
struct Going {
    client: ServeClient,
    /// The server in words.
    server: String,
    /// The study and its scene as they are here, to find the place a failure names.
    study: Value,
    scene: Value,
    start: Option<Answer>,
    stop: Option<Answer>,
    is_stopping: bool,
    /// The run as the server told it last, once it took it.
    run: Option<RunRecord>,
    events: Option<EventStream>,
    /// The stores it lists, by their path.
    stores: HashMap<String, StoreEntry>,
    /// Whether its events dropped, and did not come again yet.
    is_lost: bool,
    /// Whether it was told that the run is running, and where its store is.
    told_running: bool,
    told_store: bool,
    said: Said,
}

impl Going {
    fn start(request: RunRequest, wake: &Wake) -> Result<Going, String> {
        let TargetOptions::Server(options) = request.options else {
            return Err("The run is not one for a server.".to_owned());
        };
        if let Some(why) = refusal(&options) {
            return Err(why);
        }
        let asks = options.request();
        let url = options
            .server()
            .ok_or("The address is not one of a server.")?;
        let client = ServeClient::new(url, options.token);
        let start = {
            let client = client.clone();
            ask(wake, async move { started(&client, asks).await })
        };
        Ok(Going {
            server: host_port(client.base()),
            client,
            study: request.study,
            scene: request.scene,
            start: Some(start),
            stop: None,
            is_stopping: false,
            run: None,
            events: None,
            stores: HashMap::new(),
            is_lost: false,
            told_running: false,
            told_store: false,
            said: Said::default(),
        })
    }

    /// Asks the server to stop the run, once it has it.
    fn ask_stop(&mut self, wake: &Wake) {
        if let Some(run) = &self.run {
            let (client, id) = (self.client.clone(), run.id.clone());
            self.stop = Some(ask(wake, async move { client.stop(&id).await }));
        }
    }

    /// Takes what the server said into `events`; how the run ended, once it did.
    fn follow(&mut self, wake: &Wake, events: &mut Vec<RunEvent>) -> Option<RunEnd> {
        match answered(&mut self.start) {
            Some(Ok(run)) => {
                events.push(RunEvent::Log(format!(
                    "The server at {} runs it as {}. It goes on there when Studio closes.",
                    self.server, run.id
                )));
                let wakes = wake.clone();
                self.events = Some(self.client.events(move || wakes()));
                let end = self.hear(run, false, events);
                if end.is_some() {
                    return end;
                }
                if self.is_stopping {
                    self.ask_stop(wake);
                }
            }
            Some(Err(why)) => return Some(failed(said_of(&self.server, &why))),
            None => {}
        }
        match answered(&mut self.stop) {
            Some(Ok(run)) => {
                let end = self.hear(run, false, events);
                if end.is_some() {
                    return end;
                }
            }
            Some(Err(why)) => {
                if let Some(end) = self.not_stopped(&why, events) {
                    return Some(end);
                }
            }
            None => {}
        }
        let came = self.events.as_ref().map(EventStream::take);
        for event in came.into_iter().flatten() {
            let end = self.happened(event, events);
            if end.is_some() {
                return end;
            }
        }
        self.tell_store(events);
        None
    }

    /// The server did not stop the run, as `why` says; whether it is let go of for that.
    fn not_stopped(&mut self, why: &ServeError, events: &mut Vec<RunEvent>) -> Option<RunEnd> {
        match why {
            // (it ended meanwhile, which is told by itself)
            ServeError::Refused { status: 409, .. } => return None,
            ServeError::Refused { status: 404, .. } => return Some(self.unknown()),
            _ => {}
        }
        let why = said_of(&self.server, why);
        if self.is_lost {
            // (nothing else would free the window of a server that is gone)
            return Some(failed(format!(
                "The run was not stopped, and may still run on the server. {why}"
            )));
        }
        self.is_stopping = false;
        let state = match self.told_running {
            true => RunState::Running,
            false => RunState::Starting,
        };
        events.push(RunEvent::Log(format!("The run was not stopped. {why}")));
        events.push(RunEvent::State(state));
        None
    }

    fn unknown(&self) -> RunEnd {
        failed(format!(
            "The server at {} does not know the run any more.",
            self.server
        ))
    }

    /// Takes an event of the server; how the run ended, if it did.
    fn happened(&mut self, event: StreamEvent, events: &mut Vec<RunEvent>) -> Option<RunEnd> {
        match event {
            StreamEvent::Open { stores, runs } => {
                if std::mem::take(&mut self.is_lost) {
                    events.push(RunEvent::Log("The server answers again.".to_owned()));
                }
                let by_path = |store: StoreEntry| (store.path.clone(), store);
                self.stores = stores.into_iter().map(by_path).collect();
                let id = self.run.as_ref().map(|run| run.id.clone());
                match runs.into_iter().find(|run| Some(&run.id) == id.as_ref()) {
                    Some(run) => self.hear(run, false, events),
                    None => Some(self.unknown()),
                }
            }
            StreamEvent::Message(ServeMessage::Store(store)) => {
                self.stores.insert(store.path.clone(), store);
                None
            }
            StreamEvent::Message(ServeMessage::Run(run))
                if self.run.as_ref().is_some_and(|of| of.id == run.id) =>
            {
                self.hear(run, true, events)
            }
            StreamEvent::Message(_) => None,
            StreamEvent::Dropped { error, retry_in } => {
                let why = said_of(&self.server, &error);
                if retry_in.is_none() {
                    return Some(failed(format!("{why} The run may still run there.")));
                }
                if !std::mem::replace(&mut self.is_lost, true) {
                    let word = format!("The server was lost, and is asked again. {why}");
                    events.push(RunEvent::Log(word));
                }
                None
            }
        }
    }

    /// Takes what the server says of the run; how it ended, if it did.
    ///
    /// `is_event`: it is one of the server's events, which tell of a store before they tell of its
    /// run. An answer does not: where the store of a run that ended is not known yet, the events
    /// tell both once more.
    fn hear(
        &mut self,
        run: RunRecord,
        is_event: bool,
        events: &mut Vec<RunEvent>,
    ) -> Option<RunEnd> {
        let before = self.run.as_ref().map_or(&[][..], |run| &run.log_tail);
        let (new, has_gap) = new_lines(before, &run.log_tail);
        if has_gap {
            events.push(RunEvent::Log("\u{2026}".to_owned()));
        }
        for line in new {
            self.said.hear(line);
            events.push(RunEvent::Log(line.clone()));
        }
        let run = self.run.insert(run);
        let is_over = match run.state {
            serve::RunState::Starting => return None,
            serve::RunState::Running => false,
            _ => true,
        };
        if !self.told_running && !is_over {
            self.told_running = true;
            if !self.is_stopping {
                events.push(RunEvent::State(RunState::Running));
            }
        }
        if !is_over {
            return None;
        }
        let is_known = |store: &String| self.stores.contains_key(store);
        if !is_event && !run.store.as_ref().is_none_or(is_known) {
            return None;
        }
        self.tell_store(events);
        self.end()
    }

    /// How the run ended.
    fn end(&self) -> Option<RunEnd> {
        let run = self.run.as_ref()?;
        Some(match run.state {
            serve::RunState::Starting | serve::RunState::Running => return None,
            serve::RunState::Done => RunEnd::Done {
                seconds: took(run).unwrap_or(0.0),
            },
            serve::RunState::Stopped => RunEnd::Stopped,
            serve::RunState::Failed => {
                let how = match run.exit {
                    Some(code) => format!("The simulator failed with code {code}."),
                    None => "The simulator ended before it was done.".to_owned(),
                };
                let error = self.said.error.as_deref();
                RunEnd::Failed {
                    message: self.said.why(&how),
                    at: error.and_then(|error| named(error, &self.study, &self.scene)),
                }
            }
        })
    }

    /// Tells where the store of the run is, once the server lists it.
    fn tell_store(&mut self, events: &mut Vec<RunEvent>) {
        let store = self.run.as_ref().and_then(|run| run.store.as_ref());
        let store = store.and_then(|store| self.stores.get(store));
        if let Some(store) = store.filter(|_| !self.told_store) {
            let url = self.client.store_url(store);
            events.push(RunEvent::Store(StoreAt::Url(url)));
            self.told_store = true;
        }
    }
}

/// The lines of `now`, the end of a log, that were not in `before`, its end earlier; and whether
/// there may be some between the two.
fn new_lines<'a>(before: &[String], now: &'a [String]) -> (&'a [String], bool) {
    let most = before.len().min(now.len());
    let same = |n: &usize| before[before.len() - n..] == now[..*n];
    let known = (0..=most).rev().find(same).unwrap_or(0);
    (&now[known..], known == 0 && now.len() >= TAIL)
}

/// The place of the study that `message`, an error of the simulator on the server, names; none
/// where it names none. The paths of its files are left out: a folder may be called `cells`.
fn named(message: &str, study: &Value, scene: &Value) -> Option<At> {
    let message = message.strip_prefix("result store: ").unwrap_or(message);
    let is_path = |word: &&str| word.trim_start_matches(['\'', '"', '(']).starts_with('/');
    let words: Vec<&str> = message.split(' ').filter(|word| !is_path(word)).collect();
    place_named(&words.join(" "), study, scene)
}

/// How long `run` took, s, by the clock of its server; none where it does not say.
fn took(run: &RunRecord) -> Option<f64> {
    let [first, .., last] = &run.states[..] else {
        return None;
    };
    let seconds = seconds_of(&last.at)? - seconds_of(&first.at)?;
    Some(seconds.max(0) as f64)
}

/// The seconds from the first day of the year 0 to `at`, a time as serve-1 writes it
/// (`2026-12-25T10:00:00Z`).
fn seconds_of(at: &str) -> Option<i64> {
    let (day, time) = at.strip_suffix('Z')?.split_once('T')?;
    let numbers = |text: &str, by: char| -> Option<[i64; 3]> {
        let numbers: Result<Vec<i64>, _> = text.split(by).map(str::parse).collect();
        numbers.ok()?.try_into().ok()
    };
    let [year, month, day] = numbers(day, '-')?;
    let [hours, minutes, seconds] = numbers(time.split('.').next()?, ':')?;
    // (the year begins in March: the day that is not in every year is its last)
    let year = if month < 3 { year - 1 } else { year };
    let month = (month + 9) % 12;
    let days = 365 * year + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day;
    Some(((days * 24 + hours) * 60 + minutes) * 60 + seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_told_across_the_ends_of_months_and_years() {
        let between = |a, b| seconds_of(b).unwrap() - seconds_of(a).unwrap();
        let day = 24 * 3600;
        assert_eq!(between("2026-12-31T23:59:59Z", "2027-01-01T00:00:01Z"), 2);
        assert_eq!(
            between("2028-02-28T10:00:00Z", "2028-03-01T10:00:00Z"),
            2 * day
        );
        assert_eq!(
            between("2027-02-28T10:00:00Z", "2027-03-01T10:00:00.5Z"),
            day
        );
        assert_eq!(
            between("2026-01-01T00:00:00Z", "2027-01-01T00:00:00Z"),
            365 * day
        );
        for wrong in ["", "2026-01-01", "2026-01-01T00:00Z", "a-b-cTd:e:fZ"] {
            assert_eq!(seconds_of(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_end_of_a_log_goes_on_where_it_was() {
        let lines = |all: std::ops::Range<usize>| all.map(|i| i.to_string()).collect::<Vec<_>>();
        assert_eq!(new_lines(&[], &lines(0..3)), (&lines(0..3)[..], false));
        assert_eq!(
            new_lines(&lines(0..3), &lines(0..5)),
            (&lines(3..5)[..], false)
        );
        assert_eq!(
            new_lines(&lines(0..20), &lines(4..24)),
            (&lines(20..24)[..], false)
        );
        assert_eq!(
            new_lines(&lines(0..20), &lines(30..50)),
            (&lines(30..50)[..], true)
        );
        assert_eq!(new_lines(&lines(0..3), &lines(0..3)), (&[][..], false));
    }
}

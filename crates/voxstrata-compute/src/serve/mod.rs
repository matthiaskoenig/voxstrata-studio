//! The client of `voxstrata serve` (the contract `serve-1`, [`contracts::serve`]): what a server
//! is, its stores and runs, starting and stopping runs, and its events (`/api/events`) as they
//! come, connecting again after a drop (after 1, 2, 4, 8 and then every 10 s). Natively over
//! ureq, a thread per event stream; in the browser over `fetch`, the events read from its
//! streamed body (an `EventSource` cannot send the bearer token).

#[cfg(not(target_arch = "wasm32"))]
mod native;
mod sse;
#[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
pub mod testing;
#[cfg(target_arch = "wasm32")]
mod web;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

pub use contracts::serve::{
    RunEngine, RunRecord, RunRequest, RunState, SERVE_FORMAT, ServeInfo, ServeMessage, StoreEntry,
    StoreState,
};
pub use sse::SseParser;
pub use url::Url;
pub use voxstrata_data::Credential;

#[cfg(not(target_arch = "wasm32"))]
use native as transport;
#[cfg(target_arch = "wasm32")]
use web as transport;

/// Whether only this machine reaches `address`.
pub fn is_loopback(address: &Url) -> bool {
    match address.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name == "localhost",
        None => false,
    }
}

/// Why a request to a server failed.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ServeError {
    /// What answers at the address is not `voxstrata serve`.
    #[error("what answers at this address is not voxstrata serve")]
    NoServer,
    /// Nothing answers at the address, or a browser does not let the page read what does: why,
    /// as far as it is known.
    #[error("{0}")]
    Unreachable(String),
    /// The server needs its token (none given, or another).
    #[error("the server needs its token")]
    Unauthorized,
    /// The server refused the request.
    #[error("{message}")]
    Refused {
        /// The HTTP status.
        status: u16,
        /// The server's words.
        message: String,
    },
    /// The request or its answer was lost on the way.
    #[error("{0}")]
    Network(String),
}

/// What is said of a server that answers with a redirect.
const SENT_ON: &str = "it sends the reader on to another address (a redirect), and Studio follows \
     none, so that the token and the run reach no other server. Give the address it is at now";

/// What is said of an answer whose connection ended before all of it was read.
const BROKE_OFF: &str = "the connection broke off";

/// What an event stream brings.
#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    /// The stream (re)connected: the stores and runs of the server, asked for just before (what
    /// serve-1 sends of them at the connection has no end to wait for). Each comes again as a
    /// message, then their changes.
    Open {
        /// The stores listed.
        stores: Vec<StoreEntry>,
        /// The runs listed.
        runs: Vec<RunRecord>,
    },
    /// A message of the server.
    Message(ServeMessage),
    /// The stream dropped; it connects again after `retry_in`, none: not again (the token is
    /// wrong).
    Dropped {
        /// Why.
        error: ServeError,
        /// When it tries again.
        retry_in: Option<Duration>,
    },
}

/// The waits before connecting again after the 1st, 2nd, ... drop in a row (then the last).
pub const BACKOFF_S: [u64; 5] = [1, 2, 4, 8, 10];

/// The wait after the `n`-th drop in a row (from 0).
pub fn backoff(n: usize) -> Duration {
    Duration::from_secs(BACKOFF_S[n.min(BACKOFF_S.len() - 1)])
}

/// The events of a server, read on their own (a thread natively, a task in the browser) until
/// this is dropped.
pub struct EventStream {
    events: Receiver<StreamEvent>,
    stop: Arc<AtomicBool>,
}

impl EventStream {
    /// The events come since the last call.
    pub fn take(&self) -> Vec<StreamEvent> {
        self.events.try_iter().collect()
    }

    /// The next event, waiting at most `wait` (native).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn next_within(&self, wait: Duration) -> Option<StreamEvent> {
        self.events.recv_timeout(wait).ok()
    }
}

impl Drop for EventStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Where the reading of a stream sends its events, waking the reader.
#[derive(Clone)]
pub(crate) struct Sink {
    sender: Sender<StreamEvent>,
    wake: Arc<dyn Fn() + Send + Sync>,
    stop: Arc<AtomicBool>,
}

impl Sink {
    /// Send `event`; false when the stream was dropped.
    pub(crate) fn send(&self, event: StreamEvent) -> bool {
        if self.stopped() || self.sender.send(event).is_err() {
            return false;
        }
        (self.wake)();
        true
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// The data of an event: its message, or none where it reads as none.
    pub(crate) fn data(&self, data: &str) -> bool {
        match serde_json::from_str::<ServeMessage>(data) {
            Ok(message) => self.send(StreamEvent::Message(message)),
            Err(_) => !self.stopped(),
        }
    }
}

/// A client of the server at a base URL.
#[derive(Debug, Clone)]
pub struct ServeClient {
    base: Url,
    credential: Option<Credential>,
}

/// The message of an error answer: the server's own words where it gave them.
fn refusal(status: u16, body: &str) -> ServeError {
    if status == 401 {
        return ServeError::Unauthorized;
    }
    let message = match serde_json::from_str::<ServeMessage>(body) {
        Ok(ServeMessage::Error { message }) => message,
        _ => format!("the server answered {status}"),
    };
    ServeError::Refused { status, message }
}

/// The store the address `href` below a server's root serves (`g/<generation>/stores/<store>`, or
/// `stores/<store>`), without its generation.
pub fn store_below(href: &str) -> Option<&str> {
    let href = href.trim_matches('/');
    let store = match href.strip_prefix("g/") {
        Some(rest) => rest.split_once('/')?.1.strip_prefix("stores/")?,
        None => href.strip_prefix("stores/")?,
    };
    (!store.is_empty()).then_some(store)
}

impl ServeClient {
    /// The client of the server at `base` (its root, where `/api` is), asked with `credential`
    /// where that was given for this server (one given for another is not kept).
    pub fn new(mut base: Url, credential: Option<Credential>) -> ServeClient {
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        base.set_query(None);
        base.set_fragment(None);
        let credential = credential.filter(|c| c.covers(base.as_str()));
        ServeClient { base, credential }
    }

    /// The client of the server at `base`, asked with `token`: a token typed for this server,
    /// or one its own address held.
    pub fn with_token(base: Url, token: &str) -> ServeClient {
        let client = ServeClient::new(base, None);
        let credential = Credential::new(client.base.as_str(), token);
        ServeClient {
            credential,
            ..client
        }
    }

    /// The server's root.
    pub fn base(&self) -> &Url {
        &self.base
    }

    /// The token the server is asked with, and that it is this server's.
    pub fn credential(&self) -> Option<&Credential> {
        self.credential.as_ref()
    }

    /// The URL of `path` below the root (`api/stores`).
    fn url(&self, path: &str) -> String {
        self.base
            .join(path)
            .map_or_else(|_| format!("{}{path}", self.base), String::from)
    }

    /// The URL of the files of a store.
    pub fn store_url(&self, store: &StoreEntry) -> String {
        self.url(store.href.trim_start_matches('/'))
            .trim_end_matches('/')
            .to_owned()
    }

    /// The status and text answered to `method` on `path` (with `body`).
    async fn ask(
        &self,
        method: &str,
        path: &str,
        body: Option<String>,
    ) -> Result<(u16, String), ServeError> {
        transport::request(method, &self.url(path), self.credential.as_ref(), body).await
    }

    /// The message answered to `method` on `path` (with `body`), or why there is none.
    async fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<String>,
    ) -> Result<ServeMessage, ServeError> {
        let (status, text) = self.ask(method, path, body).await?;
        if !(200..300).contains(&status) {
            return Err(refusal(status, &text));
        }
        serde_json::from_str(&text).map_err(|_| ServeError::NoServer)
    }

    /// What the server is; [`ServeError::NoServer`] where what answers is none (another format
    /// of its API too): a page, a bucket, a host without such a file.
    pub async fn info(&self) -> Result<ServeInfo, ServeError> {
        let (status, text) = self.ask("GET", "api", None).await?;
        match serde_json::from_str::<ServeMessage>(&text) {
            Ok(ServeMessage::Info(info)) if info.format == SERVE_FORMAT => Ok(info),
            // the server's own refusal, in its words
            Ok(ServeMessage::Error { .. }) if status != 404 => Err(refusal(status, &text)),
            _ if status == 401 || status >= 500 => Err(refusal(status, &text)),
            _ => Err(ServeError::NoServer),
        }
    }

    /// The store at `url` of this server, whatever its generation (none: `url` is no address of
    /// a store of this server).
    pub fn store_of<'a>(&self, url: &'a str) -> Option<&'a str> {
        let url = url.split(['?', '#']).next()?;
        store_below(url.strip_prefix(self.base.as_str())?)
    }

    /// The address now of the store at `url`, which its server served there
    /// (`g/<generation>/stores/<store>`, or `stores/<store>`): its current generation's, where
    /// the server still lists it (none: it does not, or `url` is of no such address).
    pub async fn current_url(&self, url: &str) -> Result<Option<String>, ServeError> {
        let Some(wanted) = self.store_of(url) else {
            return Ok(None);
        };
        let stores = self.stores().await?;
        Ok(stores
            .iter()
            .find(|s| store_below(&s.href) == Some(wanted))
            .map(|s| self.store_url(s)))
    }

    /// The stores found below the served directory.
    pub async fn stores(&self) -> Result<Vec<StoreEntry>, ServeError> {
        match self.call("GET", "api/stores", None).await? {
            ServeMessage::Stores { stores } => Ok(stores),
            _ => Err(ServeError::NoServer),
        }
    }

    /// The runs started through the server.
    pub async fn runs(&self) -> Result<Vec<RunRecord>, ServeError> {
        match self.call("GET", "api/runs", None).await? {
            ServeMessage::Runs { runs } => Ok(runs),
            _ => Err(ServeError::NoServer),
        }
    }

    /// The stores and runs an event stream opens with, asked for before it is: what changes
    /// after them is among its events, so none of these is older than what they say.
    async fn opening(&self) -> Result<StreamEvent, ServeError> {
        Ok(StreamEvent::Open {
            stores: self.stores().await?,
            runs: self.runs().await?,
        })
    }

    /// Start a run.
    pub async fn start(&self, request: RunRequest) -> Result<RunRecord, ServeError> {
        let body = serde_json::to_string(&ServeMessage::RunRequest(request))
            .map_err(|e| ServeError::Network(e.to_string()))?;
        match self.call("POST", "api/runs", Some(body)).await? {
            ServeMessage::Run(run) => Ok(run),
            _ => Err(ServeError::NoServer),
        }
    }

    /// Stop the run `id`.
    pub async fn stop(&self, id: &str) -> Result<RunRecord, ServeError> {
        match self.call("DELETE", &format!("api/runs/{id}"), None).await? {
            ServeMessage::Run(run) => Ok(run),
            _ => Err(ServeError::NoServer),
        }
    }

    /// The server's events from now on, `wake` called with each (to repaint a window).
    pub fn events(&self, wake: impl Fn() + Send + Sync + 'static) -> EventStream {
        let (sender, events) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let sink = Sink {
            sender,
            wake: Arc::new(wake),
            stop: stop.clone(),
        };
        transport::follow(self.clone(), sink);
        EventStream { events, stop }
    }
}

/// How a connection of an event stream ended: on its own or with an error, after it opened or
/// not.
pub(crate) struct Ended {
    pub(crate) opened: bool,
    pub(crate) error: ServeError,
}

/// What to do after a stream ended: the wait before connecting again (none: stop), and the
/// drops in a row so far.
pub(crate) fn after(ended: &Ended, drops: &mut usize) -> Option<Duration> {
    if ended.opened {
        *drops = 0;
    }
    if ended.error == ServeError::Unauthorized {
        return None;
    }
    let wait = backoff(*drops);
    *drops += 1;
    Some(wait)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_root_ends_with_a_slash_and_store_urls_join_it() {
        let c = ServeClient::new(
            Url::parse("http://127.0.0.1:8000?x=1#token=a").unwrap(),
            None,
        );
        assert_eq!(c.base().as_str(), "http://127.0.0.1:8000/");
        assert_eq!(c.url("api/events"), "http://127.0.0.1:8000/api/events");
        let c = ServeClient::new(Url::parse("http://h/sub").unwrap(), None);
        assert_eq!(c.url("api"), "http://h/sub/api");
    }

    #[test]
    fn the_waits_grow_to_ten_seconds_and_start_again_after_a_connection() {
        let mut drops = 0;
        let lost = |opened| Ended {
            opened,
            error: ServeError::Network("lost".into()),
        };
        let waits: Vec<u64> = (0..6)
            .map(|_| after(&lost(false), &mut drops).unwrap().as_secs())
            .collect();
        assert_eq!(waits, [1, 2, 4, 8, 10, 10]);
        assert_eq!(after(&lost(true), &mut drops).unwrap().as_secs(), 1);
        let refused = Ended {
            opened: false,
            error: ServeError::Unauthorized,
        };
        assert_eq!(after(&refused, &mut drops), None);
    }
}

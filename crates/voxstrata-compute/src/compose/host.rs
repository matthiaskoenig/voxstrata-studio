//! The host of the model editor: it serves the editor's page to the user's browser and hands its
//! calls to the core ([`Core`]). It is a small HTTP server of Studio on the loopback.
//!
//! Every program and every web page on this machine can reach it, so it trusts no request:
//! - A browser gets in by an address of [`Host::address`], which holds a ticket that opens once and
//!   within [`TICKET_LIFE`]. It gives the browser the secret of this host in a cookie, without
//!   which nothing else is answered.
//! - A request names this host and no other (a name that another server lets point here does not
//!   do), and comes from no other page.
//! - What a request may hold and how long it may take has a limit, so that nobody can use up what
//!   Studio needs.
//!
//! Neither the secret nor a ticket is written or shown anywhere.

use std::convert::Infallible;
use std::fmt;
use std::hint::black_box;
use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes, HttpBody};
use axum::extract::{DefaultBodyLimit, FromRequest, Request, State};
use axum::http::header::{
    ALLOW, CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, COOKIE, HOST, HeaderName,
    LOCATION, ORIGIN, REFERRER_POLICY, SET_COOKIE, X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::Response;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::{Builder, Runtime};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::rpc::{BODY_LIMIT, Core};
use super::upstream::{self, CALL_TIMEOUT};

/// How long a ticket opens the host.
pub const TICKET_LIFE: Duration = Duration::from_secs(60);

/// How many requests are passed to the core at once, each on a thread of its own and with a body in
/// memory; one more is refused. (A browser sends six at once to a host.)
pub const CALLS: usize = 16;

/// How many connections are held at once; one more waits. Each carries one request.
pub const CONNECTIONS: usize = 64;

/// How long the head of a request may take from its connection on.
pub const HEAD_TIME: Duration = Duration::from_secs(10);

/// How large the head of a request may be, bytes. (Cookies of other servers at 127.0.0.1 come too.)
const HEAD_LIMIT: usize = 64 << 10;

/// How long the body of a request may take.
const BODY_TIME: Duration = Duration::from_secs(30);

/// How long a connection may take in all: its request, the longest call, and a minute for the
/// answer.
const CONNECTION_TIME: Duration = Duration::from_secs(100 + CALL_TIMEOUT.as_secs());

/// How long is read on what still comes after an answer, so that the answer arrives: a connection
/// closed over data nobody read is reset, and what was sent on it may be lost.
const LINGER: Duration = Duration::from_secs(2);

/// How long the host rests where the system gives it no connection (too many files are open).
const REST: Duration = Duration::from_millis(100);

/// What the path of an address begins with, before its ticket.
const OPEN: &str = "/open/";

/// What tells the time. (The tests have their own.)
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// Why there is no host.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// It cannot listen, or has no thread.
    #[error("Studio cannot serve the model editor to the browser: {0}.")]
    Io(#[from] io::Error),
    /// The system gives no random numbers, without which nothing would be secret.
    #[error(
        "Studio cannot serve the model editor to the browser: there are no random numbers ({0})."
    )]
    Random(#[from] getrandom::Error),
}

/// The host, on a thread of its own. Dropping it ends it, with every connection, and returns at
/// once.
pub struct Host {
    shared: Arc<Shared>,
    /// Dropped, it ends the thread.
    _ends: oneshot::Sender<()>,
}

/// (Its secret and its tickets are not said.)
impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Host")
            .field("port", &self.port())
            .finish_non_exhaustive()
    }
}

struct Shared {
    core: Arc<Core>,
    clock: Clock,
    port: u16,
    secret: Token,
    tickets: Mutex<Vec<Ticket>>,
    calls: Arc<Semaphore>,
}

/// What an address opens, once.
struct Ticket {
    token: Token,
    made: Instant,
    /// The composition the editor is to open.
    path: Option<String>,
}

/// 32 random bytes, in hex.
struct Token(String);

impl Token {
    fn new() -> Result<Token, getrandom::Error> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes)?;
        Ok(Token(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    /// Whether it is `text`. It takes as long wherever the two differ, so that nobody can guess it
    /// one character after the other.
    fn is(&self, text: &[u8]) -> bool {
        let own = self.0.as_bytes();
        let differ = own.iter().zip(text).fold(0, |all, (a, b)| all | (a ^ b));
        own.len() == text.len() && black_box(differ) == 0
    }
}

impl Host {
    /// Start one before `core`, on a free port of 127.0.0.1. `clock` tells how old a ticket is.
    pub fn start(core: Arc<Core>, clock: Clock) -> Result<Host, HostError> {
        let secret = Token::new()?;
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared {
            core,
            clock,
            port: listener.local_addr()?.port(),
            secret,
            tickets: Mutex::default(),
            calls: Arc::new(Semaphore::new(CALLS)),
        });
        let runtime = Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(CALLS)
            .thread_name("model editor's call")
            .build()?;
        let listener = {
            let _within = runtime.enter();
            TcpListener::from_std(listener)?
        };
        let (ends, ended) = oneshot::channel();
        let of = shared.clone();
        std::thread::Builder::new()
            .name("model editor's host".to_owned())
            .spawn(move || serve(runtime, listener, of, ended))?;
        Ok(Host {
            shared,
            _ends: ends,
        })
    }

    /// The port it listens on.
    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// An address that opens the editor in a browser, with the composition `path` (below the
    /// service's root) if one is given. It works once and within [`TICKET_LIFE`]; each call makes
    /// another. Whoever has it can use the editor: it is to be shown and written nowhere.
    pub fn address(&self, path: Option<&str>) -> String {
        let now = (self.shared.clock)();
        // (without random numbers it opens a page that says to try again)
        let token = Token::new().ok();
        let shown = token.as_ref().map_or("", |token| &token.0);
        let address = format!("{}{OPEN}{shown}", self.shared.origin());
        let mut tickets = self.shared.tickets();
        tickets.retain(|ticket| ticket.lives(now));
        tickets.extend(token.map(|token| Ticket {
            token,
            made: now,
            path: path.map(str::to_owned),
        }));
        address
    }
}

impl Ticket {
    fn lives(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.made) < TICKET_LIFE
    }
}

impl Shared {
    fn tickets(&self) -> std::sync::MutexGuard<'_, Vec<Ticket>> {
        self.tickets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The host as a request names it.
    fn name(&self) -> String {
        format!("{}:{}", Ipv4Addr::LOCALHOST, self.port)
    }

    /// The origin of its pages.
    fn origin(&self) -> String {
        format!("http://{}", self.name())
    }

    /// The name of its cookie: cookies are kept by host, not by port, and there may be two of these.
    fn cookie(&self) -> String {
        format!("voxstrata-studio-{}", self.port)
    }

    /// Whether the cookies of a request hold the secret.
    fn admits(&self, headers: &HeaderMap) -> bool {
        let name = self.cookie();
        let cookies = headers.get_all(COOKIE).into_iter();
        cookies
            .flat_map(|all| all.as_bytes().split(|b| *b == b';'))
            .filter_map(|one| {
                let value = one.trim_ascii().strip_prefix(name.as_bytes())?;
                value.strip_prefix(b"=")
            })
            .any(|value| self.secret.is(value))
    }

    /// The answer to the ticket `asked`, which it uses up.
    fn open(&self, asked: &str) -> Response {
        let now = (self.clock)();
        let ticket = {
            let mut tickets = self.tickets();
            let at = tickets.iter().position(|t| t.token.is(asked.as_bytes()));
            at.map(|at| tickets.swap_remove(at))
        };
        let Some(ticket) = ticket.filter(|ticket| ticket.lives(now)) else {
            return closed();
        };
        let there = match &ticket.path {
            None => "/".to_owned(),
            // (whatever the path holds stays in the query, and that at this host)
            Some(path) => {
                let query = url::form_urlencoded::Serializer::new(String::new())
                    .append_pair("path", path)
                    .finish();
                format!("/?{query}")
            }
        };
        let cookie = format!(
            "{}={}; HttpOnly; SameSite=Strict; Path=/",
            self.cookie(),
            self.secret.0
        );
        let mut answer = Response::new(Body::empty());
        *answer.status_mut() = StatusCode::SEE_OTHER;
        for (name, value) in [(LOCATION, there), (SET_COOKIE, cookie)] {
            // (both are ASCII)
            if let Ok(mut value) = HeaderValue::from_str(&value) {
                value.set_sensitive(name == SET_COOKIE);
                answer.headers_mut().insert(name, value);
            }
        }
        answer
    }
}

/// Answers on `listener` until the host is dropped.
fn serve(
    runtime: Runtime,
    listener: TcpListener,
    shared: Arc<Shared>,
    ended: oneshot::Receiver<()>,
) {
    runtime.block_on(async {
        tokio::select! {
            _ = ended => {}
            () = accept(listener, shared) => {}
        }
    });
    // (every connection ends here; a call that waits for the service is not waited for)
    runtime.shutdown_background();
}

/// Takes the connections of `listener`, each on a task of its own.
async fn accept(listener: TcpListener, shared: Arc<Shared>) {
    let connections = Arc::new(Semaphore::new(CONNECTIONS));
    while let Ok(place) = connections.clone().acquire_owned().await {
        match listener.accept().await {
            Ok((stream, _)) => {
                let served = connection(stream, shared.clone());
                tokio::spawn(async move {
                    // (whatever it is that takes longer is given up)
                    let _ = timeout(CONNECTION_TIME, served).await;
                    drop(place);
                });
            }
            Err(_) => tokio::time::sleep(REST).await,
        }
    }
}

/// Answers the one request of a connection.
async fn connection(stream: TcpStream, shared: Arc<Shared>) {
    let call = Arc::new(OnceLock::new());
    let router = Router::new()
        .fallback(answer)
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(Connection { shared, call });
    let served = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEAD_TIME)
        .max_buf_size(HEAD_LIMIT)
        // (one kept open would hold a place for nothing)
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), TowerToHyperService::new(router))
        .without_shutdown()
        .await;
    let Ok(parts) = served else {
        return;
    };
    let mut stream = parts.io.into_inner();
    if stream.shutdown().await.is_err() {
        return;
    }
    let mut rest = [0; 8 << 10];
    let read_on = async { while matches!(stream.read(&mut rest).await, Ok(1..)) {} };
    let _ = timeout(LINGER, read_on).await;
}

/// What a request is answered with.
#[derive(Clone)]
struct Connection {
    shared: Arc<Shared>,
    /// The place of its call among those at once. It is held until the connection ends, as long as
    /// the answer is in memory.
    call: Arc<OnceLock<OwnedSemaphorePermit>>,
}

/// The answer to `request`, whoever sent it.
async fn answer(State(of): State<Connection>, request: Request) -> Result<Response, Infallible> {
    let mut answer = match admitted(&of.shared, &request) {
        Ok(Admitted::Ticket(ticket)) => of.shared.open(ticket),
        Ok(Admitted::File) => {
            // (with its query, as it came; the service knows no HEAD, and the server leaves out the
            // body of an answer to one)
            let path = request.uri().path_and_query();
            let path = path.map_or("/", |path| path.as_str()).to_owned();
            of.file(path).await
        }
        Ok(Admitted::Call) => of.call(request).await,
        Err(refused) => refused,
    };
    let headers = answer.headers_mut();
    for (name, value) in [
        (CACHE_CONTROL, "no-store"),
        (REFERRER_POLICY, "no-referrer"),
        (X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (CONTENT_SECURITY_POLICY, "frame-ancestors 'none'"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    Ok(answer)
}

/// What a request may ask for.
enum Admitted<'a> {
    /// An address of [`Host::address`], with this ticket.
    Ticket(&'a str),
    /// A file of the editor.
    File,
    /// A call.
    Call,
}

/// What `request` may ask for by its head, or the answer that refuses it.
fn admitted<'a>(shared: &Shared, request: &'a Request) -> Result<Admitted<'a>, Response> {
    let (uri, headers, method) = (request.uri(), request.headers(), request.method());
    let host = shared.name();
    let named = uri.authority().is_none_or(|named| named.as_str() == host);
    if !named || only(headers, &HOST) != Some(Some(host.as_bytes())) {
        let why = "This is not the server the request is for.";
        return Err(said(StatusCode::MISDIRECTED_REQUEST, why));
    }
    let origin = match only(headers, &ORIGIN) {
        Some(None) => false,
        Some(Some(origin)) if origin == shared.origin().as_bytes() => true,
        _ => {
            let why = "Only the model editor's own page may ask this.";
            return Err(said(StatusCode::FORBIDDEN, why));
        }
    };
    if let Some(ticket) = uri.path().strip_prefix(OPEN) {
        // (a ticket goes no further, in no way of asking)
        return match *method {
            Method::GET => Ok(Admitted::Ticket(ticket)),
            _ => Err(not_allowed("GET")),
        };
    }
    if !shared.admits(headers) {
        return Err(closed());
    }
    match *method {
        Method::GET | Method::HEAD if is_plain(uri) => Ok(Admitted::File),
        Method::POST if uri.path() == "/rpc" => {
            if !origin {
                let why = "A call says which page it comes from.";
                return Err(said(StatusCode::FORBIDDEN, why));
            }
            if !only(headers, &CONTENT_TYPE).flatten().is_some_and(is_json) {
                let why = "A call is application/json.";
                return Err(said(StatusCode::UNSUPPORTED_MEDIA_TYPE, why));
            }
            Ok(Admitted::Call)
        }
        Method::GET | Method::HEAD | Method::POST => {
            Err(said(StatusCode::NOT_FOUND, "There is nothing here."))
        }
        _ => Err(not_allowed("GET, HEAD, POST")),
    }
}

impl Connection {
    /// The file of the editor at `path`.
    async fn file(&self, path: String) -> Response {
        let Some(place) = self.place() else {
            return too_many();
        };
        let page = self.pass(place, move |core| core.page(upstream::Method::Get, &path));
        match page.await {
            Some(Ok(page)) => {
                let kind = page.content_type.as_deref();
                with(page.status, kind.unwrap_or(BYTES), page.body)
            }
            Some(Err(e)) => said(StatusCode::BAD_GATEWAY, &e.to_string()),
            None => failed(),
        }
    }

    /// The answer to the call that `request` holds.
    async fn call(&self, request: Request) -> Response {
        // (first, so that only so many bodies are in memory at once)
        let Some(place) = self.place() else {
            return too_many();
        };
        let too_large = || {
            let why = format!("The call is larger than {} MiB.", BODY_LIMIT >> 20);
            said(StatusCode::PAYLOAD_TOO_LARGE, &why)
        };
        if request.body().size_hint().lower() > BODY_LIMIT as u64 {
            return too_large();
        }
        let body = match timeout(BODY_TIME, Bytes::from_request(request, &())).await {
            Ok(Ok(body)) => body,
            Ok(Err(e)) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => return too_large(),
            Ok(Err(_)) => return said(StatusCode::BAD_REQUEST, "The call broke off."),
            Err(_) => {
                return said(
                    StatusCode::REQUEST_TIMEOUT,
                    "The call did not come in time.",
                );
            }
        };
        match self.pass(place, move |core| core.answer(&body)).await {
            Some(answer) => {
                let kind = if answer.status == 200 { JSON } else { TEXT };
                with(answer.status, kind, answer.body)
            }
            None => failed(),
        }
    }

    /// A place among the calls at once; none where all are taken.
    fn place(&self) -> Option<OwnedSemaphorePermit> {
        self.shared.calls.clone().try_acquire_owned().ok()
    }

    /// What `work` gives, done on a thread that may wait; none where it panicked. Its `place` is
    /// taken until the work is done, also where nobody waits for it any more, and then until the
    /// connection ends.
    async fn pass<T: Send + 'static>(
        &self,
        place: OwnedSemaphorePermit,
        work: impl FnOnce(&Core) -> T + Send + 'static,
    ) -> Option<T> {
        let core = self.shared.core.clone();
        let done = spawn_blocking(move || (work(&core), place)).await;
        let (given, place) = done.ok()?;
        // (a connection has one request)
        let _ = self.call.set(place);
        Some(given)
    }
}

const JSON: &str = "application/json";
const TEXT: &str = "text/plain; charset=utf-8";
const BYTES: &str = "application/octet-stream";

/// The page for a browser that Studio did not send, or sent too long ago.
const CLOSED: &str = "<!doctype html>\n<html lang=\"en\">\n<meta charset=\"utf-8\">\n\
    <title>Model editor</title>\n<meta name=\"color-scheme\" content=\"light dark\">\n\
    <p style=\"font: 16px system-ui, sans-serif; margin: 4rem auto; max-width: 32rem\">\
    Open the model editor from Studio again.</p>\n</html>\n";

/// The value of the header `name`, if there is one; none where there are several, as each reader of
/// a request may take another.
fn only<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<Option<&'a [u8]>> {
    let mut all = headers.get_all(name).into_iter();
    let first = all.next().map(HeaderValue::as_bytes);
    all.next().is_none().then_some(first)
}

/// Whether a `Content-Type` is that of JSON, whatever it adds.
fn is_json(kind: &[u8]) -> bool {
    let kind = kind.split(|b| *b == b';').next().unwrap_or_default();
    kind.trim_ascii().eq_ignore_ascii_case(JSON.as_bytes())
}

/// Whether the path of `uri` can only be that of a file below the editor's folder: names between
/// single `/`, none of them `.` or `..`, and nothing encoded, which another reader may decode (the
/// editor's files have plain names). Its query, which only the page reads, has no character that a
/// request may not.
fn is_plain(uri: &Uri) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&b);
    let Some(path) = uri.path().strip_prefix('/') else {
        return false;
    };
    let is_name = |name: &str| !matches!(name, "" | "." | "..") && name.bytes().all(plain);
    let query = uri.query().unwrap_or_default();
    (path.is_empty() || path.split('/').all(is_name))
        && query.bytes().all(|b| plain(b) || b"/?%".contains(&b))
}

/// An answer of the status `status` with `body`, which is of the type `kind`.
fn with(status: u16, kind: &str, body: Vec<u8>) -> Response {
    let mut answer = Response::new(Body::from(body));
    *answer.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    let kind = HeaderValue::from_str(kind).unwrap_or(HeaderValue::from_static(BYTES));
    answer.headers_mut().insert(CONTENT_TYPE, kind);
    answer
}

/// An answer of the status `status` in words.
fn said(status: StatusCode, words: &str) -> Response {
    with(status.as_u16(), TEXT, words.into())
}

/// The answer to whoever has no right to one.
fn closed() -> Response {
    let kind = "text/html; charset=utf-8";
    with(StatusCode::FORBIDDEN.as_u16(), kind, CLOSED.into())
}

/// The answer to a method that is none of `those`.
fn not_allowed(those: &'static str) -> Response {
    let mut answer = said(StatusCode::METHOD_NOT_ALLOWED, "This cannot be asked so.");
    let those = HeaderValue::from_static(those);
    answer.headers_mut().insert(ALLOW, those);
    answer
}

fn too_many() -> Response {
    let why = format!("Studio answers {CALLS} calls of the model editor at once. Try again.");
    said(StatusCode::SERVICE_UNAVAILABLE, &why)
}

fn failed() -> Response {
    let why = "Studio failed at this call.";
    said(StatusCode::INTERNAL_SERVER_ERROR, why)
}

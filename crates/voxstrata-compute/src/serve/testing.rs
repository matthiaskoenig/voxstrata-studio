//! A fake `voxstrata serve` on `127.0.0.1:0` for tests (native, feature `testing`): it answers
//! as serve-1 does (its info, stores and runs, starting and stopping runs, its events), checks a
//! token if given one, and serves the files of a directory below `stores/` and `g/<gen>/stores/`
//! with `Range`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use super::{RunRecord, RunState, ServeInfo, ServeMessage, StoreEntry, StoreState, Url};

/// The generation of the fake's store URLs.
pub const GENERATION: &str = "0123456789ab";

/// `entry`, its store made again since: of the generation `generation`, under its address.
pub fn made_again(entry: StoreEntry, generation: &str) -> StoreEntry {
    StoreEntry {
        href: entry.href.replace(
            &format!("g/{}/", entry.generation),
            &format!("g/{generation}/"),
        ),
        generation: generation.to_owned(),
        ..entry
    }
}

/// The entry of store `path` (`result.zarr` in that directory) with `written` of `times` written.
pub fn store(path: &str, written: u32, times: u32) -> StoreEntry {
    StoreEntry {
        path: path.to_owned(),
        format: "result/5".to_owned(),
        written,
        times,
        state: if written < times {
            StoreState::Running
        } else {
            StoreState::Done
        },
        generation: GENERATION.to_owned(),
        href: format!("g/{GENERATION}/stores/{path}/result.zarr"),
    }
}

/// A run of `study.json` into `out`, in `state`.
pub fn run(id: &str, state: RunState) -> RunRecord {
    RunRecord {
        id: id.to_owned(),
        study: "study.json".to_owned(),
        out: "out".to_owned(),
        store: Some("out".to_owned()),
        state,
        states: Vec::new(),
        exit: None,
        log_tail: Vec::new(),
    }
}

#[derive(Default)]
struct State {
    stores: Vec<StoreEntry>,
    runs: Vec<RunRecord>,
    token: Option<String>,
    files: Option<PathBuf>,
    /// The event connections made.
    connections: usize,
    /// The requests refused for want of the token.
    refused: usize,
    /// The requests for files.
    file_requests: usize,
    /// The open event connections.
    streams: Vec<Sender<Option<String>>>,
    /// Whether it is down: every connection closed without an answer.
    down: bool,
    /// It keeps waiting what is asked of a path with this in it.
    held: Option<String>,
    /// The status and words of the refusal of every run asked for, if any.
    refuses_runs: Option<(u16, String)>,
}

/// A fake `voxstrata serve`, serving until the test ends.
pub struct FakeServe {
    base: Url,
    state: Arc<Mutex<State>>,
}

impl FakeServe {
    /// A server of `stores`, asking for `token` if given one, on a free port.
    pub fn start(stores: Vec<StoreEntry>, token: Option<&str>) -> FakeServe {
        FakeServe::start_on(0, stores, token).expect("a free port")
    }

    /// A server of `stores`, asking for `token` if given one, on `port` (for pictures which show
    /// the address); an error where the port is taken.
    pub fn start_on(
        port: u16,
        stores: Vec<StoreEntry>,
        token: Option<&str>,
    ) -> std::io::Result<FakeServe> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let base = Url::parse(&format!("http://{}/", listener.local_addr()?))
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let state = Arc::new(Mutex::new(State {
            stores,
            token: token.map(str::to_owned),
            ..State::default()
        }));
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = shared.clone();
                std::thread::spawn(move || serve(stream, &state));
            }
        });
        Ok(FakeServe { base, state })
    }

    /// Serve the files of `dir`: store `p` is `dir/p/result.zarr`.
    pub fn with_files(self, dir: impl Into<PathBuf>) -> FakeServe {
        self.state.lock().expect("the fake").files = Some(dir.into());
        self
    }

    /// Take the server down, or up again: down it closes every connection without an answer, its
    /// events too, and keeps its port, which no other test can then be given.
    pub fn set_down(&self, down: bool) {
        self.state.lock().expect("the fake").down = down;
        if down {
            self.drop_streams();
        }
    }

    /// Keep waiting what is asked from now on of a path with `part` in it (none: answer it all).
    pub fn hold(&self, part: Option<&str>) {
        self.state.lock().expect("the fake").held = part.map(str::to_owned);
    }

    /// Refuse every run asked for from now on, with `status` and `message` (none: start them).
    pub fn refuse_runs(&self, refusal: Option<(u16, &str)>) {
        self.state.lock().expect("the fake").refuses_runs =
            refusal.map(|(status, message)| (status, message.to_owned()));
    }

    /// Ask for `token` from now on (none: for no token).
    pub fn set_token(&self, token: Option<&str>) {
        self.state.lock().expect("the fake").token = token.map(str::to_owned);
    }

    /// The server's root.
    pub fn base(&self) -> &Url {
        &self.base
    }

    /// Replace the stores listed (the events say nothing of it).
    pub fn set_stores(&self, stores: Vec<StoreEntry>) {
        self.state.lock().expect("the fake").stores = stores;
    }

    /// Send `message` to every open event connection.
    pub fn event(&self, message: &ServeMessage) {
        let data = serde_json::to_string(message).expect("a message");
        let mut state = self.state.lock().expect("the fake");
        if let ServeMessage::Store(entry) = message {
            match state.stores.iter_mut().find(|s| s.path == entry.path) {
                Some(s) => *s = entry.clone(),
                None => state.stores.push(entry.clone()),
            }
        }
        state.streams.retain(|s| s.send(Some(data.clone())).is_ok());
    }

    /// Close every open event connection.
    pub fn drop_streams(&self) {
        let mut state = self.state.lock().expect("the fake");
        for s in state.streams.drain(..) {
            let _ = s.send(None);
        }
    }

    /// The event connections made so far.
    pub fn connections(&self) -> usize {
        self.state.lock().expect("the fake").connections
    }

    /// The requests refused so far for want of the token.
    pub fn refused(&self) -> usize {
        self.state.lock().expect("the fake").refused
    }

    /// The requests for files so far.
    pub fn file_requests(&self) -> usize {
        self.state.lock().expect("the fake").file_requests
    }
}

fn answer(stream: &mut TcpStream, status: u16, message: &ServeMessage) {
    let body = serde_json::to_string(message).expect("a message");
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

fn error(stream: &mut TcpStream, status: u16, message: &str) {
    answer(
        stream,
        status,
        &ServeMessage::Error {
            message: message.to_owned(),
        },
    );
}

/// The request: its method, path and headers (lower case names), and its body.
struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next()?.to_owned(), parts.next()?.to_owned());
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    let length = headers
        .iter()
        .find(|(n, _)| n == "content-length")
        .and_then(|(_, v)| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        method,
        path,
        headers,
        body,
    })
}

fn serve(mut stream: TcpStream, state: &Arc<Mutex<State>>) {
    if state.lock().expect("the fake").down {
        return;
    }
    let Some(request) = read_request(&stream) else {
        return;
    };
    let held = || {
        let held = state.lock().expect("the fake").held.clone();
        held.is_some_and(|part| request.path.contains(&part))
    };
    while held() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    if state.lock().expect("the fake").down {
        return;
    }
    let token = state.lock().expect("the fake").token.clone();
    if let Some(token) = token
        && request.header("authorization") != Some(&format!("Bearer {token}"))
    {
        state.lock().expect("the fake").refused += 1;
        error(&mut stream, 401, "the token is missing or wrong");
        return;
    }
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/api") => answer(
            &mut stream,
            200,
            &ServeMessage::Info(ServeInfo {
                format: "serve-1".to_owned(),
                voxstrata: "0.3.0".to_owned(),
                formats: vec!["result/5".to_owned()],
                runs: true,
                max_runs: 1,
            }),
        ),
        ("GET", "/api/stores") => {
            let stores = state.lock().expect("the fake").stores.clone();
            answer(&mut stream, 200, &ServeMessage::Stores { stores });
        }
        ("GET", "/api/runs") => {
            let runs = state.lock().expect("the fake").runs.clone();
            answer(&mut stream, 200, &ServeMessage::Runs { runs });
        }
        ("POST", "/api/runs") => start_run(&mut stream, state, &request.body),
        ("DELETE", p) if p.starts_with("/api/runs/") => {
            stop_run(&mut stream, state, &p["/api/runs/".len()..]);
        }
        ("GET", "/api/events") => events(stream, state),
        ("GET", p) => {
            // `/g/<generation>/stores/<store>/<key>`, the generation the store's current one
            let pinned = p
                .strip_prefix("/g/")
                .and_then(|rest| rest.split_once("/stores/"));
            if let Some((generation, file)) = pinned {
                let gone = {
                    let s = state.lock().expect("the fake");
                    s.stores.iter().any(|e| {
                        file.starts_with(&format!("{}/", e.path)) && e.generation != generation
                    })
                };
                if gone {
                    return error(&mut stream, 410, "the store was made again");
                }
            }
            let file = pinned
                .map(|(_, file)| file)
                .or_else(|| p.strip_prefix("/stores/"));
            match file {
                Some(file) => serve_file(&mut stream, state, file, request.header("range")),
                None => error(&mut stream, 404, "not found"),
            }
        }
        _ => error(&mut stream, 404, "not found"),
    }
}

fn broadcast(state: &Arc<Mutex<State>>, message: &ServeMessage) {
    let data = serde_json::to_string(message).expect("a message");
    let streams = state.lock().expect("the fake").streams.clone();
    for s in streams {
        let _ = s.send(Some(data.clone()));
    }
}

fn start_run(stream: &mut TcpStream, state: &Arc<Mutex<State>>, body: &[u8]) {
    let refusal = state.lock().expect("the fake").refuses_runs.clone();
    if let Some((status, message)) = refusal {
        return error(stream, status, &message);
    }
    let request = match serde_json::from_slice::<ServeMessage>(body) {
        Ok(ServeMessage::RunRequest(r)) => r,
        _ => return error(stream, 400, "not a run request"),
    };
    if request.study != "study.json" {
        return error(stream, 400, &format!("no study {}", request.study));
    }
    let record = {
        let mut s = state.lock().expect("the fake");
        let record = run(&format!("r{}", s.runs.len() + 1), RunState::Running);
        s.runs.push(record.clone());
        record
    };
    broadcast(state, &ServeMessage::Run(record.clone()));
    answer(stream, 201, &ServeMessage::Run(record));
}

fn stop_run(stream: &mut TcpStream, state: &Arc<Mutex<State>>, id: &str) {
    let record = {
        let mut s = state.lock().expect("the fake");
        let Some(r) = s.runs.iter_mut().find(|r| r.id == id) else {
            drop(s);
            return error(stream, 404, &format!("no run {id}"));
        };
        r.state = RunState::Stopped;
        r.clone()
    };
    broadcast(state, &ServeMessage::Run(record.clone()));
    answer(stream, 202, &ServeMessage::Run(record));
}

/// A file of the served directory, `range` (`bytes=a-b` or `bytes=-n`) of it.
fn serve_file(stream: &mut TcpStream, state: &Arc<Mutex<State>>, file: &str, range: Option<&str>) {
    let root = {
        let mut s = state.lock().expect("the fake");
        s.file_requests += 1;
        s.files.clone()
    };
    let Some(root) = root else {
        return error(stream, 404, "no files");
    };
    if file.split('/').any(|c| c == ".." || c.is_empty()) {
        return error(stream, 404, "not found");
    }
    let Ok(bytes) = std::fs::read(root.join(file)) else {
        return error(stream, 404, "not found");
    };
    let size = bytes.len();
    let mut headers = String::new();
    let (status, part) = match range.and_then(|r| r.strip_prefix("bytes=")) {
        Some(r) => {
            let (a, b) = r.split_once('-').unwrap_or((r, ""));
            let (start, end) = if a.is_empty() {
                let n: usize = b.parse().unwrap_or(0);
                (size.saturating_sub(n), size)
            } else {
                let start: usize = a.parse().unwrap_or(0);
                let end = b.parse::<usize>().map_or(size, |e| e + 1);
                (start.min(size), end.min(size))
            };
            headers = format!(
                "Content-Range: bytes {start}-{}/{size}\r\n",
                end.max(start + 1) - 1
            );
            (206, &bytes[start..end.max(start)])
        }
        None => (200, &bytes[..]),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n{headers}\
         Connection: close\r\n\r\n",
        part.len()
    );
    let _ = stream.write_all(part);
}

/// The stores and runs now, then what the test sends, until it drops the connection.
fn events(mut stream: TcpStream, state: &Arc<Mutex<State>>) {
    let (sender, receiver): (Sender<Option<String>>, Receiver<Option<String>>) = channel();
    let snapshot: Vec<ServeMessage> = {
        let mut s = state.lock().expect("the fake");
        s.connections += 1;
        s.streams.push(sender);
        s.stores
            .iter()
            .cloned()
            .map(ServeMessage::Store)
            .chain(s.runs.iter().cloned().map(ServeMessage::Run))
            .collect()
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\
         Connection: close\r\n\r\n:keepalive\n\n"
    );
    for m in snapshot {
        let _ = write!(
            stream,
            "data: {}\n\n",
            serde_json::to_string(&m).expect("a message")
        );
    }
    let _ = stream.flush();
    while let Ok(Some(data)) = receiver.recv() {
        if write!(stream, "data: {data}\n\n").is_err() || stream.flush().is_err() {
            return;
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

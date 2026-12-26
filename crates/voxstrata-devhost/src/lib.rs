//! A static host of a directory on 127.0.0.1, as the web build's hosts serve it: `cargo xtask
//! web --serve` and the end-to-end checks serve the page with it, and the tests of HTTP stores
//! their stores. A part of a file (`Range`) is answered as such (206). Under `/gzip/` a file is
//! served as a host which compresses does (nginx's `gzip on`); under `/whole/` as one which knows
//! no ranges does (whole, whatever was asked); under `/bucket/` as object storage with a CORS rule
//! does (S3, R2: read by any page, no bearer token taken), and under `/blobs/` as one of these
//! which takes no suffix range (Azure's blobs); under `/open/` as a host which lets any page
//! read it and takes any header, a bearer token too (what a careless or a hostile host does: the
//! tests look there for a token which must not arrive); under `/locked/` only to a request with
//! the bearer token [`LOCKED_TOKEN`] (as `voxstrata serve` answers), else 401, and `/locked/open/`
//! so to a page of another host too. A path under
//! `/to/<port>/` is answered with a redirect to the rest of it on that port of 127.0.0.1 (a
//! server which sends its reader to another host); one under `/silent/` is never answered. A path
//! of no file whose `.json` is one is answered with that, and whose `.events` is one with its
//! server-sent events, the stream then held open: a static stand-in of a server's API
//! (`api.json`, `api/events.events`). A file with a `<file>.cookie` beside it is answered with
//! that cookie set. The requests are told as they come ([`Served::asked`]).
//!
//! Beside the host, for tests: stand-ins of the programs Studio starts ([`fakes`]), of the
//! model editor's service ([`compose`]) and of the page of an editor ([`editor`]).

pub mod compose;
pub mod editor;
pub mod fakes;

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

/// The bearer token the files under `/locked/` are served to.
pub const LOCKED_TOKEN: &str = "devhost-locked";

/// A host serving a directory in the background.
pub struct Served {
    /// Its port on 127.0.0.1.
    pub port: u16,
    /// Each request as it came: its request line and headers.
    pub asked: Receiver<String>,
}

impl Served {
    /// The URL of `path` (`/` first) on the host.
    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}

/// Serve `root` on 127.0.0.1 (`port`, 0: any free one) in the background, until the process
/// ends.
pub fn serve(root: PathBuf, port: u16) -> std::io::Result<Served> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let port = listener.local_addr()?.port();
    let (told, asked) = channel();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (root, told) = (root.clone(), told.clone());
            std::thread::spawn(move || {
                let _ = answer(stream, &root, &told);
            });
        }
    });
    Ok(Served { port, asked })
}

/// `bytes` in a gzip member (RFC 1952: deflated, with its CRC-32 and length).
pub fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(bytes, 6));
    out.extend_from_slice(&(!crc).to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out
}

/// What a request asks: its method, its path (without query), and the headers the server
/// heeds.
struct Request {
    /// The request line and headers as they came.
    text: String,
    method: String,
    path: String,
    range: Option<String>,
    gzip: bool,
    /// The `Authorization` header.
    authorization: Option<String>,
}

/// Read the request line and the headers of `reader`.
fn request(reader: &mut impl BufRead) -> std::io::Result<Request> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut text = line.clone();
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or("GET").to_owned();
    let path = words.next().unwrap_or("/");
    let path = path.split(['?', '#']).next().unwrap_or("/").to_owned();
    let (mut range, mut gzip, mut authorization) = (None, false, None);
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" {
            break;
        }
        text.push_str(&header);
        let Some((name, value)) = header.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "range" => range = Some(value.to_owned()),
            "authorization" => authorization = Some(value.to_owned()),
            "accept-encoding" => gzip = value.split(',').any(|e| e.trim().starts_with("gzip")),
            _ => {}
        }
    }
    Ok(Request {
        text,
        method,
        path,
        range,
        gzip,
        authorization,
    })
}

/// The bytes `[start, end)` of `len` a `Range` header asks (`bytes=a-b`, `bytes=a-`,
/// `bytes=-n`); none: it asks none of them.
fn byte_range(header: &str, len: usize) -> Option<(usize, usize)> {
    let spec = header.strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: usize = b.parse().ok()?;
        (len.saturating_sub(n), len)
    } else {
        let start: usize = a.parse().ok()?;
        let end = if b.is_empty() {
            len
        } else {
            (b.parse::<usize>().ok()? + 1).min(len)
        };
        (start, end)
    };
    (start < end).then_some((start, end))
}

/// Answer one GET (or HEAD) with a file of `root` (no listing, nothing outside it); under
/// `/locked/` only with the bearer token [`LOCKED_TOKEN`]. Under `/gzip/` the file is served as a host which compresses does (nginx's `gzip on`): whole
/// files gzipped where the client takes gzip, their `Content-Length` (a HEAD's too) the
/// compressed one; a range of one sent as it is on the disk (206).
fn answer(mut stream: TcpStream, root: &Path, told: &Sender<String>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut asked = request(&mut reader)?;
    let _ = told.send(asked.text.clone());
    if let Some(rest) = asked.path.strip_prefix("/locked/").map(str::to_owned) {
        let bearer = format!("Bearer {LOCKED_TOKEN}");
        // (a browser asks whether it may send the token, a preflight, without it; and a page
        // of another host is let see that the token is asked for)
        if asked.method != "OPTIONS" && asked.authorization.as_deref() != Some(bearer.as_str()) {
            return write!(
                stream,
                "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Bearer realm=\"voxstrata serve\"\r\n\
                 Access-Control-Allow-Origin: *\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
        asked.path = format!("/{rest}");
    }
    if asked.path.starts_with("/silent/") {
        // (until the client goes)
        let mut rest = Vec::new();
        return std::io::Read::read_to_end(&mut reader, &mut rest).map(|_| ());
    }
    if let Some((port, rest)) = asked
        .path
        .strip_prefix("/to/")
        .and_then(|rest| rest.split_once('/'))
        && port.parse::<u16>().is_ok()
    {
        // (any page may follow it: what it leads to decides who reads that)
        return write!(
            stream,
            "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:{port}/{rest}\r\n\
             Access-Control-Allow-Origin: *\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    }
    answer_file(stream, root, &asked)
}

/// Answer with the server-sent events of the file `events` (its text as it is: `data:` lines,
/// each event ended by an empty line), then hold the stream open as a server does, a comment
/// every second, until the client goes.
fn answer_events(mut stream: TcpStream, events: &Path) -> std::io::Result<()> {
    let body = std::fs::read(events)?;
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n"
    )?;
    stream.write_all(&body)?;
    stream.flush()?;
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        stream.write_all(b":\n\n")?;
        stream.flush()?;
    }
}

/// Whether `name` is under a generation (`g/<generation>/`) of which `root` holds nothing, while
/// it holds others: a store made again since.
fn gone(root: &Path, name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    parts.iter().position(|p| *p == "g").is_some_and(|at| {
        let generations: PathBuf = root.join(parts[..=at].join("/"));
        generations.is_dir()
            && parts
                .get(at + 1)
                .is_some_and(|g| !generations.join(g).exists())
    })
}

/// The CORS rule of the buckets: any page reads them, parts of files too, and sees what the
/// answers to those say.
const BUCKET_RULE: &str = "Access-Control-Allow-Origin: *\r\n\
     Access-Control-Expose-Headers: Content-Range, Content-Length, Content-Encoding, ETag\r\n";

/// Answer `asked` with a file of `root` ([`answer`]).
fn answer_file(mut stream: TcpStream, root: &Path, asked: &Request) -> std::io::Result<()> {
    let under = |prefix: &str| {
        asked
            .path
            .strip_prefix(prefix)
            .map(|rest| format!("/{rest}"))
    };
    let compressing = under("/gzip/");
    let whole = under("/whole/");
    let blobs = under("/blobs/");
    let open = under("/open/");
    let bucket = under("/bucket/")
        .or_else(|| blobs.clone())
        .or_else(|| open.clone());
    let range = asked
        .range
        .as_deref()
        .filter(|r| whole.is_none() && !(blobs.is_some() && r.trim_start().starts_with("bytes=-")));
    let mut headers = String::new();
    if bucket.is_some() {
        headers.push_str(BUCKET_RULE);
        if asked.method == "OPTIONS" {
            return write!(
                stream,
                "HTTP/1.1 200 OK\r\n{headers}Access-Control-Allow-Methods: GET, HEAD\r\n\
                 Access-Control-Allow-Headers: Range{}\r\nContent-Length: 0\r\n\
                 Connection: close\r\n\r\n",
                if open.is_some() {
                    ", Authorization"
                } else {
                    ""
                }
            );
        }
        if asked.authorization.is_some() && open.is_none() {
            return write!(
                stream,
                "HTTP/1.1 400 Bad Request\r\n{headers}Content-Length: 0\r\n\
                 Connection: close\r\n\r\n"
            );
        }
    }
    let path = compressing
        .clone()
        .or_else(|| whole.clone())
        .or(bucket)
        .unwrap_or_else(|| asked.path.clone());
    let compressing = compressing.is_some();
    let name = if path == "/" {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    let mut file = root.join(name);
    let inside = !name.split('/').any(|c| c == ".." || c.is_empty());
    // a static stand-in of an API: `/api` answered by `api.json`, `/api/events` by the events
    // of `api/events.events`
    let api = inside && !file.is_file() && file.extension().is_none();
    if api {
        let events = file.with_extension("events");
        if events.is_file() {
            return answer_events(stream, &events);
        }
        file = file.with_extension("json");
    }
    // (a file that is elsewhere: `<file>.redirect` holds the address it is sent on to)
    let mut elsewhere = file.clone().into_os_string();
    elsewhere.push(".redirect");
    if let (true, Ok(to)) = (inside, std::fs::read_to_string(&elsewhere)) {
        return write!(
            stream,
            "HTTP/1.1 302 Found\r\nLocation: {}\r\n{headers}Content-Length: 0\r\n\
             Connection: close\r\n\r\n",
            to.trim()
        );
    }
    // (a file which sets a cookie, as a page with a sign-in does: `<file>.cookie` holds it; it is
    // itself none to read)
    let mut cookie = file.clone().into_os_string();
    cookie.push(".cookie");
    let is_cookie = file.extension().is_some_and(|e| e == "cookie");
    if let (true, Ok(cookie)) = (inside, std::fs::read_to_string(&cookie)) {
        headers.push_str(&format!("Set-Cookie: {}\r\n", cookie.trim()));
    }
    let (status, body, kind) = match (inside && !is_cookie, std::fs::read(&file)) {
        (true, Ok(body)) => {
            let kind = match file.extension().and_then(|e| e.to_str()) {
                Some("html") => "text/html; charset=utf-8",
                Some("js" | "mjs") => "text/javascript",
                Some("wasm") => "application/wasm",
                Some("json") if compressing || api => "application/json",
                _ => "application/octet-stream",
            };
            let len = body.len();
            match range {
                Some(range) => match byte_range(range, len) {
                    Some((start, end)) => {
                        headers.push_str(&format!(
                            "Content-Range: bytes {start}-{}/{len}\r\n",
                            end - 1
                        ));
                        ("206 Partial Content", body[start..end].to_vec(), kind)
                    }
                    None => {
                        headers.push_str(&format!("Content-Range: bytes */{len}\r\n"));
                        ("416 Range Not Satisfiable", Vec::new(), kind)
                    }
                },
                None if compressing && asked.gzip => {
                    headers.push_str("Content-Encoding: gzip\r\nVary: Accept-Encoding\r\n");
                    ("200 OK", gzip(&body), kind)
                }
                _ => ("200 OK", body, kind),
            }
        }
        // a generation of a store which is no more, as `voxstrata serve` says it
        _ if inside && gone(root, name) => ("410 Gone", b"gone".to_vec(), "text/plain"),
        _ => ("404 Not Found", b"not found".to_vec(), "text/plain"),
    };
    if whole.is_none() {
        headers.push_str("Accept-Ranges: bytes\r\n");
    }
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{headers}Cache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    if asked.method == "HEAD" {
        return Ok(());
    }
    stream.write_all(&body)
}

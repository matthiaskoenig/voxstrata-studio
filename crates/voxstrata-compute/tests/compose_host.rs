//! The host that serves the model editor to the user's browser: what it answers, to whom, and what
//! it refuses. The service behind it is a fake. The requests are written by hand, as no browser
//! sends most of them.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use supervised::BOUND;
use voxstrata_compute::compose::host::{CALLS, CONNECTIONS, Clock, HEAD_TIME, Host, TICKET_LIFE};
use voxstrata_compute::compose::rpc::{Asked, BODY_LIMIT, Core};
use voxstrata_compute::compose::upstream::HttpUpstream;
use voxstrata_compute::serve::Url;
use voxstrata_devhost::compose::FakeCompose;

/// What a page says that Studio did not open.
const AGAIN: &str = "Open the model editor from Studio again.";

/// A host before a fake service, by a clock of the test.
struct Bench {
    fake: FakeCompose,
    host: Host,
    /// What the clock shows past its start, s.
    passed: Arc<AtomicU64>,
    told: Arc<Mutex<Vec<Asked>>>,
}

/// An answer of the host.
struct Got {
    status: u16,
    /// Its headers, their names in lower case.
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Got {
    fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(n, _)| n == name);
        let value = found.next().map(|(_, value)| value.as_str());
        assert!(found.next().is_none(), "{name} comes twice");
        value
    }

    fn text(&self) -> String {
        String::from_utf8(self.body.clone()).unwrap()
    }
}

/// The page of the editor and a file of it.
fn files() -> Value {
    json!({"files": {
        "/": {"type": "text/html", "text": "<html>editor</html>"},
        "/assets/index-C_1.js": {"type": "text/javascript", "text": "run()"},
    }})
}

impl Bench {
    fn new(script: Value) -> Bench {
        let fake = FakeCompose::start(&script);
        let told = Arc::new(Mutex::new(Vec::new()));
        let hears = told.clone();
        let core = Core::new(
            Arc::new(HttpUpstream::new(Url::parse(&fake.address).unwrap())),
            Arc::new(move |asked| hears.lock().unwrap().push(asked)),
        );
        let (start, passed) = (Instant::now(), Arc::new(AtomicU64::new(0)));
        let shown = passed.clone();
        let clock: Clock =
            Arc::new(move || start + Duration::from_secs(shown.load(Ordering::SeqCst)));
        Bench {
            fake,
            host: Host::start(Arc::new(core), clock).unwrap(),
            passed,
            told,
        }
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.host.port())
    }

    /// The path of a new address of the host, which holds a ticket.
    fn ticket(&self, path: Option<&str>) -> String {
        let address = self.host.address(path);
        let ticket = address.strip_prefix(&self.origin()).unwrap();
        assert!(ticket.starts_with("/open/"));
        ticket.to_owned()
    }

    /// Sends the request `line` with `headers` and `body`; the answer.
    fn send(&self, line: &str, headers: &[&str], body: &[u8]) -> Got {
        let mut request = format!("{line} HTTP/1.1\r\n");
        for header in headers {
            request.push_str(header);
            request.push_str("\r\n");
        }
        request.push_str("\r\n");
        let mut request = request.into_bytes();
        request.extend(body);
        self.exchange(&request)
    }

    /// Sends the bytes of `request`; the answer, which ends with its connection.
    fn exchange(&self, request: &[u8]) -> Got {
        let mut stream = self.connect();
        // (it may answer and close before it took all of it)
        let _ = stream.write_all(request);
        answer(&mut stream)
    }

    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, self.host.port())).unwrap();
        stream.set_read_timeout(Some(BOUND)).unwrap();
        stream.set_write_timeout(Some(BOUND)).unwrap();
        stream
    }

    fn at(&self) -> String {
        format!("Host: 127.0.0.1:{}", self.host.port())
    }

    /// The `Cookie` header of a browser that opened an address of the host.
    fn cookie(&self) -> String {
        let opened = self.send(&format!("GET {}", self.ticket(None)), &[&self.at()], b"");
        assert_eq!(opened.status, 303);
        let set = opened.header("set-cookie").unwrap();
        format!("Cookie: {}", set.split(';').next().unwrap())
    }

    /// The answer to `GET path` of a browser that opened the host.
    fn get(&self, path: &str) -> Got {
        self.send(&format!("GET {path}"), &[&self.at(), &self.cookie()], b"")
    }

    /// The headers of a call of the editor.
    fn call_headers(&self) -> [String; 4] {
        [
            self.at(),
            self.cookie(),
            format!("Origin: {}", self.origin()),
            "Content-Type: application/json".to_owned(),
        ]
    }

    /// The answer to the call `body` with `headers`.
    fn post(&self, headers: &[String], body: &[u8]) -> Got {
        let length = format!("Content-Length: {}", body.len());
        let mut all: Vec<&str> = headers.iter().map(String::as_str).collect();
        all.push(&length);
        self.send("POST /rpc", &all, body)
    }

    /// Sends the call `body` with `headers`, whose answer is not waited for.
    fn begin(&self, headers: &[String], body: &[u8]) -> TcpStream {
        let mut stream = self.connect();
        let (headers, length) = (headers.join("\r\n"), body.len());
        let head = format!("POST /rpc HTTP/1.1\r\n{headers}\r\nContent-Length: {length}\r\n\r\n");
        stream.write_all(&[head.as_bytes(), body].concat()).unwrap();
        stream
    }

    /// Checks that the service heard nothing.
    fn unheard(&self) {
        assert!(self.fake.asked.try_recv().is_err());
    }
}

/// The answer on `stream`, with what every one of them has.
fn answer(stream: &mut TcpStream) -> Got {
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).unwrap();
    let end = bytes.windows(4).position(|four| four == b"\r\n\r\n");
    let end = end.unwrap_or_else(|| panic!("no answer: {:?}", String::from_utf8_lossy(&bytes)));
    let head = String::from_utf8(bytes[..end].to_vec()).unwrap();
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap().split(' ').nth(1).unwrap();
    let headers = lines.map(|line| {
        let (name, value) = line.split_once(": ").unwrap();
        (name.to_ascii_lowercase(), value.to_owned())
    });
    let got = Got {
        status: status.parse().unwrap(),
        headers: headers.collect(),
        body: bytes[end + 4..].to_vec(),
    };
    for (name, value) in [
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", "frame-ancestors 'none'"),
    ] {
        assert_eq!(got.header(name), Some(value), "{name} of {status}");
    }
    got
}

fn call(method: &str) -> Vec<u8> {
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": {}});
    call.to_string().into_bytes()
}

/// The secret or ticket at the end of `text`, which has 32 bytes in hex.
fn hex(text: &str) -> &str {
    let at = text.len() - 64;
    assert!(
        text[at..]
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    &text[at..]
}

#[test]
fn the_host_listens_on_the_loopback_alone() {
    let bench = Bench::new(files());
    let port = bench.host.port();
    assert_ne!(port, 0);
    // (the port is free on every other address of this machine, also of the loopback)
    for other in [Ipv4Addr::new(127, 0, 0, 2), Ipv4Addr::LOCALHOST] {
        let reached = TcpStream::connect_timeout(&(other, port).into(), Duration::from_secs(5));
        assert_eq!(reached.is_ok(), other == Ipv4Addr::LOCALHOST, "{other}");
    }
    #[cfg(target_os = "linux")]
    {
        let listens = std::fs::read_to_string("/proc/net/tcp").unwrap();
        let at = format!(":{port:04X} 00000000:0000 0A");
        let mut of_port = listens.lines().filter(|line| line.contains(&at));
        assert!(of_port.next().unwrap().contains(" 0100007F:"));
        assert!(of_port.next().is_none());
        let six = std::fs::read_to_string("/proc/net/tcp6").unwrap_or_default();
        let at = format!(":{port:04X} 00000000000000000000000000000000:0000 0A");
        assert!(!six.contains(&at));
    }
    // dropped, it ends
    let Bench { host, .. } = bench;
    drop(host);
    let end = Instant::now() + BOUND;
    while TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_ok() {
        assert!(Instant::now() < end, "it still listens");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_ticket_works_once() {
    let bench = Bench::new(files());
    let ticket = bench.ticket(None);
    let at = bench.at();
    // what does not open it does not use it up
    for method in ["HEAD", "POST", "OPTIONS"] {
        let got = bench.send(&format!("{method} {ticket}"), &[&at], b"");
        assert_eq!(got.status, 405, "{method}");
        assert_eq!(got.header("set-cookie"), None);
    }
    let opened = bench.send(&format!("GET {ticket}"), &[&at], b"");
    assert_eq!(opened.status, 303);
    assert_eq!(opened.header("location"), Some("/"));
    let set = opened.header("set-cookie").unwrap();
    let (cookie, rest) = set.split_once("; ").unwrap();
    assert_eq!(rest, "HttpOnly; SameSite=Strict; Path=/");
    let name = format!("voxstrata-studio-{}=", bench.host.port());
    assert_eq!(cookie, format!("{name}{}", hex(cookie)));
    // the secret and the tickets are apart
    assert_ne!(hex(cookie), hex(&ticket));
    assert_ne!(hex(&bench.ticket(None)), hex(&bench.ticket(None)));
    let unknown = format!("/open/{}", "0".repeat(64));
    let longer = format!("{}/x", bench.ticket(None));
    for path in [&ticket, &unknown, &longer, "/open/", "/open/%00"] {
        let got = bench.send(&format!("GET {path}"), &[&at], b"");
        assert_eq!(got.status, 403, "{path}");
        assert_eq!(got.header("set-cookie"), None);
        assert_eq!(got.header("content-type"), Some("text/html; charset=utf-8"));
        assert!(got.text().contains(AGAIN));
        assert!(!got.text().contains(hex(&ticket)));
    }
    bench.unheard();
}

#[test]
fn a_ticket_leads_to_this_host_whatever_its_path_is() {
    let bench = Bench::new(files());
    for (path, there) in [
        (
            "channel.composition.json",
            "/?path=channel.composition.json",
        ),
        ("a b/\u{b5}&c=d.json", "/?path=a+b%2F%C2%B5%26c%3Dd.json"),
        ("//example.org/x", "/?path=%2F%2Fexample.org%2Fx"),
        ("https://example.org", "/?path=https%3A%2F%2Fexample.org"),
        (
            "../../x\r\nSet-Cookie: a=b",
            "/?path=..%2F..%2Fx%0D%0ASet-Cookie%3A+a%3Db",
        ),
    ] {
        let ticket = bench.ticket(Some(path));
        assert_eq!(
            ticket.len(),
            "/open/".len() + 64,
            "the path is in the address"
        );
        let got = bench.send(&format!("GET {ticket}"), &[&bench.at()], b"");
        assert_eq!((got.status, got.header("location")), (303, Some(there)));
    }
}

#[test]
fn a_ticket_ends_after_a_minute() {
    assert_eq!(TICKET_LIFE, Duration::from_secs(60));
    let bench = Bench::new(files());
    let (first, second) = (bench.ticket(None), bench.ticket(None));
    let open = |ticket: &str| {
        let got = bench.send(&format!("GET {ticket}"), &[&bench.at()], b"");
        got.status
    };
    bench.passed.store(59, Ordering::SeqCst);
    assert_eq!(open(&first), 303);
    bench.passed.store(60, Ordering::SeqCst);
    assert_eq!(open(&second), 403);
    // one made then lives as long
    let third = bench.ticket(None);
    bench.passed.store(119, Ordering::SeqCst);
    assert_eq!(open(&third), 303);
}

#[test]
fn a_request_without_the_secret_is_refused() {
    let bench = Bench::new(files());
    let [at, right, origin, json] = bench.call_headers();
    let secret = hex(&right).to_owned();
    let name = format!("voxstrata-studio-{}", bench.host.port());
    let wrong = [
        "Accept: */*".to_owned(),
        format!("Cookie: {name}="),
        format!("Cookie: {name}={}", "0".repeat(64)),
        format!("Cookie: {name}={}", &secret[..63]),
        format!("Cookie: {name}={secret}0"),
        format!("Cookie: {name}={}", secret.to_uppercase()),
        format!("Cookie: voxstrata-studio-1={secret}"),
        format!("Cookie: x{name}={secret}"),
    ];
    for cookie in &wrong {
        for line in ["GET /", "HEAD /", "GET /assets/index-C_1.js", "PUT /"] {
            let got = bench.send(line, &[&at, cookie], b"");
            assert_eq!(got.status, 403, "{line} {cookie}");
        }
        assert!(
            bench
                .send("GET /", &[&at, cookie], b"")
                .text()
                .contains(AGAIN)
        );
        let headers = [at.clone(), cookie.clone(), origin.clone(), json.clone()];
        assert_eq!(bench.post(&headers, &call("x")).status, 403, "{cookie}");
    }
    bench.unheard();
    // it is found among others, also one of its name that another server of this machine set
    let among = format!("Cookie: a=b; {name}=1; {name}={secret}; c=d");
    assert_eq!(bench.send("GET /", &[&at, &among], b"").status, 200);
}

#[test]
fn another_host_name_is_refused() {
    let bench = Bench::new(files());
    let [_, cookie, origin, json] = bench.call_headers();
    let port = bench.host.port();
    for host in [
        format!("Host: evil.example:{port}"),
        format!("Host: localhost:{port}"),
        "Host: 127.0.0.1".to_owned(),
        format!("Host: 127.0.0.1:{port}.evil.example"),
        format!("Host: 127.0.0.1:{port}, evil.example"),
        "Accept: */*".to_owned(),
    ] {
        let got = bench.send("GET /", &[&host, &cookie], b"");
        assert_eq!(got.status, 421, "{host}");
        let headers = [host.clone(), cookie.clone(), origin.clone(), json.clone()];
        assert_eq!(bench.post(&headers, &call("x")).status, 421, "{host}");
        // nor does it use up a ticket
        let ticket = bench.ticket(None);
        let line = format!("GET {ticket}");
        assert_eq!(bench.send(&line, &[&host], b"").status, 421);
        assert_eq!(bench.send(&line, &[&bench.at()], b"").status, 303);
    }
    let evil = format!("Host: evil.example:{port}");
    let twice = bench.send("GET /", &[&bench.at(), &evil, &cookie], b"");
    assert_eq!(twice.status, 421);
    // (a request may name its host in its first line)
    let line = format!("GET http://evil.example:{port}/");
    assert_eq!(bench.send(&line, &[&bench.at(), &cookie], b"").status, 421);
    bench.unheard();
}

#[test]
fn another_origin_is_refused() {
    let bench = Bench::new(files());
    let [at, cookie, own, json] = bench.call_headers();
    let port = bench.host.port();
    let others = [
        "Origin: null".to_owned(),
        "Origin: https://evil.example".to_owned(),
        format!("Origin: http://localhost:{port}"),
        "Origin: http://127.0.0.1".to_owned(),
        format!("Origin: https://127.0.0.1:{port}"),
        format!("Origin: http://127.0.0.1:{}", port ^ 1),
    ];
    for origin in &others {
        let got = bench.send("GET /", &[&at, &cookie, origin], b"");
        assert_eq!(got.status, 403, "{origin}");
        let headers = [at.clone(), cookie.clone(), origin.clone(), json.clone()];
        assert_eq!(bench.post(&headers, &call("x")).status, 403, "{origin}");
        let both = [&headers[..], std::slice::from_ref(&own)].concat();
        assert_eq!(bench.post(&both, &call("x")).status, 403, "{origin}");
    }
    // a call says where it comes from, and that it is JSON
    let none = [at.clone(), cookie.clone(), json.clone()];
    assert_eq!(bench.post(&none, &call("x")).status, 403);
    for kind in [
        "Accept: */*",
        "Content-Type: text/plain",
        "Content-Type: application/json-seq",
        "Content-Type: application/x-www-form-urlencoded",
    ] {
        let headers = [at.clone(), cookie.clone(), own.clone(), kind.to_owned()];
        assert_eq!(bench.post(&headers, &call("x")).status, 415, "{kind}");
    }
    bench.unheard();
    assert_eq!(bench.send("GET /", &[&at, &cookie, &own], b"").status, 200);
    let kind = "Content-Type: Application/JSON; charset=utf-8".to_owned();
    assert_eq!(bench.post(&[at, cookie, own, kind], &call("x")).status, 200);
}

#[test]
fn the_editors_files_pass_and_the_cookie_does_not() {
    let bench = Bench::new(files());
    let got = bench.get("/?path=a+b%2Fc.json");
    assert_eq!(
        (got.status, got.text()),
        (200, "<html>editor</html>".into())
    );
    assert_eq!(got.header("content-type"), Some("text/html"));
    let heard = bench.fake.asked.recv_timeout(BOUND).unwrap();
    assert!(
        heard
            .head
            .starts_with("GET /?path=a+b%2Fc.json HTTP/1.1\r\n")
    );
    let head = heard.head.to_ascii_lowercase();
    assert!(!head.contains("cookie") && !head.contains("voxstrata-studio"));
    let got = bench.get("/assets/index-C_1.js");
    assert_eq!((got.status, got.text()), (200, "run()".into()));
    assert_eq!(got.header("content-type"), Some("text/javascript"));
    bench.fake.asked.recv_timeout(BOUND).unwrap();
    // the service knows no HEAD: the host answers it from the file
    let headers = [bench.at(), bench.cookie()];
    let got = bench.send(
        "HEAD /assets/index-C_1.js",
        &[&headers[0], &headers[1]],
        b"",
    );
    assert_eq!((got.status, got.body.len()), (200, 0));
    assert_eq!(got.header("content-type"), Some("text/javascript"));
    assert_eq!(got.header("content-length"), Some("5"));
    let heard = bench.fake.asked.recv_timeout(BOUND).unwrap();
    assert!(heard.head.starts_with("GET "));
    // no other method, and no other call
    for method in ["PUT", "DELETE", "OPTIONS", "PATCH", "TRACE", "CONNECTS"] {
        let line = format!("{method} /");
        let got = bench.send(&line, &[&headers[0], &headers[1]], b"");
        assert_eq!(got.status, 405, "{method}");
        assert_eq!(got.header("allow"), Some("GET, HEAD, POST"));
    }
    for path in ["/", "/rpc/", "/assets/index-C_1.js", "//rpc"] {
        let line = format!("POST {path}");
        let all = bench.call_headers();
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        assert_eq!(bench.send(&line, &all, b"").status, 404, "{path}");
    }
    bench.unheard();
}

#[test]
fn no_path_leaves_the_editors_files() {
    let bench = Bench::new(files());
    for path in [
        "/../secret",
        "/assets/../../secret",
        "/assets/..",
        "/./x",
        "/%2e%2e/secret",
        "/%2E./secret",
        "/..%2fsecret",
        "/%252e%252e/secret",
        "/a%5c..%5csecret",
        "/a\\..\\secret",
        "/a%00",
        "//example.org/x",
        "/a//b",
        "/@example.org/%",
        "/caf\u{e9}",
    ] {
        let got = bench.get(path);
        assert_eq!(got.status, 404, "{path}");
        assert_eq!(
            got.header("content-type"),
            Some("text/plain; charset=utf-8")
        );
    }
    // (one that is no path at all; the server itself refuses it)
    let mut stream = bench.connect();
    let request = format!("GET x HTTP/1.1\r\n{}\r\n\r\n", bench.at());
    stream.write_all(request.as_bytes()).unwrap();
    let mut said = String::new();
    stream.read_to_string(&mut said).unwrap();
    assert!(said.starts_with("HTTP/1.1 4"), "{said}");
    bench.unheard();
}

#[test]
fn an_answer_that_is_no_json_is_not_said_to_be() {
    let bench = Bench::new(json!({"results": {"library.list": []}}));
    let got = bench.post(&bench.call_headers(), &call("library.list"));
    assert_eq!(got.status, 200);
    assert_eq!(got.header("content-type"), Some("application/json"));
    let body: Value = serde_json::from_slice(&got.body).unwrap();
    assert_eq!(body["result"], json!([]));
    // a notification has no answer
    let note = br#"{"jsonrpc": "2.0", "method": "library.list"}"#;
    let got = bench.post(&bench.call_headers(), note);
    assert_eq!((got.status, got.body.len()), (204, 0));
    // the editor is not built, in the words of the service
    let got = bench.get("/");
    assert_eq!(
        (got.status, got.text()),
        (404, "The editor is not built.".into())
    );
    // a service that is gone: the page says so, and so does the call
    let gone = Core::new(
        Arc::new(HttpUpstream::new(Url::parse("http://127.0.0.1:1").unwrap())),
        Arc::new(|_| {}),
    );
    let bench = Bench {
        host: Host::start(Arc::new(gone), Arc::new(Instant::now)).unwrap(),
        ..bench
    };
    let got = bench.get("/");
    assert_eq!(got.status, 502);
    assert_eq!(
        got.header("content-type"),
        Some("text/plain; charset=utf-8")
    );
    let words = "The model editor's service does not answer. Restart it in Studio.";
    assert_eq!(got.text(), words);
    let got = bench.post(&bench.call_headers(), &call("library.list"));
    assert_eq!(got.status, 200);
    assert!(got.text().contains(words));
}

#[test]
fn a_body_above_the_limit_is_refused() {
    let bench = Bench::new(json!({"results": {"x": 1}}));
    let headers = bench.call_headers();
    let mut body = call("x");
    body.resize(BODY_LIMIT, b' ');
    assert_eq!(bench.post(&headers, &body).status, 200);
    // (the service hears the call as the core read it: without what pads it)
    assert_eq!(
        bench.fake.asked.recv_timeout(BOUND).unwrap().body,
        call("x")
    );
    body.push(b' ');
    assert_eq!(bench.post(&headers, &body).status, 413);
    // said beforehand, it is refused before it comes
    let mut said: Vec<&str> = headers.iter().map(String::as_str).collect();
    let length = format!("Content-Length: {}", 1u64 << 40);
    said.push(&length);
    assert_eq!(bench.send("POST /rpc", &said, b"").status, 413);
    // and one that does not say how long it is
    said.pop();
    said.push("Transfer-Encoding: chunked");
    let mut chunked = format!("{:x}\r\n", body.len()).into_bytes();
    chunked.extend(&body);
    chunked.extend(b"\r\n0\r\n\r\n");
    assert_eq!(bench.send("POST /rpc", &said, &chunked).status, 413);
    // whoever may not call is refused without his body
    let strange = [headers[0].as_str(), headers[2].as_str(), &length];
    assert_eq!(bench.send("POST /rpc", &strange, b"").status, 403);
    bench.unheard();
}

#[test]
fn calls_are_answered_while_a_simulation_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("gate");
    let saved = json!({"saved": {"id": "run-1", "store": "/data/run-1"}});
    let mut script = files();
    script["held"] = json!({"composition.simulate": gate});
    script["results"] = json!({"composition.simulate": saved, "library.list": []});
    let bench = Bench::new(script);
    let headers = bench.call_headers();
    let mut simulation = bench.begin(&headers, &call("composition.simulate"));
    let heard = bench.fake.asked.recv_timeout(BOUND).unwrap();
    assert_eq!(heard.method(), "composition.simulate");
    for _ in 0..3 {
        assert_eq!(bench.get("/").status, 200);
        assert_eq!(bench.post(&headers, &call("library.list")).status, 200);
    }
    simulation.set_nonblocking(true).unwrap();
    let early = simulation.peek(&mut [0]).unwrap_err();
    assert_eq!(early.kind(), ErrorKind::WouldBlock);
    simulation.set_nonblocking(false).unwrap();
    assert!(bench.told.lock().unwrap().is_empty());
    std::fs::write(&gate, "").unwrap();
    assert!(answer(&mut simulation).text().contains("run-1"));
    assert_eq!(bench.told.lock().unwrap().len(), 1);
}

#[test]
fn more_calls_than_it_answers_at_once_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let gate = dir.path().join("gate");
    let bench = Bench::new(json!({
        "held": {"composition.simulate": gate}, "results": {"composition.simulate": {}},
    }));
    let headers = bench.call_headers();
    let mut held: Vec<TcpStream> = (0..CALLS)
        .map(|_| {
            let stream = bench.begin(&headers, &call("composition.simulate"));
            bench.fake.asked.recv_timeout(BOUND).unwrap();
            stream
        })
        .collect();
    let refused = |bench: &Bench| {
        let got = bench.post(&headers, &call("x"));
        assert_eq!(got.status, 503);
        assert!(got.text().contains("at once"), "{}", got.text());
    };
    refused(&bench);
    // one that is given up goes on at the service, and counts until that answered
    held.truncate(CALLS - 1);
    std::thread::sleep(Duration::from_millis(100));
    refused(&bench);
    std::fs::write(&gate, "").unwrap();
    for stream in &mut held {
        assert_eq!(answer(stream).status, 200);
    }
    // (the last may end a little later than those)
    let end = Instant::now() + BOUND;
    while bench.post(&headers, &call("composition.simulate")).status == 503 {
        assert!(Instant::now() < end, "its calls stay counted");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn connections_that_say_nothing_end() {
    let bench = Bench::new(files());
    let started = Instant::now();
    // as many as it takes at once, some with half a request
    let mut idle: Vec<TcpStream> = (0..CONNECTIONS)
        .map(|i| {
            let mut stream = bench.connect();
            if i % 2 == 0 {
                stream.write_all(b"GET / HTTP/1.1\r\nHost: ").unwrap();
            }
            stream
        })
        .collect();
    // the next waits for the end of one, and is answered
    assert_eq!(bench.send("GET /", &[&bench.at()], b"").status, 403);
    assert!(started.elapsed() >= HEAD_TIME);
    for stream in &mut idle {
        let mut said = Vec::new();
        match stream.read_to_end(&mut said) {
            Ok(_) => assert!(!said.starts_with(b"HTTP/1.1 2")),
            Err(e) => assert_eq!(e.kind(), ErrorKind::ConnectionReset),
        }
    }
    // a head that does not end is not read on
    let mut stream = bench.connect();
    let _ = stream.write_all(b"GET / HTTP/1.1\r\nX: ");
    let _ = stream.write_all(&vec![b'x'; 1 << 20]);
    let mut said = Vec::new();
    let _ = stream.read_to_end(&mut said);
    assert!(said.is_empty() || said.starts_with(b"HTTP/1.1 431"));
}

#[test]
fn neither_the_secret_nor_a_ticket_is_said() {
    let bench = Bench::new(files());
    let (cookie, ticket) = (bench.cookie(), bench.ticket(Some("mine.json")));
    let said = format!("{:?}", bench.host);
    assert!(said.contains(&bench.host.port().to_string()), "{said}");
    for hidden in [hex(&cookie), hex(&ticket), "mine.json"] {
        assert!(!said.contains(hidden), "{said}");
    }
}

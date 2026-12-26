//! The host: files as they are, and under `/gzip/` gzipped whole where the client takes gzip,
//! a range sent as it is on the disk, a HEAD without its body; the requests told.

use std::io::{Read, Write};
use std::net::TcpStream;

/// The answer of the host on `port` to `request`: its head and its body.
fn ask(port: u16, request: &str) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut all = Vec::new();
    stream.read_to_end(&mut all).unwrap();
    let end = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    (
        String::from_utf8(all[..end].to_vec()).unwrap(),
        all[end + 4..].to_vec(),
    )
}

#[test]
fn files_are_served_as_the_web_builds_hosts_serve_them() {
    let dir = tempfile::tempdir().unwrap();
    let body: Vec<u8> = (0..5000u32).map(|i| (i % 13) as u8).collect();
    std::fs::write(dir.path().join("c.bin"), &body).unwrap();
    let host = voxstrata_devhost::serve(dir.path().to_path_buf(), 0).unwrap();
    let get = |path: &str, headers: &str| {
        ask(
            host.port,
            &format!("GET {path} HTTP/1.1\r\nHost: h\r\n{headers}\r\n"),
        )
    };
    // as it is
    let (head, got) = get("/c.bin", "Accept-Encoding: gzip\r\n");
    assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
    assert_eq!(got, body);
    // gzipped whole where the client takes gzip, its length the gzipped one
    let (head, got) = get("/gzip/c.bin", "Accept-Encoding: gzip, deflate\r\n");
    assert!(head.contains("Content-Encoding: gzip"), "{head}");
    assert_eq!(got, voxstrata_devhost::gzip(&body));
    assert!(
        head.contains(&format!("Content-Length: {}", got.len())),
        "{head}"
    );
    assert_eq!(&got[..2], &[0x1f, 0x8b]);
    // not where it does not
    let (head, got) = get("/gzip/c.bin", "");
    assert!(!head.contains("Content-Encoding"), "{head}");
    assert_eq!(got, body);
    // a range as it is on the disk, a suffix range too
    let (head, got) = get(
        "/gzip/c.bin",
        "Range: bytes=10-19\r\nAccept-Encoding: gzip\r\n",
    );
    assert!(head.starts_with("HTTP/1.1 206"), "{head}");
    assert!(head.contains("Content-Range: bytes 10-19/5000"), "{head}");
    assert_eq!(got, body[10..20]);
    let (_, got) = get("/gzip/c.bin", "Range: bytes=-8\r\n");
    assert_eq!(got, body[4992..]);
    // a HEAD: the gzipped length, no body
    let (head, got) = ask(
        host.port,
        "HEAD /gzip/c.bin HTTP/1.1\r\nAccept-Encoding: gzip\r\n\r\n",
    );
    assert!(head.contains("Content-Encoding: gzip"), "{head}");
    assert!(got.is_empty());
    // nothing outside the directory, nothing not there
    assert!(get("/../c.bin", "").0.starts_with("HTTP/1.1 404"));
    assert!(get("/d.bin", "").0.starts_with("HTTP/1.1 404"));
    // under /locked/ only with the token, its refusal naming the scheme as serve-1's does
    let (head, _) = get("/locked/c.bin", "");
    assert!(head.starts_with("HTTP/1.1 401"), "{head}");
    assert!(
        head.contains("WWW-Authenticate: Bearer realm=\"voxstrata serve\""),
        "{head}"
    );
    assert!(
        get("/locked/c.bin", "Authorization: Bearer other\r\n")
            .0
            .starts_with("HTTP/1.1 401")
    );
    let bearer = format!(
        "Authorization: Bearer {}\r\n",
        voxstrata_devhost::LOCKED_TOKEN
    );
    let (head, got) = get("/locked/c.bin", &bearer);
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert_eq!(got, body);
    // each request told
    let told: Vec<String> = host.asked.try_iter().collect();
    assert_eq!(told.len(), 11, "{told:?}");
    assert!(told[3].contains("Range: bytes=10-19"), "{told:?}");
}

#[test]
fn hosts_answer_ranges_each_in_its_way() {
    let dir = tempfile::tempdir().unwrap();
    let body: Vec<u8> = (0..500u32).map(|i| (i % 13) as u8).collect();
    std::fs::write(dir.path().join("c.bin"), &body).unwrap();
    let host = voxstrata_devhost::serve(dir.path().to_path_buf(), 0).unwrap();
    let send = |method: &str, path: &str, headers: &str| {
        ask(
            host.port,
            &format!("{method} {path} HTTP/1.1\r\nHost: h\r\n{headers}\r\n"),
        )
    };
    // a plain file, and one of a bucket: the part asked for
    for path in ["/c.bin", "/bucket/c.bin"] {
        let (head, got) = send("GET", path, "Range: bytes=-8\r\n");
        assert!(head.starts_with("HTTP/1.1 206"), "{path}: {head}");
        assert!(head.contains("Content-Range: bytes 492-499/500"), "{head}");
        assert_eq!(got, body[492..]);
    }
    // a host which knows no ranges, and blobs asked for a suffix: the whole file
    for (path, range) in [
        ("/whole/c.bin", "bytes=0-9"),
        ("/whole/c.bin", "bytes=-8"),
        ("/blobs/c.bin", "bytes=-8"),
    ] {
        let (head, got) = send("GET", path, &format!("Range: {range}\r\n"));
        assert!(head.starts_with("HTTP/1.1 200"), "{path} {range}: {head}");
        assert_eq!(got, body);
    }
    let (head, _) = send("GET", "/blobs/c.bin", "Range: bytes=0-9\r\n");
    assert!(head.starts_with("HTTP/1.1 206"), "{head}");
    // a bucket lets any page read it, and takes no bearer token
    let (head, _) = send("OPTIONS", "/bucket/c.bin", "Origin: http://p\r\n");
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert!(
        head.contains("Access-Control-Allow-Headers: Range"),
        "{head}"
    );
    let (head, _) = send("GET", "/bucket/c.bin", "Authorization: Bearer t\r\n");
    assert!(head.starts_with("HTTP/1.1 400"), "{head}");
    // no other path is another origin's to read
    let (head, _) = send("GET", "/c.bin", "Origin: http://p\r\n");
    assert!(!head.contains("Access-Control"), "{head}");
}

#[test]
fn a_static_stand_in_of_an_api_answers_its_paths() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("api")).unwrap();
    std::fs::write(dir.path().join("api.json"), br#"{"type":"info"}"#).unwrap();
    std::fs::write(
        dir.path().join("api").join("events.events"),
        b"data: {\"type\":\"store\",\"path\":\"a\"}\n\n",
    )
    .unwrap();
    let host = voxstrata_devhost::serve(dir.path().to_path_buf(), 0).unwrap();
    // `/api`: its `.json`, as JSON
    let (head, got) = ask(host.port, "GET /api HTTP/1.1\r\nHost: h\r\n\r\n");
    assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
    assert!(head.contains("Content-Type: application/json"), "{head}");
    assert_eq!(got, br#"{"type":"info"}"#);
    // `/api/events`: its events, and the stream held open (a comment a second)
    let mut stream = TcpStream::connect(("127.0.0.1", host.port)).unwrap();
    stream
        .write_all(b"GET /api/events HTTP/1.1\r\nHost: h\r\n\r\n")
        .unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 256];
    while !String::from_utf8_lossy(&got).contains(":\n\n") {
        let n = stream.read(&mut buf).expect("the stream stays open");
        assert!(
            n > 0,
            "the stream closed: {}",
            String::from_utf8_lossy(&got)
        );
        got.extend_from_slice(&buf[..n]);
    }
    let text = String::from_utf8_lossy(&got);
    assert!(text.contains("Content-Type: text/event-stream"), "{text}");
    assert!(
        text.contains("data: {\"type\":\"store\",\"path\":\"a\"}\n\n"),
        "{text}"
    );
    // a path of neither: none
    let (head, _) = ask(host.port, "GET /api/runs HTTP/1.1\r\nHost: h\r\n\r\n");
    assert!(head.starts_with("HTTP/1.1 404"), "{head}");
}

#[test]
fn modules_of_javascript_are_served_as_javascript() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.mjs"), b"export const a = 1;").unwrap();
    std::fs::write(dir.path().join("b.js"), b"const b = 1;").unwrap();
    let host = voxstrata_devhost::serve(dir.path().to_path_buf(), 0).unwrap();
    for path in ["/a.mjs", "/b.js"] {
        let (head, _) = ask(
            host.port,
            &format!("GET {path} HTTP/1.1\r\nHost: h\r\n\r\n"),
        );
        assert!(
            head.contains("Content-Type: text/javascript"),
            "{path}: {head}"
        );
    }
}

/// A file with a `<file>.cookie` beside it is answered with that cookie set, as a page with a
/// sign-in does; the stand-in of an editor has a page that sets one and a page that lets it go.
#[test]
fn a_file_with_a_cookie_beside_it_sets_the_cookie() {
    let dir = tempfile::tempdir().unwrap();
    voxstrata_devhost::editor::put(dir.path()).unwrap();
    let host = voxstrata_devhost::serve(dir.path().to_path_buf(), 0).unwrap();
    let head = |path: &str| {
        ask(
            host.port,
            &format!("GET {path} HTTP/1.1\r\nHost: h\r\n\r\n"),
        )
        .0
    };
    let cookie = voxstrata_devhost::editor::COOKIE;
    let known = head("/known.html");
    assert!(
        known.contains(&format!("Set-Cookie: {cookie}; Path=/; SameSite=Lax\r\n")),
        "{known}"
    );
    let forgotten = head("/forget.html");
    let name = cookie.split('=').next().unwrap();
    assert!(
        forgotten.contains(&format!("Set-Cookie: {name}=; Path=/; Max-Age=0\r\n")),
        "{forgotten}"
    );
    // the editor's page itself sets none, and the cookie's own file is none to read
    assert!(!head("/").contains("Set-Cookie"), "{}", head("/"));
    assert!(head("/known.html.cookie").starts_with("HTTP/1.1 404"));
}

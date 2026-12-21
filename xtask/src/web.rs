//! `cargo xtask web [--serve <port>]`: build the web app into `<target>/web` (cargo for
//! wasm32-unknown-unknown in the `web-release` profile, fat LTO; then wasm-bindgen, whose
//! version must match the crate's; then wasm-opt where it is installed), and serve it on
//! 127.0.0.1.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn target_dir() -> PathBuf {
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .expect("cargo metadata runs");
    let metadata: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("cargo metadata prints JSON");
    PathBuf::from(
        metadata["target_directory"]
            .as_str()
            .expect("a target directory"),
    )
}

fn run(command: &mut Command) -> bool {
    match command.status() {
        Ok(s) if s.success() => true,
        Ok(s) => {
            eprintln!("{command:?} failed: {s}");
            false
        }
        Err(e) => {
            eprintln!("{command:?} could not start: {e}");
            false
        }
    }
}

/// The page and the workers' scripts, beside the wasm.
const PAGE_FILES: [&str; 4] = [
    "index.html",
    "render-worker.js",
    "decode-worker.js",
    "mesh-worker.js",
];

/// The features the wasm uses (Rust's defaults for wasm32 and SIMD): what wasm-opt may keep.
const WASM_FEATURES: [&str; 7] = [
    "--enable-simd",
    "--enable-bulk-memory",
    "--enable-nontrapping-float-to-int",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "--enable-reference-types",
    "--enable-multivalue",
];

/// Build the web app; its directory.
pub fn build() -> Option<PathBuf> {
    let target = target_dir();
    let out = target.join("web");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    if !run(Command::new(&cargo).args([
        "build",
        "--profile",
        "web-release",
        "--target",
        "wasm32-unknown-unknown",
        "-p",
        "voxstrata-studio-web",
    ])) {
        return None;
    }
    let wasm = target.join("wasm32-unknown-unknown/web-release/voxstrata_studio_web.wasm");
    if !run(Command::new("wasm-bindgen")
        .args(["--target", "web", "--no-typescript", "--out-dir"])
        .arg(&out)
        .arg(&wasm))
    {
        eprintln!(
            "wasm-bindgen is installed with: cargo install wasm-bindgen-cli --version <the wasm-bindgen of Cargo.lock>"
        );
        return None;
    }
    let bg = out.join("voxstrata_studio_web_bg.wasm");
    let optimised = Command::new("wasm-opt")
        .arg("-O3")
        .args(WASM_FEATURES)
        .arg(&bg)
        .arg("-o")
        .arg(&bg)
        .status();
    match optimised {
        Ok(s) if s.success() => println!("wasm-opt -O3: done"),
        Ok(s) => {
            eprintln!("wasm-opt failed: {s}");
            return None;
        }
        Err(_) => println!("wasm-opt is not installed: the wasm is not optimised further"),
    }
    let web = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/voxstrata-studio-web/web");
    for name in PAGE_FILES {
        if let Err(e) = std::fs::copy(web.join(name), out.join(name)) {
            eprintln!("{name}: {e}");
            return None;
        }
    }
    let size = std::fs::metadata(&bg).map_or(0, |m| m.len());
    println!("built {} (wasm {:.1} MB)", out.display(), size as f64 / 1e6);
    Some(out)
}

/// Serve `out` on 127.0.0.1 (`port`, 0: any free one) in the background; the port.
pub fn serve_in_background(out: PathBuf, port: u16) -> std::io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    let port = listener.local_addr()?.port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let out = out.clone();
            std::thread::spawn(move || {
                let _ = answer(stream, &out);
            });
        }
    });
    Ok(port)
}

pub fn web(args: &[String]) -> ExitCode {
    let Some(out) = build() else {
        return ExitCode::FAILURE;
    };
    let serve = args.iter().position(|a| a == "--serve");
    let Some(i) = serve else {
        return ExitCode::SUCCESS;
    };
    let port: u16 = args.get(i + 1).and_then(|p| p.parse().ok()).unwrap_or(8080);
    match serve_in_background(out.clone(), port) {
        Ok(port) => {
            println!("serving {} on http://127.0.0.1:{port}/", out.display());
            loop {
                std::thread::park();
            }
        }
        Err(e) => {
            eprintln!("127.0.0.1:{port}: {e}");
            ExitCode::FAILURE
        }
    }
}

/// What a request asks: its method, its path (without query), and the headers the server
/// heeds.
struct Request {
    method: String,
    path: String,
    range: Option<String>,
    gzip: bool,
}

/// Read the request line and the headers of `reader`.
fn request(reader: &mut impl BufRead) -> std::io::Result<Request> {
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let method = words.next().unwrap_or("GET").to_owned();
    let path = words.next().unwrap_or("/");
    let path = path.split(['?', '#']).next().unwrap_or("/").to_owned();
    let (mut range, mut gzip) = (None, false);
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" {
            break;
        }
        let Some((name, value)) = header.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "range" => range = Some(value.to_owned()),
            "accept-encoding" => gzip = value.split(',').any(|e| e.trim().starts_with("gzip")),
            _ => {}
        }
    }
    Ok(Request {
        method,
        path,
        range,
        gzip,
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

/// `bytes` in a gzip member (deflated, with its CRC-32 and length).
fn gzip(bytes: &[u8]) -> Vec<u8> {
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

/// Answer one GET (or HEAD) with a file of `root` (no listing, nothing outside it). Under
/// `/gzip/` the file is served as a host which compresses does (nginx's `gzip on`): whole
/// files gzipped where the client takes gzip, their `Content-Length` (a HEAD's too) the
/// compressed one; a range of one sent as it is on the disk (206).
fn answer(mut stream: TcpStream, root: &Path) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let asked = request(&mut reader)?;
    let (compressing, path) = match asked.path.strip_prefix("/gzip/") {
        Some(rest) => (true, format!("/{rest}")),
        None => (false, asked.path.clone()),
    };
    let name = if path == "/" {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    let file = root.join(name);
    let inside = !name.split('/').any(|c| c == ".." || c.is_empty());
    let mut headers = String::new();
    let (status, body, kind) = match (inside, std::fs::read(&file)) {
        (true, Ok(body)) => {
            let kind = match file.extension().and_then(|e| e.to_str()) {
                Some("html") => "text/html; charset=utf-8",
                Some("js") => "text/javascript",
                Some("wasm") => "application/wasm",
                Some("json") if compressing => "application/json",
                _ => "application/octet-stream",
            };
            let len = body.len();
            match (compressing, asked.range.as_deref()) {
                (true, Some(range)) => match byte_range(range, len) {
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
                (true, None) if asked.gzip => {
                    headers.push_str("Content-Encoding: gzip\r\nVary: Accept-Encoding\r\n");
                    ("200 OK", gzip(&body), kind)
                }
                _ => ("200 OK", body, kind),
            }
        }
        _ => ("404 Not Found", b"not found".to_vec(), "text/plain"),
    };
    if compressing {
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

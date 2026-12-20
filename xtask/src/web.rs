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

/// Answer one GET with a file of `root` (no listing, nothing outside it).
fn answer(mut stream: TcpStream, root: &Path) -> std::io::Result<()> {
    let mut line = String::new();
    let mut reader = BufReader::new(stream.try_clone()?);
    reader.read_line(&mut line)?;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header == "\r\n" {
            break;
        }
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    let path = path.split(['?', '#']).next().unwrap_or("/");
    let name = if path == "/" {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    let file = root.join(name);
    let inside = !name.split('/').any(|c| c == ".." || c.is_empty());
    let (status, body, kind) = match (inside, std::fs::read(&file)) {
        (true, Ok(body)) => {
            let kind = match file.extension().and_then(|e| e.to_str()) {
                Some("html") => "text/html; charset=utf-8",
                Some("js") => "text/javascript",
                Some("wasm") => "application/wasm",
                _ => "application/octet-stream",
            };
            ("200 OK", body, kind)
        }
        _ => ("404 Not Found", b"not found".to_vec(), "text/plain"),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)
}

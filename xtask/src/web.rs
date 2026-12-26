//! `cargo xtask web [--serve <port>]`: build the web app into `<target>/web` (cargo for
//! wasm32-unknown-unknown in the `web-release` profile, fat LTO; then wasm-bindgen, whose
//! version must match the crate's; then wasm-opt where it is installed), and serve it on
//! 127.0.0.1.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub(crate) fn target_dir() -> PathBuf {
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

/// The page, the `<voxstrata-studio>` element (which another page loads with
/// `<script type="module" src=".../element.js">`) and the workers' scripts, beside the wasm.
const PAGE_FILES: [&str; 7] = [
    "index.html",
    "element.js",
    "render-worker.js",
    "decode-worker.js",
    "mesh-worker.js",
    // a run in the browser: its worker, and the service worker which isolates its page
    "run-worker.js",
    "coi.js",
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

/// Build the web app; its directory (`web` in the target directory).
pub fn build() -> Option<PathBuf> {
    build_into("web")
}

/// Build the web app into `dir` of the target directory; that directory. One is built at a time:
/// checkouts may share the target directory, and each takes the wasm cargo made for it.
pub fn build_into(dir: &str) -> Option<PathBuf> {
    let target = target_dir();
    let out = target.join(dir);
    let lock = std::fs::create_dir_all(&out)
        .and_then(|()| std::fs::File::create(target.join("web.lock")))
        .and_then(|file| file.lock().map(|()| file));
    // (it is held to the end of the build)
    let _lock = match lock {
        Ok(file) => file,
        Err(e) => {
            eprintln!("{}: {e}", target.join("web.lock").display());
            return None;
        }
    };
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
    // voxstrata's live API, which the run worker loads from voxstrata/
    match crate::bundle::put(&target, &out) {
        Ok(how) => println!("voxstrata/: {how}"),
        Err(why) => {
            eprintln!("voxstrata/: {why}");
            return None;
        }
    }
    let size = std::fs::metadata(&bg).map_or(0, |m| m.len());
    println!("built {} (wasm {:.1} MB)", out.display(), size as f64 / 1e6);
    Some(out)
}

/// Serve `out` on 127.0.0.1 (`port`, 0: any free one) in the background
/// ([`voxstrata_devhost::serve`]); the port.
pub fn serve_in_background(out: PathBuf, port: u16) -> std::io::Result<u16> {
    voxstrata_devhost::serve(out, port).map(|served| served.port)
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

//! `cargo xtask web-e2e`: build the web app, serve it, and drive it in headless Chrome
//! (chrome-devtools-axi) through open, scrub, play, probe and pin, with the panels drawn in the
//! render worker; then once more drawn on the page (`?render=main`), the fallback. It fails on
//! a console error, and on a gap above 50 ms between the render worker's frames while the
//! page's thread is blocked for 200 ms, in each of three blocks which load bricks.
//!
//! The checks: `opens_and_draws`, `scrubs_and_plays`, `main_thread_blocks_do_not_stall_the_view`,
//! `a_pin_reads_the_same_value_as_native` (against `values_at`, the native reader),
//! `keys_with_alt_ctrl_or_cmd_are_left_to_the_browser`,
//! `a_lost_device_comes_back_without_a_reload` and `the_fallback_says_where_it_draws`. It prints what `docs/results/m1-web.md` records.
//!
//! Then the runs in the browser ([`run`]): `cargo xtask web-e2e run` runs those alone; and the
//! `<voxstrata-studio>` element's checks ([`element`]) in a page of its own; `cargo xtask
//! web-e2e element` runs those alone.
//!
//! Chrome gets WebGPU flags unless `CHROME_DEVTOOLS_AXI_CHROME_ARGS` says otherwise.

mod builder;
mod editor;
mod element;
mod hcc;
mod opening;
mod png;
mod run;
mod server;
mod session;
mod token;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

use serde_json::Value;

use session::{Ends, Session};

/// The worst gap allowed between two of the render worker's frames, ms.
const MAX_GAP_MS: f64 = 50.0;

/// The shortest time between two frames a display shows, ms (a refresh of 500 Hz).
const SHORTEST_FRAME_MS: f64 = 2.0;

/// The least frames timed while the view turns 1.5 s: 15 fps (60 fps gives 90).
const TURN_FRAMES: usize = 22;

/// egui's double-click delay, ms (`max_double_click_delay`): a click is taken as one only after
/// it.
const DOUBLE_CLICK_MS: u64 = 300;

/// How long the page's thread is blocked, ms.
const BLOCK_MS: f64 = 200.0;

/// How many blocks of the page's thread which loaded bricks it takes to fail: the check passes
/// on the first such block whose worst gap stays within [`MAX_GAP_MS`]. A stall the block causes
/// (the worker's frames waiting on the page's thread, always or only while bricks load) comes
/// back with every block, as long as the block; a frame late from other work on the host does
/// not come back block after block. A block which loaded no brick (its time was read before)
/// counts neither way.
const BLOCK_TRIES: usize = 3;

/// The synthetic field the page opens (`synthetic=256`): edge, levels, times.
const SYNTHETIC: (u32, u32, u32) = (256, 3, 16);

const CHROME_ARGS: &str =
    "--enable-unsafe-webgpu --ignore-gpu-blocklist --enable-features=Vulkan --use-angle=vulkan";

/// The port of the session's browser for the DevTools protocol: the checks which need what
/// chrome-devtools-axi does not say (where downloads go) speak to the browser there. The one
/// `CHROME_DEVTOOLS_AXI_CHROME_ARGS` names (`--remote-debugging-port=`), else a free one,
/// chosen once.
fn debugging_port() -> u16 {
    static PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
    *PORT.get_or_init(|| {
        let named = std::env::var("CHROME_DEVTOOLS_AXI_CHROME_ARGS")
            .ok()
            .and_then(|args| {
                args.split_whitespace()
                    .find_map(|a| a.strip_prefix("--remote-debugging-port=")?.parse().ok())
            });
        named.unwrap_or_else(|| session::free_port().unwrap_or(9333))
    })
}

/// The browser's arguments of this run's session: the environment's
/// (`CHROME_DEVTOOLS_AXI_CHROME_ARGS`) or [`CHROME_ARGS`], with the DevTools protocol's port
/// ([`debugging_port`]) where they name none.
fn chrome_args() -> String {
    with_port(
        std::env::var("CHROME_DEVTOOLS_AXI_CHROME_ARGS").ok(),
        debugging_port(),
    )
}

/// The browser's arguments `given` (else [`CHROME_ARGS`]), with the DevTools protocol's `port`
/// where they name none.
fn with_port(given: Option<String>, port: u16) -> String {
    let args = given.unwrap_or_else(|| CHROME_ARGS.to_owned());
    if args.contains("--remote-debugging-port=") {
        args
    } else {
        format!("{args} --remote-debugging-port={port}")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_run_that_made_no_check_did_not_pass() {
        // (a name that is no check's: `cargo xtask web-e2e builder a_typo`)
        let (said, passed) = super::verdict_of(&[], 0);
        assert!(!passed && said.contains("no check ran"), "{said}");
        let all = ("web-e2e: all checks passed (3)".to_owned(), true);
        assert_eq!(super::verdict_of(&[], 3), all);
        let (said, passed) = super::verdict_of(&["opens".to_owned()], 3);
        assert!(!passed && said.ends_with("failed: opens"), "{said}");
    }

    #[test]
    fn the_browser_is_always_given_a_debugging_port() {
        // the download check speaks to the browser there, whatever the environment asks
        assert_eq!(
            super::with_port(Some("--use-angle=vulkan".into()), 9555),
            "--use-angle=vulkan --remote-debugging-port=9555"
        );
        assert!(super::with_port(None, 9555).ends_with(" --remote-debugging-port=9555"));
        // one named is the one used
        assert_eq!(
            super::with_port(Some("--remote-debugging-port=9444".into()), 9555),
            "--remote-debugging-port=9444"
        );
    }
}

/// Runs chrome-devtools-axi in this run's own session ([`Session`]).
fn axi(args: &[&str]) -> Result<String, String> {
    let out = Session::own()
        .axi(args)
        .env("CHROME_DEVTOOLS_AXI_CHROME_ARGS", chrome_args())
        .output()
        .map_err(|e| format!("chrome-devtools-axi could not start (npx: {e})"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!(
            "chrome-devtools-axi {}: {}{}",
            args.first().unwrap_or(&""),
            text,
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

/// Open `url` in the session's browser: where the browser has lost its page (a session left
/// without one), it is started again and the page opened once more.
fn open(url: &str) -> Result<String, String> {
    let mut tries = 0;
    loop {
        match axi(&["open", url]) {
            Err(why) if why.contains("No page is currently selected") && tries < 2 => {
                tries += 1;
                let _ = axi(&["stop"]);
                std::thread::sleep(Duration::from_secs(1));
            }
            opened => return opened,
        }
    }
}

/// The value of `js` (an expression, or a function) in the page: what it returns, as JSON.
fn eval(js: &str) -> Result<Value, String> {
    // whole: a large result (the window's stats) is otherwise cut short
    let out = axi(&["eval", "--full", js])?;
    let line = out
        .lines()
        .find_map(|l| l.strip_prefix("result: "))
        .ok_or_else(|| format!("no result from {js}: {out}"))?;
    // the result is a JSON string of the value's JSON; a string value is JSON again
    let mut value: Value =
        serde_json::from_str(line).map_err(|e| format!("the result of {js}: {e}"))?;
    for _ in 0..2 {
        match &value {
            Value::String(s) => match serde_json::from_str(s) {
                Ok(v) => value = v,
                Err(_) => break,
            },
            _ => break,
        }
    }
    Ok(value)
}

/// What the window shows (`WebHandle::stats`), once the app runs.
fn stats() -> Result<Value, String> {
    // until Studio starts, `window.studio` is the canvas of that id
    eval("() => typeof window.studio?.stats === 'function' ? window.studio.stats() : 'null'")
}

/// Wait up to `limit` for `ok` to hold of the window's stats; the last stats.
fn wait_for(what: &str, limit: Duration, ok: impl Fn(&Value) -> bool) -> Result<Value, String> {
    let start = Instant::now();
    loop {
        let s = stats()?;
        if ok(&s) {
            return Ok(s);
        }
        if start.elapsed() > limit {
            return Err(format!("{what}: not within {limit:?}; the window: {s}"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The arrows pressed on the view's canvas with Alt, Ctrl or Cmd (each one's event not
/// prevented, the view where it was: its address the same), then a plain one (prevented, the
/// view panned), and Home, which fits it again.
fn browser_keys() -> Result<(), String> {
    let s = stats()?;
    let panel = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
    let (x, y) = centre(panel);
    // the pointer resting on the view, the canvas focused
    point(x, y, false)?;
    let pressed = eval(
        "async () => { const c = document.getElementById('studio'); c.focus(); \
         const press = (key, m) => c.dispatchEvent(new KeyboardEvent('keydown', \
           { key, code: key, bubbles: true, cancelable: true, ...m })); \
         const settle = () => new Promise(r => setTimeout(r, 800)); \
         await settle(); const before = location.href; const prevented = []; \
         for (const [name, m] of [['Alt', { altKey: true }], ['Ctrl', { ctrlKey: true }], \
           ['Cmd', { metaKey: true }]]) \
           for (const key of ['ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown']) \
             if (!press(key, m)) prevented.push(`${name}+${key}`); \
         await settle(); const kept = location.href; \
         const plain = !press('ArrowLeft', {}); await settle(); const panned = location.href; \
         press('Home', {}); await settle(); \
         return { prevented, moved: kept !== before, plain, panned: panned !== kept, before, kept } }",
    )?;
    if pressed["prevented"]
        .as_array()
        .is_none_or(|p| !p.is_empty())
    {
        return Err(format!("the browser's keys were prevented: {pressed}"));
    }
    if pressed["moved"] != false {
        return Err(format!("the browser's keys moved the view: {pressed}"));
    }
    if pressed["plain"] != true || pressed["panned"] != true {
        return Err(format!("a plain arrow should be the view's: {pressed}"));
    }
    Ok(())
}

fn device_loss() -> Result<(), String> {
    let before = wait_for("the view rests", Duration::from_secs(60), settled)?;
    let uploads = before["uploads"].as_u64().unwrap_or(0);
    eval("() => { window.studio.lose_device(); return 'null' }")?;
    let after = wait_for("the view comes back", Duration::from_secs(60), |s| {
        settled(s) && s["uploads"].as_u64().unwrap_or(0) > uploads
    })?;
    if after["worker"] == true && after["render_note"].is_null() {
        Ok(())
    } else {
        Err(format!("the worker should draw again: {after}"))
    }
}

/// A pointer gesture at (x, y), sent where the browser's hit-testing sends a user's (over the
/// panels, eframe's input element in front of egui's canvas): a move, and a click when `click`.
fn pointer_js(x: f64, y: f64, click: bool) -> String {
    format!(
        "const c = document.elementFromPoint({x}, {y}) ?? document.getElementById('studio');
         const at = {{ clientX: {x}, clientY: {y}, bubbles: true, pointerId: 1, pointerType: 'mouse', isPrimary: true }};
         c.dispatchEvent(new PointerEvent('pointermove', at));
         c.dispatchEvent(new MouseEvent('mousemove', at));
         if ({click}) {{
           c.dispatchEvent(new PointerEvent('pointerdown', {{ ...at, button: 0, buttons: 1 }}));
           c.dispatchEvent(new PointerEvent('pointerup', {{ ...at, button: 0, buttons: 0 }}));
         }}"
    )
}

fn point(x: f64, y: f64, click: bool) -> Result<(), String> {
    eval(&format!(
        "() => {{ {} ; return 1 }}",
        pointer_js(x, y, click)
    ))
    .map(|_| ())
}

fn rect(v: &Value) -> Option<[f64; 4]> {
    let a = v.as_array()?;
    Some([
        a.first()?.as_f64()?,
        a.get(1)?.as_f64()?,
        a.get(2)?.as_f64()?,
        a.get(3)?.as_f64()?,
    ])
}

/// The x of time `index` of `n` on the timeline's rail, and its y.
fn rail_at(s: &Value, index: usize, n: usize) -> Result<(f64, f64), String> {
    let [x0, y0, x1, y1] = rect(&s["places"]["rail"]).ok_or("no timeline")?;
    let x = x0 + (x1 - x0) * index as f64 / (n.max(2) - 1) as f64;
    Ok((x, 0.5 * (y0 + y1)))
}

fn centre(r: [f64; 4]) -> (f64, f64) {
    (0.5 * (r[0] + r[2]), 0.5 * (r[1] + r[3]))
}

fn settled(s: &Value) -> bool {
    s["settled"] == true
}

/// The console's errors (the page's and its workers').
fn console_errors() -> Result<Vec<String>, String> {
    let out = axi(&["console", "--type", "error"])?;
    Ok(out
        .lines()
        .filter(|l| l.trim_start().starts_with("msgid="))
        .map(|l| l.trim().to_owned())
        .collect())
}

/// What the run measured, for `docs/results/m1-web.md`.
#[derive(Default, Debug)]
struct Measured {
    adapter: String,
    open_s: f64,
    bricks: u64,
    block_gap_ms: f64,
    /// The worst gap of each block made, ms, with the bricks uploaded meanwhile (the last
    /// within [`MAX_GAP_MS`] where one is).
    block_gaps_ms: Vec<(f64, u64)>,
    calm_gap_ms: f64,
    block_bricks: u64,
    main_open_s: f64,
    main_bricks: u64,
    seek_ms: f64,
    seek_bricks: u64,
    main_seek_ms: f64,
    main_seek_bricks: u64,
    /// The volume of the vessel store orbited: the canvas (px), and its frames' median and
    /// 95th percentile, ms.
    orbit_px: [f64; 2],
    orbit_ms: [f64; 2],
    /// The vessel store's 3D cutaway with its vessel trees, flow lines and pressure lines,
    /// orbited at 1440p: its frames' median and 95th percentile, ms.
    perfusion_ms: [f64; 2],
    /// The canvas the perfusion orbit drew, px.
    perfusion_px: [f64; 2],
    /// The cube's geometry (its trees as tubes, its terminals as points) orbited at 1440p: the
    /// canvas (px), and its frames' median and 95th percentile, ms.
    geometry_px: [f64; 2],
    geometry_ms: [f64; 2],
}

/// Says that the check `name` is left out, and `why`: a check that does not run is never silent.
fn skipped(name: &str, why: &str) {
    println!("skip {name}: {why}");
}

/// How many checks this run made.
static CHECKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn check(name: &str, result: Result<(), String>, failed: &mut Vec<String>) {
    CHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    match result {
        Ok(()) => println!("ok   {name}"),
        Err(why) => {
            println!("FAIL {name}: {why}");
            failed.push(name.to_owned());
        }
    }
}

/// What a run serves, a directory of its own: it is gone with the run, but for the pictures, which
/// go to `web-e2e` in the target directory (those of the run that ended last).
struct Served(PathBuf);

impl Drop for Served {
    fn drop(&mut self) {
        let is_picture = |file: &std::fs::DirEntry| {
            let name = file.file_name();
            let name = name.to_string_lossy();
            name.starts_with("e2e-") && name.ends_with(".png")
        };
        let pictures_in = |dir: &Path| {
            let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
            files.filter(is_picture).collect::<Vec<_>>()
        };
        if let Some(kept) = self.0.parent() {
            // (those of the run before: one that this run did not take would be looked at as its own)
            for old in pictures_in(kept) {
                let _ = std::fs::remove_file(old.path());
            }
            for picture in pictures_in(&self.0) {
                let _ = std::fs::rename(picture.path(), kept.join(picture.file_name()));
            }
        }
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("{}: {e}", self.0.display());
        }
    }
}

/// `cargo xtask web-e2e [element [<name>] | run | builder [<name>] | hcc [<name>]]`: every check, or the element's,
/// the runs' or the HCC demo's alone (those whose name holds `<name>`, where it is given).
pub fn web_e2e(args: &[String]) -> ExitCode {
    let only_element = args.iter().any(|a| a == "element");
    let only_runs = args.iter().any(|a| a == "run");
    let only_hcc = args.iter().any(|a| a == "hcc");
    // (the checks write into what is served: each run has that of its own too)
    let own = format!("web-e2e/{}", Session::own().name());
    session::sweep(
        &crate::web::target_dir().join("web-e2e"),
        std::time::SystemTime::now(),
    );
    let Some(out) = crate::web::build_into(&own) else {
        return ExitCode::FAILURE;
    };
    let _served = Served(out.clone());
    let port = match crate::web::serve_in_background(out.clone(), 0) {
        Ok(port) => port,
        Err(e) => {
            eprintln!("serving: {e}");
            return ExitCode::FAILURE;
        }
    };
    let base = format!("http://127.0.0.1:{port}/");
    let mut m = Measured::default();
    let mut failed = Vec::new();
    let _browser = Ends(Session::own());
    if only_hcc {
        // `hcc <part of a check's name>`: that check alone
        let only = args
            .iter()
            .skip_while(|a| *a != "hcc")
            .nth(1)
            .map(String::as_str);
        let result = hcc::checks(&base, &out, &mut failed, only);
        if let Err(why) = result {
            println!("FAIL the checks stopped: {why}");
            failed.push("hcc".to_owned());
        }
        return verdict(&failed);
    }
    if args.iter().any(|a| a == "opening") {
        // `opening <part of a check's name>`: those checks alone
        let only = args
            .iter()
            .skip_while(|a| *a != "opening")
            .nth(1)
            .map(String::as_str);
        let result = opening::checks(&base, &out, &mut failed, only);
        if let Err(why) = result {
            println!("FAIL the checks stopped: {why}");
            failed.push("opening".to_owned());
        }
        return verdict(&failed);
    }
    if args.iter().any(|a| a == "builder") {
        // `builder <part of a check's name>`: those checks alone
        let only = args.iter().skip_while(|a| *a != "builder").nth(1);
        let result = builder::checks(&base, &out, &mut failed, only.map(String::as_str));
        if let Err(why) = result {
            println!("FAIL the checks stopped: {why}");
            failed.push("builder".to_owned());
        }
        return verdict(&failed);
    }
    if only_runs {
        // `run <part of a check's name>`: those checks alone
        let only = args
            .iter()
            .skip_while(|a| *a != "run")
            .nth(1)
            .map(String::as_str);
        let result = run::checks(&base, &out, &mut failed, only);
        if let Err(why) = result {
            println!("FAIL the checks stopped: {why}");
            failed.push("run".to_owned());
        }
        return verdict(&failed);
    }
    // `element <part of a check's name>`: that check alone
    let only = args
        .iter()
        .skip_while(|a| *a != "element")
        .nth(1)
        .map(String::as_str);
    if only.is_none_or(|o| "the_elements_wasm_tests_pass_in_chrome".contains(o)) {
        check(
            "the_elements_wasm_tests_pass_in_chrome",
            wasm_tests(),
            &mut failed,
        );
    }
    let result = if only_element {
        Ok(())
    } else {
        drive(&base, &out, &mut m, &mut failed)
            .and_then(|()| opening::checks(&base, &out, &mut failed, None))
            .and_then(|()| builder::checks(&base, &out, &mut failed, None))
            .and_then(|()| run::checks(&base, &out, &mut failed, None))
    };
    let result = result.and_then(|()| element::checks(&base, &out, &mut failed, only));
    if let Err(why) = result {
        println!("FAIL the run stopped: {why}");
        failed.push("run".to_owned());
    }
    if only_element {
        return verdict(&failed);
    }
    println!();
    println!("adapter: {}", m.adapter);
    println!(
        "open to settled (worker): {:.2} s, {} bricks, {:.0} bricks/s",
        m.open_s,
        m.bricks,
        m.bricks as f64 / m.open_s.max(1e-3)
    );
    println!(
        "open to settled (page): {:.2} s, {} bricks, {:.0} bricks/s",
        m.main_open_s,
        m.main_bricks,
        m.main_bricks as f64 / m.main_open_s.max(1e-3)
    );
    let rate = |ms: f64, bricks: u64| bricks as f64 / (ms / 1000.0).max(1e-3);
    println!(
        "a seek (worker): {:.0} ms, {} bricks, {:.0} bricks/s",
        m.seek_ms,
        m.seek_bricks,
        rate(m.seek_ms, m.seek_bricks)
    );
    println!(
        "a seek (page): {:.0} ms, {} bricks, {:.0} bricks/s",
        m.main_seek_ms,
        m.main_seek_bricks,
        rate(m.main_seek_ms, m.main_seek_bricks)
    );
    println!(
        "worker frame gaps: {:.1} ms at rest, {:.1} ms with the page blocked {BLOCK_MS} ms ({} bricks uploaded meanwhile); blocks made: {}",
        m.calm_gap_ms,
        m.block_gap_ms,
        m.block_bricks,
        m.block_gaps_ms
            .iter()
            .map(|(g, b)| format!("{g:.1} ms ({b} bricks)"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if m.orbit_ms[0] > 0.0 {
        println!(
            "the volume of a mesh orbited (worker, {:.0} x {:.0} px): frames {:.1} ms median ({:.0} fps), {:.1} ms p95",
            m.orbit_px[0],
            m.orbit_px[1],
            m.orbit_ms[0],
            1000.0 / m.orbit_ms[0],
            m.orbit_ms[1]
        );
    }
    if m.perfusion_ms[0] > 0.0 {
        println!(
            "the vessel trees, flow lines and pressure lines of a mesh orbited (worker, {:.0} x {:.0} px): frames {:.1} ms median ({:.0} fps), {:.1} ms p95",
            m.perfusion_px[0],
            m.perfusion_px[1],
            m.perfusion_ms[0],
            1000.0 / m.perfusion_ms[0],
            m.perfusion_ms[1]
        );
    }
    if m.geometry_ms[0] > 0.0 {
        println!(
            "a cube's geometry, its trees and terminal points, orbited (worker, {:.0} x {:.0} px): frames {:.1} ms median ({:.0} fps), {:.1} ms p95",
            m.geometry_px[0],
            m.geometry_px[1],
            m.geometry_ms[0],
            1000.0 / m.geometry_ms[0],
            m.geometry_ms[1]
        );
    }
    verdict(&failed)
}

/// What the run says of its checks `failed`, and its exit.
fn verdict(failed: &[String]) -> ExitCode {
    let (said, passed) = verdict_of(failed, CHECKS.load(std::sync::atomic::Ordering::Relaxed));
    println!("{said}");
    match passed {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    }
}

/// What a run of `checks` checks says, of which `failed` did, and whether it passed. A run that
/// made no check did not pass: the name it was asked for is no check's.
fn verdict_of(failed: &[String], checks: usize) -> (String, bool) {
    if !failed.is_empty() {
        return (format!("web-e2e: failed: {}", failed.join(", ")), false);
    }
    match checks {
        0 => {
            let said = "web-e2e: no check ran: no check's name holds what was asked for";
            (said.to_owned(), false)
        }
        _ => (format!("web-e2e: all checks passed ({checks})"), true),
    }
}

/// the_elements_wasm_tests_pass_in_chrome: the element's wasm-bindgen tests
/// (`crates/voxstrata-studio-web/tests/element.rs`) in headless Chrome, through chromedriver
/// (`CHROMEDRIVER`, else one on the `PATH`, else the one of the Chrome installed, fetched once
/// into the target directory) and wasm-bindgen-test-runner (`.cargo/config.toml`).
fn wasm_tests() -> Result<(), String> {
    let driver = chromedriver()?;
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args([
            "test",
            "--locked",
            "--target",
            "wasm32-unknown-unknown",
            "-p",
            "voxstrata-studio-web",
            "--test",
            "element",
        ])
        .env("CHROMEDRIVER", &driver)
        .output()
        .map_err(|e| format!("cargo test: {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let result = text
        .lines()
        .find(|l| l.starts_with("test result:"))
        .unwrap_or_default()
        .to_owned();
    if out.status.success() && result.starts_with("test result: ok") {
        println!("     {result}");
        Ok(())
    } else {
        let mut failed: Vec<&str> = text
            .lines()
            .filter(|l| l.contains("FAILED") || l.contains("panicked") || l.starts_with("error"))
            .take(12)
            .collect();
        if failed.is_empty() {
            // (it ended without a result, as where the driver or the browser did not start: its
            // last lines say why)
            let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
            failed = lines[lines.len().saturating_sub(12)..].to_vec();
        }
        Err(format!("{result} {} {failed:?}", out.status))
    }
}

/// The chromedriver of the Chrome installed: `CHROMEDRIVER`, else `chromedriver` on the `PATH`,
/// else the one of `google-chrome --version`, fetched (by `@puppeteer/browsers`) once into the
/// target directory.
fn chromedriver() -> Result<String, String> {
    if let Ok(driver) = std::env::var("CHROMEDRIVER")
        && !driver.is_empty()
    {
        return Ok(driver);
    }
    if Command::new("chromedriver")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return Ok("chromedriver".to_owned());
    }
    let version = Command::new("google-chrome")
        .arg("--version")
        .output()
        .map_err(|e| format!("google-chrome --version: {e}"))?;
    let version = String::from_utf8_lossy(&version.stdout)
        .split_whitespace()
        .last()
        .unwrap_or_default()
        .to_owned();
    let into = crate::web::target_dir().join("chromedriver");
    let fetched = Command::new("npx")
        .args(["-y", "@puppeteer/browsers", "install"])
        .arg(format!("chromedriver@{version}"))
        .arg("--path")
        .arg(&into)
        .output()
        .map_err(|e| format!("npx @puppeteer/browsers: {e}"))?;
    // "chromedriver@<version> <path>"
    String::from_utf8_lossy(&fetched.stdout)
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix(&format!("chromedriver@{version} ")))
        .map(|path| path.trim().to_owned())
        .ok_or_else(|| {
            format!(
                "no chromedriver {version}: {}",
                String::from_utf8_lossy(&fetched.stderr)
            )
        })
}

fn drive(base: &str, out: &Path, m: &mut Measured, failed: &mut Vec<String>) -> Result<(), String> {
    open(&format!("{base}?synthetic={}", SYNTHETIC.0))?;
    let start = Instant::now();

    // opens_and_draws: the panels drawn in the worker, every brick of the view read
    let opened = wait_for("the window opens", Duration::from_secs(60), |s| {
        s["store"].is_string()
    });
    let opened = opened.and_then(|_| {
        wait_for("the view settles", Duration::from_secs(120), |s| {
            settled(s) && s["uploads"].as_u64().unwrap_or(0) > 0
        })
    });
    let first = match opened {
        Ok(s) => {
            m.open_s = start.elapsed().as_secs_f64();
            m.bricks = s["uploads"].as_u64().unwrap_or(0);
            let worker = s["worker"] == true && s["render_note"].is_null();
            check(
                "opens_and_draws",
                if worker {
                    Ok(())
                } else {
                    Err(format!("the panels are not drawn in the worker: {s}"))
                },
                failed,
            );
            s
        }
        Err(why) => {
            check("opens_and_draws", Err(why.clone()), failed);
            return Err(why);
        }
    };
    m.adapter = eval(
        "async () => { const i = (await navigator.gpu.requestAdapter())?.info; \
         return i ? `${i.vendor} ${i.architecture} ${i.description}`.trim() : '' }",
    )
    .ok()
    .and_then(|v| v.as_str().map(str::to_owned))
    .unwrap_or_default();
    let _ = axi(&["screenshot", &out.join("e2e-opened.png").to_string_lossy()]);
    let n = SYNTHETIC.2 as usize;

    // scrubs_and_plays: a click on the rail seeks, the play button plays and pauses
    check("scrubs_and_plays", scrub_and_play(&first, n, m), failed);

    // main_thread_blocks_do_not_stall_the_view: a seek (bricks to load), then the page blocks
    check(
        "main_thread_blocks_do_not_stall_the_view",
        blocks(n, m),
        failed,
    );

    // a_pin_reads_the_same_value_as_native: probe and pin the first panel's centre
    check("a_pin_reads_the_same_value_as_native", pin(), failed);
    let _ = axi(&["screenshot", &out.join("e2e-pinned.png").to_string_lossy()]);

    // keys_with_alt_ctrl_or_cmd_are_left_to_the_browser: an arrow with one of them pressed on
    // the view is neither prevented nor taken by it; a plain arrow is the view's
    check(
        "keys_with_alt_ctrl_or_cmd_are_left_to_the_browser",
        browser_keys(),
        failed,
    );

    // a_lost_device_comes_back_without_a_reload: the worker's device is lost (as where a tab is
    // put away); it comes back on a new one and reads the view's bricks again
    check(
        "a_lost_device_comes_back_without_a_reload",
        device_loss(),
        failed,
    );
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-recovered.png").to_string_lossy(),
    ]);

    webgpu_takes_everything("the worker's", failed)?;
    let errors = console_errors()?;
    check(
        "no_console_errors",
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        },
        failed,
    );

    // the_fallback_says_where_it_draws: drawn on the page, decoded in the pool
    open(&format!("{base}?synthetic={}&render=main", SYNTHETIC.0))?;
    let start = Instant::now();
    let fallback = wait_for("the page's view settles", Duration::from_secs(120), |s| {
        s["store"].is_string() && settled(s) && s["uploads"].as_u64().unwrap_or(0) > 0
    })
    .and_then(|s| {
        m.main_open_s = start.elapsed().as_secs_f64();
        m.main_bricks = s["uploads"].as_u64().unwrap_or(0);
        (m.main_seek_ms, m.main_seek_bricks) =
            seek_timed(SYNTHETIC.2 as usize / 2, SYNTHETIC.2 as usize)?;
        let note = s["render_note"].as_str() == Some("rendering on the main thread");
        // egui draws its text in its canvas: the note is checked as the window holds it
        if s["worker"] == false && note {
            Ok(())
        } else {
            Err(format!("the page should draw and say so: {s}"))
        }
    });
    check("the_fallback_says_where_it_draws", fallback, failed);
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-fallback.png").to_string_lossy(),
    ]);
    webgpu_takes_everything("the page's", failed)?;
    let errors = console_errors()?;
    check(
        "no_console_errors_in_the_fallback",
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        },
        failed,
    );
    check(
        "a_geometry_store_opens_and_draws",
        geometry(base, out, m),
        failed,
    );
    check("a_slide_draws_under_a_store", slide(base, out), failed);
    check(
        "a_page_left_lets_its_workers_go_and_is_loaded_again_on_return_and_a_links_theme_shows",
        back_and_forth(base, out),
        failed,
    );
    check(
        "a_token_store_opens_again_after_a_reload_and_back_and_forward",
        a_token_store_back_and_forth(base),
        failed,
    );
    check(
        "a_store_opened_from_the_form_is_in_the_url_and_a_reload_shows_it",
        store_from_the_form(base),
        failed,
    );
    check(
        "a_token_typed_for_a_servers_list_is_kept_for_a_reload_back_goes_to_the_list_and_a_refused_store_shows_its_servers_list",
        a_token_typed_for_a_server(base, out),
        failed,
    );
    check("a_mesh_is_made_in_its_worker", mesh(base, out), failed);
    if Path::new(VESSELS).exists() {
        check(
            "a_mesh_worker_which_hangs_is_started_again",
            mesh_restart(out),
            failed,
        );
        check(
            "a_mesh_worker_busy_but_alive_is_not_started_again",
            mesh_busy(),
            failed,
        );
        check(
            "a_mesh_worker_which_stops_while_idle_is_given_the_store_again",
            mesh_stopped_idle(out),
            failed,
        );
        check(
            "a_mesh_worker_alive_but_never_answering_is_asked_again_then_fails",
            mesh_capped(out),
            failed,
        );
        check(
            "a_mesh_worker_which_stops_twice_fails_what_it_was_asked_twice_and_says_so",
            mesh_stopped_twice(out),
            failed,
        );
        check(
            "the_volume_of_a_mesh_is_drawn_from_bricks_its_worker_makes",
            mesh_volume(base, out),
            failed,
        );
        check(
            "a_mesh_worker_which_hangs_making_bricks_is_started_again",
            mesh_volume_restart(out),
            failed,
        );
        check(
            "the_volume_of_a_mesh_orbits_at_1440p",
            mesh_volume_orbit(m),
            failed,
        );
        check("a_drag_orbits_the_view", drag_orbits(out), failed);
        check(
            "the_probe_reads_a_mesh_and_a_pin_s_course_appears",
            mesh_probe(out),
            failed,
        );
        check(
            "the_perfusion_and_the_vessels_of_a_mesh_are_drawn",
            mesh_flow(base, out, m),
            failed,
        );
    } else {
        // (each check that the vessel store carries, by its name)
        for name in [
            "a_mesh_worker_which_hangs_is_started_again",
            "a_mesh_worker_busy_but_alive_is_not_started_again",
            "a_mesh_worker_which_stops_while_idle_is_given_the_store_again",
            "a_mesh_worker_alive_but_never_answering_is_asked_again_then_fails",
            "a_mesh_worker_which_stops_twice_fails_what_it_was_asked_twice_and_says_so",
            "the_volume_of_a_mesh_is_drawn_from_bricks_its_worker_makes",
            "a_mesh_worker_which_hangs_making_bricks_is_started_again",
            "the_volume_of_a_mesh_orbits_at_1440p",
            "a_drag_orbits_the_view",
            "the_probe_reads_a_mesh_and_a_pin_s_course_appears",
            "the_perfusion_and_the_vessels_of_a_mesh_are_drawn",
        ] {
            skipped(name, &format!("no vessel store at {VESSELS}"));
        }
    }
    Ok(())
}

/// the_perfusion_and_the_vessels_of_a_mesh_are_drawn: the vessel store opened again, its
/// pressure lines, arrows and flow lines drawn on the 2D cut, made in the mesh worker; in 3D,
/// its vessel trees and its flow lines; nothing fails, the console has no errors.
fn mesh_flow(base: &str, out: &Path, m: &mut Measured) -> Result<(), String> {
    open(&format!("{base}?store={base}vessels.zarr"))?;
    wait_for("the mesh's cut is drawn", Duration::from_secs(120), |s| {
        s["store"].is_string() && settled(s) && s["surfaces"].as_u64().unwrap_or(0) > 0
    })?;
    eval("() => { window.studio.show_flow(); return 1 }")?;
    let drawn = |s: &Value, k: usize| s["flow_drawn"][k].as_u64().unwrap_or(0);
    let s = wait_for(
        "the perfusion is drawn on the cut",
        Duration::from_secs(180),
        |s| settled(s) && drawn(s, 0) > 0 && drawn(s, 1) > 0,
    )?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-mesh-flow.png").to_string_lossy(),
    ]);
    if s["mesh_failed"] != 0 {
        return Err(format!("a piece of the perfusion failed: {s}"));
    }
    let three_d = eval(
        "() => { const s = JSON.parse(window.studio.stats()); const [x0, y0, x1, y1] = s.places.view_toggles[0]; return [x1 - (x1 - x0) / 4, (y0 + y1) / 2] }",
    )?;
    point(
        three_d[0].as_f64().unwrap_or(0.0),
        three_d[1].as_f64().unwrap_or(0.0),
        true,
    )?;
    let s = wait_for(
        "the vessel trees and the flow lines are drawn in 3D",
        Duration::from_secs(180),
        |s| settled(s) && s["tubes_drawn"].as_u64().unwrap_or(0) > 0 && drawn(s, 0) > 0,
    )?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-mesh-vessels.png").to_string_lossy(),
    ]);
    (m.perfusion_px, m.perfusion_ms) = orbited_frames()?;
    let mut refused = webgpu_refusals()?;
    refused.extend(gpu_errors()?);
    refused.extend(console_errors()?);
    if refused.is_empty() && s["failed"] == 0 && s["mesh_failed"] == 0 {
        Ok(())
    } else {
        Err(format!("{refused:?} {s}"))
    }
}

/// the_volume_of_a_mesh_is_drawn_from_bricks_its_worker_makes: the vessel store opened again
/// (its link made by [`mesh`]) and shown in 3D, the Volume tab draws its volume, the bricks
/// resampled in the mesh worker and sent to the render worker; nothing fails, the console has no
/// error, and WebGPU refuses nothing.
fn mesh_volume(base: &str, out: &Path) -> Result<(), String> {
    open(&format!("{base}?store={base}vessels.zarr"))?;
    wait_for("the mesh's cut is drawn", Duration::from_secs(120), |s| {
        s["store"].is_string() && settled(s) && s["surfaces"].as_u64().unwrap_or(0) > 0
    })?;
    let three_d = eval(
        "() => { const s = JSON.parse(window.studio.stats()); const [x0, y0, x1, y1] = s.places.view_toggles[0]; return [x1 - (x1 - x0) / 4, (y0 + y1) / 2] }",
    )?;
    point(
        three_d[0].as_f64().unwrap_or(0.0),
        three_d[1].as_f64().unwrap_or(0.0),
        true,
    )?;
    let s = wait_for("the 3D view is drawn", Duration::from_secs(120), |s| {
        settled(s) && rect(&s["places"]["modes"]).is_some_and(|r| r[2] > r[0])
    })?;
    let tabs = rect(&s["places"]["modes"]).ok_or(format!("no 3D modes' tabs: {s}"))?;
    let (x, y) = (
        tabs[2] - (tabs[2] - tabs[0]) / 6.0,
        (tabs[1] + tabs[3]) / 2.0,
    );
    point(x, y, true)?;
    let s = wait_for(
        "the mesh's volume is drawn",
        Duration::from_secs(180),
        |s| settled(s) && s["atlas"][0].as_u64().unwrap_or(0) > 0,
    )?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-mesh-volume.png").to_string_lossy(),
    ]);
    let mut refused = webgpu_refusals()?;
    refused.extend(gpu_errors()?);
    refused.extend(console_errors()?);
    if refused.is_empty() && s["failed"] == 0 && s["mesh_failed"] == 0 {
        Ok(())
    } else {
        Err(format!("{refused:?} {s}"))
    }
}

/// The geometry stores of voxstrata-io's tests (`voxstrata import`'s, of geometry/1).
const GEOMETRY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/voxstrata-io/tests/data"
);

/// The geometry stores of voxstrata-io's tests (the cube's, the slide's) served beside the app.
fn link_geometries(out: &Path) -> Result<(), String> {
    for name in ["geometry-cube-quad.zarr", "geometry-slide-field.zarr"] {
        let link = out.join(name);
        let _ = std::fs::remove_file(&link);
        #[cfg(unix)]
        std::os::unix::fs::symlink(Path::new(GEOMETRY).join(name), &link)
            .map_err(|e| format!("{}: {e}", link.display()))?;
    }
    Ok(())
}

/// a_geometry_store_opens_and_draws: the cube's geometry opened alone over HTTP
/// (`?store=`), its trees drawn as tubes and its terminals as points in the render worker,
/// orbited at 1440p (its frames measured); the slide's geometry alone, its first raster drawn
/// as an image plane under its areas' outlines and its chains; nothing fails, the console has
/// no error.
fn geometry(base: &str, out: &Path, m: &mut Measured) -> Result<(), String> {
    link_geometries(out)?;
    let drawn = |s: &Value, kind: &str| s["geometry_drawn"][0][kind].as_u64().unwrap_or(0);
    open(&format!("{base}?store={base}geometry-cube-quad.zarr"))?;
    let s = wait_for(
        "the cube's geometry is drawn",
        Duration::from_secs(120),
        |s| s["geometry"].is_string() && settled(s) && drawn(s, "points") > 0,
    )?;
    if s["worker"] != true || drawn(&s, "tubes") != 1 || drawn(&s, "points") != 1 {
        return Err(format!(
            "the trees and terminals should be drawn in the worker: {s}"
        ));
    }
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-geometry-cube.png").to_string_lossy(),
    ]);
    let (px, ms) = orbited_frames()?;
    m.geometry_px = px;
    m.geometry_ms = ms;
    open(&format!("{base}?store={base}geometry-slide-field.zarr"))?;
    let s = wait_for(
        "the slide's geometry is drawn",
        Duration::from_secs(120),
        |s| s["geometry"].is_string() && settled(s) && s["uploads"].as_u64().unwrap_or(0) > 0,
    )?;
    // the raster's bricks read again in the worker (its raster alone); over it the 2 area
    // tags outlined, not filled (its colours read true), and 6 chain tags
    if drawn(&s, "lines") != 8 || drawn(&s, "areas") != 0 || s["failed"] != 0 {
        return Err(format!(
            "the raster, the areas' outlines (no fills) and the chains should be drawn: {s}"
        ));
    }
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-geometry-slide.png").to_string_lossy(),
    ]);
    let mut refused = webgpu_refusals()?;
    refused.extend(gpu_errors()?);
    refused.extend(console_errors()?);
    if refused.is_empty() {
        Ok(())
    } else {
        Err(format!("{refused:?}"))
    }
}

/// Write the slide fixture `fixture` of voxstrata-io's tests at `dir` (by its example).
fn write_slide(fixture: &str, dir: &Path) -> Result<(), String> {
    write_fixture("write_slide", &[fixture], dir)
}

/// Write a small voxel result without a geometry at `dir` (by voxstrata-io's example).
fn write_voxels(dir: &Path) -> Result<(), String> {
    write_fixture("write_voxels", &[], dir)
}

/// Run voxstrata-io's `example`, which writes a store of its tests at `dir`: its `args`, then
/// `dir`.
fn write_fixture(example: &str, args: &[&str], dir: &Path) -> Result<(), String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "run",
            "-q",
            "-p",
            "voxstrata-io",
            "--features",
            "testing",
            "--example",
            example,
            "--",
        ])
        .args(args)
        .arg(dir)
        .output()
        .map_err(|e| format!("{example}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{example} {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

/// a_slide_draws_under_a_store: a slide of the size of the slide fields' (marked where the
/// field of the slide's geometry lies) opened under that geometry over HTTP (`slide=` beside
/// the geometry's `?store=`), named as the slide of the geometry's frame: its tiles read (in the decode
/// pool) and drawn in the render worker, none failing; once as Zarr v2 from a plain host, once
/// as Zarr v3 in shards from a host which gzips what it sends whole (each shard's index read
/// by a suffix range); nothing fails, the console has no error, WebGPU refuses nothing.
fn slide(base: &str, out: &Path) -> Result<(), String> {
    let name = "mouse_apap_281mg_m1_he.zarr";
    write_slide("marked.zarr", &out.join(name))?;
    std::fs::create_dir_all(out.join("v3")).map_err(|e| format!("{}: {e}", out.display()))?;
    write_slide("marked-v3.zarr", &out.join("v3").join(name))?;
    for (slide, shot) in [
        (format!("{base}{name}"), "e2e-slide.png"),
        (format!("{base}gzip/v3/{name}"), "e2e-slide-gzip.png"),
    ] {
        open(&format!(
            "{base}?store={base}geometry-slide-field.zarr&slide={slide}"
        ))?;
        let s = wait_for(
            "the slide is drawn under the geometry",
            Duration::from_secs(120),
            |s| {
                settled(s)
                    && s["geometry"].is_string()
                    && s["slide"]["tiles"].as_u64().unwrap_or(0) > 0
            },
        )?;
        let _ = axi(&["screenshot", &out.join(shot).to_string_lossy()]);
        if s["worker"] != true
            || s["slide"]["name"] != "mouse_apap_281mg_m1_he"
            || s["slide"]["tiles_failed"] != 0
            || s["failed"] != 0
        {
            return Err(format!(
                "the slide {slide} should be drawn in the worker, no tile failing: {s}"
            ));
        }
        // the browser logs each 404 as an error: a chunk not written (read as the fill value,
        // the slide being sparse) and the look for the metadata of the other Zarr version are
        // a slide's own; a tile which could not be read is counted above
        let mut refused = webgpu_refusals()?;
        refused.extend(gpu_errors()?);
        refused.extend(
            console_errors()?
                .into_iter()
                .filter(|e| !e.contains("status of 404")),
        );
        if !refused.is_empty() {
            return Err(format!("{slide}: {refused:?}"));
        }
    }
    Ok(())
}

/// The vessel store of the examples (3D, 553k tetrahedra), opened where it is present.
const VESSELS: &str =
    "/datam2/workspaces/voxstrata-examples/example-vessels-ged-308f3c9/run/result.zarr";

/// What WebGPU says in the console of a shader module or a pipeline it refused (a warning of
/// Chrome's, or a validation error wgpu reports).
const REFUSALS: &[&str] = &[
    "WGSL",
    "Tint",
    "Invalid",
    "ShaderModule",
    "Pipeline",
    "Validation Error",
    "GPUValidationError",
];

/// The errors of the devices of the page and of its workers which nothing caught.
fn gpu_errors() -> Result<Vec<String>, String> {
    Ok(stats()?["gpu_errors"]
        .as_array()
        .map(|e| e.iter().map(ToString::to_string).collect())
        .unwrap_or_default())
}

/// The console's warnings and errors of WebGPU: a shader module or a pipeline it refused.
fn webgpu_refusals() -> Result<Vec<String>, String> {
    let mut refused = Vec::new();
    for kind in ["warn", "error"] {
        let out = axi(&["console", "--type", kind])?;
        refused.extend(
            out.lines()
                .filter(|l| REFUSALS.iter().any(|r| l.contains(r)))
                .map(|l| l.trim().to_owned()),
        );
    }
    Ok(refused)
}

/// webgpu_takes_every_shader_and_pipeline (of the page `page`): WebGPU refused no shader
/// module and no pipeline, on the page or in its workers (whose devices' errors the page keeps:
/// a worker's console is not the page's).
fn webgpu_takes_everything(page: &str, failed: &mut Vec<String>) -> Result<(), String> {
    let mut refused = webgpu_refusals()?;
    refused.extend(gpu_errors()?);
    check(
        &format!("webgpu_takes_every_shader_and_pipeline ({page})"),
        if refused.is_empty() {
            Ok(())
        } else {
            Err(refused.join("; "))
        },
        failed,
    );
    Ok(())
}

/// Mark the page shown: whether it goes into the back/forward cache as it is left, and whether
/// it is shown from there (in the tab's session storage, which outlives the page; only the
/// `persisted` ones, as the page then goes again, reloaded, unpersisted), and that it is the
/// page as it was (gone where it is loaded again).
fn mark_the_page() -> Result<(), String> {
    eval(
        "() => { sessionStorage.removeItem('e2e_hidden'); sessionStorage.removeItem('e2e_shown'); addEventListener('pagehide', e => { if (e.persisted) sessionStorage.setItem('e2e_hidden', 'true') }); addEventListener('pageshow', e => { if (e.persisted) sessionStorage.setItem('e2e_shown', 'true') }); window.left_as_it_was = true; return 1 }",
    )?;
    Ok(())
}

/// Back on the page of `search` once it draws again (`ok` of its stats): that it went into the
/// back/forward cache and was shown from there, and was then loaded again (its workers
/// stopped), not shown as it was.
fn back_on(search: &str, ok: impl Fn(&Value) -> bool) -> Result<Value, String> {
    let start = Instant::now();
    loop {
        let back = eval(
            "() => { try { return { search: location.search, as_it_was: window.left_as_it_was === true, hidden: sessionStorage.getItem('e2e_hidden'), shown: sessionStorage.getItem('e2e_shown'), type: performance.getEntriesByType('navigation')[0].type, stats: JSON.parse(window.studio.stats()) } } catch (e) { return null } }",
        )?;
        if back["search"] == search && ok(&back["stats"]) {
            if back["hidden"] != "true" || back["shown"] != "true" {
                return Err(format!(
                    "the page should have gone into the back/forward cache and come back from it: {back}"
                ));
            }
            if back["as_it_was"] == true || back["type"] != "reload" {
                return Err(format!(
                    "the page came back from the cache as it was, its workers stopped: {back}"
                ));
            }
            return Ok(back["stats"].clone());
        }
        if start.elapsed() > Duration::from_secs(120) {
            return Err(format!("the page did not draw again: {back}"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// A page left for another: Chrome keeps it in the back/forward cache, its workers stopped
/// (else the cached pages' wasm memories leave the tab's next pages none, after about four);
/// back to it, it is loaded again and draws. A link's theme is the page's: `theme=light`
/// shows the light theme, `theme=dark` the dark.
fn back_and_forth(base: &str, out: &Path) -> Result<(), String> {
    let themed = |s: &Value, theme: &str| -> Result<(), String> {
        if s["theme"] == theme {
            Ok(())
        } else {
            Err(format!(
                "theme={theme} should show the {theme} theme: {}",
                s["theme"]
            ))
        }
    };
    open(&format!("{base}?theme=light&synthetic=64"))?;
    let s = wait_for("the page draws", Duration::from_secs(60), settled)?;
    themed(&s, "light")?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-theme-light.png").to_string_lossy(),
    ]);
    mark_the_page()?;
    open(&format!("{base}?theme=dark&synthetic=64"))?;
    let s = wait_for("the next page draws", Duration::from_secs(60), settled)?;
    themed(&s, "dark")?;
    axi(&["back"])?;
    back_on("?theme=light&synthetic=64", settled)?;
    Ok(())
}

/// The page's address once the window wrote `ok` of it (`location.search`, with its `?`).
fn address_once(what: &str, ok: impl Fn(&str) -> bool) -> Result<String, String> {
    let start = Instant::now();
    loop {
        let search = eval("() => location.search")?;
        let search = search.as_str().unwrap_or_default();
        if ok(search) {
            return Ok(search.to_owned());
        }
        if start.elapsed() > Duration::from_secs(60) {
            return Err(format!("{what}: the address is {search}"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Load the page again, as the browser's Reload does; once it draws again (`ok` of its stats)
/// its stats.
fn reload(ok: impl Fn(&Value) -> bool) -> Result<Value, String> {
    eval("() => { setTimeout(() => location.reload(), 0); return 1 }")?;
    // (the page loaded before is gone once its navigation is a reload)
    let start = Instant::now();
    loop {
        let back = eval(
            "() => { try { return { type: performance.getEntriesByType('navigation')[0].type, stats: JSON.parse(window.studio.stats()) } } catch (e) { return null } }",
        )?;
        if back["type"] == "reload" && ok(&back["stats"]) {
            return Ok(back["stats"].clone());
        }
        if start.elapsed() > Duration::from_secs(120) {
            return Err(format!("the page did not draw again: {back}"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// a_store_opened_from_the_form_is_in_the_url_and_a_reload_shows_it: an address where no
/// server answers (`?server=` of the page's host) shows the form to open another; the cube's
/// geometry typed in it opens, the page's address becomes its link (`?store=`), and a reload
/// shows the same store.
fn store_from_the_form(base: &str) -> Result<(), String> {
    let store = format!("{base}geometry-cube-quad.zarr");
    let drawn = |s: &Value| {
        s["geometry"].is_string()
            && settled(s)
            && s["geometry_drawn"][0]["points"].as_u64().unwrap_or(0) > 0
    };
    open(&format!("{base}?server={base}"))?;
    let s = wait_for("the form shows", Duration::from_secs(60), |s| {
        s["address_field"].is_array() && settled(s)
    })?;
    let (x, y) = centre(rect(&s["address_field"]).ok_or("no field")?);
    point(x, y, true)?;
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    axi(&["type", &store])?;
    axi(&["press", "Enter"])?;
    wait_for("the store typed opens", Duration::from_secs(120), drawn)?;
    // (the address asked answers as no server: the link names the store alone)
    let link = format!("?store={store}");
    let search = address_once("the store's link", |q| q == link)?;
    let s = reload(drawn)?;
    let again = eval("() => location.search")?;
    if again != search.as_str() || !s["store"].is_string() {
        return Err(format!(
            "the reload should show the store again at {search}: {again}, {s}"
        ));
    }
    Ok(())
}

/// A store read with a token (`#token=`, here a geometry under the host's `/locked/`) opens
/// again when the page is reloaded after the view changed (its address rewritten), and when it
/// is loaded again on the way Back, and Forward and Back again: the token stays with the page's
/// entry of the tab's history, never in the address bar.
fn a_token_store_back_and_forth(base: &str) -> Result<(), String> {
    let drawn = |s: &Value| {
        s["geometry"].is_string()
            && settled(s)
            && s["geometry_drawn"][0]["points"].as_u64().unwrap_or(0) > 0
    };
    let link = format!("?store={base}locked/geometry-cube-quad.zarr");
    open(&format!(
        "{base}{link}#token={}",
        voxstrata_devhost::LOCKED_TOKEN
    ))?;
    let s = wait_for(
        "the locked geometry is drawn",
        Duration::from_secs(120),
        drawn,
    )?;
    let no_token = || -> Result<(), String> {
        let url = eval("() => location.href")?;
        if url.as_str().is_some_and(|u| u.contains("token")) {
            return Err(format!("the token should leave the address bar: {url}"));
        }
        Ok(())
    };
    no_token()?;
    // the view changed (a drag turns the camera): the address is rewritten with it
    let panel = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
    let (x, y) = centre(panel);
    let yaw = |s: &Value| s["cameras"][0]["yaw"].as_f64();
    let turned = after_gesture(&drag_js(x, y, 0.25 * (panel[2] - panel[0])))?;
    let search = address_once("the turned view's link", |q| {
        q.starts_with(&link) && q.contains("&cam=")
    })?;
    no_token()?;
    // reloaded: read with the tab's token, as the link holds it
    let again = reload(drawn)?;
    no_token()?;
    if eval("() => location.search")? != search.as_str() {
        return Err(format!("the reload should keep the address {search}"));
    }
    match (yaw(&turned), yaw(&again)) {
        (Some(a), Some(b)) if (a - b).abs() < 0.2 => {}
        (a, b) => {
            return Err(format!(
                "the reload should show the camera turned: yaw {a:?}, then {b:?}"
            ));
        }
    }
    mark_the_page()?;
    // each page marked before it is left: the wait for it again is for the page loaded anew, not
    // for what the page shown from the cache said before its reload, which Back would interrupt
    let other = "?theme=light&synthetic=64";
    open(&format!("{base}{other}"))?;
    wait_for("the other page draws", Duration::from_secs(60), settled)?;
    mark_the_page()?;
    axi(&["back"])?;
    back_on(&search, drawn)?;
    // Forward, and Back again
    mark_the_page()?;
    // (the driver has Back only)
    eval("() => { setTimeout(() => history.forward(), 0); return 1 }")?;
    back_on(other, settled)?;
    mark_the_page()?;
    axi(&["back"])?;
    back_on(&search, drawn)?;
    Ok(())
}

/// A stand-in of `voxstrata serve` under the host's `/locked/` (its token the host's), as
/// serve-1 answers: its info, a `store` event of one geometry store (the cube's, under
/// `g/<generation>/stores/cube`); its address.
fn served(base: &str, out: &Path) -> Result<String, String> {
    let served = out.join("served");
    std::fs::create_dir_all(served.join("api")).map_err(|e| e.to_string())?;
    let write = |name: &str, text: &str| {
        std::fs::write(served.join(name), text).map_err(|e| format!("{name}: {e}"))
    };
    write(
        "api.json",
        r#"{"type":"info","format":"serve-1","voxstrata":"0.3.0","formats":["geometry/1"],"runs":false,"max_runs":0}"#,
    )?;
    // a geometry store's entry of no output times, its files under
    // `g/<generation>/stores/<store>`
    lists(
        &served,
        &format!(
            r#""path":"cube","format":"geometry/1","written":0,"times":0,"state":"done","generation":"{GENERATION}","href":"g/{GENERATION}/stores/cube""#
        ),
    )?;
    let stores = served.join("g").join(GENERATION).join("stores");
    std::fs::create_dir_all(&stores).map_err(|e| e.to_string())?;
    let cube = stores.join("cube");
    let _ = std::fs::remove_file(&cube);
    #[cfg(unix)]
    std::os::unix::fs::symlink(Path::new(GEOMETRY).join("geometry-cube-quad.zarr"), &cube)
        .map_err(|e| format!("{}: {e}", cube.display()))?;
    Ok(format!("{base}locked/served/"))
}

/// The lists of a stand-in of `voxstrata serve` in the directory `server`, as serve-1 has them:
/// its one store, of the fields `store`, in `/api/stores` and as the `store` event at the
/// connection of `/api/events`, and no runs.
fn lists(server: &Path, store: &str) -> Result<(), String> {
    for (name, text) in [
        (
            "api/stores.json",
            format!(r#"{{"type":"stores","stores":[{{{store}}}]}}"#),
        ),
        ("api/runs.json", r#"{"type":"runs","runs":[]}"#.to_owned()),
        (
            "api/events.events",
            format!("data: {{\"type\":\"store\",{store}}}\n\n"),
        ),
    ] {
        std::fs::write(server.join(name), text).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

/// A server's list under the host's `/locked/served/` (a static stand-in of `voxstrata serve`'s
/// API as serve-1 has it: its info, a `store` event of the cube's geometry, its files under
/// `g/<generation>/stores/cube`, a 401 naming the bearer scheme) asks for its token; the token
/// typed at its prompt opens the list, and the store from it. The page's address names the
/// store and the server, never the token, which the tab keeps (`history.state`): a reload
/// opens the store again, without asking, and Back goes to the server's list. A link of the
/// store alone, refused for want of the token, shows its server's list (under its sub-path),
/// which asks for it, then the store.
fn a_token_typed_for_a_server(base: &str, out: &Path) -> Result<(), String> {
    let server = served(base, out)?;
    let store = format!("{server}g/{GENERATION}/stores/cube");
    let drawn = |s: &Value| {
        s["geometry"].is_string()
            && settled(s)
            && s["geometry_drawn"][0]["points"].as_u64().unwrap_or(0) > 0
    };
    let no_token = || -> Result<(), String> {
        let url = eval("() => location.href")?;
        if url.as_str().is_some_and(|u| u.contains("token")) {
            return Err(format!("the token should stay out of the address: {url}"));
        }
        Ok(())
    };
    open(&format!("{base}?server={server}"))?;
    wait_for(
        "the server asks for its token",
        Duration::from_secs(60),
        |s| s["asks_token"] == true && settled(s),
    )?;
    // (the prompt's field has the focus)
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    axi(&["type", voxstrata_devhost::LOCKED_TOKEN])?;
    axi(&["press", "Enter"])?;
    let s = wait_for("the server's list", Duration::from_secs(60), |s| {
        s["connected"] == true && s["server_stores"][0]["rect"].is_array() && settled(s)
    })?;
    let kept = eval("() => history.state && history.state.token")?;
    if kept != voxstrata_devhost::LOCKED_TOKEN {
        return Err(format!("the tab should keep the token typed: {kept}"));
    }
    no_token()?;
    let (x, y) = centre(rect(&s["server_stores"][0]["rect"]).ok_or("no store's name")?);
    point(x, y, true)?;
    let s = wait_for("the store from the list", Duration::from_secs(120), drawn)?;
    let link = format!("?store={store}&server={server}");
    let search = address_once("the link of the store and its server", |q| q == link)?;
    no_token()?;
    if s["places"]["back"].is_null() {
        return Err(format!("no Back to the server: {s}"));
    }
    // reloaded: the store again, read with the tab's token, nothing asked
    let s = reload(drawn)?;
    if eval("() => location.search")? != search.as_str() {
        return Err(format!("the reload should keep the address {search}"));
    }
    no_token()?;
    // Back: the server's list, its address the server's
    let (x, y) = centre(rect(&s["places"]["back"]).ok_or("no Back")?);
    point(x, y, true)?;
    wait_for("the server's list again", Duration::from_secs(60), |s| {
        s["showing_server"] == true && settled(s)
    })?;
    address_once("the server's link", |q| q == format!("?server={server}"))?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-server-list.png").to_string_lossy(),
    ]);
    // a link of the store alone, in a tab of no token: the store refused, its server (under the
    // host's /locked/served/, not the host's root) asks for the token, and the store opens
    open(&format!("{base}?store={store}"))?;
    wait_for(
        "the store's server asks for its token",
        Duration::from_secs(60),
        |s| s["asks_token"] == true && settled(s),
    )?;
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    axi(&["type", voxstrata_devhost::LOCKED_TOKEN])?;
    axi(&["press", "Enter"])?;
    wait_for("the store after its token", Duration::from_secs(120), drawn)?;
    address_once("the link of the store and its server", |q| q == link)?;
    no_token()?;
    Ok(())
}

/// The generation of the stand-in server's stores (12 hex digits, as serve-1's).
const GENERATION: &str = "0123456789ab";

/// a_mesh_is_made_in_its_worker: the vessel store (where the examples are) opens, its cut made
/// in the mesh worker and drawn; with the worker's device lost, the 3D view's pieces are made
/// on a new one; WebGPU refuses no shader.
fn mesh(base: &str, out: &Path) -> Result<(), String> {
    if !Path::new(VESSELS).exists() {
        skipped(
            "a_mesh_is_made_in_its_worker",
            &format!("no vessel store at {VESSELS}"),
        );
        return Ok(());
    }
    let link = out.join("vessels.zarr");
    let _ = std::fs::remove_file(&link);
    #[cfg(unix)]
    std::os::unix::fs::symlink(VESSELS, &link).map_err(|e| format!("{}: {e}", link.display()))?;
    open(&format!("{base}?store={base}vessels.zarr"))?;
    let drawn = |what: &str| {
        wait_for(what, Duration::from_secs(120), |s| {
            s["store"].is_string() && settled(s) && s["surfaces"].as_u64().unwrap_or(0) > 0
        })
    };
    let s = drawn("the mesh's cut is drawn")?;
    if s["mesh_worker"] != true {
        return Err(format!("the mesh should be held by its worker: {s}"));
    }
    let slice = s["surfaces"].as_u64().unwrap_or(0);
    eval("() => { window.studio.lose_mesh_device(); return 1 }")?;
    // the 3D view: the surface and its cut, made on the worker's new device
    let three_d = eval(
        "() => { const s = JSON.parse(window.studio.stats()); const [x0, y0, x1, y1] = s.places.view_toggles[0]; return [x1 - (x1 - x0) / 4, (y0 + y1) / 2] }",
    )?;
    let (x, y) = (
        three_d[0].as_f64().unwrap_or(0.0),
        three_d[1].as_f64().unwrap_or(0.0),
    );
    point(x, y, true)?;
    let s = wait_for("the 3D view is drawn", Duration::from_secs(120), |s| {
        settled(s) && s["surfaces"].as_u64().unwrap_or(0) > slice
    })?;
    let _ = axi(&["screenshot", &out.join("e2e-mesh.png").to_string_lossy()]);
    let mut refused = webgpu_refusals()?;
    refused.extend(gpu_errors()?);
    refused.extend(console_errors()?);
    if refused.is_empty() && s["failed"] == 0 {
        Ok(())
    } else {
        Err(format!("{refused:?} {s}"))
    }
}

/// a_mesh_worker_which_hangs_is_started_again: with the vessel store open (after
/// [`mesh`]), the mesh worker hangs; the next time's pieces wait past the deadline, the page
/// starts the worker again, gives it the store and asks again, and the time is drawn.
fn mesh_restart(out: &Path) -> Result<(), String> {
    let s = stats()?;
    let n = s["times"].as_u64().unwrap_or(0) as usize;
    if n < 2 {
        return Err(format!("the vessel store should have times: {s}"));
    }
    let target = if s["time"].as_u64() == Some(n as u64 - 1) {
        0
    } else {
        n - 1
    };
    eval("() => { window.studio.stall_mesh_worker(3000); return 1 }")?;
    let (x, y) = rail_at(&s, target, n)?;
    point(x, y, true)?;
    let s = wait_for(
        "the time is drawn by a worker started again",
        Duration::from_secs(120),
        |s| {
            settled(s)
                && s["time"].as_u64() == Some(target as u64)
                && s["mesh_restarts"].as_u64().unwrap_or(0) >= 1
        },
    )?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-mesh-restart.png").to_string_lossy(),
    ]);
    if s["failed"] == 0 && s["surfaces"].as_u64().unwrap_or(0) > 0 {
        Ok(())
    } else {
        Err(format!("{s}"))
    }
}

/// a_mesh_worker_which_hangs_making_bricks_is_started_again: with the mesh's volume drawn
/// (after [`mesh_volume`]), the mesh worker hangs; the bricks of another time, which the render
/// worker asks of it directly (the page asks nothing), wait past the deadline, the page starts
/// the worker again, and the volume of that time is drawn.
fn mesh_volume_restart(out: &Path) -> Result<(), String> {
    let s = wait_for("the view rests", Duration::from_secs(120), settled)?;
    let restarts = s["mesh_restarts"].as_u64().unwrap_or(0);
    let (target, n) = middle_time(&s, 1)?;
    eval("() => { window.studio.stall_mesh_worker(3000); return 1 }")?;
    let (x, y) = rail_at(&s, target, n)?;
    point(x, y, true)?;
    let s = wait_for(
        "the volume is drawn by a worker started again",
        Duration::from_secs(120),
        |s| {
            settled(s)
                && s["time"].as_u64() == Some(target as u64)
                && s["mesh_restarts"].as_u64().unwrap_or(0) > restarts
        },
    )?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-mesh-volume-restart.png").to_string_lossy(),
    ]);
    if s["failed"] != 0 || s["atlas"][0].as_u64().unwrap_or(0) == 0 {
        return Err(format!("{s}"));
    }
    // the Frame time pane shows frames only: turned briefly after the restart, the view's
    // frames are timed, none sooner than a display's refresh after the one before (a frame after
    // a rest has no time of its own)
    let at = |s: &Value| -> Vec<(f64, f64)> {
        s["frame_ms"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| Some((f[0].as_f64()?, f[1].as_f64()?)))
            .collect()
    };
    let before = at(&s).last().map_or(f64::NEG_INFINITY, |f| f.0);
    eval("() => { window.studio.turn_views(1.5); return 1 }")?;
    std::thread::sleep(Duration::from_millis(2000));
    let frames: Vec<f64> = at(&stats()?)
        .into_iter()
        .filter(|f| f.0 > before)
        .map(|f| f.1)
        .collect();
    if frames.len() < TURN_FRAMES {
        return Err(format!(
            "{} frames timed while the view turned 1.5 s, not {TURN_FRAMES} or more: {frames:?}",
            frames.len()
        ));
    }
    let short: Vec<f64> = frames
        .iter()
        .copied()
        .filter(|&ms| ms < SHORTEST_FRAME_MS)
        .collect();
    if short.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} of {} frame times under {SHORTEST_FRAME_MS} ms: {short:?}",
            short.len(),
            frames.len()
        ))
    }
}

/// the_volume_of_a_mesh_orbits_at_1440p: the window at 2560 x 1440, the volume of the vessel
/// store (after [`mesh_volume`]) turned for 4 s as after a drag released: its frames' times
/// (measured, not checked against a bound).
fn mesh_volume_orbit(m: &mut Measured) -> Result<(), String> {
    let (px, ms) = orbited_frames()?;
    m.orbit_px = px;
    m.orbit_ms = ms;
    Ok(())
}

/// The frames of the views turned for 4 s at 2560 x 1440, as after a drag released: the
/// canvas (px), and the frames' median and 95th percentile over the last 3.5 s, ms (the
/// window put back as it was).
fn orbited_frames() -> Result<([f64; 2], [f64; 2]), String> {
    let was = eval("() => [window.outerWidth, window.outerHeight]")?;
    axi(&["resize", "2560", "1440"])?;
    wait_for("the view rests", Duration::from_secs(120), settled)?;
    let px = eval(
        "() => [window.innerWidth * devicePixelRatio, window.innerHeight * devicePixelRatio]",
    )?;
    let px = [px[0].as_f64().unwrap_or(0.0), px[1].as_f64().unwrap_or(0.0)];
    eval("() => { window.studio.turn_views(4); return 1 }")?;
    std::thread::sleep(Duration::from_millis(4300));
    let s = stats()?;
    let frames = s["frame_ms"].as_array().cloned().unwrap_or_default();
    let last = frames
        .iter()
        .filter_map(|f| f[0].as_f64())
        .fold(f64::NEG_INFINITY, f64::max);
    // the frames of the turn: its last 3.5 s
    let mut ms: Vec<f64> = frames
        .iter()
        .filter(|f| f[0].as_f64().is_some_and(|at| at >= last - 3.5))
        .filter_map(|f| f[1].as_f64())
        .collect();
    ms.sort_by(f64::total_cmp);
    let (w, h) = (
        was[0].as_f64().unwrap_or(1280.0),
        was[1].as_f64().unwrap_or(800.0),
    );
    let _ = axi(&["resize", &format!("{w:.0}"), &format!("{h:.0}")]);
    if ms.len() < 10 {
        return Err(format!("too few frames while orbiting: {ms:?}"));
    }
    let at = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
    Ok((px, [at(0.5), at(0.95)]))
}

/// A drag by the primary button from (x, y), `dx` to the right, as a user's hand gives it: a
/// press, moves a frame apart, a release (a click where `dx` is 0); each sent where the
/// browser's hit-testing sends it.
fn drag_js(x: f64, y: f64, dx: f64) -> String {
    format!(
        "async () => {{
           const frame = () => new Promise(r => requestAnimationFrame(() => r()));
           const at = (x, extra) => ({{ clientX: x, clientY: {y}, bubbles: true, cancelable: true,
             pointerId: 1, pointerType: 'mouse', isPrimary: true, view: window, ...extra }});
           const send = (x, kind, Kind, extra) => {{
             const c = document.elementFromPoint(x, {y}) ?? document.getElementById('studio');
             c.dispatchEvent(new PointerEvent('pointer' + kind, at(x, extra)));
             c.dispatchEvent(new Kind('mouse' + kind, at(x, extra)));
           }};
           send({x}, 'move', MouseEvent, {{ buttons: 0 }});
           await frame();
           send({x}, 'down', MouseEvent, {{ button: 0, buttons: 1 }});
           await frame();
           const steps = 12;
           for (let i = 1; i <= steps; i++) {{
             send({x} + {dx} * i / steps, 'move', MouseEvent, {{ button: -1, buttons: 1 }});
             await frame();
           }}
           send({x} + {dx}, 'up', MouseEvent, {{ button: 0, buttons: 0 }});
           await frame();
           return 1;
         }}"
    )
}

/// The window's stats once a gesture's click would have come of it: past the double-click
/// delay (a click waits that long for a second one), then the pick and its pin, until the window
/// rests (which waits for the points too).
fn after_gesture(js: &str) -> Result<Value, String> {
    eval(js)?;
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    wait_for("the view rests", Duration::from_secs(60), settled)
}

/// a_drag_orbits_the_view: a drag over the 3D panel of the vessel store (after
/// [`mesh_volume_orbit`]) turns its camera, and is not taken for a click (no point is pinned);
/// a click on the same spot is (a point is pinned): the check tells the two apart.
fn drag_orbits(out: &Path) -> Result<(), String> {
    let s = wait_for("the view rests", Duration::from_secs(120), settled)?;
    let panel = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
    let (x, y) = centre(panel);
    let yaw = |s: &Value| s["cameras"][0]["yaw"].as_f64();
    let pins = |s: &Value| s["pins"].as_array().map_or(0, Vec::len);
    let before = yaw(&s).ok_or_else(|| format!("no camera: {s}"))?;
    let pinned = pins(&s);
    let after = after_gesture(&drag_js(x, y, 0.25 * (panel[2] - panel[0])))?;
    let _ = axi(&["screenshot", &out.join("e2e-dragged.png").to_string_lossy()]);
    if !yaw(&after).is_some_and(|a| (a - before).abs() > 5.0) {
        return Err(format!(
            "the drag did not turn the camera: yaw {before} then {:?}",
            yaw(&after)
        ));
    }
    if pins(&after) != pinned {
        return Err(format!(
            "the drag was taken for a click: {pinned} points, then {}",
            pins(&after)
        ));
    }
    // the control: a click (pressed and released on the spot) pins a point there
    let clicked = after_gesture(&drag_js(x, y, 0.0))?;
    if pins(&clicked) != pinned + 1 {
        return Err(format!(
            "a click on the same spot should pin a point: {pinned} points, then {}",
            pins(&clicked)
        ));
    }
    Ok(())
}

/// the_probe_reads_a_mesh_and_a_pin_s_course_appears: over the vessel store's panel (after
/// [`drag_orbits`]) the probe reads the store's value at the point picked, as the native reader
/// reads it there (in the mesh worker, float64); a click pins the point, and its course over
/// the times appears, as the native reader reads it.
fn mesh_probe(out: &Path) -> Result<(), String> {
    let s = wait_for("the view rests", Duration::from_secs(120), settled)?;
    let panel = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
    let pinned = s["pins"].as_array().map_or(0, Vec::len);
    // a little beside the point pinned at the centre
    let (x, y) = centre(panel);
    let (x, y) = (
        x + 0.05 * (panel[2] - panel[0]),
        y + 0.05 * (panel[3] - panel[1]),
    );
    point(x, y, false)?;
    let probed = wait_for("the probe reads the mesh", Duration::from_secs(60), |s| {
        s["probe"]["values"][0][1].is_number() && s["probe"]["at_pin"].is_null()
    })?;
    let probe = &probed["probe"];
    if !probe["level"].is_null() {
        return Err(format!(
            "a mesh is read at the point, not at a level: {probe}"
        ));
    }
    let variable = probe["values"][0][0].as_str().ok_or("no variable")?;
    let time = probed["time"].as_u64().unwrap_or(0) as usize;
    let native = mesh_values_at(variable, &probe["at"], &probe["error"])?;
    compare(
        "the probe on the mesh",
        &[probe["values"][0][1].as_f64().unwrap_or(f64::NAN)],
        &[native.get(time).copied().unwrap_or(f64::NAN)],
    )?;
    // a click pins the point: its course appears
    point(x, y, true)?;
    let shown = wait_for("the pin's course appears", Duration::from_secs(120), |s| {
        s["pins"].as_array().map_or(0, Vec::len) == pinned + 1
            && s["courses"][0]["lines"][pinned]["values"]
                .as_array()
                .is_some_and(|v| v.len() == native.len() && v.iter().all(Value::is_number))
    })?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-mesh-probe.png").to_string_lossy(),
    ]);
    let (at, error) = (
        &shown["pins"][pinned]["at"],
        &shown["pins"][pinned]["error"],
    );
    let course: Vec<f64> = shown["courses"][0]["lines"][pinned]["values"]
        .as_array()
        .map(|v| v.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    compare(
        "the pin's course on the mesh",
        &course,
        &mesh_values_at(variable, at, error)?,
    )
}

/// The values of `variable` of the vessel store at `at` per time written, as the native reader
/// reads them at a point picked with the pick's `error` (um).
fn mesh_values_at(variable: &str, at: &Value, error: &Value) -> Result<Vec<f64>, String> {
    let coord = |i: usize| at[i].as_f64().map(|v| v.to_string()).ok_or("no point");
    let error = error.as_f64().ok_or("no pick's error")?.to_string();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "run",
            "-q",
            "-p",
            "voxstrata-studio",
            "--example",
            "mesh_values_at",
            "--",
            VESSELS,
            variable,
            &coord(0)?,
            &coord(1)?,
            &coord(2)?,
            &error,
        ])
        .output()
        .map_err(|e| format!("mesh_values_at: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "mesh_values_at: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let values: Vec<Option<f64>> = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("mesh_values_at printed no values: {e}"))?;
    Ok(values.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect())
}

/// Time `k` of the middle ones of the vessel store (not drawn by the checks before: its pieces
/// are asked of the worker), and the number of times.
fn middle_time(s: &Value, k: usize) -> Result<(usize, usize), String> {
    let n = s["times"].as_u64().unwrap_or(0) as usize;
    if n < 5 {
        return Err(format!("the vessel store should have times: {s}"));
    }
    Ok((n / 2 - 1 + k, n))
}

/// a_mesh_worker_busy_but_alive_is_not_started_again: the mesh worker takes longer than the
/// deadline to answer, saying all the while that it is alive; the page waits for it.
fn mesh_busy() -> Result<(), String> {
    let s = wait_for("the view rests", Duration::from_secs(120), settled)?;
    let restarts = s["mesh_restarts"].as_u64().unwrap_or(0);
    let (target, n) = middle_time(&s, 0)?;
    eval("() => { window.studio.slow_mesh_worker(3000, 0, 9000); return 1 }")?;
    let (x, y) = rail_at(&s, target, n)?;
    point(x, y, true)?;
    let s = wait_for("the time is drawn", Duration::from_secs(120), |s| {
        settled(s) && s["time"].as_u64() == Some(target as u64)
    })?;
    if s["mesh_restarts"].as_u64().unwrap_or(0) == restarts
        && s["failed"] == 0
        && s["mesh_failed"] == 0
    {
        Ok(())
    } else {
        Err(format!("started again ({restarts} before): {s}"))
    }
}

/// a_mesh_worker_alive_but_never_answering_is_asked_again_then_fails: the mesh worker says it
/// is alive but answers nothing for longer than twice the cap on a message (a cap of 3 s set
/// for the test, the page's being ten deadlines); the page asks it again once, then the time's
/// pieces fail and the console says why and what to do, and the worker is not started again.
fn mesh_capped(out: &Path) -> Result<(), String> {
    let s = wait_for("the view rests", Duration::from_secs(120), settled)?;
    let restarts = s["mesh_restarts"].as_u64().unwrap_or(0);
    let (target, n) = middle_time(&s, 2)?;
    // a deadline of 2 s (the worker says it is alive every second, so it is waited for) and a
    // cap of 3 s; busy for 10 s, past the cap twice (the page looks every second)
    let busy = Duration::from_secs(10);
    let start = std::time::Instant::now();
    eval("() => { window.studio.slow_mesh_worker(2000, 3000, 10000); return 1 }")?;
    let (x, y) = rail_at(&s, target, n)?;
    point(x, y, true)?;
    let s = wait_for("the time's pieces fail", Duration::from_secs(60), |s| {
        s["mesh_failed"].as_u64().unwrap_or(0) > 0
    })?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-mesh-capped.png").to_string_lossy(),
    ]);
    let said = console_errors()?.into_iter().any(|e| {
        e.contains("did not answer in 3 s, asked twice; reload the page to start it again")
    });
    if s["mesh_restarts"].as_u64().unwrap_or(0) != restarts {
        return Err(format!("started again ({restarts} before): {s}"));
    }
    if !said {
        return Err("the console does not say why the pieces failed".to_owned());
    }
    // the worker answers again once it is no longer busy: the deadline back to its own
    std::thread::sleep((busy + Duration::from_millis(500)).saturating_sub(start.elapsed()));
    eval("() => { window.studio.slow_mesh_worker(60000, 0, 0); return 1 }")?;
    Ok(())
}

/// a_mesh_worker_which_stops_twice_fails_what_it_was_asked_twice_and_says_so: the mesh worker
/// hangs with a time's pieces asked of it and is stopped, and the worker started in its place
/// (asked the pieces again) is stopped too before it answers: the pieces, asked twice, fail
/// with what happened to them and what to do (the console has it), and are then made by the
/// worker started next.
fn mesh_stopped_twice(out: &Path) -> Result<(), String> {
    let s = wait_for("the view rests", Duration::from_secs(120), settled)?;
    let restarts = s["mesh_restarts"].as_u64().unwrap_or(0);
    let (target, n) = middle_time(&s, 3)?;
    // hung, and not taken for stopped by the page itself (its own deadline)
    eval("() => { window.studio.stall_mesh_worker(60000); return 1 }")?;
    let (x, y) = rail_at(&s, target, n)?;
    point(x, y, true)?;
    wait_for(
        "the time's pieces are asked for",
        Duration::from_secs(60),
        |s| !settled(s) && s["time"].as_u64() == Some(target as u64),
    )?;
    // stopped, and the one started in its place stopped at once: it answered nothing yet
    eval("() => { window.studio.stop_mesh_worker(); window.studio.stop_mesh_worker(); return 1 }")?;
    let why = "The mesh worker failed: the mesh worker stopped while it worked on this, asked \
               twice; reload the page to start it again.";
    let start = Instant::now();
    while !console_errors()?.iter().any(|e| e.contains(why)) {
        if start.elapsed() > Duration::from_secs(30) {
            return Err(format!(
                "the console does not say why the pieces failed: {:?}",
                console_errors()?
            ));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    let s = wait_for(
        "the time is drawn by the worker started next",
        Duration::from_secs(120),
        |s| settled(s) && s["time"].as_u64() == Some(target as u64),
    )?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-mesh-stopped-twice.png").to_string_lossy(),
    ]);
    if s["mesh_restarts"].as_u64().unwrap_or(0) != restarts + 2 {
        return Err(format!("started again twice ({restarts} before): {s}"));
    }
    Ok(())
}

/// a_mesh_worker_which_stops_while_idle_is_given_the_store_again: the mesh worker stops while
/// the page waits for nothing; the next time's pieces start another, which is given the store
/// first, and the time is drawn.
fn mesh_stopped_idle(out: &Path) -> Result<(), String> {
    let s = wait_for("the view rests", Duration::from_secs(120), settled)?;
    eval("() => { window.studio.stop_mesh_worker(); return 1 }")?;
    let (target, n) = middle_time(&s, 1)?;
    let (x, y) = rail_at(&s, target, n)?;
    point(x, y, true)?;
    let s = wait_for("the time is drawn", Duration::from_secs(120), |s| {
        settled(s) && s["time"].as_u64() == Some(target as u64)
    })?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-mesh-stopped-idle.png").to_string_lossy(),
    ]);
    let mut refused = gpu_errors()?;
    refused.extend(
        console_errors()?
            .into_iter()
            .filter(|e| !e.contains("The mesh worker stopped")),
    );
    if s["failed"] == 0 && s["mesh_failed"] == 0 && refused.is_empty() {
        Ok(())
    } else {
        Err(format!("{refused:?} {s}"))
    }
}

/// A click on the rail at time `target` (not read yet), timed in the page until the view rests
/// again: ms, and the bricks read.
fn seek_timed(target: usize, n: usize) -> Result<(f64, u64), String> {
    let s = stats()?;
    let (x, y) = rail_at(&s, target, n)?;
    let timed = eval(&format!(
        "async () => {{
           const before = JSON.parse(window.studio.stats()).uploads;
           const t0 = performance.now();
           {}
           for (;;) {{
             await new Promise(r => setTimeout(r, 5));
             const s = JSON.parse(window.studio.stats());
             if (s.time === {target} && s.settled && s.uploads > before)
               return JSON.stringify([performance.now() - t0, s.uploads - before]);
             if (performance.now() - t0 > 120000) return JSON.stringify(s);
           }}
         }}",
        pointer_js(x, y, true)
    ))?;
    match (timed[0].as_f64(), timed[1].as_u64()) {
        (Some(ms), Some(bricks)) => Ok((ms, bricks)),
        _ => Err(format!("the seek to {target} did not settle: {timed}")),
    }
}

fn scrub_and_play(first: &Value, n: usize, m: &mut Measured) -> Result<(), String> {
    (m.seek_ms, m.seek_bricks) = seek_timed(n / 2, n)?;
    let [px0, py0, px1, py1] = rect(&first["places"]["play"]).ok_or("no play button")?;
    let (px, py) = centre([px0, py0, px1, py1]);
    point(px, py, true)?;
    let playing = wait_for("the play button plays", Duration::from_secs(10), |s| {
        s["playing"] == true
    })?;
    let from = playing["time"].as_u64().unwrap_or(0);
    wait_for("playback moves on", Duration::from_secs(30), |s| {
        s["time"].as_u64().is_some_and(|t| t != from)
    })?;
    point(px, py, true)?;
    wait_for("the play button pauses", Duration::from_secs(10), |s| {
        s["playing"] == false
    })?;
    wait_for("the paused view settles", Duration::from_secs(120), settled)?;
    Ok(())
}

/// Block the page's thread during seeks, each to a time no block sought before, until the
/// worker's frames keep within [`MAX_GAP_MS`] over a block which loaded bricks; fail after
/// [`BLOCK_TRIES`] such blocks which did not, or where no time is left.
fn blocks(n: usize, m: &mut Measured) -> Result<(), String> {
    m.block_gaps_ms.clear();
    let mut sought = Vec::new();
    let mut loaded = 0;
    while loaded < BLOCK_TRIES {
        let time = stats()?["time"].as_u64().unwrap_or(0) as usize;
        // a time not read yet, so that its bricks load while the page is blocked: n / 3 on,
        // else the next not sought
        let Some(target) = (0..n)
            .map(|k| (time + n / 3 + k) % n)
            .find(|t| *t != time && !sought.contains(t))
        else {
            break;
        };
        sought.push(target);
        block(n, target, m)?;
        m.block_gaps_ms.push((m.block_gap_ms, m.block_bricks));
        if m.block_bricks == 0 {
            continue;
        }
        if m.block_gap_ms <= MAX_GAP_MS {
            return Ok(());
        }
        loaded += 1;
    }
    let made = m
        .block_gaps_ms
        .iter()
        .map(|(g, b)| format!("{g:.1} ms ({b} bricks)"))
        .collect::<Vec<_>>()
        .join(", ");
    Err(if loaded == 0 {
        format!("no block loaded bricks, so none tells whether their loading stalls: {made}")
    } else {
        format!(
            "a gap above {MAX_GAP_MS} ms between the worker's frames while the page was blocked, \
             in each of {loaded} blocks which loaded bricks: {made}"
        )
    })
}

/// Block the page's thread [`BLOCK_MS`] once, during a seek to the time `target` (its bricks
/// load meanwhile where it was not read): the worst gap between the worker's frames over it,
/// and at rest before.
fn block(n: usize, target: usize, m: &mut Measured) -> Result<(), String> {
    let s = stats()?;
    let before = s["uploads"].as_u64().unwrap_or(0);
    let (x, y) = rail_at(&s, target, n)?;
    let blocked = eval(&format!(
        "async () => {{
           {}
           await new Promise(r => setTimeout(r, 80));
           const from = performance.timeOrigin + performance.now();
           const t0 = performance.now();
           while (performance.now() - t0 < {BLOCK_MS}) {{}}
           return JSON.stringify([from, performance.timeOrigin + performance.now()]);
         }}",
        pointer_js(x, y, true)
    ))?;
    let from = blocked[0].as_f64().ok_or("no block start")?;
    let to = blocked[1].as_f64().ok_or("no block end")?;
    // the worker reports each second: wait for the seconds after the block
    std::thread::sleep(Duration::from_millis(2500));
    let s = stats()?;
    let seconds = s["worker_ticks"].as_array().cloned().unwrap_or_default();
    let mut during = 0.0f64;
    let mut calm = 0.0f64;
    let mut covered = false;
    for second in &seconds {
        let at = second["at_ms"].as_f64().unwrap_or(0.0);
        let gap = second["max_gap_ms"].as_f64().unwrap_or(0.0);
        // a report covers about the second before it
        if at >= from && at - 1100.0 <= to {
            during = during.max(gap);
            covered |= at >= to;
        } else if at < from && at > from - 2100.0 {
            // the two seconds before: the view at rest
            calm = calm.max(gap);
        }
    }
    m.block_gap_ms = during;
    m.calm_gap_ms = calm;
    let settled = wait_for("the seek settles", Duration::from_secs(120), settled)?;
    m.block_bricks = settled["uploads"].as_u64().unwrap_or(0) - before;
    if !covered {
        return Err(format!(
            "the worker told no frame clock over the block ({from:.0}..{to:.0}): {seconds:?}"
        ));
    }
    Ok(())
}

fn pin() -> Result<(), String> {
    let s = stats()?;
    let panel = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
    let (x, y) = centre(panel);
    point(x, y, false)?;
    let probed = wait_for("the probe reads", Duration::from_secs(30), |s| {
        s["probe"]["values"][0][1].is_number()
    })?;
    point(x, y, true)?;
    let pinned = wait_for("the pin's course loads", Duration::from_secs(120), |s| {
        s["pins"].as_array().is_some_and(|p| p.len() == 1)
            && s["courses"][0]["lines"][0]["values"]
                .as_array()
                .is_some_and(|v| v.len() == SYNTHETIC.2 as usize && v.iter().all(Value::is_number))
    })?;
    let at = &pinned["pins"][0]["at"];
    let level = pinned["course_level"].as_u64().ok_or("no course level")?;
    let course: Vec<f64> = pinned["courses"][0]["lines"][0]["values"]
        .as_array()
        .map(|v| v.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    let native = values_at(at, level)?;
    compare("the pin's course", &course, &native)?;
    // the probe at the same point, at its level and time
    let probe_at = &probed["probe"]["at"];
    let probe_level = probed["probe"]["level"].as_u64().unwrap_or(0);
    let time = probed["time"].as_u64().unwrap_or(0) as usize;
    let native = values_at(probe_at, probe_level)?;
    let probe = probed["probe"]["values"][0][1].as_f64().unwrap_or(f64::NAN);
    compare(
        "the probe",
        &[probe],
        &[native.get(time).copied().unwrap_or(f64::NAN)],
    )
}

fn compare(what: &str, web: &[f64], native: &[f64]) -> Result<(), String> {
    let same = web.len() == native.len()
        && web
            .iter()
            .zip(native)
            .all(|(a, b)| (a - b).abs() <= 1e-6 * b.abs().max(1.0));
    if same {
        Ok(())
    } else {
        Err(format!(
            "{what}: the web reads {web:?}, the native reader {native:?}"
        ))
    }
}

/// The native reader's values at `at` (um), per time, of the synthetic field at `level`.
fn values_at(at: &Value, level: u64) -> Result<Vec<f64>, String> {
    let (edge, levels, times) = SYNTHETIC;
    let spec = format!(r#"{{"Synthetic":{{"edge":{edge},"levels":{levels},"times":{times}}}}}"#);
    let coord = |i: usize| at[i].as_f64().map(|v| v.to_string()).ok_or("no point");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "run",
            "-q",
            "-p",
            "voxstrata-studio",
            "--example",
            "values_at",
            "--",
            &spec,
            &level.to_string(),
            &coord(0)?,
            &coord(1)?,
            &coord(2)?,
        ])
        .output()
        .map_err(|e| format!("values_at: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "values_at: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let values: Vec<Option<f64>> = serde_json::from_slice(&out.stdout)
        .map_err(|e| format!("values_at printed no values: {e}"))?;
    Ok(values.into_iter().map(|v| v.unwrap_or(f64::NAN)).collect())
}

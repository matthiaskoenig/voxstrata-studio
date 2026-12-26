//! The HCC demo in the browser (`?scene=hcc`): voxstrata's voxel engine runs the tumour in the
//! run worker, Studio writes each output time into the page's `result/5` store as it comes and
//! shows it in 3D, the exclusive model's states in their own colours; the initial tumour is an
//! ellipsoid whose core is resistant; the store offers the velocity's and the drug's vectors; its
//! archive downloads without touching the page's address; a grid of 60 (50 um voxels) runs and
//! draws; a stopped run keeps its times and a control without drug runs after it; the page
//! holds still at 390 px and 1280 px, light and dark. Run by `cargo xtask web-e2e run`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::run::{
    COUNT_RUN_WORKERS, console_clean, glance, phase, press, ready, run_of, run_workers, wait,
    written,
};
use super::{axi, check, eval, open, point, rect, stats};

/// Whether the 3D view of the screenshot `shot` (of the page's first panel) is drawn on a
/// dark background in `theme`: rendered views are dark in every theme (voxstrata-ui's `view`
/// token: data reads best on dark).
fn backed(shot: &Path, theme: &str, at: &str) -> Result<(), String> {
    let s = stats()?;
    let [x0, y0, x1, y1] = rect(&s["places"]["panels"][0]).ok_or(format!("no panel: {s}"))?;
    let bytes = std::fs::read(shot).map_err(|e| format!("{}: {e}", shot.display()))?;
    let picture = super::png::read(&bytes)?;
    // the screenshot's pixels are the device's: the panel's CSS pixels times the ratio
    let ratio = eval("() => devicePixelRatio")?.as_f64().unwrap_or(1.0);
    let at_ratio = |v: f64| (v * ratio) as usize;
    let [r, g, b, _] = picture.commonest([at_ratio(x0), at_ratio(y0), at_ratio(x1), at_ratio(y1)]);
    let light = (u32::from(r) + u32::from(g) + u32::from(b)) / 3;
    if light < 40 {
        Ok(())
    } else {
        Err(format!(
            "{at} the {theme} theme's 3D view should be on a dark background, as in every \
             theme: it is rgb({r}, {g}, {b})"
        ))
    }
}

/// Run the checks of the HCC demo (those whose name holds `only`, where it is given).
pub fn checks(
    base: &str,
    out: &Path,
    failed: &mut Vec<String>,
    only: Option<&str>,
) -> Result<(), String> {
    open("data:text/html,<title>HCC</title>")?;
    axi(&["emulate", "--viewport", "1280x800x1"])?;
    let wanted = |name: &str| only.is_none_or(|o| name.contains(o));
    let mut run = |name: &str, check_it: &dyn Fn() -> Result<(), String>| {
        if wanted(name) {
            check(name, check_it().and_then(|()| console_clean()), failed);
        }
    };
    run("an_hcc_run_draws_in_3d_with_its_states", &|| {
        states(base, out)
    });
    run("hcc_at_50_um_renders_a_60_cubed_grid", &|| sixty(base, out));
    run(
        "a_stopped_hcc_run_keeps_its_times_and_a_control_without_drug_runs_after",
        &|| control(base),
    );
    run("the_hcc_page_holds_at_390_and_1280_px", &|| {
        holds(base, out)
    });
    // (the checks after on a desktop's window again)
    open("data:text/html,<title>HCC</title>")?;
    axi(&["emulate", "--viewport", "1280x800x1"])?;
    run(
        "a_continuous_hcc_run_draws_in_3d_and_fills_its_time_bar",
        &|| continuous(base, out),
    );
    run(
        "an_hcc_run_stopped_while_loading_is_cancelled_and_a_new_run_works",
        &|| stopped_loading(base),
    );
    run("the_hcc_run_worker_ends_as_the_page_is_left", &|| {
        left(base)
    });
    Ok(())
}

/// a_continuous_hcc_run_draws_in_3d_and_fills_its_time_bar: the continuous model (the share of
/// each population in each voxel) runs a day on a grid of 10 to its end: every output time of
/// its study written, the store in 3D in a map of measures, the newest time shown at the end of
/// the time bar, its flow images there and its worker ended.
fn continuous(base: &str, out: &Path) -> Result<(), String> {
    let s = ready(&format!(
        "{base}?scene=hcc&hcc.model=continuous&hcc.days=1&hcc.grid=10"
    ))?;
    eval(COUNT_RUN_WORKERS)?;
    press(&s, "run")?;
    let ended = ended(Duration::from_secs(600))?;
    // a run this short may end before its store opens: its times, once it shows
    let done = if phase(&ended) == "done" {
        wait("the continuous run's store", Duration::from_secs(60), |s| {
            s["times"].as_u64().unwrap_or(0) > 0
        })
        .unwrap_or(ended)
    } else {
        ended
    };
    let times = done["times"].as_u64().unwrap_or(0);
    if phase(&done) != "done" || times < 3 || written(&done) != times {
        return Err(format!(
            "the continuous run should write every output time: {done}"
        ));
    }
    if run_of(&done)["progress"] != serde_json::json!([times, times]) {
        return Err(format!("its progress should be full: {}", run_of(&done)));
    }
    let drawn = wait("the continuous run drawn", Duration::from_secs(60), |s| {
        s["settled"] == true
    })?;
    if drawn["panel_views"][0] != "3d"
        || drawn["panel_variables"][0] != "lenvatinib"
        || drawn["panel_maps"][0] != "viridis"
        || drawn["time"].as_u64() != Some(times - 1)
        || drawn["atlas"][0].as_u64().unwrap_or(0) == 0
        || drawn["failed"] != 0
        || drawn["grid"]["dims"] != serde_json::json!([10, 10, 10])
    {
        return Err(format!(
            "the continuous run should draw its newest time in 3D in a map of measures: {drawn}"
        ));
    }
    let vectors = drawn["vectors"].as_array().map_or(0, Vec::len);
    if vectors < 3
        || !hcc_of(&drawn)["counts"]
            .as_array()
            .is_none_or(Vec::is_empty)
    {
        return Err(format!(
            "it should offer its vectors, and no states: {} {}",
            drawn["vectors"],
            hcc_of(&drawn)
        ));
    }
    let (made, ended_workers) = run_workers()?;
    if (made, ended_workers) != (1, 1) {
        return Err(format!(
            "the run done should end its worker: {made} made, {ended_workers} ended"
        ));
    }
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-run-hcc-continuous.png").to_string_lossy(),
    ]);
    Ok(())
}

/// an_hcc_run_stopped_while_loading_is_cancelled_and_a_new_run_works: a run held in its loading
/// (before it reads the bundle's study) and stopped there is cancelled: no worker started once
/// it goes on, nothing opened or written, the panel stopped; a run after it runs to its end.
fn stopped_loading(base: &str) -> Result<(), String> {
    let s = ready(&format!("{base}?scene=hcc&hcc.days=1&hcc.grid=10"))?;
    eval(COUNT_RUN_WORKERS)?;
    eval("() => { window.studio.hold_run_loading(true); return 1 }")?;
    press(&s, "run")?;
    let loading = wait("the run loading", Duration::from_secs(10), |s| {
        phase(s) == "loading"
    })?;
    press(&loading, "stop")?;
    wait("the run stopped", Duration::from_secs(10), |s| {
        phase(s) == "stopped"
    })?;
    // let the held loading go on: it must find its run stopped
    eval("() => { window.studio.hold_run_loading(false); return 1 }")?;
    std::thread::sleep(Duration::from_secs(4));
    let after = stats()?;
    let (made, ended_workers) = run_workers()?;
    if phase(&after) != "stopped"
        || made != ended_workers
        || made != 0
        || !after["store"].is_null()
        || written(&after) != 0
    {
        return Err(format!(
            "a run stopped while loading should be cancelled ({made} workers made, \
             {ended_workers} ended): {after}"
        ));
    }
    press(&after, "run")?;
    let done = ended(Duration::from_secs(300))?;
    if phase(&done) != "done" || written(&done) != 3 {
        return Err(format!("a new run should run to its end: {done}"));
    }
    let (made, ended_workers) = run_workers()?;
    if (made, ended_workers) != (1, 1) {
        return Err(format!(
            "the new run should have one worker, ended: {made} made, {ended_workers} ended"
        ));
    }
    Ok(())
}

/// the_hcc_run_worker_ends_as_the_page_is_left: a page left while its HCC run goes (a grid of
/// 40 for 28 days) goes into the back/forward cache with its run worker ended, and is loaded
/// again when shown from there.
fn left(base: &str) -> Result<(), String> {
    // (28 days, the demo's: the address leaves it out)
    let search = "?scene=hcc&hcc.grid=40";
    let s = ready(&format!("{base}{search}"))?;
    eval(COUNT_RUN_WORKERS)?;
    super::mark_the_page()?;
    press(&s, "run")?;
    wait("the run going", Duration::from_secs(120), |s| {
        phase(s) == "running" && written(s) >= 1
    })?;
    let (made, ended_workers) = run_workers()?;
    if (made, ended_workers) != (1, 0) {
        return Err(format!(
            "the run should have its worker: {made} made, {ended_workers} ended"
        ));
    }
    super::open(&format!("{base}?synthetic=32"))?;
    wait("the next page draws", Duration::from_secs(60), |s| {
        s["settled"] == true
    })?;
    axi(&["back"])?;
    super::back_on(search, |s| phase(s) == "ready")?;
    let (made, ended_workers) = run_workers()?;
    if (made, ended_workers) != (1, 1) {
        return Err(format!(
            "the page left should end its run worker: {made} made, {ended_workers} ended"
        ));
    }
    Ok(())
}

/// A wheel's turn of `dy` px down at (x, y), sent where the browser's hit-testing sends a
/// user's.
fn wheel(x: f64, y: f64, dy: f64) -> Result<(), String> {
    eval(&format!(
        "() => {{ const t = document.elementFromPoint({x}, {y}) ?? document.getElementById('studio');
           const at = {{ clientX: {x}, clientY: {y}, bubbles: true, pointerId: 1, pointerType: 'mouse', isPrimary: true }};
           t.dispatchEvent(new PointerEvent('pointermove', at));
           t.dispatchEvent(new MouseEvent('mousemove', at));
           t.dispatchEvent(new WheelEvent('wheel', {{ ...at, deltaY: {dy}, deltaMode: 0, cancelable: true }}));
           return 1 }}"
    ))
    .map(|_| ())
}

/// What the HCC demo's panel says (`run.hcc`).
fn hcc_of(s: &Value) -> &Value {
    &run_of(s)["hcc"]
}

/// Wait for the run to end (done or failed) within `limit`.
fn ended(limit: Duration) -> Result<Value, String> {
    wait("the HCC run", limit, |s| {
        matches!(phase(s), "done" | "failed" | "stopped")
    })
}

/// Tells the browser (over its debugging port, `argv[1]`) to save downloads into `argv[2]`,
/// says `ready`, and then what the first download did: `{state, name}`.
const DOWNLOADS: &str = r#"
const [, port, dir] = process.argv;
const version = await (await fetch(`http://127.0.0.1:${port}/json/version`)).json();
const ws = new WebSocket(version.webSocketDebuggerUrl);
let id = 0;
const waiting = new Map();
const send = (method, params = {}) => new Promise((ok, no) => {
  id += 1; waiting.set(id, { ok, no }); ws.send(JSON.stringify({ id, method, params }));
});
let done;
const finished = new Promise((r) => { done = r; });
let name = null;
ws.onmessage = (m) => {
  const d = JSON.parse(m.data);
  if (d.id && waiting.has(d.id)) {
    const w = waiting.get(d.id); waiting.delete(d.id);
    if (d.error) w.no(new Error(JSON.stringify(d.error))); else w.ok(d.result);
    return;
  }
  if (d.method === 'Browser.downloadWillBegin') name = d.params.suggestedFilename;
  if (d.method === 'Browser.downloadProgress' && d.params.state !== 'inProgress') done(d.params.state);
};
await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
const { browserContextIds } = await send('Target.getBrowserContexts');
for (const context of [null, ...browserContextIds]) {
  await send('Browser.setDownloadBehavior', {
    behavior: 'allow', downloadPath: dir, eventsEnabled: true,
    ...(context ? { browserContextId: context } : {}),
  });
}
console.log('ready');
const timeout = setTimeout(() => done('timed out'), 120000);
const state = await finished;
clearTimeout(timeout);
console.log(JSON.stringify({ state, name }));
ws.close();
process.exit(0);
"#;

/// A scratch folder, emptied as it is made and taken away as it goes (a check which fails
/// leaves none).
pub(super) struct Scratch(PathBuf);

impl Scratch {
    /// The folder `name` in `out`, what the run serves: no other run has it.
    pub(super) fn new(out: &Path, name: &str) -> Scratch {
        let dir = out.join("scratch").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        Scratch(dir)
    }

    pub(super) fn dir(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// What the browser downloads as `save` runs, saved into the scratch folder `dir`: the file's
/// path. The browser is told where over the DevTools protocol (Node speaks it).
pub(super) fn downloaded(
    dir: &Path,
    save: impl FnOnce() -> Result<(), String>,
) -> Result<PathBuf, String> {
    use std::io::{BufRead, BufReader};
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut node = std::process::Command::new("node")
        .args(["--input-type=module", "-e", DOWNLOADS])
        .arg(super::debugging_port().to_string())
        .arg(dir)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("node could not start: {e}"))?;
    let mut lines = BufReader::new(node.stdout.take().ok_or("no output of node")?).lines();
    let mut next = || {
        lines
            .next()
            .and_then(Result::ok)
            .ok_or("the browser's downloads could not be set (see node's error)")
    };
    if next()? != "ready" {
        let _ = node.kill();
        return Err("the browser's downloads were not set".to_owned());
    }
    if let Err(why) = save() {
        let _ = node.kill();
        return Err(why);
    }
    let said: Value = serde_json::from_str(&next()?).map_err(|e| e.to_string())?;
    let _ = node.wait();
    if said["state"] != "completed" {
        return Err(format!("the download did not complete: {said}"));
    }
    let name = said["name"].as_str().ok_or("the download had no name")?;
    Ok(dir.join(name))
}

/// The names of the entries of the ZIP archive `bytes`, by its central directory (each entry's
/// local header where the directory says), or why it does not open.
pub(super) fn zip_names(bytes: &[u8]) -> Result<Vec<String>, String> {
    let u16_at = |at: usize| {
        bytes
            .get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
    };
    let u32_at = |at: usize| {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    let end = bytes.len().checked_sub(22).ok_or("too short for a ZIP")?;
    if u32_at(end) != Some(0x0605_4b50) {
        return Err("no end of the central directory".to_owned());
    }
    let count = u16_at(end + 10).ok_or("no count")?;
    let mut at = u32_at(end + 16).ok_or("no directory")?;
    let mut names = Vec::with_capacity(count);
    for _ in 0..count {
        if u32_at(at) != Some(0x0201_4b50) {
            return Err(format!("no entry of the directory at {at}"));
        }
        let (n, x, c) = (
            u16_at(at + 28).ok_or("cut")?,
            u16_at(at + 30).ok_or("cut")?,
            u16_at(at + 32).ok_or("cut")?,
        );
        let local = u32_at(at + 42).ok_or("cut")?;
        if u32_at(local) != Some(0x0403_4b50) {
            return Err(format!("no local header at {local}"));
        }
        let name = bytes.get(at + 46..at + 46 + n).ok_or("cut")?;
        names.push(String::from_utf8_lossy(name).into_owned());
        at += 46 + n + x + c;
    }
    Ok(names)
}

/// an_hcc_run_draws_in_3d_with_its_states: the exclusive model on its 20^3 grid for two days,
/// its states shown by the link: the store opens in 3D, every output time written, the states
/// drawn in the categorical map; the tumour as it starts lies within its ellipsoid, its
/// resistant voxels nearer its centre than its sensitive ones; the store offers the velocity's
/// and the drug's vectors; the run worker ends with the run; the archive holds the exact
/// lineage, the events, the inputs and the state images, saved without touching the address.
fn states(base: &str, out: &Path) -> Result<(), String> {
    let s = ready(&format!("{base}?scene=hcc&hcc.days=2&p1.var=cells.state"))?;
    eval(COUNT_RUN_WORKERS)?;
    press(&s, "run")?;
    let done = ended(Duration::from_secs(600))?;
    let times = done["times"].as_u64().unwrap_or(0);
    if phase(&done) != "done" || times != 4 || written(&done) != 4 {
        return Err(format!("the run should write its 4 output times: {done}"));
    }
    let status = run_of(&done)["status"].as_str().unwrap_or_default();
    if !status.starts_with("Done: 2 days simulated in ") {
        return Err(format!("the panel should say it is done: {status}"));
    }
    let drawn = wait("the states drawn", Duration::from_secs(60), |s| {
        s["settled"] == true
    })?;
    if drawn["panel_views"][0] != "3d"
        || drawn["panel_variables"][0] != "cells.state"
        || drawn["panel_maps"][0] != "categorical"
        || drawn["atlas"][0].as_u64().unwrap_or(0) == 0
        || drawn["failed"] != 0
    {
        return Err(format!(
            "the states should be drawn in 3D in their own colours: {drawn}"
        ));
    }
    let initial = &hcc_of(&drawn)["initial"];
    let (outermost, resistant, inner, outer) = (
        initial["outermost"].as_f64().unwrap_or(f64::NAN),
        initial["resistant"].as_u64().unwrap_or(0),
        initial["resistant_radius"].as_f64().unwrap_or(f64::NAN),
        initial["sensitive_radius"].as_f64().unwrap_or(f64::NAN),
    );
    if !(outermost <= 1.0 + 1e-9 && resistant > 0 && inner < outer) {
        return Err(format!(
            "the tumour should start in its ellipsoid, its core resistant: {initial}"
        ));
    }
    let vectors = drawn["vectors"].as_array().map_or(0, Vec::len);
    if vectors < 3 {
        return Err(format!(
            "the store should offer the velocity's and the drug's vectors: {}",
            drawn["vectors"]
        ));
    }
    let (made, ended_workers) = run_workers()?;
    if (made, ended_workers) != (1, 1) {
        return Err(format!(
            "the run done should end its worker: {made} made, {ended_workers} ended"
        ));
    }
    let _ = axi(&["screenshot", &out.join("e2e-run-hcc.png").to_string_lossy()]);
    // the archive, downloaded by the browser as a reader's is (the page's link clicked), the
    // page's address and history as they were
    let before = eval("() => [location.href, history.length]")?;
    // (a scratch folder beside the served one, emptied first and taken away after)
    let scratch = Scratch::new(out, "downloads");
    let dir = scratch.0.clone();
    let file = downloaded(&dir, || press(&drawn, "download"))?;
    let saved = wait("the archive saved", Duration::from_secs(60), |s| {
        !hcc_of(s)["saved"].is_null()
    })?;
    if hcc_of(&saved)["saved"]["name"] != "hcc-exclusive-20.zip"
        || file.file_name().and_then(|n| n.to_str()) != Some("hcc-exclusive-20.zip")
    {
        return Err(format!(
            "the archive should be saved as hcc-exclusive-20.zip: {} ({})",
            file.display(),
            hcc_of(&saved)
        ));
    }
    let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    drop(scratch);
    let names = zip_names(&bytes)?;
    let zip = format!("{} entries", names.len());
    let wanted = [
        "result.zarr/zarr.json",
        "result.zarr/diagnostics/cell_id/c/3/0/0/0",
        "result.zarr/diagnostics/clone/zarr.json",
        "result.zarr/diagnostics/events/3.json",
        "result.zarr/fields/cells.state/0/c/3/0/0/0",
        "result.zarr/inputs/resources.json",
        "result.zarr/inputs/runtime.json",
        "result.zarr/inputs/hcc.study.json",
    ];
    if let Some(missing) = wanted.iter().find(|w| !names.iter().any(|n| n == **w)) {
        return Err(format!("the archive should hold {missing}: {zip}"));
    }
    let after = eval("() => [location.href, history.length]")?;
    if after != before {
        return Err(format!(
            "the download should leave the address and history: {before} then {after}"
        ));
    }
    Ok(())
}

/// hcc_at_50_um_renders_a_60_cubed_grid: a grid of 60 voxels a side (50 um) runs a day and its
/// states draw, the grid the store's.
fn sixty(base: &str, out: &Path) -> Result<(), String> {
    let s = ready(&format!(
        "{base}?scene=hcc&hcc.grid=60&hcc.days=1&p1.var=cells.state"
    ))?;
    press(&s, "run")?;
    let done = ended(Duration::from_secs(900))?;
    if phase(&done) != "done" || written(&done) != 3 {
        return Err(format!(
            "the 60^3 run should write its 3 output times: {done}"
        ));
    }
    let drawn = wait("the 60^3 grid drawn", Duration::from_secs(60), |s| {
        s["settled"] == true
    })?;
    let grid = &drawn["grid"];
    if grid["dims"] != serde_json::json!([60, 60, 60])
        || (grid["voxel_um"].as_f64().unwrap_or(0.0) - 50.0).abs() > 1e-6
        || drawn["atlas"][0].as_u64().unwrap_or(0) == 0
        || drawn["failed"] != 0
    {
        return Err(format!("the 60^3 grid of 50 um should draw: {drawn}"));
    }
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-run-hcc-60.png").to_string_lossy(),
    ]);
    Ok(())
}

/// a_stopped_hcc_run_keeps_its_times_and_a_control_without_drug_runs_after: stopped once its
/// first output times are written, the run keeps them and says so; the dose set to none (the
/// slider's low end), a control runs to its end.
fn control(base: &str) -> Result<(), String> {
    // (a run long enough to be stopped as it goes)
    let s = ready(&format!("{base}?scene=hcc&hcc.grid=40&hcc.days=28"))?;
    press(&s, "run")?;
    let going = wait("the first output times", Duration::from_secs(600), |s| {
        written(s) >= 2 || matches!(phase(s), "done" | "failed")
    })?;
    if phase(&going) != "running" {
        return Err(format!("the run should be going: {going}"));
    }
    press(&going, "stop")?;
    let stopped = wait("the run stopped", Duration::from_secs(30), |s| {
        phase(s) == "stopped"
    })?;
    let kept = written(&stopped);
    let status = run_of(&stopped)["status"].as_str().unwrap_or_default();
    if kept < 2 || !status.starts_with("Stopped at ") {
        return Err(format!("a stop should keep the times computed: {stopped}"));
    }
    std::thread::sleep(Duration::from_secs(2));
    if written(&stats()?) != kept {
        return Err("nothing runs on after a stop".to_owned());
    }
    // the dose to none: the slider's low end, scrolled into the inputs' view
    let [px0, py0, px1, _] = rect(&run_of(&stopped)["places"]["panel"])
        .ok_or_else(|| format!("no run panel: {stopped}"))?;
    let seen = wait("the dose slider seen", Duration::from_secs(10), |s| {
        if rect(&run_of(s)["places"]["dose"]).is_none() {
            let _ = wheel(0.5 * (px0 + px1), py0 + 120.0, 120.0);
            false
        } else {
            true
        }
    })?;
    let [x0, y0, _, y1] =
        rect(&run_of(&seen)["places"]["dose"]).ok_or_else(|| format!("no dose slider: {seen}"))?;
    point(x0 + 2.0, 0.5 * (y0 + y1), true)?;
    let none = wait("the dose at none", Duration::from_secs(10), |s| {
        hcc_of(s)["form"]["dose_nm"] == 0.0
    })?;
    if !eval("() => location.search")?
        .as_str()
        .unwrap_or_default()
        .contains("hcc.dose=0")
    {
        return Err("the address should hold the dose of none".to_owned());
    }
    press(&none, "run")?;
    let done = ended(Duration::from_secs(600))?;
    if phase(&done) != "done" || hcc_of(&done)["settings"]["dose_nm"] != 0.0 {
        return Err(format!("the control should run to its end: {done}"));
    }
    Ok(())
}

/// the_hcc_page_holds_at_390_and_1280_px: on a phone and a desktop, dark and light, the panel,
/// its buttons and the time bar stay where they were before the run to its end, and the page
/// is never wider than its window.
fn holds(base: &str, out: &Path) -> Result<(), String> {
    for (viewport, name) in [("1280x800x1", "1280"), ("390x844x3,mobile,touch", "390")] {
        open("data:text/html,<title>HCC</title>")?;
        axi(&["emulate", "--viewport", viewport])?;
        for theme in ["dark", "light"] {
            let s = ready(&format!("{base}?scene=hcc&hcc.days=1&theme={theme}"))?;
            let _ = axi(&[
                "screenshot",
                &out.join(format!("e2e-run-hcc-{name}-{theme}-ready.png"))
                    .to_string_lossy(),
            ]);
            let placed = glance()?["layout"].clone();
            if placed["timeline"].is_null() {
                return Err(format!(
                    "at {name} px ({theme}) the time bar should be held before the run: {placed}"
                ));
            }
            press(&s, "run")?;
            let start = Instant::now();
            let mut seen = Vec::new();
            loop {
                let g = glance()?;
                let w = g["written"].as_u64().unwrap_or(0);
                if g["layout"] != placed {
                    return Err(format!(
                        "at {name} px ({theme}) the page moved as the run went: {placed} then, \
                         at {w} written ({}), {}",
                        g["phase"], g["layout"]
                    ));
                }
                if seen.last() != Some(&w) {
                    seen.push(w);
                }
                if g["phase"] == "done" || g["phase"] == "failed" {
                    break;
                }
                if start.elapsed() > Duration::from_secs(600) {
                    return Err(format!("at {name} px ({theme}) the run did not end: {g}"));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let last = stats()?;
            if phase(&last) != "done" {
                return Err(format!("at {name} px ({theme}) the run should end: {last}"));
            }
            let shot = out.join(format!("e2e-run-hcc-{name}-{theme}.png"));
            axi(&["screenshot", &shot.to_string_lossy()])?;
            backed(&shot, theme, &format!("at {name} px"))?;
            let window = placed["page"][0].as_f64().unwrap_or(0.0);
            let wide = placed["page"][1].as_f64().unwrap_or(f64::MAX);
            if wide > window {
                return Err(format!(
                    "at {name} px ({theme}) the page should fit its window: {placed}"
                ));
            }
        }
    }
    Ok(())
}

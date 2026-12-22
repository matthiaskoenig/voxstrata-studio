//! The HCC demo in the browser (`?scene=hcc`): voxstrata's voxel engine runs the tumour in the
//! run worker, Studio writes each output time into the page's `result/5` store as it comes and
//! shows it in 3D, the exclusive model's states in their own colours; the initial tumour is an
//! ellipsoid whose core is resistant; the store offers the velocity's and the drug's vectors; its
//! archive downloads without touching the page's address; a grid of 60 (50 um voxels) runs and
//! draws; a stopped run keeps its times and a control without drug runs after it; the page
//! holds still at 390 px and 1280 px, light and dark. Run by `cargo xtask web-e2e run`.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::run::{
    COUNT_RUN_WORKERS, console_clean, glance, phase, press, ready, run_of, run_workers, wait,
    written,
};
use super::{axi, check, eval, open, point, rect, stats};

/// Run the checks of the HCC demo.
pub fn checks(base: &str, out: &Path, failed: &mut Vec<String>) -> Result<(), String> {
    open("data:text/html,<title>HCC</title>")?;
    axi(&["emulate", "--viewport", "1280x800x1"])?;
    let mut run = |name: &str, result: Result<(), String>| {
        check(name, result.and_then(|()| console_clean()), failed);
    };
    run("an_hcc_run_draws_in_3d_with_its_states", states(base, out));
    run("hcc_at_50_um_renders_a_60_cubed_grid", sixty(base, out));
    run(
        "a_stopped_hcc_run_keeps_its_times_and_a_control_without_drug_runs_after",
        control(base),
    );
    run("the_hcc_page_holds_at_390_and_1280_px", holds(base, out));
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

/// Have the page's anchors keep what they would download (`e2e_saved`), not save it.
const KEEP_DOWNLOADS: &str = "() => { \
    window.e2e_saved = null; \
    HTMLAnchorElement.prototype.click = function () { \
      window.e2e_saved = { name: this.download, href: this.href }; }; \
    return 1 }";

/// The names of the files of the archive the page saved last (a ZIP read by its directory).
const SAVED_NAMES: &str = "async () => { \
    const saved = window.e2e_saved; if (!saved) return null; \
    const bytes = new Uint8Array(await (await fetch(saved.href)).arrayBuffer()); \
    const v = new DataView(bytes.buffer); const end = bytes.length - 22; \
    if (v.getUint32(end, true) !== 0x06054b50) return { name: saved.name, error: 'no end' }; \
    const count = v.getUint16(end + 10, true); let at = v.getUint32(end + 16, true); \
    const names = []; const text = new TextDecoder(); \
    for (let i = 0; i < count; i += 1) { \
      const n = v.getUint16(at + 28, true), x = v.getUint16(at + 30, true), c = v.getUint16(at + 32, true); \
      names.push(text.decode(bytes.subarray(at + 46, at + 46 + n))); at += 46 + n + x + c; } \
    return { name: saved.name, bytes: bytes.length, names } }";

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
    // the archive, saved through the page without touching its address
    let before = eval("() => [location.href, history.length]")?;
    eval(KEEP_DOWNLOADS)?;
    press(&drawn, "download")?;
    let saved = wait("the archive saved", Duration::from_secs(60), |s| {
        !hcc_of(s)["saved"].is_null()
    })?;
    if hcc_of(&saved)["saved"]["name"] != "hcc-exclusive-20.zip" {
        return Err(format!("the archive should be saved: {}", hcc_of(&saved)));
    }
    let zip = eval(SAVED_NAMES)?;
    let names: Vec<&str> = zip["names"]
        .as_array()
        .map(|n| n.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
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
    if let Some(missing) = wanted.iter().find(|w| !names.contains(w)) {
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
    for (viewport, name) in [("1280x800x1", "1280"), ("390x844x1,mobile,touch", "390")] {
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
            let _ = axi(&[
                "screenshot",
                &out.join(format!("e2e-run-hcc-{name}-{theme}.png"))
                    .to_string_lossy(),
            ]);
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

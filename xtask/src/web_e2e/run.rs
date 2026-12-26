//! Runs in the browser: the lobule demo (`?scene=`) is a study of the builder, meshed and simulated
//! in its run worker, on all cores where its service worker (`coi.js`) isolates it, and Studio
//! follows the run's store as the output times come: the time bar fills and follows the newest,
//! a pinned point's course grows, and a page hidden follows its run all the same; the 3D slab
//! opens in the 3D view with its first output time, and a stop keeps what was computed; without
//! isolation (`?coi=0`) the run is on one core and says why; where its kernel workers do not
//! start the run is on one core, says why, and the next run starts them; the run worker ends
//! with its run and as the page is left; the page's service worker lets a range read by, its
//! 206 intact; the page holds still at 390 px and 1280 px from its first output time to
//! its last, in the light and the dark theme. Every check fails on a console error. `cargo
//! xtask web-e2e run` runs these alone (`run <part of a name>`: those named so).

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{axi, check, console_errors, eval, open, point, rect, stats};

/// What the window tells of the run of its study (`stats().study.run`).
pub(super) fn study_run(s: &Value) -> &Value {
    &s["study"]["run"]
}

/// How far the run of the study is (`done`, `running`).
pub(super) fn state(s: &Value) -> &str {
    study_run(s)["state"].as_str().unwrap_or_default()
}

/// Whether the run of the study ended.
pub(super) fn ended(s: &Value) -> bool {
    matches!(state(s), "done" | "failed" | "broken" | "stopped")
}

/// Whether the study is a demo that is checked, its Run on.
pub(super) fn may_run(s: &Value) -> bool {
    let study = &s["study"];
    s["settled"] == true
        && study["open"]["demo"]["id"].is_string()
        && study["open"]["errors"] == 0
        && study_run(s)["off"].is_null()
        && study_run(s)["run_at"].is_array()
}

/// The lines under the state of the run: its mesh, its cores, its times, its inflow.
pub(super) fn lines(s: &Value) -> Vec<String> {
    let lines = study_run(s)["lines"].as_array();
    let lines = lines.into_iter().flatten().filter_map(Value::as_str);
    lines.map(str::to_owned).collect()
}

/// A click on the button `name` (`run_at`, `stop_at`) of the study's run.
fn click(s: &Value, name: &str) -> Result<(), String> {
    let [x0, y0, x1, y1] =
        rect(&study_run(s)[name]).ok_or_else(|| format!("no button {name}: {s}"))?;
    point(0.5 * (x0 + x1), 0.5 * (y0 + y1), true)
}

/// The page at `url` with its demo open, checked and ready to run (its isolation settled: a first
/// visit registers the service worker and loads once more).
pub(super) fn demo(url: &str) -> Result<Value, String> {
    open(url)?;
    wait("the demo may run", Duration::from_secs(120), may_run)
}

/// The run panel of the HCC demo (`stats().run`), null where the page has none.
pub(super) fn run_of(s: &Value) -> &Value {
    &s["run"]
}

pub(super) fn phase(s: &Value) -> &str {
    run_of(s)["phase"].as_str().unwrap_or_default()
}

/// The output times the store open holds (none open: 0).
pub(super) fn written(s: &Value) -> u64 {
    s["written"].as_u64().unwrap_or(0)
}

/// Wait up to `limit` for `ok` of the page's stats; the last.
pub(super) fn wait(
    what: &str,
    limit: Duration,
    ok: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let start = Instant::now();
    loop {
        let s = stats()?;
        if ok(&s) {
            return Ok(s);
        }
        if start.elapsed() > limit {
            return Err(format!("{what}: not within {limit:?}; the window: {s}"));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A quick look at the page as the run of a demo goes, as [`glance`]: the state of the run, where
/// the button that started it is, and where the views, the totals and the time bar are.
fn look() -> Result<Value, String> {
    eval(
        "() => { const s = JSON.parse(window.studio.stats()); const run = s.study.run; \
         const d = document.documentElement; \
         return { written: s.written ?? 0, time: s.time ?? 0, times: s.times ?? 0, \
         state: run.state, why: run.why, \
         layout: { run: run.run_at, page: [innerWidth, d.scrollWidth] }, \
         store: { panels: s.places?.panels ?? null, totals: s.places?.totals ?? null, \
         timeline: s.places?.timeline ?? null } } }",
    )
}

/// A quick look at the page as a run goes (cheaper than its whole stats, so that a fast run's
/// output times are seen as they come): how far the store is written, the time shown, the
/// panel's phase, the times, and where the run panel, the views and the time bar are.
pub(super) fn glance() -> Result<Value, String> {
    eval(
        "() => { const s = JSON.parse(window.studio.stats()); \
         const d = document.documentElement; \
         return { written: s.written ?? 0, time: s.time ?? 0, playing: !!s.playing, \
         times: s.times ?? 0, phase: s.run?.phase ?? '', \
         layout: { panel: s.run?.places?.panel, run: s.run?.places?.run, \
         timeline: s.places?.timeline, page: [innerWidth, d.scrollWidth] }, \
         store: { panels: s.places?.panels ?? null, totals: s.places?.totals ?? null } } }",
    )
}

/// A click on the run panel's button `name` (`run`, `stop`).
pub(super) fn press(s: &Value, name: &str) -> Result<(), String> {
    let [x0, y0, x1, y1] =
        rect(&run_of(s)["places"][name]).ok_or_else(|| format!("no {name} button: {s}"))?;
    point(0.5 * (x0 + x1), 0.5 * (y0 + y1), true)
}

/// Whether the page is cross-origin isolated.
fn isolated() -> Result<bool, String> {
    Ok(eval("() => self.crossOriginIsolated")? == true)
}

/// The HCC demo's page ready to run (its isolation settled: a first visit registers the service worker
/// and loads once more).
pub(super) fn ready(url: &str) -> Result<Value, String> {
    open(url)?;
    wait("the page is ready to run", Duration::from_secs(120), |s| {
        phase(s) == "ready"
    })
}

pub(super) fn console_clean() -> Result<(), String> {
    let errors = console_errors()?;
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("the console: {errors:?}"))
    }
}

/// Run the checks of runs in the browser (`only`: those whose names hold it, the HCC demo's
/// too).
pub fn checks(
    base: &str,
    out: &Path,
    failed: &mut Vec<String>,
    only: Option<&str>,
) -> Result<(), String> {
    let _ = axi(&["stop"]);
    open("data:text/html,<title>Runs</title>")?;
    axi(&["emulate", "--viewport", "1280x800x1"])?;
    let wanted = |name: &str| only.is_none_or(|o| name.contains(o));
    let mut run = |name: &str, check_it: &dyn Fn() -> Result<(), String>| {
        if wanted(name) {
            check(name, check_it().and_then(|()| console_clean()), failed);
        }
    };
    run("a_lobule_run_fills_the_time_bar", &|| fills(base, out));
    run(
        "the_inputs_of_a_lobule_link_are_the_studys_and_stay_in_the_address",
        &|| inputs(base, out),
    );
    run("the_demos_of_the_bundle_are_what_m2_ran", &|| {
        recorded(base, out)
    });
    run(
        "every_number_of_the_demos_form_takes_every_key_that_is_typed",
        &|| typed(base, out),
    );
    run(
        "a_hidden_page_follows_its_run_and_shows_the_newest_time_again",
        &|| hidden(base, out),
    );
    run(
        "the_3d_slab_opens_in_the_3d_view_with_its_first_frame",
        &|| slab(base, out),
    );
    run(
        "without_isolation_the_run_uses_one_core_and_says_why",
        &|| one_core(base, out),
    );
    run(
        "a_pool_which_does_not_start_leaves_the_run_on_one_core_and_the_next_starts_it",
        &|| no_pool(base),
    );
    run(
        "the_run_worker_ends_with_its_run_and_as_the_page_is_left",
        &|| worker_ends(base),
    );
    run(
        "a_range_read_passes_the_service_worker_by_with_its_206",
        &|| range_read(base),
    );
    run(
        "a_request_of_the_developer_tools_passes_the_service_worker_by",
        &|| devtools_request(base),
    );
    run("the_run_page_holds_at_390_and_1280_px", &|| {
        holds(base, out)
    });
    // (it looks at the console itself: its store has no totals and no vessels)
    let name = "a_page_runs_a_study_on_a_server_of_another_origin";
    if wanted(name) {
        check(name, super::server::runs_there(base, out), failed);
    }
    super::hcc::checks(base, out, failed, only)?;
    let _ = axi(&["emulate", "--viewport", "1280x900x1"]);
    Ok(())
}

/// the_inputs_of_a_lobule_link_are_the_studys_and_stay_in_the_address: the `lobule.*` of a link are
/// values of the scene and of the study, and the address names them still once the page is loaded
/// again; a slab is the bundle's own; the start page lists the demos.
fn inputs(base: &str, out: &Path) -> Result<(), String> {
    let link = format!("{base}?scene=lobule2d&lobule.radius=250&lobule.minutes=5&theme=light");
    for again in [false, true] {
        let s = match again {
            false => demo(&link)?,
            true => {
                eval("() => { setTimeout(() => location.reload(), 0); return 1 }")?;
                std::thread::sleep(Duration::from_secs(2));
                wait("the demo again", Duration::from_secs(120), may_run)?
            }
        };
        let open = &s["study"]["open"];
        let radius = &open["scene"]["mesh"]["lobule_radius_um"];
        let time = &open["study"]["time"];
        let times = time["outputs"].as_array().map(Vec::len);
        if radius != 250 || time["end"] != 300 || times != Some(6) || open["unsaved"] == true {
            return Err(format!("the study should hold the link's values: {open}"));
        }
        std::thread::sleep(Duration::from_secs(1));
        let address = eval("() => location.search")?;
        let address = address.as_str().unwrap_or_default();
        let is_named = |part: &str| address.contains(part);
        if !["scene=lobule2d", "lobule.radius=250", "lobule.minutes=5"]
            .map(is_named)
            .iter()
            .all(|is| *is)
        {
            return Err(format!("the address should name the inputs: {address}"));
        }
    }
    picture(out, "e2e-run-demo.png");
    let s = demo(&format!("{base}?scene=slab3d150"))?;
    let mesh = &s["study"]["open"]["scene"]["mesh"];
    if !mesh["axial"].is_object() {
        return Err(format!("the slab's scene should be the bundle's: {mesh}"));
    }
    open(&format!("{base}?theme=light"))?;
    wait("the start page", Duration::from_secs(60), |s| {
        s["address_field"].is_array()
    })?;
    picture(out, "e2e-run-demos-listed.png");
    Ok(())
}

pub(super) fn picture(out: &Path, name: &str) {
    let _ = axi(&["screenshot", &out.join(name).to_string_lossy()]);
}

/// the_demos_of_the_bundle_are_what_m2_ran: the study and the scene that a link of M2 opens are those
/// M2 sent to the engine for it (`tests/m2_runs`), and the bundle's live inputs are the files that
/// Studio's own tests read (`tests/live`).
fn recorded(base: &str, out: &Path) -> Result<(), String> {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/voxstrata-studio/tests");
    let read = |path: &Path| std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()));
    for name in ["demo.study.json", "slab_h75.scene.json", "slab.scene.json"] {
        let held = read(&tests.join("live").join(name))?;
        if held != read(&out.join("voxstrata/live").join(name))? {
            return Err(format!(
                "tests/live/{name} should be the bundle's: take the bundle's, and see that \
                 tests/m2_runs still holds"
            ));
        }
    }
    for name in ["lobule2d", "lobule2d-changed", "slab3d", "slab3d150"] {
        let was = read(&tests.join(format!("m2_runs/{name}.json")))?;
        let was: Value = serde_json::from_slice(&was).map_err(|e| e.to_string())?;
        let link = was["link"].as_str().ok_or("a recording without a link")?;
        let s = demo(&format!("{base}?{link}"))?;
        for part in ["study", "scene"] {
            same(part, &was[part], &s["study"]["open"][part])
                .map_err(|why| format!("{name} should be as M2 ran it: {why}"))?;
        }
    }
    Ok(())
}

/// Whether `a` and `b` are the same values, whole numbers written as `300` or as `300.0`; else where
/// they differ.
fn same(at: &str, a: &Value, b: &Value) -> Result<(), String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => Ok(()),
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            let mut both = x.iter().zip(y).enumerate();
            both.try_for_each(|(i, (x, y))| same(&format!("{at}/{i}"), x, y))
        }
        (Value::Object(x), Value::Object(y)) if x.len() == y.len() => x
            .iter()
            .try_for_each(|(key, x)| same(&format!("{at}/{key}"), x, &y[key])),
        _ if a == b => Ok(()),
        _ => Err(format!("{at}: {a} and {b}")),
    }
}

/// every_number_of_the_demos_form_takes_every_key_that_is_typed: the keys of a keyboard, one after
/// another, are all in the number that was clicked, though the first of them brings lines above it
/// (what the link does not hold, what is wrong with another number).
fn typed(base: &str, out: &Path) -> Result<(), String> {
    for (name, keys, pointer) in [
        ("lobule.radius", "250", "/mesh/lobule_radius_um"),
        ("lobule.rings", "12", "/mesh/rings"),
        ("lobule.jitter", "0.125", "/mesh/jitter"),
        ("lobule.seed", "123", "/mesh/seed"),
        ("lobule.central", "145", "/mesh/centre/radius_um"),
        ("lobule.portal", "145", "/mesh/corner/radius_um"),
        ("lobule.wall", "12.5", "/mesh/size/wall_um"),
        ("lobule.interior", "100", "/mesh/size/interior_um"),
        ("lobule.minutes", "45", "/time/end"),
    ] {
        let s = demo(&format!("{base}?scene=lobule2d&theme=light"))?;
        let at = &s["study"]["open"]["demo"]["fields_at"][name];
        let [x0, y0, x1, y1] = rect(at).ok_or_else(|| format!("no field {name}: {s}"))?;
        point(0.5 * (x0 + x1), 0.5 * (y0 + y1), true)?;
        std::thread::sleep(Duration::from_millis(300));
        axi(&["press", "Control+a"])?;
        for key in keys.chars() {
            axi(&["press", &key.to_string()])?;
        }
        std::thread::sleep(Duration::from_millis(500));
        let open = &stats()?["study"]["open"];
        let (part, scale) = match pointer {
            "/time/end" => ("study", 60.0),
            _ => ("scene", 1.0),
        };
        let want = scale * keys.parse::<f64>().map_err(|e| e.to_string())?;
        let holds = open[part].pointer(pointer).and_then(Value::as_f64);
        if holds != Some(want) {
            return Err(format!(
                "{name} should hold every key of {keys}: {pointer} is {holds:?} and not {want}"
            ));
        }
        if name == "lobule.central" {
            picture(out, "e2e-run-demo-typed.png");
        }
    }
    Ok(())
}

/// a_lobule_run_fills_the_time_bar: the 2D lobule, isolated by the page's service worker, runs
/// on more than one core; Studio opens its store at the mesh and follows it, the time bar
/// filling to the end and the newest output time shown; a point pinned by the link has its
/// course over every output time; the panel says it is done.
fn fills(base: &str, out: &Path) -> Result<(), String> {
    let s = demo(&format!("{base}?scene=lobule2d&pins=150,0"))?;
    if !isolated()? {
        return Err("the page should be cross-origin isolated by coi.js".to_owned());
    }
    let cores = eval("() => navigator.hardwareConcurrency")?
        .as_u64()
        .unwrap_or(1);
    if !study_run(&s)["alone"].is_null() {
        return Err(format!(
            "the run should not be on one core: {}",
            study_run(&s)
        ));
    }
    click(&s, "run_at")?;
    // the time bar fills: written grows by steps, the newest shown as it comes
    let mut seen = Vec::new();
    let start = Instant::now();
    loop {
        let g = look()?;
        let w = g["written"].as_u64().unwrap_or(0);
        let times = g["times"].as_u64().unwrap_or(0);
        if seen.last() != Some(&w) {
            seen.push(w);
        }
        // shown a frame later than it is read: look again where it is not yet
        if w > 0 && g["time"].as_u64() != Some(w - 1) && g["state"] == "running" {
            std::thread::sleep(Duration::from_millis(100));
            let again = look()?;
            let w2 = again["written"].as_u64().unwrap_or(0);
            if w2 == w && again["time"].as_u64() != Some(w - 1) {
                return Err(format!("the newest output time should be shown: {again}"));
            }
        }
        if g["state"] == "done" && w == times {
            break;
        }
        if g["state"] == "failed"
            || g["state"] == "broken"
            || start.elapsed() > Duration::from_secs(300)
        {
            return Err(format!("the run should end: {}", stats()?));
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let done = wait(
        "the run's store read to its end",
        Duration::from_secs(30),
        |s| s["settled"] == true,
    )?;
    let filling = seen.iter().filter(|w| (1..31).contains(*w)).count();
    let times = done["times"].as_u64().unwrap_or(0);
    if times != 31 || filling < 2 || done["time"].as_u64() != Some(times - 1) {
        return Err(format!(
            "31 output times should fill the time bar, the last shown: seen {seen:?}; {done}"
        ));
    }
    let run = study_run(&done);
    if run["written"] != 31 || run["cores"] != cores {
        return Err(format!(
            "the run should be at 31 of 31, on {cores} cores: {run}"
        ));
    }
    let said = lines(&done);
    let is_told = |start: &str| said.iter().any(|line| line.starts_with(start));
    if !is_told("Meshed in ") || !is_told("Cells\u{a0}") {
        return Err(format!(
            "the panel should say its mesh and its times: {said:?}"
        ));
    }
    // what flows in through the portal veins, as the engine says it (um^2/s in 2D)
    let inflow = said.last().map_or("", String::as_str);
    let flows = inflow
        .strip_prefix("Portal inflow ")
        .is_some_and(|v| v.starts_with(|c: char| ('1'..='9').contains(&c)));
    if !flows || !inflow.ends_with("\u{b5}m\u{b2}/s") {
        return Err(format!(
            "the panel should say the portal inflow: {inflow:?}"
        ));
    }
    // the pinned point's course grew with the frames: a value at every output time
    let values = done["courses"][0]["lines"][0]["values"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let known = values.iter().filter(|v| v.is_number()).count();
    if known != 31 {
        return Err(format!(
            "the pinned point should have a value at each of the 31 output times: {known}; {done}"
        ));
    }
    // the totals over time, as read: an amount has a value at every output time, the first
    // included (next to none of the substrate before it has flowed in), and a rate, a mean
    // over the interval up to its time, at every time but the first; both are drawn over one
    // span of time (the window's tests)
    let totals = done["totals"].as_array().cloned().unwrap_or_default();
    let amount = totals
        .iter()
        .find(|t| t["name"] == "S.amount")
        .ok_or_else(|| format!("the amount of S should be among the totals shown: {totals:?}"))?;
    let values: Vec<Option<f64>> = amount["values"]
        .as_array()
        .map(|a| a.iter().map(Value::as_f64).collect())
        .unwrap_or_default();
    let first_s = amount["times"][0].as_f64();
    let at_its_time = values.len() == 31
        && values.iter().all(Option::is_some)
        && first_s == Some(0.0)
        && values[0].is_some_and(|v| v.abs() < 0.01 * values[30].unwrap_or(0.0).abs());
    if !at_its_time {
        return Err(format!(
            "the amount of S should have a value at each of the 31 output times from 0 s, next \
             to none at the first: {amount}"
        ));
    }
    let rate = totals
        .iter()
        .find(|t| t["name"] == "S.inflow.portal_wall")
        .ok_or_else(|| format!("the inflow of S should be among the totals shown: {totals:?}"))?;
    let known: Vec<bool> = rate["values"]
        .as_array()
        .map(|a| a.iter().map(Value::is_number).collect())
        .unwrap_or_default();
    if known.len() != 31 || known[0] || !known[1..].iter().all(|k| *k) {
        return Err(format!(
            "the inflow of S should have a value at each output time but the first: {rate}"
        ));
    }
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-run-lobule.png").to_string_lossy(),
    ]);
    Ok(())
}

/// Tell the page it is hidden (`hide`) or shown, as the Page Visibility API does as its tab is
/// put away or brought back: `document.hidden`, its `visibilityState`, and a
/// `visibilitychange`. (Headless Chrome hides no tab of its own.)
fn page_hidden(hide: bool) -> Result<(), String> {
    let js = if hide {
        "() => { Object.defineProperty(document, 'hidden', { configurable: true, get: () => true }); \
         Object.defineProperty(document, 'visibilityState', { configurable: true, \
           get: () => 'hidden' }); \
         document.dispatchEvent(new Event('visibilitychange')); return 1 }"
    } else {
        "() => { delete document.hidden; delete document.visibilityState; \
         document.dispatchEvent(new Event('visibilitychange')); return 1 }"
    };
    eval(js).map(|_| ())
}

/// a_hidden_page_follows_its_run_and_shows_the_newest_time_again: the lobule run's page is hidden
/// as it starts; eframe runs no ui pass while it is (the window's frames stay), yet the run's
/// frames reach its store and the store opens and is read as it grows, the view at its newest
/// time; shown again, the view is at the newest time, and the run goes on to its end.
fn hidden(base: &str, out: &Path) -> Result<(), String> {
    let s = demo(&format!("{base}?scene=lobule2d"))?;
    click(&s, "run_at")?;
    // (the click's pass first)
    std::thread::sleep(Duration::from_millis(300));
    page_hidden(true)?;
    let frames = |s: &Value| s["frames"].as_u64().unwrap_or(0);
    let before = stats()?;
    let start = Instant::now();
    let mut seen = Vec::new();
    let hidden = loop {
        let s = stats()?;
        let w = written(&s);
        if seen.last() != Some(&w) {
            seen.push(w);
        }
        // a pass already under way as the page hid may still end
        if frames(&s) > frames(&before) + 1 {
            page_hidden(false)?;
            return Err(format!(
                "no ui pass should run while the page is hidden: {} then {}",
                frames(&before),
                frames(&s)
            ));
        }
        if w > 0 && s["time"].as_u64() != Some(w - 1) {
            // (the store is read, then the view moved, in one pass)
            std::thread::sleep(Duration::from_millis(100));
            let again = stats()?;
            if written(&again) == w && again["time"].as_u64() != Some(w - 1) {
                page_hidden(false)?;
                return Err(format!(
                    "hidden, the view should be at the newest time: {again}"
                ));
            }
        }
        if w >= 3 {
            break s;
        }
        if state(&s) == "failed" || start.elapsed() > Duration::from_secs(180) {
            page_hidden(false)?;
            return Err(format!(
                "hidden, the run's times should reach its store: seen {seen:?}; {s}"
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    page_hidden(false)?;
    // (the store counts a time as soon as it is read, the view moves to it in the pass after:
    // each wait is for both)
    let newest = |s: &Value| written(s) >= 3 && s["time"].as_u64() == Some(written(s) - 1);
    wait(
        "the page shown draws again, at the newest time",
        Duration::from_secs(30),
        |s| frames(s) > frames(&hidden) && newest(s),
    )?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-run-hidden-shown.png").to_string_lossy(),
    ]);
    wait("the run ends", Duration::from_secs(300), |s| {
        state(s) == "done" && written(s) == s["times"].as_u64().unwrap_or(u64::MAX)
    })?;
    wait("the last time is shown", Duration::from_secs(10), newest)?;
    Ok(())
}

/// the_3d_slab_opens_in_the_3d_view_with_its_first_frame: the 75 um slab meshes in 3D, its store
/// opens in the 3D view (its volume made by the mesh worker), its first output time drawn; Stop
/// ends the run and keeps that time.
fn slab(base: &str, out: &Path) -> Result<(), String> {
    let s = demo(&format!("{base}?scene=slab3d"))?;
    click(&s, "run_at")?;
    let first = wait(
        "the slab's first output time",
        Duration::from_secs(400),
        |s| written(s) >= 1 || state(s) == "failed",
    )?;
    if state(&first) == "failed" {
        return Err(format!("the slab's run failed: {first}"));
    }
    if first["panel_views"][0] != "3d" || first["mesh_worker"] != true {
        return Err(format!(
            "the slab should open in the 3D view, held by the mesh worker: {first}"
        ));
    }
    let drawn = wait(
        "the first output time drawn",
        Duration::from_secs(120),
        |s| s["settled"] == true && s["mesh_failed"].as_u64().unwrap_or(0) == 0,
    )?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-run-slab.png").to_string_lossy(),
    ]);
    click(&drawn, "stop_at")?;
    let stopped = wait("the run stopped", Duration::from_secs(30), |s| {
        state(s) == "stopped"
    })?;
    let kept = written(&stopped);
    if kept < 1 || !stopped["store"].is_string() || study_run(&stopped)["written"] != kept {
        return Err(format!("a stop should keep the computed times: {stopped}"));
    }
    std::thread::sleep(Duration::from_secs(2));
    let later = stats()?;
    if written(&later) != kept {
        return Err(format!(
            "nothing runs on after a stop: {kept} then {}",
            written(&later)
        ));
    }
    Ok(())
}

/// without_isolation_the_run_uses_one_core_and_says_why: with `?coi=0` the page is not isolated;
/// the panel plans one core and says why, and the run runs on it to its end.
fn one_core(base: &str, out: &Path) -> Result<(), String> {
    let s = demo(&format!("{base}?scene=lobule2d&coi=0"))?;
    if isolated()? {
        return Err("with coi=0 the page should not be isolated".to_owned());
    }
    let why = "the link turns cross-origin isolation off (coi=0)";
    if study_run(&s)["alone"] != why {
        return Err(format!("the panel should say: {why}; {s}"));
    }
    click(&s, "run_at")?;
    let done = wait("the run on one core", Duration::from_secs(300), |s| {
        ended(s)
    })?;
    if state(&done) != "done" || study_run(&done)["cores"] != 1 {
        return Err(format!(
            "the run should end on one core, saying why: {done}"
        ));
    }
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-run-one-core.png").to_string_lossy(),
    ]);
    Ok(())
}

/// the_run_page_holds_at_390_and_1280_px: on a phone and a desktop, in the dark and the light
/// theme, the Run button stays where it was before the run, the views, the totals and the time bar
/// where the result's opening put them (the layout looked at as each output time comes) to the last
/// output time, and the page is never wider than its window; so it is for the first output times of
/// the 3D slab, with its slice bar.
fn holds(base: &str, out: &Path) -> Result<(), String> {
    // (a phone of 3 device pixels a CSS pixel: the browser's emulation tells the canvas's
    // device pixels as its CSS size, which Studio checks and sizes it by the ratio instead,
    // `voxstrata_studio_web::device_pixels`)
    for (viewport, name) in [("1280x800x1", "1280"), ("390x844x3,mobile,touch", "390")] {
        // emulated on a page at rest (a store's page drawing may keep the driver past its
        // deadline)
        open("data:text/html,<title>Runs</title>")?;
        axi(&["emulate", "--viewport", viewport])?;
        for theme in ["dark", "light"] {
            let s = demo(&format!("{base}?scene=lobule2d&theme={theme}"))?;
            let _ = axi(&[
                "screenshot",
                &out.join(format!("e2e-run-{name}-{theme}-ready.png"))
                    .to_string_lossy(),
            ]);
            let placed = look()?["layout"].clone();
            click(&s, "run_at")?;
            // the views, the totals and the time bar from when the result opens
            let mut store: Option<Value> = None;
            let mut seen = Vec::new();
            let start = Instant::now();
            let last = loop {
                let g = look()?;
                let now = &g["layout"];
                let w = g["written"].as_u64().unwrap_or(0);
                if *now != placed {
                    return Err(format!(
                        "at {name} px ({theme}) the page moved as the run went: {placed} \
                         then, at {w} written, {now}"
                    ));
                }
                if g["store"]["panels"]
                    .as_array()
                    .is_some_and(|p| !p.is_empty())
                {
                    match &store {
                        None => store = Some(g["store"].clone()),
                        Some(first) if *first != g["store"] => {
                            return Err(format!(
                                "at {name} px ({theme}) the views, the totals or the time bar moved \
                                 as output times came: {first} then, at {w} written, {}",
                                g["store"]
                            ));
                        }
                        Some(_) => {}
                    }
                }
                if seen.last() != Some(&w) {
                    seen.push(w);
                }
                if g["state"] == "done" || g["state"] == "failed" {
                    break stats()?;
                }
                if start.elapsed() > Duration::from_secs(300) {
                    return Err(format!("at {name} px ({theme}) the run did not end: {s}"));
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            if state(&last) != "done" || seen.len() < 2 || store.is_none() {
                return Err(format!(
                    "at {name} px ({theme}) the run should end, its times looked at as they \
                     came: {seen:?}; {last}"
                ));
            }
            let _ = axi(&[
                "screenshot",
                &out.join(format!("e2e-run-{name}-{theme}.png"))
                    .to_string_lossy(),
            ]);
            let window = placed["page"][0].as_f64().unwrap_or(0.0);
            let wide = placed["page"][1].as_f64().unwrap_or(f64::MAX);
            let opened = store.unwrap_or_default();
            let is_there = |of: &str| opened[of].is_array();
            if wide > window || !is_there("totals") || !is_there("timeline") {
                return Err(format!(
                    "at {name} px ({theme}) the page should fit its window and show the totals \
                     and the time bar: \
                     {placed} {opened}"
                ));
            }
            // (at 1280 px between the outline and the form, as the views are)
            let across = |[x0, _, x1, _]: [f64; 4]| match name {
                "390" => x0 <= 1.0 && x1 >= window - 1.0,
                _ => {
                    let views = opened["panels"].as_array().into_iter().flatten();
                    let mut views = views.filter_map(rect);
                    x1 - x0 > 0.5 * window && views.all(|v| x0 <= v[0] && x1 >= v[2])
                }
            };
            if !rect(&opened["timeline"]).is_some_and(across) {
                return Err(format!(
                    "at {name} px ({theme}) the time bar should reach across the window: {opened}"
                ));
            }
        }
        slab_holds(base, name)?;
    }
    Ok(())
}

/// The slab's page at `name` px holds its Run button from before the run, and its views and its time
/// bar from the result's opening through its first output times, then is stopped.
fn slab_holds(base: &str, name: &str) -> Result<(), String> {
    let s = demo(&format!("{base}?scene=slab3d"))?;
    let placed = look()?["layout"].clone();
    click(&s, "run_at")?;
    let start = Instant::now();
    let mut store: Option<Value> = None;
    let shown = |g: &Value| {
        let is_there = g["store"]["panels"]
            .as_array()
            .is_some_and(|p| !p.is_empty());
        is_there.then(|| g["store"].clone())
    };
    loop {
        let g = look()?;
        let w = g["written"].as_u64().unwrap_or(0);
        if store.is_some() && shown(&g) != store {
            return Err(format!(
                "at {name} px the slab's views or its time bar moved: {store:?} then {}",
                g["store"]
            ));
        }
        store = store.or_else(|| shown(&g));
        if g["layout"] != placed {
            return Err(format!(
                "at {name} px the slab's page moved as the run went: {placed} then, at {w} \
                 written ({}), {}",
                g["state"], g["layout"]
            ));
        }
        if g["state"] == "failed" {
            return Err(format!("at {name} px the slab's run failed: {g}"));
        }
        if w >= 2 || g["state"] == "done" {
            break;
        }
        if start.elapsed() > Duration::from_secs(400) {
            return Err(format!(
                "at {name} px the slab's first output times did not come: {g}"
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // its first frames drawn, the page still where it was
    let drawn = wait("the slab's frame drawn", Duration::from_secs(120), |s| {
        s["settled"] == true
    })?;
    let now = look()?;
    if now["layout"] != placed || shown(&now) != store {
        return Err(format!(
            "at {name} px the slab's page moved as its frame was drawn: {placed} {store:?} then \
             {now}"
        ));
    }
    if state(&drawn) != "done" {
        click(&drawn, "stop_at")?;
        wait("the slab's run stopped", Duration::from_secs(30), |s| {
            state(s) == "stopped"
        })?;
    }
    Ok(())
}

/// The run workers the page made, and those it ended (counted in the tab's session storage,
/// which outlives the page): `new Worker` and `terminate` watched from now on.
pub(super) const COUNT_RUN_WORKERS: &str = "() => { \
    if (window.e2e_counting) return 1; window.e2e_counting = true; \
    sessionStorage.setItem('e2e_run_made', '0'); sessionStorage.setItem('e2e_run_ended', '0'); \
    const add = (k) => sessionStorage.setItem(k, String(Number(sessionStorage.getItem(k)) + 1)); \
    const Made = window.Worker; const runs = new WeakSet(); \
    window.Worker = class extends Made { constructor(...a) { super(...a); \
      if (String(a[0]).includes('run-worker.js')) { runs.add(this); add('e2e_run_made'); } } }; \
    const end = Made.prototype.terminate; \
    Made.prototype.terminate = function () { \
      if (runs.has(this)) { runs.delete(this); add('e2e_run_ended'); } return end.call(this); }; \
    window.e2e_terminate = end; \
    return 1 }";

/// The run workers made and ended since [`COUNT_RUN_WORKERS`].
pub(super) fn run_workers() -> Result<(u64, u64), String> {
    let n = eval(
        "() => [Number(sessionStorage.getItem('e2e_run_made')), Number(sessionStorage.getItem('e2e_run_ended'))]",
    )?;
    Ok((n[0].as_u64().unwrap_or(0), n[1].as_u64().unwrap_or(0)))
}

/// a_pool_which_does_not_start_leaves_the_run_on_one_core_and_the_next_starts_it: the kernel
/// workers of a run made to fail as they start (as a browser which cannot start them): the run
/// goes on on one core and says why and what to do; the next run starts them and is on all
/// cores.
fn no_pool(base: &str) -> Result<(), String> {
    let s = demo(&format!("{base}?scene=lobule2d"))?;
    let cores = eval("() => navigator.hardwareConcurrency")?
        .as_u64()
        .unwrap_or(1);
    if !isolated()? || cores < 2 {
        return Err(format!(
            "the check needs an isolated page on more than one core: {cores} cores"
        ));
    }
    eval("() => { window.studio.fail_kernel_pool(); return 1 }")?;
    click(&s, "run_at")?;
    let done = wait("the run without its pool", Duration::from_secs(300), |s| {
        ended(s)
    })?;
    let why = "1 core: the kernel workers did not start; Run tries them again";
    if state(&done) != "done" || !lines(&done).iter().any(|line| line == why) {
        return Err(format!(
            "the run should end on one core, saying: {why}; {}",
            study_run(&done)
        ));
    }
    click(&done, "run_at")?;
    let again = wait("the next run", Duration::from_secs(300), ended)?;
    if state(&again) != "done" || study_run(&again)["cores"] != cores {
        return Err(format!(
            "the next run should start its kernel workers, on {cores} cores: {}",
            study_run(&again)
        ));
    }
    Ok(())
}

/// the_run_worker_ends_with_its_run_and_as_the_page_is_left: a run done ends its worker (whose
/// memory, idle, would stay); a page left while it runs goes into the back/forward cache with
/// its run worker ended, and is loaded again when shown from there.
fn worker_ends(base: &str) -> Result<(), String> {
    let search = "?scene=slab3d150";
    let s = demo(&format!("{base}?scene=lobule2d"))?;
    eval(COUNT_RUN_WORKERS)?;
    click(&s, "run_at")?;
    wait("the run", Duration::from_secs(300), ended)?;
    let (made, ended) = run_workers()?;
    if (made, ended) != (1, 1) {
        return Err(format!(
            "a run done should end its worker: {made} made, {ended} ended"
        ));
    }
    // one that is stopped
    let s = demo(&format!("{base}?scene=slab3d150"))?;
    eval(COUNT_RUN_WORKERS)?;
    click(&s, "run_at")?;
    let s = wait("the slab's run", Duration::from_secs(60), |s| {
        matches!(state(s), "meshing" | "running") && study_run(s)["stop_at"].is_array()
    })?;
    click(&s, "stop_at")?;
    wait("the run stopped", Duration::from_secs(30), |s| {
        state(s) == "stopped"
    })?;
    let (made, ended) = run_workers()?;
    if (made, ended) != (1, 1) {
        return Err(format!(
            "a run stopped should end its worker: {made} made, {ended} ended"
        ));
    }
    // left while the slab meshes (some seconds): its worker ends as the page goes
    let s = demo(&format!("{base}{search}"))?;
    eval(COUNT_RUN_WORKERS)?;
    super::mark_the_page()?;
    click(&s, "run_at")?;
    wait("the slab's run going", Duration::from_secs(60), |s| {
        matches!(state(s), "meshing" | "running")
    })?;
    let (made, ended) = run_workers()?;
    if (made, ended) != (1, 0) {
        return Err(format!(
            "the slab's run should have its worker: {made} made, {ended} ended"
        ));
    }
    open(&format!("{base}?synthetic=32"))?;
    wait("the next page draws", Duration::from_secs(60), |s| {
        s["settled"] == true
    })?;
    axi(&["back"])?;
    super::back_on(search, may_run)?;
    let (made, ended) = run_workers()?;
    if (made, ended) != (1, 1) {
        return Err(format!(
            "the page left should end its run worker: {made} made, {ended} ended"
        ));
    }
    Ok(())
}

/// a_request_of_the_developer_tools_passes_the_service_worker_by: a request of a run's page
/// with `cache: 'only-if-cached'` and a mode other than `same-origin` (as the developer tools
/// send) is one which a service worker's `fetch` refuses, so `coi.js` leaves it to the browser:
/// the navigation to a run and a worker's script so asked go unanswered, as asked otherwise they
/// are answered (`coi.js` run on the page with a `fetch` which refuses as a service worker's).
fn devtools_request(base: &str) -> Result<(), String> {
    const ASK: &str = "async () => { \
        const code = await (await fetch('coi.js')).text(); \
        const on = {}; const here = location.href; \
        const self = { registration: { scope: new URL('.', here).href }, \
          addEventListener: (k, f) => { on[k] = f; }, skipWaiting() {}, clients: { claim() {} } }; \
        const refusing = (r) => { \
          if (r.cache === 'only-if-cached' && r.mode !== 'same-origin') \
            throw new TypeError('only-if-cached can be set only with same-origin mode'); \
          return Promise.resolve(new Response('')); }; \
        new Function('self', 'fetch', code)(self, refusing); \
        const answered = (request) => { let a = false, threw = null; \
          try { on.fetch({ request, respondWith: () => { a = true; } }); } \
          catch (e) { threw = String(e); } return threw ?? a; }; \
        const run = new URL('?scene=lobule2d', here).href; \
        const worker = new URL('run-worker.js', here).href; \
        const page = (cache) => ({ url: run, mode: 'navigate', destination: 'document', cache, \
          referrer: '' }); \
        const script = (cache) => ({ url: worker, mode: 'cors', \
          destination: 'worker', cache, referrer: run }); \
        return { page: answered(page('default')), script: answered(script('default')), \
          devtools_page: answered(page('only-if-cached')), \
          devtools_script: answered(script('only-if-cached')) } }";
    demo(&format!("{base}?scene=lobule2d"))?;
    let asked = eval(ASK)?;
    if asked["page"] != true
        || asked["script"] != true
        || asked["devtools_page"] != false
        || asked["devtools_script"] != false
    {
        return Err(format!(
            "coi.js should answer a run's page and its worker's script, and leave either asked \
             only-if-cached (not same-origin) to the browser: {asked}"
        ));
    }
    Ok(())
}

/// a_range_read_passes_the_service_worker_by_with_its_206: on a run's page (its service worker
/// in control) and on a store's page of the same folder, which it controls too, a read of a
/// range of a host which answers ranges (the test host's `gzip/`, as nginx) gets the server's
/// 206, its range and its body as it streams, none of the service worker's headers.
fn range_read(base: &str) -> Result<(), String> {
    const READ: &str = "async () => { \
        const r = await fetch('gzip/voxstrata/voxstrata.wasm', { headers: { Range: 'bytes=10-1033' } }); \
        let n = 0; const reader = r.body.getReader(); \
        for (;;) { const { done, value } = await reader.read(); if (done) break; n += value.length; } \
        return { controlled: !!navigator.serviceWorker.controller, status: r.status, \
          range: r.headers.get('content-range'), bytes: n, \
          coep: r.headers.get('cross-origin-embedder-policy') } }";
    let ok = |page: &str| -> Result<(), String> {
        let read = eval(READ)?;
        let range = read["range"].as_str().unwrap_or_default();
        if read["controlled"] != true
            || read["status"] != 206
            || read["bytes"] != 1024
            || !range.starts_with("bytes 10-1033/")
            || !read["coep"].is_null()
        {
            return Err(format!(
                "on {page} a range read should pass the service worker by, its 206 the \
                 server's: {read}"
            ));
        }
        Ok(())
    };
    demo(&format!("{base}?scene=lobule2d"))?;
    ok("a run's page")?;
    open(&format!("{base}?synthetic=32"))?;
    wait("the store's page draws", Duration::from_secs(60), |s| {
        s["settled"] == true
    })?;
    if isolated()? {
        return Err("a page which is no run should not be isolated".to_owned());
    }
    ok("a store's page")
}

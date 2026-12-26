//! Studies in the browser: one opened by its address is edited, its draft restored after a reload,
//! and downloaded as an archive that opens again; its checks are made in the page's worker, and
//! its keys are the window's.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::editor;
use super::hcc::{Scratch, downloaded, zip_names};
use super::{address_once, axi, centre, check, console_errors, eval, open, point, rect, reload};
use super::{settled, stats, wait_for};

/// The study of the window's own tests.
#[path = "../../../crates/voxstrata-studio/tests/common/study.rs"]
mod study;

pub(super) const SOON: Duration = Duration::from_secs(60);

/// Run the checks of studies whose name holds `only` (all: none).
pub fn checks(
    base: &str,
    out: &Path,
    failed: &mut Vec<String>,
    only: Option<&str>,
) -> Result<(), String> {
    let studies = out.join("studies");
    let _ = std::fs::remove_dir_all(&studies);
    std::fs::create_dir_all(&studies).map_err(|e| e.to_string())?;
    study::channel(&studies);
    let mut run = |name: &str, f: &dyn Fn() -> Result<(), String>| {
        if only.is_none_or(|o| name.contains(o)) {
            let result = f();
            // (a page left with a study keeps no draft for the next check)
            let _ = eval(FORGET);
            check(name, result, failed);
        }
    };
    let study = format!("{base}studies/channel/study.json");
    let link = format!("{base}?builder={study}");
    run(
        "a_study_opens_by_its_address_and_is_checked_in_the_worker",
        &|| by_address(&link, out),
    );
    run(
        "a_study_edited_is_restored_after_a_reload_and_saved",
        &|| edited_restored_saved(base, &link, out),
    );
    run("an_edit_outlives_a_reload_at_any_moment", &|| {
        reloaded_at_once(base, &link, out)
    });
    run("a_redirect_reaches_no_other_server", &|| {
        redirected(base, out)
    });
    run("a_map_of_endless_metadata_is_refused", &|| {
        endless(base, out)
    });
    run("typing_goes_on_while_the_worker_checks", &|| typing(&link));
    run("a_dead_worker_leaves_the_check_to_the_page", &|| {
        dead(&link)
    });
    run("the_keys_of_build_mode_are_the_windows", &|| keys(&link));
    run("a_study_opens_from_a_folder", &|| folder(base, out));
    run("a_study_that_needs_a_sign_in_says_so", &|| {
        locked(base, out)
    });
    run("a_page_shown_again_while_it_was_isolated_opens", &|| {
        shown_again(base, &link)
    });
    run("the_engine_agrees_with_every_case", &|| cases(base, out));
    run("a_lobule_study_runs_from_the_builder_and_fills", &|| {
        lobule_fills(out)
    });
    run("a_box_of_voxels_runs_from_the_builder", &|| {
        voxels(base, out)
    });
    run("a_supplied_mesh_json_is_drawn_and_run", &|| {
        supplied(base, out)
    });
    run("a_supplied_mesh_json_is_kept_and_saved", &|| {
        supplied_kept(base, out)
    });
    run("a_large_mesh_json_does_not_hold_the_page_up", &|| {
        supplied_large(base, out)
    });
    run("what_the_engine_refuses_is_shown_at_its_field", &|| {
        late_refusals(base, out)
    });
    run(
        "a_study_the_browser_does_not_run_says_every_reason",
        &|| refused(base, out),
    );
    run("a_run_ends_with_its_worker_and_with_its_page", &|| {
        run_ends(base, out)
    });
    run("a_study_that_no_link_names_runs_on_all_cores", &|| {
        without_a_link(base, out)
    });
    run("a_page_that_cannot_be_isolated_is_loaded_once", &|| {
        not_isolated(base, &study, out)
    });
    run(
        "the_editor_stands_in_its_pane_and_makes_way_for_a_dialog",
        &|| editor::makes_way(base, out),
    );
    run("the_editor_loads_on_an_isolated_page", &|| {
        editor::isolated(base, &study, out)
    });
    run("a_message_of_the_editor_is_not_read", &|| {
        editor::not_read(base, out)
    });
    run("an_editor_that_does_not_load_says_so", &|| {
        editor::silent(base, out)
    });
    run(
        "an_editor_whose_service_is_down_has_the_way_to_a_tab",
        &|| editor::down(base, out),
    );
    run("an_editor_of_studios_origin_is_left_out", &|| {
        editor::refused(base, out)
    });
    Ok(())
}

/// The studies which the engine runs in a browser, or refuses, each as the window's own tests say.
fn case_folder() -> PathBuf {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.join("../crates/voxstrata-compute/tests/browser_cases")
}

/// Serves the case `name` among the studies; the names of all its files.
fn serve_case(out: &Path, name: &str) -> Result<Vec<String>, String> {
    let to = out.join("studies/cases").join(name);
    std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    let there = std::fs::read_dir(case_folder().join(name)).map_err(|e| format!("{name}: {e}"))?;
    let mut names = Vec::new();
    for file in there {
        let file = file.map_err(|e| e.to_string())?;
        std::fs::copy(file.path(), to.join(file.file_name())).map_err(|e| e.to_string())?;
        names.push(file.file_name().to_string_lossy().into_owned());
    }
    Ok(names)
}

/// Every case is given to `@voxstrata/wasm` itself, as the page serves it: it starts where the case
/// says that the browser runs it, and it refuses each other. Where the case has the engine's words
/// (of a run that only the engine refuses, or of a supplied mesh), it says these: the window finds
/// the field by them.
fn cases(base: &str, out: &Path) -> Result<(), String> {
    let mut names = Vec::new();
    for case in std::fs::read_dir(case_folder()).map_err(|e| e.to_string())? {
        let name = case.map_err(|e| e.to_string())?.file_name();
        let name = name.to_string_lossy().into_owned();
        serve_case(out, &name)?;
        names.push(name);
    }
    names.sort();
    open(base)?;
    eval(
        "async () => { const api = await import('/voxstrata/voxstrata.mjs'); \
         const of = async (at) => WebAssembly.compileStreaming(fetch('/voxstrata/' + at)); \
         const modules = { voxstrata: await of('voxstrata.wasm'), \
           compiler: await of('sbmlsim-core/compiler.wasm'), \
           mathlib: await of('sbmlsim-core/mathlib.wasm') }; \
         window.e2e_case = async (name) => { \
           const at = '/studies/cases/' + name + '/'; \
           const json = async (file) => (await fetch(at + file)).json(); \
           const [study, scene, expect] = await Promise.all( \
             ['study.json', 'scene.json', 'expect.json'].map(json)); \
           const sbml = await (await fetch(at + 'cells.xml')).text(); \
           const ask = { ...modules, study, scene, sbml }; \
           if (expect.mesh) ask.mesh = await json(expect.mesh); \
           const make = scene.mesh.format === 'avascular' \
             ? api.createVoxelSimulation : api.createSimulation; \
           const says = (expect.late ?? expect.mesh_refused)?.says ?? null; \
           const first = (e) => String(e?.message ?? e).split('\\n') \
             .map((line) => line.trim()).find((line) => line) ?? ''; \
           let sim; \
           try { sim = await make(ask); \
             while (await sim.step() !== null && says !== null) {} \
             return [expect.runs === true, null, says]; } \
           catch (e) { return [expect.runs === true, first(e), says]; } \
           finally { sim?.free(); } }; return 1 }",
    )?;
    let mut wrong = Vec::new();
    let (mut run, mut worded) = (0, 0);
    for name in &names {
        let said = eval(&format!("async () => window.e2e_case('{name}')"))?;
        let runs = said[1].is_null();
        run += u32::from(runs);
        let words = said[2].is_null() || said[1] == said[2];
        worded += u32::from(!said[2].is_null());
        if said[0] != runs || !words {
            wrong.push(format!("{name}: {said}"));
        }
    }
    println!(
        "    {} cases, {run} of them run, {worded} with the engine's words",
        names.len()
    );
    match wrong.is_empty() && run > 0 && worded > 0 {
        true => Ok(()),
        false => Err(format!(
            "the engine does not agree (whether the case runs, what the engine says, what it \
             should say): {}",
            wrong.join("; ")
        )),
    }
}

/// What the window tells of the run of its study.
fn run_of(s: &Value) -> &Value {
    &s["study"]["run"]
}

fn state(s: &Value) -> &str {
    run_of(s)["state"].as_str().unwrap_or_default()
}

fn ended(s: &Value) -> bool {
    matches!(state(s), "done" | "failed" | "broken" | "stopped")
}

/// The study is checked and Run is on.
fn may_run(s: &Value) -> bool {
    checked(s) && run_of(s)["off"].is_null() && run_of(s)["state"].is_string()
}

/// Waits for the run to be done with every time written, and shown.
fn all_of_it() -> Result<Value, String> {
    let s = wait_for("the run ends", Duration::from_secs(300), |s| {
        ended(s) && settled(s)
    })?;
    let run = run_of(&s);
    let whole = run["written"].as_u64() > Some(1) && run["written"] == run["times"];
    match state(&s) == "done" && whole && run["shown"].is_u64() {
        true => Ok(s),
        false => Err(format!("the run should be done, whole and shown: {run}")),
    }
}

/// Serves the case of a lobule with rings around it and many output times: a run of some seconds.
fn long_lobule(out: &Path) -> Result<(), String> {
    serve_case(out, "lobule")?;
    let dir = out.join("studies/cases/lobule");
    let edited = |name: &str, edit: &dyn Fn(&mut Value)| -> Result<(), String> {
        let at = dir.join(name);
        let text = std::fs::read(&at).map_err(|e| e.to_string())?;
        let mut value: Value = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
        edit(&mut value);
        std::fs::write(&at, value.to_string()).map_err(|e| e.to_string())
    };
    edited("scene.json", &|scene| {
        scene["mesh"]["rings"] = json!(1);
        scene["mesh"]["size"] = json!({"wall_um": 10, "interior_um": 15});
    })?;
    edited("study.json", &|study| {
        study["time"]["end"] = json!(2000);
        study["time"]["outputs"] = (0..=100).map(|n| n * 20).collect();
    })
}

/// A lobule study of the builder runs in the page: it fills while it is watched, on all cores, asks
/// no server for anything but the engine, and its result is one that is saved. The next is stopped.
fn lobule_fills(out: &Path) -> Result<(), String> {
    long_lobule(out)?;
    // (a server of its own, which tells what it is asked)
    let server = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let link = server.url("/?builder=/studies/cases/lobule/study.json");
    let link = link.replace("builder=/", &format!("builder={}", server.url("/")));
    for theme in ["light", "dark"] {
        open(&format!("{link}&theme={theme}"))?;
        wait_for("Run is on", SOON, may_run)?;
        std::thread::sleep(Duration::from_secs(1));
        server.asked.try_iter().for_each(drop);
        palette("Run")?;
        let going = wait_for("it fills", SOON, |s| {
            state(s) == "running" && run_of(s)["written"].as_u64() > Some(3)
        })?;
        picture(out, &format!("e2e-builder-run-going-{theme}.png"));
        if run_of(&going)["written"] == run_of(&going)["times"] {
            return Err(format!("it should be seen as it fills: {going}"));
        }
        let s = all_of_it()?;
        let cores = eval("() => navigator.hardwareConcurrency")?;
        if run_of(&s)["cores"] != cores {
            return Err(format!("it should be on {cores} cores: {}", run_of(&s)));
        }
        picture(out, &format!("e2e-builder-run-done-{theme}.png"));
        for asked in server.asked.try_iter() {
            let line = asked.lines().next().unwrap_or_default().to_owned();
            // (the browser itself looks whether the service worker has changed)
            let engine = ["GET /run-worker.js", "GET /voxstrata/", "GET /coi.js"];
            if !engine.iter().any(|of| line.starts_with(of)) {
                return Err(format!("a run should ask for the engine alone: {line}"));
            }
        }
        no_errors()?;
        result_saved(out)?;
        stopped(out, theme)?;
    }
    Ok(())
}

/// The result shown is downloaded as a store.
fn result_saved(out: &Path) -> Result<(), String> {
    let scratch = Scratch::new(out, "study-run");
    let file = downloaded(&scratch.dir().join("downloads"), || {
        let s = stats()?;
        let at = rect(&run_of(&s)["download_at"]).ok_or("no download is offered")?;
        let (x, y) = centre(at);
        point(x, y, true)
    })?;
    let names = zip_names(&std::fs::read(&file).map_err(|e| e.to_string())?)?;
    match names.iter().any(|name| name.ends_with("zarr.json")) {
        true => Ok(()),
        false => Err(format!("the result holds {names:?}")),
    }
}

/// The study runs again and is stopped: nothing runs on.
fn stopped(out: &Path, theme: &str) -> Result<(), String> {
    palette("Run")?;
    wait_for("the second run", SOON, |s| {
        state(s) == "running" && run_of(s)["written"].as_u64() > Some(1)
    })?;
    palette("Stop the run")?;
    let s = wait_for("it is stopped", Duration::from_secs(10), ended)?;
    let written = run_of(&s)["written"].clone();
    if state(&s) != "stopped" || written == run_of(&s)["times"] {
        return Err(format!("the run should be stopped: {}", run_of(&s)));
    }
    std::thread::sleep(Duration::from_secs(2));
    let s = stats()?;
    picture(out, &format!("e2e-builder-run-stopped-{theme}.png"));
    match run_of(&s)["written"] == written && may_run(&s) {
        true => no_errors(),
        false => Err(format!("nothing should run on: {}", run_of(&s))),
    }
}

fn case_link(base: &str, name: &str, theme: &str) -> String {
    format!("{base}?builder={base}studies/cases/{name}/study.json&theme={theme}")
}

/// A box in voxels runs, and is shown as it was kept.
fn voxels(base: &str, out: &Path) -> Result<(), String> {
    for (name, theme) in [("avascular", "light"), ("exclusive", "dark")] {
        serve_case(out, name)?;
        open(&case_link(base, name, theme))?;
        wait_for("Run is on", SOON, may_run)?;
        palette("Run")?;
        all_of_it()?;
        picture(out, &format!("e2e-builder-run-{name}-{theme}.png"));
        no_errors()?;
    }
    Ok(())
}

/// Has the page's next question for a file answered with what the script `file` makes.
fn chosen(file: &str) -> Result<(), String> {
    eval(&format!(
        "async () => {{ const file = await ({file})(); \
         HTMLInputElement.prototype.click = function () {{ \
           const t = new DataTransfer(); t.items.add(file); this.files = t.files; \
           this.dispatchEvent(new Event('change')); }}; return 1 }}"
    ))?;
    Ok(())
}

/// The `mesh.json` of the case `mesh_supplied`, as a file of the reader's.
const ITS_MESH: &str = "async () => new File([await (await fetch( \
    '/studies/cases/mesh_supplied/mesh.json')).blob()], 'mesh.json')";

/// Presses the button that asks for a mesh.json.
fn supply(s: &Value) -> Result<(), String> {
    let run = run_of(s);
    let at = rect(&run["supply_at"]).ok_or_else(|| format!("no mesh is asked for: {run}"))?;
    let (x, y) = centre(at);
    point(x, y, true)
}

/// Opens the study that is meshed elsewhere.
fn opens_unmeshed(base: &str, out: &Path, theme: &str) -> Result<Value, String> {
    serve_case(out, "mesh_supplied")?;
    // (the study's own file, which the page does not read)
    let source = out.join("studies/cases/mesh_supplied/lobule.msh");
    std::fs::write(source, "$MeshFormat\n").map_err(|e| e.to_string())?;
    open(&case_link(base, "mesh_supplied", theme))?;
    let s = wait_for("the study is checked", SOON, checked)?;
    match run_of(&s)["off"].is_null() {
        true => Err(format!("Run should wait for the mesh: {}", run_of(&s))),
        false => Ok(s),
    }
}

/// A scene that is meshed elsewhere runs once its mesh.json is supplied, which is drawn.
fn supplied(base: &str, out: &Path) -> Result<(), String> {
    for theme in ["light", "dark"] {
        let s = opens_unmeshed(base, out, theme)?;
        picture(out, &format!("e2e-builder-supply-{theme}.png"));
        chosen(ITS_MESH)?;
        supply(&s)?;
        wait_for("Run is on with the mesh", SOON, may_run)?;
        picture(out, &format!("e2e-builder-supplied-{theme}.png"));
        palette("Run")?;
        all_of_it()?;
        picture(out, &format!("e2e-builder-supplied-done-{theme}.png"));
        no_errors()?;
    }
    Ok(())
}

/// A mesh that was supplied is part of what is not saved: it is there after a reload, and in the
/// archive that is saved, which runs as it opens again.
fn supplied_kept(base: &str, out: &Path) -> Result<(), String> {
    open(base)?;
    eval(FORGET)?;
    let s = opens_unmeshed(base, out, "light")?;
    chosen(ITS_MESH)?;
    supply(&s)?;
    let s = wait_for("Run is on with the mesh", SOON, may_run)?;
    if !unsaved(&s) {
        return Err(format!("the mesh is nowhere but here: {}", s["study"]));
    }
    until_kept(true)?;
    let s = reload(|s| checked(s) && s["study"]["draft_at"].is_array())?;
    let (x, y) = centre(rect(&s["study"]["draft_at"][0]).ok_or("no Restore")?);
    point(x, y, true)?;
    wait_for("the mesh is there after a reload", SOON, |s| {
        may_run(s) && unsaved(s)
    })?;

    let scratch = Scratch::new(out, "supplied");
    let file = downloaded(&scratch.dir().join("downloads"), || {
        axi(&["press", "Control+s"]).map(|_| ())
    })?;
    wait_for("the study is saved", SOON, |s| checked(s) && !unsaved(s))?;
    until_kept(false)?;
    let names = zip_names(&std::fs::read(&file).map_err(|e| e.to_string())?)?;
    if !names.iter().any(|name| name == "supplied-mesh/mesh.json") {
        return Err(format!("the archive holds no mesh: {names:?}"));
    }
    open(&format!("{base}?theme=light"))?;
    wait_for("the form shows", SOON, |s| {
        s["address_field"].is_array() && settled(s)
    })?;
    give(&file, out)?;
    palette("Open a study ZIP")?;
    let s = wait_for("Run is on from the archive", SOON, may_run)?;
    if unsaved(&s) {
        return Err(format!("the archive has all of it: {}", s["study"]));
    }
    palette("Run")?;
    all_of_it()?;
    no_errors()
}

/// A mesh past the most that is taken is refused by its size, before any of it is read; a large one
/// that is taken does not hold the page up while it is read.
fn supplied_large(base: &str, out: &Path) -> Result<(), String> {
    let s = opens_unmeshed(base, out, "dark")?;
    eval(
        "() => { window.e2e_read = 0; const slice = Blob.prototype.slice; \
         Blob.prototype.slice = function (...of) { window.e2e_read += 1; \
           return slice.apply(this, of); }; return 1 }",
    )?;
    chosen("async () => new File([new Uint8Array((64 << 20) + 1)], 'huge.json')")?;
    supply(&s)?;
    let s = wait_for("it is refused", SOON, |s| {
        run_of(s)["supply_refused"].is_string()
    })?;
    let why = run_of(&s)["supply_refused"].as_str().unwrap_or_default();
    let read = eval("() => window.e2e_read")?;
    if !why.contains("huge.json is larger than 64 MiB") || read != 0 {
        return Err(format!("it should be refused unread ({read} reads): {why}"));
    }
    no_errors()?;
    // (the machine may hold the page up as well: one of three is not)
    let mut tries = Vec::new();
    for _ in 0..3 {
        opens_unmeshed(base, out, "dark")?;
        let (held, parsed) = held_by_a_sheet()?;
        println!("    the page was held for {held:.0} ms at most, and by its JSON for {parsed:.0}");
        no_errors()?;
        if held < parsed {
            return Ok(());
        }
        tries.push(format!("{held:.0} ms of {parsed:.0}"));
    }
    Err(format!(
        "the page was held for longer than it takes to parse the file: {}",
        tries.join(", ")
    ))
}

/// Supplies a sheet of 1.6 million triangles between the walls that the study names, of 45 MiB: the
/// longest the page did nothing else meanwhile, and what it takes this page now to parse the JSON
/// of the file once, which is the least a page does that reads it itself, both in ms. It is an error
/// where the file did not go to a worker.
fn held_by_a_sheet() -> Result<(f64, f64), String> {
    chosen(
        "async () => { const n = 900, vertices = [], triangles = [], edges = [], edge_tags = []; \
         for (let y = 0; y <= n; y++) for (let x = 0; x <= n; x++) vertices.push([x, y]); \
         const at = (x, y) => y * (n + 1) + x; \
         for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) { \
           triangles.push([at(x, y), at(x + 1, y), at(x + 1, y + 1)]); \
           triangles.push([at(x, y), at(x + 1, y + 1), at(x, y + 1)]); } \
         for (const [tag, x] of [[0, 0], [1, n]]) for (let y = 0; y < n; y++) { \
           edges.push([at(x, y), at(x, y + 1)]); edge_tags.push(tag); } \
         const tags = [['portal', 1, 1], ['vein', 2, 1], ['tissue', 1, 2]] \
           .map(([name, value, dim]) => ({ name, value, dim })); \
         const triangle_tags = triangles.map(() => 2); \
         const text = JSON.stringify({ tags, vertices, triangles, triangle_tags, edges, edge_tags }); \
         window.e2e_sheet = text; return new File([text], 'sheet.json'); }",
    )?;
    eval(
        "() => { window.e2e_sent = 0; const post = Worker.prototype.postMessage; \
         Worker.prototype.postMessage = function (message, ...of) { \
           const parts = [message, ...Object.values(message ?? {})]; \
           for (const part of parts) window.e2e_sent = \
             Math.max(window.e2e_sent, part?.byteLength ?? 0); \
           return post.call(this, message, ...of); }; \
         let last = performance.now(); window.e2e_held = 0; \
         const channel = new MessageChannel(); \
         channel.port1.onmessage = () => { const now = performance.now(); \
           window.e2e_held = Math.max(window.e2e_held, now - last); last = now; \
           channel.port2.postMessage(0); }; \
         channel.port2.postMessage(0); return 1 }",
    )?;
    supply(&stats()?)?;
    wait_for("Run is on with the large mesh", SOON, may_run)?;
    let seen = eval(
        "() => { const held = window.e2e_held, start = performance.now(); \
         JSON.parse(window.e2e_sheet); \
         return [held, performance.now() - start, window.e2e_sent, window.e2e_sheet.length] }",
    )?;
    let of = |k: usize| seen[k].as_f64().ok_or("nothing was measured");
    let (held, parsed, sent, length) = (of(0)?, of(1)?, of(2)?, of(3)?);
    match sent >= length {
        true => Ok((held, parsed)),
        false => Err(format!(
            "a worker should get the {length} bytes of the file: it got {sent} at most"
        )),
    }
}

/// What the engine alone refuses, as it runs, is shown at its field in its own words.
fn late_refusals(base: &str, out: &Path) -> Result<(), String> {
    for (name, theme) in [
        ("late_petsc_type", "light"),
        ("late_seed_outside", "dark"),
        ("late_events", "light"),
        ("late_event_on_species", "dark"),
    ] {
        serve_case(out, name)?;
        let expect = std::fs::read(case_folder().join(name).join("expect.json"));
        let expect: Value = serde_json::from_slice(&expect.map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let late = &expect["late"];
        open(&case_link(base, name, theme))?;
        wait_for("Run is on", SOON, may_run)?;
        eval(super::run::COUNT_RUN_WORKERS)?;
        palette("Run")?;
        let s = wait_for("the engine refuses it", SOON, ended)?;
        let run = run_of(&s);
        let found = &run["at"][1];
        if state(&s) != "failed" || run["why"] != late["says"] || *found != late["pointer"] {
            return Err(format!("{name} should fail as {late}: {run}"));
        }
        let workers = super::run::run_workers()?;
        if workers != (1, 1) {
            return Err(format!(
                "a run failed should end its worker (made, ended): {workers:?}"
            ));
        }
        picture(out, &format!("e2e-builder-run-failed-{name}-{theme}.png"));
        no_errors()?;
    }
    Ok(())
}

/// A study the browser does not run opens, and says each reason; Run starts no worker.
fn refused(base: &str, out: &Path) -> Result<(), String> {
    serve_case(out, "two_species")?;
    let expect = std::fs::read(case_folder().join("two_species/expect.json"));
    let expect: Value =
        serde_json::from_slice(&expect.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let expect = expect["refused"].as_array().ok_or("no reasons")?;
    for theme in ["light", "dark"] {
        open(&case_link(base, "two_species", theme))?;
        let s = wait_for("the study is checked", SOON, |s| {
            checked(s) && run_of(s)["refused"][0].is_array()
        })?;
        let run = run_of(&s);
        let said = run["refused"].as_array().ok_or("no reasons")?;
        let places = |all: &[Value], at: &dyn Fn(&Value) -> Value| -> Vec<Value> {
            all.iter().map(at).collect()
        };
        let want = places(expect, &|m| m["pointer"].clone());
        if places(said, &|m| m[0].clone()) != want || !run["off"].is_string() {
            return Err(format!("it should be refused at {want:?}: {run}"));
        }
        picture(out, &format!("e2e-builder-refused-{theme}.png"));
        no_errors()?;
    }
    // (in a narrow window every reason is there to be read)
    axi(&["resize", "480", "800"])?;
    std::thread::sleep(Duration::from_secs(1));
    picture(out, "e2e-builder-refused-narrow-dark.png");
    axi(&["resize", "1440", "900"])?;
    Ok(())
}

/// A run whose worker is gone says so, and may be run again.
fn broken(base: &str, out: &Path, theme: &str) -> Result<(), String> {
    open(&case_link(base, "lobule", theme))?;
    wait_for("Run is on", SOON, may_run)?;
    eval(super::run::COUNT_RUN_WORKERS)?;
    eval(
        "() => { const Made = window.Worker; \
         window.Worker = class extends Made { constructor(...of) { super(...of); \
           if (String(of[0]).includes('run-worker')) window.e2e_worker = this; } }; \
         return 1 }",
    )?;
    let goes = |s: &Value| state(s) == "running" && run_of(s)["written"].as_u64() > Some(0);
    palette("Run")?;
    wait_for("it runs", SOON, goes)?;
    // (as a browser ends one: nothing is said of it, and what counts them does not see it)
    eval("() => { window.e2e_terminate.call(window.e2e_worker); return 1 }")?;
    let s = wait_for("its end is told", Duration::from_secs(20), ended)?;
    if state(&s) != "broken" || !may_run(&s) {
        return Err(format!("the run should be broken: {}", run_of(&s)));
    }
    let workers = super::run::run_workers()?;
    if workers != (1, 1) {
        return Err(format!(
            "a run broken should end its worker (made, ended): {workers:?}"
        ));
    }
    picture(out, &format!("e2e-builder-run-broken-{theme}.png"));
    Ok(())
}

/// A run whose worker is gone says so and the next one runs; the worker of a run whose page is left
/// is ended.
fn run_ends(base: &str, out: &Path) -> Result<(), String> {
    long_lobule(out)?;
    for theme in ["light", "dark"] {
        broken(base, out, theme)?;
    }
    let goes = |s: &Value| state(s) == "running" && run_of(s)["written"].as_u64() > Some(0);
    let before = super::run::run_workers()?;
    palette("Run")?;
    wait_for("the next runs", SOON, goes)?;
    open(base)?;
    wait_for("the next page", SOON, settled)?;
    let after = super::run::run_workers()?;
    if (after.0 - before.0, after.1 - before.1) != (1, 1) {
        return Err(format!(
            "a page left should end its worker (made, ended): {before:?}, then {after:?}"
        ));
    }
    Ok(())
}

/// The first page of a study waits to be loaded again as its service worker takes it. A browser
/// may keep that page and show it again (Back, and the browser's own Reload): it opens then too.
fn shown_again(base: &str, link: &str) -> Result<(), String> {
    open(&format!("{base}?theme=light"))?;
    eval(
        "async () => { for (const r of await navigator.serviceWorker.getRegistrations()) \
         await r.unregister(); return 1 }",
    )?;
    open(link)?;
    wait_for("the study is checked", SOON, checked)?;
    // (the browser's own, which shows the page that was kept)
    axi(&["reload"])?;
    std::thread::sleep(Duration::from_secs(1));
    wait_for("the study is checked again", SOON, checked)?;
    match eval("() => crossOriginIsolated")? == true {
        true => Ok(()),
        false => Err("the page should be isolated again".to_owned()),
    }
}

/// Lets the drafts of the page's origin go.
const FORGET: &str = "async () => { for (const key of Object.keys(sessionStorage)) \
      if (key.startsWith('voxstrata-studio-draft')) sessionStorage.removeItem(key); \
    await new Promise((done) => { \
    const r = indexedDB.open('voxstrata-studio', 1); r.onerror = done; \
    r.onupgradeneeded = () => r.result.createObjectStore('drafts'); \
    r.onsuccess = () => { const t = r.result.transaction('drafts', 'readwrite'); \
      t.objectStore('drafts').clear(); \
      t.oncomplete = t.onerror = () => { r.result.close(); done(); }; }; }); return 1 }";

/// Whether the browser keeps a draft.
fn kept() -> Result<bool, String> {
    let there = eval(
        "async () => new Promise((done) => { const r = indexedDB.open('voxstrata-studio', 1); \
         r.onupgradeneeded = () => r.result.createObjectStore('drafts'); \
         r.onsuccess = () => { \
           const c = r.result.transaction('drafts').objectStore('drafts').count(); \
           c.onsuccess = () => { r.result.close(); done(c.result) }; }; })",
    )?;
    Ok(there.as_u64().is_some_and(|n| n > 0))
}

pub(super) fn until_kept(want: bool) -> Result<(), String> {
    let start = std::time::Instant::now();
    while kept()? != want {
        if start.elapsed() > SOON {
            return Err(format!(
                "a draft kept should be {want}: {}",
                stats()?["study"]
            ));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

/// Takes the picture `name` of the page; one that could not be taken is said. (An older one of its
/// name does not stay: the pictures of a run take the place of all of the run before.)
pub(super) fn picture(out: &Path, name: &str) {
    if let Err(why) = axi(&["screenshot", &out.join(name).to_string_lossy()]) {
        println!("     (no picture {name}: {why})");
    }
}

/// The study is open and checked.
fn checked(s: &Value) -> bool {
    settled(s) && s["study"]["open"]["errors"].is_u64()
}

/// The end of the simulated time of the study shown.
fn end(s: &Value) -> &Value {
    &s["study"]["open"]["study"]["time"]["end"]
}

fn unsaved(s: &Value) -> bool {
    s["study"]["open"]["unsaved"] == true
}

/// Does `command` by its words in the palette: each step once the window says that the one before
/// is done (a time that is waited is too short on a machine that is busy, and the words then go
/// into a field of the form).
pub(super) fn palette(command: &str) -> Result<(), String> {
    let typed = |s: &Value| s["keys"]["palette"].clone();
    axi(&["press", "Control+k"])?;
    wait_for("the palette opens", SOON, |s| typed(s) == "")?;
    axi(&["type", command])?;
    wait_for("the command is typed", SOON, |s| typed(s) == command)?;
    axi(&["press", "Enter"])?;
    wait_for("the palette closes", SOON, |s| typed(s).is_null())?;
    Ok(())
}

/// Shows the field at `pointer` of the study, and waits until it has the keyboard.
pub(super) fn field_at(pointer: &str) -> Result<(), String> {
    eval(&format!(
        "() => {{ window.studio.show_in_study('{pointer}'); return 1 }}"
    ))?;
    wait_for(&format!("{pointer} has the keyboard"), SOON, |s| {
        s["study"]["open"]["reveals"] == false && s["keys"]["field"] == true
    })?;
    Ok(())
}

/// Shows the field at `pointer` of the study, and types `text` over what it holds.
pub(super) fn type_at(pointer: &str, text: &str) -> Result<(), String> {
    field_at(pointer)?;
    axi(&["press", "Control+a"])?;
    axi(&["type", text])?;
    Ok(())
}

pub(super) fn no_errors() -> Result<(), String> {
    let errors = console_errors()?;
    match errors.is_empty() {
        true => Ok(()),
        false => Err(errors.join("; ")),
    }
}

/// A link of a study opens it: isolated, its scene drawn, its check made by the worker, nothing
/// started; its address stays.
fn by_address(link: &str, out: &Path) -> Result<(), String> {
    for theme in ["light", "dark"] {
        open(&format!("{link}&theme={theme}"))?;
        let s = wait_for("the study is checked", SOON, checked)?;
        let study = &s["study"];
        if study["open"]["name"] != "channel" || study["open"]["errors"] != 0 {
            return Err(format!("the channel should open without an error: {study}"));
        }
        if study["open"]["files"] != json!(["cell.xml"]) || unsaved(&s) {
            return Err(format!("its cell model should come along: {study}"));
        }
        if study["checked_by_worker"].as_u64().unwrap_or(0) == 0 {
            return Err(format!("the worker should check it: {study}"));
        }
        let scene = rect(&study["scene"]["rect"]).ok_or("no scene is drawn")?;
        if scene[2] - scene[0] < 200.0 || study["scene"]["layers"].as_u64().unwrap_or(0) == 0 {
            return Err(format!("the box of the scene should be drawn: {study}"));
        }
        if eval("() => self.crossOriginIsolated")? != true {
            return Err("a page with a study should be isolated".to_owned());
        }
        picture(out, &format!("e2e-builder-{theme}.png"));
        address_once("the study stays in the address", |q| {
            q.contains("builder=") && q.contains(&format!("theme={theme}"))
        })?;
        no_errors()?;
    }
    Ok(())
}

/// The names and the bytes of the files of the archive at `path`, in a folder of its own.
fn unpacked(path: &Path, into: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let names = zip_names(&bytes)?;
    let unzip = std::process::Command::new("unzip")
        .args(["-q", "-o"])
        .arg(path)
        .arg("-d")
        .arg(into)
        .status()
        .map_err(|e| format!("unzip could not start: {e}"))?;
    if !unzip.success() {
        return Err(format!("{} does not unzip", path.display()));
    }
    let read = |name: String| {
        let bytes = std::fs::read(into.join(&name)).map_err(|e| format!("{name}: {e}"))?;
        Ok((name, bytes))
    };
    names.into_iter().map(read).collect()
}

/// Gives the page `archive` where it asks for a file.
fn give(archive: &Path, out: &Path) -> Result<(), String> {
    std::fs::copy(archive, out.join("studies/given.zip")).map_err(|e| e.to_string())?;
    let given = eval(
        "async () => { const bytes = await (await fetch('/studies/given.zip')).blob(); \
         const file = new File([bytes], 'channel.zip', { type: 'application/zip' }); \
         HTMLInputElement.prototype.click = function () { \
           const t = new DataTransfer(); t.items.add(file); this.files = t.files; \
           this.dispatchEvent(new Event('change')); }; return 1 }",
    )?;
    match given == 1 {
        true => Ok(()),
        false => Err(format!("the archive was not given: {given}")),
    }
}

/// An edit is kept after a reload; restored it is saved as an archive, which opens again.
fn edited_restored_saved(base: &str, link: &str, out: &Path) -> Result<(), String> {
    open(&format!("{link}&theme=dark"))?;
    let first = wait_for("the study is checked", SOON, checked)?;
    let was = end(&first).clone();
    type_at("/time/end", "25")?;
    let is = |v: f64| move |s: &Value| checked(s) && end(s).as_f64() == Some(v);
    wait_for("the end typed", SOON, is(25.0))?;
    until_kept(true)?;

    let s = reload(|s| checked(s) && s["study"]["draft_at"].is_array())?;
    if *end(&s) != was || unsaved(&s) {
        return Err(format!(
            "the study should open as its address has it: {}",
            s["study"]
        ));
    }
    picture(out, "e2e-builder-draft-dark.png");
    let (x, y) = centre(rect(&s["study"]["draft_at"][0]).ok_or("no Restore")?);
    point(x, y, true)?;
    let s = wait_for("the draft restored", SOON, is(25.0))?;
    if !unsaved(&s) || !s["study"]["draft_at"].is_null() {
        return Err(format!("the draft is not saved: {}", s["study"]));
    }
    picture(out, "e2e-builder-restored.png");

    // saved: the outputs end where the time does (the archive holds the study as it is)
    let scratch = Scratch::new(out, "studies");
    let dir: PathBuf = scratch.dir().join("downloads");
    let file = downloaded(&dir, || axi(&["press", "Control+s"]).map(|_| ()))?;
    if file.file_name().is_none_or(|n| n != "channel.zip") {
        return Err(format!("the archive is called {}", file.display()));
    }
    let s = wait_for("the study is saved", SOON, |s| checked(s) && !unsaved(s))?;
    until_kept(false)?;
    let files = unpacked(&file, &scratch.dir().join("files"))?;
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    if names != ["cell.xml", "scene.json", "study.json"] {
        return Err(format!("the archive holds {names:?}"));
    }
    for (name, bytes) in &files[..2] {
        let there =
            std::fs::read(out.join("studies/channel").join(name)).map_err(|e| e.to_string())?;
        if *bytes != there {
            return Err(format!("{name} is not the same in the archive"));
        }
    }
    let study: Value = serde_json::from_slice(&files[2].1).map_err(|e| e.to_string())?;
    if study != s["study"]["open"]["study"] {
        return Err(format!("the archive's study is {study}"));
    }

    // and opened again: the same, and saved it is the same archive
    open(&format!("{base}?theme=light"))?;
    wait_for("the form shows", SOON, |s| {
        s["address_field"].is_array() && settled(s)
    })?;
    picture(out, "e2e-builder-start-light.png");
    give(&file, out)?;
    palette("Open a study ZIP")?;
    let s = wait_for("the archive opens", SOON, is(25.0))?;
    if s["study"]["open"]["study"] != study || s["study"]["open"]["name"] != "channel" {
        return Err(format!("the archive opens as {}", s["study"]));
    }
    // (its address says only that a study is open, for the page's isolation: a bare `builder`)
    let query = address_once("the address says that a study is open", |q| {
        q.split(['?', '&']).any(|part| part == "builder")
    })?;
    if query.contains("builder=") {
        return Err(format!("no link holds a study of an archive: {query}"));
    }
    picture(out, "e2e-builder-archive-light.png");
    let again = downloaded(&scratch.dir().join("again"), || palette("Download as ZIP"))?;
    if std::fs::read(&again).ok() != std::fs::read(&file).ok() {
        return Err("the same study should be the same archive".to_owned());
    }
    no_errors()
}

/// Another channel, the folder `name` of the studies served.
fn another(out: &Path, name: &str) -> Result<PathBuf, String> {
    let to = out.join("studies").join(name);
    std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    let made = study::channel(&to);
    made.parent().map(Path::to_owned).ok_or("no folder".into())
}

/// An edit that is shown is there after a reload, whenever that comes: as soon as the end typed is
/// the study's the page is loaded again, some ms later.
fn reloaded_at_once(base: &str, link: &str, out: &Path) -> Result<(), String> {
    // a study whose files are more than a page may write down as it is left
    let dir = another(out, "large")?;
    let cell = dir.join("cell.xml");
    let mut model = std::fs::read(&cell).map_err(|e| e.to_string())?;
    model.extend(b"\n<!-- ");
    model.resize(model.len() + (6 << 20), b'x');
    model.extend(b" -->\n");
    std::fs::write(&cell, model).map_err(|e| e.to_string())?;
    let large = format!("{base}?builder={base}studies/large/channel/study.json");
    let is = |v: f64| move |s: &Value| checked(s) && end(s).as_f64() == Some(v);
    open(base)?;
    for (link, ms) in [
        (link, 0),
        (link, 100),
        (link, 300),
        (link, 1000),
        (&*large, 0),
        (&*large, 300),
    ] {
        let of = format!("{ms} ms after the edit of {link}");
        eval(FORGET)?;
        open(link)?;
        wait_for("the study is checked", SOON, checked)?;
        if link == large {
            // before its files are kept the browser asks whether to leave; then it is left
            type_at("/time/end", "26")?;
            wait_for("the first end typed", SOON, |s| {
                end(s).as_f64() == Some(26.0)
            })?;
            until_kept(true)?;
        }
        eval(&format!(
            "() => {{ const again = setInterval(() => {{ \
               const s = JSON.parse(window.studio.stats()).study.open; \
               if (s?.study?.time?.end !== 25) return; \
               clearInterval(again); setTimeout(() => location.reload(), {ms}); }}, 5); \
             window.e2e_first = true; return 1 }}"
        ))?;
        type_at("/time/end", "25")?;
        let start = std::time::Instant::now();
        while eval("() => window.e2e_first === true")? == true {
            if start.elapsed() > SOON {
                return Err(format!("the page was not loaded again, {of}"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let s = wait_for("the study opens again", SOON, checked)?;
        let offered = |s: &Value| s["study"]["draft_at"].is_array();
        if !offered(&s) {
            std::thread::sleep(Duration::from_secs(2));
        }
        let s = stats()?;
        let Some(at) = rect(&s["study"]["draft_at"][0]) else {
            return Err(format!("the edit is lost, {of}: {}", s["study"]));
        };
        let (x, y) = centre(at);
        point(x, y, true)?;
        let s = wait_for(&format!("the edit restored, {of}"), SOON, is(25.0))?;
        if s["study"]["open"]["files"] != json!(["cell.xml"]) {
            return Err(format!("its cell model came along, {of}: {}", s["study"]));
        }
        println!("    restored: a reload {of}");
    }
    // an edit that can be written down nowhere yet: the browser asks before the page is left
    eval(FORGET)?;
    open(&large)?;
    wait_for("the study is checked", SOON, checked)?;
    let asks = "() => { const e = new Event('beforeunload', { cancelable: true }); \
                window.dispatchEvent(e); return e.defaultPrevented }";
    if eval(asks)? != false {
        return Err("a page with nothing to lose is left without a word".into());
    }
    eval(
        "() => { const put = IDBObjectStore.prototype.put; window.e2e_put = put; \
         IDBObjectStore.prototype.put = () => { throw new DOMException('x', 'QuotaExceededError') }; \
         return 1 }",
    )?;
    type_at("/time/end", "25")?;
    wait_for("the end typed", SOON, is(25.0))?;
    if eval(asks)? != true {
        return Err("an edit that is kept nowhere is not left without a word".into());
    }
    eval(FORGET)?;
    Ok(())
}

/// A file that its server sends elsewhere is not read, and the other server hears nothing.
fn redirected(base: &str, out: &Path) -> Result<(), String> {
    let dir = another(out, "sent")?;
    let secret = out.join("studies/secret");
    std::fs::create_dir_all(&secret).map_err(|e| e.to_string())?;
    std::fs::rename(dir.join("cell.xml"), secret.join("cell.xml")).map_err(|e| e.to_string())?;
    let other = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let away = other.url("/bucket/studies/secret/cell.xml");
    let own = format!("{base}studies/secret/cell.xml");
    for to in [away, own] {
        std::fs::write(dir.join("cell.xml.redirect"), &to).map_err(|e| e.to_string())?;
        open(&format!(
            "{base}?builder={base}studies/sent/channel/study.json"
        ))?;
        let s = wait_for("the study is checked", SOON, checked)?;
        let asked: Vec<String> = other.asked.try_iter().collect();
        if let Some(asked) = asked.first() {
            let line = asked.lines().next().unwrap_or_default();
            return Err(format!("the other server was asked: {line}"));
        }
        let open = &s["study"]["open"];
        if open["files"] != json!([]) || open["errors"] == 0 {
            return Err(format!("{to} should not be read: {}", s["study"]));
        }
    }
    Ok(())
}

/// A map whose metadata are of 120 MiB ends nothing: they are not read, and the study opens.
fn endless(base: &str, out: &Path) -> Result<(), String> {
    let dir = another(out, "endless")?;
    let scene = dir.join("scene.json");
    let text = std::fs::read(&scene).map_err(|e| e.to_string())?;
    let mut value: Value = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
    value["maps"] = json!([{"id": "m", "path": "map.zarr", "units": "1", "um_per_px": 1.0,
        "origin_um": [0, 0]}]);
    std::fs::write(&scene, value.to_string()).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("map.zarr")).map_err(|e| e.to_string())?;
    let mut meta = b"[0".to_vec();
    meta.extend(b",0".repeat(60 << 20));
    meta.push(b']');
    let at = dir.join("map.zarr/zarr.json");
    std::fs::write(&at, meta).map_err(|e| e.to_string())?;
    let done = (|| {
        open(&format!(
            "{base}?builder={base}studies/endless/channel/study.json"
        ))?;
        let s = wait_for("the study is checked", SOON, checked)?;
        match s["study"]["open"]["errors"].as_u64() {
            Some(1..) => Ok(()),
            _ => Err(format!("the map should be refused: {}", s["study"])),
        }
    })();
    let _ = std::fs::remove_file(&at);
    done
}

/// Keys typed while the worker is busy are in the study at once; its check follows.
fn typing(link: &str) -> Result<(), String> {
    open(link)?;
    let s = wait_for("the study is checked", SOON, checked)?;
    let before = s["study"]["checked_by_worker"].as_u64().unwrap_or(0);
    // (busy for 8 s, and alive meanwhile)
    eval("() => { window.studio.slow_mesh_worker(20000, 0, 8000); return 1 }")?;
    let start = std::time::Instant::now();
    type_at("/time/end", "25")?;
    let mut typed = stats()?;
    while end(&typed).as_f64() != Some(25.0) && start.elapsed() < SOON {
        typed = stats()?;
    }
    if !typed["study"]["open"]["errors"].is_null() {
        return Err(format!(
            "the value should be there before its check is ({:?}): {}",
            start.elapsed(),
            typed["study"]
        ));
    }
    let s = wait_for("its check follows", SOON, |s| {
        checked(s) && end(s).as_f64() == Some(25.0)
    })?;
    // (its outputs end earlier than it does now)
    let after = s["study"]["checked_by_worker"].as_u64().unwrap_or(0);
    match after > before && s["study"]["open"]["errors"] == 1 {
        true => Ok(()),
        false => Err(format!("the worker should have checked it: {}", s["study"])),
    }
}

/// A worker that cannot be started again leaves the check to the page.
fn dead(link: &str) -> Result<(), String> {
    open(link)?;
    wait_for("the study is checked", SOON, checked)?;
    eval(
        "() => { window.Worker = class { constructor() { throw new Error('no worker') } }; \
         window.studio.stop_mesh_worker(); return 1 }",
    )?;
    type_at("/time/end", "25")?;
    let s = wait_for("the page checks", SOON, |s| {
        checked(s) && end(s).as_f64() == Some(25.0)
    })?;
    match s["study"]["checked_by_worker"].is_null() && s["study"]["open"]["errors"] == 1 {
        true => Ok(()),
        false => Err(format!("the page should have checked it: {}", s["study"])),
    }
}

/// Ctrl+J, Ctrl+B and Ctrl+I show and hide the panels and nothing of the browser's: with the
/// keyboard on the window and in a field of it.
fn keys(link: &str) -> Result<(), String> {
    open(link)?;
    let s = wait_for("the study is checked", SOON, checked)?;
    let mut panels = s["study"]["open"]["panels"].clone();
    // (every key as it comes: eframe stops its way up, and what is left of it to the browser is
    // known once all have heard it)
    eval(
        "() => { window.e2e_keys = []; \
         addEventListener('keydown', (e) => window.e2e_keys.push(e), true); return 1 }",
    )?;
    let pages = |what: &str| -> Result<usize, String> {
        let out = axi(&["pages"])?;
        println!("    pages {what}: {}", out.lines().count());
        Ok(out.lines().count())
    };
    let before = pages("before")?;
    for field in [false, true] {
        for (key, panel) in [("Control+j", 2), ("Control+b", 0), ("Control+i", 1)] {
            if field {
                field_at("/time/end")?;
                // (it shows the form it is in)
                panels = stats()?["study"]["open"]["panels"].clone();
            }
            axi(&["press", key])?;
            let mut want = panels.clone();
            want[panel] = json!(panels[panel] != true);
            wait_for(&format!("{key} (in a field: {field})"), SOON, |s| {
                s["study"]["open"]["panels"] == want
            })?;
            panels = want;
        }
    }
    let keys = eval(
        "() => window.e2e_keys.filter((e) => e.key !== 'Control') \
         .map((e) => [e.key, e.defaultPrevented])",
    )?;
    let twice = json!([
        ["j", true],
        ["b", true],
        ["i", true],
        ["j", true],
        ["b", true],
        ["i", true]
    ]);
    if keys != twice {
        return Err(format!(
            "the browser was left keys of the window (key, taken): {keys}"
        ));
    }
    // with Shift they are the browser's (its developer tools, its bookmarks), as is Alt
    eval("() => { window.e2e_keys.length = 0; return 1 }")?;
    for more in ["Shift", "Alt"] {
        for key in ["i", "j", "b", "k"] {
            axi(&["press", &format!("Control+{more}+{key}")])?;
        }
    }
    std::thread::sleep(Duration::from_millis(500));
    let taken = eval(
        "() => window.e2e_keys.filter((e) => e.key.length === 1) \
         .map((e) => [e.key.toLowerCase(), e.defaultPrevented])",
    )?;
    let left = ["i", "j", "b", "k", "i", "j", "b", "k"].map(|key| json!([key, false]));
    let now = stats()?["study"]["open"]["panels"].clone();
    if taken != json!(left) || now != panels {
        return Err(format!(
            "keys of the browser were taken (key, taken): {taken}; the panels {panels}, now {now}"
        ));
    }
    match pages("after")? == before {
        true => Ok(()),
        false => Err("the browser opened a page of its own".to_owned()),
    }
}

/// A study in a folder of this machine, as the browser's picker gives one.
fn folder(base: &str, out: &Path) -> Result<(), String> {
    open(&format!("{base}?theme=light"))?;
    wait_for("the form shows", SOON, |s| {
        s["address_field"].is_array() && settled(s)
    })?;
    let made = eval(
        "async () => { const root = await navigator.storage.getDirectory(); \
         await root.removeEntry('mine', { recursive: true }).catch(() => null); \
         const top = await root.getDirectoryHandle('mine', { create: true }); \
         for (const at of ['a', 'b']) { \
           const dir = await top.getDirectoryHandle(at, { create: true }); \
           for (const file of ['study.json', 'scene.json', 'cell.xml']) { \
             const w = await (await dir.getFileHandle(file, { create: true })).createWritable(); \
             await w.write(await (await fetch('/studies/channel/' + file)).arrayBuffer()); \
             await w.close(); } } \
         window.showDirectoryPicker = async () => top; return 1 }",
    )?;
    if made != 1 {
        return Err(format!("the folder was not made: {made}"));
    }
    palette("Open a study folder")?;
    let s = wait_for("the studies of the folder", SOON, |s| {
        s["study"]["choose"].is_array()
    })?;
    if s["study"]["choose"] != json!(["a/study.json", "b/study.json"]) {
        return Err(format!("both studies should be offered: {}", s["study"]));
    }
    picture(out, "e2e-builder-choose-light.png");
    // (the keyboard is in the list: its second row)
    axi(&["press", "Tab"])?;
    axi(&["press", "Tab"])?;
    axi(&["press", "Enter"])?;
    let s = wait_for("the study of the folder", SOON, checked)?;
    match s["study"]["open"]["errors"] == 0 && s["study"]["open"]["files"] == json!(["b/cell.xml"])
    {
        true => no_errors(),
        false => Err(format!("the study of the folder: {}", s["study"])),
    }
}

/// Opens the case `name` from a folder of this machine, as the browser's picker gives one: a study
/// that no link names (a new one and one of a ZIP archive are the same to the page).
fn case_from_a_folder(out: &Path, name: &str) -> Result<(), String> {
    let files = serde_json::to_string(&serve_case(out, name)?).map_err(|e| e.to_string())?;
    let made = eval(&format!(
        "async () => {{ const root = await navigator.storage.getDirectory(); \
         await root.removeEntry('case', {{ recursive: true }}).catch(() => null); \
         const dir = await root.getDirectoryHandle('case', {{ create: true }}); \
         for (const file of {files}) {{ \
           const w = await (await dir.getFileHandle(file, {{ create: true }})).createWritable(); \
           await w.write(await (await fetch('/studies/cases/{name}/' + file)).arrayBuffer()); \
           await w.close(); }} \
         window.showDirectoryPicker = async () => dir; return 1 }}"
    ))?;
    if made != 1 {
        return Err(format!("the folder was not made: {made}"));
    }
    palette("Open a study folder")?;
    wait_for("Run is on", SOON, may_run)?;
    Ok(())
}

/// A study that no link names runs on all cores: Studio's page without a store is isolated as it
/// is opened. On the page of a store, which is not, the panel says what helps, and that helps: the
/// address says that a study is open, so the page is isolated once it is loaded again.
fn without_a_link(base: &str, out: &Path) -> Result<(), String> {
    let isolated = || eval("() => self.crossOriginIsolated");
    open(&format!("{base}?theme=light"))?;
    wait_for("the form shows", SOON, |s| {
        s["address_field"].is_array() && settled(s)
    })?;
    let cores = eval("() => navigator.hardwareConcurrency")?;
    if isolated()? != true {
        return Err("Studio's page without a store should be isolated".to_owned());
    }
    case_from_a_folder(out, "lobule")?;
    palette("Run")?;
    let s = all_of_it()?;
    if run_of(&s)["cores"] != cores {
        return Err(format!("it should be on {cores} cores: {}", run_of(&s)));
    }
    no_errors()?;

    // the page of a store (one that is not there will do: the page is the same)
    open(&format!("{base}?store={base}none.zarr&theme=dark"))?;
    wait_for("the form shows", SOON, |s| {
        s["address_field"].is_array() && settled(s)
    })?;
    if isolated()? != false {
        return Err("the page of a store should be left as it is served".to_owned());
    }
    case_from_a_folder(out, "lobule")?;
    address_once("the address says that a study is open", |q| {
        q.split(['?', '&']).any(|part| part == "builder")
    })?;
    palette("Run")?;
    let s = all_of_it()?;
    let alone = run_of(&s)["alone"].to_string();
    if run_of(&s)["cores"] != 1 || !alone.contains("reload the page and open the study again") {
        return Err(format!(
            "it should be on one core and say what helps: {}",
            run_of(&s)
        ));
    }
    picture(out, "e2e-builder-run-one-core-dark.png");
    // what it says helps
    reload(|s| s["address_field"].is_array() && settled(s))?;
    if isolated()? != true {
        return Err("the page should be isolated once it is loaded again".to_owned());
    }
    case_from_a_folder(out, "lobule")?;
    palette("Run")?;
    let s = all_of_it()?;
    match run_of(&s)["cores"] == cores {
        true => Ok(()),
        false => Err(format!(
            "it should be on {cores} cores after the reload: {}",
            run_of(&s)
        )),
    }
}

/// A study that its server gives only to who signs in says what to do, and one of another origin
/// without a CORS rule names that.
fn locked(base: &str, out: &Path) -> Result<(), String> {
    open(&format!(
        "{base}?builder={base}locked/studies/channel/study.json&theme=light"
    ))?;
    let failed = |s: &Value| settled(s) && s["study"]["failed"].is_string();
    let s = wait_for("why it does not open", SOON, failed)?;
    let said = "The study needs a sign-in: download it and open it as a ZIP";
    if !s["study"]["failed"]
        .as_str()
        .is_some_and(|w| w.contains(said))
    {
        return Err(format!("it should say \"{said}\": {}", s["study"]));
    }
    picture(out, "e2e-builder-locked-light.png");
    let other = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let at = format!("http://127.0.0.1:{}", other.port);
    open(&format!(
        "{base}?builder={at}/studies/channel/study.json&theme=dark"
    ))?;
    let s = wait_for("why it does not open", SOON, failed)?;
    if !s["study"]["failed"]
        .as_str()
        .is_some_and(|w| w.contains("CORS"))
    {
        return Err(format!("it should name CORS: {}", s["study"]));
    }
    picture(out, "e2e-builder-cors-dark.png");
    // with its rule it opens
    open(&format!(
        "{base}?builder={at}/bucket/studies/channel/study.json"
    ))?;
    let s = wait_for("the study of another origin", SOON, checked)?;
    match s["study"]["open"]["errors"] == 0 {
        true => Ok(()),
        false => Err(format!("the study of another origin: {}", s["study"])),
    }
}

/// A browser that takes no service worker shows the study all the same, and is not loaded again
/// and again.
fn not_isolated(base: &str, study: &str, out: &Path) -> Result<(), String> {
    // (a page of its own scope, which no worker of the checks before controls)
    let _ = eval(
        "async () => { for (const r of await navigator.serviceWorker.getRegistrations()) \
         await r.unregister(); localStorage.removeItem('e2e_loads'); return 1 }",
    )?;
    let page = std::fs::read_to_string(out.join("index.html")).map_err(|e| e.to_string())?;
    let refused = "<head><script>localStorage.e2e_loads = Number(localStorage.e2e_loads ?? 0) + 1; \
                   navigator.serviceWorker.register = async () => { throw new Error('refused') };\
                   </script>";
    std::fs::write(
        out.join("no-worker.html"),
        page.replacen("<head>", refused, 1),
    )
    .map_err(|e| e.to_string())?;
    open(&format!("{base}no-worker.html?builder={study}"))?;
    wait_for("the study is checked", SOON, checked)?;
    std::thread::sleep(Duration::from_secs(2));
    let loads = eval("() => Number(localStorage.e2e_loads)")?;
    match loads == 1 {
        true => Ok(()),
        false => Err(format!("the page was loaded {loads} times")),
    }
}

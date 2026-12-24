//! Studies in the browser: one opened by its address is edited, its draft restored after a reload,
//! and downloaded as an archive that opens again; its checks are made in the page's worker, and
//! its keys are the window's.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::hcc::{Scratch, downloaded, zip_names};
use super::{address_once, axi, centre, check, console_errors, eval, open, point, rect, reload};
use super::{settled, stats, wait_for};

/// The study of the window's own tests.
#[path = "../../../crates/voxstrata-studio/tests/common/study.rs"]
mod study;

const SOON: Duration = Duration::from_secs(60);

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
    run("a_page_that_cannot_be_isolated_is_loaded_once", &|| {
        not_isolated(base, &study, out)
    });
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

fn until_kept(want: bool) -> Result<(), String> {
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

fn picture(out: &Path, name: &str) {
    let _ = axi(&["screenshot", &out.join(name).to_string_lossy()]);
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

/// Does `command` by its words in the palette.
fn palette(command: &str) -> Result<(), String> {
    axi(&["press", "Control+k"])?;
    std::thread::sleep(Duration::from_millis(500));
    axi(&["type", command])?;
    std::thread::sleep(Duration::from_millis(500));
    axi(&["press", "Enter"])?;
    Ok(())
}

/// Shows the field at `pointer` of the study, and types `text` over what it holds.
fn type_at(pointer: &str, text: &str) -> Result<(), String> {
    eval(&format!(
        "() => {{ window.studio.show_in_study('{pointer}'); return 1 }}"
    ))?;
    std::thread::sleep(Duration::from_millis(700));
    axi(&["press", "Control+a"])?;
    axi(&["type", text])?;
    Ok(())
}

fn no_errors() -> Result<(), String> {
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
    let scratch = Scratch::new(out.with_file_name("web-e2e-studies"));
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
    let query = eval("() => location.search")?;
    if query.as_str().is_some_and(|q| q.contains("builder")) {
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
                eval("() => { window.studio.show_in_study('/time/end'); return 1 }")?;
                std::thread::sleep(Duration::from_millis(700));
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

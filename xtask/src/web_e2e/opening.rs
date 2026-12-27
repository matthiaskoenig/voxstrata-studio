//! Opening in the browser: what does not open says why beside the form to open another, a
//! browser without WebGPU is told what to use, a store on object storage opens by ranges of its
//! files, one of a local folder through the browser's picker, and one made again since the link
//! was written where its server serves it now.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::{
    DOUBLE_CLICK_MS, GEOMETRY, address_once, axi, centre, check, console_errors, eval, open, point,
    rect, reload, settled, skipped, wait_for,
};

/// A voxel result, a mesh result: the examples', where they are.
pub(super) const VOXELS: &str =
    "/datam2/workspaces/voxstrata-examples/example-voxel-bile-500um-308f3c9/run/result.zarr";
const MESH: &str = "/datam2/workspaces/voxstrata-examples/lobules7-h150-308f3c9/result.zarr";

/// Run the checks of opening whose name holds `only` (all: none).
pub fn checks(
    base: &str,
    out: &Path,
    failed: &mut Vec<String>,
    only: Option<&str>,
) -> Result<(), String> {
    // the same files on another origin, which lets no page of this one read them but under
    // /bucket/ and /blobs/ (their CORS rule)
    let other = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let other = format!("http://127.0.0.1:{}/", other.port);
    super::link_geometries(out)?;
    #[cfg(unix)]
    for (name, at) in [("voxels.zarr", VOXELS), ("lobules.zarr", MESH)] {
        let link = out.join(name);
        let _ = std::fs::remove_file(&link);
        if Path::new(at).exists() {
            std::os::unix::fs::symlink(at, &link)
                .map_err(|e| format!("{}: {e}", link.display()))?;
        }
    }
    let mut run = |name: &str, f: &dyn Fn() -> Result<(), String>| {
        if only.is_none_or(|o| name.contains(o)) {
            check(name, f(), failed);
        }
    };
    run("a_page_of_no_store_offers_to_open_one", &|| {
        form_first(base, out)
    });
    run("a_missing_store_says_so", &|| missing(base));
    run("an_unreachable_store_names_cors", &|| {
        names_cors(base, &other, out)
    });
    run("without_webgpu_the_browsers_are_named", &|| {
        without_webgpu(base, out)
    });
    if Path::new(VOXELS).exists() {
        run("a_store_on_object_storage_opens_with_range_reads", &|| {
            object_storage(base, &other, out)
        });
        run("the_volumes_look_stays_after_a_reload", &|| {
            volumes_look(base, out)
        });
    } else {
        for name in [
            "a_store_on_object_storage_opens_with_range_reads",
            "the_volumes_look_stays_after_a_reload",
        ] {
            skipped(name, &format!("no voxel store at {VOXELS}"));
        }
    }
    run("a_store_opens_from_a_local_folder", &|| {
        local_folder(base, out)
    });
    run(
        "a_store_beside_the_page_opens_by_its_relative_address",
        &|| beside_the_page(base),
    );
    run("a_store_made_again_opens_from_its_old_link", &|| {
        made_again(base, out)
    });
    run("a_reload_shows_the_view_as_it_was_left", &|| {
        reload_shows_the_view(base, out)
    });
    run("a_token_goes_to_no_other_host", &|| {
        super::token::goes_to_no_other_host(base, out)
    });
    Ok(())
}

/// The picture of the page, `name`.
fn picture(out: &Path, name: &str) {
    let _ = axi(&["screenshot", &out.join(name).to_string_lossy()]);
}

/// A geometry is drawn.
fn drawn(s: &Value) -> bool {
    s["geometry"].is_string()
        && settled(s)
        && s["geometry_drawn"][0]["points"].as_u64().unwrap_or(0) > 0
}

/// The console has no error.
fn console_clean() -> Result<(), String> {
    let errors = console_errors()?;
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Type `address` in the form of the page showing `s`, and open it.
fn type_address(s: &Value, address: &str) -> Result<(), String> {
    let (x, y) = centre(rect(&s["address_field"]).ok_or("no field")?);
    point(x, y, true)?;
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    axi(&["press", "Control+a"])?;
    axi(&["type", address])?;
    axi(&["press", "Enter"])?;
    Ok(())
}

/// The form of a page whose store did not open, once it shows: its stats, the reason holding
/// each of `said`.
fn unopened(said: &[&str]) -> Result<Value, String> {
    let s = wait_for("the reason shows", Duration::from_secs(60), |s| {
        s["unopened"].is_string() && s["address_field"].is_array() && settled(s)
    })?;
    let why = s["unopened"].as_str().unwrap_or_default();
    match said.iter().find(|t| !why.contains(**t)) {
        Some(missing) => Err(format!("the reason should say \"{missing}\": {why}")),
        None => Ok(s),
    }
}

/// A page whose link names nothing shows the form, with nothing failed; an address typed opens,
/// and a reload shows its store again.
fn form_first(base: &str, out: &Path) -> Result<(), String> {
    open(base)?;
    let s = wait_for("the form shows", Duration::from_secs(60), |s| {
        s["address_field"].is_array() && settled(s)
    })?;
    if !s["unopened"].is_null() || !s["store"].is_null() {
        return Err(format!("nothing was asked for: {s}"));
    }
    picture(out, "e2e-start.png");
    let store = format!("{base}geometry-cube-quad.zarr");
    type_address(&s, &store)?;
    wait_for("the store typed opens", Duration::from_secs(120), drawn)?;
    address_once("the store's link", |q| q == format!("?store={store}"))?;
    // the address names it: a reload shows it again
    reload(drawn)?;
    console_clean()
}

/// A link of a store which is not there says so beside the form; the address mended opens.
fn missing(base: &str) -> Result<(), String> {
    open(&format!(
        "{base}?store={base}geometry-cube.zarr&theme=light"
    ))?;
    let s = unopened(&["There is no store at", "geometry-cube.zarr"])?;
    let store = format!("{base}geometry-cube-quad.zarr");
    type_address(&s, &store)?;
    let s = wait_for("the address mended opens", Duration::from_secs(120), drawn)?;
    if s["theme"] != "light" {
        return Err(format!("the link's theme should stay: {}", s["theme"]));
    }
    Ok(())
}

/// A store of another origin which gives this page no leave to read it: the reason names CORS.
fn names_cors(base: &str, other: &str, out: &Path) -> Result<(), String> {
    open(&format!(
        "{base}?store={other}geometry-cube-quad.zarr&theme=dark"
    ))?;
    unopened(&[
        "CORS",
        other.trim_end_matches('/').trim_start_matches("http://"),
    ])?;
    picture(out, "e2e-unreachable.png");
    open(&format!(
        "{base}?store={other}geometry-cube-quad.zarr&theme=light"
    ))?;
    unopened(&["CORS"])?;
    picture(out, "e2e-unreachable-light.png");
    Ok(())
}

/// A browser which has no WebGPU: the page says which have it.
fn without_webgpu(base: &str, out: &Path) -> Result<(), String> {
    let page = std::fs::read_to_string(out.join("index.html")).map_err(|e| e.to_string())?;
    let none = "<script>Object.defineProperty(Navigator.prototype, \"gpu\", { get: () => undefined });</script>";
    std::fs::write(
        out.join("no-webgpu.html"),
        page.replacen("<head>", &format!("<head>{none}"), 1),
    )
    .map_err(|e| e.to_string())?;
    open(&format!("{base}no-webgpu.html"))?;
    let said = "WebGPU is not available (no navigator.gpu). Voxstrata Studio needs a recent \
                Chrome, Edge or Safari (version 26 or later), or Firefox on Windows or macOS.";
    let start = std::time::Instant::now();
    loop {
        let text = eval("() => document.body.innerText")?;
        if text.as_str().is_some_and(|t| t.contains(said)) {
            picture(out, "e2e-no-webgpu.png");
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(30) {
            return Err(format!("the page should say: {said}; it says {text}"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// A result on object storage of another origin (its CORS rule; no bearer token taken), and on
/// one which takes no suffix range: opened and drawn.
fn object_storage(base: &str, other: &str, out: &Path) -> Result<(), String> {
    for host in ["bucket", "blobs"] {
        open(&format!("{base}?store={other}{host}/voxels.zarr"))?;
        let s = wait_for(
            &format!("the store of /{host}/ is drawn"),
            Duration::from_secs(120),
            |s| s["store"].is_string() && settled(s) && s["uploads"].as_u64().unwrap_or(0) > 0,
        )?;
        if s["failed"] != 0 {
            return Err(format!("bricks were not read from /{host}/: {s}"));
        }
        picture(out, &format!("e2e-{host}.png"));
        console_clean()?;
    }
    Ok(())
}

/// A store of the page's own host, named by an address relative to the page (as the examples of
/// Studio's site are: `?store=examples/<name>/result.zarr`): opened and drawn, the address kept
/// as it was written.
fn beside_the_page(base: &str) -> Result<(), String> {
    open(&format!("{base}?store=geometry-cube-quad.zarr"))?;
    wait_for(
        "the store beside the page is drawn",
        Duration::from_secs(120),
        drawn,
    )?;
    address_once("the relative address", |q| {
        q.contains("store=geometry-cube-quad.zarr")
    })?;
    console_clean()
}

/// The volume view of a link with its opacity and density, its projection changed from the
/// palette: the address takes it, and a reload shows the same view.
fn volumes_look(base: &str, out: &Path) -> Result<(), String> {
    open(&format!(
        "{base}?store={base}voxels.zarr&p1.view=3d&p1.mode=volume\
         &volume.opacity=0.3,0.7&volume.density=0.4&volume.step=0.25"
    ))?;
    let drawn =
        |s: &Value| s["store"].is_string() && settled(s) && s["uploads"].as_u64().unwrap_or(0) > 0;
    let s = wait_for("the volume is drawn", Duration::from_secs(120), drawn)?;
    let look = |projection: &str| {
        serde_json::json!({ "opacity": [0.3, 0.7], "density": 0.4, "step": 0.25,
                            "projection": projection })
    };
    if s["volume"] != look("composite") {
        return Err(format!("the link's look: {}", s["volume"]));
    }
    axi(&["press", "Control+k"])?;
    std::thread::sleep(Duration::from_millis(500));
    axi(&["type", "Maximum intensity"])?;
    std::thread::sleep(Duration::from_millis(500));
    axi(&["press", "Enter"])?;
    let address = address_once("the projection in the address", |q| {
        q.contains("volume.projection=maximum")
    })?;
    picture(out, "e2e-volume-look.png");
    let s = reload(drawn)?;
    picture(out, "e2e-volume-look-reload.png");
    if s["volume"] != look("maximum") {
        return Err(format!("after a reload of {address}: {}", s["volume"]));
    }
    address_once("the same address", |q| q == address)?;
    console_clean()
}

/// a_reload_shows_the_view_as_it_was_left: the cube's geometry in 3D, its camera never moved;
/// the window made narrower, the camera is fitted to the view's new shape and stays out of
/// the address; the bounds hidden by the palette's command are in the address; reloaded, the
/// page shows the camera of before and no bounds, at the same address.
fn reload_shows_the_view(base: &str, out: &Path) -> Result<(), String> {
    open(&format!("{base}?store={base}geometry-cube-quad.zarr"))?;
    let first = wait_for("the cube is drawn", Duration::from_secs(120), drawn)?;
    let size = eval("() => [window.innerWidth, window.innerHeight]")?;
    let back = |result: Result<(), String>| {
        // the window as it was, whatever came of the check
        let (w, h) = (
            size[0].as_f64().unwrap_or(1280.0),
            size[1].as_f64().unwrap_or(800.0),
        );
        let _ = axi(&["resize", &format!("{w:.0}"), &format!("{h:.0}")]);
        result
    };
    back((|| {
        axi(&["resize", "820", "900"])?;
        let distance = |s: &Value| s["cameras"][0]["distance"].as_f64().unwrap_or(0.0);
        let narrow = wait_for(
            "the camera is fitted to the narrower view",
            Duration::from_secs(60),
            |s| drawn(s) && (distance(s) - distance(&first)).abs() > 1e-3 * distance(&first),
        )?;
        if narrow["camera_moved"] != false {
            return Err(format!("nobody moved the camera: {}", narrow["cameras"][0]));
        }
        axi(&["press", "Control+k"])?;
        std::thread::sleep(Duration::from_millis(500));
        axi(&["type", "Show or hide the bounds"])?;
        std::thread::sleep(Duration::from_millis(500));
        axi(&["press", "Enter"])?;
        let address = address_once("the bounds hidden in the address", |q| {
            q.contains("bounds.shown=0")
        })?;
        if address.contains("cam=") {
            return Err(format!("a camera nobody moved is in no address: {address}"));
        }
        let left = wait_for("the bounds are hidden", Duration::from_secs(60), |s| {
            drawn(s) && s["shown"]["bounds"] == false
        })?;
        picture(out, "e2e-reload-view.png");
        let again = reload(drawn)?;
        picture(out, "e2e-reload-view-again.png");
        if again["shown"] != left["shown"] {
            return Err(format!(
                "after a reload of {address} the layers show {}, before {}",
                again["shown"], left["shown"]
            ));
        }
        let (was, is) = (&left["cameras"][0], &again["cameras"][0]);
        let near = |key: &str, k: Option<usize>| {
            let of = |c: &Value| match k {
                Some(k) => c[key][k].as_f64(),
                None => c[key].as_f64(),
            };
            match (of(was), of(is)) {
                (Some(a), Some(b)) => (a - b).abs() <= 1e-4 * a.abs().max(1.0),
                _ => false,
            }
        };
        let same = near("distance", None)
            && near("yaw", None)
            && near("pitch", None)
            && (0..3).all(|k| near("target", Some(k)))
            && again["camera_moved"] == false;
        if !same {
            return Err(format!(
                "after a reload of {address} the camera is {is}, before {was}"
            ));
        }
        address_once("the same address", |q| q == address)?;
        console_clean()
    })())
}

/// The files below `dir`, by their paths in it.
fn files_below(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_owned()];
    while let Some(at) = open.pop() {
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else if let Ok(name) = path.strip_prefix(dir) {
                found.push(name.to_string_lossy().into_owned());
            }
        }
    }
    found
}

/// Open folder on the page shown gives the folder of the store `name`, the files of `dir`: a
/// copy in the page's own file system, a folder's handle as the browser's picker gives one.
fn pick(name: &str, dir: &Path) -> Result<(), String> {
    let files = serde_json::to_string(&files_below(dir)).map_err(|e| e.to_string())?;
    let put = eval(&format!(
        "async () => {{ const root = await navigator.storage.getDirectory(); \
         await root.removeEntry('{name}', {{ recursive: true }}).catch(() => null); \
         const store = await root.getDirectoryHandle('{name}', {{ create: true }}); \
         for (const file of {files}) {{ \
           const parts = file.split('/'); let at = store; \
           for (const p of parts.slice(0, -1)) at = await at.getDirectoryHandle(p, {{ create: true }}); \
           const w = await (await at.getFileHandle(parts.at(-1), {{ create: true }})).createWritable(); \
           await w.write(await (await fetch('/{name}/' + file)).arrayBuffer()); await w.close(); }} \
         window.showDirectoryPicker = async () => store; return 1 }}"
    ))?;
    if put != 1 {
        return Err(format!("the folder was not made: {put}"));
    }
    let s = wait_for("the form shows", Duration::from_secs(60), |s| {
        s["open_folder"].is_array() && settled(s)
    })?;
    let (x, y) = centre(rect(&s["open_folder"]).ok_or("no Open folder")?);
    point(x, y, true)
}

/// Open folder: a geometry with an image (its bricks read in the workers) and a mesh result
/// (read in the mesh worker) of a folder open and draw; the address names no folder, which no
/// link can.
fn local_folder(base: &str, out: &Path) -> Result<(), String> {
    let no_address = || -> Result<(), String> {
        let search = eval("() => location.search")?;
        if search.as_str().is_some_and(|q| q.contains("store")) {
            return Err(format!("the address should name no folder: {search}"));
        }
        Ok(())
    };
    open(base)?;
    let name = "geometry-slide-field.zarr";
    pick(name, &Path::new(GEOMETRY).join(name))?;
    let s = wait_for("the folder's store", Duration::from_secs(120), |s| {
        s["geometry"].is_string() && settled(s) && s["uploads"].as_u64().unwrap_or(0) > 0
    })?;
    if s["failed"] != 0 {
        return Err(format!("bricks were not read from the folder: {s}"));
    }
    no_address()?;
    picture(out, "e2e-folder.png");
    console_clean()?;
    if Path::new(MESH).exists() {
        open(base)?;
        pick("lobules.zarr", Path::new(MESH))?;
        let s = wait_for("the folder's mesh", Duration::from_secs(120), |s| {
            s["store"].is_string() && settled(s)
        })?;
        if s["mesh_failed"] != 0 {
            return Err(format!("the mesh was not read from the folder: {s}"));
        }
        no_address()?;
        picture(out, "e2e-folder-mesh.png");
        console_clean()?;
    } else {
        let part = "a_store_opens_from_a_local_folder (its part with a mesh)";
        skipped(part, &format!("no mesh store at {MESH}"));
    }
    Ok(())
}

/// A store of `voxstrata serve` made again since its page was opened: its generation is gone
/// (410), and a reload opens it where the server serves it now, which the address then names.
fn made_again(base: &str, out: &Path) -> Result<(), String> {
    let server = super::served(base, out)?;
    let generations = out.join("served/g");
    let now = "ba9876543210";
    let _ = std::fs::remove_dir_all(generations.join(now));
    let list = |generation: &str| {
        std::fs::write(
            out.join("served/api/stores.json"),
            format!(
                r#"{{"type":"stores","stores":[{{"path":"cube","format":"geometry/1","written":0,"times":0,"state":"done","generation":"{generation}","href":"g/{generation}/stores/cube"}}]}}"#
            ),
        )
        .map_err(|e| e.to_string())
    };
    list(super::GENERATION)?;
    let link = |generation: &str| format!("{server}g/{generation}/stores/cube");
    open(&format!(
        "{base}?store={}#token={}",
        link(super::GENERATION),
        voxstrata_devhost::LOCKED_TOKEN
    ))?;
    wait_for("the store is drawn", Duration::from_secs(120), drawn)?;
    // made again: another generation in place of its last
    std::fs::rename(generations.join(super::GENERATION), generations.join(now))
        .map_err(|e| e.to_string())?;
    list(now)?;
    reload(drawn)?;
    address_once("the link of the store as it is now", |q| {
        q.starts_with(&format!("?store={}", link(now)))
    })?;
    // (as the other checks serve it)
    std::fs::remove_dir_all(generations.join(now)).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(out.join("served/api/stores.json"));
    super::served(base, out).map(|_| ())
}

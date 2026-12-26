//! The `<voxstrata-studio>` element in a page of its own (`element-test.html`, written beside
//! the web app), as a docs page holds it: its attributes are the link's (the same view as the
//! full page's of that query), and the page's own leave the view as it is; it fires `change`
//! with the query and the document (the page's address never touched); its canvas is as wide
//! as the element, in a column or fitted to its content (on a phone too, never wider than the
//! window), and it waits while hidden; it follows the page's colour scheme and the system's;
//! two elements of different stores draw side by side, one failing leaves the others, and one
//! failing starts once its attributes are corrected; taken out it lets its workers and its
//! device go, put back it shows its view again, and its instance used again shows only the next
//! element's store; in a page left for the back/forward cache likewise; a token is its
//! property's (set before the element is defined too, or typed at a server's prompt in it),
//! never seen, never in a link copied; the page's focus stays where it is as an element starts,
//! and the reader's (a Tab or a click into it) stays in it; the wheel scrolls the page and zooms
//! with Ctrl or once the reader clicked the element, and what it says is in the theme's colours.
//! Every check fails on a console error but the ones it brings about.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{DOUBLE_CLICK_MS, axi, check, console_errors, eval, open, rect};

/// The page the elements are put in: a column of a docs page's width, with what the checks
/// read: each worker the page starts (its script, and whether it was terminated), each device
/// destroyed, each service worker registered,
/// each event of an element (heard on the way down: they do not bubble); `e2e.hold` makes the
/// adapters asked for late, `e2e.lateProbe` the check of the device pixels (`e2e.probes`:
/// its probes).
const PAGE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Elements of Voxstrata Studio</title>
  <link rel="icon" href="data:,">
  <style>
    body { margin: 0; padding: 24px 32px; font: 15px/1.5 system-ui, sans-serif; }
    :root { color-scheme: light; }
    :root.dark { color-scheme: dark; background: #17191c; color: #e6e8eb; }
    .column { max-width: 960px; margin: 0 auto; }
    .pair { display: grid; grid-template-columns: 1fr 1fr; gap: 16px; }
    voxstrata-studio { margin: 16px 0; border-radius: 6px; }
  </style>
  <script>
    window.e2e = { workers: [], destroyed: 0, events: [], copied: [] };
    // what a link copied would put in the clipboard
    if (navigator.clipboard) {
      navigator.clipboard.writeText = (text) => { e2e.copied.push(text); return Promise.resolve(); };
    }
    const Made = window.Worker;
    window.Worker = class extends Made {
      constructor(...args) { super(...args); this.url = String(args[0]); this.terminated = false; e2e.workers.push(this); }
      terminate() { this.terminated = true; super.terminate(); }
    };
    // an adapter asked for while `e2e.hold` is set comes that many ms late (a slow start)
    if (window.GPU) {
      const ask = GPU.prototype.requestAdapter;
      GPU.prototype.requestAdapter = function (...args) {
        const hold = e2e.hold;
        const adapter = ask.apply(this, args);
        const late = (a) => new Promise((ok) => setTimeout(() => ok(a), hold));
        return hold ? adapter.then(late) : adapter;
      };
    }
    if (window.GPUDevice) {
      const destroy = GPUDevice.prototype.destroy;
      GPUDevice.prototype.destroy = function () { e2e.destroyed += 1; return destroy.call(this); };
    }
    for (const kind of ["change", "open", "error"]) {
      addEventListener(kind, (e) => {
        if (e.target?.localName === "voxstrata-studio")
          e2e.events.push({ id: e.target.id, kind, detail: e.detail, at: performance.now() });
      }, true);
    }
    // a service worker registered by the page (an element never registers one)
    e2e.registered = [];
    if (window.ServiceWorkerContainer) {
      const register = ServiceWorkerContainer.prototype.register;
      ServiceWorkerContainer.prototype.register = function (...args) {
        e2e.registered.push(String(args[0]));
        return register.apply(this, args);
      };
    }
    // Studio's probes of the device pixels (a hidden canvas on the page's root, each told by a
    // resize observer) are counted; while `e2e.lateProbe` is set, what is told of one comes
    // that many ms late (a slow check)
    e2e.probes = 0;
    const probed = new WeakSet();
    const Observer = window.ResizeObserver;
    window.ResizeObserver = class extends Observer {
      constructor(told) {
        super((entries, observer) => {
          const t = entries[0]?.target;
          const probe = t?.parentNode === document.documentElement &&
            t.style.visibility === "hidden";
          if (probe && !probed.has(t)) { probed.add(t); e2e.probes += 1; }
          const late = probe ? e2e.lateProbe : 0;
          if (late) setTimeout(() => told(entries, observer), late);
          else told(entries, observer);
        });
      }
    };
    window.e2e.loaded = location.href;
    window.e2e.history = history.length;
  </script>
  <script type="module" src="./element.js"></script>
</head>
<body>
  <div class="column" id="column">
    <h1>A page of a docs site</h1>
    <p>The figures below are Voxstrata Studio, as elements of this page.</p>
  </div>
</body>
</html>
"#;

/// The page above without WebGPU (as a browser without it shows it).
const NO_WEBGPU: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <link rel="icon" href="data:,">
  <script>
    Object.defineProperty(Navigator.prototype, "gpu", { get: () => undefined });
    window.e2e = { events: [] };
    addEventListener("error", (e) => {
      if (e.target?.localName === "voxstrata-studio") e2e.events.push({ kind: "error", detail: e.detail });
    }, true);
  </script>
  <script type="module" src="./element.js"></script>
</head>
<body><voxstrata-studio id="a"></voxstrata-studio></body>
</html>
"#;

/// A page whose script sets the token of its element before `element.js` (a module, run once
/// the page is read) defines the element: `{store}`, `{token}` filled in.
const EARLY: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>A token set early</title>
  <link rel="icon" href="data:,">
  <script type="module" src="./element.js"></script>
</head>
<body>
  <voxstrata-studio id="a" store="{store}"></voxstrata-studio>
  <script>document.getElementById("a").token = "{token}";</script>
</body>
</html>
"#;

/// A page whose script sets the token of its element before `element.js` defines it, and its
/// stores once it is defined, while Studio's code still loads: first `{first}`, then `{second}`;
/// `{token}` filled in.
const EARLY_UNBOUND: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>A token set early, its stores late</title>
  <link rel="icon" href="data:,">
  <script type="module" src="./element.js"></script>
  <script type="module">
    const a = document.getElementById("a");
    a.setAttribute("store", "{first}");
    a.setAttribute("store", "{second}");
  </script>
</head>
<body>
  <voxstrata-studio id="a"></voxstrata-studio>
  <script>document.getElementById("a").token = "{token}";</script>
</body>
</html>
"#;

/// A page whose script sets the token of an element of its markup before `element.js` defines
/// it: the element's `{attributes}`, `{token}` filled in.
const EARLY_MARKUP: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>A token set early on an element of the markup</title>
  <link rel="icon" href="data:,">
  <script type="module" src="./element.js"></script>
</head>
<body>
  <voxstrata-studio id="a" {attributes}></voxstrata-studio>
  <script>document.getElementById("a").token = "{token}";</script>
</body>
</html>
"#;

/// The voxel result without a geometry which `write_voxels` writes beside the page.
const VOXELS: &str = "voxels-no-geometry.zarr";

/// The query of the view the first check opens in the full page and in an element.
const VIEW: &str = "p1.view=3d&p1.map=magma&time=5&theme=light";

/// What the element `id` shows (its `stats()`), null before it runs.
fn stats_of(id: &str) -> Result<Value, String> {
    eval(&format!(
        "() => {{ const e = document.getElementById('{id}'); return e && e.stats ? e.stats() : 'null' }}"
    ))
}

/// Wait up to `limit` for `ok` of the element `id`'s stats; the last stats.
fn wait_on(
    id: &str,
    what: &str,
    limit: Duration,
    ok: impl Fn(&Value) -> bool,
) -> Result<Value, String> {
    let start = Instant::now();
    loop {
        let s = stats_of(id)?;
        if ok(&s) {
            return Ok(s);
        }
        if start.elapsed() > limit {
            return Err(format!("{what}: not within {limit:?}; {id}: {s}"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn drawn(s: &Value) -> bool {
    s["settled"] == true && s["uploads"].as_u64().unwrap_or(0) > 0
}

/// Put `markup` (elements) into the page's column, after what it holds.
fn put(markup: &str) -> Result<(), String> {
    let markup = serde_json::to_string(markup).map_err(|e| e.to_string())?;
    eval(&format!(
        "() => {{ document.getElementById('column').insertAdjacentHTML('beforeend', {markup}); window.e2e.put = performance.now(); return 1 }}"
    ))?;
    Ok(())
}

/// The events of the element `id` of the kind `kind`, their details.
fn events(id: &str, kind: &str) -> Result<Vec<Value>, String> {
    let all = eval(&format!(
        "() => JSON.stringify(e2e.events.filter(e => e.id === '{id}' && e.kind === '{kind}').map(e => e.detail))"
    ))?;
    Ok(all.as_array().cloned().unwrap_or_default())
}

/// The canvas of the element `id`: its CSS box (left, top, width, height), its pixels, and
/// the element's box.
fn boxes(id: &str) -> Result<Value, String> {
    eval(&format!(
        "() => {{ const e = document.getElementById('{id}'); const c = e.shadowRoot.querySelector('canvas.studio'); const r = c.getBoundingClientRect(); const h = e.getBoundingClientRect(); return JSON.stringify({{ canvas: [r.left, r.top, r.width, r.height], pixels: [c.width, c.height], host: [h.left, h.top, h.width, h.height], dpr: devicePixelRatio, window: innerWidth, scroll: document.documentElement.scrollWidth }}) }}"
    ))
}

/// The canvas of `boxes` has a device pixel for each of the device's (its CSS size times the
/// device-pixel ratio): egui lays itself out across the whole of it.
fn device_pixels(b: &Value, what: &str) -> Result<(), String> {
    let n = |v: &Value| v.as_f64().unwrap_or(0.0);
    let dpr = n(&b["dpr"]);
    let (w, h) = (n(&b["canvas"][2]) * dpr, n(&b["canvas"][3]) * dpr);
    let (pw, ph) = (n(&b["pixels"][0]), n(&b["pixels"][1]));
    if dpr < 1.0 || (pw - w).abs() > 1.5 || (ph - h).abs() > 1.5 {
        return Err(format!(
            "{what}: the canvas should have {w} x {h} device pixels (its CSS size at a ratio of \
             {dpr}), it has {pw} x {ph}: {b}"
        ));
    }
    Ok(())
}

/// A click at (x, y) of the element `id`'s canvas (its CSS pixels), sent where the browser's
/// hit-testing in its shadow root sends a user's.
fn click_in(id: &str, x: f64, y: f64) -> Result<(), String> {
    eval(&format!(
        "() => {{ const e = document.getElementById('{id}'); const r = e.shadowRoot.querySelector('canvas.studio').getBoundingClientRect();
           const x = r.left + {x}, y = r.top + {y};
           const c = e.shadowRoot.elementFromPoint(x, y) ?? e.shadowRoot.querySelector('canvas.studio');
           const at = {{ clientX: x, clientY: y, bubbles: true, composed: true, pointerId: 1, pointerType: 'mouse', isPrimary: true }};
           c.dispatchEvent(new PointerEvent('pointermove', at));
           c.dispatchEvent(new MouseEvent('mousemove', at));
           c.dispatchEvent(new PointerEvent('pointerdown', {{ ...at, button: 0, buttons: 1 }}));
           c.dispatchEvent(new PointerEvent('pointerup', {{ ...at, button: 0, buttons: 0 }}));
           return 1 }}"
    ))?;
    Ok(())
}

/// Seek the element `id` to time `index` of `n` by a click on its timeline's rail.
fn seek_in(id: &str, s: &Value, index: usize, n: usize) -> Result<(), String> {
    let [x0, y0, x1, y1] = rect(&s["places"]["rail"]).ok_or("no timeline")?;
    let x = x0 + (x1 - x0) * index as f64 / (n.max(2) - 1) as f64;
    click_in(id, x, 0.5 * (y0 + y1))?;
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS));
    Ok(())
}

/// The page's address and history as the page loaded them: an element never touches them.
fn address_untouched() -> Result<(), String> {
    let page = eval(
        "() => JSON.stringify({ href: location.href, loaded: e2e.loaded, length: history.length, history: e2e.history, state: history.state })",
    )?;
    if page["href"] != page["loaded"]
        || page["length"] != page["history"]
        || !page["state"].is_null()
    {
        return Err(format!("the page's address or history changed: {page}"));
    }
    Ok(())
}

/// The console's lines of `kind` (warn, error) holding `text`.
fn console_says(kind: &str, text: &str) -> Result<usize, String> {
    let out = axi(&["console", "--type", kind])?;
    Ok(out.lines().filter(|l| l.contains(text)).count())
}

fn theme(s: &Value) -> &str {
    s["theme"].as_str().unwrap_or_default()
}

/// The console's errors but those holding one of `brought` (what the check brought about).
fn console_clean(brought: &[&str]) -> Result<(), String> {
    let errors: Vec<String> = console_errors()?
        .into_iter()
        .filter(|e| !brought.iter().any(|b| e.contains(b)))
        .collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("the console: {errors:?}"))
    }
}

/// What a store that is not there brings about in the console.
const NOT_THERE: &[&str] = &[
    "nothing-here.zarr",
    "status of 404",
    "The store could not be opened",
];

/// Run the element's checks: each fails on a console error but the ones it brings about.
pub fn checks(
    base: &str,
    out: &Path,
    failed: &mut Vec<String>,
    only: Option<&str>,
) -> Result<(), String> {
    std::fs::write(out.join("element-test.html"), PAGE).map_err(|e| e.to_string())?;
    std::fs::write(out.join("element-no-webgpu.html"), NO_WEBGPU).map_err(|e| e.to_string())?;
    let secret = voxstrata_devhost::LOCKED_TOKEN;
    std::fs::write(
        out.join("element-early.html"),
        EARLY
            .replace("{store}", &format!("{base}locked/geometry-cube-quad.zarr"))
            .replace("{token}", secret),
    )
    .map_err(|e| e.to_string())?;
    super::link_geometries(out)?;
    let server = super::served(base, out)?;
    let page = format!("{base}element-test.html");
    // a window wider than a docs page's column (a browser just started takes a page of its own
    // first: the driver loses the first page it opens of a server's)
    open("data:text/html,<title>Elements</title>")?;
    axi(&["resize", "1280", "900"])?;
    // (the checks whose name holds `only`, where it is given)
    let mut run = |name: &str, result: &dyn Fn() -> Result<(), String>, brought: &[&str]| {
        if only.is_none_or(|o| name.contains(o)) {
            check(name, result().and_then(|()| console_clean(brought)), failed);
        }
    };
    run(
        "the_element_takes_the_attributes_of_the_url",
        &|| takes_the_attributes(base, &page),
        &[],
    );
    run(
        "the_pages_own_attributes_leave_the_view_the_reader_set",
        &|| the_pages_own_attributes(&page),
        &[],
    );
    run(
        "the_element_fires_change_with_the_query_and_document",
        &|| fires_change(&page, out),
        &[],
    );
    run(
        "a_narrow_element_sizes_its_canvas_by_its_own_width",
        &|| narrow(&page, out),
        &[],
    );
    run(
        "an_element_fitted_to_its_content_is_640_px_wide_and_no_wider_than_its_container",
        &|| fitted(&page, out),
        &[],
    );
    run(
        "a_hidden_element_draws_nothing_until_it_is_shown",
        &|| hidden(&page),
        &[],
    );
    run(
        "the_element_follows_the_pages_color_scheme",
        &|| follows_the_scheme(&page, out),
        &[],
    );
    run(
        "the_element_follows_the_systems_color_scheme_unless_its_theme_names_one",
        &|| follows_the_system(&page),
        &[],
    );
    run(
        "two_elements_of_different_stores_draw_and_one_failing_leaves_the_others",
        &|| two_elements(base, &page, out),
        NOT_THERE,
    );
    run(
        "an_element_that_could_not_start_starts_once_its_attributes_are_corrected",
        &|| corrected(base, &page),
        NOT_THERE,
    );
    run(
        "a_failure_that_happens_again_is_told_again",
        &|| told_again(base, &page),
        NOT_THERE,
    );
    run(
        "an_element_taken_out_lets_its_workers_and_device_go_and_put_back_shows_its_view",
        &|| taken_out(&page),
        &[],
    );
    run(
        "an_instance_used_again_shows_only_the_next_elements_store",
        &|| used_again(base, &page),
        &[],
    );
    run(
        "an_element_in_a_page_left_for_the_back_forward_cache_draws_again_on_return",
        &|| back_forward(base, &page),
        &[],
    );
    run(
        "a_locked_store_is_read_with_the_token_property_which_is_never_shown",
        &|| token(base, &page, out),
        // (the slide of the other host is a Zarr v2 store: it is asked for a zarr.json first)
        &["the server responded with a status of 404"],
    );
    run(
        "a_token_set_on_the_element_stays_with_the_server_it_was_set_for",
        &|| token_stays(base, &page, out),
        // (the host named as a server is none: asked what it is, it has no such file)
        &["the server responded with a status of 404"],
    );
    run(
        "a_token_set_before_its_server_is_bound_to_the_first_server_the_page_names",
        &|| token_binds_first(base, &page, out),
        // (a store's address relative to the page does not open in an element)
        &[
            "voxstrata-studio:",
            "the server responded with a status of 40",
        ],
    );
    run(
        "a_token_set_early_on_an_element_of_the_markup_is_bound_by_the_rule_not_by_their_order",
        &|| token_of_markup(base, &server, out),
        &["the server responded with a status of 40"],
    );
    run(
        "a_token_set_again_is_bound_anew_also_where_it_is_the_same",
        &|| token_set_again(&page, out),
        // (the first host refuses its store in the end, and the element says so; asked whether
        // it is a server, this host of files lets no page of another host read the answer)
        &[
            "voxstrata-studio:",
            "the server responded with a status of 40",
            "blocked by CORS policy",
            "net::ERR_FAILED",
        ],
    );
    run(
        "a_token_set_before_the_element_is_defined_opens_its_store",
        &|| token_set_early(base),
        &[],
    );
    run(
        "a_token_typed_in_the_element_is_kept_in_its_property_never_shown",
        &|| token_typed(&page, &server),
        // the server's list asked for without the token: refused, as it asks for it
        &["status of 401"],
    );
    run(
        "the_pages_focus_stays_where_it_is_as_an_element_starts",
        &|| focus(base, &page),
        &[],
    );
    run(
        "the_wheel_scrolls_the_page_and_zooms_with_ctrl_or_once_the_element_is_clicked",
        &|| wheel(&page, out),
        &[],
    );
    run(
        "a_run_in_the_element_takes_its_scene_and_workers_and_says_why_it_is_on_one_core",
        &|| run_in_the_element(&page),
        &[],
    );
    run(
        "the_run_worker_of_an_element_taken_out_ends",
        &|| run_taken_out(&page, r#"scene="lobule2d""#),
        &[],
    );
    run(
        "the_hcc_run_worker_of_an_element_taken_out_ends",
        &|| run_taken_out(&page, r#"scene="hcc" hcc.grid="40" hcc.days="28""#),
        &[],
    );
    run(
        "an_hcc_run_in_the_element_saves_its_archive",
        &|| hcc_in_the_element(&page),
        &[],
    );
    run(
        "two_hcc_elements_run_at_once_each_reading_its_own_store",
        &|| two_hcc_runs(&page),
        &[],
    );
    run(
        "an_element_without_webgpu_says_what_it_needs",
        &|| no_webgpu(base),
        &["WebGPU is not available"],
    );
    Ok(())
}

/// the_element_takes_the_attributes_of_the_url: the view of a query in the full page, and an
/// element of its names and values as attributes, show the same: the same view (its query,
/// as the page's address holds it, and the element's first `change`), the same time and
/// theme. A name Studio does not know is said once, in an `error` event and in the console.
fn takes_the_attributes(base: &str, page: &str) -> Result<(), String> {
    // (an element without a store shows the synthetic field, a page where its link asks for it)
    let synthetic = "&synthetic=256";
    open(&format!("{base}?{VIEW}{synthetic}"))?;
    let full = super::wait_for("the page's view", Duration::from_secs(120), drawn)?;
    let address =
        super::address_once("the page's address", |q| q.len() > 1)?.replace(synthetic, "");
    open(page)?;
    let attributes = VIEW
        .split('&')
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            format!(r#"{k}="{v}""#)
        })
        .collect::<Vec<_>>()
        .join(" ");
    put(&format!(
        r#"<voxstrata-studio id="a" {attributes} zoom="2"></voxstrata-studio>"#
    ))?;
    let s = wait_on("a", "the element's view", Duration::from_secs(120), drawn)?;
    let changes = wait_until(|| events("a", "change"), |c| !c.is_empty())?;
    let query = changes[0]["query"].as_str().unwrap_or_default();
    if format!("?{query}") != address {
        return Err(format!(
            "the element's view {query} should be the page's {address}"
        ));
    }
    if s["time"] != full["time"] || theme(&s) != theme(&full) || theme(&s) != "light" {
        return Err(format!(
            "the element should show the page's view: {s} / {full}"
        ));
    }
    let said = "The element's zoom is not a setting Studio knows, so it is left out.";
    let errors = events("a", "error")?;
    let heard: Vec<&str> = errors
        .iter()
        .filter_map(|e| e["message"].as_str())
        .collect();
    if heard != [said] {
        return Err(format!(
            "the element should say once: {said}; it said {heard:?}"
        ));
    }
    if console_says("warn", said)? != 1 {
        return Err(format!("the console should say once: {said}"));
    }
    Ok(())
}

/// Wait up to a minute for `ok` of what `read` reads; that.
fn wait_until<T: std::fmt::Debug>(
    read: impl Fn() -> Result<T, String>,
    ok: impl Fn(&T) -> bool,
) -> Result<T, String> {
    let start = Instant::now();
    loop {
        let v = read()?;
        if ok(&v) {
            return Ok(v);
        }
        if start.elapsed() > Duration::from_secs(60) {
            return Err(format!("not within a minute: {v:?}"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// the_element_fires_change_with_the_query_and_document: an element's first `change` names its
/// view; a seek on its timeline fires one more, whose query holds the time and whose document
/// is the view (its panels' variables, its time); the page's address and history are as the
/// page loaded them, and no event holds a token. What the first picture took is printed.
fn fires_change(page: &str, out: &Path) -> Result<(), String> {
    open(page)?;
    put(r#"<voxstrata-studio id="a"></voxstrata-studio>"#)?;
    let start = Instant::now();
    let s = wait_on("a", "the element draws", Duration::from_secs(120), drawn)?;
    println!(
        "     the element's first picture: {:.2} s from its tag ({} bricks)",
        start.elapsed().as_secs_f64(),
        s["uploads"]
    );
    let _ = axi(&["screenshot", &out.join("e2e-element.png").to_string_lossy()]);
    let first = wait_until(|| events("a", "change"), |c| !c.is_empty())?;
    if first.len() != 1 || first[0]["query"] != "" {
        return Err(format!(
            "the synthetic field's view is told once, its query empty: {first:?}"
        ));
    }
    let n = s["times"].as_u64().unwrap_or(0) as usize;
    seek_in("a", &s, n / 2, n)?;
    wait_on("a", "the seek", Duration::from_secs(60), |t| {
        t["time"].as_u64() == Some((n / 2) as u64) && t["settled"] == true
    })?;
    wait_until(|| events("a", "change"), |c| c.len() >= 2)?;
    std::thread::sleep(Duration::from_millis(600));
    let changes = events("a", "change")?.split_off(1);
    let [change] = changes.as_slice() else {
        return Err(format!("one change for one seek: {changes:?}"));
    };
    let query = change["query"].as_str().unwrap_or_default();
    let time = change["document"]["shared"]["time"].as_f64();
    if !query.starts_with("time=") || time.is_none() {
        return Err(format!("the change should hold the time sought: {change}"));
    }
    if change["document"]["panels"][0]["variable"]
        .as_str()
        .is_none()
    {
        return Err(format!(
            "the change's document should name its variable: {change}"
        ));
    }
    address_untouched()?;
    let all = eval("() => JSON.stringify(e2e.events)")?.to_string();
    if all.contains("token") {
        return Err(format!("an event holds a token: {all}"));
    }
    Ok(())
}

/// a_narrow_element_sizes_its_canvas_by_its_own_width: an element 400 px wide in a wider
/// window has a canvas of its width (and 16 by 10 of it high, at least 480 px), its pixels the
/// device's, its panels within it; nothing overflows the page. Made 900 px wide, the canvas
/// follows.
fn narrow(page: &str, out: &Path) -> Result<(), String> {
    open(page)?;
    put(
        r#"<div id="narrow" style="width: 400px"><voxstrata-studio id="a"></voxstrata-studio></div>"#,
    )?;
    let s = wait_on(
        "a",
        "the narrow element draws",
        Duration::from_secs(120),
        drawn,
    )?;
    let sized = |width: f64, s: &Value| -> Result<(), String> {
        let height = (width * 10.0 / 16.0).max(480.0);
        let b = boxes("a")?;
        let f = |v: &Value, i: usize| v.as_array().and_then(|a| a.get(i)).and_then(Value::as_f64);
        let (cw, ch) = (f(&b["canvas"], 2), f(&b["canvas"], 3));
        let (pw, dpr) = (f(&b["pixels"], 0), b["dpr"].as_f64().unwrap_or(1.0));
        let window = b["window"].as_f64().unwrap_or(0.0);
        let ok = cw.is_some_and(|w| (w - width).abs() < 1.0)
            && ch.is_some_and(|h| (h - height).abs() < 1.5)
            && pw.is_some_and(|p| (p - (width * dpr).round()).abs() <= 1.0)
            && window > width
            && b["scroll"].as_f64().unwrap_or(0.0) <= window
            && b["canvas"] == b["host"];
        if !ok {
            return Err(format!(
                "the canvas should be {width} px wide, as the element: {b}"
            ));
        }
        for panel in s["places"]["panels"]
            .as_array()
            .cloned()
            .unwrap_or_default()
        {
            let [x0, y0, x1, y1] = rect(&panel).ok_or("no panel")?;
            if x0 < 0.0 || y0 < 0.0 || x1 > width + 0.5 || y1 > height + 0.5 {
                return Err(format!(
                    "a panel {panel} is outside the element {width} px wide"
                ));
            }
        }
        Ok(())
    };
    sized(400.0, &s)?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-element-narrow.png").to_string_lossy(),
    ]);
    eval("() => { document.getElementById('narrow').style.width = '900px'; return 1 }")?;
    let s = wait_on("a", "the wide element", Duration::from_secs(60), |s| {
        drawn(s)
            && s["places"]["panels"][0][2]
                .as_f64()
                .is_some_and(|x| x > 450.0)
    })?;
    sized(900.0, &s)?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-element-wide.png").to_string_lossy(),
    ]);
    Ok(())
}

/// the_element_follows_the_pages_color_scheme: an element in a page of a dark colour scheme is
/// dark, light in a light one, following the page as it changes; its `theme` attribute wins over
/// the page's, and taken away, the page's shows again. The scheme set on a block the element is
/// in, or by a stylesheet the page adds, is followed too.
fn follows_the_scheme(page: &str, out: &Path) -> Result<(), String> {
    open(page)?;
    eval("() => { document.documentElement.classList.add('dark'); return 1 }")?;
    put(r#"<div id="box"><voxstrata-studio id="a"></voxstrata-studio></div>"#)?;
    let themed = |want: &str, what: &str| {
        wait_on("a", what, Duration::from_secs(60), |s| {
            drawn(s) && theme(s) == want
        })
    };
    themed("dark", "the element in a dark page is dark")?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-element-dark.png").to_string_lossy(),
    ]);
    eval("() => { document.documentElement.classList.remove('dark'); return 1 }")?;
    themed("light", "the element follows the page to light")?;
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-element-light.png").to_string_lossy(),
    ]);
    eval("() => { document.getElementById('a').setAttribute('theme', 'dark'); return 1 }")?;
    themed("dark", "the element's theme wins over the page's")?;
    eval("() => { document.getElementById('a').removeAttribute('theme'); return 1 }")?;
    themed("light", "the page's scheme shows again")?;
    eval("() => { document.getElementById('box').style.colorScheme = 'dark'; return 1 }")?;
    themed("dark", "the scheme of the block the element is in")?;
    eval("() => { document.getElementById('box').style.colorScheme = ''; return 1 }")?;
    themed("light", "the block's scheme taken away")?;
    eval(
        "() => { const sheet = document.createElement('style'); sheet.id = 'sheet'; sheet.textContent = '#box { color-scheme: dark }'; document.head.append(sheet); return 1 }",
    )?;
    themed("dark", "the scheme of a stylesheet the page added")?;
    eval("() => { document.getElementById('sheet').remove(); return 1 }")?;
    themed("light", "the stylesheet taken away")?;
    Ok(())
}

/// two_elements_of_different_stores_draw_and_one_failing_leaves_the_others: the cube's geometry
/// and the synthetic field, side by side, each draws its own store in its own render worker; a
/// third, of a store that is not there, says why in its status and its `error` event, and the
/// two draw on.
fn two_elements(base: &str, page: &str, out: &Path) -> Result<(), String> {
    open(page)?;
    put(&format!(
        r#"<div class="pair"><voxstrata-studio id="a" store="{base}geometry-cube-quad.zarr"></voxstrata-studio><voxstrata-studio id="b"></voxstrata-studio></div><voxstrata-studio id="c" store="{base}nothing-here.zarr" style="height: 120px"></voxstrata-studio>"#
    ))?;
    let a = wait_on("a", "the cube's geometry", Duration::from_secs(120), |s| {
        s["geometry"].is_string()
            && s["settled"] == true
            && s["geometry_drawn"][0]["points"].as_u64().unwrap_or(0) > 0
    })?;
    let b = wait_on("b", "the synthetic field", Duration::from_secs(120), drawn)?;
    if a["store"] == b["store"] || a["worker"] != true || b["worker"] != true {
        return Err(format!(
            "each should draw its own store in its worker: {a} / {b}"
        ));
    }
    let said = wait_until(|| events("c", "error"), |e| !e.is_empty())?;
    let message = said[0]["message"].as_str().unwrap_or_default();
    let status =
        eval("() => document.getElementById('c').shadowRoot.querySelector('.status').textContent")?;
    if !message.starts_with("The store could not be opened: ") || status != message {
        return Err(format!(
            "the store not there should be said in the status and the event: {message} / {status}"
        ));
    }
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-element-two.png").to_string_lossy(),
    ]);
    // the two draw on
    seek_in("b", &b, 3, b["times"].as_u64().unwrap_or(0) as usize)?;
    wait_on(
        "b",
        "the synthetic field seeks",
        Duration::from_secs(60),
        |s| s["time"] == 3 && s["settled"] == true,
    )?;
    wait_on("a", "the cube draws on", Duration::from_secs(10), |s| {
        s["settled"] == true
    })?;
    Ok(())
}

/// The workers the page started since `from` (an index of `e2e.workers`): how many, and how
/// many of them were terminated.
fn workers_since(from: u64) -> Result<(u64, u64), String> {
    let w = eval(&format!(
        "() => JSON.stringify([e2e.workers.length - {from}, e2e.workers.slice({from}).filter(w => w.terminated).length])"
    ))?;
    Ok((w[0].as_u64().unwrap_or(0), w[1].as_u64().unwrap_or(0)))
}

/// an_element_taken_out_lets_its_workers_and_device_go_and_put_back_shows_its_view: an element
/// taken out of its page terminates every worker it started and destroys its device; put back,
/// it starts anew and shows the view it showed (the time sought), its address untouched. Moved
/// within the page, it runs on.
fn taken_out(page: &str) -> Result<(), String> {
    open(page)?;
    put(r#"<div id="here"></div><div id="there"></div>"#)?;
    eval(
        "() => { document.getElementById('here').innerHTML = '<voxstrata-studio id=\"a\"></voxstrata-studio>'; return 1 }",
    )?;
    let s = wait_on("a", "the element draws", Duration::from_secs(120), drawn)?;
    let n = s["times"].as_u64().unwrap_or(0) as usize;
    seek_in("a", &s, 5, n)?;
    wait_on("a", "the seek", Duration::from_secs(60), |t| {
        t["time"] == 5 && t["settled"] == true
    })?;
    // the change told (the view kept as it goes)
    wait_until(
        || events("a", "change"),
        |c| {
            c.iter()
                .any(|e| e["query"].as_str().is_some_and(|q| q.contains("time=")))
        },
    )?;
    let (started, _) = workers_since(0)?;
    // its render worker (whose decode workers are its own)
    if started < 1 {
        return Err(format!(
            "the element should have started its workers: {started}"
        ));
    }
    // moved: it runs on, nothing let go
    eval(
        "() => { document.getElementById('there').append(document.getElementById('a')); return 1 }",
    )?;
    std::thread::sleep(Duration::from_millis(500));
    let (_, gone) = workers_since(0)?;
    if gone != 0 || stats_of("a")?["time"] != 5 {
        return Err(format!(
            "moved, the element should run on: {gone} workers terminated"
        ));
    }
    let destroyed = eval("() => e2e.destroyed")?.as_u64().unwrap_or(0);
    eval("() => { window.taken = document.getElementById('a'); window.taken.remove(); return 1 }")?;
    let (made, gone) = wait_until(|| workers_since(0), |(made, gone)| made == gone)?;
    let now = eval("() => e2e.destroyed")?.as_u64().unwrap_or(0);
    if now <= destroyed {
        return Err(format!(
            "taken out, its device should be destroyed ({destroyed} -> {now})"
        ));
    }
    if made != started {
        return Err(format!(
            "taken out, it started workers: {started} -> {made} ({gone} gone)"
        ));
    }
    // put back: anew, at the time it showed
    eval("() => { document.getElementById('here').append(window.taken); return 1 }")?;
    let back = wait_on(
        "a",
        "put back, it draws again",
        Duration::from_secs(120),
        |s| drawn(s) && s["time"] == 5,
    )?;
    let (again, _) = workers_since(made)?;
    if again < 1 || back["worker"] != true {
        return Err(format!(
            "put back, it should start its workers again: {again}, {back}"
        ));
    }
    address_untouched()?;
    Ok(())
}

/// an_element_in_a_page_left_for_the_back_forward_cache_draws_again_on_return: the page of an
/// element goes into the back/forward cache as it is left, its element's workers terminated;
/// back to it (shown from the cache as it was, not loaded again), the element draws again.
fn back_forward(base: &str, page: &str) -> Result<(), String> {
    open(page)?;
    put(r#"<voxstrata-studio id="a"></voxstrata-studio>"#)?;
    wait_on("a", "the element draws", Duration::from_secs(120), drawn)?;
    let (started, _) = workers_since(0)?;
    super::mark_the_page()?;
    open(&format!("{base}?theme=light&synthetic=64"))?;
    super::wait_for(
        "the next page draws",
        Duration::from_secs(60),
        super::settled,
    )?;
    axi(&["back"])?;
    let start = Instant::now();
    loop {
        let back = eval(&format!(
            "() => {{ try {{ return JSON.stringify({{ path: location.pathname, as_it_was: window.left_as_it_was === true, hidden: sessionStorage.getItem('e2e_hidden'), shown: sessionStorage.getItem('e2e_shown'), workers: e2e.workers.length, gone: e2e.workers.slice(0, {started}).filter(w => w.terminated).length, stats: JSON.parse(document.getElementById('a').stats()) }}) }} catch (e) {{ return 'null' }} }}"
        ))?;
        if back["path"] == "/element-test.html"
            && drawn(&back["stats"])
            && back["workers"].as_u64().unwrap_or(0) > started
        {
            if back["hidden"] != "true" || back["shown"] != "true" || back["as_it_was"] != true {
                return Err(format!(
                    "the page should have been shown from the back/forward cache as it was: {back}"
                ));
            }
            if back["gone"].as_u64() != Some(started) {
                return Err(format!(
                    "its element's workers should have been terminated: {back}"
                ));
            }
            return Ok(());
        }
        if start.elapsed() > Duration::from_secs(120) {
            return Err(format!("the element did not draw again: {back}"));
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// a_locked_store_is_read_with_the_token_property_which_is_never_shown: an element of a store
/// under the host's `/locked/` draws with its `token` property set; Copy link copies its view's
/// link; the token is in no attribute, no event, no link copied and no console line. A token
/// given as an attribute is said and left out.
fn token(base: &str, page: &str, out: &Path) -> Result<(), String> {
    // another host, which takes any header and tells what it was asked
    let slide = super::token::slide_elsewhere(out)?;
    let other = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    open(page)?;
    let secret = voxstrata_devhost::LOCKED_TOKEN;
    eval(&format!(
        "() => {{ const e = document.createElement('voxstrata-studio'); e.id = 'a'; e.setAttribute('store', '{base}locked/geometry-cube-quad.zarr'); e.token = '{secret}'; document.getElementById('column').append(e); return 1 }}"
    ))?;
    let s = wait_on(
        "a",
        "the locked geometry",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    // Copy link: the view's link, opening Studio's page beside element.js, without the token
    let [x0, y0, x1, y1] = rect(&s["places"]["copy_link"]).ok_or("no Copy link")?;
    click_in("a", 0.5 * (x0 + x1), 0.5 * (y0 + y1))?;
    let copied = wait_until(
        || eval("() => JSON.stringify(e2e.copied)"),
        |c| c.as_array().is_some_and(|c| !c.is_empty()),
    )?;
    let link = copied[0].as_str().unwrap_or_default();
    if !link.starts_with(&format!("{base}?")) || !link.contains("store=") {
        return Err(format!("Copy link should copy the view's link: {link}"));
    }
    never_shown(secret)?;
    // the token is that of the element's store: a slide the element names on another host is
    // read without it
    eval(&format!(
        "() => {{ const e = document.createElement('voxstrata-studio'); e.id = 'c'; e.setAttribute('store', '{base}locked/geometry-slide-field.zarr'); e.setAttribute('slide', 'http://127.0.0.1:{}/open/{slide}'); e.token = '{secret}'; document.getElementById('column').append(e); return 1 }}",
        other.port
    ))?;
    wait_on("c", "the locked store", Duration::from_secs(120), |s| {
        s["geometry"].is_string() && s["settled"] == true
    })?;
    super::token::never_given_a_token(&other, slide, "an element's slide on another host")?;
    wait_on(
        "c",
        "the slide of the other host",
        Duration::from_secs(120),
        |s| s["slide"].is_object() && s["settled"] == true,
    )?;
    put(
        r#"<voxstrata-studio id="b" token="seen-by-all" style="height: 120px"></voxstrata-studio>"#,
    )?;
    let said = "The element holds a token in an attribute, where anyone who reads the page sees it, so it is left out. Set the element's token property instead.";
    let heard = wait_until(|| events_of("b"), |e| !e.is_empty())?;
    if heard[0]["message"] != said {
        return Err(format!("the token attribute should be said: {heard:?}"));
    }
    if console_says("warn", "seen-by-all")? != 0 {
        return Err("the console holds the token of the attribute".into());
    }
    Ok(())
}

fn events_of(id: &str) -> Result<Vec<Value>, String> {
    events(id, "error")
}

/// an_element_without_webgpu_says_what_it_needs: in a browser without WebGPU, the element says
/// in its status and its `error` event that it needs WebGPU, and which browsers have it.
fn no_webgpu(base: &str) -> Result<(), String> {
    open(&format!("{base}element-no-webgpu.html"))?;
    let said = "WebGPU is not available (no navigator.gpu). Voxstrata Studio needs a recent \
                Chrome, Edge or Safari (version 26 or later), or Firefox on Windows or macOS.";
    let heard = wait_until(
        || eval("() => JSON.stringify(e2e.events)"),
        |e| e.as_array().is_some_and(|a| !a.is_empty()),
    )?;
    let status =
        eval("() => document.getElementById('a').shadowRoot.querySelector('.status').textContent")?;
    if heard[0]["detail"]["message"] != said || status != said {
        return Err(format!(
            "the element should say: {said}; {heard} / {status}"
        ));
    }
    Ok(())
}

/// The id of the page's element that has the focus (the element's, where it is in it).
fn focused() -> Result<Value, String> {
    eval("() => document.activeElement ? document.activeElement.id : null")
}

/// The geometry of the cube (or another) drawn by the element `id`.
fn geometry_drawn(s: &Value) -> bool {
    s["geometry"].is_string()
        && s["settled"] == true
        && s["geometry_drawn"][0]["points"].as_u64().unwrap_or(0) > 0
}

/// the_pages_own_attributes_leave_the_view_the_reader_set: the reader seeks an element's
/// timeline; the page then sets its own attributes on it (a class, a style, `data-*`,
/// `aria-*`, a tabindex, a title, a slot) and hides and shows it: the view stays the reader's
/// (its time), and nothing is told again (no `change`, no note said twice). A change of one of
/// Studio's attributes (`time`) is shown.
fn the_pages_own_attributes(page: &str) -> Result<(), String> {
    open(page)?;
    put(r#"<voxstrata-studio id="a" zoom="2"></voxstrata-studio>"#)?;
    let s = wait_on("a", "the element draws", Duration::from_secs(120), drawn)?;
    let n = s["times"].as_u64().unwrap_or(0) as usize;
    seek_in("a", &s, 5, n)?;
    wait_on("a", "the seek", Duration::from_secs(60), |t| {
        t["time"] == 5 && t["settled"] == true
    })?;
    wait_until(
        || events("a", "change"),
        |c| {
            c.iter()
                .any(|e| e["query"].as_str().is_some_and(|q| q.contains("time=")))
        },
    )?;
    std::thread::sleep(Duration::from_millis(600));
    let told = (events("a", "change")?.len(), events("a", "error")?.len());
    eval(
        "() => { const e = document.getElementById('a'); e.className = 'figure wide'; e.style.border = '1px solid #ccc'; e.dataset.chapter = '3'; e.setAttribute('aria-label', 'The synthetic field'); e.tabIndex = -1; e.title = 'A figure'; e.setAttribute('slot', 'figure'); return 1 }",
    )?;
    std::thread::sleep(Duration::from_millis(800));
    eval("() => { document.getElementById('a').hidden = true; return 1 }")?;
    std::thread::sleep(Duration::from_millis(800));
    eval("() => { document.getElementById('a').hidden = false; return 1 }")?;
    let s = wait_on("a", "shown again", Duration::from_secs(60), drawn)?;
    std::thread::sleep(Duration::from_millis(800));
    let now = (events("a", "change")?.len(), events("a", "error")?.len());
    if s["time"] != 5 || now != told {
        return Err(format!(
            "the page's own attributes should leave the reader's view: time {} (5), (changes, errors) {told:?} -> {now:?}",
            s["time"]
        ));
    }
    let said = "The element's zoom is not a setting Studio knows, so it is left out.";
    if console_says("warn", said)? != 1 {
        return Err(format!("the console should say once: {said}"));
    }
    // Studio's own: shown in place
    eval("() => { document.getElementById('a').setAttribute('time', '2'); return 1 }")?;
    wait_on(
        "a",
        "the time of the attribute",
        Duration::from_secs(60),
        |t| t["time"] == 2 && t["settled"] == true,
    )?;
    Ok(())
}

/// an_element_fitted_to_its_content_is_640_px_wide_and_no_wider_than_its_container: an
/// element in a centred flex row and in an inline block (layouts that fit a box to its
/// content) is 640 px wide; in a flex row narrower than that, it is as wide as the row; each
/// draws. On a phone (3 device pixels a CSS pixel) the fitted element fits the window, and two
/// elements started together each have the device's pixels.
fn fitted(page: &str, out: &Path) -> Result<(), String> {
    open(page)?;
    put(
        r#"<div style="display: flex; justify-content: center"><voxstrata-studio id="a"></voxstrata-studio></div><span style="display: inline-block"><voxstrata-studio id="b"></voxstrata-studio></span><div style="display: flex; width: 400px"><voxstrata-studio id="c"></voxstrata-studio></div>"#,
    )?;
    for (id, width) in [("a", 640.0), ("b", 640.0), ("c", 400.0)] {
        wait_on(id, "the element draws", Duration::from_secs(120), drawn)?;
        let b = boxes(id)?;
        let w = b["host"][2].as_f64().unwrap_or(0.0);
        if (w - width).abs() > 1.0 || b["canvas"] != b["host"] {
            return Err(format!(
                "the element {id} should be {width} px wide, its canvas as the element: {b}"
            ));
        }
    }
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-element-fitted.png").to_string_lossy(),
    ]);
    // a phone (of 3 device pixels a CSS pixel): the element fitted in an inline block fits the
    // window, no page scrolls sideways, its canvas has the device's pixels
    axi(&["emulate", "--viewport", "360x780x3,mobile,touch"])?;
    let phone = (|| {
        open(page)?;
        put(
            r#"<span style="display: inline-block"><voxstrata-studio id="d"></voxstrata-studio></span>"#,
        )?;
        wait_on(
            "d",
            "on a phone, the element draws",
            Duration::from_secs(120),
            drawn,
        )?;
        let b = boxes("d")?;
        let fits = eval(
            "() => { const d = document.documentElement; \
             return [innerWidth, d.scrollWidth, d.clientWidth] }",
        )?;
        let (window, page_width) = (
            fits[0].as_f64().unwrap_or(0.0),
            fits[1].as_f64().unwrap_or(f64::MAX),
        );
        let w = b["host"][2].as_f64().unwrap_or(0.0);
        if window != 360.0
            || page_width > window
            || w < 200.0
            || w > window - 16.0
            || b["canvas"] != b["host"]
        {
            return Err(format!(
                "on a phone the fitted element should fit the window, the page never wider: \
                 window, page, client {fits}; {b}"
            ));
        }
        device_pixels(&b, "on a phone, the fitted element")?;
        let _ = axi(&[
            "screenshot",
            &out.join("e2e-element-fitted-phone.png").to_string_lossy(),
        ]);
        frame_times_on_a_phone("d", out)?;
        // two elements starting together: each waits for the one check of the device pixels,
        // however long it takes
        open(page)?;
        eval("() => { e2e.lateProbe = 400; return 1 }")?;
        put(
            r#"<voxstrata-studio id="p1"></voxstrata-studio><voxstrata-studio id="p2"></voxstrata-studio>"#,
        )?;
        for id in ["p1", "p2"] {
            wait_on(
                id,
                "on a phone, two elements started together draw",
                Duration::from_secs(120),
                drawn,
            )?;
            device_pixels(
                &boxes(id)?,
                &format!("on a phone, the element {id} started with another"),
            )?;
        }
        // (each in a wasm instance of its own: the box they share is the page's)
        let probes = eval("() => e2e.probes")?;
        if probes != 1 {
            return Err(format!(
                "two elements started together should wait for one check of the device \
                 pixels: {probes} probes"
            ));
        }
        Ok(())
    })();
    let back = axi(&["emulate", "--viewport", "1280x900x1"]);
    phone?;
    back?;
    Ok(())
}

/// the_frame_time_chart_keeps_its_axis_in_a_fitted_element_on_a_phone: the element `id` (on a
/// phone, fitted) shows its Performance tab when it is clicked: the Frame time plot within its
/// pane, its axis labelled (two values at least) in the room left of the plot.
fn frame_times_on_a_phone(id: &str, out: &Path) -> Result<(), String> {
    let s = stats_of(id)?;
    let tab = rect(&s["places"]["tabs"]["Performance"]).ok_or_else(|| {
        format!(
            "on a phone, the element shows a Performance tab: {}",
            s["places"]
        )
    })?;
    click_in(id, 0.5 * (tab[0] + tab[2]), 0.5 * (tab[1] + tab[3]))?;
    let s = wait_on(
        id,
        "on a phone, the Performance tab shows its Frame time plot",
        Duration::from_secs(30),
        |s| s["frame_times"].is_object(),
    )?;
    let f = &s["frame_times"];
    let (pane, frame) = (rect(&f["pane"]), rect(&f["frame"]));
    let labels = f["labels"].as_array().map_or(0, Vec::len);
    let fits = match (pane, frame) {
        (Some(p), Some(r)) => {
            r[0] >= p[0] + 20.0
                && r[2] <= p[2] + 0.5
                && r[1] >= p[1] - 0.5
                && r[3] <= p[3] + 0.5
                && r[2] - r[0] >= 120.0
                && r[3] - r[1] >= 40.0
        }
        _ => false,
    };
    let _ = axi(&[
        "screenshot",
        &out.join("e2e-element-performance-phone.png")
            .to_string_lossy(),
    ]);
    if !fits || labels < 2 {
        return Err(format!(
            "on a phone, the Frame time plot should fit its pane, its axis labelled to its \
             left: {f}"
        ));
    }
    Ok(())
}

/// a_hidden_element_draws_nothing_until_it_is_shown: an element in a closed `<details>` and
/// one in a block of `display: none` start (their windows run: no panic, no device error) and
/// run no frames while hidden; shown, each draws, its canvas as the element.
fn hidden(page: &str) -> Result<(), String> {
    open(page)?;
    put(
        r#"<details id="more"><summary>The synthetic field</summary><voxstrata-studio id="a"></voxstrata-studio></details><div id="away" style="display: none"><voxstrata-studio id="b"></voxstrata-studio></div>"#,
    )?;
    // both windows run (their stats are there): hidden, they started
    for id in ["a", "b"] {
        wait_on(
            id,
            "the hidden element starts",
            Duration::from_secs(120),
            |s| s.is_object(),
        )?;
    }
    std::thread::sleep(Duration::from_secs(2));
    // the frames the two windows ran
    let frames = || -> Result<u64, String> {
        let mut n = 0;
        for id in ["a", "b"] {
            let s = stats_of(id)?;
            n += s["frames"]
                .as_u64()
                .ok_or_else(|| format!("the hidden element {id} should run: {s}"))?;
        }
        Ok(n)
    };
    let before = frames()?;
    std::thread::sleep(Duration::from_secs(2));
    let ran = frames()? - before;
    // (two windows at 60 a second would run some 240)
    if ran > 6 {
        return Err(format!(
            "hidden elements should run no frames: {ran} in 2 s"
        ));
    }
    for id in ["a", "b"] {
        let s = stats_of(id)?;
        if !s["gpu_errors"].as_array().is_some_and(|e| e.is_empty()) {
            return Err(format!("the hidden element {id}: {s}"));
        }
    }
    eval("() => { document.getElementById('more').open = true; return 1 }")?;
    eval("() => { document.getElementById('away').style.display = 'block'; return 1 }")?;
    for id in ["a", "b"] {
        let s = wait_on(
            id,
            "shown, the element draws",
            Duration::from_secs(120),
            drawn,
        )?;
        let b = boxes(id)?;
        if b["canvas"] != b["host"]
            || b["host"][2].as_f64().unwrap_or(0.0) < 100.0
            || s["gpu_errors"].as_array().is_some_and(|e| !e.is_empty())
        {
            return Err(format!(
                "shown, the element {id} should draw as wide as it is: {b} {s}"
            ));
        }
    }
    Ok(())
}

/// the_element_follows_the_systems_color_scheme_unless_its_theme_names_one: in a page that
/// offers both schemes (`color-scheme: light dark`) an element shows the system's, following
/// it as it changes; its `theme` attribute wins over it.
fn follows_the_system(page: &str) -> Result<(), String> {
    let result = (|| {
        open(page)?;
        eval("() => { document.documentElement.style.colorScheme = 'light dark'; return 1 }")?;
        axi(&["emulate", "--color-scheme", "dark"])?;
        put(r#"<voxstrata-studio id="a"></voxstrata-studio>"#)?;
        let themed = |want: &str, what: &str| {
            wait_on("a", what, Duration::from_secs(60), |s| {
                drawn(s) && theme(s) == want
            })
        };
        themed("dark", "the element in a dark system is dark")?;
        axi(&["emulate", "--color-scheme", "light"])?;
        themed("light", "the element follows the system to light")?;
        eval("() => { document.getElementById('a').setAttribute('theme', 'dark'); return 1 }")?;
        themed("dark", "the element's theme wins over the system's")?;
        eval("() => { document.getElementById('a').removeAttribute('theme'); return 1 }")?;
        themed("light", "the system's scheme shows again")?;
        Ok(())
    })();
    let _ = axi(&["emulate", "--color-scheme", "auto"]);
    result
}

/// an_element_that_could_not_start_starts_once_its_attributes_are_corrected: an element of a
/// store that is not there says so; its `store` set to one that is, it draws that store.
fn corrected(base: &str, page: &str) -> Result<(), String> {
    open(page)?;
    put(&format!(
        r#"<voxstrata-studio id="a" store="{base}nothing-here.zarr"></voxstrata-studio>"#
    ))?;
    wait_until(|| events("a", "error"), |e| !e.is_empty())?;
    eval(&format!(
        "() => {{ document.getElementById('a').setAttribute('store', '{base}geometry-cube-quad.zarr'); return 1 }}"
    ))?;
    wait_on(
        "a",
        "the store corrected draws",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    let status =
        eval("() => document.getElementById('a').shadowRoot.querySelector('.status').textContent")?;
    if status != "" {
        return Err(format!("the status should say nothing now: {status}"));
    }
    Ok(())
}

/// a_failure_that_happens_again_is_told_again: an element whose store is not there says so;
/// started anew (its token set), it fails again, and says so again, in an event and in the
/// console.
fn told_again(base: &str, page: &str) -> Result<(), String> {
    open(page)?;
    put(&format!(
        r#"<voxstrata-studio id="a" store="{base}nothing-here.zarr" style="height: 200px"></voxstrata-studio>"#
    ))?;
    let first = wait_until(|| events("a", "error"), |e| !e.is_empty())?;
    eval("() => { document.getElementById('a').token = 'another'; return 1 }")?;
    let all = wait_until(|| events("a", "error"), |e| e.len() >= 2)?;
    if all[1]["message"] != first[0]["message"] {
        return Err(format!("the same failure should be told again: {all:?}"));
    }
    let message = first[0]["message"].as_str().unwrap_or_default();
    if console_says("error", message)? != 2 {
        return Err(format!("the console should say twice: {message}"));
    }
    Ok(())
}

/// an_instance_used_again_shows_only_the_next_elements_store: an element of the slide's
/// geometry, drawn on the page's thread (`render=main`: the page's decode workers read its
/// raster), is taken out; the next element, in the same wasm instance, shows the cube's
/// geometry alone (no raster, no lines, nothing failed), and the one after the synthetic field
/// in a render worker.
fn used_again(base: &str, page: &str) -> Result<(), String> {
    open(page)?;
    put(&format!(
        r#"<voxstrata-studio id="a" store="{base}geometry-slide-field.zarr" render="main"></voxstrata-studio>"#
    ))?;
    // its raster's bricks read by the page's decode workers, its chains drawn as lines
    wait_on("a", "the slide's geometry", Duration::from_secs(120), |s| {
        s["geometry"].is_string()
            && s["settled"] == true
            && s["uploads"].as_u64().unwrap_or(0) > 0
            && s["geometry_drawn"][0]["lines"].as_u64().unwrap_or(0) > 0
    })?;
    eval("() => { document.getElementById('a').remove(); return 1 }")?;
    std::thread::sleep(Duration::from_secs(1));
    put(&format!(
        r#"<voxstrata-studio id="b" store="{base}geometry-cube-quad.zarr" render="main"></voxstrata-studio>"#
    ))?;
    let b = wait_on(
        "b",
        "the cube's geometry",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    if b["geometry_drawn"][0]["lines"].as_u64().unwrap_or(0) != 0
        || b["uploads"].as_u64().unwrap_or(0) != 0
        || b["failed"] != 0
        || !b["geometry"].as_str().is_some_and(|g| g.contains("cube"))
    {
        return Err(format!("the next element should show the cube alone: {b}"));
    }
    eval("() => { document.getElementById('b').remove(); return 1 }")?;
    std::thread::sleep(Duration::from_secs(1));
    put(r#"<voxstrata-studio id="c"></voxstrata-studio>"#)?;
    let c = wait_on("c", "the synthetic field", Duration::from_secs(120), drawn)?;
    if !c["geometry"].is_null() || !c["slide"].is_null() || c["failed"] != 0 || c["worker"] != true
    {
        return Err(format!(
            "the one after should show the synthetic field alone, in its worker: {c}"
        ));
    }
    let made = eval(
        "() => performance.getEntriesByType('resource').filter(e => e.name.includes('voxstrata_studio_web.js?instance=')).length",
    )?;
    if made != 1 {
        return Err(format!("the three should have used one instance: {made}"));
    }
    Ok(())
}

/// a_token_set_on_the_element_stays_with_the_server_it_was_set_for: the token a page sets on an
/// element is that of the server its attributes name as it is set, for as long as the page sets
/// no other. The page then names a store on another host and leaves the token alone: that host
/// is read without it. And the reader types a store of another host into an element whose
/// token is its server's, and the element is taken out of the page and put back (as a page
/// left and come back to): that host is read without it, again.
fn token_stays(base: &str, page: &str, out: &Path) -> Result<(), String> {
    let other = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let elsewhere = format!(
        "http://127.0.0.1:{}/open/geometry-cube-quad.zarr",
        other.port
    );
    let secret = voxstrata_devhost::LOCKED_TOKEN;
    let opened = |s: &Value| s["geometry"].is_string() && s["settled"] == true;

    // the page changes the store and leaves the token
    open(page)?;
    eval(&format!(
        "() => {{ const e = document.createElement('voxstrata-studio'); e.id = 'a'; e.setAttribute('store', '{base}locked/geometry-cube-quad.zarr'); e.token = '{secret}'; document.getElementById('column').append(e); return 1 }}"
    ))?;
    wait_on(
        "a",
        "the locked geometry",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    super::token::forget(&other);
    eval(&format!(
        "() => {{ document.getElementById('a').setAttribute('store', '{elsewhere}'); return 1 }}"
    ))?;
    super::token::never_given_a_token(
        &other,
        "geometry-cube-quad.zarr",
        "a store on another host, set on an element which holds its first store's token",
    )?;
    wait_on(
        "a",
        "the store of the other host",
        Duration::from_secs(120),
        opened,
    )
    .map_err(|why| format!("it should open, without the token: {why}"))?;
    // (the token is still the first server's: its store opens again)
    eval(&format!(
        "() => {{ document.getElementById('a').setAttribute('store', '{base}locked/geometry-cube-quad.zarr'); return 1 }}"
    ))?;
    // (a locked store read without its token is not drawn: its server asks for the token)
    std::thread::sleep(Duration::from_secs(2));
    wait_on(
        "a",
        "the locked geometry, again",
        Duration::from_secs(120),
        geometry_drawn,
    )?;

    // the reader types a store of another host, and the element is put into the page again
    open(page)?;
    eval(&format!(
        "() => {{ const e = document.createElement('voxstrata-studio'); e.id = 'a'; e.setAttribute('server', '{base}'); e.token = '{secret}'; document.getElementById('column').append(e); return 1 }}"
    ))?;
    let s = wait_on("a", "the form shows", Duration::from_secs(60), |s| {
        s["address_field"].is_array() && s["settled"] == true
    })?;
    let [x0, y0, x1, y1] = rect(&s["address_field"]).ok_or("no field")?;
    click_in("a", 0.5 * (x0 + x1), 0.5 * (y0 + y1))?;
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    axi(&["type", &elsewhere])?;
    axi(&["press", "Enter"])?;
    super::token::never_given_a_token(
        &other,
        "geometry-cube-quad.zarr",
        "a store typed into an element",
    )?;
    wait_on("a", "the store typed", Duration::from_secs(120), opened)?;
    super::token::forget(&other);
    eval(
        "() => { window.e2e.out = document.getElementById('a'); window.e2e.out.remove(); return 1 }",
    )?;
    std::thread::sleep(Duration::from_secs(1));
    eval("() => { document.getElementById('column').append(window.e2e.out); return 1 }")?;
    super::token::never_given_a_token(
        &other,
        "geometry-cube-quad.zarr",
        "the store typed, its element taken out of the page and put back",
    )?;
    wait_on(
        "a",
        "the store typed, again",
        Duration::from_secs(120),
        opened,
    )?;
    never_shown(secret)
}

/// a_token_set_before_its_server_is_bound_to_the_first_server_the_page_names: a token is bound
/// as the page sets it, or at the first change of the element's attributes which names a
/// server, and by the attributes of that moment alone. The page sets the token, then a store of
/// its own host, then a store of another host, all before Studio's code has loaded: the other
/// host is read without the token, and the first still opens with it, also once the element
/// was taken out of the page and put back. An address relative to the page names the page's own
/// host: set before the token or after it, a store of another host set later is read without
/// the token. And the same for an element of the page's markup whose token is set before
/// `element.js` defines it: with its store in the markup, and with its stores set once it is
/// defined.
fn token_binds_first(base: &str, page: &str, out: &Path) -> Result<(), String> {
    let other = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let elsewhere = format!(
        "http://127.0.0.1:{}/open/geometry-cube-quad.zarr",
        other.port
    );
    let locked = format!("{base}locked/geometry-cube-quad.zarr");
    let secret = voxstrata_devhost::LOCKED_TOKEN;
    let opened = |s: &Value| s["geometry"].is_string() && s["settled"] == true;
    // the other host is read without the token, and the page's own still opens with it
    let stays = |what: &str| -> Result<(), String> {
        super::token::never_given_a_token(&other, "geometry-cube-quad.zarr", what)?;
        wait_on(
            "a",
            "the store of the other host",
            Duration::from_secs(120),
            opened,
        )
        .map_err(|why| format!("{what}: it should open, without the token: {why}"))?;
        eval(&format!(
            "() => {{ document.getElementById('a').setAttribute('store', '{locked}'); return 1 }}"
        ))?;
        // (a locked store read without its token is not drawn: its server asks for the token)
        std::thread::sleep(Duration::from_secs(2));
        wait_on(
            "a",
            "the locked geometry",
            Duration::from_secs(120),
            geometry_drawn,
        )
        .map_err(|why| format!("{what}: the page's host should be read with the token: {why}"))?;
        Ok(())
    };
    let create = "const e = document.createElement('voxstrata-studio'); e.id = 'a';";
    let append = "document.getElementById('column').append(e);";

    // the token, then a store of the page's host, then one of another, before the code loaded
    open(page)?;
    eval(&format!(
        "() => {{ {create} e.token = '{secret}'; {append} e.setAttribute('store', '{locked}'); e.setAttribute('store', '{elsewhere}'); return 1 }}"
    ))?;
    stays("a store on another host, set after the first store a token set early was bound to")?;
    // (taken out and put back, the binding is kept)
    eval(
        "() => { window.e2e.out = document.getElementById('a'); window.e2e.out.remove(); return 1 }",
    )?;
    std::thread::sleep(Duration::from_secs(1));
    eval("() => { document.getElementById('column').append(window.e2e.out); return 1 }")?;
    std::thread::sleep(Duration::from_secs(2));
    wait_on(
        "a",
        "the locked geometry, its element put back",
        Duration::from_secs(120),
        geometry_drawn,
    )?;

    // a store relative to the page, then the token; later a store of another host
    open(page)?;
    eval(&format!(
        "() => {{ {create} e.setAttribute('store', '/locked/geometry-cube-quad.zarr'); e.token = '{secret}'; {append} return 1 }}"
    ))?;
    std::thread::sleep(Duration::from_secs(1));
    super::token::forget(&other);
    eval(&format!(
        "() => {{ document.getElementById('a').setAttribute('store', '{elsewhere}'); return 1 }}"
    ))?;
    stays("a store on another host, set on an element whose token was set with a relative store")?;

    // the token, then a store relative to the page, then a store of another host
    open(page)?;
    super::token::forget(&other);
    eval(&format!(
        "() => {{ {create} e.token = '{secret}'; {append} e.setAttribute('store', '/locked/geometry-cube-quad.zarr'); e.setAttribute('store', '{elsewhere}'); return 1 }}"
    ))?;
    stays("a store on another host, set after a relative store a token set early was bound to")?;
    never_shown(secret)?;

    // the page's markup: the token set before the element is defined, its store in the markup
    open(&format!("{base}element-early.html"))?;
    wait_on(
        "a",
        "the locked geometry, its token set early",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    super::token::forget(&other);
    eval(&format!(
        "() => {{ document.getElementById('a').setAttribute('store', '{elsewhere}'); return 1 }}"
    ))?;
    stays("a store on another host, set on an element of the markup whose token was set early")?;

    // the page's markup: the token set before the element is defined, its stores once it is
    std::fs::write(
        out.join("element-early-unbound.html"),
        EARLY_UNBOUND
            .replace("{first}", &locked)
            .replace("{second}", &elsewhere)
            .replace("{token}", secret),
    )
    .map_err(|e| e.to_string())?;
    super::token::forget(&other);
    open(&format!("{base}element-early-unbound.html"))?;
    stays("a store on another host, the second set on an element defined with its token")
}

/// a_token_set_early_on_an_element_of_the_markup_is_bound_by_the_rule_not_by_their_order: an
/// element of the page's markup has all its attributes as it is defined, and a token set
/// before that is bound by them as one moment: its `server`, else its `store`'s, else its
/// `geometry`'s, whatever their order in the markup. With a geometry of another host written
/// before the store, and with a store of another host written before the server, the other
/// host is read without the token, and the page's host with it.
fn token_of_markup(base: &str, server: &str, out: &Path) -> Result<(), String> {
    let other = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let elsewhere = format!(
        "http://127.0.0.1:{}/open/geometry-cube-quad.zarr",
        other.port
    );
    let secret = voxstrata_devhost::LOCKED_TOKEN;
    let page = |attributes: &str| -> Result<(), String> {
        std::fs::write(
            out.join("element-early-markup.html"),
            EARLY_MARKUP
                .replace("{attributes}", attributes)
                .replace("{token}", secret),
        )
        .map_err(|e| e.to_string())?;
        super::token::forget(&other);
        open(&format!("{base}element-early-markup.html")).map(|_| ())
    };

    // a geometry of another host, written before the store (a result with no geometry of its
    // own, which reads the one named)
    super::write_voxels(&out.join(VOXELS))?;
    page(&format!(r#"geometry="{elsewhere}" store="{base}{VOXELS}""#))?;
    super::token::never_given_a_token(
        &other,
        "geometry-cube-quad.zarr",
        "a geometry on another host, written before the store whose token was set early",
    )?;
    // (and before a locked store, which is read with the token)
    page(&format!(
        r#"geometry="{elsewhere}" store="{base}locked/{VOXELS}""#
    ))?;
    wait_on(
        "a",
        "the locked store, its geometry of another host written first",
        Duration::from_secs(120),
        |s| s["store"].is_string() && s["asks_token"] != true && s["settled"] == true,
    )
    .map_err(|why| format!("the store's host should be read with the token: {why}"))?;
    super::token::never_given_a_token(
        &other,
        "geometry-cube-quad.zarr",
        "a geometry on another host, written before the locked store whose token was set early",
    )?;

    // a store of another host, written before the server
    page(&format!(r#"store="{elsewhere}" server="{server}""#))?;
    super::token::never_given_a_token(
        &other,
        "geometry-cube-quad.zarr",
        "a store on another host, written before the server whose token was set early",
    )?;
    wait_on(
        "a",
        "the store of the other host",
        Duration::from_secs(120),
        |s| s["geometry"].is_string() && s["settled"] == true,
    )?;
    // (the token is the server's: its list shows without asking)
    eval("() => { document.getElementById('a').removeAttribute('store'); return 1 }")?;
    wait_on("a", "the server's list", Duration::from_secs(60), |s| {
        s["connected"] == true && s["server_stores"][0]["rect"].is_array() && s["settled"] == true
    })
    .map_err(|why| format!("the server should be read with the token: {why}"))?;
    Ok(())
}

/// a_token_set_again_is_bound_anew_also_where_it_is_the_same: a page moves its element from a
/// locked store of one host to a locked store of another which takes the same token, and sets
/// `token` again, to the value it has: the second host is read with it, and the first no
/// longer, when the page names its store again and sets no token.
fn token_set_again(page: &str, out: &Path) -> Result<(), String> {
    let first = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let second = voxstrata_devhost::serve(out.to_owned(), 0).map_err(|e| e.to_string())?;
    let locked = |host: &voxstrata_devhost::Served| {
        format!(
            "http://127.0.0.1:{}/locked/open/geometry-cube-quad.zarr",
            host.port
        )
    };
    let secret = voxstrata_devhost::LOCKED_TOKEN;
    open(page)?;
    eval(&format!(
        "() => {{ const e = document.createElement('voxstrata-studio'); e.id = 'a'; e.setAttribute('store', '{}'); e.token = '{secret}'; document.getElementById('column').append(e); return 1 }}",
        locked(&first)
    ))?;
    wait_on(
        "a",
        "the locked geometry of the first host",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    eval(&format!(
        "() => {{ const e = document.getElementById('a'); e.setAttribute('store', '{}'); e.token = '{secret}'; return 1 }}",
        locked(&second)
    ))?;
    std::thread::sleep(Duration::from_secs(2));
    wait_on(
        "a",
        "the locked geometry of the second host",
        Duration::from_secs(120),
        geometry_drawn,
    )
    .map_err(|why| format!("the token set again should be the second host's: {why}"))?;
    super::token::forget(&first);
    eval(&format!(
        "() => {{ document.getElementById('a').setAttribute('store', '{}'); return 1 }}",
        locked(&first)
    ))?;
    super::token::never_given_a_token(
        &first,
        "geometry-cube-quad.zarr",
        "the first host, once the token was set again for the second",
    )?;
    // (refused there, its store is not drawn)
    let s = wait_on(
        "a",
        "the first host refused",
        Duration::from_secs(60),
        |s| s["settled"] == true,
    )?;
    if geometry_drawn(&s) {
        return Err("the first host's locked store should not open without the token".into());
    }
    never_shown(secret)
}

/// a_token_set_before_the_element_is_defined_opens_its_store: a page's script sets the token
/// of its element before `element.js` defines it; defined, the element reads its locked store
/// with it, and its `token` is the element's property, not one of the page's.
fn token_set_early(base: &str) -> Result<(), String> {
    open(&format!("{base}element-early.html"))?;
    wait_on(
        "a",
        "the locked geometry, its token set early",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    let own = eval(
        "() => JSON.stringify([Object.hasOwn(document.getElementById('a'), 'token'), document.getElementById('a').token !== null])",
    )?;
    if own != serde_json::json!([false, true]) {
        return Err(format!(
            "the token should be the element's property: [own, held] {own}"
        ));
    }
    Ok(())
}

/// a_token_typed_in_the_element_is_kept_in_its_property_never_shown: an element of a server
/// under the host's `/locked/` asks for its token; the reader clicks the element and types it:
/// the server's list shows, the token is kept in the element's `token`, and it is in no
/// attribute, no event, no console line.
fn token_typed(page: &str, server: &str) -> Result<(), String> {
    open(page)?;
    let secret = voxstrata_devhost::LOCKED_TOKEN;
    put(&format!(
        r#"<voxstrata-studio id="a" server="{server}"></voxstrata-studio>"#
    ))?;
    wait_on(
        "a",
        "the server asks for its token",
        Duration::from_secs(60),
        |s| s["asks_token"] == true && s["settled"] == true,
    )?;
    let b = boxes("a")?;
    let (w, h) = (
        b["host"][2].as_f64().unwrap_or(0.0),
        b["host"][3].as_f64().unwrap_or(0.0),
    );
    click_in("a", w / 2.0, h / 2.0)?;
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    axi(&["type", secret])?;
    axi(&["press", "Enter"])?;
    wait_on("a", "the server's list", Duration::from_secs(60), |s| {
        s["connected"] == true && s["server_stores"][0]["rect"].is_array() && s["settled"] == true
    })?;
    let kept = eval(&format!(
        "() => document.getElementById('a').token === '{secret}'"
    ))?;
    if kept != true {
        return Err("the token typed should be kept in the element's token".into());
    }
    never_shown(secret)
}

/// The token `secret` is in no attribute (the page's markup), no event, no link copied and no
/// console line.
fn never_shown(secret: &str) -> Result<(), String> {
    let markup = eval("() => document.documentElement.outerHTML")?;
    let events = eval("() => JSON.stringify(e2e.events)")?.to_string();
    let copied = eval("() => JSON.stringify(e2e.copied)")?.to_string();
    let mut console = String::new();
    for kind in ["log", "warn", "error", "info", "debug"] {
        console.push_str(&axi(&["console", "--type", kind])?);
    }
    for (what, text) in [
        ("the page's markup", markup.to_string()),
        ("an event", events),
        ("a link copied", copied),
        ("the console", console),
    ] {
        if text.contains(secret) {
            return Err(format!("{what} holds the token"));
        }
    }
    Ok(())
}

/// the_pages_focus_stays_where_it_is_as_an_element_starts: the page's search field has the
/// focus as an element starts, and as it starts anew (another store): it keeps it. The reader
/// tabs into the element as it starts anew, or clicks it: the focus is in it, and stays there
/// as it starts anew.
fn focus(base: &str, page: &str) -> Result<(), String> {
    open(page)?;
    put(r#"<input id="search" aria-label="Search the docs">"#)?;
    eval("() => { document.getElementById('search').focus(); return 1 }")?;
    put(r#"<voxstrata-studio id="a"></voxstrata-studio>"#)?;
    wait_on("a", "the element draws", Duration::from_secs(120), drawn)?;
    std::thread::sleep(Duration::from_millis(500));
    if focused()? != "search" {
        return Err(format!(
            "the element took the page's focus as it started: {}",
            focused()?
        ));
    }
    eval(&format!(
        "() => {{ document.getElementById('a').setAttribute('store', '{base}geometry-cube-quad.zarr'); return 1 }}"
    ))?;
    wait_on(
        "a",
        "started anew",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    std::thread::sleep(Duration::from_millis(500));
    if focused()? != "search" {
        return Err(format!(
            "the element took the page's focus as it started anew: {}",
            focused()?
        ));
    }
    // the reader tabs into the element as it starts anew (another token; its adapter late, so
    // that the Tab comes while it starts): the focus is theirs, in the element
    eval("() => { document.getElementById('search').focus(); e2e.hold = 3000; return 1 }")?;
    let tab = (|| {
        eval("() => { document.getElementById('a').token = 'tabbed'; return 1 }")?;
        axi(&["press", "Tab"])?;
        // (still starting as the Tab came: its window not there yet)
        stats_of("a")
    })();
    eval("() => { e2e.hold = 0; return 1 }")?;
    if !tab?.is_null() {
        return Err("the Tab should come while the element starts".into());
    }
    if focused()? != "a" {
        return Err(format!(
            "tabbed into, the element should have the focus: {}",
            focused()?
        ));
    }
    wait_on(
        "a",
        "tabbed into, started anew",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    std::thread::sleep(Duration::from_millis(500));
    if focused()? != "a" {
        return Err(format!(
            "tabbed into as it starts anew, the element should keep the focus: {}",
            focused()?
        ));
    }
    // the reader clicks the element (its status bar)
    eval("() => { document.getElementById('search').focus(); return 1 }")?;
    let b = boxes("a")?;
    click_in("a", 40.0, b["host"][3].as_f64().unwrap_or(0.0) - 8.0)?;
    std::thread::sleep(Duration::from_millis(500));
    if focused()? != "a" {
        return Err(format!(
            "clicked, the element should have the focus: {}",
            focused()?
        ));
    }
    eval("() => { document.getElementById('a').token = 'any'; return 1 }")?;
    std::thread::sleep(Duration::from_millis(500));
    wait_on(
        "a",
        "started anew again",
        Duration::from_secs(120),
        geometry_drawn,
    )?;
    if focused()? != "a" {
        return Err(format!(
            "the reader's focus should stay in the element as it starts anew: {}",
            focused()?
        ));
    }
    Ok(())
}

/// How the hint of the element `a` looks: whether its colours are those the theme gives
/// (`--hint-text`, `--hint-back` and `--hint-line`, from voxstrata-ui's tokens), and the
/// contrast of its text over its background (laid over white and over black, the worse).
const HINT_LOOK: &str = r#"() => {
  const e = document.getElementById("a");
  const frame = e.shadowRoot.querySelector(".frame");
  const h = e.shadowRoot.querySelector(".hint");
  const probe = document.createElement("div");
  e.shadowRoot.append(probe);
  const as = (v, p) => { probe.style[p] = v; return getComputedStyle(probe)[p] };
  const css = getComputedStyle(h);
  const tokens = [["--hint-text", "color"], ["--hint-back", "backgroundColor"],
    ["--hint-line", "borderTopColor"]].every(([v, p]) =>
      frame.style.getPropertyValue(v) !== "" &&
      as(frame.style.getPropertyValue(v), p) === css[p]);
  probe.remove();
  const rgba = (c) => {
    const n = c.match(/[\d.]+/g).map(Number);
    return [n[0], n[1], n[2], n[3] ?? 1];
  };
  const lum = ([r, g, b]) => {
    const f = (v) => ((v /= 255) <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
    return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
  };
  const over = ([r, g, b, a], [R, G, B]) =>
    [r * a + R * (1 - a), g * a + G * (1 - a), b * a + B * (1 - a)];
  const text = rgba(css.color), back = rgba(css.backgroundColor);
  const contrast = Math.min(...[[255, 255, 255], [0, 0, 0]].map((under) => {
    const [a, b] = [lum(over(text, over(back, under))), lum(over(back, under))];
    return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05) }));
  return { tokens, contrast, opaque: back[3] === 1, color: css.color, background: css.backgroundColor };
}"#;

/// A wheel turned at `(x, y)` of the element `id`'s canvas, the pointer there first, Ctrl held
/// or not; whether its default (the page's scroll, or its zoom) was prevented.
fn wheel_at(id: &str, x: f64, y: f64, ctrl: bool) -> Result<bool, String> {
    let prevented = eval(&format!(
        "() => {{ const e = document.getElementById('{id}'); const r = e.shadowRoot.querySelector('canvas.studio').getBoundingClientRect();
           const x = r.left + {x}, y = r.top + {y};
           const t = e.shadowRoot.elementFromPoint(x, y) ?? e.shadowRoot.querySelector('canvas.studio');
           const at = {{ clientX: x, clientY: y, bubbles: true, composed: true, pointerId: 1, pointerType: 'mouse', isPrimary: true }};
           t.dispatchEvent(new PointerEvent('pointermove', at));
           t.dispatchEvent(new MouseEvent('mousemove', at));
           const w = new WheelEvent('wheel', {{ ...at, deltaY: -240, deltaMode: 0, ctrlKey: {ctrl}, cancelable: true }});
           t.dispatchEvent(w);
           return w.defaultPrevented }}"
    ))?;
    Ok(prevented == true)
}

/// The hint of the element `id`, shown over its first panel, lies within that panel and covers
/// none of its overlays (its title, its tools, the time, the probe's readout, drawn as the
/// pointer is on the panel, the legend, the geometry's keys, the scale bar).
fn hint_clear(id: &str, what: &str) -> Result<(), String> {
    let hint = eval(&format!(
        "() => {{ const e = document.getElementById('{id}'); const c = e.shadowRoot.querySelector('canvas.studio').getBoundingClientRect(); const h = e.shadowRoot.querySelector('.hint'); const r = h.getBoundingClientRect(); return JSON.stringify({{ shown: h.classList.contains('shown'), at: [r.left - c.left, r.top - c.top, r.right - c.left, r.bottom - c.top] }}) }}"
    ))?;
    let at = rect(&hint["at"]).ok_or("no hint")?;
    if hint["shown"] != true {
        return Err(format!("{what}: the hint should be shown: {hint}"));
    }
    let s = stats_of(id)?;
    // within its panel (where it found no room clear of the overlays, it overflows the panel
    // least: never out of it)
    let panel = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
    if at[0] < panel[0] - 0.5
        || at[1] < panel[1] - 0.5
        || at[2] > panel[2] + 0.5
        || at[3] > panel[3] + 0.5
    {
        return Err(format!(
            "{what}: the hint at {at:?} should lie within its panel at {panel:?}"
        ));
    }
    let chrome = &s["places"]["chrome"][0];
    if chrome["floating"]["probe"].is_null() {
        return Err(format!(
            "{what}: the probe's readout should be drawn, the pointer on the panel: {chrome}"
        ));
    }
    let mut drawn: Vec<(String, Value)> = Vec::new();
    for group in ["overlays", "floating"] {
        for (key, r) in chrome[group].as_object().into_iter().flatten() {
            drawn.push((key.clone(), r.clone()));
        }
    }
    drawn.push(("scale bar".to_owned(), chrome["scale_bar"].clone()));
    drawn.push(("toggle".to_owned(), s["places"]["view_toggles"][0].clone()));
    for (key, r) in drawn {
        let Some(r) = rect(&r) else {
            continue;
        };
        if at[0] < r[2] && r[0] < at[2] && at[1] < r[3] && r[1] < at[3] {
            return Err(format!(
                "{what}: the hint at {at:?} covers the {key} at {r:?}: {chrome}"
            ));
        }
    }
    Ok(())
}

/// Whether the hint of the element `id` is shown (its `data-fit` not "none"); shown, it lies
/// within its panel, never over the bars beside the view (the time bar, the slice's) nor over
/// the view's tools or its probe's readout.
fn hint_kept_in_its_panel(id: &str, what: &str) -> Result<bool, String> {
    let hint = eval(&format!(
        "() => {{ const e = document.getElementById('{id}'); const c = e.shadowRoot.querySelector('canvas.studio').getBoundingClientRect(); const h = e.shadowRoot.querySelector('.hint'); const r = h.getBoundingClientRect(); return JSON.stringify({{ shown: h.classList.contains('shown') && getComputedStyle(h).visibility === 'visible', fit: h.dataset.fit, at: [r.left - c.left, r.top - c.top, r.right - c.left, r.bottom - c.top] }}) }}"
    ))?;
    let host = &boxes(id)?["host"];
    let top = host[1].as_f64().unwrap_or(f64::INFINITY);
    let high = eval("() => innerHeight")?.as_f64().unwrap_or(0.0);
    if top >= high {
        return Err(format!(
            "{what}: the element should be in view for its picture: {host} in {high}"
        ));
    }
    if hint["shown"] != (hint["fit"] != "none") {
        return Err(format!("{what}: a hint of no room is not shown: {hint}"));
    }
    if hint["shown"] != true {
        return Ok(false);
    }
    let at = rect(&hint["at"]).ok_or("no hint")?;
    let s = stats_of(id)?;
    let panel = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
    if at[0] < panel[0] - 0.5
        || at[1] < panel[1] - 0.5
        || at[2] > panel[2] + 0.5
        || at[3] > panel[3] + 0.5
    {
        return Err(format!(
            "{what}: the hint at {at:?} should lie within its panel at {panel:?}"
        ));
    }
    let tools = &s["places"]["chrome"][0]["overlays"]["tr"];
    // (the probe's readout, drawn as the pointer is on the panel: at its top where it is low)
    let readout = &s["places"]["chrome"][0]["floating"]["probe"];
    if readout.is_null() {
        return Err(format!(
            "{what}: the probe's readout should be drawn, the pointer on the panel: {s}"
        ));
    }
    for (key, r) in [
        ("timeline", &s["places"]["timeline"]),
        ("modes", &s["places"]["modes"]),
        ("tools", tools),
        ("readout", readout),
    ] {
        if let Some(r) = rect(r)
            && at[0] < r[2]
            && r[0] < at[2]
            && at[1] < r[3]
            && r[1] < at[3]
        {
            return Err(format!(
                "{what}: the hint at {at:?} covers the {key} at {r:?}"
            ));
        }
    }
    Ok(true)
}

/// the_wheel_scrolls_the_page_and_zooms_with_ctrl_or_once_the_element_is_clicked: the wheel
/// alone over an element's 3D view is the page's (its scroll not prevented, the view as it
/// was), and the element says how to zoom, over none of the view's overlays (on a phone too);
/// with Ctrl held (a pinch is one) it zooms the view (the browser's own zoom prevented);
/// clicked, the element zooms with the wheel alone, until the focus leaves it. (A wheel turned
/// by a script scrolls nothing: the page's scroll is the browser's, for a wheel not prevented.)
fn wheel(page: &str, out: &Path) -> Result<(), String> {
    open(page)?;
    put(
        r#"<voxstrata-studio id="a" p1.view="3d"></voxstrata-studio><div style="height: 2000px"></div>"#,
    )?;
    let s = wait_on("a", "the 3D view", Duration::from_secs(120), drawn)?;
    let distance = |s: &Value| s["cameras"][0]["distance"].as_f64().unwrap_or(0.0);
    let [x0, y0, x1, y1] = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
    let (x, y) = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
    let home = distance(&s);
    if wheel_at("a", x, y, false)? {
        return Err("the wheel alone should be the page's (not prevented)".into());
    }
    std::thread::sleep(Duration::from_millis(300));
    let hint = eval(
        "() => { const h = document.getElementById('a').shadowRoot.querySelector('.hint'); return JSON.stringify([h.textContent, h.classList.contains('shown')]) }",
    )?;
    let said = "Hold Ctrl and scroll to zoom, or click the figure first.";
    if hint != serde_json::json!([said, true]) {
        return Err(format!("the element should say: {said}; {hint}"));
    }
    // what it says is in the theme's colours (an overlay's, on the view, in every theme), and
    // readable: once more in each theme, for the picture of it
    for theme in ["light", "dark"] {
        eval(&format!(
            "() => {{ document.getElementById('a').setAttribute('theme', '{theme}'); return 1 }}"
        ))?;
        wait_on("a", "the theme named", Duration::from_secs(10), |s| {
            s["theme"] == theme
        })?;
        wheel_at("a", x, y, false)?;
        std::thread::sleep(Duration::from_millis(300));
        hint_clear("a", &format!("at 1280 px in the {theme} theme"))?;
        let _ = axi(&[
            "screenshot",
            &out.join(format!("e2e-element-wheel-{theme}.png"))
                .to_string_lossy(),
        ]);
        let look = eval(HINT_LOOK)?;
        if look["tokens"] != true
            || look["opaque"] != true
            || look["contrast"].as_f64().unwrap_or(0.0) < 4.5
        {
            return Err(format!(
                "in the {theme} theme the hint should be in the theme's overlay colours, \
                 readable over whatever it covers: {look}"
            ));
        }
    }
    eval("() => { document.getElementById('a').removeAttribute('theme'); return 1 }")?;
    let s = stats_of("a")?;
    if (distance(&s) - home).abs() > 1e-3 {
        return Err(format!(
            "the wheel alone should leave the view: {home} -> {}",
            distance(&s)
        ));
    }
    if !wheel_at("a", x, y, true)? {
        return Err("the wheel with Ctrl should be Studio's (prevented)".into());
    }
    let near = wait_on(
        "a",
        "Ctrl and the wheel zoom",
        Duration::from_secs(10),
        |s| distance(s) < home * 0.95,
    )?;
    // the reader clicks the element (its status bar): the wheel alone is Studio's
    let b = boxes("a")?;
    click_in("a", 40.0, b["host"][3].as_f64().unwrap_or(0.0) - 8.0)?;
    std::thread::sleep(Duration::from_millis(400));
    let clicked = distance(&near);
    if !wheel_at("a", x, y, false)? {
        return Err("clicked, the wheel alone should be Studio's (prevented)".into());
    }
    let nearer = wait_on(
        "a",
        "clicked, the wheel zooms",
        Duration::from_secs(10),
        |s| distance(s) < clicked * 0.95,
    )?;
    // the focus elsewhere: the page's again
    eval(
        "() => { const e = document.getElementById('a'); e.shadowRoot.activeElement?.blur(); return 1 }",
    )?;
    std::thread::sleep(Duration::from_millis(300));
    let left = distance(&nearer);
    if wheel_at("a", x, y, false)? {
        return Err("the focus gone, the wheel alone should be the page's again".into());
    }
    std::thread::sleep(Duration::from_millis(600));
    if (distance(&stats_of("a")?) - left).abs() > 1e-3 {
        return Err("the focus gone, the wheel alone should leave the view".into());
    }
    // on a phone's narrow window (3 device pixels a CSS pixel), in each theme
    axi(&["emulate", "--viewport", "360x780x3,mobile,touch"])?;
    let phone: Result<(), String> = (|| {
        open(page)?;
        put(
            r#"<voxstrata-studio id="a" p1.view="3d"></voxstrata-studio><div style="height: 2000px"></div>"#,
        )?;
        let s = wait_on(
            "a",
            "on a phone, the 3D view",
            Duration::from_secs(120),
            drawn,
        )?;
        let [x0, y0, x1, y1] = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
        let (x, y) = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
        for theme in ["light", "dark"] {
            eval(&format!(
                "() => {{ document.getElementById('a').setAttribute('theme', '{theme}'); return 1 }}"
            ))?;
            wait_on("a", "the theme named", Duration::from_secs(10), |s| {
                s["theme"] == theme
            })?;
            wheel_at("a", x, y, false)?;
            std::thread::sleep(Duration::from_millis(300));
            hint_clear("a", &format!("at 360 px in the {theme} theme"))?;
            // (shown once more for its picture, which takes a while at 3 device pixels)
            wheel_at("a", x, y, false)?;
            let _ = axi(&[
                "screenshot",
                &out.join(format!("e2e-element-wheel-phone-{theme}.png"))
                    .to_string_lossy(),
            ]);
        }
        // low elements, whose views leave rooms too low for the hint: it stays within its panel,
        // over neither its tools, its probe's readout nor the bars beside the view, or is not
        // shown
        // (in the place of the one before, its room to scroll removed too: in the picture)
        eval(
            "() => { const a = document.getElementById('a'); a.nextElementSibling.remove(); a.remove(); return 1 }",
        )?;
        put(
            r#"<voxstrata-studio id="low" p1.view="3d" style="height: 430px"></voxstrata-studio>"#,
        )?;
        let mut shown = 0;
        for height in [430, 422, 414, 406, 398, 390, 380] {
            eval(&format!(
                "() => {{ document.getElementById('low').style.height = '{height}px'; return 1 }}"
            ))?;
            std::thread::sleep(Duration::from_millis(500));
            let what = format!("on a phone, in an element {height} px high");
            let s = wait_on("low", &what, Duration::from_secs(120), drawn)?;
            let [x0, y0, x1, y1] = rect(&s["places"]["panels"][0]).ok_or("no panel")?;
            wheel_at("low", 0.5 * (x0 + x1), 0.5 * (y0 + y1), false)?;
            std::thread::sleep(Duration::from_millis(300));
            shown += u32::from(hint_kept_in_its_panel("low", &what)?);
            // (shown once more for its picture, which takes a while at 3 device pixels)
            wheel_at("low", 0.5 * (x0 + x1), 0.5 * (y0 + y1), false)?;
            std::thread::sleep(Duration::from_millis(300));
            let _ = axi(&[
                "screenshot",
                &out.join(format!("e2e-element-wheel-phone-low-{height}.png"))
                    .to_string_lossy(),
            ]);
        }
        // (from 414 px up it fits under the readout; lower, nowhere clear of it)
        if shown < 3 {
            return Err(format!(
                "on a phone, low elements should show their hint where it fits the panel: {shown}"
            ));
        }
        Ok(())
    })();
    let back = axi(&["emulate", "--viewport", "1280x900x1"]);
    phone?;
    back?;
    Ok(())
}

/// The run workers of the page, and how many of them were terminated.
fn run_workers() -> Result<(u64, u64), String> {
    let w = eval(
        "() => { const r = e2e.workers.filter(w => w.url.includes('run-worker.js')); return JSON.stringify([r.length, r.filter(w => w.terminated).length]) }",
    )?;
    Ok((w[0].as_u64().unwrap_or(0), w[1].as_u64().unwrap_or(0)))
}

/// How far the run of the study in an element of the stats `s` is.
fn study_state(s: &Value) -> &str {
    super::run::state(s)
}

/// A click on the button `name` (`run_at`) of the study's run in the element `id`.
fn click_run(id: &str, s: &Value, name: &str) -> Result<(), String> {
    let [x0, y0, x1, y1] =
        rect(&s["study"]["run"][name]).ok_or_else(|| format!("no button {name}: {s}"))?;
    click_in(id, 0.5 * (x0 + x1), 0.5 * (y0 + y1))
}

/// The run panel of the element `id`'s stats.
fn run_phase(s: &Value) -> &str {
    s["run"]["phase"].as_str().unwrap_or_default()
}

/// A click on the run button `name` of the element `id`.
fn press_in(id: &str, s: &Value, name: &str) -> Result<(), String> {
    let [x0, y0, x1, y1] =
        rect(&s["run"]["places"][name]).ok_or_else(|| format!("no {name} button: {s}"))?;
    click_in(id, 0.5 * (x0 + x1), 0.5 * (y0 + y1))
}

/// a_run_in_the_element_takes_its_scene_and_workers_and_says_why_it_is_on_one_core: an element
/// of `scene` and `workers` is the page of that run (its link keeps both); in a page which is
/// not cross-origin isolated it plans one core and says why, runs on it to the end, and ends
/// its run worker; it registers no service worker, and the page's address and history stay as
/// they were.
fn run_in_the_element(page: &str) -> Result<(), String> {
    open(page)?;
    let workers_before = eval(
        "async () => navigator.serviceWorker ? (await navigator.serviceWorker.getRegistrations()).length : 0",
    )?;
    put(r#"<voxstrata-studio id="r" scene="lobule2d" workers="3"></voxstrata-studio>"#)?;
    let s = wait_on(
        "r",
        "the element ready to run",
        Duration::from_secs(120),
        super::run::may_run,
    )?;
    if eval("() => self.crossOriginIsolated")? == true {
        return Err("the element's page should not be isolated".to_owned());
    }
    let why = "the page this view is in is not cross-origin isolated";
    if s["study"]["open"]["demo"]["id"] != "lobule2d" || s["study"]["run"]["alone"] != why {
        return Err(format!(
            "the element should be the lobule's study, saying: {why}; {}",
            s["study"]
        ));
    }
    let named = |c: &Vec<Value>| {
        let last = c.last().and_then(|c| c["query"].as_str());
        last.is_some_and(|query| query.contains("scene=lobule2d"))
    };
    let changes = wait_until(|| events("r", "change"), named)?;
    let query = changes[changes.len() - 1]["query"]
        .as_str()
        .unwrap_or_default();
    if !query.contains("scene=lobule2d") || !query.contains("workers=3") {
        return Err(format!(
            "the element's link should keep its scene and workers: {query}"
        ));
    }
    click_run("r", &s, "run_at")?;
    let done = wait_on("r", "the element's run", Duration::from_secs(300), |s| {
        super::run::ended(s) && (study_state(s) != "done" || s["written"] == 31)
    })?;
    if study_state(&done) != "done" || done["study"]["run"]["cores"] != 1 {
        return Err(format!(
            "the element's run should end on one core, its 31 output times shown: {}",
            done["study"]["run"]
        ));
    }
    let (made, ended) = run_workers()?;
    if (made, ended) != (1, 1) {
        return Err(format!(
            "the element's run done should end its worker: {made} made, {ended} ended"
        ));
    }
    let registered = eval("() => JSON.stringify(e2e.registered)")?;
    let workers_after = eval(
        "async () => navigator.serviceWorker ? (await navigator.serviceWorker.getRegistrations()).length : 0",
    )?;
    if registered.as_array().is_none_or(|r| !r.is_empty()) || workers_after != workers_before {
        return Err(format!(
            "the element should register no service worker: {registered}, \
             {workers_before} then {workers_after} registered"
        ));
    }
    address_untouched()
}

/// the_run_worker_of_an_element_taken_out_ends (the lobule's run), and
/// the_hcc_run_worker_of_an_element_taken_out_ends: an element of `attributes` taken out while
/// its run goes ends its run worker with its other workers.
fn run_taken_out(page: &str, attributes: &str) -> Result<(), String> {
    // (the lobule is a study of the builder, and HCC has a panel of its own)
    let is_hcc = attributes.contains("hcc");
    let is_ready = |s: &Value| match is_hcc {
        true => run_phase(s) == "ready",
        false => super::run::may_run(s),
    };
    let goes = |s: &Value| {
        let state = if is_hcc { run_phase(s) } else { study_state(s) };
        matches!(state, "meshing" | "setting up" | "setting-up" | "running")
    };
    open(page)?;
    put(&format!(
        r#"<voxstrata-studio id="r" {attributes}></voxstrata-studio>"#
    ))?;
    let s = wait_on(
        "r",
        "the element ready to run",
        Duration::from_secs(120),
        is_ready,
    )?;
    match is_hcc {
        true => press_in("r", &s, "run")?,
        false => click_run("r", &s, "run_at")?,
    }
    let going = wait_on(
        "r",
        "the element's run going",
        Duration::from_secs(60),
        goes,
    )?;
    // taken out as it runs: in one go, so that the run cannot end in between
    let out = eval(
        "() => { const r = e2e.workers.filter(w => w.url.includes('run-worker.js')); \
         const stats = document.getElementById('r').stats(); \
         const alive = r.filter(w => !w.terminated).length; \
         document.getElementById('r').remove(); \
         return JSON.stringify({ stats, alive }) }",
    )?;
    let at_the_end = out["stats"].as_str().unwrap_or_default();
    let at_the_end: Value = serde_json::from_str(at_the_end).unwrap_or_default();
    if out["alive"] != 1 || !goes(&at_the_end) {
        return Err(format!(
            "the element's run should go on with its worker as it is taken out: {out}; {going}"
        ));
    }
    let (made, ended) = wait_until(run_workers, |(made, ended)| made == ended)?;
    if (made, ended) != (1, 1) {
        return Err(format!(
            "taken out, the element should end its run worker: {made} made, {ended} ended"
        ));
    }
    address_untouched()
}

/// two_hcc_elements_run_at_once_each_reading_its_own_store: two elements of the HCC demo on
/// one page run at once (one a control without drug), each drawing and following its own
/// store as its times come; the first, seeked back to its first time after the second
/// started, reads it; taken out, the second ends its run worker alone, and the first runs on
/// to its end and still reads its times.
fn two_hcc_runs(page: &str) -> Result<(), String> {
    open(page)?;
    put(concat!(
        r#"<voxstrata-studio id="a" scene="hcc" hcc.grid="30" hcc.days="14"></voxstrata-studio>"#,
        r#"<voxstrata-studio id="b" scene="hcc" hcc.grid="30" hcc.days="14" hcc.dose="0">"#,
        r#"</voxstrata-studio>"#
    ))?;
    let ready = |id: &str| {
        wait_on(
            id,
            "the element ready to run",
            Duration::from_secs(120),
            |s| run_phase(s) == "ready",
        )
    };
    let (a, b) = (ready("a")?, ready("b")?);
    press_in("a", &a, "run")?;
    press_in("b", &b, "run")?;
    let written = |s: &Value| s["written"].as_u64().unwrap_or(0);
    // both going at once, each with a time of its own drawn
    let start = Instant::now();
    let (a, b) = loop {
        let (a, b) = (stats_of("a")?, stats_of("b")?);
        if run_phase(&a) == "running"
            && run_phase(&b) == "running"
            && written(&a) >= 2
            && written(&b) >= 2
        {
            break (a, b);
        }
        if matches!(run_phase(&a), "done" | "failed") || matches!(run_phase(&b), "done" | "failed")
        {
            return Err(format!(
                "both elements should run at once: a {} ({} written), b {} ({} written)",
                a["run"],
                written(&a),
                b["run"],
                written(&b)
            ));
        }
        if start.elapsed() > Duration::from_secs(300) {
            return Err(format!(
                "both elements' runs should go: a {}, b {}",
                a["run"], b["run"]
            ));
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let times = |s: &Value| s["times"].as_u64().unwrap_or(0) as usize;
    // the first, back at its first time, reads it from its own store
    seek_in("a", &a, 0, times(&a))?;
    let back = wait_on(
        "a",
        "the first element back at its first time",
        Duration::from_secs(60),
        |s| s["time"] == 0 && drawn(s),
    )?;
    if run_phase(&b) != "running" || !run_phase(&back).starts_with("run") {
        return Err(format!(
            "both should still run: a {}, b {}",
            back["run"], b["run"]
        ));
    }
    // the second taken out: its run worker alone ends
    let (made, ended) = run_workers()?;
    eval("() => { document.getElementById('b').remove(); return 1 }")?;
    let (made_after, ended_after) = wait_until(run_workers, |(_, e)| *e > ended)?;
    if (made_after, ended_after) != (made, ended + 1) {
        return Err(format!(
            "taken out, the second should end its run worker alone: {made} made, {ended} \
             ended, then {made_after} made, {ended_after} ended"
        ));
    }
    let done = wait_on(
        "a",
        "the first element's run",
        Duration::from_secs(600),
        |s| matches!(run_phase(s), "done" | "failed"),
    )?;
    if run_phase(&done) != "done" || written(&done) as usize != times(&done) {
        return Err(format!(
            "the first should run to its end with the second gone: {}",
            done["run"]
        ));
    }
    // and still reads its times: its first, then its last
    for index in [0, times(&done) - 1] {
        seek_in("a", &done, index, times(&done))?;
        wait_on(
            "a",
            "the first element's time read",
            Duration::from_secs(60),
            |s| s["time"] == index && drawn(s),
        )?;
    }
    let errors = events("a", "error")?;
    if !errors.is_empty() {
        return Err(format!(
            "the first element should read its store: {errors:?}"
        ));
    }
    address_untouched()
}

/// an_hcc_run_in_the_element_saves_its_archive: an element of `scene="hcc"` and the demo's
/// inputs as attributes runs the HCC demo to its end (on its page's one core), its link keeping
/// the inputs; Download ZIP saves the run's archive through the element's page (a link's
/// `download` of a blob), the page's address and history as they were.
fn hcc_in_the_element(page: &str) -> Result<(), String> {
    open(page)?;
    put(r#"<voxstrata-studio id="h" scene="hcc" hcc.days="1" hcc.grid="15"></voxstrata-studio>"#)?;
    let s = wait_on(
        "h",
        "the element ready to run",
        Duration::from_secs(120),
        |s| run_phase(s) == "ready",
    )?;
    if s["run"]["hcc"]["form"]["grid"] != 15 {
        return Err(format!("the element should take its inputs: {}", s["run"]));
    }
    press_in("h", &s, "run")?;
    let done = wait_on(
        "h",
        "the element's HCC run",
        Duration::from_secs(300),
        |s| matches!(run_phase(s), "done" | "failed"),
    )?;
    if run_phase(&done) != "done" || done["written"] != 3 {
        return Err(format!(
            "the element's run should write its 3 output times: {}",
            done["run"]
        ));
    }
    eval(
        "() => { window.e2e_saved = null; \
         HTMLAnchorElement.prototype.click = function () { \
           window.e2e_saved = { name: this.download, href: this.href }; }; return 1 }",
    )?;
    press_in("h", &done, "download")?;
    let saved = wait_until(
        || eval("() => JSON.stringify(window.e2e_saved)"),
        |v| !v.is_null(),
    )?;
    if saved["name"] != "hcc-exclusive-15.zip"
        || !saved["href"]
            .as_str()
            .unwrap_or_default()
            .starts_with("blob:")
    {
        return Err(format!(
            "the element should save the run's archive: {saved}"
        ));
    }
    address_untouched()
}

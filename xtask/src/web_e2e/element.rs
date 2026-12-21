//! The `<voxstrata-studio>` element in a page of its own (`element-test.html`, written beside
//! the web app), as a docs page holds it: its attributes are the link's (the same view as the
//! full page's of that query), it fires `change` with the query and the document (the page's
//! address never touched), its canvas is as wide as the element, it follows the page's colour
//! scheme; two elements of different stores draw side by side, and one failing leaves the
//! others; taken out it lets its workers and its device go, put back it shows its view again;
//! in a page left for the back/forward cache likewise; a token is its property's, never seen.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{DOUBLE_CLICK_MS, axi, check, console_errors, eval, open, rect};

/// The page the elements are put in: a column of a docs page's width, with what the checks
/// read: each worker the page starts (and whether it was terminated), each device destroyed,
/// each event of an element (heard on the way down: they do not bubble).
const PAGE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Elements of Voxstrata Studio</title>
  <style>
    body { margin: 0; padding: 24px 32px; font: 15px/1.5 system-ui, sans-serif; }
    :root { color-scheme: light; }
    :root.dark { color-scheme: dark; background: #17191c; color: #e6e8eb; }
    .column { max-width: 960px; margin: 0 auto; }
    .pair { display: grid; grid-template-columns: 1fr 1fr; gap: 16px; }
    voxstrata-studio { margin: 16px 0; border-radius: 6px; }
  </style>
  <script>
    window.e2e = { workers: [], destroyed: 0, events: [] };
    const Made = window.Worker;
    window.Worker = class extends Made {
      constructor(...args) { super(...args); this.terminated = false; e2e.workers.push(this); }
      terminate() { this.terminated = true; super.terminate(); }
    };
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

/// Run the element's checks; what the first picture took, s.
pub fn checks(base: &str, out: &Path, failed: &mut Vec<String>) -> Result<(), String> {
    std::fs::write(out.join("element-test.html"), PAGE).map_err(|e| e.to_string())?;
    std::fs::write(out.join("element-no-webgpu.html"), NO_WEBGPU).map_err(|e| e.to_string())?;
    let page = format!("{base}element-test.html");
    // a window wider than a docs page's column (a browser just started takes a page of its own
    // first: the driver loses the first page it opens of a server's)
    open("data:text/html,<title>Elements</title>")?;
    axi(&["resize", "1280", "900"])?;
    check(
        "the_element_takes_the_attributes_of_the_url",
        takes_the_attributes(base, &page),
        failed,
    );
    check(
        "the_element_fires_change_with_the_query_and_document",
        fires_change(&page, out),
        failed,
    );
    check(
        "a_narrow_element_sizes_its_canvas_by_its_own_width",
        narrow(&page, out),
        failed,
    );
    check(
        "the_element_follows_the_pages_color_scheme",
        follows_the_scheme(&page, out),
        failed,
    );
    check(
        "two_elements_of_different_stores_draw_and_one_failing_leaves_the_others",
        two_elements(base, &page, out),
        failed,
    );
    check(
        "an_element_taken_out_lets_its_workers_and_device_go_and_put_back_shows_its_view",
        taken_out(&page),
        failed,
    );
    check(
        "an_element_in_a_page_left_for_the_back_forward_cache_draws_again_on_return",
        back_forward(base, &page),
        failed,
    );
    check(
        "a_locked_store_is_read_with_the_token_property_which_is_never_shown",
        token(base, &page),
        failed,
    );
    check(
        "an_element_without_webgpu_says_what_it_needs",
        no_webgpu(base),
        failed,
    );
    Ok(())
}

/// the_element_takes_the_attributes_of_the_url: the view of a query in the full page, and an
/// element of its names and values as attributes, show the same: the same view (its query,
/// as the page's address holds it, and the element's first `change`), the same time and
/// theme. A name Studio does not know is said once, in an `error` event and in the console.
fn takes_the_attributes(base: &str, page: &str) -> Result<(), String> {
    open(&format!("{base}?{VIEW}"))?;
    let full = super::wait_for("the page's view", Duration::from_secs(120), drawn)?;
    let address = super::address_once("the page's address", |q| q.len() > 1)?;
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
/// the page's, and taken away, the page's shows again.
fn follows_the_scheme(page: &str, out: &Path) -> Result<(), String> {
    open(page)?;
    eval("() => { document.documentElement.classList.add('dark'); return 1 }")?;
    put(r#"<voxstrata-studio id="a"></voxstrata-studio>"#)?;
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
    let errors: Vec<String> = console_errors()?
        .into_iter()
        .filter(|e| {
            !e.contains("nothing-here.zarr")
                && !e.contains("status of 404")
                && !e.contains("The store could not be opened")
        })
        .collect();
    if !errors.is_empty() {
        return Err(format!("the console: {errors:?}"));
    }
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
    open(&format!("{base}?theme=light"))?;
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
/// under the host's `/locked/` draws with its `token` property set; the token is in no
/// attribute, no event and no console line. A token given as an attribute is said and left out.
fn token(base: &str, page: &str) -> Result<(), String> {
    open(page)?;
    let secret = voxstrata_devhost::LOCKED_TOKEN;
    eval(&format!(
        "() => {{ const e = document.createElement('voxstrata-studio'); e.id = 'a'; e.setAttribute('store', '{base}locked/geometry-cube-quad.zarr'); e.token = '{secret}'; document.getElementById('column').append(e); return 1 }}"
    ))?;
    wait_on("a", "the locked geometry", Duration::from_secs(120), |s| {
        s["geometry"].is_string()
            && s["settled"] == true
            && s["geometry_drawn"][0]["points"].as_u64().unwrap_or(0) > 0
    })?;
    let markup = eval("() => document.documentElement.outerHTML")?;
    let events = eval("() => JSON.stringify(e2e.events)")?.to_string();
    let mut console = String::new();
    for kind in ["log", "warn", "error", "info", "debug"] {
        console.push_str(&axi(&["console", "--type", kind])?);
    }
    for (what, text) in [
        ("the page's markup", markup.to_string()),
        ("an event", events),
        ("the console", console),
    ] {
        if text.contains(secret) {
            return Err(format!("{what} holds the token"));
        }
    }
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

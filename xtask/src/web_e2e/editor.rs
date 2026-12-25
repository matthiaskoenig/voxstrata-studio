//! The model editor in a pane of Studio's page (`editor=`): its frame stands where the pane is,
//! makes way for what Studio opens over it and stays loaded, also on an isolated page; its messages
//! are not read and none is sent to it. The editor is a page of `voxstrata_devhost` on another port,
//! which tells its server what happens in it ([`voxstrata_devhost::editor`]).

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use voxstrata_devhost::Served;

use super::builder::{SOON, no_errors, picture};
use super::{address_once, axi, centre, eval, open, point, rect, settled, stats, wait_for};

/// Moves the mouse of the browser (its debugging port is `argv[1]`) in the page whose address begins
/// with `argv[2]`, as a user's: `argv[3]` lists the events, each its kind, x and y, and `argv[4]` a
/// text typed after them. The browser itself finds which frame each event is for.
const MOUSE: &str = r#"
const [, port, address, events, text] = process.argv;
const pages = await (await fetch(`http://127.0.0.1:${port}/json/list`)).json();
const page = pages.find((p) => p.type === 'page' && p.url.startsWith(address));
const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const waiting = new Map();
const send = (method, params) => new Promise((ok, no) => {
  id += 1; waiting.set(id, { ok, no }); ws.send(JSON.stringify({ id, method, params }));
});
ws.onmessage = (m) => {
  const d = JSON.parse(m.data);
  const w = waiting.get(d.id); waiting.delete(d.id);
  if (d.error) w?.no(new Error(JSON.stringify(d.error))); else w?.ok(d.result);
};
await new Promise((ok, no) => { ws.onopen = ok; ws.onerror = no; });
let down = false;
for (const [kind, x, y] of JSON.parse(events)) {
  if (kind === 'mousePressed') down = true;
  if (kind === 'mouseReleased') down = false;
  await send('Input.dispatchMouseEvent', {
    type: kind, x, y, button: down || kind === 'mouseReleased' ? 'left' : 'none',
    buttons: down ? 1 : 0, clickCount: kind === 'mouseMoved' ? 0 : 1,
  });
  await new Promise((r) => setTimeout(r, 40));
}
for (const key of text ?? '') {
  await send('Input.dispatchKeyEvent', { type: 'keyDown', text: key, key });
  await send('Input.dispatchKeyEvent', { type: 'keyUp', key });
}
ws.close();
process.exit(0);
"#;

/// The mouse does `events` in the page at `base`, then `text` is typed.
fn mouse(base: &str, events: &[(&str, f64, f64)], text: &str) -> Result<(), String> {
    let out = std::process::Command::new("node")
        .args(["--input-type=module", "-e", MOUSE])
        .arg(super::debugging_port().to_string())
        .args([base, &json!(events).to_string(), text])
        .output()
        .map_err(|e| format!("node could not start: {e}"))?;
    match out.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&out.stderr).into_owned()),
    }
}

fn click(base: &str, x: f64, y: f64, text: &str) -> Result<(), String> {
    let events = [
        ("mouseMoved", x, y),
        ("mousePressed", x, y),
        ("mouseReleased", x, y),
    ];
    mouse(base, &events, text)
}

/// The editor on a host of its own, and what it was asked.
struct Editor {
    host: Served,
    asked: Vec<String>,
}

impl Editor {
    fn start(out: &Path) -> Result<Editor, String> {
        let dir = out.join("an-editor");
        voxstrata_devhost::editor::put(&dir).map_err(|e| e.to_string())?;
        let host = voxstrata_devhost::serve(dir, 0).map_err(|e| e.to_string())?;
        Ok(Editor {
            host,
            asked: Vec::new(),
        })
    }

    /// The requests that begin with `line`, so far.
    fn asked(&mut self, line: &str) -> usize {
        self.asked.extend(self.host.asked.try_iter());
        self.asked.iter().filter(|r| r.starts_with(line)).count()
    }

    /// Waits for a request that begins with `line`.
    fn until(&mut self, line: &str) -> Result<(), String> {
        let start = Instant::now();
        while self.asked(line) == 0 {
            if start.elapsed() > SOON {
                return Err(format!("the editor did not ask {line}: {:?}", self.asked));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }

    /// The page was loaded once, and knows nothing of who holds it: no message, no cookie and not
    /// the address of Studio.
    fn is_alone(&mut self) -> Result<(), String> {
        let loaded = self.asked("GET / ");
        if loaded != 1 || self.asked("GET /told?runs ") != 1 {
            return Err(format!(
                "the editor should be loaded once: {:?}",
                self.asked
            ));
        }
        if self.asked("GET /told?heard") != 0 {
            return Err("a message was sent to the editor".to_owned());
        }
        let first = self.asked.iter().find(|r| r.starts_with("GET / "));
        let first = first.map(|r| r.to_ascii_lowercase()).unwrap_or_default();
        match first.contains("referer:") || first.contains("cookie:") {
            true => Err(format!("the editor should not be told of Studio: {first}")),
            false => Ok(()),
        }
    }
}

fn of(s: &Value) -> &Value {
    &s["editor"]
}

/// Where the frame shows, by the window; none: it is hidden.
fn at(s: &Value) -> Option<[f64; 4]> {
    rect(&of(s)["at"])
}

fn shows(s: &Value) -> bool {
    settled(s) && at(s).is_some()
}

/// The frame as the browser has it.
fn frame() -> Result<Value, String> {
    eval(
        "() => { const f = document.querySelectorAll('iframe'); if (f.length !== 1) return f.length; \
         const r = f[0].getBoundingClientRect(); \
         return { rect: [r.left, r.top, r.right, r.bottom], \
           shown: getComputedStyle(f[0]).visibility === 'visible', \
           hit: document.elementFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2) === f[0], \
           sandbox: f[0].getAttribute('sandbox'), referrer: f[0].referrerPolicy, \
           credentialless: f[0].credentialless === true, src: f[0].src, \
           focused: document.activeElement === f[0] } }",
    )
}

/// The frame shows where the window says, takes the mouse there, and is held as it should be.
fn stands(s: &Value, credentialless: bool) -> Result<[f64; 4], String> {
    let want = at(s).ok_or_else(|| format!("the pane has no frame: {}", of(s)))?;
    let frame = frame()?;
    let is = rect(&frame["rect"]).ok_or_else(|| format!("no frame: {frame}"))?;
    let near = is
        .iter()
        .zip(want)
        .all(|(is, want)| (is - want).abs() < 1.0);
    let held = frame["sandbox"]
        == "allow-scripts allow-same-origin allow-forms allow-modals allow-downloads"
        && frame["referrer"] == "no-referrer"
        && frame["credentialless"] == credentialless;
    match near && held && frame["shown"] == true && frame["hit"] == true {
        true => Ok(want),
        false => Err(format!("the frame should stand at {want:?}: {frame}")),
    }
}

fn hidden(what: &str) -> Result<(), String> {
    wait_for(what, SOON, |s| of(s)["host"].is_string() && at(s).is_none())?;
    let frame = frame()?;
    match frame["shown"] == false && frame["hit"] == false && frame["focused"] == false {
        true => Ok(()),
        false => Err(format!("{what}: the frame should be hidden: {frame}")),
    }
}

/// A click on the tab `title` of the window's tiles.
fn tab(title: &str) -> Result<(), String> {
    let s = stats()?;
    let tab = rect(&of(&s)["tabs"][title]).ok_or_else(|| format!("no {title}: {}", of(&s)))?;
    let (x, y) = centre(tab);
    point(x, y, true)
}

/// A page of nothing in a window of `size`, to begin with.
fn blank(size: &str) -> Result<(), String> {
    open("data:text/html,<title>Nothing</title>")?;
    viewport(size)
}

fn viewport(size: &str) -> Result<(), String> {
    axi(&["emulate", "--viewport", size]).map(|_| ())
}

/// The frame stands in its pane, beside the views and in a tab; it is typed in; a dialog, the
/// palette and another tab hide it and it is not loaded again; its border is dragged over it.
pub(super) fn makes_way(base: &str, out: &Path) -> Result<(), String> {
    for theme in ["light", "dark"] {
        blank("1600x900x1")?;
        let mut editor = Editor::start(out)?;
        let address = editor.host.url("/");
        open(&format!(
            "{base}?synthetic=64&theme={theme}&editor={address}"
        ))?;
        let s = wait_for("the editor shows", SOON, shows)?;
        let [x0, y0, x1, y1] = stands(&s, false)?;
        if x1 - x0 < 400.0 || y1 - y0 < 400.0 {
            return Err(format!("the pane is small: {}", of(&s)));
        }
        if of(&s)["host"] != address.trim_start_matches("http://").trim_end_matches('/') {
            return Err(format!("the pane should name its host: {}", of(&s)));
        }
        editor.until("GET /told?runs ")?;
        std::thread::sleep(Duration::from_millis(500));
        picture(out, &format!("e2e-editor-{theme}.png"));

        // the keyboard is the editor's once it was clicked, and the window's again in the palette
        click(base, x0 + 160.0, y0 + 68.0, "ab")?;
        editor.until("GET /told?typed=ab ")?;
        eval("() => { document.getElementById('studio').focus(); return 1 }")?;
        axi(&["press", "Control+k"])?;
        hidden("the palette is open")?;
        std::thread::sleep(Duration::from_millis(500));
        picture(out, &format!("e2e-editor-palette-{theme}.png"));
        axi(&["press", "Escape"])?;
        let s = wait_for("the editor is back", SOON, shows)?;
        if stands(&s, false)? != [x0, y0, x1, y1] {
            return Err(format!("it should be back in its place: {}", of(&s)));
        }

        // the border is dragged to both sides, the mouse over the editor
        let (from, y) = (x0 - 4.0, y0 + 200.0);
        let mut drag = vec![("mouseMoved", from, y), ("mousePressed", from, y)];
        drag.extend((1..=10).map(|n| ("mouseMoved", from + 20.0 * f64::from(n), y)));
        drag.push(("mouseReleased", from + 200.0, y));
        mouse(base, &drag, "")?;
        let s = wait_for("the border is dragged", SOON, |s| {
            at(s).is_some_and(|r| (r[0] - x0 - 200.0).abs() < 4.0)
        })?;
        stands(&s, false)?;

        // in a window too narrow for two it has a tab, behind the views at first
        viewport("1000x700x1")?;
        hidden("the views are before it")?;
        tab("Model editor")?;
        let s = wait_for("its tab shows it", SOON, shows)?;
        stands(&s, false)?;
        picture(out, &format!("e2e-editor-tab-{theme}.png"));
        tab("Views")?;
        hidden("the views are before it again")?;
        viewport("390x700x1")?;
        tab("Model editor")?;
        let s = wait_for("a phone shows it", SOON, shows)?;
        stands(&s, false)?;
        picture(out, &format!("e2e-editor-phone-{theme}.png"));
        address_once("the editor stays in the address", |q| q.contains("editor="))?;
        editor.is_alone()?;
        no_errors()?;
    }
    viewport("1280x800x1")
}

/// The page of a study is isolated and shows the editor all the same, without what the browser keeps
/// of its host. In a browser that cannot, the pane says so and leads to a tab.
pub(super) fn isolated(base: &str, study: &str, out: &Path) -> Result<(), String> {
    blank("1600x900x1")?;
    let mut editor = Editor::start(out)?;
    let link = format!("{base}?builder={study}&editor={}", editor.host.url("/"));
    open(&format!("{link}&theme=light"))?;
    let ready = |s: &Value| shows(s) && s["study"]["open"]["errors"] == 0;
    let s = wait_for("the editor shows beside the study", SOON, ready)?;
    if eval("() => self.crossOriginIsolated")? != true {
        return Err("the page should be isolated".to_owned());
    }
    // (a page that the browser keeps out runs no script)
    editor.until("GET /told?runs ")?;
    stands(&s, true)?;
    std::thread::sleep(Duration::from_millis(500));
    picture(out, "e2e-editor-isolated.png");
    // its pane asks for the archive
    eval(
        "() => { window.asked = 0; \
         HTMLInputElement.prototype.click = function () { window.asked += 1; }; return 1 }",
    )?;
    let (x, y) = centre(rect(&of(&s)["open_zip_at"]).ok_or("no Open a ZIP")?);
    point(x, y, true)?;
    std::thread::sleep(Duration::from_millis(500));
    if eval("() => window.asked")? != 1 {
        return Err("Open a ZIP should ask for a file".to_owned());
    }
    editor.is_alone()?;
    no_errors()?;

    // a browser which has no such frames (the pane is behind a tab until that is so here)
    blank("390x700x1")?;
    let editor = Editor::start(out)?;
    let link = format!("{base}?builder={study}&editor={}", editor.host.url("/"));
    open(&format!("{link}&theme=dark"))?;
    let s = wait_for("the study", SOON, |s| {
        settled(s) && s["study"]["open"]["errors"] == 0
    })?;
    if of(&s)["asked"] != false {
        return Err(format!("nothing shows the editor yet: {}", of(&s)));
    }
    eval("() => { delete HTMLIFrameElement.prototype.credentialless; return 1 }")?;
    viewport("1600x900x1")?;
    let s = wait_for("the pane says so", SOON, |s| {
        of(s)["loads"] == "Unsupported"
    })?;
    if frame()? != 0 || !of(&s)["open_tab_at"].is_array() {
        return Err(format!(
            "the way to a tab should be there alone: {}",
            of(&s)
        ));
    }
    std::thread::sleep(Duration::from_millis(500));
    picture(out, "e2e-editor-unsupported.png");
    no_errors()
}

/// What the editor says to the page that holds it changes nothing, and it is told nothing.
pub(super) fn not_read(base: &str, out: &Path) -> Result<(), String> {
    blank("1600x900x1")?;
    let mut editor = Editor::start(out)?;
    let address = editor.host.url("/%23speaks");
    open(&format!("{base}?synthetic=64&theme=light&editor={address}"))?;
    wait_for("the editor shows", SOON, shows)?;
    editor.until("GET /told?spoke ")?;
    // (what a window draws and measures goes on by itself)
    let told = |s: &Value| {
        let of = |name: &str| s[name].clone();
        ["store", "study", "gpu_errors", "editor", "places", "time"].map(of)
    };
    let before = told(&wait_for("the window rests", SOON, shows)?);
    let search = eval("() => location.search")?;
    let spoken = editor.asked("GET /told?spoke ");
    while editor.asked("GET /told?spoke ") < spoken + 3 {
        std::thread::sleep(Duration::from_millis(200));
    }
    let after = told(&wait_for("the window rests", SOON, shows)?);
    if before != after || eval("() => location.search")? != search {
        return Err(format!(
            "the messages of the editor changed the window: {before:?} is {after:?}"
        ));
    }
    if after[2] != json!([]) {
        return Err(format!("a message of the editor was read: {}", after[2]));
    }
    editor.is_alone()?;
    no_errors()
}

/// An editor that does not answer is said to not have loaded, with its address and the way to a tab.
pub(super) fn silent(base: &str, out: &Path) -> Result<(), String> {
    blank("1600x900x1")?;
    let editor = Editor::start(out)?;
    let address = editor.host.url("/silent/");
    let begun = Instant::now();
    open(&format!("{base}?theme=light&editor={address}"))?;
    wait_for("it is asked", SOON, |s| of(s)["asked"] == true)?;
    std::thread::sleep(Duration::from_secs(5));
    picture(out, "e2e-editor-loading.png");
    let s = wait_for("it is late", SOON, |s| of(s)["open_tab_at"].is_array())?;
    if begun.elapsed() < Duration::from_secs(20) || at(&s).is_some() {
        return Err(format!("it should be late after 20 s: {}", of(&s)));
    }
    picture(out, "e2e-editor-late.png");
    eval("() => { window.open = (...how) => { window.opened = how; return null }; return 1 }")?;
    let (x, y) = centre(rect(&of(&s)["open_tab_at"]).ok_or("no Open in a new tab")?);
    point(x, y, true)?;
    std::thread::sleep(Duration::from_millis(500));
    let opened = eval("() => window.opened ?? null")?;
    if opened != json!([address, "_blank", "noopener,noreferrer"]) {
        return Err(format!("the tab should open the address: {opened}"));
    }
    no_errors()
}

/// An address with a password, and one of Studio's own origin, are left out: no frame, and nothing of
/// them stays in the page's address. One that leads on to Studio's origin is taken away.
pub(super) fn refused(base: &str, out: &Path) -> Result<(), String> {
    blank("1280x800x1")?;
    for address in ["http://ann:secret@127.0.0.1:9/", base] {
        open(&format!("{base}?theme=light&editor={address}"))?;
        wait_for("the window", SOON, |s| {
            settled(s) && s["address_field"].is_array() && of(s).is_null()
        })?;
        std::thread::sleep(Duration::from_millis(500));
        picture(out, "e2e-editor-refused.png");
        if frame()? != 0 {
            return Err(format!("{address} should have no frame"));
        }
        address_once("the editor is left out of the address", |q| {
            q.contains("theme=light") && !q.contains("editor") && !q.contains("secret")
        })?;
    }
    let editor = Editor::start(out)?;
    let port = base.trim_end_matches('/').rsplit(':').next().unwrap_or("");
    let address = editor.host.url(&format!("/to/{port}/e2e-nothing.html"));
    std::fs::write(out.join("e2e-nothing.html"), "<!DOCTYPE html><p>Nothing")
        .map_err(|e| e.to_string())?;
    open(&format!("{base}?theme=light&editor={address}"))?;
    wait_for("it is taken away", SOON, |s| of(s)["loads"] == "OwnOrigin")?;
    match frame()? == 0 {
        true => no_errors(),
        false => Err("the frame should be gone".to_owned()),
    }
}

//! A study run on a `voxstrata serve` of another origin, from a page: the server (a fake, which lets
//! the page's origin read it and asks for a token) runs the file it has, and its store opens.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use super::run::{demo, picture, study_run, wait, written};
use super::{DOUBLE_CLICK_MS, axi, centre, console_errors, eval, open, point, rect, write_voxels};

const TOKEN: &str = "a-token-of-the-e2e";

/// What a store may be without, which its reader finds out by asking for it.
const OPTIONAL: [&str; 2] = ["totals/zarr.json", "vessels/zarr.json"];

/// The fake, a process of its own that is ended with this.
struct Fake {
    child: Child,
    said: BufReader<std::process::ChildStdout>,
    base: String,
}

impl Fake {
    /// One that serves the runs in `dir`, each the store `store`, to the pages of `origin`.
    fn start(dir: &Path, store: &Path, origin: &str) -> Result<Fake, String> {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let package = ["-p", "voxstrata-compute", "--features", "testing"];
        let mut child = Command::new(cargo)
            .args(["run", "-q"])
            .args(package)
            .args(["--example", "fake_serve", "--"])
            .args([dir, store])
            .args([origin, TOKEN])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("fake_serve: {e}"))?;
        let said = child.stdout.take().ok_or("fake_serve has no output")?;
        let mut fake = Fake {
            child,
            said: BufReader::new(said),
            base: String::new(),
        };
        let read = fake.said.read_line(&mut fake.base);
        read.map_err(|e| format!("fake_serve: {e}"))?;
        fake.base.truncate(fake.base.trim_end().len());
        match fake.base.starts_with("http://") {
            true => Ok(fake),
            false => Err("fake_serve did not start".to_owned()),
        }
    }

    /// Ends it; what it was asked.
    fn asked(mut self) -> Result<Vec<Value>, String> {
        drop(self.child.stdin.take());
        let mut said = String::new();
        let read = self.said.read_to_string(&mut said);
        read.map_err(|e| format!("fake_serve: {e}"))?;
        let lines = said.lines().map(serde_json::from_str);
        lines.collect::<Result<_, _>>().map_err(|e| e.to_string())
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        // (it ends with its input)
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

fn on_server(s: &Value) -> &Value {
    &study_run(s)["server"]
}

/// A click on what the panel of the run tells to be at `name`.
fn click(s: &Value, name: &str) -> Result<(), String> {
    let at = rect(&on_server(s)[name]).ok_or_else(|| format!("no {name}: {s}"))?;
    let (x, y) = centre(at);
    point(x, y, true)?;
    // (the next click is one of its own)
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    Ok(())
}

/// a_page_runs_a_study_on_a_server_of_another_origin: a page whose target is a server asks it once
/// Enter is pressed in its address, with the token of the address alone, which is not left to be
/// read; sends the path of the study there and nothing of the one that is open; and opens the store
/// of the run from the server, though the page is isolated. The events of the run break off once,
/// which the log tells in words.
pub(super) fn runs_there(base: &str, out: &Path) -> Result<(), String> {
    let limit = Duration::from_secs(60);
    let dir = out.join("on-a-server");
    let ready = out.join("on-a-server.zarr");
    write_voxels(&ready)?;
    let fake = Fake::start(&dir, &ready, base.trim_end_matches('/'))?;
    // (the check before may leave the page of a phone, which has the panel of the run behind a tab)
    open("data:text/html,<title>A server</title>")?;
    axi(&["emulate", "--viewport", "1280x800x1"])?;
    let s = demo(&format!("{base}?scene=lobule2d&theme=light"))?;
    // the target is the second of the list that opens under its row
    let at = rect(&on_server(&s)["target_at"]).ok_or_else(|| format!("no target: {s}"))?;
    point(at[2] - 30.0, 0.5 * (at[1] + at[3]), true)?;
    std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS + 200));
    axi(&["press", "ArrowDown"])?;
    axi(&["press", "ArrowDown"])?;
    axi(&["press", "Enter"])?;
    let s = wait("the target is a server", limit, |s| {
        on_server(s)["chosen"] == true && on_server(s)["address_at"].is_array()
    })?;
    std::thread::sleep(Duration::from_millis(500));
    click(&s, "address_at")?;
    axi(&["type", &format!("{}#token={TOKEN}", fake.base)])?;
    axi(&["press", "Enter"])?;
    let s = wait("the server answers", limit, |s| {
        on_server(s)["server"].is_null()
    })?;
    std::thread::sleep(Duration::from_millis(500));
    click(&s, "study_at")?;
    for key in "s/a.json".chars() {
        axi(&["press", &key.to_string()])?;
    }
    let s = wait("the study may run there", limit, |s| {
        on_server(s)["off"].is_null()
    })?;
    picture(out, "e2e-run-server-ready.png");
    let at = rect(&study_run(&s)["run_at"]).ok_or_else(|| format!("no Run: {s}"))?;
    let (x, y) = centre(at);
    point(x, y, true)?;
    let s = wait("the store of the run opens", limit, |s| {
        on_server(s)["state"] == "failed"
            || on_server(s)["state"] == "done" && written(s) == 2 && s["settled"] == true
    })?;
    if on_server(&s)["state"] == "failed" {
        return Err(format!("the run failed: {}", on_server(&s)["why"]));
    }
    picture(out, "e2e-run-server-done.png");
    let store = on_server(&s)["store"].as_str().unwrap_or_default();
    if !store.starts_with(&fake.base) || !study_run(&s)["shown"].is_null() {
        return Err(format!("the store should be the server's: {s}"));
    }
    // its events broke off once, which is told in words
    let log = on_server(&s)["log"].as_array().cloned().unwrap_or_default();
    let log: Vec<&str> = log.iter().filter_map(Value::as_str).collect();
    let lost = log.iter().find(|line| line.contains("was lost"));
    let is_told = lost.is_some_and(|line| line.ends_with("the connection broke off."));
    if !is_told || !log.contains(&"The server answers again.") {
        return Err(format!("that the events broke off should be told: {log:?}"));
    }
    let address = eval("() => location.href")?;
    if address.as_str().is_none_or(|a| a.contains(TOKEN)) {
        return Err(format!(
            "the token should stay out of the address: {address}"
        ));
    }
    // (the browser logs a file that is not there as an error: which those are is checked below)
    let mut errors = console_errors()?;
    errors.retain(|e| !e.contains("status of 404"));
    // (and the stream that broke off, the one time it did)
    let broken = |e: &String| e.contains("net::ERR_INCOMPLETE_CHUNKED_ENCODING");
    if let Some(i) = errors.iter().position(broken) {
        errors.remove(i);
    }
    if !errors.is_empty() {
        return Err(format!("the console: {errors:?}"));
    }
    let asked = fake.asked()?;
    let missing = |a: &&Value| {
        let path = a["what"].as_str().unwrap_or_default();
        let key = path.split_once("/result.zarr/").map(|(_, key)| key);
        key.is_some_and(|key| !ready.join(key).exists() && !OPTIONAL.contains(&key))
    };
    if let Some(asked) = asked.iter().find(missing) {
        return Err(format!(
            "what is not there should not be asked for: {asked}"
        ));
    }
    let posts: Vec<&Value> = asked
        .iter()
        .filter(|a| a["what"].as_str().is_some_and(|w| w.starts_with("POST")))
        .collect();
    let [post] = posts.as_slice() else {
        return Err(format!("one run should be asked for: {posts:?}"));
    };
    let body: Value = serde_json::from_str(post["body"].as_str().unwrap_or_default())
        .map_err(|e| e.to_string())?;
    let want = json!({ "type": "run_request", "study": "s/a.json", "out": body["out"] });
    let out = body["out"].as_str().unwrap_or_default();
    if body != want || !out.starts_with("runs/") {
        return Err(format!("the path alone should be sent: {body}"));
    }
    for asked in &asked {
        let headers = asked["headers"].as_str().unwrap_or_default();
        let headers = headers.to_ascii_lowercase();
        let is_preflight = asked["what"]
            .as_str()
            .is_some_and(|w| w.starts_with("OPTIONS"));
        if headers.contains("cookie:") || (!is_preflight && !headers.contains(TOKEN)) {
            return Err(format!("the token and no cookie should be sent: {asked}"));
        }
    }
    Ok(())
}

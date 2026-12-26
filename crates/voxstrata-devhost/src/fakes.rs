//! Stand-ins of the programs Studio starts, for tests: small binaries of this crate, each led by a
//! script (`fake.json`) that lies beside it. A test gets one with [`simulator`] (or [`binary`]) in
//! a folder of its own, so tests that run at once do not share a script.
//!
//! # The script of the simulator
//!
//! `fake-voxstrata` stands in for `voxstrata`. Every key may be left out; one it does not know
//! ends it with code 2.
//!
//! | Key | Meaning |
//! | --- | --- |
//! | `version` | what `--version` says after its name (`0.0.0`) |
//! | `name` | the name `--version` says (`voxstrata`) |
//! | `version_ms` | how long it waits before `--version` says anything (0) |
//! | `version_error` | a text `--version` writes to stderr in place of the version; it ends with code 127 then, as a program that lacks a library |
//! | `lines` | the lines written to stdout first, at once |
//! | `frames` | a folder: `run` copies its folders `0`, `1`, ... one after the other into `<out>/result.zarr`, `mesh` copies `0` into `<out>` |
//! | `half_until` | a file: the first `zarr.json` of a `run`, or the `mesh.json` of a `mesh`, is there cut in half until this file is, and whole then |
//! | `gates` | the start of the names of files: frame `i` of a `run` is copied once the file `<gates>i` is there, and what comes after the last frame waits for the file of the next number |
//! | `step_ms` | how long it waits after its lines and again after each frame (0) |
//! | `stderr` | a text written to stderr at the end |
//! | `exit` | the code it ends with (0) |
//! | `ignore_sigterm` | whether SIGTERM does nothing to it (Unix) |
//! | `child` | whether it starts a child that outlives it, with its stdout and in its process group |
//! | `record` | a file that gets its arguments: a JSON list of texts, a line for each start |
//! | `pids` | a file that gets the number of its process, a line for each start |
//!
//! In a line `{pid}` is the number of its process and `{child}` that of its child. The child ends
//! by itself after [`CHILD_LIVES`], so a test that fails leaves nothing for long.
//!
//! # The script of the model editor's service
//!
//! `fake-compose` ([`compose_binary`]) stands in for `python -m voxstrata_models.compose`. It
//! takes the arguments of its `serve`, prints the line of the real one (`Serving <root> on
//! http://<host>:<port>`) and answers until it is ended. Its script has the keys `lines`,
//! `stderr`, `child`, `record` and `pids` of the simulator's, those of the answers
//! ([`crate::compose`]) and these:
//!
//! | Key | Meaning |
//! | --- | --- |
//! | `exit` | the code it ends with at once, without listening |
//! | `exit_until` | a file: it ends with `exit` once this file is there, and not before |
//! | `silent` | whether it neither listens nor prints its line, and does not end (for [`CHILD_LIVES`] at the most) |

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::Value;

/// The name of the script beside a fake.
pub const SCRIPT: &str = "fake.json";

/// How long the child of a fake lives when nothing ends it.
pub const CHILD_LIVES: Duration = Duration::from_secs(120);

/// A fake `voxstrata` in the folder `dir`, led by `script` (the module says what it holds): its
/// path.
pub fn simulator(script: &Value, dir: &Path) -> PathBuf {
    binary("fake-voxstrata", script, dir)
}

/// A fake of the model editor's service in the folder `dir`, led by `script` (the module says what
/// it holds): its path.
pub fn compose_binary(script: &Value, dir: &Path) -> PathBuf {
    binary("fake-compose", script, dir)
}

/// The binary `name` of this crate in the folder `dir`, with `script` beside it: its path. A
/// second call for the same folder gives it another script. Panics where it cannot be made, as a
/// test should.
pub fn binary(name: &str, script: &Value, dir: &Path) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let program = dir.join(&file);
    // Another cargo may put the binary in its place again (removing it first) between the build
    // here and the link: then it is asked for again.
    let mut tries = 0;
    while !program.exists() {
        let from = built(name, tries > 0);
        match put(&from, &program) {
            Ok(()) => break,
            Err(e) if tries == 5 => {
                panic!("{} does not get to {}: {e}", from.display(), dir.display())
            }
            Err(_) => tries += 1,
        }
    }
    let path = dir.join(SCRIPT);
    std::fs::write(&path, script.to_string()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    program
}

/// Link `from` as `to`, or copy it where the two are on different disks.
fn put(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    copy(from, to)
}

/// Copy a program with a process of its own. A file that is open for writing cannot be started
/// ("text file busy"), and a child another thread of this process starts meanwhile would hold
/// this process's open files for a moment.
#[cfg(unix)]
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    let copied = Command::new("cp").arg(from).arg(to).output()?;
    if copied.status.success() {
        return Ok(());
    }
    let _ = std::fs::remove_file(to);
    Err(std::io::Error::other(
        String::from_utf8_lossy(&copied.stderr).into_owned(),
    ))
}

/// Copy a program.
#[cfg(not(unix))]
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::copy(from, to).map(drop)
}

/// Where cargo built the binary `name`. Each process of tests asks cargo once (and `again`), which
/// builds it the first time only. Cargo itself lets one build at a time into a target folder,
/// and does not hold it while tests run; it says where the binary is, whatever that folder.
fn built(name: &str, again: bool) -> PathBuf {
    static BUILT: Mutex<Option<HashMap<String, PathBuf>>> = Mutex::new(None);
    // (held during the build: the other threads wait for it instead of starting their own)
    let mut built = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
    let built = built.get_or_insert_default();
    if !again && let Some(path) = built.get(name) {
        return path.clone();
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(cargo)
        .args(["build", "--quiet", "--locked", "--message-format", "json"])
        .args(["-p", "voxstrata-devhost", "--bin", name])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("cargo does not start: {e}"));
    let said = String::from_utf8_lossy(&out.stdout);
    let path = said
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|m| m["target"]["name"] == name)
        .find_map(|m| m["executable"].as_str().map(PathBuf::from));
    match path {
        Some(path) if out.status.success() => {
            built.insert(name.to_owned(), path.clone());
            path
        }
        _ => panic!(
            "cargo did not build {name}: {}\n{said}{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ),
    }
}

// What the binaries of the fakes share.

/// Set for the child of a fake: it only lives.
const CHILD: &str = "VOXSTRATA_FAKE_CHILD";

/// Whether this process is the child of a fake; it has lived its time then.
pub fn lived_as_child() -> bool {
    let child = std::env::var_os(CHILD).is_some();
    if child {
        std::thread::sleep(CHILD_LIVES);
    }
    child
}

/// The script at `path`, which has none but `keys`.
pub fn script(path: &Path, keys: &[&str]) -> Result<Value, String> {
    let said = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let text = std::fs::read_to_string(path).map_err(|e| said(&e))?;
    let script: Value = serde_json::from_str(&text).map_err(|e| said(&e))?;
    let has = script.as_object().ok_or_else(|| said(&"not an object"))?;
    match has.keys().find(|key| !keys.contains(&key.as_str())) {
        Some(key) => Err(said(&format!("does not know {key:?}"))),
        None => Ok(script),
    }
}

/// The arguments of this process, noted with its number in the files of `dir` that `record` and
/// `pids` of `script` name.
pub fn noted_start(script: &Value, dir: &Path) -> Result<Vec<String>, String> {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    for (key, line) in [
        ("record", Value::from(&args[..]).to_string()),
        ("pids", std::process::id().to_string()),
    ] {
        if let Some(file) = script[key].as_str() {
            append(&dir.join(file), &line).map_err(|e| format!("{file}: {e}"))?;
        }
    }
    Ok(args)
}

/// Write `line` at the end of the file at `path`.
fn append(path: &Path, line: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(format!("{line}\n").as_bytes())
}

/// Start the child `script` asks for, this `program` again, and write the script's lines to stdout.
pub fn say_lines(script: &Value, program: &Path) -> Result<(), String> {
    let child = if script["child"] == true {
        let child = Command::new(program)
            .env(CHILD, "1")
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("its child: {e}"))?;
        child.id().to_string()
    } else {
        String::new()
    };
    let pid = std::process::id().to_string();
    let mut stdout = std::io::stdout().lock();
    for line in script["lines"].as_array().into_iter().flatten() {
        let line = line.as_str().ok_or("\"lines\" holds texts")?;
        let line = line.replace("{pid}", &pid).replace("{child}", &child);
        writeln!(stdout, "{line}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Wait until the file at `path` is there. (Not for ever: a test that failed makes none.)
pub fn wait_for(path: &Path) -> Result<(), String> {
    let started = std::time::Instant::now();
    while !path.exists() {
        if started.elapsed() > CHILD_LIVES {
            return Err(format!("{} did not come", path.display()));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

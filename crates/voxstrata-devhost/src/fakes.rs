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

use std::collections::HashMap;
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

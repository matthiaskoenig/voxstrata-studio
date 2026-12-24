//! A stand-in of `voxstrata` for tests, led by the script beside it (`voxstrata_devhost::fakes`
//! says what that holds).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;

use serde_json::Value;
use voxstrata_devhost::fakes::{CHILD_LIVES, SCRIPT};

/// The keys a script may have.
const KEYS: [&str; 15] = [
    "version",
    "name",
    "version_ms",
    "version_error",
    "lines",
    "frames",
    "half_until",
    "gates",
    "step_ms",
    "exit",
    "stderr",
    "ignore_sigterm",
    "child",
    "record",
    "pids",
];

/// Set for the fake's child: it only lives.
const CHILD: &str = "FAKE_VOXSTRATA_CHILD";

/// Set once SIGTERM is ignored.
#[cfg(unix)]
const DEAF: &str = "FAKE_VOXSTRATA_DEAF";

fn main() -> ExitCode {
    if std::env::var_os(CHILD).is_some() {
        std::thread::sleep(CHILD_LIVES);
        return ExitCode::SUCCESS;
    }
    match play() {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("fake-voxstrata: {e}");
            ExitCode::from(2)
        }
    }
}

/// Do what the script says; the code to end with.
fn play() -> Result<u8, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = program.parent().unwrap_or(Path::new("."));
    let script = script(&dir.join(SCRIPT))?;
    #[cfg(unix)]
    if script["ignore_sigterm"] == true && std::env::var_os(DEAF).is_none() {
        return Err(ignoring_sigterm(&program));
    }
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let pid = std::process::id().to_string();
    for (key, line) in [
        ("record", Value::from(&args[..]).to_string()),
        ("pids", pid.clone()),
    ] {
        if let Some(file) = script[key].as_str() {
            append(&dir.join(file), &line).map_err(|e| format!("{file}: {e}"))?;
        }
    }
    if args.iter().any(|a| a == "--version") {
        return Ok(version(&script));
    }
    let child = if script["child"] == true {
        let child = Command::new(&program)
            .env(CHILD, "1")
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("its child: {e}"))?;
        child.id().to_string()
    } else {
        String::new()
    };
    {
        let mut stdout = std::io::stdout().lock();
        for line in script["lines"].as_array().into_iter().flatten() {
            let line = line.as_str().ok_or("\"lines\" holds texts")?;
            let line = line.replace("{pid}", &pid).replace("{child}", &child);
            writeln!(stdout, "{line}").map_err(|e| e.to_string())?;
        }
    }
    let step = Duration::from_millis(script["step_ms"].as_u64().unwrap_or(0));
    std::thread::sleep(step);
    if let Some(frames) = script["frames"].as_str() {
        let frames = dir.join(frames);
        let out = out(&args)?;
        match args.first().map(String::as_str) {
            Some("run") => {
                if let Some(whole) = script["half_until"].as_str() {
                    let (from, to) = (frames.join("0"), out.join("result.zarr"));
                    half(&from, &to, "zarr.json", &dir.join(whole))?;
                }
                for i in 0.. {
                    if let Some(gates) = script["gates"].as_str() {
                        wait_for(&dir.join(format!("{gates}{i}")))?;
                    }
                    let frame = frames.join(i.to_string());
                    if !frame.is_dir() {
                        break;
                    }
                    copy(&frame, &out.join("result.zarr"))?;
                    std::thread::sleep(step);
                }
            }
            Some("mesh") => {
                let from = frames.join("0");
                if let Some(whole) = script["half_until"].as_str() {
                    half(&from, &out, "mesh.json", &dir.join(whole))?;
                }
                copy(&from, &out)?;
                std::thread::sleep(step);
            }
            _ => return Err(format!("knows run and mesh, not {args:?}")),
        }
    }
    if let Some(text) = script["stderr"].as_str() {
        eprintln!("{text}");
    }
    let exit = script["exit"].as_u64().unwrap_or(0);
    u8::try_from(exit).map_err(|_| format!("\"exit\" is at most 255, not {exit}"))
}

/// Say the version, or what is said in its place; the code to end with.
fn version(script: &Value) -> u8 {
    let wait = script["version_ms"].as_u64().unwrap_or(0);
    std::thread::sleep(Duration::from_millis(wait));
    if let Some(error) = script["version_error"].as_str() {
        eprintln!("{error}");
        return 127;
    }
    let said = |key: &str, or: &'static str| script[key].as_str().unwrap_or(or).to_owned();
    println!("{} {}", said("name", "voxstrata"), said("version", "0.0.0"));
    0
}

/// Write `line` at the end of the file at `path`.
fn append(path: &Path, line: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(format!("{line}\n").as_bytes())
}

/// The script at `path`, its keys known.
fn script(path: &Path) -> Result<Value, String> {
    let said = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let text = std::fs::read_to_string(path).map_err(|e| said(&e))?;
    let script: Value = serde_json::from_str(&text).map_err(|e| said(&e))?;
    let keys = script.as_object().ok_or_else(|| said(&"not an object"))?;
    match keys.keys().find(|key| !KEYS.contains(&key.as_str())) {
        Some(key) => Err(said(&format!("does not know {key:?}"))),
        None => Ok(script),
    }
}

/// Start this program again in this process with SIGTERM ignored, which a program started keeps
/// (a shell sets it: Rust has no safe call for it). Returns only when that failed: why.
#[cfg(unix)]
fn ignoring_sigterm(program: &Path) -> String {
    use std::os::unix::process::CommandExt;
    let failed = Command::new("sh")
        .args(["-c", "trap '' TERM; exec \"$0\" \"$@\""])
        .arg(program)
        .args(std::env::args_os().skip(1))
        .env(DEAF, "1")
        .exec();
    format!("sh: {failed}")
}

/// The folder after `--out`.
fn out(args: &[String]) -> Result<PathBuf, String> {
    args.iter()
        .position(|a| a == "--out")
        .and_then(|at| args.get(at + 1))
        .map(PathBuf::from)
        .ok_or_else(|| "needs --out".to_owned())
}

/// Write the first half of the file `name` of the folder `from` into `to` and wait until the file
/// `whole` is there.
fn half(from: &Path, to: &Path, name: &str, whole: &Path) -> Result<(), String> {
    let root = std::fs::read(from.join(name)).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(to)
        .and_then(|()| std::fs::write(to.join(name), &root[..root.len() / 2]))
        .map_err(|e| format!("{}: {e}", to.display()))?;
    wait_for(whole)
}

/// Wait until the file at `path` is there. (Not for ever: a test that failed makes none.)
fn wait_for(path: &Path) -> Result<(), String> {
    let started = std::time::Instant::now();
    while !path.exists() {
        if started.elapsed() > CHILD_LIVES {
            return Err(format!("{} did not come", path.display()));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

/// Copy the content of the folder `from` into `to`, over what is there. The folders in it come
/// before its files, so a store's `zarr.json` comes after the chunks it tells of, and each file
/// appears whole: who follows the store sees no half of one.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let said = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(to).map_err(|e| said(to, e))?;
    let entries = std::fs::read_dir(from)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|e| said(from, e))?;
    let (folders, files): (Vec<_>, Vec<_>) = entries.iter().partition(|e| e.path().is_dir());
    for folder in folders {
        copy(&folder.path(), &to.join(folder.file_name()))?;
    }
    for file in files {
        let whole = to.join(file.file_name());
        let part = to.join(".fake-part");
        std::fs::copy(file.path(), &part).map_err(|e| said(&part, e))?;
        std::fs::rename(&part, &whole).map_err(|e| said(&whole, e))?;
    }
    Ok(())
}

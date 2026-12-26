//! A stand-in of `python -m voxstrata_models.compose serve` for tests, led by the script beside it
//! (`voxstrata_devhost::fakes` says what that holds).

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use serde_json::Value;
use voxstrata_devhost::compose::{self, FakeCompose};
use voxstrata_devhost::fakes::{self, CHILD_LIVES, SCRIPT};

/// The keys a script may have beside those of the answers.
const KEYS: [&str; 8] = [
    "lines",
    "stderr",
    "child",
    "record",
    "pids",
    "exit",
    "exit_until",
    "silent",
];

/// The options of the real service; each takes a value.
const OPTIONS: [&str; 7] = [
    "--simulator",
    "--vessels",
    "--results",
    "--studio",
    "--root",
    "--host",
    "--port",
];

fn main() -> ExitCode {
    if fakes::lived_as_child() {
        return ExitCode::SUCCESS;
    }
    match play() {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("fake-compose: {e}");
            ExitCode::from(2)
        }
    }
}

/// Do what the script says; the code to end with.
fn play() -> Result<u8, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = program.parent().unwrap_or(Path::new("."));
    let script = fakes::script(&dir.join(SCRIPT), &[&KEYS[..], &compose::KEYS].concat())?;
    let args = fakes::noted_start(&script, dir)?;
    let options = options(&args)?;
    let option = |name: &str, or: &'static str| {
        let given = options.iter().rev().find(|(option, _)| *option == name);
        given.map_or(or, |(_, value)| *value)
    };
    fakes::say_lines(&script, &program)?;
    if let Some(text) = script["stderr"].as_str() {
        eprintln!("{text}");
    }
    if let Some(code) = script["exit"].as_u64() {
        if let Some(file) = script["exit_until"].as_str() {
            fakes::wait_for(&dir.join(file))?;
        }
        return u8::try_from(code).map_err(|_| format!("\"exit\" is at most 255, not {code}"));
    }
    if script["silent"] == true {
        std::thread::sleep(CHILD_LIVES);
        return Ok(0);
    }
    let port = option("--port", "8765");
    let port = port.parse().map_err(|e| format!("--port {port}: {e}"))?;
    let served = FakeCompose::bind(&script, option("--host", "127.0.0.1"), port)
        .map_err(|e| e.to_string())?;
    let root = option("--root", ".");
    let mut stdout = std::io::stdout();
    writeln!(stdout, "Serving {root} on {}", served.address)
        .and_then(|()| stdout.flush())
        .map_err(|e| e.to_string())?;
    // (it serves on its own threads until it is ended)
    for _ in &served.asked {}
    Ok(0)
}

/// The options of `serve` in `args`, each with its value.
fn options(args: &[String]) -> Result<Vec<(&str, &str)>, String> {
    let Some((command, rest)) = args.split_first() else {
        return Err("needs a command".to_owned());
    };
    if command != "serve" {
        return Err(format!("knows serve, not {}", Value::from(command.clone())));
    }
    rest.chunks(2)
        .map(|option| match option {
            [name, value] if OPTIONS.contains(&name.as_str()) => Ok((&name[..], &value[..])),
            [name, _] => Err(format!("does not know {name}")),
            _ => Err(format!("{} needs a value", option[0])),
        })
        .collect()
}

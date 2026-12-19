//! `cargo xtask <task>`: checks of the workspace that are not tests of one crate.

mod deps;

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let task = std::env::args().nth(1).unwrap_or_default();
    match task.as_str() {
        "check-deps" => check_deps(),
        _ => {
            eprintln!("usage: cargo xtask check-deps");
            ExitCode::from(2)
        }
    }
}

fn check_deps() -> ExitCode {
    let out = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .expect("cargo metadata runs");
    if !out.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&out.stderr));
        return ExitCode::FAILURE;
    }
    let metadata: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("cargo metadata prints JSON");
    let violations = deps::violations(&metadata);
    if violations.is_empty() {
        println!("dependency direction: ok");
        ExitCode::SUCCESS
    } else {
        for v in &violations {
            eprintln!("forbidden: {v}");
        }
        ExitCode::FAILURE
    }
}

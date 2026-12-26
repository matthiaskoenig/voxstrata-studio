//! `cargo xtask <task>`: checks of the workspace that are not tests of one crate, and the web
//! build.

mod address;
mod bundle;
mod deps;
mod examples;
mod pictures;
mod retried;
mod web;
mod web_e2e;

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let task = std::env::args().nth(1).unwrap_or_default();
    match task.as_str() {
        "check-deps" => check_deps(),
        "examples" => examples::examples(&std::env::args().skip(2).collect::<Vec<_>>()),
        "pictures" => pictures::pictures(&std::env::args().skip(2).collect::<Vec<_>>()),
        "tests" => retried::tests(&std::env::args().skip(2).collect::<Vec<_>>()),
        "web" => web::web(&std::env::args().skip(2).collect::<Vec<_>>()),
        "web-e2e" => web_e2e::web_e2e(&std::env::args().skip(2).collect::<Vec<_>>()),
        _ => {
            eprintln!(
                "usage: cargo xtask check-deps | {} | {} | {} | web [--serve <port>] | web-e2e [element [<name>] | run [<name>] | builder [<name>] | hcc [<name>]]",
                examples::USAGE,
                pictures::USAGE,
                retried::USAGE
            );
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
    let mut violations = deps::violations(&metadata);
    if violations.is_empty() {
        println!("dependency direction: ok");
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let address = address::violations(&root);
    if address.is_empty() {
        println!("the element never reaches the page's address: ok");
    }
    violations.extend(address);
    if violations.is_empty() {
        ExitCode::SUCCESS
    } else {
        for v in &violations {
            eprintln!("forbidden: {v}");
        }
        ExitCode::FAILURE
    }
}

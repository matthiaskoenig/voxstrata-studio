//! `cargo xtask tests`: `cargo test` of the whole workspace, and once more each test program that
//! died of an access violation. For Windows in CI: the tests draw on WARP there, a software
//! rasterizer (`ci/windows/warp.ps1`), and a test program dies in it now and then before one of
//! its tests has ended. The workspace has no `unsafe` code, so such a death is none of a test. A
//! test that fails is not run again, and neither is a program that died twice.

use std::io::{BufRead, BufReader};
use std::process::{Command, ExitCode, Stdio};

/// What `cargo xtask tests` takes.
pub(crate) const USAGE: &str = "tests [<arguments of cargo test>...]";

/// How Windows names the death that is run again.
const DIED: &str = "STATUS_ACCESS_VIOLATION";

/// What cargo said of the test programs that did not pass.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Failed {
    /// The arguments that run each again (`-p <package> --test <name>`), in the order they failed.
    programs: Vec<String>,
    /// Those of them that died of an access violation.
    died: Vec<String>,
}

impl Failed {
    /// Take in the next `line` of what cargo writes.
    pub(crate) fn hear(&mut self, line: &str) {
        const AGAIN: &str = "test failed, to rerun pass `";
        if let Some((_, rest)) = line.split_once(AGAIN) {
            if let Some((program, _)) = rest.split_once('`') {
                self.programs.push(program.to_owned());
            }
            return;
        }
        // (the reason follows the program it is of, before the next program)
        if line.contains(DIED)
            && let Some(last) = self.programs.last()
            && !self.died.contains(last)
        {
            self.died.push(last.clone());
        }
    }

    /// The programs to run once more: all that did not pass, where each of them died. None
    /// where a test failed, or where cargo named no program (the build failed).
    pub(crate) fn again(&self) -> Option<&[String]> {
        let all = self
            .programs
            .iter()
            .all(|program| self.died.contains(program));
        (all && !self.died.is_empty()).then_some(&self.died[..])
    }
}

pub(crate) fn tests(rest: &[String]) -> ExitCode {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut all = Command::new(&cargo);
    all.args(["test", "--workspace", "--locked", "--no-fail-fast"]);
    all.args(rest);
    let (passed, failed) = heard(all);
    if passed {
        return ExitCode::SUCCESS;
    }
    let Some(again) = failed.again() else {
        return ExitCode::FAILURE;
    };
    for program in again {
        eprintln!("xtask tests: `{program}` died of an access violation. It is run once more.");
        let mut one = Command::new(&cargo);
        // (of the workspace as before, so that it is the same program, built once: the
        // programs of that name of the other packages run with it)
        one.args(["test", "--workspace", "--locked"]);
        one.args(target(program));
        one.args(rest);
        if !heard(one).0 {
            eprintln!("xtask tests: `{program}` did not pass the second time either.");
            return ExitCode::FAILURE;
        }
    }
    eprintln!(
        "xtask tests: every test passed; {} test program(s) died once and passed when run again: {}",
        again.len(),
        again.join(", ")
    );
    ExitCode::SUCCESS
}

/// What names the target in the arguments that run `program` again: all but its package.
fn target(program: &str) -> Vec<&str> {
    let mut words = program.split(' ').filter(|word| !word.is_empty());
    let mut target = Vec::new();
    while let Some(word) = words.next() {
        if word == "-p" || word == "--package" {
            words.next();
        } else {
            target.push(word);
        }
    }
    target
}

/// Run `command` with what it writes passed on: whether it passed, and what it said of the
/// programs that did not.
fn heard(mut command: Command) -> (bool, Failed) {
    let mut failed = Failed::default();
    let mut child = command
        .stderr(Stdio::piped())
        .spawn()
        .expect("cargo test starts");
    let said = child.stderr.take().expect("its errors are piped");
    for line in BufReader::new(said).split(b'\n') {
        let Ok(line) = line else { break };
        let line = String::from_utf8_lossy(&line);
        eprintln!("{}", line.trim_end_matches('\r'));
        failed.hear(&line);
    }
    let passed = child.wait().is_ok_and(|status| status.success());
    (passed, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(lines: &[&str]) -> Failed {
        let mut failed = Failed::default();
        lines.iter().for_each(|line| failed.hear(line));
        failed
    }

    const BUILDER: &str = "\u{1b}[1m\u{1b}[91merror\u{1b}[0m: test failed, to rerun pass `-p voxstrata-studio --test builder`";
    const VIOLATION: &str = "  process didn't exit successfully: `D:\\a\\builder-0c18.exe` (exit code: 0xc0000005, STATUS_ACCESS_VIOLATION)";

    #[test]
    fn a_program_that_died_is_run_again() {
        let failed = heard(&[
            "     Running tests\\builder.rs (target\\debug\\builder-0c18.exe)",
            BUILDER,
            "",
            "Caused by:",
            VIOLATION,
            "note: test exited abnormally; to see the full output pass --no-capture to the harness.",
            "error: 1 target failed:",
            "    `-p voxstrata-studio --test builder`",
        ]);
        assert_eq!(
            failed.again(),
            Some(&["-p voxstrata-studio --test builder".to_owned()][..])
        );
    }

    #[test]
    fn a_test_that_failed_is_not_run_again_and_takes_the_died_with_it() {
        let mesh = "error: test failed, to rerun pass `-p voxstrata-compute --test mesh`";
        assert_eq!(heard(&[mesh]).again(), None);
        assert_eq!(
            heard(&[mesh, BUILDER, "Caused by:", VIOLATION]).again(),
            None
        );
        // the reason is of the program before it alone
        assert_eq!(
            heard(&[BUILDER, "Caused by:", VIOLATION, mesh]).again(),
            None
        );
    }

    #[test]
    fn a_build_that_failed_is_not_run_again() {
        let lines = [
            "error[E0433]: cannot find module",
            "error: could not compile `x`",
        ];
        assert_eq!(heard(&lines).again(), None);
        assert_eq!(heard(&[]).again(), None);
        // a death that no program is named for
        assert_eq!(heard(&[VIOLATION]).again(), None);
    }

    #[test]
    fn a_program_is_run_again_by_its_target_in_the_whole_workspace() {
        assert_eq!(
            target("-p voxstrata-studio --test builder"),
            ["--test", "builder"]
        );
        assert_eq!(target("-p voxstrata-studio --lib"), ["--lib"]);
        assert_eq!(target("--package xtask --bin xtask"), ["--bin", "xtask"]);
    }

    #[test]
    fn another_death_is_not_run_again() {
        let stack = "  process didn't exit successfully: `x.exe` (exit code: 0xc00000fd, STATUS_STACK_OVERFLOW)";
        assert_eq!(heard(&[BUILDER, "Caused by:", stack]).again(), None);
    }
}

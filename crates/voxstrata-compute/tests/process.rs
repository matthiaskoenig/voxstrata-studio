//! Supervised processes: what they say, each way they end, and that nothing of them stays.
//! Each test checks that the process group of what it started is empty in the end.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::time::Duration;

use serde_json::json;
use supervised::*;
use voxstrata_compute::process::{Ended, KEPT_LINES, Launch, StartError, Stream};

/// How long the fakes of these tests live when nothing ends them: longer than a test waits, and
/// not for long after one that failed.
const LIVES_MS: u64 = 90_000;

/// A time to kill after which no test reaches.
const NEVER: Duration = Duration::from_secs(100);

#[test]
fn lines_come_as_they_are_written_and_the_end_follows_them() {
    // one that lives on: its lines are here before it ends
    let mut fake = Watched::fake(
        &json!({"lines": ["{pid}", "one", "two"], "step_ms": LIVES_MS}),
        NEVER,
    );
    fake.until("two", |events| lines(events).last() == Some(&"two"));
    assert!(fake.process.running());
    assert_eq!(lines(&fake.events)[1..], ["one", "two"]);
    #[cfg(unix)]
    let group = fake.numbers()[0];
    fake.process.stop();
    assert_eq!(fake.end(), Ended::Stopped);
    #[cfg(unix)]
    nothing_is_left_of(group);
    // one that ends by itself: with its code, after all it said
    let mut fake = Watched::fake(
        &json!({"lines": ["{pid}", "one"], "stderr": "why\nit failed", "exit": 3}),
        NEVER,
    );
    assert_eq!(fake.end(), Ended::Code(3));
    assert_eq!(lines_of(&fake.events, Stream::Stdout)[1..], ["one"]);
    assert_eq!(lines_of(&fake.events, Stream::Stderr), ["why", "it failed"]);
    #[cfg(unix)]
    nothing_is_left_of(fake.numbers()[0]);
    // nothing comes after the end
    fake.process.wait();
    assert_eq!(fake.process.take(), []);
}

#[test]
fn stopping_twice_or_after_the_end_does_nothing() {
    let mut fake = Watched::fake(&json!({"lines": ["{pid}"], "step_ms": LIVES_MS}), NEVER);
    let _number = fake.numbers()[0];
    fake.process.stop();
    fake.process.stop();
    assert_eq!(fake.end(), Ended::Stopped);
    fake.process.stop();
    fake.process.wait();
    assert_eq!(fake.process.take(), []);
    #[cfg(unix)]
    nothing_is_left_of(_number);
    // one that ended by itself keeps how it did
    let mut fake = Watched::fake(&json!({"lines": ["{pid}"], "exit": 4}), NEVER);
    fake.process.wait();
    fake.process.stop();
    assert_eq!(fake.end(), Ended::Code(4));
    #[cfg(unix)]
    nothing_is_left_of(fake.numbers()[0]);
}

#[test]
fn a_child_that_writes_without_end_does_not_fill_the_memory() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log.txt");
    let written = 3 * KEPT_LINES;
    let said: Vec<String> = (1..written).map(|i| format!("line {i}")).collect();
    // (its number last: the first lines are let go)
    let script = [&said[..], &["{pid}".to_owned()]].concat();
    let program =
        voxstrata_devhost::fakes::simulator(&json!({"lines": script, "exit": 1}), dir.path());
    let mut fake = Watched::start(Launch {
        log: Some(log.clone()),
        ..launch(program, &["run"])
    });
    // nobody takes them while it writes: the newest are kept, and the end
    fake.process.wait();
    assert_eq!(fake.end(), Ended::Code(1));
    let kept = lines(&fake.events);
    let (pid, kept) = kept.split_last().unwrap();
    assert_eq!(*kept, said[written - KEPT_LINES..]);
    // the log has all
    let logged = std::fs::read_to_string(&log).unwrap();
    let all = said.iter().map(String::as_str).chain([*pid]);
    assert!(logged.lines().eq(all));
    #[cfg(unix)]
    nothing_is_left_of(pid.parse().unwrap());
}

#[test]
fn a_missing_program_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-such-program");
    let Err(error) = Watched::try_start(launch(&missing, &[])) else {
        panic!("it started")
    };
    assert!(matches!(&error, StartError::Program { program, .. } if *program == missing));
    assert!(
        error.to_string().contains(&missing.display().to_string()),
        "{error}"
    );
    // a folder that is not there is not taken for the program
    let folder = dir.path().join("no-such-folder");
    let Err(error) = Watched::try_start(Launch {
        dir: Some(folder.clone()),
        ..launch(std::env::current_exe().unwrap(), &["--list"])
    }) else {
        panic!("it started")
    };
    assert!(matches!(&error, StartError::Folder(at) if *at == folder));
    // nor a log that cannot be written
    let log = folder.join("log.txt");
    let Err(error) = Watched::try_start(Launch {
        log: Some(log.clone()),
        ..launch(std::env::current_exe().unwrap(), &["--list"])
    }) else {
        panic!("it started")
    };
    assert!(matches!(&error, StartError::Log { log: at, .. } if *at == log));
}

#[test]
fn a_process_runs_in_its_folder_with_its_arguments() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("frames/0")).unwrap();
    std::fs::write(dir.path().join("frames/0/zarr.json"), "a store").unwrap();
    let program = voxstrata_devhost::fakes::simulator(
        &json!({"lines": ["{pid}"], "frames": "frames"}),
        dir.path(),
    );
    let work = dir.path().join("work");
    std::fs::create_dir(&work).unwrap();
    let mut fake = Watched::start(Launch {
        dir: Some(work.clone()),
        ..launch(program, &["run", "study.json", "--out", "an out"])
    });
    assert_eq!(fake.end(), Ended::Code(0));
    assert!(work.join("an out/result.zarr/zarr.json").is_file());
    #[cfg(unix)]
    nothing_is_left_of(fake.numbers()[0]);
}

/// Windows has no signals and no groups here: the process is killed.
#[cfg(windows)]
#[test]
fn a_stopped_child_is_killed() {
    let mut fake = Watched::fake(&json!({"lines": ["{pid}"], "step_ms": LIVES_MS}), NEVER);
    fake.numbers();
    fake.process.stop();
    assert_eq!(fake.end(), Ended::Stopped);
}

#[cfg(unix)]
mod unix {
    use std::time::Instant;

    use super::*;
    use voxstrata_compute::process::LINE_LIMIT;

    #[test]
    fn a_stopped_child_ends_by_the_first_signal() {
        // (it would be killed only after longer than the test waits)
        let mut fake = Watched::fake(&json!({"lines": ["{pid}"], "step_ms": LIVES_MS}), NEVER);
        let group = fake.numbers()[0];
        fake.process.stop();
        assert_eq!(fake.end(), Ended::Stopped);
        nothing_is_left_of(group);
    }

    #[test]
    fn a_child_that_ignores_the_first_signal_is_killed() {
        let kill_after = Duration::from_millis(200);
        let mut fake = Watched::fake(
            &json!({"lines": ["{pid}"], "step_ms": LIVES_MS, "ignore_sigterm": true}),
            kill_after,
        );
        let group = fake.numbers()[0];
        let stopped = Instant::now();
        fake.process.stop();
        assert_eq!(fake.end(), Ended::Stopped);
        assert!(stopped.elapsed() >= kill_after, "the first signal ended it");
        nothing_is_left_of(group);
    }

    #[test]
    fn a_group_is_ended_with_its_grandchildren() {
        // the leader ends by itself and leaves a child, which holds its stdout open
        let script = json!({"lines": ["{pid} {child}"], "child": true, "exit": 5});
        let mut fake = Watched::fake(&script, NEVER);
        assert_eq!(fake.end(), Ended::Code(5));
        let numbers = fake.numbers();
        assert_eq!(numbers.len(), 2, "it started a child");
        nothing_is_left_of(numbers[0]);
        // stopped: both obey
        let script = json!({"lines": ["{pid} {child}"], "child": true, "step_ms": LIVES_MS});
        let mut fake = Watched::fake(&script, NEVER);
        let group = fake.numbers()[0];
        leads_a_group(group);
        fake.process.stop();
        assert_eq!(fake.end(), Ended::Stopped);
        nothing_is_left_of(group);
        // stopped, and neither obeys
        let script = json!({
            "lines": ["{pid} {child}"], "child": true, "step_ms": LIVES_MS, "ignore_sigterm": true,
        });
        let mut fake = Watched::fake(&script, Duration::from_millis(200));
        let group = fake.numbers()[0];
        leads_a_group(group);
        fake.process.stop();
        assert_eq!(fake.end(), Ended::Stopped);
        nothing_is_left_of(group);
        // stopped: the leader obeys, its child does not
        let mut left = Watched::start(shell(
            "(trap '' TERM; echo $$; exec sleep 60) & trap 'exit 0' TERM; wait",
        ));
        let group = left.numbers()[0];
        left.process.stop();
        assert_eq!(left.end(), Ended::Stopped);
        nothing_is_left_of(group);
    }

    #[test]
    fn dropping_a_process_returns_at_once_and_leaves_nothing_running() {
        let kill_after = Duration::from_secs(2);
        for deaf in [false, true] {
            let mut fake = Watched::fake(
                &json!({
                    "lines": ["{pid} {child}"],
                    "child": true,
                    "step_ms": LIVES_MS,
                    "ignore_sigterm": deaf,
                }),
                kill_after,
            );
            let group = fake.numbers()[0];
            leads_a_group(group);
            let Watched { process, .. } = fake;
            let dropped = Instant::now();
            drop(process);
            assert!(dropped.elapsed() < kill_after, "the drop waited");
            nothing_is_left_of(group);
        }
    }

    #[test]
    fn a_child_ended_by_a_signal_says_which() {
        let mut child = Watched::start(shell("echo $$; kill -KILL $$"));
        assert_eq!(child.end(), Ended::Signal(9));
        nothing_is_left_of(child.numbers()[0]);
    }

    #[test]
    fn a_program_that_may_not_be_run_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("a-text");
        std::fs::write(&program, "no program").unwrap();
        let Err(error) = Watched::try_start(launch(&program, &[])) else {
            panic!("it started")
        };
        assert!(matches!(&error, StartError::Program { program: at, .. } if *at == program));
        assert!(
            error.to_string().contains(&program.display().to_string()),
            "{error}"
        );
    }

    #[test]
    fn a_child_that_closes_its_outputs_runs_on() {
        let dir = tempfile::tempdir().unwrap();
        let go = dir.path().join("go");
        let closed = dir.path().join("closed");
        let mut child = Watched::start(shell(&format!(
            "echo $$; exec >&- 2>&-; : > '{}'; while [ ! -e '{}' ]; do sleep 0.01; done; exit 6",
            closed.display(),
            go.display()
        )));
        let group = child.numbers()[0];
        appears(&closed);
        assert!(child.process.running());
        assert_eq!(child.process.take(), []);
        std::fs::write(&go, "").unwrap();
        assert_eq!(child.end(), Ended::Code(6));
        nothing_is_left_of(group);
    }

    #[test]
    fn a_line_without_end_is_cut_and_the_log_has_all_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log.txt");
        // 8 MB of two-byte letters without a newline, then a line; the cut falls into a letter
        let mut child = Watched::start(Launch {
            log: Some(log.clone()),
            ..shell("echo $$; printf x; yes ä | tr -d '\\n' | head -c 8000000; echo; echo after")
        });
        assert_eq!(child.end(), Ended::Code(0));
        let said = lines(&child.events);
        assert_eq!(said.len(), 3);
        let (kept, note) = said[1].split_once(" [").unwrap();
        assert_eq!(kept, format!("x{}", "ä".repeat((LINE_LIMIT - 1) / 2)));
        assert_eq!(note, "the rest of this line is left out]");
        assert_eq!(said[2], "after");
        let logged = std::fs::read_to_string(&log).unwrap();
        let long = logged.lines().nth(1).unwrap();
        assert_eq!(long.len(), 8_000_001);
        assert!(long[1..].chars().all(|c| c == 'ä'));
        nothing_is_left_of(child.numbers()[0]);
    }

    #[test]
    fn a_line_as_long_as_the_limit_is_whole() {
        let mut child = Watched::start(shell(&format!(
            "echo $$; yes | tr -d '\\n' | head -c {LINE_LIMIT}; echo; printf 'no newline'"
        )));
        assert_eq!(child.end(), Ended::Code(0));
        assert_eq!(
            lines(&child.events)[1..],
            ["y".repeat(LINE_LIMIT).as_str(), "no newline"]
        );
        nothing_is_left_of(child.numbers()[0]);
    }

    #[test]
    fn a_child_that_writes_faster_than_it_is_read_is_stopped_all_the_same() {
        // (it writes on only once its number was read: 10 000 lines later that is let go)
        let dir = tempfile::tempdir().unwrap();
        let go = dir.path().join("go");
        let mut child = Watched::start(shell(&format!(
            "echo $$; while [ ! -e '{}' ]; do sleep 0.01; done; exec yes",
            go.display()
        )));
        let group = child.numbers()[0];
        std::fs::write(&go, "").unwrap();
        // read slower than it writes: never more than what is kept
        let mut most = 0;
        let mut pause = Duration::from_millis(1);
        let end = Instant::now() + BOUND;
        while most < KEPT_LINES {
            assert!(Instant::now() < end, "it wrote at most {most} lines");
            std::thread::sleep(pause);
            pause *= 2;
            let taken = child.process.take().len();
            assert!(taken <= KEPT_LINES, "{taken} lines were kept");
            most = most.max(taken);
        }
        child.process.stop();
        assert_eq!(child.end(), Ended::Stopped);
        assert!(child.process.take().is_empty());
        nothing_is_left_of(group);
    }

    #[test]
    fn bytes_that_are_no_text_are_replaced() {
        let mut child = Watched::start(shell(
            "echo $$; printf 'a\\377b\\303\\nwindows\\r\\n\\n' >&2",
        ));
        assert_eq!(child.end(), Ended::Code(0));
        assert_eq!(
            lines_of(&child.events, Stream::Stderr),
            ["a\u{fffd}b\u{fffd}", "windows", ""]
        );
        nothing_is_left_of(child.numbers()[0]);
    }

    #[test]
    fn progress_drawn_over_itself_comes_piece_by_piece() {
        // (a program that goes back to the start of its line without ending it: each state is a
        // line here, and the end of a line of Windows is one end, not two)
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log.txt");
        let mut launch =
            shell("echo $$; printf 'step 1 of 3\\rstep 2 of 3\\rdone\\r\\nnext\\n\\rlast\\r' >&2");
        launch.log = Some(log.clone());
        let mut child = Watched::start(launch);
        assert_eq!(child.end(), Ended::Code(0));
        assert_eq!(
            lines_of(&child.events, Stream::Stderr),
            ["step 1 of 3", "step 2 of 3", "done", "next", "last"]
        );
        // the log has the bytes as they came
        let written = std::fs::read_to_string(&log).unwrap();
        assert!(
            written.contains("step 1 of 3\rstep 2 of 3\rdone\r\nnext\n\rlast\r"),
            "{written:?}"
        );
        nothing_is_left_of(child.numbers()[0]);
    }

    /// A process that left the group (a daemon) may hold the outputs for as long as it lives: the
    /// end does not wait for that. (Linux: `setsid` is no command of macOS.)
    #[cfg(target_os = "linux")]
    #[test]
    fn the_end_comes_though_a_process_outside_the_group_holds_the_outputs() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        // the one outside says that it is (`apart`), lives until `go` or a minute, then says `gone`
        let outside = format!(
            ": > '{}'; i=0; while [ ! -e '{}' ] && [ $i -lt 6000 ]; do sleep 0.01; i=$((i+1)); \
             done; : > '{}'",
            at("apart").display(),
            at("go").display(),
            at("gone").display()
        );
        let mut child = Watched::start(Launch {
            args: [
                "-c",
                LEAVES_ONE,
                "sh",
                &outside,
                at("apart").to_str().unwrap(),
            ]
            .map(Into::into)
            .into(),
            ..shell("")
        });
        let ended = child.end();
        let early = !at("gone").exists();
        std::fs::write(at("go"), "").unwrap();
        appears(&at("gone"));
        assert_eq!(ended, Ended::Code(7));
        assert!(early, "the end waited for the process outside");
        nothing_is_left_of(child.numbers()[0]);
    }

    /// Start `$1` in a session of its own and end with 7 once `$2` is there.
    #[cfg(target_os = "linux")]
    const LEAVES_ONE: &str = "echo $$; setsid sh -c \"$1\" & \
                              while [ ! -e \"$2\" ]; do sleep 0.01; done; exit 7";

    /// The system may take long to start a program (a slow disk). Here it is held at the log: a
    /// pipe opens for writing only once somebody reads it. (Linux: how a thread is seen to wait.)
    #[cfg(target_os = "linux")]
    #[test]
    fn an_end_is_told_while_another_program_is_slow_to_start() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Watched::fake(&json!({"lines": ["{pid}"], "step_ms": LIVES_MS}), NEVER);
        let group = child.numbers()[0];
        let pipe = dir.path().join("log");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        let slow = Launch {
            log: Some(pipe.clone()),
            ..shell("echo $$")
        };
        // whatever happens below, the start is let go on: the other tests wait for it too
        let lets_go = LetsGo(pipe);
        let (sent, started) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let me = std::fs::read_link("/proc/thread-self").unwrap();
            sent.send(me).unwrap();
            Watched::start(slow)
        });
        let status = std::path::Path::new("/proc")
            .join(started.recv_timeout(BOUND).unwrap())
            .join("status");
        let end = Instant::now() + BOUND;
        while !std::fs::read_to_string(&status)
            .unwrap()
            .contains("State:\tS")
        {
            assert!(Instant::now() < end, "the start does not wait");
            std::thread::sleep(Duration::from_millis(2));
        }
        child.process.stop();
        assert_eq!(child.end(), Ended::Stopped);
        nothing_is_left_of(group);
        let reader = lets_go.reader();
        let mut slow = thread.join().unwrap();
        assert_eq!(slow.end(), Ended::Code(0));
        nothing_is_left_of(slow.numbers()[0]);
        drop(reader);
    }

    /// Opens a pipe to read when it is dropped, so that who waits to write goes on.
    #[cfg(target_os = "linux")]
    struct LetsGo(std::path::PathBuf);

    #[cfg(target_os = "linux")]
    impl LetsGo {
        /// (opened to write too, it does not wait itself)
        fn reader(&self) -> std::io::Result<std::fs::File> {
            std::fs::File::options()
                .read(true)
                .write(true)
                .open(&self.0)
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for LetsGo {
        fn drop(&mut self) {
            // (kept open to the end of the test binary: the start may come to it later)
            std::mem::forget(self.reader());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_log_that_cannot_be_written_is_said_and_the_child_goes_on() {
        // (every write to /dev/full fails: the disk is full)
        let mut child = Watched::start(Launch {
            log: Some("/dev/full".into()),
            ..shell("echo $$; echo one; echo two")
        });
        assert_eq!(child.end(), Ended::Code(0));
        assert_eq!(lines_of(&child.events, Stream::Stdout)[1..], ["one", "two"]);
        let said = lines_of(&child.events, Stream::Stderr);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("/dev/full"), "{said:?}");
        nothing_is_left_of(child.numbers()[0]);
    }
}

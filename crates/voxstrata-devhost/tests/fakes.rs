//! The fake `voxstrata`: it does what its script says, as the programs that start it see it.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use voxstrata_devhost::fakes;

/// How long a program of these tests may take (a bound: they end by themselves at once).
const BOUND: Duration = Duration::from_secs(60);

/// Run `program` with `args` to its end; one that does not end is killed and fails the test.
fn run(program: &Path, args: &[&str]) -> Output {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > BOUND {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{} {args:?} did not end", program.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    child.wait_with_output().unwrap()
}

/// The text of `bytes`, its lines ended as on Unix.
fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .replace("\r\n", "\n")
}

/// Write `files` (path, text) below `root`.
fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path.as_ref())
        .unwrap_or_else(|e| panic!("{}: {e}", path.as_ref().display()))
}

#[test]
fn a_run_says_its_lines_writes_its_frames_and_ends_as_the_script_says() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("frames"),
        &[
            ("0/zarr.json", "first"),
            ("0/c/0/0", "chunk 0"),
            ("1/zarr.json", "second"),
            ("1/c/1/0", "chunk 1"),
        ],
    );
    let program = fakes::simulator(
        &json!({
            "lines": ["mapping", "solving"],
            "frames": dir.path().join("frames"),
            "stderr": "the solver gave up",
            "exit": 3,
        }),
        dir.path(),
    );
    let out = dir.path().join("out");
    let ran = run(
        &program,
        &["run", "study.json", "--out", out.to_str().unwrap()],
    );
    assert_eq!(ran.status.code(), Some(3));
    assert_eq!(text(&ran.stdout), "mapping\nsolving\n");
    assert_eq!(text(&ran.stderr), "the solver gave up\n");
    // the second frame came over the first: what only the first has stays
    let store = out.join("result.zarr");
    assert_eq!(read(store.join("zarr.json")), "second");
    assert_eq!(read(store.join("c/0/0")), "chunk 0");
    assert_eq!(read(store.join("c/1/0")), "chunk 1");
}

#[test]
fn the_first_root_is_half_until_it_may_be_whole() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("frames"), &[("0/zarr.json", "whole")]);
    let program = fakes::simulator(&json!({"frames": "frames", "half_until": "go"}), dir.path());
    let root = dir.path().join("out/result.zarr/zarr.json");
    std::thread::scope(|scope| {
        let out = dir.path().join("out");
        let ran = scope.spawn(move || run(&program, &["run", "s", "--out", out.to_str().unwrap()]));
        let started = Instant::now();
        while std::fs::read(&root).unwrap_or_default().is_empty() {
            assert!(started.elapsed() < BOUND);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(read(&root), "wh");
        write(dir.path(), &[("go", "")]);
        assert_eq!(ran.join().unwrap().status.code(), Some(0));
    });
    assert_eq!(read(&root), "whole");
}

#[test]
fn a_frame_and_the_end_wait_for_their_gates() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("frames"),
        &[("0/zarr.json", "first"), ("1/zarr.json", "second")],
    );
    let program = fakes::simulator(&json!({"frames": "frames", "gates": "go"}), dir.path());
    let root = dir.path().join("out/result.zarr/zarr.json");
    std::thread::scope(|scope| {
        let out = dir.path().join("out");
        let ran = scope.spawn(move || run(&program, &["run", "s", "--out", out.to_str().unwrap()]));
        let holds = |text: &str| {
            let started = Instant::now();
            while std::fs::read_to_string(&root).unwrap_or_default() != text {
                assert!(started.elapsed() < BOUND);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        std::thread::sleep(Duration::from_millis(50));
        assert!(!root.exists());
        write(dir.path(), &[("go0", "")]);
        holds("first");
        std::thread::sleep(Duration::from_millis(50));
        holds("first");
        write(dir.path(), &[("go1", "")]);
        holds("second");
        std::thread::sleep(Duration::from_millis(50));
        assert!(!ran.is_finished(), "it did not wait at its end");
        write(dir.path(), &[("go2", "")]);
        assert_eq!(ran.join().unwrap().status.code(), Some(0));
    });
}

#[test]
fn a_mesh_is_the_first_frame() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir.path().join("frames"),
        &[("0/mesh.json", "a mesh"), ("1/mesh.json", "never")],
    );
    let program = fakes::simulator(
        &json!({"frames": dir.path().join("frames"), "lines": ["12 triangles"]}),
        dir.path(),
    );
    let out = dir.path().join("mesh");
    let ran = run(
        &program,
        &["mesh", "scene.json", "--out", out.to_str().unwrap()],
    );
    assert_eq!(ran.status.code(), Some(0));
    assert_eq!(text(&ran.stdout), "12 triangles\n");
    assert_eq!(read(out.join("mesh.json")), "a mesh");
}

#[test]
fn the_version_is_the_scripts_and_the_arguments_are_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let record = dir.path().join("asked");
    let program = fakes::simulator(
        &json!({"version": "9.8.7", "lines": ["not for a version"], "record": record}),
        dir.path(),
    );
    let ran = run(&program, &["--version"]);
    assert_eq!(ran.status.code(), Some(0));
    assert_eq!(text(&ran.stdout), "voxstrata 9.8.7\n");
    run(&program, &["run", "a study.json", "--out", "."]);
    let asked: Vec<Value> = read(&record)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        asked,
        [
            json!(["--version"]),
            json!(["run", "a study.json", "--out", "."])
        ]
    );
}

#[test]
fn a_script_with_a_word_the_fake_does_not_know_fails() {
    let dir = tempfile::tempdir().unwrap();
    let program = fakes::simulator(&json!({"line": ["one"]}), dir.path());
    let ran = run(&program, &["run", "study.json", "--out", "."]);
    assert_eq!(ran.status.code(), Some(2));
    assert!(text(&ran.stderr).contains("\"line\""), "{ran:?}");
}

#[test]
fn fakes_made_at_once_each_follow_their_own_script() {
    std::thread::scope(|scope| {
        for i in 0..8 {
            scope.spawn(move || {
                let dir = tempfile::tempdir().unwrap();
                let line = format!("fake {i}");
                let program = fakes::simulator(&json!({"lines": [line]}), dir.path());
                assert!(program.starts_with(dir.path()));
                let ran = run(&program, &["run", "study.json", "--out", "."]);
                assert_eq!(text(&ran.stdout), format!("{line}\n"));
                // its script given again
                let again = fakes::simulator(&json!({"lines": ["again"]}), dir.path());
                assert_eq!(again, program);
                assert_eq!(text(&run(&again, &["run"]).stdout), "again\n");
            });
        }
    });
}

#[test]
fn a_version_is_slow_another_programs_or_an_error_as_the_script_says() {
    let dir = tempfile::tempdir().unwrap();
    let (record, pids) = ("record.txt", "pids.txt");
    let script = json!({"name": "other", "version_ms": 30, "record": record, "pids": pids});
    let program = fakes::simulator(&script, dir.path());
    let started = Instant::now();
    let ran = run(&program, &["--version"]);
    assert!(started.elapsed() >= Duration::from_millis(30));
    assert_eq!(text(&ran.stdout), "other 0.0.0\n");
    assert_eq!(read(dir.path().join(record)), "[\"--version\"]\n");
    read(dir.path().join(pids)).trim().parse::<u32>().unwrap();
    // in its place, an error
    fakes::simulator(&json!({"version_error": "no library\nat all"}), dir.path());
    let ran = run(&program, &["--version"]);
    assert_eq!(ran.status.code(), Some(127));
    assert_eq!(text(&ran.stdout), "");
    assert_eq!(text(&ran.stderr), "no library\nat all\n");
}

/// Ends its program when the test does, however that ends.
struct Ends(std::process::Child);

impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_service_says_where_it_listens_and_answers_there() {
    use std::io::{BufRead, BufReader, Read, Write};

    let dir = tempfile::tempdir().unwrap();
    let script = json!({"lines": ["starting"], "record": "asked.txt",
        "results": {"composition.list": [{"path": "channel.composition.json", "id": "channel"}]}});
    let program = fakes::compose_binary(&script, dir.path());
    let args = [
        "serve",
        "--host",
        "127.0.0.1",
        "--port",
        "0",
        "--root",
        "a root",
    ];
    let child = Command::new(&program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Ends(child);
    let mut said = BufReader::new(child.0.stdout.take().unwrap()).lines();
    assert_eq!(said.next().unwrap().unwrap(), "starting");
    let line = said.next().unwrap().unwrap();
    let address = line
        .strip_prefix("Serving a root on http://")
        .unwrap_or_else(|| panic!("{line}"));
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(BOUND)).unwrap();
    let call = r#"{"jsonrpc": "2.0", "id": 1, "method": "composition.list"}"#;
    write!(
        stream,
        "POST /rpc HTTP/1.1\r\nContent-Length: {}\r\n\r\n{call}",
        call.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (_, body) = answer.split_once("\r\n\r\n").unwrap();
    let body: Value = serde_json::from_str(body).unwrap();
    assert_eq!(body["result"], script["results"]["composition.list"]);
    let asked = read(dir.path().join("asked.txt"));
    assert_eq!(serde_json::from_str::<Value>(&asked).unwrap(), json!(args));
}

#[test]
fn a_service_ends_as_its_script_says_and_refuses_what_the_real_one_does() {
    let dir = tempfile::tempdir().unwrap();
    let program = fakes::compose_binary(&json!({"stderr": "no vessels", "exit": 3}), dir.path());
    let ended = run(&program, &["serve"]);
    assert_eq!(ended.status.code(), Some(3));
    assert_eq!(text(&ended.stderr), "no vessels\n");
    for args in [
        &["run"][..],
        &["serve", "--token", "x"],
        &["serve", "--port"],
        &[],
    ] {
        assert_eq!(run(&program, args).status.code(), Some(2), "{args:?}");
    }
}

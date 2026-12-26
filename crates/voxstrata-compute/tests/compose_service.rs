//! The model editor's service as Studio starts it, watches it and stops it. It is a fake but in one
//! test; each test checks that nothing is left of what it started.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::net::TcpListener;
#[cfg(unix)]
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use supervised::BOUND;
#[cfg(unix)]
use supervised::nothing_is_left_of;
use tempfile::TempDir;
use voxstrata_compute::compose::service::{START_LIMIT, Service, ServiceLaunch, ServiceState};
use voxstrata_compute::compose::upstream::{HttpUpstream, Upstream, UpstreamError};
use voxstrata_compute::process::Wake;
use voxstrata_compute::serve::Url;
use voxstrata_devhost::compose::FakeCompose;
use voxstrata_devhost::fakes;

/// A service, what wakes this test, and what it said so far.
struct Bench {
    service: Service,
    woken: Receiver<()>,
    log: Vec<String>,
}

impl Bench {
    fn of(start: impl FnOnce(Wake) -> Service) -> Bench {
        let (wake, woken) = channel();
        let service = start(Arc::new(move || {
            let _ = wake.send(());
        }));
        Bench {
            service,
            woken,
            log: Vec::new(),
        }
    }

    /// Waits until the state is `done`, looking again at each wake.
    fn until(&mut self, what: &str, done: impl Fn(&ServiceState) -> bool) -> ServiceState {
        let end = Instant::now() + BOUND;
        loop {
            // (what is said before a state is there once that is)
            let state = self.service.state();
            self.log.extend(self.service.take_log());
            if done(&state) {
                return state;
            }
            let left = end.saturating_duration_since(Instant::now());
            if self.woken.recv_timeout(left).is_err() {
                panic!("{what} did not come: {state:?}, {:?}", self.log);
            }
        }
    }

    fn address(&mut self) -> Url {
        let listens = |state: &ServiceState| !matches!(state, ServiceState::Starting);
        match self.until("its address", listens) {
            ServiceState::Listening(address) => address,
            other => panic!("{other:?}: {:?}", self.log),
        }
    }

    /// Waits for its end: why it ended by itself, none where it was stopped.
    fn end(&mut self) -> Option<String> {
        let state = self.until("its end", ServiceState::is_over);
        assert!(self.service.state().is_over());
        match state {
            ServiceState::Ended { why } => Some(why),
            _ => None,
        }
    }
}

/// The fake service led by a script, in a folder of its own.
struct Fake {
    dir: TempDir,
    launch: ServiceLaunch,
}

impl Fake {
    fn new(mut script: Value) -> Fake {
        let dir = tempfile::tempdir().unwrap();
        script["pids"] = "pids.txt".into();
        script["record"] = "args.txt".into();
        let program = fakes::compose_binary(&script, dir.path());
        let launch = launch([&program.display().to_string(), "serve"]);
        Fake { dir, launch }
    }

    fn start(&self) -> Bench {
        Bench::of(|wake| Service::start(self.launch.clone(), wake))
    }

    fn lines(&self, file: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.dir.path().join(file)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    /// Checks that it was started `times`, and that nothing is left of it.
    fn nothing_is_left(&self, times: usize) {
        let pids = self.lines("pids.txt");
        assert_eq!(pids.len(), times);
        #[cfg(unix)]
        for pid in pids {
            nothing_is_left_of(pid.parse().unwrap());
        }
    }
}

/// The least of a launch: `command` and Studio itself.
fn launch<const N: usize>(command: [&str; N]) -> ServiceLaunch {
    ServiceLaunch {
        command: command.map(str::to_owned).into(),
        dir: None,
        root: None,
        results: None,
        vessels: None,
        studio: "/opt/voxstrata-studio".into(),
        simulator: None,
    }
}

/// What the service at `address` answers to the call `method`.
fn call(address: &Url, method: &str) -> Value {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": {}});
    let upstream = HttpUpstream::new(address.clone());
    let (status, body) = upstream.post(request.to_string().as_bytes()).unwrap();
    assert_eq!(status, 200);
    serde_json::from_slice(&body).unwrap()
}

#[test]
fn the_port_is_read_from_the_services_line() {
    // the last address in the line is its own: a folder may be called like one
    let fake = Fake::new(json!({
        "lines": ["http://127.0.0.1:1", "Serving /a http://127.0.0.1:2 on http://127.0.0.1:4321"],
        "silent": true,
    }));
    let mut bench = fake.start();
    assert_eq!(bench.address().as_str(), "http://127.0.0.1:4321/");
    bench.service.stop();
    assert_eq!(bench.end(), None);
    fake.nothing_is_left(1);
    // and it is where the service answers
    let mut fake = Fake::new(json!({"results": {"composition.list": []}}));
    let root = fake.dir.path().join("http:").join("127.0.0.1:9");
    fake.launch.root = Some(root);
    let mut bench = fake.start();
    let address = bench.address();
    assert_eq!(address.host_str(), Some("127.0.0.1"));
    assert_eq!(call(&address, "composition.list")["result"], json!([]));
    assert!(bench.log.iter().any(|line| line.starts_with("Serving ")));
    // dropped, it is stopped
    drop(bench);
    fake.nothing_is_left(1);
}

#[test]
fn only_the_settings_given_become_arguments() {
    let mut fake = Fake::new(json!({}));
    let args = |fake: &Fake| -> Vec<String> {
        let mut bench = fake.start();
        bench.address();
        bench.service.stop();
        assert_eq!(bench.end(), None);
        serde_json::from_str(fake.lines("args.txt").last().unwrap()).unwrap()
    };
    let least = ["serve", "--host", "127.0.0.1", "--port", "0"];
    let studio = ["--studio", "/opt/voxstrata-studio"];
    assert_eq!(args(&fake), [&least[..], &studio].concat());
    fake.launch = ServiceLaunch {
        dir: Some(fake.dir.path().to_owned()),
        root: Some("/data/my models".into()),
        results: Some("/data/results".into()),
        vessels: Some("/data/Rectangle_quad_10".into()),
        simulator: Some("/opt/voxstrata".into()),
        ..fake.launch
    };
    let set = [
        "--root",
        "/data/my models",
        "--results",
        "/data/results",
        "--vessels",
        "/data/Rectangle_quad_10",
    ];
    let simulator = ["--simulator", "/opt/voxstrata"];
    assert_eq!(
        args(&fake),
        [&least[..], &set, &studio, &simulator].concat()
    );
    fake.nothing_is_left(2);
}

#[test]
fn a_service_that_ends_says_its_last_lines_and_starts_again() {
    let fake = Fake::new(json!({
        "lines": ["reading\u{1b}[31m the library"], "stderr": "ModuleNotFoundError: no yaml", "exit": 3,
    }));
    for _ in 0..2 {
        let mut bench = fake.start();
        let why = bench.end().expect("it ended by itself");
        assert_eq!(why, "The model editor's service ended with code 3.");
        bench.log.sort();
        assert_eq!(
            bench.log,
            ["ModuleNotFoundError: no yaml", "reading the library"]
        );
        // a stop of what is over changes nothing
        bench.service.stop();
        assert!(matches!(bench.service.state(), ServiceState::Ended { .. }));
    }
    // it is not started again by itself
    fake.nothing_is_left(2);
}

#[test]
fn a_command_that_is_not_there_says_which() {
    let mut bench = Bench::of(|wake| Service::start(launch(["/nowhere/python", "-m"]), wake));
    let why = bench.end().unwrap();
    assert_eq!(why, "/nowhere/python does not start: it was not found.");
    let mut none = launch([]);
    let mut bench = Bench::of(|wake| Service::start(none.clone(), wake));
    assert_eq!(bench.end().unwrap(), "No command is named that starts it.");
    none.command = vec!["true".into()];
    none.dir = Some("/nowhere".into());
    let mut bench = Bench::of(|wake| Service::start(none, wake));
    assert_eq!(bench.end().unwrap(), "There is no folder /nowhere.");
}

#[test]
fn a_service_that_never_listens_is_stopped() {
    assert_eq!(START_LIMIT, Duration::from_secs(60));
    // (a line without an address is none that says where)
    let fake = Fake::new(json!({"lines": ["up", "Serving nothing"], "silent": true}));
    let within = Duration::from_secs(3);
    let started = Instant::now();
    let launch = fake.launch.clone();
    let mut bench = Bench::of(|wake| Service::start_within(launch, within, wake));
    let why = bench.end().unwrap();
    assert!(started.elapsed() >= within);
    assert_eq!(
        why,
        "The model editor's service did not say within 3 s where it listens, so Studio stopped it."
    );
    assert_eq!(bench.log, ["up", "Serving nothing"]);
    fake.nothing_is_left(1);
}

#[test]
fn a_service_that_other_machines_reach_is_stopped() {
    for address in [
        "http://0.0.0.0:4321",
        "http://192.168.0.7:4321",
        "http://127.0.0.1:80@example.org:4321",
    ] {
        let line = format!("Serving /a on {address}");
        let fake = Fake::new(json!({"lines": [line], "silent": true}));
        let mut bench = fake.start();
        let why = bench.end().unwrap();
        assert!(why.contains("not on this machine alone"), "{why}");
        fake.nothing_is_left(1);
    }
}

#[test]
fn stopping_the_service_ends_its_simulation_too() {
    let fake = Fake::new(json!({"lines": ["{pid} {child}"], "child": true}));
    let mut bench = fake.start();
    bench.address();
    #[cfg(unix)]
    {
        let ids: Vec<i32> = bench.log[0]
            .split(' ')
            .map(|id| id.parse().unwrap())
            .collect();
        supervised::leads_a_group(ids[0]);
        // the child is there, in the group of the service
        let child = rustix::process::Pid::from_raw(ids[1]).unwrap();
        let group = rustix::process::getpgid(Some(child)).unwrap();
        assert_eq!(group.as_raw_nonzero().get(), ids[0]);
    }
    assert!(!bench.service.stopping());
    bench.service.stop();
    // (it may be gone by now)
    assert!(bench.service.stopping() || bench.service.state().is_over());
    assert_eq!(bench.end(), None);
    assert!(!bench.service.stopping());
    fake.nothing_is_left(1);
}

#[test]
fn one_that_is_stopped_at_once_leaves_nothing() {
    let fake = Fake::new(json!({"silent": true}));
    for _ in 0..5 {
        let mut bench = fake.start();
        bench.service.stop();
        assert_eq!(bench.end(), None);
    }
    fake.nothing_is_left(fake.lines("pids.txt").len());
}

#[test]
fn a_named_service_is_not_stopped() {
    let fake = FakeCompose::start(&json!({"results": {"composition.list": []}}));
    let address = Url::parse(&fake.address).unwrap();
    let mut bench = Bench::of(|wake| Service::named(address.clone(), wake));
    assert!(!bench.service.is_own());
    assert_eq!(bench.address(), address);
    let heard = fake.asked.recv_timeout(BOUND).unwrap();
    assert_eq!(heard.method(), "composition.list");
    bench.service.stop();
    assert_eq!(bench.end(), None);
    drop(bench);
    // it goes on
    assert_eq!(call(&address, "composition.list")["result"], json!([]));
}

/// What should not happen has this long to happen.
const QUIET: Duration = Duration::from_millis(300);

#[test]
fn a_named_service_that_is_gone_is_seen_when_it_is_asked() {
    // a listener of the test, which can end
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = listener.local_addr().unwrap();
    let (answers, count) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicUsize::new(0)),
    );
    let (still, asked) = (answers.clone(), count.clone());
    let serves = std::thread::spawn(move || {
        while still.load(Ordering::SeqCst) {
            let (mut stream, _) = listener.accept().unwrap();
            if !still.load(Ordering::SeqCst) {
                return;
            }
            asked.fetch_add(1, Ordering::SeqCst);
            answer_a_list(&mut stream);
        }
    });
    let address = Url::parse(&format!("http://{at}")).unwrap();
    let mut bench = Bench::of(|wake| Service::named(address.clone(), wake));
    assert_eq!(bench.address(), address);
    let upstream = bench.service.upstream().unwrap();
    let call = br#"{"jsonrpc": "2.0", "id": 1, "method": "composition.list", "params": {}}"#;
    assert_eq!(upstream.post(call).unwrap().0, 200);
    // asked again it is as before, and stays so while it is asked
    bench.service.ask();
    assert!(!bench.service.state().is_over());
    let end = Instant::now() + BOUND;
    while bench.service.asking() {
        assert!(Instant::now() < end, "it is asked without an end");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(bench.service.state(), ServiceState::Listening(address));
    assert_eq!(count.load(Ordering::SeqCst), 3);
    // it ends, and nobody knows until a call comes there
    answers.store(false, Ordering::SeqCst);
    let _ = std::net::TcpStream::connect(at);
    serves.join().unwrap();
    std::thread::sleep(QUIET);
    assert!(!bench.service.state().is_over());
    assert_eq!(upstream.page("/"), Err(UpstreamError::Gone));
    assert_eq!(
        bench.end().unwrap(),
        format!("No service answers at http://{at}/.")
    );
    // one that is over has nothing to pass to, and is not asked
    assert!(bench.service.upstream().is_none());
    bench.service.ask();
    assert!(!bench.service.asking());
}

/// Answers the request of `stream` with an empty list.
fn answer_a_list(stream: &mut std::net::TcpStream) {
    use std::io::{Read, Write};
    let mut request = Vec::new();
    while !request.ends_with(b"}}") {
        let mut some = [0; 1024];
        match stream.read(&mut some).unwrap() {
            0 => return,
            n => request.extend(&some[..n]),
        }
    }
    let body = r#"{"jsonrpc": "2.0", "id": 1, "result": []}"#;
    let length = body.len();
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
    write!(stream, "{head}\r\nContent-Length: {length}\r\n\r\n{body}").unwrap();
}

#[test]
fn a_call_that_fails_does_not_end_a_service_of_studios_own() {
    // (it says that it listens, and nobody is there: only its process tells of its end. The port
    // is held until the fake has one of its own: Windows gives one that was let go to the next
    // who asks)
    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let line = format!("Serving /a on http://{}", gone.local_addr().unwrap());
    let fake = Fake::new(json!({"lines": [line], "silent": true}));
    let mut bench = fake.start();
    bench.address();
    drop(gone);
    let upstream = bench.service.upstream().unwrap();
    assert_eq!(upstream.page("/"), Err(UpstreamError::Gone));
    assert!(!bench.service.asking());
    std::thread::sleep(QUIET);
    assert!(!bench.service.state().is_over());
    // the upstream does not keep the service
    drop(bench);
    fake.nothing_is_left(1);
    assert_eq!(upstream.page("/"), Err(UpstreamError::Gone));
}

#[test]
fn a_named_address_that_is_no_service_says_so() {
    let why = |address: &str| {
        let address = Url::parse(address).unwrap();
        let mut bench = Bench::of(|wake| Service::named(address, wake));
        bench.end().expect("it is not used")
    };
    // nothing listens there (a port that was given back may be another test's by now, which
    // answers in its own time: this one no system gives out)
    let address = "http://127.0.0.1:1".to_string();
    assert_eq!(why(&address), format!("No service answers at {address}/."));
    // it refuses, in its own words
    let error = json!({"code": 1, "message": "The library is locked."});
    let fake = FakeCompose::start(&json!({"errors": {"composition.list": error}}));
    assert_eq!(
        why(&fake.address),
        format!(
            "The service at {}/ refuses: The library is locked.",
            fake.address
        )
    );
    // it is another program
    for body in ["<html></html>", r#"{"result": 5}"#] {
        let fake = FakeCompose::start(&json!({"bodies": {"composition.list": body}}));
        assert_eq!(
            why(&fake.address),
            format!(
                "What answers at {}/ is not the model editor's service.",
                fake.address
            )
        );
    }
}

/// Runs only where `VOXSTRATA_COMPOSE_PYTHON` names a Python with the real service.
#[cfg(unix)]
#[test]
fn the_real_service_starts_and_stops() {
    let Some(python) = std::env::var_os("VOXSTRATA_COMPOSE_PYTHON") else {
        println!("skipped: VOXSTRATA_COMPOSE_PYTHON names no Python");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let folder = |name: &str| -> PathBuf {
        let folder = dir.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        folder
    };
    let python = Path::new(&python).display().to_string();
    // (the shell notes the number of the process and becomes the service. -B: it leaves no compiled
    // files beside its sources)
    let noting = "echo $$ >> pids.txt; exec \"$0\" \"$@\"";
    let service = ["-B", "-m", "voxstrata_models.compose", "serve"];
    let command = [&["sh", "-c", noting, &python], &service[..]].concat();
    let launch = ServiceLaunch {
        command: command.into_iter().map(str::to_owned).collect(),
        dir: Some(dir.path().to_owned()),
        root: Some(folder("root")),
        results: Some(folder("results")),
        studio: std::env::current_exe().unwrap(),
        ..launch([])
    };
    for _ in 0..2 {
        let mut bench = Bench::of(|wake| Service::start(launch.clone(), wake));
        let address = bench.address();
        assert_eq!(call(&address, "composition.list")["result"], json!([]));
        bench.service.stop();
        assert_eq!(bench.end(), None);
        // nothing listens there any more
        let at = address.socket_addrs(|| None).unwrap()[0];
        assert!(std::net::TcpStream::connect_timeout(&at, Duration::from_secs(5)).is_err());
    }
    let pids = std::fs::read_to_string(dir.path().join("pids.txt")).unwrap();
    assert_eq!(pids.lines().count(), 2);
    pids.lines()
        .for_each(|pid| nothing_is_left_of(pid.parse().unwrap()));
}

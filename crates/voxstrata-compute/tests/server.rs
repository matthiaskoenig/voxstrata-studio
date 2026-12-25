//! A study run on a `voxstrata serve` server, over a fake one: what the server is asked and told,
//! and what is told of the run. One test runs the real server where `VOXSTRATA_BIN` names it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use voxstrata_compute::run::server::{ServerRunner, refusal};
use voxstrata_compute::run::{
    RunEnd, RunEvent, RunFile, RunRequest, RunState, Runner, ServerOptions, StoreAt, TargetOptions,
};
use voxstrata_compute::serve::testing::{self, FakeServe};
use voxstrata_compute::serve::{self, Credential, RunRecord, ServeMessage};
use voxstrata_doc::builder::check::Engine;
use voxstrata_doc::command::{At, Part};

/// Longer than anything here takes.
const LONG: Duration = Duration::from_secs(20);

/// What no server is ever sent.
const PRIVATE: &str = "of-the-study-alone";

fn options(fake: &FakeServe) -> ServerOptions {
    ServerOptions {
        address: fake.base().to_string(),
        token: None,
        study: "study.json".into(),
        out: "runs/channel".into(),
        engine: None,
        voxel_um: None,
        threads: None,
    }
}

fn request(options: ServerOptions) -> RunRequest {
    RunRequest {
        name: PRIVATE.into(),
        study: json!({"scene": "scene.json", "note": PRIVATE, "fields": [{"id": "S"}, {"id": "P"}]}),
        scene: json!({"note": PRIVATE}),
        files: vec![RunFile {
            path: PRIVATE.into(),
            bytes: Arc::from(PRIVATE.as_bytes()),
        }],
        options: TargetOptions::Server(options),
    }
}

fn started(options: ServerOptions) -> ServerRunner {
    let mut runner = ServerRunner::new(Arc::new(|| {}));
    runner.start(request(options));
    runner
}

/// What `runner` tells until `done` says enough.
fn told(runner: &mut ServerRunner, done: impl Fn(&[RunEvent]) -> bool) -> Vec<RunEvent> {
    let (start, mut events) = (Instant::now(), Vec::new());
    loop {
        events.extend(runner.take());
        if done(&events) {
            return events;
        }
        assert!(start.elapsed() < LONG, "it told {events:#?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn end(events: &[RunEvent]) -> Option<&RunEnd> {
    match events.last() {
        Some(RunEvent::Ended(end)) => Some(end),
        _ => None,
    }
}

fn ended(runner: &mut ServerRunner) -> RunEnd {
    let events = told(runner, |events| end(events).is_some());
    end(&events).unwrap().clone()
}

fn until_running(runner: &mut ServerRunner) -> Vec<RunEvent> {
    let running = RunEvent::State(RunState::Running);
    told(runner, |events| events.contains(&running))
}

fn failure(end: RunEnd) -> String {
    match end {
        RunEnd::Failed { message, .. } => message,
        other => panic!("{other:?}"),
    }
}

/// The run of the fake, as `change` has it, told to who listens.
fn tell(fake: &FakeServe, change: impl FnOnce(&mut RunRecord)) {
    let mut run = fake.runs().pop().unwrap();
    change(&mut run);
    fake.event(&ServeMessage::Run(run));
}

/// Waits until the runner listens to the fake.
fn listens(fake: &FakeServe) {
    let start = Instant::now();
    while fake.connections() == 0 {
        assert!(start.elapsed() < LONG, "nobody listens");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn at(state: serve::RunState, at: &str) -> contracts::serve::RunStateAt {
    contracts::serve::RunStateAt {
        state,
        at: at.into(),
    }
}

fn logs(events: &[RunEvent]) -> Vec<&str> {
    let logs = events.iter().filter_map(|event| match event {
        RunEvent::Log(line) => Some(line.as_str()),
        _ => None,
    });
    logs.collect()
}

#[test]
fn a_study_on_the_server_runs_and_its_store_opens() {
    let fake = FakeServe::start(Vec::new(), None);
    let mut runner = started(options(&fake));
    let mut events = until_running(&mut runner);
    assert_eq!(events[0], RunEvent::State(RunState::Starting));
    listens(&fake);
    // its store is told once the server lists it, and once only
    let store = testing::store("runs/channel", 1, 3);
    fake.event(&ServeMessage::Store(store.clone()));
    let is_store = |event: &RunEvent| matches!(event, RunEvent::Store(_));
    events.extend(told(&mut runner, |events| events.iter().any(is_store)));
    fake.event(&ServeMessage::Store(testing::store("runs/channel", 3, 3)));
    tell(&fake, |run| {
        run.state = serve::RunState::Done;
        run.states = vec![
            at(serve::RunState::Starting, "2026-12-31T23:59:00Z"),
            at(serve::RunState::Running, "2026-12-31T23:59:50Z"),
            at(serve::RunState::Done, "2027-01-01T00:01:15Z"),
        ];
        run.log_tail = vec!["t = 10 s".into(), "t = 20 s".into()];
    });
    events.extend(told(&mut runner, |events| end(events).is_some()));
    let url = format!(
        "{}g/{}/stores/runs/channel/result.zarr",
        fake.base(),
        testing::GENERATION
    );
    let stores: Vec<_> = events.iter().filter(|event| is_store(event)).collect();
    assert_eq!(stores, [&RunEvent::Store(StoreAt::Url(url))]);
    assert_eq!(end(&events), Some(&RunEnd::Done { seconds: 135.0 }));
    let logs = logs(&events);
    assert!(logs[0].contains("r1"), "{logs:?}");
    assert!(logs.ends_with(&["t = 10 s", "t = 20 s"]), "{logs:?}");
}

#[test]
fn a_run_that_ended_before_it_was_listened_to_is_told_whole() {
    let fake = FakeServe::start(vec![testing::store("runs/channel", 3, 3)], None);
    fake.hold(Some("/api/stores"));
    let mut runner = started(options(&fake));
    let start = Instant::now();
    while fake.runs().is_empty() {
        assert!(start.elapsed() < LONG);
        std::thread::sleep(Duration::from_millis(5));
    }
    tell(&fake, |run| run.state = serve::RunState::Done);
    fake.hold(None);
    let events = told(&mut runner, |events| end(events).is_some());
    let is_store = |event: &&RunEvent| matches!(event, RunEvent::Store(StoreAt::Url(_)));
    assert_eq!(events.iter().filter(is_store).count(), 1, "{events:?}");
    assert!(matches!(end(&events), Some(RunEnd::Done { .. })));
}

#[test]
fn the_server_gets_the_path_and_nothing_of_the_study() {
    let fake = FakeServe::start(Vec::new(), None).with_study("studies/channel.json");
    let mut runner = started(ServerOptions {
        study: " studies/channel.json ".into(),
        engine: Some(Engine::Voxel),
        voxel_um: Some(20.0),
        threads: Some(4),
        ..options(&fake)
    });
    until_running(&mut runner);
    listens(&fake);
    runner.stop();
    assert_eq!(ended(&mut runner), RunEnd::Stopped);
    let asked = fake.asked();
    let bodies: Vec<_> = asked.iter().filter(|a| !a.body.is_empty()).collect();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert_eq!(bodies[0].what, "POST /api/runs");
    let body: serde_json::Value = serde_json::from_str(&bodies[0].body).unwrap();
    assert_eq!(
        body,
        json!({
            "type": "run_request", "study": "studies/channel.json", "out": "runs/channel",
            "engine": "voxel", "voxel_um": 20.0, "threads": 4,
        })
    );
    for asked in asked {
        assert!(!format!("{asked:?}").contains(PRIVATE), "{asked:?}");
    }
}

#[test]
fn without_the_studys_path_the_server_is_refused_with_why() {
    let fake = FakeServe::start(Vec::new(), None);
    let refused = |change: fn(&mut ServerOptions), why: &str| {
        let mut options = options(&fake);
        change(&mut options);
        let said = refusal(&options).unwrap_or_default();
        assert!(said.contains(why), "{said:?} for {why:?}");
        // the runner says the same, and asks the server nothing
        assert_eq!(failure(ended(&mut started(options))), said);
    };
    refused(|o| o.study = " ".into(), "Name the study's file");
    refused(|o| o.study = "/data/study.json".into(), "served directory");
    refused(|o| o.study = "../study.json".into(), "served directory");
    refused(|o| o.study = "C:\\study.json".into(), "served directory");
    refused(|o| o.out = String::new(), "Name the folder");
    refused(|o| o.out = "runs/../../out".into(), "served directory");
    refused(|o| o.voxel_um = Some(20.0), "Voxels");
    refused(|o| o.threads = Some(0), "at least 1");
    refused(|o| o.address = "my server".into(), "http://");
    refused(|o| o.address = "file:///srv".into(), "http://");
    assert_eq!(fake.asked().len(), 0);
    assert_eq!(refusal(&options(&fake)), None);
}

#[test]
fn what_is_no_server_or_refuses_the_run_says_why() {
    // a host of files
    let dir = tempfile::tempdir().unwrap();
    let host = voxstrata_devhost::serve(dir.path().to_owned(), 0).unwrap();
    let fake = FakeServe::start(Vec::new(), None);
    let why = failure(ended(&mut started(ServerOptions {
        address: host.url("/"),
        ..options(&fake)
    })));
    assert!(why.contains("not voxstrata serve"), "{why}");
    // the server's own words
    let gone = ServerOptions {
        study: "nope.json".into(),
        ..options(&fake)
    };
    let why = failure(ended(&mut started(gone)));
    assert!(why.contains("no study nope.json"), "{why}");
    fake.set_down(true);
    let why = failure(ended(&mut started(options(&fake))));
    assert!(why.contains("Check the address"), "{why}");
}

#[test]
fn the_token_of_another_server_is_not_sent() {
    let fake = FakeServe::start(Vec::new(), Some("s3cret"));
    let other = FakeServe::start(Vec::new(), Some("s3cret"));
    let of = |server: &FakeServe| Credential::new(server.base().as_str(), "s3cret");
    // (it would take the very same token)
    let why = failure(ended(&mut started(ServerOptions {
        token: of(&other),
        ..options(&fake)
    })));
    assert!(why.contains("token"), "{why}");
    let asked = fake.asked();
    assert!(!asked.is_empty());
    for asked in asked {
        assert!(!format!("{asked:?}").contains("s3cret"), "{asked:?}");
    }
    assert_eq!(other.asked().len(), 0);
    // its own is
    let mut runner = started(ServerOptions {
        token: of(&fake),
        ..options(&fake)
    });
    until_running(&mut runner);
}

#[test]
fn a_redirect_is_not_followed() {
    let fake = FakeServe::start(Vec::new(), None);
    let other = FakeServe::start(Vec::new(), None);
    fake.send_on("", other.base().join("api/runs").unwrap().as_str());
    let why = failure(ended(&mut started(options(&fake))));
    assert!(why.contains("another address"), "{why}");
    assert_eq!(other.asked().len(), 0);
}

#[test]
fn events_that_are_sent_on_to_another_address_are_not_followed() {
    let fake = FakeServe::start(Vec::new(), None);
    let other = FakeServe::start(Vec::new(), None);
    fake.send_on(
        "/api/events",
        other.base().join("api/events").unwrap().as_str(),
    );
    let mut runner = started(options(&fake));
    let is_lost = |events: &[RunEvent]| logs(events).iter().any(|line| line.contains("was lost"));
    let events = told(&mut runner, is_lost);
    let logs = logs(&events);
    let why = logs.last().unwrap();
    assert!(why.contains("another address"), "{why}");
    assert_eq!(other.asked().len(), 0);
}

#[test]
fn events_that_break_off_are_told_in_words() {
    let fake = FakeServe::start(Vec::new(), None);
    let mut runner = started(options(&fake));
    until_running(&mut runner);
    listens(&fake);
    fake.drop_streams();
    let is_back = |events: &[RunEvent]| logs(events).contains(&"The server answers again.");
    let events = told(&mut runner, is_back);
    let server = format!("127.0.0.1:{}", fake.base().port().unwrap());
    let why = format!(
        "The server was lost, and is asked again. The server at {server} could not be asked: the \
         connection broke off."
    );
    assert_eq!(logs(&events), [why.as_str(), "The server answers again."]);
}

#[test]
fn stop_asks_the_server_to_stop() {
    let fake = FakeServe::start(Vec::new(), None);
    let mut runner = started(options(&fake));
    until_running(&mut runner);
    runner.stop();
    runner.stop();
    let events = told(&mut runner, |events| end(events).is_some());
    assert_eq!(
        events.iter().find(|e| matches!(e, RunEvent::State(_))),
        Some(&RunEvent::State(RunState::Stopping))
    );
    assert_eq!(end(&events), Some(&RunEnd::Stopped));
    let stops = fake.asked().into_iter();
    let stops = stops.filter(|asked| asked.what.starts_with("DELETE"));
    assert_eq!(
        stops.map(|asked| asked.what).collect::<Vec<_>>(),
        ["DELETE /api/runs/r1"]
    );
}

#[test]
fn a_run_stopped_before_the_server_answered_is_stopped_then() {
    let fake = FakeServe::start(Vec::new(), None);
    fake.hold(Some("/api/runs"));
    let mut runner = started(options(&fake));
    runner.stop();
    fake.hold(None);
    assert_eq!(ended(&mut runner), RunEnd::Stopped);
    assert_eq!(fake.runs()[0].state, serve::RunState::Stopped);
}

#[test]
fn a_failure_leads_to_its_place_and_not_by_a_path_of_the_server() {
    let fake = FakeServe::start(Vec::new(), None);
    let mut runner = started(options(&fake));
    until_running(&mut runner);
    listens(&fake);
    tell(&fake, |run| {
        run.state = serve::RunState::Failed;
        run.exit = Some(1);
        run.log_tail = vec![
            "voxel run".into(),
            "error: /srv/time/study.json: fields[1].diffusion must be > 0, got -1".into(),
        ];
    });
    let RunEnd::Failed { message, at } = ended(&mut runner) else {
        panic!("it failed");
    };
    assert!(message.contains("got -1"), "{message}");
    assert_eq!(at, Some(At::new(Part::Study, "/fields/1/diffusion")));
    // without a word of its own, how it ended
    let mut runner = started(ServerOptions {
        out: "runs/b".into(),
        ..options(&fake)
    });
    until_running(&mut runner);
    let start = Instant::now();
    while fake.connections() < 2 {
        assert!(start.elapsed() < LONG);
        std::thread::sleep(Duration::from_millis(5));
    }
    tell(&fake, |run| {
        run.state = serve::RunState::Failed;
        run.exit = Some(3);
    });
    let why = failure(ended(&mut runner));
    assert!(why.contains("code 3"), "{why}");
}

#[test]
fn a_lost_server_is_told_and_its_run_followed_again() {
    let fake = FakeServe::start(Vec::new(), None);
    let mut runner = started(options(&fake));
    until_running(&mut runner);
    listens(&fake);
    fake.set_down(true);
    let lost = |events: &[RunEvent]| logs(events).iter().any(|line| line.contains("lost"));
    told(&mut runner, lost);
    // a stop that does not reach it frees the window, and says what may be
    let other = FakeServe::start(Vec::new(), None);
    let mut second = started(options(&other));
    until_running(&mut second);
    listens(&other);
    other.set_down(true);
    told(&mut second, lost);
    second.stop();
    let why = failure(ended(&mut second));
    assert!(why.contains("may still run"), "{why}");
    // the first ended while nobody listened
    tell(&fake, |run| run.state = serve::RunState::Done);
    fake.set_down(false);
    assert!(matches!(ended(&mut runner), RunEnd::Done { .. }));
}

#[test]
fn one_run_goes_at_a_time() {
    let fake = FakeServe::start(Vec::new(), None);
    let mut runner = started(options(&fake));
    until_running(&mut runner);
    runner.start(request(options(&fake)));
    let events = told(&mut runner, |events| !logs(events).is_empty());
    assert!(end(&events).is_none(), "{events:?}");
    assert_eq!(fake.runs().len(), 1);
}

/// Runs only where `VOXSTRATA_BIN` names a simulator that serves.
#[cfg(unix)]
#[test]
fn the_channel_runs_on_the_real_server() {
    use std::io::{BufRead, BufReader};
    use std::path::Path;
    use std::process::{Command, Stdio};

    let Some(simulator) = std::env::var_os("VOXSTRATA_BIN") else {
        println!("skipped: VOXSTRATA_BIN names no simulator");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let channel = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/channel");
    let studies = Path::new(env!("CARGO_MANIFEST_DIR")).join("../voxstrata-doc/tests/studies");
    std::fs::create_dir(dir.path().join("studies")).unwrap();
    for from in [
        studies.join("channel/study.json"),
        studies.join("channel/scene.json"),
        channel.join("cell.xml"),
    ] {
        let to = dir.path().join("studies").join(from.file_name().unwrap());
        std::fs::copy(from, to).unwrap();
    }
    std::fs::write(dir.path().join("token"), "s3cret").unwrap();
    // (a port of its own: freed here, taken there)
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = port.local_addr().unwrap().to_string();
    drop(port);
    let mut server = Command::new(simulator)
        .arg("serve")
        .arg(dir.path())
        .args(["--bind", &address, "--token"])
        .arg(dir.path().join("token"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = BufReader::new(server.stderr.take().unwrap());
    let says = std::thread::spawn(move || {
        let mut line = String::new();
        while said.read_line(&mut line).is_ok_and(|n| n > 0) {}
        line
    });
    let start = Instant::now();
    while std::net::TcpStream::connect(&address).is_err() && start.elapsed() < LONG {
        std::thread::sleep(Duration::from_millis(20));
    }
    let base = format!("http://{address}/");
    let mut runner = started(ServerOptions {
        token: Credential::new(&base, "s3cret"),
        address: base,
        study: "studies/study.json".into(),
        out: "runs/channel".into(),
        engine: None,
        voxel_um: None,
        threads: None,
    });
    let (start, mut events) = (Instant::now(), Vec::new());
    while end(&events).is_none() && start.elapsed() < Duration::from_secs(120) {
        events.extend(runner.take());
        std::thread::sleep(Duration::from_millis(10));
    }
    runner.stop();
    let _ = server.kill();
    let _ = server.wait();
    let said = says.join().unwrap();
    assert!(
        matches!(end(&events), Some(RunEnd::Done { .. })),
        "{events:#?}\n{said}"
    );
    let has_store = |event: &RunEvent| matches!(event, RunEvent::Store(StoreAt::Url(_)));
    assert!(events.iter().any(has_store), "{events:#?}");
}

#[test]
fn the_store_of_another_run_is_not_told() {
    // (another store is not told)
    let fake = FakeServe::start(vec![testing::store("runs/other", 3, 3)], None);
    let mut runner = started(options(&fake));
    until_running(&mut runner);
    listens(&fake);
    tell(&fake, |run| run.state = serve::RunState::Done);
    let events = told(&mut runner, |events| end(events).is_some());
    let has_store = |event: &RunEvent| matches!(event, RunEvent::Store(_));
    assert!(!events.iter().any(has_store), "{events:?}");
}

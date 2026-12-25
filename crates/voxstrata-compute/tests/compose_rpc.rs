//! The RPC core between the model editor and its service: what it answers itself, what it tells of
//! and what it passes on. The service is a fake but in one test.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use supervised::BOUND;
use voxstrata_compute::compose::rpc::{Answer, Asked, BODY_LIMIT, Core};
use voxstrata_compute::compose::upstream::{HttpUpstream, Method, UpstreamError};
use voxstrata_compute::serve::Url;
use voxstrata_devhost::compose::{FakeCompose, Heard};
use voxstrata_io::testing::Result5Builder;

/// What the editor is told where the service does not answer.
const GONE: &str = "The model editor's service does not answer. Restart it in Studio.";

/// A core before the service at `address`, and what it told so far.
struct Bench {
    core: Arc<Core>,
    told: Arc<Mutex<Vec<Asked>>>,
}

impl Bench {
    fn new(address: &str) -> Bench {
        let told = Arc::new(Mutex::new(Vec::new()));
        let tell = told.clone();
        let core = Core::new(
            Arc::new(HttpUpstream::new(Url::parse(address).unwrap())),
            Arc::new(move |asked| tell.lock().unwrap().push(asked)),
        );
        Bench {
            core: Arc::new(core),
            told,
        }
    }

    /// The answer to the call `method`, which has the status 200.
    fn call(&self, method: &str, params: Value) -> Value {
        let request = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params});
        let answer = self.core.answer(request.to_string().as_bytes());
        assert_eq!(answer.status, 200);
        let answer = json(&answer);
        assert_eq!(
            (&answer["jsonrpc"], &answer["id"]),
            (&json!("2.0"), &json!(7))
        );
        answer
    }

    /// What was told since the last look.
    fn told(&self) -> Vec<Asked> {
        std::mem::take(&mut *self.told.lock().unwrap())
    }
}

fn json(answer: &Answer) -> Value {
    serde_json::from_slice(&answer.body).unwrap()
}

/// The next request the fake heard.
fn heard(asked: &Receiver<Heard>) -> Heard {
    asked.recv_timeout(BOUND).expect("no request came")
}

/// A result of the fields S and P in `dir`: 4 x 3 x 5 voxels of 10 um from (10, 20, 30) um, at
/// 0, 0.1 and 20 s.
fn result(dir: &Path) -> PathBuf {
    let store = dir.join("result.zarr");
    std::fs::create_dir_all(&store).unwrap();
    Result5Builder::new([4, 3, 5], 10.0, &[0.0, 0.1, 20.0])
        .field("S", "mM", |_, _, _, _| 1.0)
        .field("P", "mM", |_, _, _, _| 0.0)
        .write(&store);
    store
}

/// A saved run, as the service lists it.
fn saved(id: &str, store: &Path) -> Value {
    json!({"id": id, "geometry": "channel", "composition": "channel", "created": "today",
        "store": store, "studio": false})
}

/// The script of a service with one saved run, `run-1`, of the result `store`.
fn listing(store: &Path) -> Value {
    json!({"results": {"runs.list": {"available": [], "examples": [],
        "runs": [saved("run-1", store)]}}})
}

#[test]
fn a_call_studio_does_not_know_passes_byte_for_byte() {
    // (its spaces, its numbers and its characters as they stand)
    let answer =
        "{\"jsonrpc\": \"2.0\",  \"id\": 1, \"result\": [1.50, 1e2, \"\\u00b5m\", \"\u{b5}m\"]}\n";
    let fake = FakeCompose::start(&json!({
        "bodies": {"library.list": answer, "runs.list": answer},
        "errors": {"composition.open": {"code": 1, "message": "It is not there."}},
    }));
    let bench = Bench::new(&fake.address);
    for method in ["library.list", "runs.list"] {
        let request = format!(
            "{{ \"jsonrpc\":\"2.0\", \"id\":1,\"params\":{{\"x\":1.50}}, \"method\":\"{method}\"}} "
        );
        let got = bench.core.answer(request.as_bytes());
        assert_eq!((got.status, got.body), (200, answer.as_bytes().to_vec()));
        let heard = heard(&fake.asked);
        assert_eq!(heard.body, request.as_bytes());
        assert!(heard.head.starts_with("POST /rpc "), "{}", heard.head);
        let head = heard.head.to_ascii_lowercase();
        assert!(
            head.contains("content-type: application/json\r\n"),
            "{head}"
        );
        for header in ["\norigin:", "\ncookie:", "\nreferer:", "\nauthorization:"] {
            assert!(!head.contains(header), "{head}");
        }
    }
    // an error of the service, one of no method, and what is no JSON
    let refused = bench.call("composition.open", json!({"path": "none"}));
    assert_eq!(
        refused["error"],
        json!({"code": 1, "message": "It is not there."})
    );
    assert_eq!(bench.call("no.such", json!({}))["error"]["code"], -32601);
    assert_eq!(json(&bench.core.answer(b"{"))["error"]["code"], -32700);
    // a notification has no answer
    let notification = json!({"jsonrpc": "2.0", "method": "library.list"}).to_string();
    let got = bench.core.answer(notification.as_bytes());
    assert_eq!((got.status, got.body), (204, Vec::new()));
    assert!(bench.told().is_empty());
}

#[test]
fn a_batch_or_a_call_too_large_does_not_reach_the_service() {
    let fake = FakeCompose::start(&json!({}));
    let bench = Bench::new(&fake.address);
    for batch in [
        "[]",
        " \n[{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"runs.open\"}]",
    ] {
        let got = bench.core.answer(batch.as_bytes());
        assert_eq!(got.status, 200);
        let got = json(&got);
        assert_eq!(
            (&got["id"], &got["error"]["code"]),
            (&Value::Null, &json!(-32600))
        );
    }
    assert_eq!(bench.core.answer(&vec![b' '; BODY_LIMIT + 1]).status, 413);
    assert!(fake.asked.try_recv().is_err());
}

#[test]
fn a_result_is_opened_at_its_field_time_and_slice() {
    let dir = tempfile::tempdir().unwrap();
    let store = result(dir.path());
    let fake = FakeCompose::start(&listing(&store));
    let bench = Bench::new(&fake.address);
    // (whole numbers as JavaScript writes them)
    for (field, time, depth, z) in [("P", json!(20), 2, 55.0), ("S", json!(0.1), 0, 35.0)] {
        let params = json!({"id": "run-1", "field": field, "time": time, "depth": depth});
        let answer = bench.call("runs.open", params);
        assert_eq!(answer["result"], json!({"launched": true}));
        assert_eq!(heard(&fake.asked).method(), "runs.list");
        let open = Asked::OpenResult {
            store: store.clone(),
            field: field.to_owned(),
            time: time.as_f64().unwrap(),
            z_um: z,
        };
        assert_eq!(bench.told(), [open]);
    }
    assert!(fake.asked.try_recv().is_err());
}

#[test]
fn runs_open_without_a_field_is_the_editors_preview() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("result.zarr");
    let preview = json!({"grid": [2, 1, 1], "times": [0.5], "fields": {"S": "AAAAAA=="},
        "saved": saved("run-1", &store)});
    let fake = FakeCompose::start(&json!({"results": {"runs.open": preview}}));
    let bench = Bench::new(&fake.address);
    let answer = bench.call("runs.open", json!({"id": "run-1"}));
    let mut expected = preview;
    expected["saved"]["studio"] = true.into();
    assert_eq!(answer["result"], expected);
    assert_eq!(heard(&fake.asked).method(), "runs.open");
    assert!(bench.told().is_empty());
}

#[test]
fn a_field_time_or_depth_that_is_not_there_is_refused_in_words() {
    let dir = tempfile::tempdir().unwrap();
    let store = result(dir.path());
    let fake = FakeCompose::start(&listing(&store));
    let bench = Bench::new(&fake.address);
    let refused = |change: Value, words: &str| {
        let mut params = json!({"id": "run-1", "field": "S", "time": 20, "depth": 0});
        for (key, value) in change.as_object().unwrap() {
            params[key] = value.clone();
        }
        let answer = bench.call("runs.open", params);
        assert_eq!(answer["error"]["code"], 1, "{answer}");
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.contains(words), "{message}");
        assert!(message.ends_with('.'), "{message}");
        assert!(bench.told().is_empty());
    };
    refused(json!({"field": "Q"}), "no field Q");
    refused(json!({"field": null}), "names no field");
    refused(json!({"time": 3}), "nothing at 3 s");
    refused(json!({"time": "20"}), "names no time");
    refused(json!({"depth": 5}), "no slice 5");
    for depth in [json!(-1), json!(0.5), json!(null)] {
        refused(json!({"depth": depth}), "names no slice");
    }
    refused(json!({"id": "run-2"}), "no saved run run-2");
    refused(json!({"id": 1}), "names no run");
    // a text of any length is cut
    let long = "Q".repeat(5000);
    let answer = bench.call(
        "runs.open",
        json!({"id": "run-1", "field": long, "time": 0}),
    );
    assert!(answer["error"]["message"].as_str().unwrap().len() < 400);
}

#[test]
fn a_store_that_is_not_here_or_is_none_is_refused_in_words() {
    let dir = tempfile::tempdir().unwrap();
    let refused = |store: &Path, words: &str| {
        let fake = FakeCompose::start(&listing(store));
        let bench = Bench::new(&fake.address);
        let params = json!({"id": "run-1", "field": "S", "time": 20, "depth": 0});
        let answer = bench.call("runs.open", params);
        assert_eq!(answer["error"]["code"], 1, "{answer}");
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.contains(words), "{message}");
        assert!(message.ends_with('.'), "{message}");
        assert!(bench.told().is_empty());
    };
    refused(&dir.path().join("gone.zarr"), "not on this machine");
    // (a path that is not whole would be looked for in Studio's own folder)
    refused(Path::new("result.zarr"), "not on this machine");
    let store = dir.path().join("other.zarr");
    std::fs::create_dir(&store).unwrap();
    let root = store.join("zarr.json");
    std::fs::write(&root, "{\"attributes\": ").unwrap();
    refused(&store, "cannot be read");
    std::fs::write(&root, "{\"attributes\": {}}").unwrap();
    refused(&store, "not a result of the voxel engine");
    for other in ["[]", "3", "{\"attributes\": [1]}"] {
        std::fs::write(&root, other).unwrap();
        refused(&store, "not a result of the voxel engine");
    }
    let old = json!({"attributes": {"voxstrata": {"contract": "result/1"}}});
    std::fs::write(&root, old.to_string()).unwrap();
    refused(&store, "not a result of the voxel engine");
    // as much is read as of any store
    let large = std::fs::File::create(&root).unwrap();
    large
        .set_len(voxstrata_io::zarr3::MAX_METADATA_BYTES + 1)
        .unwrap();
    refused(&store, "larger than 32 MiB");
}

#[test]
fn a_list_of_runs_the_service_does_not_give_is_said() {
    let params = json!({"id": "run-1", "field": "S", "time": 20, "depth": 0});
    let refused = json!({"errors": {"runs.list": {"code": 1, "message": "The folder is locked."}}});
    let bench = Bench::new(&FakeCompose::start(&refused).address);
    let answer = bench.call("runs.open", params.clone());
    assert_eq!(
        answer["error"],
        json!({"code": 1, "message": "The folder is locked."})
    );
    for unread in [
        json!({"bodies": {"runs.list": "none"}}),
        json!({"results": {"runs.list": 3}}),
    ] {
        let bench = Bench::new(&FakeCompose::start(&unread).address);
        let answer = bench.call("runs.open", params.clone());
        assert_eq!(answer["error"]["code"], 1, "{answer}");
        let message = answer["error"]["message"].as_str().unwrap();
        assert!(message.contains("list of saved runs"), "{message}");
    }
}

#[test]
fn the_archive_of_a_study_is_told_and_the_answer_unchanged() {
    let zip = b"PK\x03\x04 not a real archive".to_vec();
    let answer = |archive: &str| {
        format!(
            "{{\"jsonrpc\": \"2.0\", \"id\": 7, \"result\": {{\"edge_um\": 50.0, \"archive\": \"{archive}\"}}}}"
        )
    };
    let params = json!({"composition": {"id": "channel", "name": "Channel"},
        "path": "channel.composition.json", "geometry": "channel"});
    let ask = |body: &str, params: &Value| {
        let fake = FakeCompose::start(&json!({"bodies": {"composition.domains": body}}));
        let bench = Bench::new(&fake.address);
        let request = json!({"jsonrpc": "2.0", "id": 7, "method": "composition.domains",
            "params": params});
        let got = bench.core.answer(request.to_string().as_bytes());
        assert_eq!((got.status, got.body), (200, body.as_bytes().to_vec()));
        bench.told()
    };
    let whole = answer(&BASE64_STANDARD.encode(&zip));
    let study = |composition: Option<&str>| Asked::Study {
        id: "channel".to_owned(),
        geometry: "channel".to_owned(),
        composition: composition.map(str::to_owned),
        archive: zip.clone().into(),
    };
    assert_eq!(
        ask(&whole, &params),
        [study(Some("channel.composition.json"))]
    );
    // one that was never saved has no path
    let mut unsaved = params.clone();
    unsaved.as_object_mut().unwrap().remove("path");
    assert_eq!(ask(&whole, &unsaved), [study(None)]);
    // what Studio cannot read passes all the same
    let none = "{\"jsonrpc\": \"2.0\", \"id\": 7, \"result\": {\"domains\": {}}}";
    for unread in [&answer("not base64!"), none, "none", "[1]", "3"] {
        assert_eq!(ask(unread, &params), []);
    }
    assert_eq!(ask(&whole, &json!({"geometry": "channel"})), []);
}

#[test]
fn a_long_simulation_does_not_hold_the_other_calls_and_is_said_to_run() {
    let dir = tempfile::tempdir().unwrap();
    let (store, done) = (dir.path().join("result.zarr"), dir.path().join("done"));
    let fake = FakeCompose::start(&json!({
        "results": {"composition.simulate": {"times": [0.5], "saved": saved("run-1", &store)},
            "library.list": ["one"]},
        "held": {"composition.simulate": done},
    }));
    let bench = Bench::new(&fake.address);
    assert!(!bench.core.simulating());
    let (answered, answer) = channel();
    let core = bench.core.clone();
    std::thread::spawn(move || {
        let request = json!({"jsonrpc": "2.0", "id": 1, "method": "composition.simulate",
            "params": {"composition": {"id": "channel"}, "geometry": "channel"}});
        let _ = answered.send(core.answer(request.to_string().as_bytes()));
    });
    assert_eq!(heard(&fake.asked).method(), "composition.simulate");
    assert!(bench.core.simulating());
    // others are answered meanwhile (on a thread, so that one that is held fails the test)
    let (others, other) = channel();
    for _ in 0..4 {
        let (core, others) = (bench.core.clone(), others.clone());
        std::thread::spawn(move || {
            let request = json!({"jsonrpc": "2.0", "id": 2, "method": "library.list"});
            let _ = others.send(core.answer(request.to_string().as_bytes()));
        });
    }
    for _ in 0..4 {
        let other = other.recv_timeout(BOUND).expect("a call was held");
        assert_eq!(json(&other)["result"], json!(["one"]));
    }
    assert!(answer.try_recv().is_err());
    assert!(bench.core.simulating());
    assert!(bench.told().is_empty());
    std::fs::write(&done, "").unwrap();
    let answer = json(
        &answer
            .recv_timeout(BOUND)
            .expect("the simulation did not end"),
    );
    assert_eq!(answer["result"]["saved"]["id"], "run-1");
    assert!(!bench.core.simulating());
    let simulated = Asked::Simulated {
        id: "run-1".to_owned(),
        store,
    };
    assert_eq!(bench.told(), [simulated]);
}

#[test]
fn the_editors_files_pass_with_their_type() {
    let fake = FakeCompose::start(&json!({"files": {
        "/": {"type": "text/html", "text": "<title>Editor</title>"},
        "/assets/a.css": {"type": "text/css", "text": "a { color: red }"},
    }}));
    let bench = Bench::new(&fake.address);
    let css = bench.core.page(Method::Get, "/assets/a.css?v=1").unwrap();
    assert_eq!(
        (css.status, css.content_type.as_deref()),
        (200, Some("text/css"))
    );
    assert_eq!(css.body, b"a { color: red }");
    let asked = heard(&fake.asked).head;
    assert!(asked.starts_with("GET /assets/a.css?v=1 "), "{asked}");
    assert!(!asked.to_ascii_lowercase().contains("\ncookie:"), "{asked}");
    let index = bench.core.page(Method::Get, "/").unwrap();
    assert_eq!(index.content_type.as_deref(), Some("text/html"));
    heard(&fake.asked);
    // the service answers no HEAD: its status passes too
    let head = bench.core.page(Method::Head, "/").unwrap();
    assert_eq!((head.status, head.body), (501, Vec::new()));
    assert!(heard(&fake.asked).head.starts_with("HEAD / "));
    // no path leads to another host
    for path in [
        "//example.invalid/a",
        "@example.invalid/a",
        "http://example.invalid/a",
    ] {
        assert_eq!(bench.core.page(Method::Get, path).unwrap().status, 200);
        heard(&fake.asked);
    }
}

#[test]
fn saved_results_offer_open_in_studio() {
    let store = Path::new("/results/run-1/result.zarr");
    let list = json!({"available": ["channel"], "examples": [{"studio": "kept"}],
        "runs": [saved("run-1", store), saved("run-2", store)]});
    let simulated = json!({"fields": {"S": "AAAAAA=="}, "times": [0.1, 1e-9],
        "saved": saved("run-1", store)});
    let fake = FakeCompose::start(&json!({"results": {
        "runs.list": list, "composition.simulate": simulated}}));
    let bench = Bench::new(&fake.address);
    let mut expected = list;
    for run in expected["runs"].as_array_mut().unwrap() {
        run["studio"] = true.into();
    }
    assert_eq!(bench.call("runs.list", json!({}))["result"], expected);
    let mut expected = simulated;
    expected["saved"]["studio"] = true.into();
    let answer = bench.call("composition.simulate", json!({"geometry": "channel"}));
    assert_eq!(answer["result"], expected);
}

#[test]
fn a_service_that_is_gone_is_said() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let gone = |address: &str| {
        let bench = Bench::new(address);
        let error = json!({"code": -32603, "message": GONE});
        assert_eq!(bench.call("library.list", json!({}))["error"], error);
        assert_eq!(
            bench.call("composition.simulate", json!({}))["error"],
            error
        );
        assert!(!bench.core.simulating());
        let open = json!({"id": "run-1", "field": "S", "time": 0, "depth": 0});
        assert_eq!(bench.call("runs.open", open)["error"], error);
        let page = bench.core.page(Method::Get, "/").unwrap_err();
        assert_eq!(
            (&page, page.to_string().as_str()),
            (&UpstreamError::Gone, GONE)
        );
        assert!(bench.told().is_empty());
    };
    gone(&address);
    // one that ends while it is asked
    let ending = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", ending.local_addr().unwrap());
    std::thread::spawn(move || ending.incoming().for_each(drop));
    gone(&address);
}

/// Runs only where `VOXSTRATA_COMPOSE_PYTHON` names a Python with the real service.
#[test]
fn the_real_service_lists_its_compositions() {
    use supervised::{Watched, launch, lines, lines_of};
    use voxstrata_compute::process::Stream;

    let Some(python) = std::env::var_os("VOXSTRATA_COMPOSE_PYTHON") else {
        println!("skipped: VOXSTRATA_COMPOSE_PYTHON names no Python");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (root, results) = (dir.path().join("root"), dir.path().join("results"));
    std::fs::create_dir(&root).unwrap();
    // (-B: it leaves no compiled files beside its sources)
    let mut service = launch(
        PathBuf::from(python),
        &["-B", "-m", "voxstrata_models.compose", "serve"],
    );
    for (option, value) in [
        ("--host", "127.0.0.1".into()),
        ("--port", "0".into()),
        ("--root", root.clone().into_os_string()),
        ("--results", results.into_os_string()),
    ] {
        service.args.extend([option.into(), value]);
    }
    service.dir = Some(dir.path().to_owned());
    let mut service = Watched::start(service);
    service.until("the line of the service", |events| {
        !service_line(&lines_of(events, Stream::Stdout)).is_empty()
            || events
                .iter()
                .any(|e| matches!(e, voxstrata_compute::process::ProcessEvent::Ended(_)))
    });
    let address = service_line(&lines_of(&service.events, Stream::Stdout)).to_owned();
    assert!(
        !address.is_empty(),
        "it ended: {:?}",
        lines(&service.events)
    );
    let bench = Bench::new(&address);
    assert_eq!(
        bench.call("composition.list", json!({}))["result"],
        json!([])
    );
    // each has its id
    let own = json!({"id": "channel", "name": "Channel"});
    std::fs::write(root.join("channel.composition.json"), own.to_string()).unwrap();
    let listed = bench.call("composition.list", json!({}));
    let listed = listed["result"].as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert!(
        listed.iter().all(|entry| entry["id"].is_string()),
        "{listed:?}"
    );
    service.process.stop();
    service.end();
}

/// The address at the end of the line of a service that listens; empty where it is not among
/// `lines`.
fn service_line<'a>(lines: &[&'a str]) -> &'a str {
    lines
        .iter()
        .find(|line| line.starts_with("Serving "))
        .and_then(|line| line.rsplit(' ').next())
        .unwrap_or_default()
}

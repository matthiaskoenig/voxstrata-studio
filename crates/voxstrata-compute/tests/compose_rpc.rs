//! The RPC core between the model editor and its service: what it answers itself, what it tells of
//! and what it passes on. The service is a fake but in one test.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use supervised::BOUND;
use voxstrata_compute::compose::rpc::{Answer, Asked, BODY_LIMIT, Core};
use voxstrata_compute::compose::upstream::{HttpUpstream, UpstreamError};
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
fn the_answer_to_a_call_studio_does_not_know_passes_byte_for_byte() {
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
        // (the call itself is written out again from what the core read)
        let read: Value = serde_json::from_str(&request).unwrap();
        assert_eq!(heard.body, read.to_string().as_bytes());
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
    // an error of the service and one of no method
    let refused = bench.call("composition.open", json!({"path": "none"}));
    assert_eq!(
        refused["error"],
        json!({"code": 1, "message": "It is not there."})
    );
    assert_eq!(bench.call("no.such", json!({}))["error"]["code"], -32601);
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

/// `text` as UTF-16, the low byte first, behind its mark.
fn utf16(text: &str) -> Vec<u8> {
    let units = std::iter::once(0xfeff).chain(text.encode_utf16());
    units.flat_map(u16::to_le_bytes).collect()
}

#[test]
fn what_the_core_cannot_read_as_one_call_never_reaches_the_service() {
    // (a reader that takes more than Studio's, as the service's does, would open a result in a
    // window of its own, or simulate, unheard)
    let dir = tempfile::tempdir().unwrap();
    let fake = FakeCompose::start(&listing(&result(dir.path())));
    let bench = Bench::new(&fake.address);
    let open = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"runs.open\",\
        \"params\":{\"id\":\"run-1\",\"field\":\"S\",\"time\":0.1,\"depth\":0}}";
    let simulate =
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"composition.simulate\",\"params\":{}}";
    let with = |params: &str| open.replace("\"depth\":0", &format!("\"depth\":0,{params}"));
    let deep = with(&format!("\"x\":{}{}", "[".repeat(200), "]".repeat(200)));
    let no_json: Vec<(&str, Vec<u8>)> = vec![
        (
            "a mark before a call",
            [b"\xef\xbb\xbf", open.as_bytes()].concat(),
        ),
        (
            "a mark before a batch",
            format!("\u{feff}[{open},{simulate}]").into_bytes(),
        ),
        ("UTF-16", utf16(open)),
        ("UTF-16 of a batch", utf16(&format!("[{simulate}]"))),
        ("NaN", with("\"x\":NaN").into_bytes()),
        ("Infinity", with("\"x\":-Infinity").into_bytes()),
        ("half a pair", with("\"x\":\"\\ud800\"").into_bytes()),
        ("200 levels", deep.into_bytes()),
        (
            "a second call behind the first",
            format!("{open}{simulate}").into_bytes(),
        ),
        ("text behind the call", format!("{simulate} x").into_bytes()),
        (
            "bytes that are no text",
            [open.as_bytes(), b"\xff"].concat(),
        ),
        ("half a call", b"{".to_vec()),
        ("nothing", Vec::new()),
    ];
    let no_call: Vec<(&str, Vec<u8>)> = vec![
        ("a batch", format!("[{open}]").into_bytes()),
        (
            "a batch behind spaces",
            format!(" \t\r\n[{simulate}]").into_bytes(),
        ),
        ("an empty batch", b"[]".to_vec()),
        ("a text", b"\"runs.open\"".to_vec()),
        ("a number", b"1".to_vec()),
        ("null", b"null".to_vec()),
    ];
    let cases = no_json
        .iter()
        .map(|case| (-32700, case))
        .chain(no_call.iter().map(|case| (-32600, case)));
    for (code, (name, body)) in cases {
        let got = bench.core.answer(body);
        assert_eq!(got.status, 200, "{name}");
        let got = json(&got);
        assert_eq!(
            (&got["jsonrpc"], &got["id"], &got["error"]["code"]),
            (&json!("2.0"), &Value::Null, &json!(code)),
            "{name}: {got}"
        );
        assert!(!bench.core.simulating(), "{name}");
        let reached = fake.asked.try_recv().map(|heard| heard.body);
        assert!(reached.is_err(), "{name} reached the service: {reached:?}");
        assert!(bench.told().is_empty(), "{name}");
    }
}

/// A call is written out again from what was read of it, and a number may be longer then.
#[test]
fn a_call_that_is_too_large_as_it_is_sent_on_does_not_reach_the_service() {
    let fake = FakeCompose::start(&json!({"results": {"library.list": ["one"]}}));
    let bench = Bench::new(&fake.address);
    // (`1e9` is sent on as `1000000000.0`)
    let numbers = vec!["1e9"; 4_000_000].join(",");
    let call = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"library.list\",\"params\":[{numbers}]}}"
    );
    assert!(call.len() <= BODY_LIMIT);
    let got = bench.core.answer(call.as_bytes());
    assert_eq!(got.status, 413);
    assert_eq!(json(&got)["id"], json!(1));
    assert!(fake.asked.try_recv().is_err());
    assert!(bench.told().is_empty());
}

#[test]
fn the_service_hears_the_call_as_the_core_read_it() {
    let fake = FakeCompose::start(&json!({"results": {"library.list": ["one"]}}));
    let bench = Bench::new(&fake.address);
    // of a key written twice both readers keep the last: the service gets no first to weigh
    let twice = "{\"method\":\"runs.open\",\"params\":{\"field\":\"S\"},\"jsonrpc\":\"2.0\",\
        \"id\":1, \"method\":\"library.list\",\"params\":{\"x\":1.50,\"unit\":\"\\u00b5m\"}}";
    let got = bench.core.answer(twice.as_bytes());
    assert_eq!(json(&got)["result"], json!(["one"]));
    let heard = heard(&fake.asked);
    // (written out from what was read: each key once, in whatever order, a number as it is
    // written again, a letter as itself)
    let sent = String::from_utf8(heard.body).unwrap();
    for part in [
        "\"method\":\"library.list\"",
        "\"x\":1.5",
        "\"unit\":\"\u{b5}m\"",
        "\"jsonrpc\":\"2.0\"",
        "\"id\":1",
    ] {
        assert_eq!(sent.matches(part).count(), 1, "{part} in {sent}");
    }
    for part in ["runs.open", "field", "1.50", "\\u00b5", ", "] {
        assert!(!sent.contains(part), "{part} in {sent}");
    }
    let read: Value = serde_json::from_str(&sent).unwrap();
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "library.list",
        "params": {"x": 1.5, "unit": "\u{b5}m"}});
    assert_eq!(read, call);
    assert!(bench.told().is_empty());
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
    let css = bench.core.page("/assets/a.css?v=1").unwrap();
    assert_eq!(
        (css.status, css.content_type.as_deref()),
        (200, Some("text/css"))
    );
    assert_eq!(css.body, b"a { color: red }");
    let asked = heard(&fake.asked).head;
    assert!(asked.starts_with("GET /assets/a.css?v=1 "), "{asked}");
    assert!(!asked.to_ascii_lowercase().contains("\ncookie:"), "{asked}");
    let index = bench.core.page("/").unwrap();
    assert_eq!(index.content_type.as_deref(), Some("text/html"));
    heard(&fake.asked);
    // no path leads to another host
    for path in [
        "//example.invalid/a",
        "@example.invalid/a",
        "http://example.invalid/a",
    ] {
        assert_eq!(bench.core.page(path).unwrap().status, 200);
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
    // one that ends each call as it comes (the port of a listener that is dropped may be another
    // test's by the time it is asked)
    let ending = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", ending.local_addr().unwrap());
    std::thread::spawn(move || ending.incoming().for_each(drop));
    // and one nothing listens at (no program may listen on port 1 without the system's leave)
    for address in [address.as_str(), "http://127.0.0.1:1"] {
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
        let page = bench.core.page("/").unwrap_err();
        assert_eq!(
            (&page, page.to_string().as_str()),
            (&UpstreamError::Gone, GONE)
        );
        assert!(bench.told().is_empty());
    }
}

#[test]
fn a_service_that_takes_too_long_is_said_to_be_at_work_and_not_gone() {
    let dir = tempfile::tempdir().unwrap();
    let done = dir.path().join("done");
    let fake = FakeCompose::start(&json!({
        "results": {"composition.simulate": {}},
        "held": {"composition.simulate": done},
    }));
    let upstream = HttpUpstream::within(Url::parse(&fake.address).unwrap(), Duration::from_secs(1));
    let core = Core::new(Arc::new(upstream), Arc::new(|_| {}));
    let request = json!({"jsonrpc": "2.0", "id": 7, "method": "composition.simulate"});
    let answer = json(&core.answer(request.to_string().as_bytes()));
    assert_eq!(
        answer["error"],
        json!({"code": -32603, "message": "The model editor's service gave no answer within 1 s. \
            It may still be at work: try again later, or restart it in Studio."})
    );
    assert!(!core.simulating());
    std::fs::write(&done, "").unwrap();
}

#[test]
fn a_simulation_counts_until_studio_is_told_of_its_result() {
    // (the window asks before it closes over a simulation: between the answer of the service
    // and the telling there is the reading of up to 256 MiB)
    let store = Path::new("/results/run-1/result.zarr");
    let fake = FakeCompose::start(&json!({"results": {
        "composition.simulate": {"times": [0.5], "saved": saved("run-1", store)}}}));
    let core: Arc<OnceLock<Arc<Core>>> = Arc::default();
    let (seen, at_the_telling) = channel();
    let own = core.clone();
    let told = move |_| {
        let _ = seen.send(own.get().unwrap().simulating());
    };
    let upstream = HttpUpstream::new(Url::parse(&fake.address).unwrap());
    let made = core.get_or_init(|| Arc::new(Core::new(Arc::new(upstream), Arc::new(told))));
    let request = json!({"jsonrpc": "2.0", "id": 7, "method": "composition.simulate"});
    assert_eq!(made.answer(request.to_string().as_bytes()).status, 200);
    assert_eq!(at_the_telling.try_recv(), Ok(true));
    assert!(!made.simulating());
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

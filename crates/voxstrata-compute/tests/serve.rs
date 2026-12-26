//! The client of `voxstrata serve` against an in-process fake server on `127.0.0.1:0`
//! ([`testing::FakeServe`]).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use voxstrata_compute::serve::testing::{self, FakeServe};
use voxstrata_compute::serve::{
    RunRequest, RunState, ServeClient, ServeError, ServeMessage, StoreEntry, StreamEvent, Url,
};

fn store(path: &str, written: u32) -> StoreEntry {
    testing::store(path, written, 3)
}

fn client(fake: &FakeServe, token: Option<&str>) -> ServeClient {
    match token {
        Some(token) => ServeClient::with_token(fake.base().clone(), token),
        None => ServeClient::new(fake.base().clone(), None),
    }
}

/// The stream open with `stores` and no runs.
fn open(stores: Vec<StoreEntry>) -> StreamEvent {
    StreamEvent::Open {
        stores,
        runs: Vec::new(),
    }
}

/// The events within `wait`, until `done` says enough.
fn collect(
    stream: &voxstrata_compute::serve::EventStream,
    wait: Duration,
    mut done: impl FnMut(&[StreamEvent]) -> bool,
) -> Vec<StreamEvent> {
    let until = Instant::now() + wait;
    let mut got = Vec::new();
    while Instant::now() < until && !done(&got) {
        if let Some(e) = stream.next_within(Duration::from_millis(50)) {
            got.push(e);
        }
    }
    got
}

#[test]
fn a_server_root_lists_its_stores() {
    let fake = FakeServe::start(vec![store("runs/a", 3), store("runs/b", 1)], None);
    let client = client(&fake, None);
    let info = pollster::block_on(client.info()).unwrap();
    assert_eq!(info.format, "serve-1");
    assert!(info.runs);
    let stores = pollster::block_on(client.stores()).unwrap();
    assert_eq!(stores, vec![store("runs/a", 3), store("runs/b", 1)]);
    assert_eq!(
        client.store_url(&stores[0]),
        format!("{}g/0123456789ab/stores/runs/a/result.zarr", fake.base())
    );
    assert!(pollster::block_on(client.runs()).unwrap().is_empty());
}

#[test]
fn the_list_updates_from_events_and_reconnects_after_a_drop() {
    let fake = FakeServe::start(vec![store("runs/a", 1)], None);
    let stream = client(&fake, None).events(|| {});
    let first = collect(&stream, Duration::from_secs(5), |got| got.len() >= 2);
    assert_eq!(
        first,
        vec![
            open(vec![store("runs/a", 1)]),
            StreamEvent::Message(ServeMessage::Store(store("runs/a", 1)))
        ]
    );
    // a store written further
    fake.event(&ServeMessage::Store(store("runs/a", 2)));
    let next = collect(&stream, Duration::from_secs(5), |got| !got.is_empty());
    assert_eq!(
        next,
        vec![StreamEvent::Message(ServeMessage::Store(store(
            "runs/a", 2
        )))]
    );
    // the connection drops: said, and made again after a second, the stores read anew
    fake.set_stores(vec![store("runs/a", 3)]);
    let dropped = Instant::now();
    fake.drop_streams();
    let again = collect(&stream, Duration::from_secs(8), |got| got.len() >= 3);
    assert!(matches!(
        &again[0],
        StreamEvent::Dropped { retry_in: Some(d), .. } if *d == Duration::from_secs(1)
    ));
    assert_eq!(again[1], open(vec![store("runs/a", 3)]));
    assert!(dropped.elapsed() >= Duration::from_millis(900));
    assert_eq!(
        again[2],
        StreamEvent::Message(ServeMessage::Store(store("runs/a", 3)))
    );
    assert_eq!(fake.connections(), 2);
}

#[test]
fn a_server_needing_a_token_asks_once() {
    let fake = FakeServe::start(vec![store("runs/a", 3)], Some("s3cret"));
    let without = client(&fake, None);
    assert_eq!(
        pollster::block_on(without.info()),
        Err(ServeError::Unauthorized)
    );
    // the events stop at the refusal: no connection again with the wrong token
    let stream = without.events(|| {});
    let got = collect(&stream, Duration::from_secs(3), |got| !got.is_empty());
    assert_eq!(
        got,
        vec![StreamEvent::Dropped {
            error: ServeError::Unauthorized,
            retry_in: None
        }]
    );
    std::thread::sleep(Duration::from_millis(1500));
    // (its info and once its lists)
    assert_eq!(fake.refused(), 2);
    let with = client(&fake, Some("s3cret"));
    assert_eq!(pollster::block_on(with.stores()).unwrap().len(), 1);
}

/// A server which answers every request with `answer`.
fn answering(answer: String) -> Url {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer);
            let _ = write!(stream, "{answer}");
        }
    });
    Url::parse(&format!("http://{addr}/")).unwrap()
}

/// An answer of status `status` holding `body`.
fn http(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    )
}

#[test]
fn an_address_that_is_no_server_says_so_once() {
    // something else answers: a web page, a host without such a file, object storage, another
    // format of the API
    let other = r#"{"type":"info","format":"serve-9","voxstrata":"9.0.0","formats":[],"runs":false,"max_runs":0}"#;
    for answer in [
        http("200 OK", "<html>hello</html>"),
        http("404 Not Found", "<html>none</html>"),
        http("403 Forbidden", "<Error><Code>AccessDenied</Code></Error>"),
        http("200 OK", other),
    ] {
        let page = ServeClient::new(answering(answer.clone()), None);
        assert_eq!(
            pollster::block_on(page.info()),
            Err(ServeError::NoServer),
            "{answer}"
        );
    }
    // a server which answers with its own words is one
    let words = r#"{"type":"error","message":"the host h is not served"}"#;
    let refusing = ServeClient::new(answering(http("403 Forbidden", words)), None);
    assert_eq!(
        pollster::block_on(refusing.info()),
        Err(ServeError::Refused {
            status: 403,
            message: "the host h is not served".to_owned()
        })
    );
}

#[test]
fn an_answer_that_ends_early_is_said_in_studios_words() {
    // (not in those of the library that reads it)
    let half = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 400\r\n\
        Connection: close\r\n\r\n{\"type\":\"info\",";
    let ending = ServeClient::new(answering(half.to_owned()), None);
    assert_eq!(
        pollster::block_on(ending.info()),
        Err(ServeError::Network("the connection broke off".to_owned()))
    );
}

#[test]
fn an_address_nothing_answers_at_is_not_reached() {
    // nothing listens on the port, or the connection closes without an answer
    let down = FakeServe::start(Vec::new(), None);
    down.set_down(true);
    for base in [
        Url::parse("http://127.0.0.1:1/").unwrap(),
        down.base().clone(),
    ] {
        let e = pollster::block_on(ServeClient::new(base.clone(), None).info()).unwrap_err();
        assert!(matches!(e, ServeError::Unreachable(_)), "{base}: {e:?}");
    }
    // up again it answers
    down.set_down(false);
    assert!(pollster::block_on(client(&down, None).info()).is_ok());
}

#[test]
fn a_store_made_again_is_found_at_its_new_address() {
    let fake = FakeServe::start(vec![store("runs/a", 3), store("runs/b", 1)], None);
    let client = client(&fake, None);
    let old = client.store_url(&store("runs/a", 3));
    let now = testing::made_again(store("runs/a", 1), "ba9876543210");
    fake.set_stores(vec![now, store("runs/b", 1)]);
    let current = |url: &str| pollster::block_on(client.current_url(url)).unwrap();
    let expected = format!("{}g/ba9876543210/stores/runs/a/result.zarr", fake.base());
    assert_eq!(current(&old), Some(expected.clone()));
    assert_eq!(
        current(&format!("{}stores/runs/a/result.zarr", fake.base())),
        Some(expected)
    );
    // a store no longer listed, or of another server
    assert_eq!(current(&old.replace("runs/a", "runs/c")), None);
    assert_eq!(current("http://h/g/0123456789ab/stores/runs/a"), None);
}

#[test]
fn a_started_run_streams_and_stop_says_so() {
    let fake = FakeServe::start(Vec::new(), None);
    let client = client(&fake, None);
    let stream = client.events(|| {});
    collect(&stream, Duration::from_secs(5), |got| !got.is_empty());
    let refused = pollster::block_on(client.start(RunRequest {
        study: "nope.json".to_owned(),
        out: "out".to_owned(),
        engine: None,
        voxel_um: None,
        threads: None,
    }));
    assert_eq!(
        refused,
        Err(ServeError::Refused {
            status: 400,
            message: "no study nope.json".to_owned()
        })
    );
    let started = pollster::block_on(client.start(RunRequest {
        study: "study.json".to_owned(),
        out: "out".to_owned(),
        engine: None,
        voxel_um: Some(20.0),
        threads: Some(4),
    }))
    .unwrap();
    assert_eq!(started.state, RunState::Running);
    let got = collect(&stream, Duration::from_secs(5), |got| !got.is_empty());
    assert_eq!(got, vec![StreamEvent::Message(ServeMessage::Run(started))]);
    let stopped = pollster::block_on(client.stop("r1")).unwrap();
    assert_eq!(stopped.state, RunState::Stopped);
    let got = collect(&stream, Duration::from_secs(5), |got| !got.is_empty());
    assert_eq!(got, vec![StreamEvent::Message(ServeMessage::Run(stopped))]);
}

#[test]
fn a_client_asks_with_a_token_only_the_server_it_was_given_for() {
    use voxstrata_compute::serve::Credential;
    let locked = FakeServe::start(vec![store("runs/a", 3)], Some("s3cret"));
    let other = FakeServe::start(vec![store("runs/b", 3)], Some("s3cret"));
    let given = Credential::new(locked.base().as_str(), "s3cret");
    // its own server takes it
    let own = ServeClient::new(locked.base().clone(), given.clone());
    assert!(own.credential().is_some());
    assert!(pollster::block_on(own.stores()).is_ok());
    // a client of another server is not given it: that server, which would take the very same
    // token, is asked without one
    let foreign = ServeClient::new(other.base().clone(), given);
    assert!(foreign.credential().is_none());
    assert_eq!(
        pollster::block_on(foreign.stores()).unwrap_err(),
        ServeError::Unauthorized
    );
}

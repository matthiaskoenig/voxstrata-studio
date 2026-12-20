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
    ServeClient::new(fake.base().clone(), token.map(str::to_owned))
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
            StreamEvent::Open,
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
    assert_eq!(again[1], StreamEvent::Open);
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
    assert_eq!(fake.connections(), 1);
    let with = client(&fake, Some("s3cret"));
    assert_eq!(pollster::block_on(with.stores()).unwrap().len(), 1);
}

#[test]
fn an_address_that_is_no_server_says_so_once() {
    // nothing listens
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let nobody = ServeClient::new(
        Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap(),
        None,
    );
    assert_eq!(pollster::block_on(nobody.info()), Err(ServeError::NoServer));
    // something else listens: a web page
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer);
            let body = "<html>hello</html>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let page = ServeClient::new(Url::parse(&format!("http://{addr}/")).unwrap(), None);
    assert_eq!(pollster::block_on(page.info()), Err(ServeError::NoServer));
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

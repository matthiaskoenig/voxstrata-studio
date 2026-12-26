//! The requests and the event streams of a server natively, over ureq: a request blocks the read
//! that runs it (each runs on a thread of its own), an event stream reads on a thread.

use std::io::Read;
use std::time::Duration;

use super::{
    BROKE_OFF, Ended, SENT_ON, ServeClient, ServeError, Sink, SseParser, StreamEvent, after,
};
use voxstrata_data::Credential;

/// The longest a request may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The longest the start of an answer may take.
const CONNECT: Duration = Duration::from_secs(10);

fn agent(timeout: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(timeout)
        .timeout_connect(Some(CONNECT))
        .timeout_recv_response(Some(CONNECT))
        // (followed, another host would have what is asked)
        .max_redirects(0)
        .build()
        .new_agent()
}

/// What a request which got no answer means: nothing answers there, or what does speaks no HTTP.
fn lost(e: ureq::Error) -> ServeError {
    match e {
        ureq::Error::Protocol(_) | ureq::Error::BadUri(_) => ServeError::NoServer,
        ureq::Error::ConnectionFailed
        | ureq::Error::HostNotFound
        | ureq::Error::Io(_)
        | ureq::Error::Timeout(_) => {
            ServeError::Unreachable("Check the address, and that the server runs.".to_owned())
        }
        e => ServeError::Network(e.to_string()),
    }
}

/// The status and the text of the answer to `method` on `url`.
pub(super) async fn request(
    method: &str,
    url: &str,
    credential: Option<&Credential>,
    body: Option<String>,
) -> Result<(u16, String), ServeError> {
    let agent = agent(Some(TIMEOUT));
    let bearer = credential.and_then(|c| c.bearer_for(url));
    let answer = match method {
        "POST" => {
            let mut r = agent.post(url).header("Content-Type", "application/json");
            if let Some(b) = &bearer {
                r = r.header("Authorization", b);
            }
            r.send(body.unwrap_or_default())
        }
        "DELETE" => {
            let mut r = agent.delete(url);
            if let Some(b) = &bearer {
                r = r.header("Authorization", b);
            }
            r.call()
        }
        _ => {
            let mut r = agent.get(url);
            if let Some(b) = &bearer {
                r = r.header("Authorization", b);
            }
            r.call()
        }
    };
    let mut answer = answer.map_err(lost)?;
    let status = answer.status().as_u16();
    if (300..400).contains(&status) {
        return Err(ServeError::Network(SENT_ON.to_owned()));
    }
    let text = answer
        .body_mut()
        .read_to_string()
        .map_err(|_| ServeError::Network(BROKE_OFF.to_owned()))?;
    Ok((status, text))
}

/// Read the events of `client`'s server into `sink` on a thread, connecting again after each drop.
pub(super) fn follow(client: ServeClient, sink: Sink) {
    std::thread::spawn(move || {
        let mut drops = 0;
        while !sink.stopped() {
            let ended = connect(&client, &sink);
            if sink.stopped() {
                return;
            }
            let retry_in = after(&ended, &mut drops);
            if !sink.send(StreamEvent::Dropped {
                error: ended.error,
                retry_in,
            }) {
                return;
            }
            let Some(wait) = retry_in else {
                return;
            };
            let until = std::time::Instant::now() + wait;
            while std::time::Instant::now() < until {
                if sink.stopped() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    });
}

/// One connection of an event stream, until it ends.
fn connect(client: &ServeClient, sink: &Sink) -> Ended {
    let opening = match pollster::block_on(client.opening()) {
        Ok(o) => o,
        Err(error) => {
            return Ended {
                opened: false,
                error,
            };
        }
    };
    let url = client.url("api/events");
    let mut r = agent(None).get(&url).header("Accept", "text/event-stream");
    if let Some(bearer) = client.credential().and_then(|c| c.bearer_for(&url)) {
        r = r.header("Authorization", bearer);
    }
    let answer = match r.call() {
        Ok(a) => a,
        Err(e) => {
            return Ended {
                opened: false,
                error: lost(e),
            };
        }
    };
    let status = answer.status().as_u16();
    if (300..400).contains(&status) {
        return Ended {
            opened: false,
            error: ServeError::Network(SENT_ON.to_owned()),
        };
    }
    if !(200..300).contains(&status) {
        let mut answer = answer;
        let text = answer.body_mut().read_to_string().unwrap_or_default();
        return Ended {
            opened: false,
            error: super::refusal(status, &text),
        };
    }
    if !sink.send(opening) {
        return Ended {
            opened: true,
            error: ServeError::Network("closed".into()),
        };
    }
    let mut reader = answer.into_body().into_reader();
    let mut parser = SseParser::default();
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => {
                return Ended {
                    opened: true,
                    error: ServeError::Network("the server ended the events".into()),
                };
            }
            Ok(n) => {
                for data in parser.push(&buffer[..n]) {
                    if !sink.data(&data) {
                        return Ended {
                            opened: true,
                            error: ServeError::Network("closed".into()),
                        };
                    }
                }
                if sink.stopped() {
                    return Ended {
                        opened: true,
                        error: ServeError::Network("closed".into()),
                    };
                }
            }
            Err(_) => {
                return Ended {
                    opened: true,
                    error: ServeError::Network(BROKE_OFF.to_owned()),
                };
            }
        }
    }
}

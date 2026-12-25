//! A stand-in of the model editor's service for tests: JSON-RPC 2.0 over `POST /rpc` and the
//! editor's files over `GET`, as `python -m voxstrata_models.compose serve` answers them, led by
//! a script. In a test's own process it is [`FakeCompose`], as a program the binary `fake-compose`
//! ([`crate::fakes::compose_binary`]).
//!
//! # The script of the answers
//!
//! Every key may be left out.
//!
//! | Key | Meaning |
//! | --- | --- |
//! | `results` | for a method: its result |
//! | `errors` | for a method: its error (`{"code": 1, "message": "..."}`) |
//! | `bodies` | for a method: the text it is answered with, as it stands |
//! | `held` | for a method: a file (a full path) its answer waits for |
//! | `files` | for a path (`/` first): `{"type": "text/css", "text": "..."}`; any other path gets the file of `/`, as the real one answers it |
//!
//! A method in none of these is not known (-32601). As the real service it answers a notification
//! with 204, and `HEAD` with 501.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use serde_json::{Value, json};

use crate::fakes::wait_for;

/// The keys of the answers in a script.
pub const KEYS: [&str; 5] = ["results", "errors", "bodies", "held", "files"];

/// The largest body the service takes.
const BODY_LIMIT: usize = 16 << 20;

/// A request as it came.
#[derive(Debug, Clone)]
pub struct Heard {
    /// Its request line and headers.
    pub head: String,
    /// Its body.
    pub body: Vec<u8>,
}

impl Heard {
    /// The JSON-RPC method it calls; empty where it calls none.
    pub fn method(&self) -> String {
        let call: Value = serde_json::from_slice(&self.body).unwrap_or_default();
        call["method"].as_str().unwrap_or_default().to_owned()
    }
}

/// The service in the background, until the process ends.
pub struct FakeCompose {
    /// Its address, `http://127.0.0.1:<port>`.
    pub address: String,
    /// Each request as it came, told before it is answered.
    pub asked: Receiver<Heard>,
}

impl FakeCompose {
    /// Serve the answers of `script` on a free port of 127.0.0.1. Panics where it cannot, as a
    /// test should.
    pub fn start(script: &Value) -> FakeCompose {
        FakeCompose::bind(script, "127.0.0.1", 0).unwrap_or_else(|e| panic!("the service: {e}"))
    }

    /// Serve the answers of `script` on `port` (0: any free one) of `host`.
    pub fn bind(script: &Value, host: &str, port: u16) -> std::io::Result<FakeCompose> {
        let listener = TcpListener::bind((host, port))?;
        let address = format!("http://{}", listener.local_addr()?);
        let (told, asked) = channel();
        let script = Arc::new(script.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (script, told) = (script.clone(), told.clone());
                std::thread::spawn(move || {
                    let _ = answer(stream, &script, &told);
                });
            }
        });
        Ok(FakeCompose { address, asked })
    }
}

/// Answer the request of `stream`.
fn answer(mut stream: TcpStream, script: &Value, told: &Sender<Heard>) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut head = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
        head.push_str(&line);
    }
    let mut words = head.split_whitespace().map(str::to_owned);
    let (method, path) = (
        words.next().unwrap_or_default(),
        words.next().unwrap_or_default(),
    );
    let path = path.split('?').next().unwrap_or_default();
    if length > BODY_LIMIT {
        return send(&mut stream, "413 Too Large", "text/plain", b"too large");
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    let heard = Heard { head, body };
    let _ = told.send(heard.clone());
    match method.as_str() {
        "POST" if path == "/rpc" => match call(script, &heard)? {
            Some(body) => send(&mut stream, "200 OK", "application/json", body.as_bytes()),
            None => write!(
                stream,
                "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
            ),
        },
        "GET" => {
            let files = &script["files"];
            let file = files.get(path).unwrap_or(&files["/"]);
            match (file["type"].as_str(), file["text"].as_str()) {
                (Some(kind), Some(text)) => send(&mut stream, "200 OK", kind, text.as_bytes()),
                _ => send(
                    &mut stream,
                    "404 Not Found",
                    "text/plain; charset=utf-8",
                    b"The editor is not built.",
                ),
            }
        }
        "POST" => send(&mut stream, "404 Not Found", "text/plain", b"not found"),
        _ => write!(
            stream,
            "HTTP/1.1 501 Unsupported method\r\nContent-Type: text/html;charset=utf-8\r\n\
             Connection: close\r\n\r\n"
        ),
    }
}

/// The answer to the call `heard`; none to a notification.
fn call(script: &Value, heard: &Heard) -> std::io::Result<Option<String>> {
    let Ok(request) = serde_json::from_slice::<Value>(&heard.body) else {
        let error = json!({"code": -32700, "message": "The request is no JSON."});
        let answer = json!({"jsonrpc": "2.0", "id": null, "error": error});
        return Ok(Some(answer.to_string()));
    };
    let method = heard.method();
    if let Some(file) = script["held"][&method].as_str() {
        wait_for(Path::new(file)).map_err(std::io::Error::other)?;
    }
    let Some(id) = request.get("id") else {
        return Ok(None);
    };
    if let Some(body) = script["bodies"][&method].as_str() {
        return Ok(Some(body.to_owned()));
    }
    let mut answer = json!({"jsonrpc": "2.0", "id": id});
    if let Some(error) = script["errors"].get(&method) {
        answer["error"] = error.clone();
    } else if let Some(result) = script["results"].get(&method) {
        answer["result"] = result.clone();
    } else {
        let message = format!("There is no method '{method}'.");
        answer["error"] = json!({"code": -32601, "message": message});
    }
    Ok(Some(answer.to_string()))
}

/// Send `body` of the type `kind`.
fn send(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)
}

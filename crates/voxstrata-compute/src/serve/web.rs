//! The requests and the event streams of a server in the browser, over `fetch`: the events are
//! read from the streamed body of `/api/events` (an `EventSource` cannot send the bearer token).

use js_sys::{Promise, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{ReadableStreamDefaultReader, Request, RequestInit, Response};

use super::{Ended, ServeClient, ServeError, Sink, SseParser, StreamEvent, after};
use voxstrata_data::Credential;

/// What a request with a token says where the server answers with a redirect.
const REDIRECT_WITH_TOKEN: &str = "the server sends its reader on to another address (a \
     redirect). A request with a token follows none, so that the token reaches no other \
     server. Give the address the server is at now.";

/// The origin of the page.
fn origin() -> String {
    let global = js_sys::global();
    match global.dyn_ref::<web_sys::Window>() {
        Some(window) => window.origin(),
        None => global
            .unchecked_into::<web_sys::WorkerGlobalScope>()
            .origin(),
    }
}

/// What a `fetch` that failed means: a page is not told whether nothing answers or the answer is
/// not its to read.
fn lost(_: JsValue) -> ServeError {
    ServeError::Unreachable(format!(
        "Either no server runs there, or it does not let this page read it (CORS). Check the \
         address, and start the server with --cors {}.",
        origin()
    ))
}

fn fetch(request: &Request) -> Promise {
    let global = js_sys::global();
    if let Some(window) = global.dyn_ref::<web_sys::Window>() {
        window.fetch_with_request(request)
    } else {
        global
            .unchecked_into::<web_sys::WorkerGlobalScope>()
            .fetch_with_request(request)
    }
}

fn new_request(
    method: &str,
    url: &str,
    credential: Option<&Credential>,
    body: Option<&str>,
) -> Result<Request, ServeError> {
    let init = RequestInit::new();
    init.set_method(method);
    let bearer = credential.and_then(|c| c.bearer_for(url));
    // with the token no redirect is followed: a page cannot see where one leads, and the token
    // goes to no other host
    if bearer.is_some() {
        init.set_redirect(web_sys::RequestRedirect::Manual);
    }
    if let Some(body) = body {
        init.set_body(&JsValue::from_str(body));
    }
    let request = Request::new_with_str_and_init(url, &init)
        .map_err(|e| ServeError::Network(format!("{e:?}")))?;
    let headers = request.headers();
    if body.is_some() {
        let _ = headers.set("Content-Type", "application/json");
    }
    if let Some(bearer) = &bearer {
        let _ = headers.set("Authorization", bearer);
    }
    Ok(request)
}

/// The status and the text of the answer to `method` on `url`.
pub(super) async fn request(
    method: &str,
    url: &str,
    credential: Option<&Credential>,
    body: Option<String>,
) -> Result<(u16, String), ServeError> {
    let request = new_request(method, url, credential, body.as_deref())?;
    let answer: Response = JsFuture::from(fetch(&request))
        .await
        .map_err(lost)?
        .unchecked_into();
    if answer.type_() == web_sys::ResponseType::Opaqueredirect {
        return Err(ServeError::Network(REDIRECT_WITH_TOKEN.to_owned()));
    }
    let status = answer.status();
    let text = JsFuture::from(answer.text().map_err(lost)?)
        .await
        .map_err(|e| ServeError::Network(format!("{e:?}")))?
        .as_string()
        .unwrap_or_default();
    Ok((status, text))
}

/// Wait `ms` milliseconds.
async fn sleep(ms: i32) {
    let promise = Promise::new(&mut |resolve, _| {
        let global = js_sys::global();
        if let Some(window) = global.dyn_ref::<web_sys::Window>() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        } else {
            let _ = global
                .unchecked_into::<web_sys::WorkerGlobalScope>()
                .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// Read the events of `client`'s server into `sink` as a task, connecting again after each drop.
pub(super) fn follow(client: ServeClient, sink: Sink) {
    wasm_bindgen_futures::spawn_local(async move {
        let mut drops = 0;
        while !sink.stopped() {
            let ended = connect(&client, &sink).await;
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
            let mut left = wait.as_millis() as i32;
            while left > 0 {
                if sink.stopped() {
                    return;
                }
                sleep(left.min(250)).await;
                left -= 250;
            }
        }
    });
}

/// One connection of an event stream, until it ends.
async fn connect(client: &ServeClient, sink: &Sink) -> Ended {
    let failed = |error| Ended {
        opened: false,
        error,
    };
    let opening = match client.opening().await {
        Ok(o) => o,
        Err(e) => return failed(e),
    };
    let request = match new_request("GET", &client.url("api/events"), client.credential(), None) {
        Ok(r) => r,
        Err(e) => return failed(e),
    };
    let _ = request.headers().set("Accept", "text/event-stream");
    let answer: Response = match JsFuture::from(fetch(&request)).await {
        Ok(a) => a.unchecked_into(),
        Err(e) => return failed(lost(e)),
    };
    if answer.type_() == web_sys::ResponseType::Opaqueredirect {
        return failed(ServeError::Network(REDIRECT_WITH_TOKEN.to_owned()));
    }
    let status = answer.status();
    if !(200..300).contains(&status) {
        let text = match answer.text() {
            Ok(p) => JsFuture::from(p)
                .await
                .ok()
                .and_then(|t| t.as_string())
                .unwrap_or_default(),
            Err(_) => String::new(),
        };
        return failed(super::refusal(status, &text));
    }
    let Some(body) = answer.body() else {
        return failed(ServeError::Network("the events came without a body".into()));
    };
    let reader: ReadableStreamDefaultReader = body.get_reader().unchecked_into();
    if !sink.send(opening) {
        let _ = reader.cancel();
        return Ended {
            opened: true,
            error: ServeError::Network("closed".into()),
        };
    }
    let mut parser = SseParser::default();
    loop {
        let chunk = match JsFuture::from(reader.read()).await {
            Ok(c) => c,
            Err(e) => {
                return Ended {
                    opened: true,
                    error: ServeError::Network(format!("{e:?}")),
                };
            }
        };
        let done = js_sys::Reflect::get(&chunk, &"done".into())
            .ok()
            .and_then(|d| d.as_bool())
            .unwrap_or(true);
        if done {
            return Ended {
                opened: true,
                error: ServeError::Network("the server ended the events".into()),
            };
        }
        let value = js_sys::Reflect::get(&chunk, &"value".into()).unwrap_or(JsValue::NULL);
        let bytes = Uint8Array::new(&value).to_vec();
        for data in parser.push(&bytes) {
            if !sink.data(&data) {
                let _ = reader.cancel();
                return Ended {
                    opened: true,
                    error: ServeError::Network("closed".into()),
                };
            }
        }
        if sink.stopped() {
            let _ = reader.cancel();
            return Ended {
                opened: true,
                error: ServeError::Network("closed".into()),
            };
        }
    }
}

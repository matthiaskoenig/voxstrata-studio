//! A store over HTTP with `Range` requests (the browser's `fetch`), such as `voxstrata serve`.

use std::sync::Arc;

use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, Request, RequestInit, Response};

use super::ranges::{self, Answer, Ends, Transport};
use super::{BoxFuture, ByteRange, Store};
use voxstrata_data::{Credential, DataError};

/// Seconds a read may take before it is given up (a server that never answers would otherwise
/// hold the read, and every brick waiting on its chunk, for good).
pub const TIMEOUT_SECONDS: u32 = 30;

/// A store under a base URL: key `a/b` is `<base>/a/b`, read with the token of its server where
/// one was given for it. Parts of files are asked for by `Range` headers, and must come as such
/// (206). A request which carries the token follows no redirect: a page cannot see where one
/// leads, and the token goes to no other host.
#[derive(Debug, Clone)]
pub struct HttpStore {
    base: String,
    credential: Option<Credential>,
    ends: Arc<Ends>,
}

/// What a read with a token says where its server answers with a redirect.
pub const REDIRECT_WITH_TOKEN: &str = "its server sends the reader on to another address \
     (a redirect). A read with a token follows none, so that the token reaches no other \
     server. Give the address the store is at now.";

/// What the browser threw, in its words: the message of an error, or the text that was thrown.
/// Never as a program prints the value (`JsValue(TypeError: ...)`): it reaches the window.
pub(crate) fn thrown(e: &JsValue) -> String {
    let message = match e.dyn_ref::<js_sys::Error>() {
        Some(error) => String::from(error.message()),
        None => e.as_string().unwrap_or_default(),
    };
    match message.trim() {
        "" => "the browser gave no reason".to_owned(),
        message => message.to_owned(),
    }
}

fn error(what: &str, e: JsValue) -> DataError {
    DataError::Store {
        what: what.to_owned(),
        message: thrown(&e),
    }
}

/// An error of our own wording (not a JavaScript value).
fn failed(what: &str, message: String) -> DataError {
    DataError::Store {
        what: what.to_owned(),
        message,
    }
}

/// The origin of the page (or of the page of this worker).
fn origin() -> String {
    let global = js_sys::global();
    match global.dyn_ref::<web_sys::Window>() {
        Some(window) => window.origin(),
        None => global
            .unchecked_ref::<web_sys::WorkerGlobalScope>()
            .origin(),
    }
}

impl HttpStore {
    /// The store under `base` (its own query, if any, sent with each of its files), read with
    /// `credential` where that was given for its address (else, and with none: no
    /// `Authorization` header).
    pub fn new(base: &str, credential: Option<Credential>) -> HttpStore {
        // (one given for another place is of no use here: it is not kept)
        let credential = credential.filter(|c| c.covers(base));
        // a suffix range is no simple header: of another origin it is asked for first, per file,
        // which a range from a first to a last byte is not (with a token every request is)
        let page = origin();
        let own = base
            .strip_prefix(page.as_str())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']));
        let ends = if own || credential.is_some() {
            Ends::by_suffix()
        } else {
            Ends::by_first_and_last()
        };
        HttpStore {
            base: base.to_owned(),
            credential,
            ends: Arc::new(ends),
        }
    }

    /// The answer to `method` of `key`, after at most [`TIMEOUT_SECONDS`].
    async fn ask(
        &self,
        method: &str,
        key: &str,
        range: Option<String>,
    ) -> Result<(Response, AbortSignal), DataError> {
        let url = self.url(key);
        let init = RequestInit::new();
        init.set_method(method);
        // with the token no redirect is followed (the page is given it unread, and says so)
        if self.credential.as_ref().is_some_and(|c| c.covers(&url)) {
            init.set_redirect(web_sys::RequestRedirect::Manual);
        }
        let signal = AbortSignal::timeout_with_u32(TIMEOUT_SECONDS * 1000);
        init.set_signal(Some(&signal));
        let request = Request::new_with_str_and_init(&url, &init).map_err(|e| error(&url, e))?;
        let headers = request.headers();
        if let Some(range) = range {
            headers.set("Range", &range).map_err(|e| error(&url, e))?;
        }
        let bearer = self.credential.as_ref().and_then(|c| c.bearer_for(&url));
        if let Some(bearer) = &bearer {
            headers
                .set("Authorization", bearer)
                .map_err(|e| error(&url, e))?;
        }
        let global = js_sys::global();
        let promise = if let Some(window) = global.dyn_ref::<web_sys::Window>() {
            window.fetch_with_request(&request)
        } else {
            global
                .unchecked_ref::<web_sys::WorkerGlobalScope>()
                .fetch_with_request(&request)
        };
        let response: Response = JsFuture::from(promise)
            .await
            .map_err(|_| self.lost(&signal))?
            .dyn_into()
            .map_err(|e: JsValue| error(&url, e))?;
        if response.type_() == web_sys::ResponseType::Opaqueredirect {
            return Err(failed(&url, REDIRECT_WITH_TOKEN.to_owned()));
        }
        Ok((response, signal))
    }

    /// What a request which got no answer says. A page's `fetch` tells no more than that it
    /// failed, whether nothing answers or the server does not let the page read it.
    fn lost(&self, signal: &AbortSignal) -> DataError {
        let at = &self.base;
        DataError::Unreachable(if signal.aborted() {
            format!(
                "the server of {at} did not answer in {TIMEOUT_SECONDS} s. Check that it runs, \
                 then try again."
            )
        } else {
            format!(
                "the browser could not read {at}. Either no server answers there, or the server \
                 does not let this page read it (CORS). Check the address, and that the server \
                 allows requests from {}.",
                origin()
            )
        })
    }

    /// When `key` was last written, as the server's `Last-Modified` says (a `HEAD` request);
    /// none where the server has no such file or does not say.
    async fn last_modified(&self, key: &str) -> Result<Option<f64>, DataError> {
        let url = self.url(key);
        let (response, _) = self.ask("HEAD", key, None).await?;
        match response.status() {
            404 => Ok(None),
            200 => Ok(response
                .headers()
                .get("Last-Modified")
                .map_err(|e| error(&url, e))?
                .as_deref()
                .and_then(super::http_date_seconds)),
            status => Err(ranges::refused(url, status)),
        }
    }
}

impl Transport for HttpStore {
    type Body = (Response, AbortSignal);

    async fn send(
        &self,
        method: &str,
        key: &str,
        range: Option<String>,
    ) -> Result<Answer<Self::Body>, DataError> {
        let (response, signal) = self.ask(method, key, range).await?;
        let header = |name: &str| response.headers().get(name).ok().flatten();
        let encoded = header("Content-Encoding").is_some_and(|e| e != "identity");
        Ok(Answer {
            status: response.status(),
            content_range: header("Content-Range"),
            length: header("Content-Length")
                .filter(|_| !encoded)
                .and_then(|l| l.parse().ok()),
            body: (response, signal),
        })
    }

    async fn bytes(
        &self,
        key: &str,
        (response, signal): Self::Body,
        most: u64,
    ) -> Result<Option<Vec<u8>>, DataError> {
        let url = self.url(key);
        let lost = |e: JsValue| {
            if signal.aborted() {
                failed(&url, format!("no answer in {TIMEOUT_SECONDS} s"))
            } else {
                error(&url, e)
            }
        };
        if most < u64::MAX {
            let mut left = most;
            let room = |bytes: u64| {
                let less = left.checked_sub(bytes);
                left = less.unwrap_or(left);
                less.is_some()
            };
            return crate::plain::body(&response, room).await.map_err(lost);
        }
        let buffer = response.array_buffer().map_err(|e| error(&url, e))?;
        let buffer = JsFuture::from(buffer).await.map_err(lost)?;
        Ok(Some(Uint8Array::new(&buffer).to_vec()))
    }

    fn url(&self, key: &str) -> String {
        super::key_url(&self.base, key)
    }

    fn ends(&self) -> &Ends {
        &self.ends
    }
}

impl Store for HttpStore {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(ranges::read(self, key, range))
    }

    fn whole<'a>(
        &'a self,
        key: &'a str,
        most: u64,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(ranges::whole(self, key, most))
    }

    fn place(&self) -> Option<String> {
        Some(self.base.clone())
    }

    fn modified<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<f64>, DataError>> {
        Box::pin(self.last_modified(key))
    }
}

//! A store over HTTP with `Range` requests (the browser's `fetch`), such as `voxstrata serve`.

use js_sys::Uint8Array;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, Request, RequestInit, Response};

use super::{BoxFuture, ByteRange, Store};
use voxstrata_data::DataError;

/// Seconds a read may take before it is given up (a server that never answers would otherwise
/// hold the read, and every brick waiting on its chunk, for good).
pub const TIMEOUT_SECONDS: u32 = 30;

/// A store under a base URL: key `a/b` is `<base>/a/b`, with an optional bearer token.
#[derive(Debug, Clone)]
pub struct HttpStore {
    base: String,
    token: Option<String>,
}

fn error(what: &str, e: impl std::fmt::Debug) -> DataError {
    DataError::Store {
        what: what.to_owned(),
        message: format!("{e:?}"),
    }
}

/// An error of our own wording (not a JavaScript value).
fn failed(what: &str, message: String) -> DataError {
    DataError::Store {
        what: what.to_owned(),
        message,
    }
}

impl HttpStore {
    /// The store under `base` (its own query, if any, sent with each of its files), sending
    /// `token` as a bearer token.
    pub fn new(base: &str, token: Option<String>) -> HttpStore {
        HttpStore {
            base: base.to_owned(),
            token,
        }
    }

    async fn fetch(&self, key: &str, range: ByteRange) -> Result<Option<Vec<u8>>, DataError> {
        let url = super::key_url(&self.base, key);
        if let ByteRange::At { len: 0, .. } = range {
            return Ok(Some(Vec::new()));
        }
        let (response, signal) = self.send("GET", key, range).await?;
        match response.status() {
            404 => return Ok(None),
            200 | 206 => {}
            status => return Err(failed(&url, format!("HTTP {status}"))),
        }
        let buffer = JsFuture::from(response.array_buffer().map_err(|e| error(&url, e))?)
            .await
            .map_err(|e| timed_out(&url, &signal, e))?;
        let mut bytes = Uint8Array::new(&buffer).to_vec();
        // a server that ignores Range answers 200 with the whole file
        if response.status() == 200 {
            let size = bytes.len() as u64;
            match range {
                ByteRange::All => {}
                ByteRange::At { start, len } => {
                    bytes =
                        bytes[start.min(size) as usize..(start + len).min(size) as usize].to_vec();
                }
                ByteRange::Suffix(n) => bytes = bytes[size.saturating_sub(n) as usize..].to_vec(),
            }
        }
        Ok(Some(bytes))
    }
}

impl HttpStore {
    /// The answer to `method` of `key`, after at most [`TIMEOUT_SECONDS`].
    async fn send(
        &self,
        method: &str,
        key: &str,
        range: ByteRange,
    ) -> Result<(Response, AbortSignal), DataError> {
        let url = super::key_url(&self.base, key);
        let init = RequestInit::new();
        init.set_method(method);
        let signal = AbortSignal::timeout_with_u32(TIMEOUT_SECONDS * 1000);
        init.set_signal(Some(&signal));
        let request = Request::new_with_str_and_init(&url, &init).map_err(|e| error(&url, e))?;
        let headers = request.headers();
        match range {
            ByteRange::All => {}
            ByteRange::At { start, len } => headers
                .set("Range", &format!("bytes={start}-{}", start + len - 1))
                .map_err(|e| error(&url, e))?,
            ByteRange::Suffix(n) => headers
                .set("Range", &format!("bytes=-{n}"))
                .map_err(|e| error(&url, e))?,
        }
        if let Some(token) = &self.token {
            headers
                .set("Authorization", &format!("Bearer {token}"))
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
            .map_err(|e| timed_out(&url, &signal, e))?
            .dyn_into()
            .map_err(|e: JsValue| error(&url, e))?;
        Ok((response, signal))
    }

    /// When `key` was last written, as the server's `Last-Modified` says (a `HEAD` request);
    /// none where the server has no such file or does not say.
    async fn last_modified(&self, key: &str) -> Result<Option<f64>, DataError> {
        let url = super::key_url(&self.base, key);
        let (response, _) = self.send("HEAD", key, ByteRange::All).await?;
        match response.status() {
            404 => Ok(None),
            200 => Ok(response
                .headers()
                .get("Last-Modified")
                .map_err(|e| error(&url, e))?
                .as_deref()
                .and_then(super::http_date_seconds)),
            status => Err(failed(&url, format!("HTTP {status}"))),
        }
    }
}

/// The error of a request which failed: said to have timed out where `signal` gave up on it.
fn timed_out(url: &str, signal: &AbortSignal, e: JsValue) -> DataError {
    if signal.aborted() {
        failed(url, format!("no answer in {TIMEOUT_SECONDS} s"))
    } else {
        error(url, e)
    }
}

impl Store for HttpStore {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(self.fetch(key, range))
    }

    fn modified<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<f64>, DataError>> {
        Box::pin(self.last_modified(key))
    }
}

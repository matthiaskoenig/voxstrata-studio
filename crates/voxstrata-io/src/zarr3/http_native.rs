//! A store over HTTP with `Range` requests natively (ureq), such as `voxstrata serve`: the same
//! store the browser reads with `fetch`.

use std::io::Read;
use std::time::Duration;

use super::{BoxFuture, ByteRange, Store};
use voxstrata_data::DataError;

/// Seconds a read may take before it is given up.
pub const TIMEOUT_SECONDS: u64 = 30;

/// A store under a base URL: key `a/b` is `<base>/a/b`, with an optional bearer token.
#[derive(Debug, Clone)]
pub struct HttpStore {
    base: String,
    token: Option<String>,
    agent: ureq::Agent,
}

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
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(TIMEOUT_SECONDS)))
            .build()
            .new_agent();
        HttpStore {
            base: base.to_owned(),
            token,
            agent,
        }
    }

    /// The bytes of `key` in `range`; none where the server has no such file.
    pub fn get_blocking(&self, key: &str, range: ByteRange) -> Result<Option<Vec<u8>>, DataError> {
        let url = super::key_url(&self.base, key);
        if let ByteRange::At { len: 0, .. } = range {
            return Ok(Some(Vec::new()));
        }
        let mut request = self.agent.get(&url);
        match range {
            ByteRange::All => {}
            ByteRange::At { start, len } => {
                request = request.header("Range", format!("bytes={start}-{}", start + len - 1));
            }
            ByteRange::Suffix(n) => request = request.header("Range", format!("bytes=-{n}")),
        }
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let mut answer = request.call().map_err(|e| failed(&url, e.to_string()))?;
        let status = answer.status().as_u16();
        match status {
            404 => return Ok(None),
            200 | 206 => {}
            status => return Err(failed(&url, format!("HTTP {status}"))),
        }
        let mut bytes = Vec::new();
        answer
            .body_mut()
            .with_config()
            .limit(u64::MAX)
            .reader()
            .read_to_end(&mut bytes)
            .map_err(|e| failed(&url, e.to_string()))?;
        // a server that ignores Range answers 200 with the whole file
        if status == 200 {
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

    /// When `key` was last written, as the server's `Last-Modified` says (a `HEAD` request);
    /// none where the server has no such file or does not say.
    pub fn modified_blocking(&self, key: &str) -> Result<Option<f64>, DataError> {
        let url = super::key_url(&self.base, key);
        let mut request = self.agent.head(&url);
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let answer = request.call().map_err(|e| failed(&url, e.to_string()))?;
        match answer.status().as_u16() {
            404 => Ok(None),
            200 => Ok(answer
                .headers()
                .get("Last-Modified")
                .and_then(|v| v.to_str().ok())
                .and_then(super::http_date_seconds)),
            status => Err(failed(&url, format!("HTTP {status}"))),
        }
    }
}

impl Store for HttpStore {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(async move { self.get_blocking(key, range) })
    }

    fn modified<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<f64>, DataError>> {
        Box::pin(async move { self.modified_blocking(key) })
    }
}

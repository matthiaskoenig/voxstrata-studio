//! A store over HTTP with `Range` requests natively (ureq), such as `voxstrata serve`: the same
//! store the browser reads with `fetch`.

use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use super::ranges::{self, Answer, Ends, Transport};
use super::{BoxFuture, ByteRange, Store};
use voxstrata_data::{Credential, DataError};

/// Seconds a read may take before it is given up.
pub const TIMEOUT_SECONDS: u64 = 30;

/// A store under a base URL: key `a/b` is `<base>/a/b`, read with the token of its server where
/// one was given for it. Parts of files are asked for by `Range` headers, and must come as such
/// (206). A redirect is followed without the token (ureq never takes an `Authorization` header
/// along one), so that it reaches no other host.
#[derive(Debug, Clone)]
pub struct HttpStore {
    base: String,
    credential: Option<Credential>,
    agent: ureq::Agent,
    ends: Arc<Ends>,
}

fn failed(what: &str, message: String) -> DataError {
    DataError::Store {
        what: what.to_owned(),
        message,
    }
}

/// What the request for `url` which got no answer says: the server's host, and what to check.
fn lost(url: &str, e: &ureq::Error) -> DataError {
    let host = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split(['/', '?'])
        .next()
        .unwrap_or(url);
    match e {
        ureq::Error::ConnectionFailed
        | ureq::Error::HostNotFound
        | ureq::Error::Io(_)
        | ureq::Error::Timeout(_) => DataError::Unreachable(format!(
            "no server answers at {host}. Check the address, and that its server runs."
        )),
        e => failed(url, e.to_string()),
    }
}

impl Transport for HttpStore {
    type Body = ureq::Body;

    async fn send(
        &self,
        method: &str,
        key: &str,
        range: Option<String>,
    ) -> Result<Answer<ureq::Body>, DataError> {
        let url = self.url(key);
        let mut request = match method {
            "HEAD" => self.agent.head(&url),
            _ => self.agent.get(&url),
        };
        if let Some(range) = range {
            request = request.header("Range", range);
        }
        if let Some(bearer) = self.bearer(&url) {
            request = request.header("Authorization", bearer);
        }
        let answer = request.call().map_err(|e| lost(&url, &e))?;
        let header = |name: &str| {
            answer
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let encoded = header("Content-Encoding").is_some_and(|e| e != "identity");
        Ok(Answer {
            status: answer.status().as_u16(),
            content_range: header("Content-Range"),
            length: header("Content-Length")
                .filter(|_| !encoded)
                .and_then(|l| l.parse().ok()),
            body: answer.into_body(),
        })
    }

    async fn bytes(
        &self,
        key: &str,
        mut body: ureq::Body,
        most: u64,
    ) -> Result<Option<Vec<u8>>, DataError> {
        let mut bytes = Vec::new();
        let read = body
            .with_config()
            .limit(u64::MAX)
            .reader()
            .take(most.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| failed(&self.url(key), e.to_string()))?;
        Ok((read as u64 <= most).then_some(bytes))
    }

    fn url(&self, key: &str) -> String {
        super::key_url(&self.base, key)
    }

    fn ends(&self) -> &Ends {
        &self.ends
    }
}

impl HttpStore {
    /// The store under `base` (its own query, if any, sent with each of its files), read with
    /// `credential` where that was given for its address (else, and with none: no
    /// `Authorization` header).
    pub fn new(base: &str, credential: Option<Credential>) -> HttpStore {
        // (one given for another place is of no use here: it is not kept)
        let credential = credential.filter(|c| c.covers(base));
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // (the default, said here because the token's safety rests on it)
            .redirect_auth_headers(ureq::config::RedirectAuthHeaders::Never)
            .timeout_global(Some(Duration::from_secs(TIMEOUT_SECONDS)))
            .build()
            .new_agent();
        HttpStore {
            base: base.to_owned(),
            credential,
            agent,
            ends: Arc::new(Ends::by_suffix()),
        }
    }

    /// The `Authorization` header of a request to `url`: the token, where it was given for
    /// that address.
    fn bearer(&self, url: &str) -> Option<String> {
        self.credential.as_ref()?.bearer_for(url)
    }

    /// The bytes of `key` in `range`; none where the server has no such file.
    pub fn get_blocking(&self, key: &str, range: ByteRange) -> Result<Option<Vec<u8>>, DataError> {
        // (every request blocks: nothing is waited for between them)
        pollster::block_on(ranges::read(self, key, range))
    }

    /// When `key` was last written, as the server's `Last-Modified` says (a `HEAD` request);
    /// none where the server has no such file or does not say.
    pub fn modified_blocking(&self, key: &str) -> Result<Option<f64>, DataError> {
        let url = self.url(key);
        let mut request = self.agent.head(&url);
        if let Some(bearer) = self.bearer(&url) {
            request = request.header("Authorization", bearer);
        }
        let answer = request.call().map_err(|e| lost(&url, &e))?;
        match answer.status().as_u16() {
            404 => Ok(None),
            200 => Ok(answer
                .headers()
                .get("Last-Modified")
                .and_then(|v| v.to_str().ok())
                .and_then(super::http_date_seconds)),
            status => Err(ranges::refused(url, status)),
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
        Box::pin(async move { self.modified_blocking(key) })
    }
}

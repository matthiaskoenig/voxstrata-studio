//! What is behind the RPC core: the model editor's service, over HTTP.

use std::time::Duration;

use url::Url;

/// The longest a call may take. The service gives up a simulation after 120 s; this is longer, so
/// that its own words for that arrive.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(150);

/// The most bytes read of an answer: a simulation is answered with the values of all its fields.
const ANSWER_LIMIT: u64 = 256 << 20;

/// The longest it may take until the service takes a connection.
const CONNECT: Duration = Duration::from_secs(10);

/// How a file of the editor is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// The whole file.
    Get,
    /// Only what is said of it.
    Head,
}

/// An answer to a request for a file of the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Its HTTP status.
    pub status: u16,
    /// Its `Content-Type`, if it has one.
    pub content_type: Option<String>,
    /// Its content.
    pub body: Vec<u8>,
}

/// Why the service gave no answer that can be passed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UpstreamError {
    /// Nothing answers at its address, or not in time, or the answer broke off.
    #[error("The model editor's service does not answer. Restart it in Studio.")]
    Gone,
    /// The answer is larger than Studio reads.
    #[error("The model editor's service answered with more than {} MiB, the most Studio reads.", ANSWER_LIMIT >> 20)]
    TooLarge,
}

/// The service, asked from many threads at once.
pub trait Upstream: Send + Sync {
    /// The status and the body of the answer to the JSON-RPC request `body`.
    fn post(&self, body: &[u8]) -> Result<(u16, Vec<u8>), UpstreamError>;

    /// The file of the editor at `path` (with its query, `/` first).
    fn page(&self, method: Method, path: &str) -> Result<Page, UpstreamError>;
}

/// The service at an address.
pub struct HttpUpstream {
    /// The address without a `/` at its end.
    base: String,
    agent: ureq::Agent,
}

impl HttpUpstream {
    /// The service at `base`, `http://127.0.0.1:<port>`.
    pub fn new(base: Url) -> HttpUpstream {
        HttpUpstream::within(base, CALL_TIMEOUT)
    }

    /// The service at `base`, whose answers each come `within` that time or not at all.
    pub fn within(mut base: Url, within: Duration) -> HttpUpstream {
        base.set_query(None);
        base.set_fragment(None);
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(within))
            .timeout_connect(Some(CONNECT))
            // (followed, or through a proxy, another host would have a composition)
            .max_redirects(0)
            .proxy(None)
            // (one kept from an earlier call may be closed when the next is sent)
            .max_idle_connections(0)
            .build()
            .new_agent();
        HttpUpstream {
            base: base.as_str().trim_end_matches('/').to_owned(),
            agent,
        }
    }
}

impl Upstream for HttpUpstream {
    fn post(&self, body: &[u8]) -> Result<(u16, Vec<u8>), UpstreamError> {
        let answer = self
            .agent
            .post(format!("{}/rpc", self.base))
            .header("Content-Type", "application/json")
            .send(body);
        let page = read(answer)?;
        Ok((page.status, page.body))
    }

    fn page(&self, method: Method, path: &str) -> Result<Page, UpstreamError> {
        // (what follows a host without a `/` would be read as part of it)
        let url = format!("{}/{}", self.base, path.strip_prefix('/').unwrap_or(path));
        read(match method {
            Method::Get => self.agent.get(url).call(),
            Method::Head => self.agent.head(url).call(),
        })
    }
}

/// The whole of `answer`.
fn read(
    answer: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
) -> Result<Page, UpstreamError> {
    let mut answer = answer.map_err(|_| UpstreamError::Gone)?;
    let content_type = answer.headers().get("content-type");
    let content_type = content_type.and_then(|kind| kind.to_str().ok());
    let content_type = content_type.map(str::to_owned);
    let body = answer.body_mut().with_config().limit(ANSWER_LIMIT);
    let body = body.read_to_vec().map_err(|e| match e {
        ureq::Error::BodyExceedsLimit(_) => UpstreamError::TooLarge,
        _ => UpstreamError::Gone,
    })?;
    Ok(Page {
        status: answer.status().as_u16(),
        content_type,
        body,
    })
}

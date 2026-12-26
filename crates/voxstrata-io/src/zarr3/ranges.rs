//! The parts of a file over HTTP, natively and in the browser alike: every part is asked for by a
//! `Range` header and must come as a 206 (a server which answers with the whole file would send a
//! store many times over).
//!
//! The end of a file (a shard's index) can be asked in two ways. A suffix range (`bytes=-n`) is
//! one request, but some hosts do not take it (Azure's blobs answer the whole file), and in a
//! browser it makes a request to another origin ask first (a preflight per file, which a
//! bucket's CORS rule may refuse): a range from a first to a last byte does not. So a store asks
//! the way its [`Transport`] prefers, and the other way where the host does not take that one,
//! which it then keeps to.

use std::sync::atomic::{AtomicU8, Ordering};

use super::{ByteRange, too_large};
use voxstrata_data::DataError;

/// The head of an answer, and its body to read.
pub(super) struct Answer<B> {
    /// The HTTP status.
    pub status: u16,
    /// `Content-Range`, where the answer has it and it can be read (a browser hides it from a
    /// page of another origin unless the server exposes it).
    pub content_range: Option<String>,
    /// `Content-Length`, unless the body is encoded (it is then not the file's).
    pub length: Option<u64>,
    /// The body.
    pub body: B,
}

/// Sends one request for a file of a store.
pub(super) trait Transport {
    /// A body not read yet.
    type Body;

    /// The answer to `method` of `key`, with the header `Range: <range>` where one is given.
    async fn send(
        &self,
        method: &str,
        key: &str,
        range: Option<String>,
    ) -> Result<Answer<Self::Body>, DataError>;

    /// The bytes of the body of the answer for `key`; none where they are more than `most`, which
    /// are not read on.
    async fn bytes(
        &self,
        key: &str,
        body: Self::Body,
        most: u64,
    ) -> Result<Option<Vec<u8>>, DataError>;

    /// The URL of `key`.
    fn url(&self, key: &str) -> String;

    /// How the ends of files are asked for.
    fn ends(&self) -> &Ends;
}

/// How a store's host is asked for the end of a file.
#[derive(Debug)]
pub(super) struct Ends(AtomicU8);

/// By a suffix range.
const SUFFIX: u8 = 0;
/// By a range from a first to a last byte, the file's length asked first.
const EXPLICIT: u8 = 1;

impl Ends {
    /// By a suffix range first.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn by_suffix() -> Ends {
        Ends(AtomicU8::new(SUFFIX))
    }

    /// By a range from a first to a last byte first.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn by_first_and_last() -> Ends {
        Ends(AtomicU8::new(EXPLICIT))
    }

    fn get(&self) -> u8 {
        self.0.load(Ordering::Relaxed)
    }

    fn keep_to(&self, way: u8) {
        self.0.store(way, Ordering::Relaxed);
    }
}

/// `bytes <first>-<last>/<total>` as (first, total), each where it is a number.
fn parse_content_range(text: &str) -> (Option<u64>, Option<u64>) {
    let Some(rest) = text.trim().strip_prefix("bytes ") else {
        return (None, None);
    };
    let (range, total) = rest.split_once('/').unwrap_or((rest, ""));
    let first = range
        .split_once('-')
        .and_then(|(a, _)| a.trim().parse().ok());
    (first, total.trim().parse().ok())
}

/// What the status `status` of an answer for `url` says where it is no success and no 404.
pub(super) fn refused(url: String, status: u16) -> DataError {
    match status {
        401 => DataError::Locked { at: url },
        410 => DataError::MadeAgain,
        status => DataError::Store {
            what: url,
            message: format!("HTTP {status}"),
        },
    }
}

/// The bytes of `key` in `range`; none where the host has no such file.
pub(super) async fn read<T: Transport>(
    t: &T,
    key: &str,
    range: ByteRange,
) -> Result<Option<Vec<u8>>, DataError> {
    match range {
        ByteRange::All => whole(t, key, u64::MAX).await,
        ByteRange::At { len: 0, .. } | ByteRange::Suffix(0) => Ok(Some(Vec::new())),
        ByteRange::At { start, len } => part(t, key, start, len).await,
        ByteRange::Suffix(n) => end(t, key, n).await,
    }
}

/// All of `key`, of at most `most` bytes; none where the host has no such file.
pub(super) async fn whole<T: Transport>(
    t: &T,
    key: &str,
    most: u64,
) -> Result<Option<Vec<u8>>, DataError> {
    let answer = t.send("GET", key, None).await?;
    match answer.status {
        200 if answer.length.is_some_and(|length| length > most) => Err(too_large(key, most)),
        200 => match t.bytes(key, answer.body, most).await? {
            Some(bytes) => Ok(Some(bytes)),
            None => Err(too_large(key, most)),
        },
        404 => Ok(None),
        status => Err(refused(t.url(key), status)),
    }
}

/// The `len` bytes of `key` from `start` (fewer where the file ends before).
async fn part<T: Transport>(
    t: &T,
    key: &str,
    start: u64,
    len: u64,
) -> Result<Option<Vec<u8>>, DataError> {
    let range = format!("bytes={start}-{}", start + len - 1);
    let answer = t.send("GET", key, Some(range)).await?;
    match answer.status {
        206 => {
            let first = answer.content_range.as_deref().map(parse_content_range);
            if first.is_some_and(|(first, _)| first.is_some_and(|f| f != start)) {
                return Err(DataError::NoRanges { at: t.url(key) });
            }
            t.bytes(key, answer.body, u64::MAX).await
        }
        200 => Err(DataError::NoRanges { at: t.url(key) }),
        404 => Ok(None),
        status => Err(refused(t.url(key), status)),
    }
}

/// The last `n` bytes of `key` (all of a shorter file): asked for the way kept to, then the
/// other.
async fn end<T: Transport>(t: &T, key: &str, n: u64) -> Result<Option<Vec<u8>>, DataError> {
    let first = t.ends().get();
    for way in [first, SUFFIX + EXPLICIT - first] {
        let got = if way == SUFFIX {
            by_suffix(t, key, n).await?
        } else {
            by_length(t, key, n).await?
        };
        if let Some(bytes) = got {
            if way != first && bytes.is_some() {
                t.ends().keep_to(way);
            }
            return Ok(bytes);
        }
    }
    Err(DataError::NoRanges { at: t.url(key) })
}

/// The last `n` bytes by a suffix range; none where the host does not take one.
async fn by_suffix<T: Transport>(
    t: &T,
    key: &str,
    n: u64,
) -> Result<Option<Option<Vec<u8>>>, DataError> {
    let answer = t.send("GET", key, Some(format!("bytes=-{n}"))).await?;
    match answer.status {
        206 => t.bytes(key, answer.body, u64::MAX).await.map(Some),
        404 => Ok(Some(None)),
        // the whole file, or a refusal of the range: the host takes no suffix
        200 | 400 | 416 | 501 => Ok(None),
        status => Err(refused(t.url(key), status)),
    }
}

/// The last `n` bytes by the length of the file, then a range from a first to a last byte; none
/// where the host does not tell the length of the file.
async fn by_length<T: Transport>(
    t: &T,
    key: &str,
    n: u64,
) -> Result<Option<Option<Vec<u8>>>, DataError> {
    let head = t.send("HEAD", key, None).await?;
    let length = match head.status {
        200 => head.length,
        404 => return Ok(Some(None)),
        // a host which takes no HEAD
        400 | 403 | 405 | 501 => None,
        status => return Err(refused(t.url(key), status)),
    };
    let length = match length {
        Some(length) => Some(length),
        // its first byte tells the length too (`Content-Range: bytes 0-0/<length>`)
        None => {
            let one = t.send("GET", key, Some("bytes=0-0".to_owned())).await?;
            (one.status == 206)
                .then(|| {
                    one.content_range
                        .as_deref()
                        .and_then(|r| parse_content_range(r).1)
                })
                .flatten()
        }
    };
    let Some(length) = length.filter(|&l| l > 0) else {
        return Ok(None);
    };
    let start = length.saturating_sub(n);
    let range = format!("bytes={start}-{}", length - 1);
    let answer = t.send("GET", key, Some(range)).await?;
    match answer.status {
        206 => {
            // a total other than the length told: that was not the file's (a host which
            // compresses without saying so)
            let total = answer
                .content_range
                .as_deref()
                .and_then(|r| parse_content_range(r).1);
            if total.is_some_and(|total| total != length) {
                return Ok(None);
            }
            t.bytes(key, answer.body, u64::MAX).await.map(Some)
        }
        404 => Ok(Some(None)),
        200 | 400 | 416 | 501 => Ok(None),
        status => Err(refused(t.url(key), status)),
    }
}

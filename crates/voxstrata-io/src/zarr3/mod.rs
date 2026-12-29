//! A Zarr v3 reader in pure Rust for native and wasm alike (spike c): the regular chunk grid,
//! the default and v2 chunk key encodings, `sharding_indexed` (index at the end or the start,
//! checked with `crc32c`), `bytes`, `zstd` (ruzstd), `blosc` and `gzip` ([`crate::zarr2`]'s),
//! `numcodecs.shuffle` and `crc32c`, for numeric data read as `f32`.
//!
//! It reads through a [`Store`] that answers byte ranges: the files of a directory
//! ([`FsStore`], native), HTTP with `Range` requests ([`HttpStore`], ureq natively, `fetch` in the
//! browser) or keys in memory ([`MemoryStore`], a run in the browser), so the web viewer and the
//! desktop read a store the same way. Shard indices are read once and kept.

#[cfg(target_arch = "wasm32")]
pub mod folder;
#[cfg(not(target_arch = "wasm32"))]
mod fs;
#[cfg(target_arch = "wasm32")]
mod http;
#[cfg(not(target_arch = "wasm32"))]
mod http_native;
mod memory;
mod ranges;

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

use serde_json::Value;

#[cfg(not(target_arch = "wasm32"))]
pub use fs::FsStore;
#[cfg(target_arch = "wasm32")]
pub use http::HttpStore;
#[cfg(not(target_arch = "wasm32"))]
pub use http_native::HttpStore;
pub use memory::MemoryStore;
pub use voxstrata_data::BoxFuture;
use voxstrata_data::DataError;

/// The bytes of a key to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRange {
    /// All of them.
    All,
    /// `len` bytes from `start`.
    At {
        /// The first byte.
        start: u64,
        /// How many.
        len: u64,
    },
    /// The last `n` bytes.
    Suffix(u64),
}

/// Where a store's keys live.
pub trait Store: Send + Sync {
    /// The bytes of `key` in `range`; `None` where the key does not exist.
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>>;

    /// All of `key`, of at most `most` bytes: a longer one is refused, no more of it read than that.
    /// `None` where the key does not exist.
    fn whole<'a>(
        &'a self,
        key: &'a str,
        most: u64,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(async move {
            // (of what is in memory already)
            let bytes = self.get(key, ByteRange::All).await?;
            match bytes {
                Some(bytes) if bytes.len() as u64 > most => Err(too_large(key, most)),
                bytes => Ok(bytes),
            }
        })
    }

    /// The directory the keys are files of, where they are (a store on this machine's disk).
    fn local_dir(&self) -> Option<&std::path::Path> {
        None
    }

    /// Where the store is, as a message names it: its URL, or its directory (`None`: nowhere to
    /// name, as a store in memory).
    fn place(&self) -> Option<String> {
        self.local_dir().map(|d| d.display().to_string())
    }

    /// When `key` was last written, s since 1970-01-01 UTC; `None` where the key does not exist
    /// or the store does not tell.
    fn modified<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<f64>, DataError>> {
        let _ = key;
        Box::pin(std::future::ready(Ok(None)))
    }
}

/// The store at `address`: a URL, read with `credential` where that was given for it; a
/// directory of this machine; in the browser, a folder the reader chose (`folder::keep`).
pub fn store_at(address: &str, credential: Option<voxstrata_data::Credential>) -> Arc<dyn Store> {
    #[cfg(target_arch = "wasm32")]
    if folder::is_folder(address) {
        return Arc::new(folder::FolderStore::new(address));
    }
    #[cfg(not(target_arch = "wasm32"))]
    if !(address.starts_with("http://") || address.starts_with("https://")) {
        return Arc::new(FsStore::new(std::path::Path::new(address)));
    }
    Arc::new(HttpStore::new(address, credential))
}

/// The days from 1970-01-01 to the date `y`-`m`-`d` of the proleptic Gregorian calendar.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The time an HTTP date (`Sat, 12 Dec 2026 12:10:31 GMT`, as `Last-Modified` gives it) says, s
/// since 1970-01-01 UTC; `None` where it is no such date.
pub fn http_date_seconds(text: &str) -> Option<f64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (_, rest) = text.trim().split_once(", ")?;
    let mut words = rest.split(' ');
    let d: i64 = words.next()?.parse().ok()?;
    let month = words.next()?;
    let m = MONTHS.iter().position(|&m| m == month)? as i64 + 1;
    let y: i64 = words.next()?.parse().ok()?;
    let mut clock = words.next()?.split(':').map(|n| n.parse::<i64>().ok());
    let (h, mi, s) = (clock.next()??, clock.next()??, clock.next()??);
    if words.next()? != "GMT" || words.next().is_some() || !(1..=31).contains(&d) {
        return None;
    }
    Some((days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60 + s) as f64)
}

/// The URL of `key` of the store at `base`: below its path, with the store's own query after it
/// (a store whose address holds one, as a presigned or a shared-access URL does, asks each of
/// its files with it).
pub fn key_url(base: &str, key: &str) -> String {
    let (path, query) = base.split_once('?').unwrap_or((base, ""));
    let path = path.trim_end_matches('/');
    if query.is_empty() {
        format!("{path}/{key}")
    } else {
        format!("{path}/{key}?{query}")
    }
}

fn meta_error(what: &str, message: impl std::fmt::Display) -> DataError {
    DataError::Metadata(format!("{what}: {message}"))
}

/// The most bytes read of a document of metadata, of a store or a slide: as JSON they take up to
/// forty times that in memory. (Those of a result of some thousand times are 10 MB.)
pub const MAX_METADATA_BYTES: u64 = 32 << 20;

/// What is said of `key`, of which more than `most` bytes are not read.
pub(crate) fn too_large(key: &str, most: u64) -> DataError {
    let most = most >> 20;
    DataError::Failed(format!(
        "{key} is larger than {most} MiB, the most Studio reads of it"
    ))
}

/// Read and parse `<path>/zarr.json`; without that of the root (`path` empty) there is no store
/// ([`DataError::NoStore`]).
pub async fn metadata(store: &dyn Store, path: &str) -> Result<Value, DataError> {
    let key = join(path, "zarr.json");
    let bytes = store
        .whole(&key, MAX_METADATA_BYTES)
        .await?
        .ok_or_else(|| match store.place() {
            Some(at) if key == "zarr.json" => DataError::NoStore { at },
            _ => DataError::Metadata(format!("{key} does not exist")),
        })?;
    serde_json::from_slice(&bytes).map_err(|e| meta_error(&key, e))
}

/// Read and parse `<path>/zarr.json`; `None` where the node does not exist.
pub async fn metadata_if_any(store: &dyn Store, path: &str) -> Result<Option<Value>, DataError> {
    metadata_within(store, path, MAX_METADATA_BYTES).await
}

/// The same of at most `most` bytes.
pub async fn metadata_within(
    store: &dyn Store,
    path: &str,
    most: u64,
) -> Result<Option<Value>, DataError> {
    let key = join(path, "zarr.json");
    match store.whole(&key, most).await? {
        None => Ok(None),
        Some(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| meta_error(&key, e)),
    }
}

fn join(path: &str, key: &str) -> String {
    let path = path.trim_matches('/');
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}/{key}")
    }
}

/// The element types read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DataType {
    F32,
    F64,
    U8,
    U16,
    U32,
    U64,
    I16,
    I32,
}

impl DataType {
    fn parse(name: &str) -> Option<DataType> {
        Some(match name {
            "float32" => DataType::F32,
            "float64" => DataType::F64,
            "uint8" => DataType::U8,
            "uint16" => DataType::U16,
            "uint32" => DataType::U32,
            "uint64" => DataType::U64,
            "int16" => DataType::I16,
            "int32" => DataType::I32,
            _ => return None,
        })
    }

    fn size(self) -> usize {
        match self {
            DataType::U8 => 1,
            DataType::U16 | DataType::I16 => 2,
            DataType::F32 | DataType::U32 | DataType::I32 => 4,
            DataType::F64 | DataType::U64 => 8,
        }
    }

    /// Every element of `bytes` as `f64`, exactly (but a `uint64` beyond 2^53).
    fn to_f64(self, bytes: &[u8], little: bool) -> Vec<f64> {
        let size = self.size();
        bytes
            .chunks_exact(size)
            .map(|b| {
                let mut e = [0u8; 8];
                e[..size].copy_from_slice(b);
                if !little {
                    e[..size].reverse();
                }
                match self {
                    DataType::F32 => f64::from(f32::from_le_bytes(e[..4].try_into().expect("4"))),
                    DataType::F64 => f64::from_le_bytes(e),
                    DataType::U8 => f64::from(e[0]),
                    DataType::U16 => f64::from(u16::from_le_bytes(e[..2].try_into().expect("2"))),
                    DataType::U32 => f64::from(u32::from_le_bytes(e[..4].try_into().expect("4"))),
                    DataType::U64 => u64::from_le_bytes(e) as f64,
                    DataType::I16 => f64::from(i16::from_le_bytes(e[..2].try_into().expect("2"))),
                    DataType::I32 => f64::from(i32::from_le_bytes(e[..4].try_into().expect("4"))),
                }
            })
            .collect()
    }

    /// Every element of `bytes` as `f32` (a tight loop per type, which the compiler vectorizes).
    fn to_f32(self, bytes: &[u8], little: bool) -> Vec<f32> {
        macro_rules! each {
            ($t:ty, $n:expr, $conv:expr) => {{
                let conv = $conv;
                if little {
                    bytes
                        .chunks_exact($n)
                        .map(|b| conv(<$t>::from_le_bytes(b.try_into().expect("an element"))))
                        .collect()
                } else {
                    bytes
                        .chunks_exact($n)
                        .map(|b| conv(<$t>::from_be_bytes(b.try_into().expect("an element"))))
                        .collect()
                }
            }};
        }
        match self {
            DataType::F32 => each!(f32, 4, |v: f32| v),
            DataType::F64 => each!(f64, 8, |v: f64| v as f32),
            DataType::U8 => bytes.iter().map(|&v| f32::from(v)).collect(),
            DataType::U16 => each!(u16, 2, f32::from),
            DataType::U32 => each!(u32, 4, |v: u32| v as f32),
            DataType::U64 => each!(u64, 8, |v: u64| v as f32),
            DataType::I16 => each!(i16, 2, f32::from),
            DataType::I32 => each!(i32, 4, |v: i32| v as f32),
        }
    }

    /// Every element of `bytes` as `u64`, exactly; `None` for a type of no unsigned integers.
    fn to_u64(self, bytes: &[u8], little: bool) -> Option<Vec<u64>> {
        let size = self.size();
        if !matches!(
            self,
            DataType::U8 | DataType::U16 | DataType::U32 | DataType::U64
        ) {
            return None;
        }
        Some(
            bytes
                .chunks_exact(size)
                .map(|b| {
                    let mut e = [0u8; 8];
                    e[..size].copy_from_slice(b);
                    if !little {
                        e[..size].reverse();
                    }
                    u64::from_le_bytes(e)
                })
                .collect(),
        )
    }
}

/// A bytes-to-bytes codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BytesCodec {
    Zstd,
    Crc32c,
    /// `numcodecs.shuffle`: the bytes of the elements, of this many bytes each, side by side
    /// (the first of every element, then the second), as voxstrata writes its rounded images
    /// and its movie of 16 bits before zstd.
    Shuffle(usize),
    /// `blosc` and `gzip`, decoded as Zarr v2's compressors are ([`crate::zarr2`]).
    Compressor(crate::zarr2::Compressor),
}

/// The codec chain of a chunk: `bytes` (with its endianness) and the bytes-to-bytes codecs after it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Chain {
    little: bool,
    after: Vec<BytesCodec>,
}

thread_local! {
    /// The chunks decoded on this thread.
    static DECODED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The chunks decoded on the calling thread so far: a host's tests see that its window's
/// thread decodes none.
pub fn chunks_decoded_here() -> u64 {
    DECODED.with(std::cell::Cell::get)
}

/// Count a chunk decoded on the calling thread ([`chunks_decoded_here`]).
pub(crate) fn count_decoded() {
    DECODED.with(|d| d.set(d.get() + 1));
}

impl Chain {
    /// Undo the bytes-to-bytes codecs, last first; `size` is the decoded size when known.
    fn decode(&self, mut bytes: Vec<u8>, size: usize, what: &str) -> Result<Vec<u8>, DataError> {
        count_decoded();
        for codec in self.after.iter().rev() {
            bytes = match codec {
                BytesCodec::Crc32c => checked(bytes, what)?,
                BytesCodec::Zstd => {
                    crate::zarr2::unzstd(&bytes, size).map_err(|e| meta_error(what, e))?
                }
                BytesCodec::Shuffle(element) => {
                    let mut plain = vec![0; bytes.len()];
                    crate::zarr2::blosc::byte_unshuffle(&bytes, &mut plain, *element);
                    plain
                }
                BytesCodec::Compressor(c) => c.decode(bytes, size, what)?,
            };
        }
        Ok(bytes)
    }
}

/// `bytes` without its trailing CRC-32C, which must match.
fn checked(mut bytes: Vec<u8>, what: &str) -> Result<Vec<u8>, DataError> {
    if bytes.len() < 4 {
        return Err(meta_error(what, "too short for its checksum"));
    }
    let tail = bytes.split_off(bytes.len() - 4);
    let stored = u32::from_le_bytes(tail.try_into().expect("four bytes"));
    if crc32c::crc32c(&bytes) != stored {
        return Err(meta_error(what, "checksum mismatch"));
    }
    Ok(bytes)
}

/// The bytes of an element the codec `numcodecs.shuffle` of metadata `codec` shuffles: its
/// `elementsize` (4 without one, as numcodecs has it), at least 1.
fn shuffled(codec: &Value, what: &str) -> Result<usize, DataError> {
    match codec["configuration"].get("elementsize") {
        None => Ok(4),
        Some(size) => match size.as_u64().and_then(|n| usize::try_from(n).ok()) {
            Some(n) if n > 0 => Ok(n),
            _ => Err(meta_error(
                what,
                format!("the codec numcodecs.shuffle of elements of {size} bytes is not read"),
            )),
        },
    }
}

fn parse_chain(codecs: &[Value], what: &str) -> Result<Chain, DataError> {
    let mut little = true;
    let mut seen_bytes = false;
    let mut after = Vec::new();
    for c in codecs {
        let name = c["name"].as_str().unwrap_or_default();
        match name {
            "bytes" => {
                seen_bytes = true;
                little = c["configuration"]["endian"].as_str() != Some("big");
            }
            "zstd" => after.push(BytesCodec::Zstd),
            "crc32c" => after.push(BytesCodec::Crc32c),
            "blosc" => after.push(BytesCodec::Compressor(crate::zarr2::Compressor::Blosc)),
            "gzip" => after.push(BytesCodec::Compressor(crate::zarr2::Compressor::Gzip)),
            "numcodecs.shuffle" => after.push(BytesCodec::Shuffle(shuffled(c, what)?)),
            other => return Err(meta_error(what, format!("the codec {other} is not read"))),
        }
    }
    if !seen_bytes {
        return Err(meta_error(what, "no bytes codec"));
    }
    Ok(Chain { little, after })
}

/// The sharding of an array: inner chunks inside each stored chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Sharding {
    inner: Vec<u64>,
    chain: Chain,
    index_chain: Chain,
    index_at_end: bool,
}

/// An array of a store: its shape, chunking and codecs.
#[derive(Debug)]
pub struct Array {
    path: String,
    shape: Vec<u64>,
    /// The shape of a stored chunk (a shard when sharded).
    chunk: Vec<u64>,
    dtype: DataType,
    /// The fill value, as the array's elements hold it.
    fill: f64,
    /// The fill value of an array of unsigned integers.
    fill_u64: u64,
    /// The key of chunk (0, 0): `c/0/0` (default) or `0.0` (v2), with its separator.
    prefix: bool,
    separator: char,
    /// The codecs of a stored chunk, when it is not sharded.
    chain: Chain,
    sharding: Option<Sharding>,
    /// The shard indices read, least recently used out first: (offset, length) per inner chunk,
    /// `None` for an empty one.
    indices: Mutex<IndexCache>,
    /// Recently decoded chunks: a brick with its apron touches up to eight chunks, which its
    /// neighbours touch again.
    decoded: Mutex<ChunkCache>,
    /// The chunks and shard indices being read: a second reader of one waits for the first
    /// instead of fetching and decoding it again (neighbouring bricks are asked for at once).
    reading: Gates<ReadKey>,
}

/// A key being read: (a shard index rather than a chunk, its coordinates).
type ReadKey = (bool, Vec<u64>);

/// One async lock per key being read: a second reader of a key waits for the first instead of
/// reading it again.
#[derive(Debug)]
pub(crate) struct Gates<K>(Mutex<HashMap<K, Arc<futures_util::lock::Mutex<()>>>>);

impl<K> Default for Gates<K> {
    fn default() -> Self {
        Gates(Mutex::new(HashMap::new()))
    }
}

impl<K: Clone + Eq + Hash> Gates<K> {
    /// Wait until no one else reads `key`; the guard lets the next one in.
    pub(crate) async fn enter(&self, key: K) -> Gate<'_, K> {
        let gate = self
            .0
            .lock()
            .expect("the gates")
            .entry(key.clone())
            .or_default()
            .clone();
        let guard = gate.lock_owned().await;
        Gate {
            gates: self,
            key,
            _guard: guard,
        }
    }
}

/// Held while reading one key.
pub(crate) struct Gate<'a, K: Clone + Eq + Hash> {
    gates: &'a Gates<K>,
    key: K,
    _guard: futures_util::lock::OwnedMutexGuard<()>,
}

impl<K: Clone + Eq + Hash> Drop for Gate<'_, K> {
    fn drop(&mut self) {
        // whoever waits holds the lock's Arc; the next reader of the key finds it cached
        self.gates.0.lock().expect("the gates").remove(&self.key);
    }
}

/// A shard's index: (offset, length) per inner chunk, `None` for an empty one; `None` for a
/// shard that does not exist.
type ShardIndex = Arc<Option<Vec<Option<(u64, u64)>>>>;

/// A decoded chunk; `None` for one that does not exist (fill value).
type Decoded<T> = Option<Arc<Vec<T>>>;

/// Decoded chunks, least recently used out first, within a budget of elements.
#[derive(Debug, Default)]
pub(crate) struct ChunkCache<T = f32> {
    chunks: HashMap<Vec<u64>, (Decoded<T>, u64)>,
    tick: u64,
    elements: usize,
    budget: usize,
}

impl<T> ChunkCache<T> {
    /// A cache of at most `budget` elements, but of one chunk at least.
    pub(crate) fn new(budget: usize) -> ChunkCache<T> {
        ChunkCache {
            chunks: HashMap::new(),
            tick: 0,
            elements: 0,
            budget,
        }
    }

    pub(crate) fn get(&mut self, coords: &[u64]) -> Option<Decoded<T>> {
        self.tick += 1;
        let tick = self.tick;
        self.chunks.get_mut(coords).map(|(v, t)| {
            *t = tick;
            v.clone()
        })
    }

    /// The elements of the chunks kept.
    pub(crate) fn elements(&self) -> usize {
        self.elements
    }

    /// Forget the chunks read as missing.
    fn forget_missing(&mut self) {
        self.chunks.retain(|_, (v, _)| v.is_some());
    }

    pub(crate) fn insert(&mut self, coords: Vec<u64>, values: Decoded<T>) {
        if self.budget == 0 {
            return;
        }
        self.tick += 1;
        self.elements += values.as_ref().map_or(0, |v| v.len());
        if let Some((old, _)) = self.chunks.insert(coords, (values, self.tick)) {
            self.elements -= old.map_or(0, |v| v.len());
        }
        while self.elements > self.budget && self.chunks.len() > 1 {
            let oldest = self
                .chunks
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| k.clone())
                .expect("a chunk");
            if let Some((v, _)) = self.chunks.remove(&oldest) {
                self.elements -= v.map_or(0, |v| v.len());
            }
        }
    }
}

/// Shard indices, least recently used out first, within a budget of bytes.
#[derive(Debug)]
struct IndexCache {
    indices: HashMap<Vec<u64>, (ShardIndex, u64)>,
    tick: u64,
    bytes: usize,
    budget: usize,
}

/// The bytes an index takes in the cache.
fn index_bytes(index: &ShardIndex) -> usize {
    64 + index.as_ref().as_ref().map_or(0, |i| i.len() * 24)
}

impl IndexCache {
    fn new(budget: usize) -> IndexCache {
        IndexCache {
            indices: HashMap::new(),
            tick: 0,
            bytes: 0,
            budget,
        }
    }

    fn get(&mut self, shard: &[u64]) -> Option<ShardIndex> {
        self.tick += 1;
        let tick = self.tick;
        self.indices.get_mut(shard).map(|(v, t)| {
            *t = tick;
            v.clone()
        })
    }

    fn insert(&mut self, shard: Vec<u64>, index: ShardIndex) {
        self.tick += 1;
        self.bytes += index_bytes(&index);
        if let Some((old, _)) = self.indices.insert(shard, (index, self.tick)) {
            self.bytes -= index_bytes(&old);
        }
        if self.bytes > self.budget {
            // out with the oldest quarter at once (not one scan per index)
            let mut ticks: Vec<u64> = self.indices.values().map(|(_, t)| *t).collect();
            ticks.sort_unstable();
            let mut cut = ticks[ticks.len() / 4];
            while self.bytes > self.budget && self.indices.len() > 1 {
                let before = self.indices.len();
                let bytes = &mut self.bytes;
                self.indices.retain(|_, (v, t)| {
                    let keep = *t > cut;
                    if !keep {
                        *bytes -= index_bytes(v);
                    }
                    keep
                });
                if self.indices.len() == before {
                    cut = self.indices.values().map(|(_, t)| *t).min().unwrap_or(cut);
                }
            }
        }
    }

    fn retain(&mut self, keep: impl Fn(&ShardIndex) -> bool) {
        let bytes = &mut self.bytes;
        self.indices.retain(|_, (v, _)| {
            let k = keep(v);
            if !k {
                *bytes -= index_bytes(v);
            }
            k
        });
    }
}

/// The shard indices an array keeps by default, in bytes.
pub const DEFAULT_INDEX_CACHE: usize = 16 << 20;

/// The decoded chunks an array keeps by default (in bytes of `f32`).
pub const DEFAULT_CHUNK_CACHE: usize = 128 << 20;

/// The most bytes of one chunk as it is decoded: a chunk which claims more is refused before
/// room is made for it (its size is only what its metadata says).
pub const MAX_CHUNK_BYTES: u64 = 1 << 30;

/// The most elements of one region read at once.
pub const MAX_REGION_ELEMENTS: u64 = 1 << 28;

/// The most chunks one region is read from at once.
pub const MAX_REGION_CHUNKS: u64 = 1 << 20;

/// The most inner chunks of one shard (its index has 16 bytes for each).
pub const MAX_SHARD_CHUNKS: u64 = 1 << 22;

/// What a store which claims more than is read at once is told.
fn too_much(what: &str, of: impl std::fmt::Display) -> DataError {
    meta_error(
        what,
        format!(
            "{of}, more than is read at once. Its metadata is wrong, or it has to be written \
             in smaller chunks"
        ),
    )
}

/// The product of `sizes`; none where it overflows.
pub(crate) fn product(sizes: impl IntoIterator<Item = u64>) -> Option<u64> {
    sizes.into_iter().try_fold(1u64, u64::checked_mul)
}

/// The chunks of an array of `shape` have the shape `chunk`: of its rank, none of no extent,
/// and one of at most [`MAX_CHUNK_BYTES`] of elements of `size` bytes (`read`: the chunks read
/// one at a time, a shard's inner chunks).
pub(crate) fn check_chunks(
    what: &str,
    shape: &[u64],
    chunk: &[u64],
    read: &[u64],
    size: usize,
) -> Result<(), DataError> {
    if chunk.len() != shape.len() || chunk.contains(&0) {
        return Err(meta_error(what, "its chunks do not match its shape"));
    }
    let bytes = product(read.iter().copied()).and_then(|n| n.checked_mul(size as u64));
    match bytes {
        Some(bytes) if bytes <= MAX_CHUNK_BYTES => Ok(()),
        _ => Err(too_much(
            what,
            format_args!("a chunk of {read:?} elements of {size} bytes"),
        )),
    }
}

/// Room for the `extent` of a region, each element `fill`; an error in words where the machine
/// has not that much (never an abort).
pub(crate) fn room<T: Copy>(extent: &[u64], fill: T, what: &str) -> Result<Vec<T>, DataError> {
    let total = product(extent.iter().copied())
        .filter(|n| *n <= MAX_REGION_ELEMENTS)
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| too_much(what, format_args!("a region of {extent:?} elements")))?;
    let mut out = Vec::new();
    out.try_reserve_exact(total)
        .map_err(|_| too_much(what, format_args!("a region of {extent:?} elements")))?;
    out.resize(total, fill);
    Ok(out)
}

fn shape(v: &Value, what: &str, key: &str) -> Result<Vec<u64>, DataError> {
    v.as_array()
        .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>())
        .ok_or_else(|| meta_error(what, format!("{key} is not a list of sizes")))
}

/// The fill value `v` of an array of `dtype`, as its elements hold it; none where it is no number.
fn fill_value(v: &Value, dtype: DataType) -> Option<f64> {
    let fill = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => match (s.as_str(), dtype) {
            ("NaN", _) => f64::NAN,
            ("Infinity", _) => f64::INFINITY,
            ("-Infinity", _) => f64::NEG_INFINITY,
            // (the bits of a float)
            (s, DataType::F32) => {
                let bits = u32::from_str_radix(s.strip_prefix("0x")?, 16);
                f64::from(f32::from_bits(bits.ok()?))
            }
            (s, DataType::F64) => {
                let bits = u64::from_str_radix(s.strip_prefix("0x")?, 16);
                f64::from_bits(bits.ok()?)
            }
            _ => return None,
        },
        _ => return None,
    };
    Some(match dtype {
        DataType::F32 => f64::from(fill as f32),
        _ => fill,
    })
}

/// Whether `v` is a number that an array of the data type `name` can hold; not for a type that is not
/// read.
pub(crate) fn is_fill_value(name: &str, v: &Value) -> bool {
    DataType::parse(name).is_some_and(|dtype| fill_value(v, dtype).is_some())
}

impl Array {
    /// Open the array at `path` of `store`.
    pub async fn open(store: &dyn Store, path: &str) -> Result<Array, DataError> {
        let meta = metadata(store, path).await?;
        Array::from_metadata(path, &meta)
    }

    /// The array at `path` described by `meta` (its `zarr.json`).
    pub fn from_metadata(path: &str, meta: &Value) -> Result<Array, DataError> {
        let what = if path.is_empty() { "zarr.json" } else { path };
        if meta["zarr_format"].as_u64() != Some(3) || meta["node_type"].as_str() != Some("array") {
            return Err(meta_error(what, "not a Zarr v3 array"));
        }
        let shape_ = shape(&meta["shape"], what, "shape")?;
        if meta["chunk_grid"]["name"].as_str() != Some("regular") {
            return Err(meta_error(what, "only the regular chunk grid is read"));
        }
        let chunk = shape(
            &meta["chunk_grid"]["configuration"]["chunk_shape"],
            what,
            "chunk_shape",
        )?;
        let dtype_name = meta["data_type"].as_str().unwrap_or_default();
        let dtype = DataType::parse(dtype_name)
            .ok_or_else(|| meta_error(what, format!("the data type {dtype_name} is not read")))?;
        let encoding = &meta["chunk_key_encoding"];
        let prefix = encoding["name"].as_str() != Some("v2");
        let separator = encoding["configuration"]["separator"]
            .as_str()
            .and_then(|s| s.chars().next())
            .unwrap_or(if prefix { '/' } else { '.' });
        let codecs = meta["codecs"]
            .as_array()
            .ok_or_else(|| meta_error(what, "no codecs"))?;
        if chunk.len() != shape_.len() || chunk.contains(&0) {
            return Err(meta_error(what, "its chunks do not match its shape"));
        }
        let (chain, sharding) = match codecs.first() {
            Some(c) if c["name"].as_str() == Some("sharding_indexed") => {
                if codecs.len() > 1 {
                    return Err(meta_error(
                        what,
                        "codecs after sharding_indexed are not read",
                    ));
                }
                let conf = &c["configuration"];
                let inner = shape(&conf["chunk_shape"], what, "the inner chunk_shape")?;
                if inner.len() != chunk.len()
                    || chunk.iter().zip(&inner).any(|(c, i)| *i == 0 || c % i != 0)
                {
                    return Err(meta_error(what, "inner chunks must tile the shard"));
                }
                let inner_chunks = product(chunk.iter().zip(&inner).map(|(c, i)| c / i));
                if inner_chunks.is_none_or(|n| n > MAX_SHARD_CHUNKS) {
                    return Err(too_much(
                        what,
                        format_args!("a shard of {chunk:?} in chunks of {inner:?}"),
                    ));
                }
                let empty = Vec::new();
                let sharding = Sharding {
                    inner,
                    chain: parse_chain(conf["codecs"].as_array().unwrap_or(&empty), what)?,
                    index_chain: parse_chain(
                        conf["index_codecs"].as_array().unwrap_or(&empty),
                        what,
                    )?,
                    index_at_end: conf["index_location"].as_str() != Some("start"),
                };
                if sharding
                    .index_chain
                    .after
                    .iter()
                    .any(|c| *c != BytesCodec::Crc32c)
                {
                    return Err(meta_error(what, "a compressed shard index is not read"));
                }
                (sharding.chain.clone(), Some(sharding))
            }
            _ => (parse_chain(codecs, what)?, None),
        };
        let read = sharding.as_ref().map_or(&chunk, |s| &s.inner);
        check_chunks(what, &shape_, &chunk, read, dtype.size())?;
        Ok(Array {
            path: path.trim_matches('/').to_owned(),
            shape: shape_,
            chunk,
            dtype,
            // (one that is none is only met where a chunk is not there)
            fill: fill_value(&meta["fill_value"], dtype).unwrap_or(match meta["fill_value"] {
                Value::String(_) => f64::NAN,
                _ => 0.0,
            }),
            fill_u64: meta["fill_value"].as_u64().unwrap_or(0),
            prefix,
            separator,
            chain,
            sharding,
            indices: Mutex::new(IndexCache::new(DEFAULT_INDEX_CACHE)),
            reading: Gates::default(),
            decoded: Mutex::new(ChunkCache::new(DEFAULT_CHUNK_CACHE / 4)),
        })
    }

    /// Keep up to `bytes` of decoded chunks (0: none).
    pub fn set_chunk_cache(&self, bytes: usize) {
        let mut cache = self.decoded.lock().expect("the chunk cache");
        *cache = ChunkCache::new(bytes / 4);
    }

    /// Keep up to `bytes` of shard indices.
    pub fn set_index_cache(&self, bytes: usize) {
        *self.indices.lock().expect("the index cache") = IndexCache::new(bytes);
    }

    /// The bytes of decoded chunks and shard indices kept.
    pub fn cache_bytes(&self) -> usize {
        self.decoded.lock().expect("the chunk cache").elements * 4
            + self.indices.lock().expect("the index cache").bytes
    }

    /// The array's shape.
    pub fn shape(&self) -> &[u64] {
        &self.shape
    }

    /// The largest value of its elements where they are 8- or 16-bit unsigned integers (an
    /// image's full scale); `None` for other types.
    pub fn unsigned_max(&self) -> Option<f32> {
        match self.dtype {
            DataType::U8 => Some(255.0),
            DataType::U16 => Some(65535.0),
            _ => None,
        }
    }

    /// The shape of the chunks read one at a time (inner chunks when sharded).
    pub fn read_chunk_shape(&self) -> &[u64] {
        self.sharding.as_ref().map_or(&self.chunk, |s| &s.inner)
    }

    /// The file which the read chunk at `coords` is in: its own, or that of its shard.
    pub(crate) fn file_of(&self, coords: &[u64]) -> String {
        match &self.sharding {
            None => self.key(coords),
            Some(s) => {
                let per = self
                    .chunk
                    .iter()
                    .zip(&s.inner)
                    .map(|(chunk, inner)| chunk / inner);
                let shard: Vec<u64> = coords.iter().zip(per).map(|(c, per)| c / per).collect();
                self.key(&shard)
            }
        }
    }

    fn key(&self, chunk: &[u64]) -> String {
        let sep = self.separator.to_string();
        let coords: Vec<String> = chunk.iter().map(u64::to_string).collect();
        let name = coords.join(&sep);
        if self.prefix {
            join(&self.path, &format!("c{sep}{name}"))
        } else {
            join(&self.path, &name)
        }
    }

    /// The index of the shard `shard`: `None` where the shard does not exist.
    async fn index(&self, store: &dyn Store, shard: &[u64]) -> Result<ShardIndex, DataError> {
        if let Some(index) = self.indices.lock().expect("the index cache").get(shard) {
            return Ok(index.clone());
        }
        let _gate = self.reading.enter((true, shard.to_vec())).await;
        if let Some(index) = self.indices.lock().expect("the index cache").get(shard) {
            return Ok(index.clone());
        }
        let s = self.sharding.as_ref().expect("a sharded array");
        let n: u64 = self
            .chunk
            .iter()
            .zip(&s.inner)
            .map(|(c, i)| c / i)
            .product();
        let checksum = if s.index_chain.after.contains(&BytesCodec::Crc32c) {
            4
        } else {
            0
        };
        let size = 16 * n + checksum;
        let key = self.key(shard);
        let range = if s.index_at_end {
            ByteRange::Suffix(size)
        } else {
            ByteRange::At {
                start: 0,
                len: size,
            }
        };
        let index = match store.get(&key, range).await? {
            None => None,
            Some(bytes) => {
                if bytes.len() as u64 != size {
                    return Err(meta_error(&key, "the shard index is cut short"));
                }
                let bytes = s.index_chain.decode(bytes, (16 * n) as usize, &key)?;
                let word = |i: usize| {
                    let b: [u8; 8] = bytes[i * 8..i * 8 + 8].try_into().expect("eight bytes");
                    if s.index_chain.little {
                        u64::from_le_bytes(b)
                    } else {
                        u64::from_be_bytes(b)
                    }
                };
                Some(
                    (0..n as usize)
                        .map(|i| {
                            let (offset, len) = (word(2 * i), word(2 * i + 1));
                            (offset != u64::MAX).then_some((offset, len))
                        })
                        .collect(),
                )
            }
        };
        let index = Arc::new(index);
        self.indices
            .lock()
            .expect("the index cache")
            .insert(shard.to_vec(), index.clone());
        Ok(index)
    }

    /// The decoded elements of the read chunk at `coords` (in read chunks), C order; `None` where
    /// it was never written (its elements are the fill value).
    pub async fn read_chunk(
        &self,
        store: &dyn Store,
        coords: &[u64],
    ) -> Result<Option<Vec<f32>>, DataError> {
        Ok(self
            .read_chunk_bytes(store, coords)
            .await?
            .map(|(bytes, little)| self.dtype.to_f32(&bytes, little)))
    }

    /// The same as `f64`, exactly (but a `uint64` beyond 2^53); not kept.
    pub(crate) async fn read_chunk_f64(
        &self,
        store: &dyn Store,
        coords: &[u64],
    ) -> Result<Option<Vec<f64>>, DataError> {
        let read = self.read_chunk_bytes(store, coords).await?;
        Ok(read.map(|(bytes, little)| self.dtype.to_f64(&bytes, little)))
    }

    /// Whether the `fill_value` of `meta`, its `zarr.json`, is a number its elements can hold.
    pub(crate) fn has_fill_value(&self, meta: &Value) -> bool {
        fill_value(&meta["fill_value"], self.dtype).is_some()
    }

    /// The value of the elements never written.
    pub(crate) fn fill(&self) -> f64 {
        self.fill
    }

    /// The decoded bytes of the read chunk at `coords` with their endianness (little: true).
    async fn read_chunk_bytes(
        &self,
        store: &dyn Store,
        coords: &[u64],
    ) -> Result<Option<(Vec<u8>, bool)>, DataError> {
        let shape = self.read_chunk_shape();
        let elements: u64 = shape.iter().product();
        let size = elements as usize * self.dtype.size();
        let (bytes, chain, what) = match &self.sharding {
            None => {
                let key = self.key(coords);
                let Some(bytes) = store.get(&key, ByteRange::All).await? else {
                    return Ok(None);
                };
                (bytes, &self.chain, key)
            }
            Some(s) => {
                let per: Vec<u64> = self
                    .chunk
                    .iter()
                    .zip(&s.inner)
                    .map(|(c, i)| c / i)
                    .collect();
                let shard: Vec<u64> = coords.iter().zip(&per).map(|(c, p)| c / p).collect();
                let index = self.index(store, &shard).await?;
                let Some(index) = index.as_ref() else {
                    return Ok(None);
                };
                // C order of the inner chunk inside its shard
                let mut i = 0u64;
                for (c, p) in coords.iter().zip(&per) {
                    i = i * p + c % p;
                }
                let Some((start, len)) = index[i as usize] else {
                    return Ok(None);
                };
                let key = self.key(&shard);
                let bytes = store
                    .get(&key, ByteRange::At { start, len })
                    .await?
                    .ok_or_else(|| meta_error(&key, "the shard vanished"))?;
                (bytes, &s.chain, format!("{key} chunk {coords:?}"))
            }
        };
        let bytes = chain.decode(bytes, size, &what)?;
        if bytes.len() != size {
            return Err(meta_error(
                &what,
                format!("{} bytes decoded, {size} expected", bytes.len()),
            ));
        }
        Ok(Some((bytes, chain.little)))
    }

    /// Forget what was read as missing: the chunks that did not exist, and the shard indices of
    /// shards that did not exist or had an empty inner chunk. A store being written adds them.
    pub fn forget_missing(&self) {
        self.decoded
            .lock()
            .expect("the chunk cache")
            .forget_missing();
        self.indices
            .lock()
            .expect("the index cache")
            .retain(|index| {
                index
                    .as_ref()
                    .as_ref()
                    .is_some_and(|i| i.iter().all(Option::is_some))
            });
    }

    async fn read_chunk_cached(
        &self,
        store: &dyn Store,
        coords: &[u64],
    ) -> Result<Option<Arc<Vec<f32>>>, DataError> {
        if let Some(hit) = self.decoded.lock().expect("the chunk cache").get(coords) {
            return Ok(hit);
        }
        let _gate = self.reading.enter((false, coords.to_vec())).await;
        if let Some(hit) = self.decoded.lock().expect("the chunk cache").get(coords) {
            return Ok(hit);
        }
        let values = self.read_chunk(store, coords).await?.map(Arc::new);
        self.decoded
            .lock()
            .expect("the chunk cache")
            .insert(coords.to_vec(), values.clone());
        Ok(values)
    }

    /// The elements in `[lo, hi)` per axis, C order; unwritten chunks give the fill value. The
    /// chunks are read concurrently.
    pub async fn read_region(
        &self,
        store: &dyn Store,
        lo: &[u64],
        hi: &[u64],
    ) -> Result<Vec<f32>, DataError> {
        let chunks = self.chunks_of(lo, hi)?;
        let decoded =
            futures_util::future::join_all(chunks.iter().map(|c| self.read_chunk_cached(store, c)))
                .await;
        let extent: Vec<u64> = (0..lo.len()).map(|a| hi[a] - lo[a]).collect();
        let mut out = room(&extent, self.fill as f32, &self.path)?;
        let cs = self.read_chunk_shape();
        for (chunk, values) in chunks.iter().zip(decoded) {
            let Some(values) = values? else {
                continue;
            };
            copy_overlap(&values, cs, chunk, &mut out, lo, &extent);
        }
        Ok(out)
    }

    /// The elements in `[lo, hi)` per axis as `f64`, exactly (time courses, positions), C order;
    /// not kept in the chunk cache.
    pub async fn read_region_f64(
        &self,
        store: &dyn Store,
        lo: &[u64],
        hi: &[u64],
    ) -> Result<Vec<f64>, DataError> {
        let dtype = self.dtype;
        self.read_region_as(store, lo, hi, self.fill, |bytes, little| {
            Ok(dtype.to_f64(bytes, little))
        })
        .await
    }

    /// The elements in `[lo, hi)` per axis of an array of unsigned integers, exactly (indices,
    /// ids), C order; not kept in the chunk cache.
    pub async fn read_region_u64(
        &self,
        store: &dyn Store,
        lo: &[u64],
        hi: &[u64],
    ) -> Result<Vec<u64>, DataError> {
        let dtype = self.dtype;
        let path = &self.path;
        self.read_region_as(store, lo, hi, self.fill_u64, |bytes, little| {
            dtype
                .to_u64(bytes, little)
                .ok_or_else(|| meta_error(path, "not an array of unsigned integers"))
        })
        .await
    }

    /// The elements in `[lo, hi)` per axis, each chunk's bytes converted with `convert`; `fill`
    /// for chunks never written.
    async fn read_region_as<T: Copy>(
        &self,
        store: &dyn Store,
        lo: &[u64],
        hi: &[u64],
        fill: T,
        convert: impl Fn(&[u8], bool) -> Result<Vec<T>, DataError>,
    ) -> Result<Vec<T>, DataError> {
        let chunks = self.chunks_of(lo, hi)?;
        let decoded =
            futures_util::future::join_all(chunks.iter().map(|c| self.read_chunk_bytes(store, c)))
                .await;
        let extent: Vec<u64> = (0..lo.len()).map(|a| hi[a] - lo[a]).collect();
        let mut out = room(&extent, fill, &self.path)?;
        let cs = self.read_chunk_shape();
        for (chunk, values) in chunks.iter().zip(decoded) {
            let Some((bytes, little)) = values? else {
                continue;
            };
            let values = convert(&bytes, little)?;
            copy_overlap(&values, cs, chunk, &mut out, lo, &extent);
        }
        Ok(out)
    }

    /// The read chunks the region `[lo, hi)` touches, last axis fastest.
    fn chunks_of(&self, lo: &[u64], hi: &[u64]) -> Result<Vec<Vec<u64>>, DataError> {
        chunks_in(&self.shape, self.read_chunk_shape(), lo, hi, &self.path)
    }
}

/// The chunks (of shape `cs`) of an array of `shape` (at `path`) the region `[lo, hi)` touches,
/// last axis fastest.
pub(crate) fn chunks_in(
    shape: &[u64],
    cs: &[u64],
    lo: &[u64],
    hi: &[u64],
    path: &str,
) -> Result<Vec<Vec<u64>>, DataError> {
    let nd = shape.len();
    if lo.len() != nd || hi.len() != nd || (0..nd).any(|a| lo[a] >= hi[a] || hi[a] > shape[a]) {
        return Err(meta_error(
            path,
            format!("the region {lo:?}..{hi:?} is outside {shape:?}"),
        ));
    }
    if cs.len() != nd || cs.contains(&0) {
        return Err(meta_error(path, "its chunks do not match its shape"));
    }
    let elements = product((0..nd).map(|a| hi[a] - lo[a]));
    if elements.is_none_or(|n| n > MAX_REGION_ELEMENTS) {
        return Err(too_much(
            path,
            format_args!("a region of {lo:?}..{hi:?} elements"),
        ));
    }
    let first: Vec<u64> = (0..nd).map(|a| lo[a] / cs[a]).collect();
    let last: Vec<u64> = (0..nd).map(|a| (hi[a] - 1) / cs[a]).collect();
    let count = product((0..nd).map(|a| last[a] - first[a] + 1));
    if count.is_none_or(|n| n > MAX_REGION_CHUNKS) {
        return Err(too_much(
            path,
            format_args!("a region of {lo:?}..{hi:?} in chunks of {cs:?}"),
        ));
    }
    let mut chunks = Vec::new();
    let mut c = first.clone();
    loop {
        chunks.push(c.clone());
        // the next chunk coordinate, last axis fastest
        let mut a = nd;
        loop {
            if a == 0 {
                break;
            }
            a -= 1;
            if c[a] < last[a] {
                c[a] += 1;
                break;
            }
            c[a] = first[a];
        }
        if c == first {
            break;
        }
    }
    Ok(chunks)
}

/// Copy the part of chunk `chunk` (of shape `cs`, values `values`) inside the region at `lo` of
/// `extent` into `out`, row by row along the last axis.
pub(crate) fn copy_overlap<T: Copy>(
    values: &[T],
    cs: &[u64],
    chunk: &[u64],
    out: &mut [T],
    lo: &[u64],
    extent: &[u64],
) {
    let nd = cs.len();
    let start: Vec<u64> = (0..nd).map(|a| (chunk[a] * cs[a]).max(lo[a])).collect();
    let end: Vec<u64> = (0..nd)
        .map(|a| ((chunk[a] + 1) * cs[a]).min(lo[a] + extent[a]))
        .collect();
    let run = (end[nd - 1] - start[nd - 1]) as usize;
    let mut p = start.clone();
    loop {
        let (mut src, mut dst) = (0u64, 0u64);
        for a in 0..nd {
            src = src * cs[a] + (p[a] - chunk[a] * cs[a]);
            dst = dst * extent[a] + (p[a] - lo[a]);
        }
        let (src, dst) = (src as usize, dst as usize);
        out[dst..dst + run].copy_from_slice(&values[src..src + run]);
        // the next row: every axis but the last
        let mut a = nd - 1;
        loop {
            if a == 0 {
                return;
            }
            a -= 1;
            p[a] += 1;
            if p[a] < end[a] {
                break;
            }
            p[a] = start[a];
        }
    }
}

#[cfg(test)]
mod date_tests {
    use super::*;

    #[test]
    fn http_dates_read_as_utc_seconds() {
        assert_eq!(
            http_date_seconds("Sat, 12 Dec 2026 12:10:31 GMT"),
            Some(1_797_077_431.0)
        );
        assert_eq!(
            http_date_seconds("Thu, 01 Jan 1970 00:00:00 GMT"),
            Some(0.0)
        );
        assert_eq!(
            http_date_seconds("Tue, 29 Feb 2028 23:59:59 GMT"),
            Some(1_835_481_599.0)
        );
        for bad in [
            "",
            "Sat, 12 Dec 2026 12:10:31",
            "Sat, 12 Dek 2026 12:10:31 GMT",
            "Saturday, 12-Dec-26 12:10:31 GMT",
            "Sat, 12 Dec 2026 12:10 GMT",
        ] {
            assert_eq!(http_date_seconds(bad), None, "{bad}");
        }
    }
}

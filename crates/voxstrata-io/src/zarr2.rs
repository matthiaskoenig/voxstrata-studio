//! A Zarr v2 reader in pure Rust for native and wasm alike, as OME-Zarr 0.4 slides are written
//! (bioformats2raw's layout): an array's `.zarray` (its shape, chunks, element type, fill value
//! and compressor; C order, no filters), its chunks under `.` or `/` between their indices, and
//! a group's `.zattrs`.
//!
//! The compressors read are none, `zlib`, `gzip`, `zstd` and `blosc`. Blosc's framing (its
//! header, blocks and split streams) and its byte and bit shuffles are decoded here
//! ([`blosc`]), over lz4_flex (lz4 and lz4hc), ruzstd (zstd) and miniz_oxide (zlib); Zarr v3's
//! `blosc` and `gzip` codecs ([`crate::zarr3`]) decode through the same functions.

use serde_json::Value;
use voxstrata_data::DataError;

use crate::zarr3::{ByteRange, MAX_METADATA_BYTES, Store};

fn meta_error(what: &str, message: impl std::fmt::Display) -> DataError {
    DataError::Metadata(format!("{what}: {message}"))
}

fn join(path: &str, key: &str) -> String {
    let path = path.trim_matches('/');
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}/{key}")
    }
}

/// Read and parse the JSON at `<path>/<name>` (`.zattrs`, `.zarray`, `.zgroup`); `None` where it
/// does not exist.
pub async fn json_if_any(
    store: &dyn Store,
    path: &str,
    name: &str,
) -> Result<Option<Value>, DataError> {
    let key = join(path, name);
    match store.whole(&key, MAX_METADATA_BYTES).await? {
        None => Ok(None),
        Some(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| meta_error(&key, e)),
    }
}

/// The attributes of the group or array at `path` (its `.zattrs`); `None` where it has none.
pub async fn attributes(store: &dyn Store, path: &str) -> Result<Option<Value>, DataError> {
    json_if_any(store, path, ".zattrs").await
}

/// The element types read: unsigned integers and floats, little or big endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    U8,
    U16,
    U32,
    I16,
    I32,
    F32,
    F64,
}

impl Kind {
    fn size(self) -> usize {
        match self {
            Kind::U8 => 1,
            Kind::U16 | Kind::I16 => 2,
            Kind::U32 | Kind::I32 | Kind::F32 => 4,
            Kind::F64 => 8,
        }
    }

    /// The type of a `.zarray`'s `dtype` (`|u1`, `<u2`, `>f4`, ...) and whether it is little
    /// endian.
    fn parse(dtype: &str) -> Option<(Kind, bool)> {
        let (order, code) = dtype.split_at_checked(1)?;
        let little = match order {
            "<" | "|" => true,
            ">" => false,
            _ => return None,
        };
        let kind = match code {
            "u1" => Kind::U8,
            "u2" => Kind::U16,
            "u4" => Kind::U32,
            "i2" => Kind::I16,
            "i4" => Kind::I32,
            "f4" => Kind::F32,
            "f8" => Kind::F64,
            _ => return None,
        };
        Some((kind, little || kind == Kind::U8))
    }

    /// Every element of `bytes` as `f32` (exact for the integers of up to 16 bits).
    fn to_f32(self, bytes: &[u8], little: bool) -> Vec<f32> {
        macro_rules! each {
            ($t:ty, $n:expr) => {
                bytes
                    .chunks_exact($n)
                    .map(|b| {
                        let b = b.try_into().expect("an element");
                        (if little {
                            <$t>::from_le_bytes(b)
                        } else {
                            <$t>::from_be_bytes(b)
                        }) as f32
                    })
                    .collect()
            };
        }
        match self {
            Kind::U8 => bytes.iter().map(|&v| f32::from(v)).collect(),
            Kind::U16 => each!(u16, 2),
            Kind::U32 => each!(u32, 4),
            Kind::I16 => each!(i16, 2),
            Kind::I32 => each!(i32, 4),
            Kind::F32 => each!(f32, 4),
            Kind::F64 => each!(f64, 8),
        }
    }
}

/// A compressor of Zarr v2 (or a bytes-to-bytes codec of Zarr v3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compressor {
    /// The chunk's bytes as they are.
    None,
    /// zlib's format (RFC 1950).
    Zlib,
    /// gzip's format (RFC 1952).
    Gzip,
    /// A zstd frame.
    Zstd,
    /// A blosc frame (its compressor and shuffle in its header).
    Blosc,
}

impl Compressor {
    /// The compressor a `.zarray` names (`null` or an object with its `id`).
    fn of(value: &Value, what: &str) -> Result<Compressor, DataError> {
        if value.is_null() {
            return Ok(Compressor::None);
        }
        let id = value["id"].as_str().unwrap_or_default();
        Ok(match id {
            "zlib" => Compressor::Zlib,
            "gzip" => Compressor::Gzip,
            "zstd" => Compressor::Zstd,
            "blosc" => Compressor::Blosc,
            other => {
                return Err(meta_error(
                    what,
                    format!("the compressor {other} is not read (zlib, gzip, zstd and blosc are)"),
                ));
            }
        })
    }

    /// `bytes` decompressed; `size` is the size they decompress to.
    pub(crate) fn decode(
        self,
        bytes: Vec<u8>,
        size: usize,
        what: &str,
    ) -> Result<Vec<u8>, DataError> {
        match self {
            Compressor::None => Ok(bytes),
            Compressor::Zlib => {
                miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&bytes, size)
                    .map_err(|_| meta_error(what, unread_as("zlib")))
            }
            Compressor::Gzip => gunzip(&bytes, size).map_err(|e| meta_error(what, e)),
            Compressor::Zstd => unzstd(&bytes, size).map_err(|e| meta_error(what, e)),
            Compressor::Blosc => blosc::decode(&bytes, size).map_err(|e| meta_error(what, e)),
        }
    }
}

/// `bytes` decompressed by the compressor `id` of a `.zarray` (`zlib`, `gzip`, `zstd`, `blosc`)
/// to `size` bytes; what went wrong where they do not decompress.
pub fn decode_compressed(id: &str, bytes: &[u8], size: usize) -> Result<Vec<u8>, String> {
    let compressor =
        Compressor::of(&serde_json::json!({ "id": id }), id).map_err(|e| e.to_string())?;
    compressor
        .decode(bytes.to_vec(), size, "the chunk")
        .map_err(|e| e.to_string())
}

/// What is said of bytes a decoder of `codec` refused. In words: what the decoder's library says
/// of it is how a program prints an error (`BadMagicNumber(1663070062)`), and it reaches the
/// window where a map or a store is damaged.
fn unread_as(codec: &str) -> String {
    format!("the bytes cannot be read as {codec}")
}

/// The bytes of a zstd frame which decompresses to `size` bytes.
pub(crate) fn unzstd(bytes: &[u8], size: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; size];
    let n = ruzstd::decoding::FrameDecoder::new()
        .decode_all(bytes, &mut out)
        .map_err(|_| unread_as("zstd"))?;
    out.truncate(n);
    Ok(out)
}

/// The bytes of a gzip member (RFC 1952) which decompresses to at most `limit` bytes.
pub(crate) fn gunzip(bytes: &[u8], limit: usize) -> Result<Vec<u8>, String> {
    const FHCRC: u8 = 2;
    const FEXTRA: u8 = 4;
    const FNAME: u8 = 8;
    const FCOMMENT: u8 = 16;
    let short = || "gzip: cut short".to_owned();
    if bytes.len() < 18 || bytes[0] != 0x1f || bytes[1] != 0x8b || bytes[2] != 8 {
        return Err("gzip: not a gzip member of deflate".to_owned());
    }
    let flags = bytes[3];
    let mut at = 10;
    if flags & FEXTRA != 0 {
        let n = u16::from_le_bytes([
            *bytes.get(at).ok_or_else(short)?,
            *bytes.get(at + 1).ok_or_else(short)?,
        ]);
        at += 2 + usize::from(n);
    }
    for flag in [FNAME, FCOMMENT] {
        if flags & flag != 0 {
            let end = bytes
                .get(at..)
                .and_then(|rest| rest.iter().position(|&b| b == 0))
                .ok_or_else(short)?;
            at += end + 1;
        }
    }
    if flags & FHCRC != 0 {
        at += 2;
    }
    let body = bytes
        .get(at..bytes.len().saturating_sub(8))
        .ok_or_else(short)?;
    miniz_oxide::inflate::decompress_to_vec_with_limit(body, limit).map_err(|_| unread_as("gzip"))
}

/// An array of a Zarr v2 store: its shape, chunking, element type and compressor.
#[derive(Debug)]
pub struct Array2 {
    path: String,
    shape: Vec<u64>,
    chunk: Vec<u64>,
    kind: Kind,
    little: bool,
    fill: f32,
    separator: char,
    compressor: Compressor,
}

fn sizes(v: &Value, what: &str, key: &str) -> Result<Vec<u64>, DataError> {
    v.as_array()
        .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>())
        .ok_or_else(|| meta_error(what, format!("{key} is not a list of sizes")))
}

impl Array2 {
    /// Open the array at `path` of `store` (its `.zarray`).
    pub async fn open(store: &dyn Store, path: &str) -> Result<Array2, DataError> {
        let meta = json_if_any(store, path, ".zarray").await?.ok_or_else(|| {
            DataError::Metadata(format!("{} does not exist", join(path, ".zarray")))
        })?;
        Array2::from_metadata(path, &meta)
    }

    /// The array at `path` described by `meta` (its `.zarray`).
    pub fn from_metadata(path: &str, meta: &Value) -> Result<Array2, DataError> {
        let what = join(path, ".zarray");
        if meta["zarr_format"].as_u64() != Some(2) {
            return Err(meta_error(&what, "not a Zarr v2 array"));
        }
        let shape = sizes(&meta["shape"], &what, "shape")?;
        let chunk = sizes(&meta["chunks"], &what, "chunks")?;
        if chunk.len() != shape.len() || chunk.contains(&0) {
            return Err(meta_error(&what, "its chunks do not match its shape"));
        }
        let dtype = meta["dtype"].as_str().unwrap_or_default();
        let (kind, little) = Kind::parse(dtype)
            .ok_or_else(|| meta_error(&what, format!("the data type {dtype} is not read")))?;
        crate::zarr3::check_chunks(&what, &shape, &chunk, &chunk, kind.size())?;
        if meta["order"].as_str().is_some_and(|o| o != "C") {
            return Err(meta_error(&what, "only C order is read"));
        }
        match &meta["filters"] {
            Value::Null => {}
            Value::Array(a) if a.is_empty() => {}
            _ => return Err(meta_error(&what, "filters are not read")),
        }
        let separator = meta["dimension_separator"]
            .as_str()
            .and_then(|s| s.chars().next())
            .unwrap_or('.');
        let fill = match &meta["fill_value"] {
            Value::Number(n) => n.as_f64().unwrap_or(0.0) as f32,
            Value::String(s) if s == "NaN" => f32::NAN,
            _ => 0.0,
        };
        Ok(Array2 {
            path: path.trim_matches('/').to_owned(),
            shape,
            chunk,
            kind,
            little,
            fill,
            separator,
            compressor: Compressor::of(&meta["compressor"], &what)?,
        })
    }

    /// The array's shape.
    pub fn shape(&self) -> &[u64] {
        &self.shape
    }

    /// The shape of its chunks.
    pub fn chunk_shape(&self) -> &[u64] {
        &self.chunk
    }

    /// The largest value of its elements where they are 8- or 16-bit unsigned integers (an
    /// image's full scale); `None` for other types.
    pub fn unsigned_max(&self) -> Option<f32> {
        match self.kind {
            Kind::U8 => Some(255.0),
            Kind::U16 => Some(65535.0),
            _ => None,
        }
    }

    fn key(&self, coords: &[u64]) -> String {
        let name: Vec<String> = coords.iter().map(u64::to_string).collect();
        join(&self.path, &name.join(&self.separator.to_string()))
    }

    /// The elements of chunk `coords` (in chunks), C order; `None` where it was never written
    /// (its elements are the fill value).
    pub async fn read_chunk(
        &self,
        store: &dyn Store,
        coords: &[u64],
    ) -> Result<Option<Vec<f32>>, DataError> {
        let key = self.key(coords);
        let Some(bytes) = store.get(&key, ByteRange::All).await? else {
            return Ok(None);
        };
        let size = self.chunk.iter().product::<u64>() as usize * self.kind.size();
        let bytes = self.compressor.decode(bytes, size, &key)?;
        crate::zarr3::count_decoded();
        if bytes.len() != size {
            return Err(meta_error(
                &key,
                format!("{} bytes decoded, {size} expected", bytes.len()),
            ));
        }
        Ok(Some(self.kind.to_f32(&bytes, self.little)))
    }

    /// The elements in `[lo, hi)` per axis, C order; unwritten chunks give the fill value. The
    /// chunks are read concurrently.
    pub async fn read_region(
        &self,
        store: &dyn Store,
        lo: &[u64],
        hi: &[u64],
    ) -> Result<Vec<f32>, DataError> {
        let chunks = crate::zarr3::chunks_in(&self.shape, &self.chunk, lo, hi, &self.path)?;
        let decoded =
            futures_util::future::join_all(chunks.iter().map(|c| self.read_chunk(store, c))).await;
        let extent: Vec<u64> = (0..lo.len()).map(|a| hi[a] - lo[a]).collect();
        let mut out = crate::zarr3::room(&extent, self.fill, &self.path)?;
        for (chunk, values) in chunks.iter().zip(decoded) {
            let Some(values) = values? else {
                continue;
            };
            crate::zarr3::copy_overlap(&values, &self.chunk, chunk, &mut out, lo, &extent);
        }
        Ok(out)
    }
}

pub mod blosc {
    //! Blosc frames (c-blosc 1, format versions 2 and 3, as numcodecs and bioformats2raw write
    //! them): a 16-byte header, the blocks' offsets, then each block as one stream or as one per
    //! byte of an element (split), each stream compressed by the frame's compressor or stored;
    //! after decompression the block is unshuffled (bytes or bits). A frame whose bytes did not
    //! compress holds them as they are after its header.

    /// Its header's flags: the bytes shuffled, stored as they are, the bits shuffled, and the
    /// blocks not split into a stream per byte of an element.
    const SHUFFLED: u8 = 0x01;
    const STORED: u8 = 0x02;
    const BIT_SHUFFLED: u8 = 0x04;
    const NOT_SPLIT: u8 = 0x10;
    /// The largest element split into streams, and the fewest elements of a block that is.
    const MAX_SPLITS: usize = 16;
    const MIN_BUFFER: usize = 128;
    const HEADER: usize = 16;

    fn word(bytes: &[u8], at: usize) -> Result<usize, String> {
        bytes
            .get(at..at + 4)
            .map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")) as usize)
            .ok_or_else(|| "blosc: the frame is cut short".to_owned())
    }

    /// The bytes a blosc frame of a chunk of `expected` bytes holds; refused before a byte is
    /// read where its header says another size (no room made for what a corrupt or hostile
    /// header claims).
    pub fn decode(frame: &[u8], expected: usize) -> Result<Vec<u8>, String> {
        if frame.len() < HEADER {
            return Err("blosc: the frame is cut short".to_owned());
        }
        let version = frame[0];
        let flags = frame[2];
        let typesize = usize::from(frame[3]).max(1);
        let nbytes = word(frame, 4)?;
        let blocksize = word(frame, 8)?;
        let cbytes = word(frame, 12)?;
        if nbytes != expected {
            return Err(format!(
                "the chunk's blosc frame says it holds {nbytes} bytes, where a chunk of the \
                 array holds {expected}: it is damaged"
            ));
        }
        if cbytes > frame.len() {
            return Err(format!(
                "blosc: the frame says {cbytes} bytes, {} are there",
                frame.len()
            ));
        }
        if flags & STORED != 0 {
            return frame
                .get(HEADER..HEADER + nbytes)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| "blosc: the frame is cut short".to_owned());
        }
        if nbytes == 0 {
            return Ok(Vec::new());
        }
        if blocksize == 0 {
            return Err("blosc: a block of no bytes".to_owned());
        }
        let compressor = flags >> 5;
        let blocks = nbytes.div_ceil(blocksize);
        let mut out = vec![0u8; nbytes];
        let mut scratch = vec![0u8; blocksize];
        for b in 0..blocks {
            let start = word(frame, HEADER + 4 * b)?;
            let bsize = blocksize.min(nbytes - b * blocksize);
            let leftover = bsize < blocksize;
            let split = flags & NOT_SPLIT == 0
                && !leftover
                && typesize <= MAX_SPLITS
                && bsize / typesize >= MIN_BUFFER;
            let streams = if split { typesize } else { 1 };
            let per = bsize / streams;
            let shuffled =
                flags & (SHUFFLED | BIT_SHUFFLED) != 0 && typesize > 1 || flags & BIT_SHUFFLED != 0;
            let target = &mut scratch[..bsize];
            let mut at = start;
            for s in 0..streams {
                let size = word(frame, at)?;
                at += 4;
                let stream = frame
                    .get(at..at + size)
                    .ok_or_else(|| "blosc: a stream is cut short".to_owned())?;
                let into = &mut target[s * per..(s + 1) * per];
                if size == per {
                    into.copy_from_slice(stream);
                } else {
                    decompress(compressor, stream, into)?;
                }
                at += size;
            }
            let block = &mut out[b * blocksize..b * blocksize + bsize];
            if !shuffled {
                block.copy_from_slice(target);
            } else if flags & BIT_SHUFFLED != 0 {
                bit_unshuffle(target, block, typesize, version);
            } else {
                byte_unshuffle(target, block, typesize);
            }
        }
        Ok(out)
    }

    /// Decompress `stream` of the frame's compressor `code` into all of `into`.
    fn decompress(code: u8, stream: &[u8], into: &mut [u8]) -> Result<(), String> {
        let n = match code {
            // lz4 and lz4hc: a raw lz4 block
            1 => lz4_flex::block::decompress_into(stream, into)
                .map_err(|_| super::unread_as("lz4 in blosc"))?,
            3 => {
                let bytes =
                    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(stream, into.len())
                        .map_err(|_| super::unread_as("zlib in blosc"))?;
                let n = bytes.len().min(into.len());
                into[..n].copy_from_slice(&bytes[..n]);
                bytes.len()
            }
            4 => {
                let bytes = super::unzstd(stream, into.len()).map_err(|e| format!("blosc {e}"))?;
                let n = bytes.len().min(into.len());
                into[..n].copy_from_slice(&bytes[..n]);
                bytes.len()
            }
            0 => {
                return Err(
                    "blosc: its compressor blosclz is not read (lz4, zlib and zstd are)".to_owned(),
                );
            }
            2 => {
                return Err(
                    "blosc: its compressor snappy is not read (lz4, zlib and zstd are)".to_owned(),
                );
            }
            other => return Err(format!("blosc: an unknown compressor ({other})")),
        };
        if n != into.len() {
            return Err(format!(
                "blosc: a stream gave {n} bytes, {} expected",
                into.len()
            ));
        }
        Ok(())
    }

    /// Undo the byte shuffle of a block (blosc's, and that of the codec `numcodecs.shuffle`):
    /// byte `j` of element `i` was at `j * n + i` (`n` elements); the bytes past the last whole
    /// element are as they were. `typesize` is at least 1, and `to` as long as `from`.
    pub(crate) fn byte_unshuffle(from: &[u8], to: &mut [u8], typesize: usize) {
        let n = from.len() / typesize;
        for j in 0..typesize {
            let plane = &from[j * n..(j + 1) * n];
            for (i, &b) in plane.iter().enumerate() {
                to[i * typesize + j] = b;
            }
        }
        let whole = n * typesize;
        to[whole..].copy_from_slice(&from[whole..]);
    }

    /// Undo the bit shuffle of a block (bitshuffle's transpose): bit `k` of byte `j` of element
    /// `i` was bit `i % 8` of byte `i / 8` of row `8 j + k`, each row `n / 8` bytes. Format 2
    /// shuffles a block only of a multiple of 8 elements; format 3 shuffles the most such
    /// elements and leaves the rest as they were.
    fn bit_unshuffle(from: &[u8], to: &mut [u8], typesize: usize, version: u8) {
        let n = from.len() / typesize;
        let shuffled = if version <= 2 {
            if n.is_multiple_of(8) { n } else { 0 }
        } else {
            n - n % 8
        };
        let row = shuffled / 8;
        to[..shuffled * typesize].fill(0);
        for j in 0..typesize {
            for k in 0..8 {
                let bits = &from[(8 * j + k) * row..(8 * j + k + 1) * row];
                for (g, &byte) in bits.iter().enumerate() {
                    if byte == 0 {
                        continue;
                    }
                    for m in 0..8 {
                        if byte >> m & 1 == 1 {
                            to[(8 * g + m) * typesize + j] |= 1 << k;
                        }
                    }
                }
            }
        }
        let done = shuffled * typesize;
        to[done..].copy_from_slice(&from[done..]);
    }

    /// The blosc frame of `bytes` (elements of `typesize` bytes): one block, the bytes
    /// shuffled, each byte's stream compressed by `code` (1 lz4, 3 zlib, 4 zstd) by `compress`,
    /// or stored where that is no smaller. For the stores of the tests.
    #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
    pub fn encode(
        bytes: &[u8],
        typesize: usize,
        code: u8,
        compress: impl Fn(&[u8]) -> Vec<u8>,
    ) -> Vec<u8> {
        let n = bytes.len() / typesize;
        let mut shuffled = vec![0u8; bytes.len()];
        for i in 0..n {
            for j in 0..typesize {
                shuffled[j * n + i] = bytes[i * typesize + j];
            }
        }
        let whole = n * typesize;
        shuffled[whole..].copy_from_slice(&bytes[whole..]);
        let split = typesize > 1 && typesize <= MAX_SPLITS && n >= MIN_BUFFER;
        let streams = if split { typesize } else { 1 };
        let per = bytes.len() / streams;
        let mut body = Vec::new();
        for s in 0..streams {
            let part = &shuffled[s * per..(s + 1) * per];
            let packed = compress(part);
            let packed = if packed.len() < part.len() {
                packed
            } else {
                part.to_vec()
            };
            body.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            body.extend_from_slice(&packed);
        }
        let mut flags = SHUFFLED | (code << 5);
        if !split {
            flags |= NOT_SPLIT;
        }
        let total = HEADER + 4 + body.len();
        let mut frame = vec![2, 1, flags, typesize as u8];
        frame.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        frame.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        frame.extend_from_slice(&(total as u32).to_le_bytes());
        frame.extend_from_slice(&((HEADER + 4) as u32).to_le_bytes());
        frame.extend_from_slice(&body);
        frame
    }
}

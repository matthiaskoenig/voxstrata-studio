//! The maps of a scene (`maps` of voxstrata's `scene/1`): 2D Zarr v3 arrays of numbers, read tile
//! by tile as pictures for the renderer's slide layers ([`voxstrata_render::SlideLayer`]).
//!
//! A map lies as the simulator samples it (voxstrata's `docs/contracts.md` and its crate `maps`):
//! rows go along y and columns along x, and `origin_um` is the centre of pixel (0, 0), so that
//! pixel (r, c) is centred at `origin_um + [c, r] * um_per_px`. A pixel equal to `no_value`, in the
//! precision of the array, has no value, and neither has a NaN.
//!
//! Opening one reads its metadata alone. Of a map of more than [`MAX_DRAWN`] rows or columns every
//! nth pixel along both is drawn, at its own place. A coarser level of the picture is of every
//! second, fourth and so on of these. Its range is of all its pixels.
//!
//! What a map keeps in memory for the tiles to come is bounded: at most [`MAX_CHUNK_PIXELS`] pixels
//! of its chunks (128 MiB), and of its picture a coarse level of at most [`OVERVIEW`] pixels a side
//! (8 MiB), since the coarse tiles are of all its chunks. Nothing is kept of one that is not shown
//! ([`MapImage::keep`]), nor by the survey of a range. A chunk that is read takes twice that at
//! most, and its bytes as they are stored, until it is.
//!
//! What a run reads of a map is not what Studio draws: [`check`] tells one from the other.

use std::ops::Range;
use std::sync::{Arc, Mutex, MutexGuard};

use contracts::MapSpec;
use serde_json::Value;
use voxstrata_data::DataError;
use voxstrata_render::{Colormap, Rgba8Tile, SlideLevel, SlidePyramid, TileKey};

use crate::IoError;
use crate::zarr3::{self, Array, ChunkCache, Gates, MAX_REGION_CHUNKS, Store};

/// The most rows and columns drawn of a map.
pub const MAX_DRAWN: u32 = 4096;

/// The rows and columns of a tile.
pub const TILE: u32 = 512;

/// The most rows and columns of the coarse level of a picture that is kept.
pub const OVERVIEW: u32 = 1024;

/// The most pixels of a chunk that is read, and of all the chunks that are kept of a map for its next
/// tiles: 128 MiB of them. A map of larger chunks is not drawn.
pub const MAX_CHUNK_PIXELS: u64 = 1 << 24;

/// The most pixels gone through for the range, with those of its last chunks beyond the map.
const MAX_PIXELS_READ: u64 = 1 << 34;

/// What the simulator reads of a map (voxstrata v0.3.0-rc.1).
///
/// `Map::read` in its `crates/maps/src/lib.rs` takes an array of two dimensions of one of these data
/// types and gives anything else back as an error. The codecs are those which `zarrs` 0.23.14
/// registers for the program: `crates/voxstrata/Cargo.toml`, as `crates/maps/Cargo.toml` and
/// `crates/simulation/Cargo.toml`, takes it without its default features and with `filesystem`,
/// `zstd`, `sharding` and `crc32c`. So `gzip`, `blosc` and `transpose` are not among them. (Those of
/// texts, `vlen` and its like, are left out here: they hold no numbers.)
struct SimulatorReads {
    /// The names of its data types, each with those it has in Zarr v2.
    data_types: [(&'static str, [&'static str; 2]); 2],
    /// Its codecs, each with what it makes.
    codecs: [(&'static str, Makes); 10],
    /// Its codecs in Zarr v2, each as a filter or as the compressor.
    codecs_v2: [&'static str; 3],
}

/// What a codec makes of what it is given when an array is written.
#[derive(Clone, Copy, PartialEq)]
enum Makes {
    Array,
    Bytes,
    /// Of bytes others.
    OtherBytes,
}

const SIMULATOR_READS: SimulatorReads = SimulatorReads {
    data_types: [("float32", ["<f4", ">f4"]), ("float64", ["<f8", ">f8"])],
    codecs: [
        ("numcodecs.fixedscaleoffset", Makes::Array),
        ("reshape", Makes::Array),
        ("zarrs.squeeze", Makes::Array),
        ("bytes", Makes::Bytes),
        // (another name of the same)
        ("endian", Makes::Bytes),
        ("packbits", Makes::Bytes),
        (SHARDING, Makes::Bytes),
        ("crc32c", Makes::OtherBytes),
        ("numcodecs.shuffle", Makes::OtherBytes),
        ("zstd", Makes::OtherBytes),
    ],
    codecs_v2: ["fixedscaleoffset", "shuffle", "zstd"],
};

const SHARDING: &str = "sharding_indexed";

/// What stands against a map, by what its metadata say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The simulator does not read it, so a run that uses it fails: why.
    Run(String),
    /// The simulator reads it, and Studio does not draw it: why.
    Drawing(String),
}

/// What reading all that is drawn of a map tells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Survey {
    /// The least and the greatest value, which may be infinite, as the simulator samples them;
    /// none where no pixel has one.
    pub values: Option<[f64; 2]>,
    /// The least and the greatest of the finite ones, which have a place on a scale; none where
    /// there is none.
    pub range: Option<[f64; 2]>,
    /// A number of all the values, another one where a value is another.
    pub fingerprint: u64,
}

/// A map of a scene, opened.
pub struct MapImage {
    store: Arc<dyn Store>,
    array: Array,
    data_type: String,
    /// `[rows, cols]`.
    size: [u64; 2],
    um_per_px: f64,
    origin_um: [f64; 2],
    /// As the array holds it.
    no_value: Option<f64>,
    every: u64,
    levels: Vec<SlideLevel>,
    kept: Mutex<Kept>,
    /// The chunks being read, by their places, and the overview, which has none.
    reading: Gates<Vec<u64>>,
}

/// What is kept of a map for its next tiles.
struct Kept {
    /// Whether anything is.
    on: bool,
    chunks: ChunkCache<f64>,
    /// The values of the finest level of at most [`OVERVIEW`] pixels a side, once they are read.
    overview: Option<Arc<Vec<f64>>>,
}

impl Kept {
    fn new(on: bool) -> Kept {
        Kept {
            on,
            chunks: ChunkCache::new(MAX_CHUNK_PIXELS as usize),
            overview: None,
        }
    }
}

impl std::fmt::Debug for MapImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapImage")
            .field("size", &self.size)
            .field("bounds_um", &self.bounds_um())
            .finish_non_exhaustive()
    }
}

/// What is said of the file `name` of a map that does not hold what it should.
fn damaged(name: &str) -> String {
    format!("its {name} is damaged. Write the map again")
}

/// The most characters repeated of what a decoder said.
const REASON: usize = 100;

/// Why the file `name` of a map could not be read, for who made the map. What the decoder found
/// stands behind the advice, on one line and cut: it helps no one to mend the file, and it is
/// all anyone can learn of what is wrong with it.
fn unread(name: &str, why: DataError) -> DataError {
    match why {
        DataError::Metadata(reason) => {
            let reason: String = reason.split_whitespace().collect::<Vec<_>>().join(" ");
            let reason: String = reason.chars().take(REASON).collect();
            let said = damaged(name);
            DataError::Failed(match reason.is_empty() {
                true => said,
                false => format!("{said} (the reader says: {reason})"),
            })
        }
        DataError::Store { message, .. } => {
            // (without the number of an error of the system: "Permission denied (os error 13)")
            let message = message.split(" (os error").next().unwrap_or_default();
            DataError::Failed(format!(
                "its {name} cannot be read: {message}. Check that file, or write the map again"
            ))
        }
        why => why,
    }
}

fn no_map(why: impl Into<String>) -> IoError {
    IoError::Contract(why.into())
}

/// The rows and the columns that `meta`, a `zarr.json`, says.
fn size_of(meta: &Value) -> Result<[u64; 2], IoError> {
    let shape = meta["shape"].as_array().and_then(|shape| {
        let sizes = shape.iter().map(Value::as_u64);
        sizes.collect::<Option<Vec<u64>>>()
    });
    let shape = shape.ok_or_else(|| no_map("its shape is not a list of sizes"))?;
    let [rows, cols] = shape[..] else {
        let has = match shape.len() {
            0 => "no dimensions".to_owned(),
            1 => "1 dimension".to_owned(),
            n => format!("{n} dimensions"),
        };
        return Err(no_map(format!(
            "it has {has}, and a map has two: rows and columns"
        )));
    };
    // (the simulator samples between two pixels along each)
    if rows < 2 || cols < 2 {
        let why =
            format!("it is {rows} x {cols} pixels, and a map has two rows and columns at least");
        return Err(no_map(why));
    }
    if rows > u64::from(u32::MAX) || cols > u64::from(u32::MAX) {
        return Err(no_map(format!(
            "it is {rows} x {cols} pixels, more than a map can have"
        )));
    }
    Ok([rows, cols])
}

/// The levels of the picture: every `every`th pixel, then every second of these and so on, down to
/// a level of one tile.
fn levels(size: [u64; 2], every: u64, um_per_px: f64, origin_um: [f64; 2]) -> Vec<SlideLevel> {
    let mut levels: Vec<SlideLevel> = Vec::new();
    let mut step = every;
    loop {
        // (at most MAX_DRAWN)
        let size = size.map(|n| n.div_ceil(step) as u32);
        levels.push(SlideLevel {
            size,
            tile: [TILE; 2],
            um_per_px: um_per_px * step as f64,
            origin_um,
        });
        if size.iter().all(|n| *n <= TILE) {
            return levels;
        }
        step *= 2;
    }
}

/// What stands against the array at the root of `store` as a map, by its metadata; none where a run
/// reads it and Studio draws it.
pub async fn check(store: &dyn Store) -> Option<Fault> {
    let meta = match metadata(store).await {
        Ok(Metadata::V3(meta)) => meta,
        Ok(Metadata::V2(old)) => {
            return Some(match refused_v2(&old) {
                Some(why) => Fault::Run(why),
                None => Fault::Drawing("it is Zarr v2, and Studio draws maps of Zarr v3".into()),
            });
        }
        Err(why) => return Some(Fault::Run(why.to_string())),
    };
    let run = refused(&meta).map(Fault::Run);
    run.or_else(|| Some(Fault::Drawing(Head::new(&meta).err()?.to_string())))
}

/// Why the simulator refuses an array of the metadata `meta` as a map; none where it reads it.
fn refused(meta: &Value) -> Option<String> {
    let size = match size_of(meta) {
        Ok(size) => size,
        Err(why) => return Some(why.to_string()),
    };
    let name = &meta["data_type"];
    let name = name
        .as_str()
        .or(name["name"].as_str())
        .unwrap_or("without a name");
    let data_types = SIMULATOR_READS.data_types;
    if !data_types.iter().any(|(data_type, _)| *data_type == name) {
        return Some(other_data_type(name));
    }
    if !zarr3::is_fill_value(name, &meta["fill_value"]) {
        return Some(format!("its fill_value is no number of {name}"));
    }
    let grid = &meta["chunk_grid"];
    // (those of a grid of another kind are the simulator's to judge)
    let shape = match grid["name"].as_str() {
        Some("regular") => match chunk_shape(&grid["configuration"]) {
            Some(shape) => Some(shape),
            None => {
                return Some(format!(
                    "its chunks do not match its {} x {} pixels",
                    size[0], size[1]
                ));
            }
        },
        Some(_) => None,
        None => return Some("its chunk_grid has no name".into()),
    };
    refused_codecs(&meta["codecs"], shape)
}

/// The rows and columns of the chunks of a grid or a shard; none where it has not two of a size.
fn chunk_shape(configuration: &Value) -> Option<[u64; 2]> {
    let shape = configuration["chunk_shape"].as_array()?;
    let sizes = shape.iter().map(|n| n.as_u64().filter(|n| *n > 0));
    sizes.collect::<Option<Vec<u64>>>()?.try_into().ok()
}

/// Why the simulator does not read chunks written with `codecs`, of the shape `chunk` where that is
/// known.
fn refused_codecs(codecs: &Value, chunk: Option<[u64; 2]>) -> Option<String> {
    let Some(codecs) = codecs.as_array() else {
        return Some("it has no list of codecs".into());
    };
    let mut to_bytes = 0;
    for codec in codecs {
        // (a codec may be its name alone)
        let name = codec
            .as_str()
            .or(codec["name"].as_str())
            .unwrap_or("without a name");
        let known = SIMULATOR_READS
            .codecs
            .iter()
            .find(|(known, _)| *known == name);
        let Some((_, makes)) = known else {
            // (one that need not be understood is passed over)
            if codec["must_understand"] == false {
                continue;
            }
            return Some(format!(
                "it is written with the codec {name}, which the simulator does not read: write it \
                 with zstd"
            ));
        };
        to_bytes += usize::from(*makes == Makes::Bytes);
        if name == SHARDING {
            let shard = &codec["configuration"];
            let Some(inner) = chunk_shape(shard) else {
                return Some("the chunks in its shards are not of two sizes".into());
            };
            if chunk.is_some_and(|chunk| (0..2).any(|k| chunk[k] % inner[k] != 0)) {
                return Some("the chunks in its shards do not fill them".into());
            }
            let inside = refused_codecs(&shard["codecs"], Some(inner));
            let why = inside.or_else(|| refused_codecs(&shard["index_codecs"], None));
            if why.is_some() {
                return why;
            }
        }
    }
    (to_bytes != 1).then(|| "its codecs do not make bytes of it once".into())
}

/// Why the simulator refuses an array of the metadata `old` of Zarr v2; none where it reads it: its
/// reader takes both versions, though its contract names the third.
fn refused_v2(old: &Value) -> Option<String> {
    if let Err(why) = size_of(old) {
        return Some(why.to_string());
    }
    let name = old["dtype"].as_str().unwrap_or("without a name");
    let mut data_types = SIMULATOR_READS.data_types.iter();
    if !data_types.any(|(_, names)| names.contains(&name)) {
        return Some(other_data_type(name));
    }
    let is_read = |codec: &Value| {
        let id = codec["id"].as_str().unwrap_or("without a name");
        SIMULATOR_READS.codecs_v2.contains(&id)
    };
    let compressor = &old["compressor"];
    let mut filters = old["filters"].as_array().into_iter().flatten();
    if !(compressor.is_null() || is_read(compressor))
        || !filters.all(is_read)
        || old["order"] != "C"
    {
        return Some("it is Zarr v2, and a map is Zarr v3".into());
    }
    None
}

fn other_data_type(name: &str) -> String {
    let [(one, _), (other, _)] = SIMULATOR_READS.data_types;
    format!("its values are {name}, and a run takes maps of {one} or {other}")
}

/// The most bytes read of the metadata of a map, which are of one array: far more than any has.
pub const MAX_METADATA: u64 = 1 << 20;

/// The metadata of an array.
enum Metadata {
    /// Of Zarr v3: its `zarr.json`.
    V3(Value),
    /// Of Zarr v2: its `.zarray`.
    V2(Value),
}

/// The files of a map beside its metadata, `meta`, which are in its file `name` (`zarr.json`, or
/// `.zarray` of Zarr v2): each of its chunks, of which a host that lists no files may have any or
/// none. An error where they are more than `most`, or cannot be told: why, in words.
pub fn files_of(name: &str, meta: &[u8], most: usize) -> Result<Vec<String>, String> {
    let meta: Value = serde_json::from_slice(meta).map_err(|_| damaged(name))?;
    let (chunk, encoding, old) = match name {
        ".zarray" => (&meta["chunks"], &meta["dimension_separator"], true),
        _ => {
            let encoding = &meta["chunk_key_encoding"];
            let separator = &encoding["configuration"]["separator"];
            let old = encoding["name"].as_str() == Some("v2");
            let grid = &meta["chunk_grid"]["configuration"];
            (&grid["chunk_shape"], separator, old)
        }
    };
    let two = |of: &Value| {
        let [rows, cols] = of.as_array()?.as_slice() else {
            return None;
        };
        Some([rows.as_u64()?, cols.as_u64()?])
    };
    let (Some(size), Some(chunk)) = (two(&meta["shape"]), two(chunk)) else {
        return Err("it has not two dimensions".into());
    };
    if chunk.contains(&0) {
        return Err(damaged(name));
    }
    let [rows, cols] = [0, 1].map(|i| size[i].div_ceil(chunk[i]));
    if rows.checked_mul(cols).is_none_or(|all| all > most as u64) {
        return Err(format!(
            "it is of {rows} x {cols} files, more than the {most} there is room for"
        ));
    }
    let separator = match encoding.as_str() {
        Some("/") => "/",
        Some(".") => ".",
        _ if old => ".",
        _ => "/",
    };
    let start = if old {
        String::new()
    } else {
        format!("c{separator}")
    };
    let all = (0..rows).flat_map(|row| (0..cols).map(move |col| (row, col)));
    let named = all.map(|(row, col)| format!("{start}{row}{separator}{col}"));
    Ok(named.collect())
}

/// The metadata of the array at the root of `store`.
async fn metadata(store: &dyn Store) -> Result<Metadata, IoError> {
    let meta = zarr3::metadata_within(store, "", MAX_METADATA).await;
    let Some(meta) = meta.map_err(|why| unread("zarr.json", why))? else {
        let old = store.whole(".zarray", MAX_METADATA).await;
        let Some(old) = old.map_err(|why| unread(".zarray", why))? else {
            return Err(no_map(
                "it is no Zarr v3 array: there is no zarr.json in it",
            ));
        };
        let old = serde_json::from_slice(&old);
        return Ok(Metadata::V2(old.map_err(|_| no_map(damaged(".zarray")))?));
    };
    if meta["zarr_format"].as_u64() != Some(3) {
        return Err(no_map("it is not Zarr v3"));
    }
    if meta["node_type"] == "group" {
        return Err(no_map(
            "it is a group of Zarr arrays, and a map is one array",
        ));
    }
    Ok(Metadata::V3(meta))
}

/// What the metadata of a map say.
struct Head {
    array: Array,
    size: [u64; 2],
    data_type: String,
}

impl Head {
    /// What `meta`, a `zarr.json`, says of a map that Studio draws, or why it does not.
    fn new(meta: &Value) -> Result<Head, IoError> {
        let size = size_of(meta)?;
        let data_type = match &meta["data_type"] {
            Value::String(name) => name.clone(),
            // (a name of another form is of a type that is not read)
            other => {
                let name = other["name"].as_str().unwrap_or("without a name");
                return Err(no_map(format!("the data type {name} is not read")));
            }
        };
        let array = Array::from_metadata("", meta)?;
        if !array.has_fill_value(meta) {
            return Err(no_map(format!(
                "its fill_value is no number of {data_type}"
            )));
        }
        check_work(&array, size)?;
        Ok(Head {
            array,
            size,
            data_type,
        })
    }
}

/// Refuses a map of too large chunks, and one of which too much would be read for its range.
fn check_work(array: &Array, size: [u64; 2]) -> Result<(), IoError> {
    let shape = array.read_chunk_shape();
    let [high, wide] = [shape[0], shape[1]];
    // (such a chunk has a bounded size, and a map at most `u32::MAX` rows and columns, so neither
    // product is more than a number holds)
    let pixels = high * wide;
    if pixels > MAX_CHUNK_PIXELS {
        let side = MAX_CHUNK_PIXELS.isqrt();
        return Err(no_map(format!(
            "its chunks are of {high} x {wide} pixels, more than the {side} x {side} that Studio \
             reads at once"
        )));
    }
    let chunks = size[0].div_ceil(high) * size[1].div_ceil(wide);
    let all = chunks.checked_mul(pixels);
    if chunks > MAX_REGION_CHUNKS || all.is_none_or(|all| all > MAX_PIXELS_READ) {
        let [rows, cols] = size;
        return Err(no_map(format!(
            "it is {rows} x {cols} pixels in {chunks} chunks, more than Studio reads to draw it"
        )));
    }
    Ok(())
}

impl MapImage {
    /// Opens the map `spec` of a scene, the array at the root of `store`: its metadata, and none of
    /// its values. One of which more would be read than Studio does is refused. (Where it is, is the
    /// caller's to know: the path in `spec` is not followed.)
    pub async fn open(store: Arc<dyn Store>, spec: &MapSpec) -> Result<MapImage, IoError> {
        let um = spec.um_per_px;
        if !(um.is_finite() && um > 0.0) {
            return Err(no_map(format!(
                "um_per_px is {um}, and a pixel has a size above 0"
            )));
        }
        if !spec.origin_um.iter().all(|v| v.is_finite()) {
            return Err(no_map("origin_um is not two finite numbers"));
        }
        let Metadata::V3(meta) = metadata(store.as_ref()).await? else {
            return Err(no_map("it is Zarr v2, and Studio draws maps of Zarr v3"));
        };
        let Head {
            array,
            size,
            data_type,
        } = Head::new(&meta)?;
        let far = |k: usize| spec.origin_um[k] + size[1 - k] as f64 * um;
        if !(far(0).is_finite() && far(1).is_finite()) {
            return Err(no_map(format!(
                "um_per_px is {um}: the map would have no end"
            )));
        }
        let every = size[0].max(size[1]).div_ceil(u64::from(MAX_DRAWN));
        let single = data_type == "float32";
        Ok(MapImage {
            store,
            array,
            data_type,
            size,
            um_per_px: um,
            origin_um: spec.origin_um,
            no_value: spec
                .no_value
                .map(|v| if single { f64::from(v as f32) } else { v }),
            every,
            levels: levels(size, every, um, spec.origin_um),
            kept: Mutex::new(Kept::new(true)),
            reading: Gates::default(),
        })
    }

    /// Its rows and columns.
    pub fn size(&self) -> [u64; 2] {
        self.size
    }

    /// What its values are held as.
    pub fn data_type(&self) -> &str {
        &self.data_type
    }

    /// Of how many pixels along each side one is drawn.
    pub fn every(&self) -> u64 {
        self.every
    }

    /// The lower and the upper corner of its pixels, um: half a pixel beyond the centres of the
    /// outermost.
    pub fn bounds_um(&self) -> [[f64; 2]; 2] {
        let [rows, cols] = self.size;
        let half = 0.5 * self.um_per_px;
        let low = self.origin_um.map(|v| v - half);
        let high = [cols, rows].map(|n| n as f64 * self.um_per_px);
        [low, [low[0] + high[0], low[1] + high[1]]]
    }

    /// Where its tiles are.
    pub fn pyramid(&self) -> SlidePyramid {
        SlidePyramid {
            levels: self.levels.clone(),
        }
    }

    /// Whether what it reads for a tile is kept for the next (it is, at first): not for one that is
    /// not shown, and what was kept of it goes.
    pub fn keep(&self, on: bool) {
        let mut kept = self.kept();
        if kept.on != on {
            *kept = Kept::new(on);
            self.array.set_index_cache(zarr3::DEFAULT_INDEX_CACHE);
        }
    }

    /// The pixels it keeps in memory.
    pub fn pixels_kept(&self) -> usize {
        let kept = self.kept();
        kept.chunks.elements() + kept.overview.as_ref().map_or(0, |overview| overview.len())
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().expect("what is kept of the map")
    }

    /// The least and the greatest of its finite values; none where there is none.
    pub async fn range(&self) -> Result<Option<[f64; 2]>, IoError> {
        let survey = self.survey(&|| true).await?;
        Ok(survey.and_then(|survey| survey.range))
    }

    /// Reads all of it, a chunk at a time, as long as `go_on` says so, which is asked before each;
    /// none where it did not. Nothing of it is kept.
    pub async fn survey(
        &self,
        go_on: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Survey>, IoError> {
        let survey = self.look_through(go_on).await;
        // (where the chunks of a shard are: a tile reads it again)
        self.array.set_index_cache(zarr3::DEFAULT_INDEX_CACHE);
        survey
    }

    async fn look_through(
        &self,
        go_on: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Survey>, IoError> {
        let shape = self.array.read_chunk_shape();
        let [high, wide] = [shape[0], shape[1]];
        let [rows, cols] = self.size;
        let every = self.every;
        const NONE: [f64; 2] = [f64::INFINITY, f64::NEG_INFINITY];
        let [mut all, mut finite] = [NONE; 2];
        // (NaN, which is no value, is never the least or the greatest)
        let with = |ends: [f64; 2], v: f64| [ends[0].min(v), ends[1].max(v)];
        let mut take = |v: f64| {
            all = with(all, v);
            // (an infinite value has a colour, but no place on a scale)
            if v.is_finite() {
                finite = with(finite, v);
            }
        };
        let mut fingerprint = 0xcbf2_9ce4_8422_2325u64;
        for down in 0..rows.div_ceil(high) {
            for along in 0..cols.div_ceil(wide) {
                if !go_on() {
                    return Ok(None);
                }
                let chunk = self.read([down, along]).await?;
                let [top, left] = [down * high, along * wide];
                let [height, width] = [(rows - top).min(high), (cols - left).min(wide)];
                if chunk.is_none() {
                    take(self.fill());
                }
                for r in 0..height {
                    let row = chunk.as_ref().map(|chunk| {
                        let from = (r * wide) as usize;
                        &chunk[from..from + width as usize]
                    });
                    row.into_iter().flatten().for_each(|v| take(*v));
                    // (of what is drawn: another value elsewhere changes the range or nothing)
                    if (top + r) % every != 0 {
                        continue;
                    }
                    let first = left.next_multiple_of(every) - left;
                    for c in (first..width).step_by(every as usize) {
                        let v = row.map_or(self.fill(), |row| row[c as usize]);
                        fingerprint = (fingerprint ^ v.to_bits()).wrapping_mul(0x100_0000_01b3);
                        fingerprint = fingerprint.rotate_left(23);
                    }
                }
            }
        }
        let known = |ends: [f64; 2]| (ends[0] <= ends[1]).then_some(ends);
        Ok(Some(Survey {
            values: known(all),
            range: known(finite),
            fingerprint,
        }))
    }

    /// The values of the tile `key`, row by row; NaN where there is none.
    pub async fn values(&self, key: TileKey) -> Result<Vec<f64>, IoError> {
        let level = self.levels.get(usize::from(key.level));
        let level = level.filter(|level| {
            let tiles = level.tiles();
            key.tile[0] < tiles[0] && key.tile[1] < tiles[1]
        });
        let Some(level) = level else {
            return Err(no_map("it has no such tile"));
        };
        let size = level.tile_size(key.tile);
        let along = |k: usize| {
            let first = u64::from(key.tile[k]) * u64::from(level.tile[k]);
            first..first + u64::from(size[k])
        };
        let (rows, cols) = (along(0), along(1));
        let kept = self.overview_level();
        if let Some(finer) = usize::from(key.level).checked_sub(kept)
            && let Some(overview) = self.overview().await?
        {
            let wide = u64::from(self.levels[kept].size[1]);
            let at = |r: u64, c: u64| overview[(((r << finer) * wide) + (c << finer)) as usize];
            let rows = rows.flat_map(|r| cols.clone().map(move |c| (r, c)));
            return Ok(rows.map(|(r, c)| at(r, c)).collect());
        }
        self.sampled(self.every << key.level, rows, cols).await
    }

    /// The picture of the tile `key`: the `range` over the colours of `colormap`, and clear where
    /// there is no value.
    pub async fn tile(
        &self,
        key: TileKey,
        range: [f64; 2],
        colormap: Colormap,
    ) -> Result<Rgba8Tile, IoError> {
        let values = self.values(key).await?;
        let table = colormap.table();
        let [low, high] = range;
        // (halves, since the whole may be more than a number holds)
        let half = 0.5 * high - 0.5 * low;
        let colour = |v: f64| {
            let t = if half > 0.0 {
                (0.5 * v - 0.5 * low) / half
            } else {
                // (as a scale of the renderer has it: the one value in the middle)
                0.5
            };
            let [r, g, b] = table[(t.clamp(0.0, 1.0) * 255.0).round() as usize];
            [r, g, b, 255]
        };
        let pixels = values.iter();
        let pixels = pixels.flat_map(|v| if v.is_nan() { [0; 4] } else { colour(*v) });
        Ok(Rgba8Tile {
            size: self.levels[usize::from(key.level)].tile_size(key.tile),
            pixels: pixels.collect(),
        })
    }

    /// The values of the overview, read where they are not there; none where nothing is kept.
    async fn overview(&self) -> Result<Option<Arc<Vec<f64>>>, IoError> {
        // (one reads it for all that wait for it)
        let _gate = self.reading.enter(Vec::new()).await;
        {
            let kept = self.kept();
            if !kept.on || kept.overview.is_some() {
                return Ok(kept.overview.clone());
            }
        }
        let level = self.overview_level();
        let [rows, cols] = self.levels[level].size.map(|n| 0..u64::from(n));
        let read = Arc::new(self.sampled(self.every << level, rows, cols).await?);
        let mut kept = self.kept();
        if kept.on {
            kept.overview = Some(read.clone());
        }
        Ok(Some(read))
    }

    /// The level whose values are the overview.
    fn overview_level(&self) -> usize {
        let fits = |level: &SlideLevel| level.size.iter().all(|n| *n <= OVERVIEW);
        // (the last is of one tile)
        self.levels
            .iter()
            .position(fits)
            .unwrap_or(self.levels.len() - 1)
    }

    /// The value where no chunk is.
    fn fill(&self) -> f64 {
        self.valid(self.array.fill())
    }

    /// `v`, or NaN where it stands for no value.
    fn valid(&self, v: f64) -> f64 {
        if Some(v) == self.no_value {
            f64::NAN
        } else {
            v
        }
    }

    /// What the file of a chunk is called where it is said: `chunk c/0/0`.
    fn name_of(&self, at: [u64; 2]) -> String {
        format!("chunk {}", self.array.file_of(&at))
    }

    /// The values of a chunk; none for one that is not there.
    async fn read(&self, at: [u64; 2]) -> Result<Option<Vec<f64>>, DataError> {
        let chunk = self.array.read_chunk_f64(self.store.as_ref(), &at).await;
        let mut chunk = chunk.map_err(|why| unread(&self.name_of(at), why))?;
        for v in chunk.iter_mut().flatten() {
            *v = self.valid(*v);
        }
        Ok(chunk)
    }

    /// The same, kept for the next tile.
    async fn chunk(&self, at: [u64; 2]) -> Result<Option<Arc<Vec<f64>>>, DataError> {
        let known = || self.kept().chunks.get(&at);
        if let Some(chunk) = known() {
            return Ok(chunk);
        }
        let _gate = self.reading.enter(at.to_vec()).await;
        if let Some(chunk) = known() {
            return Ok(chunk);
        }
        let chunk = self.read(at).await?.map(Arc::new);
        let mut kept = self.kept();
        if kept.on {
            kept.chunks.insert(at.to_vec(), chunk.clone());
        }
        Ok(chunk)
    }

    /// Every `step`th pixel along both sides, those numbered `rows` and `cols`, row by row.
    async fn sampled(
        &self,
        step: u64,
        rows: Range<u64>,
        cols: Range<u64>,
    ) -> Result<Vec<f64>, IoError> {
        let shape = self.array.read_chunk_shape();
        let [high, wide] = [shape[0], shape[1]];
        // the number after the last in the chunk of number `k`
        let end =
            |k: u64, chunk: u64, end: u64| ((k * step / chunk + 1) * chunk).div_ceil(step).min(end);
        let width = (cols.end - cols.start) as usize;
        let mut out = vec![self.fill(); (rows.end - rows.start) as usize * width];
        let mut top = rows.start;
        while top < rows.end {
            let bottom = end(top, high, rows.end);
            let mut left = cols.start;
            while left < cols.end {
                let right = end(left, wide, cols.end);
                let at = [top * step / high, left * step / wide];
                if let Some(chunk) = self.chunk(at).await? {
                    for r in top..bottom {
                        let from = (r * step % high) * wide;
                        let to = (r - rows.start) as usize * width;
                        for c in left..right {
                            let i = (from + c * step % wide) as usize;
                            out[to + (c - cols.start) as usize] = chunk[i];
                        }
                    }
                }
                left = right;
            }
            top = bottom;
        }
        Ok(out)
    }
}

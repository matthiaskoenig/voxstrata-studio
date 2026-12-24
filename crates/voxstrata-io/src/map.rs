//! The maps of a scene (`maps` of voxstrata's `scene/1`): 2D Zarr v3 arrays of numbers, read tile
//! by tile as pictures for the renderer's slide layers ([`voxstrata_render::SlideLayer`]).
//!
//! A map lies as the simulator samples it (voxstrata's `docs/contracts.md` and its crate `maps`):
//! rows go along y and columns along x, and `origin_um` is the centre of pixel (0, 0), so that
//! pixel (r, c) is centred at `origin_um + [c, r] * um_per_px`. A pixel equal to `no_value`, in the
//! precision of the array, has no value, and neither has a NaN.
//!
//! Opening one reads its metadata alone. Of a map of more than [`MAX_DRAWN`] rows or columns every
//! nth pixel along both is drawn, at its own place, and its range is of those. A coarser level of
//! the picture is of every second, fourth and so on of these. What a survey of the range meets of
//! the coarse levels is kept (at most [`OVERVIEW`] pixels a side), since their tiles are of all the
//! chunks of the map.

use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};

use contracts::MapSpec;
use serde_json::Value;
use voxstrata_data::DataError;
use voxstrata_render::{Colormap, Rgba8Tile, SlideLevel, SlidePyramid, TileKey};

use crate::IoError;
use crate::zarr3::{self, Array, ByteRange, ChunkCache, Gates, MAX_REGION_CHUNKS, Store};

/// The most rows and columns drawn of a map.
pub const MAX_DRAWN: u32 = 4096;

/// The rows and columns of a tile.
pub const TILE: u32 = 512;

/// The most rows and columns of the picture that are kept once the range is read.
pub const OVERVIEW: u32 = 1024;

/// The most pixels of a chunk that is read, which takes a GiB as they are kept.
const MAX_CHUNK_PIXELS: u64 = 1 << 27;

/// The most pixels gone through for the range: those of all the chunks with a pixel that is drawn.
const MAX_PIXELS_READ: u64 = 1 << 34;

/// The pixels of the chunks kept for the next tiles: 64 MiB of them.
const KEPT_PIXELS: usize = 8 << 20;

/// What reading all that is drawn of a map tells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Survey {
    /// The least and the greatest value; none where no pixel has one.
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
    chunks: Mutex<ChunkCache<f64>>,
    reading: Gates<Vec<u64>>,
    /// The values of the finest level of at most [`OVERVIEW`] pixels a side, once they are read.
    overview: OnceLock<Vec<f64>>,
}

impl std::fmt::Debug for MapImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MapImage")
            .field("size", &self.size)
            .field("bounds_um", &self.bounds_um())
            .finish_non_exhaustive()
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

/// Whether the simulator reads a map of `data_type`: that takes `float32` and `float64`.
pub fn runs(data_type: &str) -> bool {
    matches!(data_type, "float32" | "float64")
}

/// That the array at the root of `store` is a map, by its metadata; what its values are held as.
pub async fn check(store: &dyn Store) -> Result<String, IoError> {
    Ok(Head::read(store).await?.data_type)
}

/// What the metadata of a map say.
struct Head {
    array: Array,
    size: [u64; 2],
    data_type: String,
}

impl Head {
    async fn read(store: &dyn Store) -> Result<Head, IoError> {
        let Some(meta) = zarr3::metadata_if_any(store, "").await? else {
            let old = store.get(".zarray", ByteRange::Suffix(1)).await?;
            return Err(no_map(match old {
                Some(_) => "it is Zarr v2, and a map is Zarr v3",
                None => "it is no Zarr v3 array: there is no zarr.json in it",
            }));
        };
        if meta["zarr_format"].as_u64() != Some(3) {
            return Err(no_map("it is not Zarr v3"));
        }
        if meta["node_type"] == "group" {
            return Err(no_map(
                "it is a group of Zarr arrays, and a map is one array",
            ));
        }
        let size = size_of(&meta)?;
        let data_type = match &meta["data_type"] {
            Value::String(name) => name.clone(),
            other => other["name"]
                .as_str()
                .unwrap_or("without a name")
                .to_owned(),
        };
        // (a name of another form is of a type that is not read)
        if !meta["data_type"].is_string() {
            return Err(no_map(format!("the data type {data_type} is not read")));
        }
        let array = Array::from_metadata("", &meta)?;
        if !array.has_fill_value(&meta) {
            return Err(no_map(format!(
                "its fill_value is no number of {data_type}"
            )));
        }
        Ok(Head {
            array,
            size,
            data_type,
        })
    }
}

impl MapImage {
    /// Opens the map `spec` of a scene, the array at the root of `store`: its metadata, and none of
    /// its values. (Where it is, is the caller's to know: the path in `spec` is not followed.)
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
        let head = Head::read(store.as_ref()).await?;
        let Head {
            array,
            size,
            data_type,
        } = head;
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
            chunks: Mutex::new(ChunkCache::new(KEPT_PIXELS)),
            reading: Gates::default(),
            overview: OnceLock::new(),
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

    /// Whether the simulator reads it: that takes `float32` and `float64`.
    pub fn runs(&self) -> bool {
        runs(&self.data_type)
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

    /// The least and the greatest of the values that are drawn; none where no pixel has one.
    pub async fn range(&self) -> Result<Option<[f64; 2]>, IoError> {
        let survey = self.survey(&|| true).await?;
        Ok(survey.and_then(|survey| survey.range))
    }

    /// Reads all that is drawn, a chunk at a time, as long as `go_on` says so, which is asked before
    /// each; none where it did not.
    pub async fn survey(
        &self,
        go_on: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Survey>, IoError> {
        self.check_work()?;
        let shape = self.array.read_chunk_shape();
        let [high, wide] = [shape[0], shape[1]];
        let kept = self.overview_level();
        let kept_step = self.every << kept;
        let kept_size = self.levels[kept].size.map(|n| n as usize);
        let mut overview = vec![f64::NAN; kept_size[0] * kept_size[1]];
        let mut ends = [f64::INFINITY, f64::NEG_INFINITY];
        let mut fingerprint = 0xcbf2_9ce4_8422_2325u64;
        for rows in self.runs_along(0) {
            for cols in self.runs_along(1) {
                if !go_on() {
                    return Ok(None);
                }
                let at = [rows.start / high, cols.start / wide];
                let chunk = self.read(at).await?;
                for r in rows.clone().step_by(self.every as usize) {
                    for c in cols.clone().step_by(self.every as usize) {
                        let i = (r % high) * wide + c % wide;
                        let v = chunk
                            .as_ref()
                            .map_or(self.fill(), |chunk| chunk[i as usize]);
                        fingerprint = (fingerprint ^ v.to_bits()).wrapping_mul(0x100_0000_01b3);
                        fingerprint = fingerprint.rotate_left(23);
                        // (an infinite value has a colour, but no place on a scale)
                        if v.is_finite() {
                            ends = [ends[0].min(v), ends[1].max(v)];
                        }
                        if r % kept_step == 0 && c % kept_step == 0 {
                            let [r, c] = [r, c].map(|k| (k / kept_step) as usize);
                            overview[r * kept_size[1] + c] = v;
                        }
                    }
                }
            }
        }
        // (one that was read before is as good)
        let _ = self.overview.set(overview);
        Ok(Some(Survey {
            range: (ends[0] <= ends[1]).then_some(ends),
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
        if let Some(overview) = self.overview.get()
            && let Some(finer) = usize::from(key.level).checked_sub(kept)
        {
            let wide = u64::from(self.levels[kept].size[1]);
            let at = |r: u64, c: u64| overview[(((r << finer) * wide) + (c << finer)) as usize];
            let rows = rows.flat_map(|r| cols.clone().map(move |c| (r, c)));
            return Ok(rows.map(|(r, c)| at(r, c)).collect());
        }
        self.check_work()?;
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

    /// The level whose values a survey keeps.
    fn overview_level(&self) -> usize {
        let fits = |level: &SlideLevel| level.size.iter().all(|n| *n <= OVERVIEW);
        // (the last is of one tile)
        self.levels
            .iter()
            .position(fits)
            .unwrap_or(self.levels.len() - 1)
    }

    /// The pixels along `axis` in each chunk that has one which is drawn, from the first of these.
    fn runs_along(&self, axis: usize) -> impl Iterator<Item = Range<u64>> + use<> {
        let (size, every) = (self.size[axis], self.every);
        let chunk = self.array.read_chunk_shape()[axis];
        let first = move |from: u64| Some(from.next_multiple_of(every)).filter(|at| *at < size);
        let starts = std::iter::successors(Some(0), move |at| first((at / chunk + 1) * chunk));
        starts.map(move |at| at..((at / chunk + 1) * chunk).min(size))
    }

    /// Refuses a map of which too much would be read for what is drawn.
    fn check_work(&self) -> Result<(), IoError> {
        let shape = self.array.read_chunk_shape();
        // (each has a pixel that is drawn, or more chunks than pixels drawn are passed over)
        let along = |k: usize| self.size[k].div_ceil(shape[k].max(self.every));
        let chunks = along(0) * along(1);
        let pixels = shape[0] * shape[1];
        let [rows, cols] = self.size;
        if pixels > MAX_CHUNK_PIXELS {
            let [high, wide] = [shape[0], shape[1]];
            return Err(no_map(format!(
                "its chunks are of {high} x {wide} pixels, more than Studio reads at once"
            )));
        }
        let all = chunks.checked_mul(pixels);
        if chunks > MAX_REGION_CHUNKS || all.is_none_or(|all| all > MAX_PIXELS_READ) {
            return Err(no_map(format!(
                "it is {rows} x {cols} pixels in {chunks} chunks, more than Studio reads to draw it"
            )));
        }
        Ok(())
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

    /// The values of a chunk; none for one that is not there.
    async fn read(&self, at: [u64; 2]) -> Result<Option<Vec<f64>>, DataError> {
        let mut chunk = self.array.read_chunk_f64(self.store.as_ref(), &at).await?;
        for v in chunk.iter_mut().flatten() {
            *v = self.valid(*v);
        }
        Ok(chunk)
    }

    /// The same, kept for the next tile.
    async fn chunk(&self, at: [u64; 2]) -> Result<Option<Arc<Vec<f64>>>, DataError> {
        let kept = || self.chunks.lock().expect("the chunks kept").get(&at);
        if let Some(chunk) = kept() {
            return Ok(chunk);
        }
        let _gate = self.reading.enter(at.to_vec()).await;
        if let Some(chunk) = kept() {
            return Ok(chunk);
        }
        let chunk = self.read(at).await?.map(Arc::new);
        let mut chunks = self.chunks.lock().expect("the chunks kept");
        chunks.insert(at.to_vec(), chunk.clone());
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

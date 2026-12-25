//! Slides: OME-Zarr images of a stained section, read tile by tile as RGBA for the renderer's
//! slide layers ([`voxstrata_render::SlideLayer`]).
//!
//! Read are OME-Zarr 0.4 on Zarr v2 (bioformats2raw's layout, its series 0, or an image at the
//! root) and 0.5 on Zarr v3, of axes y and x and at most one channel axis (one grey channel
//! shown in its OMERO window, or three of colour); any other axis must be of one plane. Level
//! k's pixels are placed by the slide frame of voxstrata's contracts (`docs/contracts.md`): x
//! along the columns, y along the rows, pixel (0, 0) of level 0 centred at the origin, level k's
//! pixel j centred at `(j 2^k + (2^k - 1) / 2) um_per_px` (by the ratio of its pixel size to
//! level 0's), unless the multiscale gives translations, which then place each level relative
//! to level 0's.
//!
//! A slide is shown under a store only in the store's slide frame ([`accept`]): the slide it
//! was made from (by its multiscale's name or its store's) at its pixel size, or a stain of
//! another section registered onto that frame (the root attribute `voxstrata.registered_to`),
//! said as such with the error its non-rigid step left.

use std::sync::Arc;

use serde_json::Value;
use voxstrata_render::{Rgba8Tile, SlideLevel, SlidePyramid};

use crate::IoError;
use crate::zarr2::{self, Array2};
use crate::zarr3::{self, BoxFuture, Store};

/// The slide frame of a store: the slide it was made from and its pixel size
/// ([`contracts::Slide`]).
pub type SlideRef = contracts::Slide;

/// The relative difference of pixel sizes taken as equal.
pub use voxstrata_render::slide::PIXEL_SIZE_TOLERANCE;

/// A slide resampled onto another slide's frame (the root attribute `voxstrata`).
#[derive(Debug, Clone, PartialEq)]
pub struct Registered {
    /// The name of the slide whose frame its pixels lie on.
    pub to: String,
    /// The median error the non-rigid step left, um; `None` where it was not measured.
    pub median_um: Option<f64>,
    /// Its 95th percentile, um; `None` where it was not measured.
    pub p95_um: Option<f64>,
}

/// One level's array.
#[derive(Debug)]
enum LevelArray {
    V2(Array2),
    V3(Box<zarr3::Array>),
}

impl LevelArray {
    fn shape(&self) -> &[u64] {
        match self {
            LevelArray::V2(a) => a.shape(),
            LevelArray::V3(a) => a.shape(),
        }
    }

    fn chunk(&self) -> &[u64] {
        match self {
            LevelArray::V2(a) => a.chunk_shape(),
            LevelArray::V3(a) => a.read_chunk_shape(),
        }
    }

    fn unsigned_max(&self) -> Option<f32> {
        match self {
            LevelArray::V2(a) => a.unsigned_max(),
            LevelArray::V3(a) => a.unsigned_max(),
        }
    }

    async fn read(&self, store: &dyn Store, lo: &[u64], hi: &[u64]) -> Result<Vec<f32>, IoError> {
        Ok(match self {
            LevelArray::V2(a) => a.read_region(store, lo, hi).await?,
            LevelArray::V3(a) => a.read_region(store, lo, hi).await?,
        })
    }
}

/// How a slide's values become colours.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Colour {
    /// Three channels of colour, scaled from `[0, full]`.
    Rgb { full: f32 },
    /// One grey channel, its window `[start, end]` from black to white.
    Grey { window: [f32; 2] },
}

/// The 8-bit channel of `value` in the window `[start, end]` (black to white).
pub fn windowed(value: f32, window: [f32; 2]) -> u8 {
    let [start, end] = window;
    let t = if end > start {
        (value - start) / (end - start)
    } else {
        f32::from(u8::from(value >= start))
    };
    (t.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// An OME-Zarr slide opened: its name, pixel size and levels, read tile by tile.
pub struct Slide {
    /// Its name: that of its store (the last part of its address without `.ome.zarr` or
    /// `.zarr`) where known, else its multiscale's.
    pub name: String,
    /// The size of a pixel of level 0, um.
    pub um_per_px: f64,
    /// Its levels' sizes in pixels, `[rows, cols]`, level 0 (the finest) first.
    pub levels: Vec<[u32; 2]>,
    /// The slide frame its pixels were resampled onto, where they were.
    pub registered: Option<Registered>,
    /// The name of its multiscale (its quotes taken off).
    title: String,
    store: Arc<dyn Store>,
    arrays: Vec<LevelArray>,
    placed: Vec<SlideLevel>,
    /// The axes: y's, x's and the channels' (if any) indices of the arrays' dimensions.
    axes: [usize; 2],
    channel: Option<usize>,
    colour: Colour,
}

impl std::fmt::Debug for Slide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Slide")
            .field("name", &self.name)
            .field("um_per_px", &self.um_per_px)
            .field("levels", &self.levels)
            .field("registered", &self.registered)
            .finish_non_exhaustive()
    }
}

/// A refusal of a store as a slide: `why`, then what is read.
fn not_a_slide(why: impl std::fmt::Display) -> IoError {
    IoError::Contract(format!(
        "The store is not a slide Studio shows: {why}. Studio shows slides of OME-Zarr 0.4 \
         (Zarr v2) and 0.5 (Zarr v3): images of axes y and x with one grey or three colour \
         channels."
    ))
}

/// The last part of `address` without `.ome.zarr` or `.zarr`: a slide store's name. Of a URL
/// the last part of its path (its query and fragment left out), unescaped; of a directory its
/// name as it is.
pub fn store_name_of(address: &str) -> String {
    // a URL's path ends at its query or fragment and is escaped; a directory's is as it is
    let url = address.contains("://");
    let path = if url {
        address.split(['?', '#']).next().unwrap_or_default()
    } else {
        address
    };
    let part = path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let part = part
        .strip_suffix(".ome.zarr")
        .or_else(|| part.strip_suffix(".zarr"))
        .unwrap_or(part);
    if url {
        percent_decoded(part)
    } else {
        part.to_owned()
    }
}

/// `text` with its `%XX` escapes decoded (as UTF-8; left as they are where they are not).
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(v) = text
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// The micrometres of a unit of an axis (`None`: micrometres).
fn unit_um(unit: Option<&str>) -> Option<f64> {
    Some(match unit.unwrap_or("micrometer") {
        "micrometer" | "micron" | "um" | "µm" => 1.0,
        "nanometer" | "nm" => 1e-3,
        "millimeter" | "mm" => 1e3,
        "centimeter" | "cm" => 1e4,
        "meter" | "m" => 1e6,
        _ => return None,
    })
}

/// A scale and a translation (each of a value per axis), where given.
type Transforms = (Option<Vec<f64>>, Option<Vec<f64>>);

/// The scale and translation of a list of coordinate transformations (`ndim` values each).
fn transforms(list: &Value, ndim: usize, what: &str) -> Result<Transforms, IoError> {
    let mut scale = None;
    let mut translation = None;
    let Some(list) = list.as_array() else {
        return Ok((None, None));
    };
    for t in list {
        let kind = t["type"].as_str().unwrap_or_default();
        let values = |key: &str| -> Result<Vec<f64>, IoError> {
            t[key]
                .as_array()
                .and_then(|a| a.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>())
                .filter(|v| v.len() == ndim && v.iter().all(|x| x.is_finite()))
                .ok_or_else(|| not_a_slide(format!("the {kind} of {what} is not {ndim} numbers")))
        };
        match kind {
            "scale" => scale = Some(values("scale")?),
            "translation" => translation = Some(values("translation")?),
            "identity" => {}
            other => {
                return Err(not_a_slide(format!(
                    "{what} has a coordinate transformation of type {other} (scale and \
                     translation are applied)"
                )));
            }
        }
    }
    Ok((scale, translation))
}

/// Where a slide's image is: the path of its multiscale's group and that group's attributes
/// (OME's: the `ome` attribute of 0.5's, the attributes themselves of 0.4's), and the store's
/// root attributes; whether it is Zarr v3.
struct Found {
    base: String,
    ome: Value,
    root: Value,
    v3: bool,
}

async fn find(store: &dyn Store) -> Result<Found, IoError> {
    if let Some(root) = zarr3::metadata_if_any(store, "").await? {
        let attributes = root["attributes"].clone();
        let ome = &attributes["ome"];
        if ome.get("multiscales").is_some() {
            return Ok(Found {
                base: String::new(),
                ome: ome.clone(),
                root: attributes,
                v3: true,
            });
        }
        if ome.get("bioformats2raw.layout").is_some()
            && let Some(series) = zarr3::metadata_if_any(store, "0").await?
        {
            return Ok(Found {
                base: "0".to_owned(),
                ome: series["attributes"]["ome"].clone(),
                root: attributes,
                v3: true,
            });
        }
        return Err(not_a_slide(
            "there is no OME-Zarr image there (its root has no multiscales)",
        ));
    }
    if let Some(root) = zarr2::attributes(store, "").await? {
        if root.get("multiscales").is_some() {
            return Ok(Found {
                base: String::new(),
                ome: root.clone(),
                root,
                v3: false,
            });
        }
        if root.get("bioformats2raw.layout").is_some()
            && let Some(series) = zarr2::attributes(store, "0").await?
        {
            return Ok(Found {
                base: "0".to_owned(),
                ome: series,
                root,
                v3: false,
            });
        }
    }
    Err(not_a_slide(
        "there is no OME-Zarr image there (no zarr.json, or .zattrs with multiscales, at its root)",
    ))
}

/// The frame a store's root attributes say its pixels were resampled onto.
fn registration(root: &Value) -> Option<Registered> {
    let own = root.get("voxstrata")?;
    let to = own["registered_to"].as_str()?.trim();
    if to.is_empty() {
        return None;
    }
    let um = |key: &str| own[key].as_f64().filter(|v| v.is_finite() && *v >= 0.0);
    Some(Registered {
        to: to.to_owned(),
        median_um: um("nonrigid_median_um"),
        p95_um: um("nonrigid_p95_um"),
    })
}

impl Slide {
    /// Open the OME-Zarr slide of `store`; its name is its store's where the store is a
    /// directory, else its multiscale's until [`Slide::named`].
    pub async fn open(store: Arc<dyn Store>) -> Result<Slide, IoError> {
        let found = find(store.as_ref()).await?;
        let multiscale = found.ome["multiscales"]
            .get(0)
            .ok_or_else(|| not_a_slide("its multiscales are empty"))?;
        let axes: Vec<&Value> = multiscale["axes"]
            .as_array()
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        if axes.is_empty() {
            return Err(not_a_slide("its multiscale names no axes"));
        }
        let names: Vec<&str> = axes
            .iter()
            .map(|a| {
                a.as_str()
                    .unwrap_or_else(|| a["name"].as_str().unwrap_or_default())
            })
            .collect();
        let index = |name: &str| names.iter().position(|n| *n == name);
        let (Some(y), Some(x)) = (index("y"), index("x")) else {
            return Err(not_a_slide(format!(
                "its axes are {} (y and x are wanted)",
                names.join(", ")
            )));
        };
        let channel = axes
            .iter()
            .position(|a| a["type"].as_str() == Some("channel"))
            .or_else(|| index("c"));
        let unit = |i: usize| {
            let u = axes[i]["unit"].as_str();
            unit_um(u).ok_or_else(|| {
                not_a_slide(format!(
                    "its axis {} is in {}",
                    names[i],
                    u.unwrap_or_default()
                ))
            })
        };
        let unit = [unit(x)?, unit(y)?];
        let ndim = names.len();
        let (global, _) = transforms(
            &multiscale["coordinateTransformations"],
            ndim,
            "the multiscale",
        )?;
        let datasets = multiscale["datasets"]
            .as_array()
            .filter(|d| !d.is_empty())
            .ok_or_else(|| not_a_slide("its multiscale has no datasets"))?;
        // per level: its array's path, pixel size [x, y] and translation [x, y] (um)
        let mut levels = Vec::new();
        for (k, d) in datasets.iter().enumerate() {
            let what = format!("level {k}");
            let (scale, translation) = transforms(&d["coordinateTransformations"], ndim, &what)?;
            let scale = scale.ok_or_else(|| not_a_slide(format!("{what} has no scale")))?;
            let g = |i: usize| global.as_ref().map_or(1.0, |s| s[i]);
            let size = [scale[x] * g(x) * unit[0], scale[y] * g(y) * unit[1]];
            let moved = translation.map(|t| [t[x] * g(x) * unit[0], t[y] * g(y) * unit[1]]);
            let path = d["path"]
                .as_str()
                .map_or_else(|| k.to_string(), str::to_owned);
            let path = if found.base.is_empty() {
                path
            } else {
                format!("{}/{path}", found.base)
            };
            levels.push((path, size, moved));
        }
        let um_per_px = levels[0].1[0];
        if !(um_per_px > 0.0 && um_per_px.is_finite()) {
            return Err(not_a_slide(format!("its pixel size is {um_per_px} um")));
        }
        for (k, (_, [sx, sy], _)) in levels.iter().enumerate() {
            if (sx - sy).abs() > PIXEL_SIZE_TOLERANCE * sx.abs() || *sx <= 0.0 {
                return Err(not_a_slide(format!(
                    "the pixels of its level {k} are not square ({sx} um by {sy} um)"
                )));
            }
        }
        let mut arrays = Vec::new();
        for (path, _, _) in &levels {
            let array = if found.v3 {
                let a = zarr3::Array::open(store.as_ref(), path).await?;
                // a tile is read once, and kept by the renderer
                a.set_chunk_cache(0);
                LevelArray::V3(Box::new(a))
            } else {
                LevelArray::V2(Array2::open(store.as_ref(), path).await?)
            };
            if array.shape().len() != ndim {
                return Err(not_a_slide(format!(
                    "the array {path} has {} dimensions, its axes {ndim}",
                    array.shape().len()
                )));
            }
            arrays.push(array);
        }
        let shape = arrays[0].shape();
        for (i, name) in names.iter().enumerate() {
            if i != x && i != y && Some(i) != channel && shape[i] != 1 {
                return Err(not_a_slide(format!(
                    "it has {} planes along {name} (one is shown)",
                    shape[i]
                )));
            }
        }
        let channels = channel.map_or(1, |c| shape[c]);
        // every level has the first one's channels and its one plane: a tile of any level is
        // read as one of the first
        for (k, array) in arrays.iter().enumerate().skip(1) {
            let level = array.shape();
            for (i, name) in names.iter().enumerate() {
                if i == x || i == y || level[i] == shape[i] {
                    continue;
                }
                let plural = |n: u64| if n == 1 { "" } else { "s" };
                return Err(not_a_slide(if Some(i) == channel {
                    format!(
                        "its level {k} has {} channel{}, its first level {}",
                        level[i],
                        plural(level[i]),
                        shape[i]
                    )
                } else {
                    format!(
                        "its level {k} has {} plane{} along {name}, its first level {}",
                        level[i],
                        plural(level[i]),
                        shape[i]
                    )
                }));
            }
        }
        if arrays.len() > usize::from(u8::MAX) {
            return Err(not_a_slide(format!("it has {} levels", arrays.len())));
        }
        let full = arrays[0].unsigned_max().unwrap_or(1.0);
        let colour = match channels {
            3 => Colour::Rgb { full },
            1 => {
                let window = &found.ome["omero"]["channels"][0]["window"];
                let start = window["start"].as_f64().map(|v| v as f32);
                let end = window["end"].as_f64().map(|v| v as f32);
                Colour::Grey {
                    window: [start.unwrap_or(0.0), end.unwrap_or(full)],
                }
            }
            n => return Err(not_a_slide(format!("it has {n} channels"))),
        };
        let translated = levels.iter().any(|l| l.2.is_some());
        let t0 = levels[0].2.unwrap_or([0.0, 0.0]);
        let mut placed = Vec::new();
        for (k, ((_, size, moved), array)) in levels.iter().zip(&arrays).enumerate() {
            let shape = array.shape();
            let chunk = array.chunk();
            let (rows, cols) = (shape[y], shape[x]);
            if rows == 0 || cols == 0 || rows > u64::from(u32::MAX) || cols > u64::from(u32::MAX) {
                return Err(not_a_slide(format!(
                    "its level {k} is {rows} by {cols} pixels"
                )));
            }
            let origin = if translated {
                let t = moved.unwrap_or([0.0, 0.0]);
                [t[0] - t0[0], t[1] - t0[1]]
            } else {
                [(size[0] - um_per_px) / 2.0, (size[1] - um_per_px) / 2.0]
            };
            placed.push(SlideLevel {
                size: [rows as u32, cols as u32],
                tile: [chunk[y].min(rows) as u32, chunk[x].min(cols) as u32],
                um_per_px: size[0],
                origin_um: origin,
            });
        }
        let title = multiscale["name"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .trim_matches(['\'', '"'])
            .trim()
            .to_owned();
        let store_name = store
            .local_dir()
            .map(|d| store_name_of(&d.to_string_lossy()))
            .filter(|n| !n.is_empty());
        let name = store_name.unwrap_or_else(|| title.clone());
        Ok(Slide {
            name,
            um_per_px,
            levels: placed.iter().map(|l| l.size).collect(),
            registered: registration(&found.root),
            title,
            store,
            arrays,
            placed,
            axes: [y, x],
            channel,
            colour,
        })
    }

    /// The slide named `name` (its store's, from its address: [`store_name_of`]).
    pub fn named(mut self, name: &str) -> Slide {
        if !name.is_empty() {
            self.name = name.to_owned();
        }
        self
    }

    /// The name of its multiscale (bioformats2raw's is the scene's).
    pub fn multiscale_name(&self) -> &str {
        &self.title
    }

    /// The pixels of a tile of level `level`, `[rows, cols]` (those of the last row and column
    /// may be fewer).
    pub fn tile_shape(&self, level: u8) -> [u32; 2] {
        self.placed
            .get(usize::from(level))
            .map_or([0, 0], |l| l.tile)
    }

    /// Its levels placed in the slide frame, for the renderer.
    pub fn pyramid(&self) -> SlidePyramid {
        SlidePyramid {
            levels: self.placed.clone(),
        }
    }

    /// Tile `[row, col]` of level `level` as RGBA (opaque, its colours as stored).
    pub fn tile(&self, level: u8, tile: [u32; 2]) -> BoxFuture<'_, Result<Rgba8Tile, IoError>> {
        Box::pin(async move {
            let (Some(placed), Some(array)) = (
                self.placed.get(usize::from(level)),
                self.arrays.get(usize::from(level)),
            ) else {
                return Err(IoError::Contract(format!(
                    "The slide {} has no level {level}.",
                    self.name
                )));
            };
            let [tiles_r, tiles_c] = placed.tiles();
            if tile[0] >= tiles_r || tile[1] >= tiles_c {
                return Err(IoError::Contract(format!(
                    "The slide {} has no tile {} {} at level {level}.",
                    self.name, tile[0], tile[1]
                )));
            }
            let [rows, cols] = placed.tile_size(tile);
            let [y, x] = self.axes;
            let shape = array.shape();
            let mut lo = vec![0u64; shape.len()];
            let mut hi = vec![1u64; shape.len()];
            lo[y] = u64::from(tile[0] * placed.tile[0]);
            hi[y] = lo[y] + u64::from(rows);
            lo[x] = u64::from(tile[1] * placed.tile[1]);
            hi[x] = lo[x] + u64::from(cols);
            if let Some(c) = self.channel {
                hi[c] = shape[c];
            }
            let values = array.read(self.store.as_ref(), &lo, &hi).await?;
            // the strides of the region read, C order
            let extent: Vec<usize> = lo.iter().zip(&hi).map(|(a, b)| (b - a) as usize).collect();
            let mut strides = vec![1usize; extent.len()];
            for a in (0..extent.len().saturating_sub(1)).rev() {
                strides[a] = strides[a + 1] * extent[a + 1];
            }
            let at = |i: usize, j: usize, c: usize| {
                let mut k = i * strides[y] + j * strides[x];
                if let Some(ch) = self.channel {
                    k += c * strides[ch];
                }
                values[k]
            };
            let mut pixels = Vec::with_capacity(rows as usize * cols as usize * 4);
            for i in 0..rows as usize {
                for j in 0..cols as usize {
                    match self.colour {
                        Colour::Rgb { full } => {
                            for c in 0..3 {
                                pixels.push(windowed(at(i, j, c), [0.0, full]));
                            }
                        }
                        Colour::Grey { window } => {
                            let g = windowed(at(i, j, 0), window);
                            pixels.extend_from_slice(&[g, g, g]);
                        }
                    }
                    pixels.push(255);
                }
            }
            Ok(Rgba8Tile {
                size: [rows, cols],
                pixels,
            })
        })
    }

    /// Whether `name` is this slide's: its name or its multiscale's.
    fn is_named(&self, name: &str) -> bool {
        let name = name.trim();
        !name.is_empty() && (self.name == name || self.title == name)
    }
}

/// How a slide accepted under a store lies in the store's slide frame.
#[derive(Clone, Debug, PartialEq)]
pub enum Fit {
    /// It is the frame's slide.
    Own,
    /// It is a stain registered onto the frame's slide (its pixels warped onto it).
    Registered(Registered),
}

/// Why a slide is not shown under a store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The store is in no slide's frame.
    NoFrame,
    /// The store is in the frame of another slide (at the slide's pixel size or not).
    OtherSlide,
    /// The store is in the frame of this slide, at another pixel size (another copy of it).
    OtherSize,
}

/// Whether `slide` is shown under a store whose slide frame is `frame` (`None`: a store of no
/// slide's frame): shown when it is the frame's slide (by its name or its multiscale's) at the
/// frame's pixel size, or registered onto that slide's frame at that size; else why not.
pub fn accept(frame: Option<&SlideRef>, slide: &Slide) -> Result<Fit, Refusal> {
    let Some(frame) = frame else {
        return Err(Refusal::NoFrame);
    };
    let same_size = same_size(slide.um_per_px, frame.um_per_px);
    let named = slide.is_named(&frame.name);
    if named {
        return if same_size {
            Ok(Fit::Own)
        } else {
            Err(Refusal::OtherSize)
        };
    }
    match &slide.registered {
        Some(r) if same_size && r.to == frame.name.trim() => Ok(Fit::Registered(r.clone())),
        _ => Err(Refusal::OtherSlide),
    }
}

/// Whether the pixel sizes `a` and `b` (um) are the same, within [`PIXEL_SIZE_TOLERANCE`].
pub fn same_size(a: f64, b: f64) -> bool {
    (a - b).abs() <= PIXEL_SIZE_TOLERANCE * b.abs()
}

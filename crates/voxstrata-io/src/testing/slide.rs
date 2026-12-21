//! Small OME-Zarr slides for tests, as bioformats2raw writes them on Zarr v2 (OME-Zarr 0.4, its
//! series 0 of axes t, c, z, y, x, blosc) and as OME-Zarr 0.5 on Zarr v3 (sharded, zstd), with
//! the pixels each tile should read as ([`SlideBuilder::pixel`]).

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use zarrs::array::{Array, ArraySubset};
use zarrs::filesystem::FilesystemStore;

use crate::slide::windowed;
use crate::zarr2::blosc;

/// The pixel size of the slides of the slide fields (`mouse_apap_<dose>_m1_he`), um.
pub const SLIDE_UM_PER_PX: f64 = 0.2210677572676025;

/// The store format of a slide written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideFormat {
    /// OME-Zarr 0.4 on Zarr v2, bioformats2raw's layout: series 0 of axes t, c, z, y, x.
    V2,
    /// OME-Zarr 0.5 on Zarr v3, axes c, y, x, sharded, zstd.
    V3,
    /// OME-Zarr 0.5 on Zarr v3, axes y, x, c (the channels interleaved), sharded, zstd.
    V3Interleaved,
}

/// The compressor of the chunks of a slide on Zarr v2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideCodec {
    /// Blosc of lz4, bytes shuffled (bioformats2raw's).
    BloscLz4,
    /// Blosc of zstd, bytes shuffled.
    BloscZstd,
    /// Blosc of zlib, bytes shuffled.
    BloscZlib,
    /// zlib.
    Zlib,
    /// gzip.
    Gzip,
    /// zstd.
    Zstd,
    /// None.
    Raw,
}

/// A slide to write: its multiscale's name, size, tiles, levels, pixel size, format, codec,
/// channels and colours, translations and registration.
#[derive(Debug, Clone)]
pub struct SlideBuilder {
    name: String,
    size: [u32; 2],
    tile: u32,
    levels: u32,
    um_per_px: f64,
    format: SlideFormat,
    codec: SlideCodec,
    channels: u32,
    grey: Option<[f32; 2]>,
    translations: Option<fn(u32) -> [f64; 2]>,
    registered: Option<Value>,
    /// Red squares of 8 pixels of level 0 at these `[row, col]` on a light grey, only the
    /// chunks with one written.
    marks: Option<Vec<[u32; 2]>>,
}

/// A mark's colour and the background's ([`SlideBuilder::marked`]).
const MARK: [u8; 3] = [220, 20, 40];
const PAPER: u8 = 236;

impl SlideBuilder {
    /// `small`: 600 by 1000 pixels at [`SLIDE_UM_PER_PX`], three levels in tiles of 256 (the
    /// last row and column of tiles smaller), RGB, on Zarr v2 with blosc's lz4.
    pub fn small() -> SlideBuilder {
        SlideBuilder {
            name: "small".to_owned(),
            size: [600, 1000],
            tile: 256,
            levels: 3,
            um_per_px: SLIDE_UM_PER_PX,
            format: SlideFormat::V2,
            codec: SlideCodec::BloscLz4,
            channels: 3,
            grey: None,
            translations: None,
            registered: None,
            marks: None,
        }
    }

    /// The fixture `name`: `small-v2.zarr` and `small-v3.zarr` ([`SlideBuilder::small`] on
    /// Zarr v2 and v3); `tissue.zarr` (400 by 640 pixels of 0.5 um in tiles of 128, three
    /// levels), `another.zarr` (another slide of its pixel size) and `sibling.zarr` (a stain
    /// registered onto `tissue`, its non-rigid error 23.3 um median, 50.4 um at the 95th
    /// percentile); `marked.zarr` ([`SlideBuilder::marked`]).
    ///
    /// # Panics
    /// For another name.
    pub fn fixture(name: &str) -> SlideBuilder {
        let tissue = |name: &str| SlideBuilder {
            name: name.to_owned(),
            size: [400, 640],
            tile: 128,
            um_per_px: 0.5,
            ..SlideBuilder::small()
        };
        match name {
            "small-v2.zarr" => SlideBuilder::small(),
            "small-v3.zarr" => SlideBuilder::small().format(SlideFormat::V3),
            "tissue.zarr" => tissue("tissue"),
            "another.zarr" => tissue("another"),
            "sibling.zarr" => {
                let mut b = tissue("sibling").format(SlideFormat::V3);
                b.registered = Some(json!({
                    "registered_to": "tissue",
                    "nonrigid_median_um": 23.3,
                    "nonrigid_p95_um": 50.4,
                    "method": "rigid then non-rigid"
                }));
                b
            }
            "marked.zarr" => SlideBuilder::marked(),
            "marked-v3.zarr" => SlideBuilder::marked().format(SlideFormat::V3),
            other => panic!("no slide fixture {other}"),
        }
    }

    /// `marked`: a slide of the size of the slide fields' (26040 by 41945 pixels at
    /// [`SLIDE_UM_PER_PX`], nine levels in tiles of 1024), light grey with red squares of 8
    /// pixels of level 0 at its four corners (512 in), its middle, and under the middle of the
    /// field of the slide fields' geometry (row 11648, col 28905: (6390, 2575) um), only the
    /// chunks with one written: where it lies under a scene of the slide fields shows by the
    /// marks.
    pub fn marked() -> SlideBuilder {
        SlideBuilder {
            name: "marked".to_owned(),
            size: [26040, 41945],
            tile: 1024,
            levels: 9,
            marks: Some(vec![
                [512, 512],
                [512, 41416],
                [25496, 512],
                [25496, 41416],
                [13016, 20968],
                [11648, 28905],
            ]),
            ..SlideBuilder::small()
        }
    }

    /// Named `name` (its multiscale's name).
    pub fn named(mut self, name: &str) -> SlideBuilder {
        self.name = name.to_owned();
        self
    }

    /// Of `size` pixels (`[rows, cols]`) at level 0 of `um_per_px` um, in `levels` levels of
    /// tiles of `tile` pixels.
    pub fn sized(mut self, size: [u32; 2], um_per_px: f64, tile: u32, levels: u32) -> SlideBuilder {
        self.size = size;
        self.um_per_px = um_per_px;
        self.tile = tile;
        self.levels = levels;
        self
    }

    /// Light grey with red squares of 8 pixels of level 0 at `marks` (`[row, col]`), only the
    /// chunks with one written.
    pub fn marks(mut self, marks: Vec<[u32; 2]>) -> SlideBuilder {
        self.marks = Some(marks);
        self
    }

    /// In format `format`.
    pub fn format(mut self, format: SlideFormat) -> SlideBuilder {
        self.format = format;
        self
    }

    /// Its chunks on Zarr v2 compressed by `codec`.
    pub fn codec(mut self, codec: SlideCodec) -> SlideBuilder {
        self.codec = codec;
        self
    }

    /// One grey channel of 16 bits, shown in the OMERO window `window`.
    pub fn grey(mut self, window: [f32; 2]) -> SlideBuilder {
        self.channels = 1;
        self.grey = Some(window);
        self
    }

    /// `n` channels (8 bits; a slide of 3 is RGB).
    pub fn channels(mut self, n: u32) -> SlideBuilder {
        self.channels = n;
        self
    }

    /// Each level `k` translated by `of(k)` (`[x, y]`, um).
    pub fn translations(mut self, of: fn(u32) -> [f64; 2]) -> SlideBuilder {
        self.translations = Some(of);
        self
    }

    /// Its levels.
    pub fn levels(&self) -> u32 {
        self.levels
    }

    /// The pixels of level `k`, `[rows, cols]`.
    pub fn level_shape(&self, k: u32) -> [u32; 2] {
        let f = 1u32 << k;
        [self.size[0].div_ceil(f), self.size[1].div_ceil(f)]
    }

    /// The value stored at level `k`, pixel (`row`, `col`), channel `c`.
    fn value(&self, k: u32, row: u32, col: u32, c: u32) -> f32 {
        if let Some(marks) = &self.marks {
            let side = (8 >> k).max(1);
            let marked = marks.iter().any(|m| {
                let (r, q) = (m[0] >> k, m[1] >> k);
                (r..r + side).contains(&row) && (q..q + side).contains(&col)
            });
            return f32::from(if marked { MARK[c as usize % 3] } else { PAPER });
        }
        if self.grey.is_some() {
            return ((row * 97 + col * 31 + k * 4001) % 64000) as f32;
        }
        let v = match c {
            0 => row * 3 + k * 50,
            1 => col * 5 + k * 30,
            _ => row + col + c * 17,
        };
        (v % 256) as f32
    }

    /// The colour level `k`'s pixel (`row`, `col`) should read as.
    pub fn pixel(&self, k: u32, row: u32, col: u32) -> [u8; 3] {
        match self.grey {
            Some(window) => {
                let g = windowed(self.value(k, row, col, 0), window);
                [g, g, g]
            }
            None => [0, 1, 2].map(|c| windowed(self.value(k, row, col, c), [0.0, 255.0])),
        }
    }

    /// The fill value of its arrays.
    fn fill(&self) -> u8 {
        if self.marks.is_some() { PAPER } else { 0 }
    }

    /// Whether level `k`'s tile `[row, col]` is written.
    fn written(&self, k: u32, tile: [u32; 2]) -> bool {
        let Some(marks) = &self.marks else {
            return true;
        };
        marks.iter().any(|m| {
            let side = (8 >> k).max(1);
            let (r, c) = (m[0] >> k, m[1] >> k);
            let t = self.tile;
            (r / t..=(r + side - 1) / t).contains(&tile[0])
                && (c / t..=(c + side - 1) / t).contains(&tile[1])
        })
    }

    /// The OME multiscale of its levels over axes `axes` (`(name, type)`).
    fn multiscale(&self, axes: &[(&str, &str)]) -> Value {
        let datasets: Vec<Value> = (0..self.levels)
            .map(|k| {
                let f = f64::from(1u32 << k);
                let per_axis = |y: f64, x: f64, other: f64| -> Vec<f64> {
                    axes.iter()
                        .map(|(n, _)| match *n {
                            "y" => y,
                            "x" => x,
                            _ => other,
                        })
                        .collect()
                };
                let s = f * self.um_per_px;
                let mut transforms = vec![json!({"type": "scale", "scale": per_axis(s, s, 1.0)})];
                if let Some(of) = self.translations {
                    let [tx, ty] = of(k);
                    transforms
                        .push(json!({"type": "translation", "translation": per_axis(ty, tx, 0.0)}));
                }
                json!({"path": k.to_string(), "coordinateTransformations": transforms})
            })
            .collect();
        let axes: Vec<Value> = axes
            .iter()
            .map(|(name, kind)| {
                if *kind == "space" {
                    json!({"name": name, "type": kind, "unit": "micrometer"})
                } else {
                    json!({"name": name, "type": kind})
                }
            })
            .collect();
        json!({"axes": axes, "datasets": datasets, "name": self.name})
    }

    /// The OMERO metadata of its channels: a grey one's window.
    fn omero(&self) -> Value {
        let window = self.grey.unwrap_or([0.0, 255.0]);
        let channels: Vec<Value> = (0..self.channels)
            .map(|_| json!({"window": {"start": window[0], "end": window[1], "min": 0, "max": 65535}}))
            .collect();
        json!({"channels": channels})
    }

    /// The bytes of level `k`'s tile `[row, col]` with its channels, `channels_last` or first,
    /// its whole chunk (`tile` by `tile`, the fill past the image).
    fn chunk_bytes(&self, k: u32, tile: [u32; 2], channels_last: bool) -> Vec<u8> {
        let [rows, cols] = self.level_shape(k);
        let t = self.tile;
        let wide = self.grey.is_some();
        let mut out = Vec::new();
        let mut push = |v: f32| {
            if wide {
                out.extend_from_slice(&(v as u16).to_le_bytes());
            } else {
                out.push(v as u8);
            }
        };
        let at = |i: u32, j: u32, c: u32| {
            let (r, q) = (tile[0] * t + i, tile[1] * t + j);
            if r < rows && q < cols {
                self.value(k, r, q, c)
            } else {
                f32::from(self.fill())
            }
        };
        if channels_last {
            for i in 0..t {
                for j in 0..t {
                    for c in 0..self.channels {
                        push(at(i, j, c));
                    }
                }
            }
        } else {
            for c in 0..self.channels {
                for i in 0..t {
                    for j in 0..t {
                        push(at(i, j, c));
                    }
                }
            }
        }
        out
    }

    /// Write the slide to the directory `dir` (made, or replaced).
    pub fn write(&self, dir: &Path) {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).expect("the slide's directory");
        match self.format {
            SlideFormat::V2 => self.write_v2(dir),
            SlideFormat::V3 | SlideFormat::V3Interleaved => self.write_v3(dir),
        }
    }

    fn write_v2(&self, dir: &Path) {
        let put = |path: &str, value: &Value| {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("the group");
            std::fs::write(path, value.to_string()).expect("the metadata");
        };
        let mut root = json!({"bioformats2raw.layout": 3});
        if let Some(r) = &self.registered {
            root["voxstrata"] = r.clone();
        }
        put(".zgroup", &json!({"zarr_format": 2}));
        put(".zattrs", &root);
        put("0/.zgroup", &json!({"zarr_format": 2}));
        let axes = [
            ("t", "time"),
            ("c", "channel"),
            ("z", "space"),
            ("y", "space"),
            ("x", "space"),
        ];
        let mut multiscale = self.multiscale(&axes);
        multiscale["version"] = json!("0.4");
        put(
            "0/.zattrs",
            &json!({"multiscales": [multiscale], "omero": self.omero()}),
        );
        let typesize = if self.grey.is_some() { 2 } else { 1 };
        let compressor = match self.codec {
            SlideCodec::BloscLz4 => {
                json!({"id": "blosc", "cname": "lz4", "clevel": 5, "shuffle": 1, "blocksize": 0})
            }
            SlideCodec::BloscZstd => {
                json!({"id": "blosc", "cname": "zstd", "clevel": 5, "shuffle": 1, "blocksize": 0})
            }
            SlideCodec::BloscZlib => {
                json!({"id": "blosc", "cname": "zlib", "clevel": 5, "shuffle": 1, "blocksize": 0})
            }
            SlideCodec::Zlib => json!({"id": "zlib", "level": 1}),
            SlideCodec::Gzip => json!({"id": "gzip", "level": 1}),
            SlideCodec::Zstd => json!({"id": "zstd", "level": 1}),
            SlideCodec::Raw => Value::Null,
        };
        let t = self.tile;
        for k in 0..self.levels {
            let [rows, cols] = self.level_shape(k);
            put(
                &format!("0/{k}/.zarray"),
                &json!({
                    "zarr_format": 2,
                    "shape": [1, self.channels, 1, rows, cols],
                    "chunks": [1, 1, 1, t, t],
                    "dtype": if typesize == 2 { "<u2" } else { "|u1" },
                    "compressor": compressor,
                    "fill_value": self.fill(),
                    "order": "C",
                    "filters": null,
                    "dimension_separator": "/"
                }),
            );
            for row in 0..rows.div_ceil(t) {
                for col in 0..cols.div_ceil(t) {
                    if !self.written(k, [row, col]) {
                        continue;
                    }
                    let all = self.chunk_bytes(k, [row, col], false);
                    let plane = all.len() / self.channels as usize;
                    for c in 0..self.channels as usize {
                        let bytes = &all[c * plane..(c + 1) * plane];
                        let path = dir.join(format!("0/{k}/0/{c}/0/{row}/{col}"));
                        std::fs::create_dir_all(path.parent().expect("a parent"))
                            .expect("the chunk's directory");
                        std::fs::write(path, compress(self.codec, bytes, typesize))
                            .expect("the chunk");
                    }
                }
            }
        }
    }

    fn write_v3(&self, dir: &Path) {
        let interleaved = self.format == SlideFormat::V3Interleaved;
        let axes: Vec<(&str, &str)> = if interleaved {
            vec![("y", "space"), ("x", "space"), ("c", "channel")]
        } else {
            vec![("c", "channel"), ("y", "space"), ("x", "space")]
        };
        let mut multiscale = self.multiscale(&axes);
        multiscale
            .as_object_mut()
            .expect("an object")
            .remove("version");
        let mut attributes = json!({
            "ome": {"version": "0.5", "multiscales": [multiscale], "omero": self.omero()}
        });
        if let Some(r) = &self.registered {
            attributes["voxstrata"] = r.clone();
        }
        std::fs::write(
            dir.join("zarr.json"),
            json!({"zarr_format": 3, "node_type": "group", "attributes": attributes}).to_string(),
        )
        .expect("the root");
        let storage = Arc::new(FilesystemStore::new(dir).expect("the store"));
        let t = u64::from(self.tile);
        let n = u64::from(self.channels);
        let wide = self.grey.is_some();
        for k in 0..self.levels {
            let [rows, cols] = self.level_shape(k).map(u64::from);
            let (shape, shard, inner, names) = if interleaved {
                (
                    vec![rows, cols, n],
                    vec![2 * t, 2 * t, n],
                    vec![t, t, n],
                    json!(["y", "x", "c"]),
                )
            } else {
                (
                    vec![n, rows, cols],
                    vec![n, 2 * t, 2 * t],
                    vec![1, t, t],
                    json!(["c", "y", "x"]),
                )
            };
            let meta = json!({
                "zarr_format": 3,
                "node_type": "array",
                "shape": shape,
                "data_type": if wide { "uint16" } else { "uint8" },
                "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": shard}},
                "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
                "fill_value": self.fill(),
                "codecs": [{"name": "sharding_indexed", "configuration": {
                    "chunk_shape": inner,
                    "codecs": [
                        {"name": "bytes", "configuration": {"endian": "little"}},
                        {"name": "zstd", "configuration": {"level": 3, "checksum": false}}
                    ],
                    "index_codecs": [
                        {"name": "bytes", "configuration": {"endian": "little"}},
                        {"name": "crc32c"}
                    ],
                    "index_location": "end"
                }}],
                "dimension_names": names,
            });
            let node = dir.join(k.to_string());
            std::fs::create_dir_all(&node).expect("the level");
            std::fs::write(node.join("zarr.json"), meta.to_string()).expect("the level's metadata");
            let array = Array::open(storage.clone(), &format!("/{k}")).expect("the level");
            for row in 0..rows.div_ceil(t) {
                for col in 0..cols.div_ceil(t) {
                    if !self.written(k, [row as u32, col as u32]) {
                        continue;
                    }
                    let (r0, c0) = (row * t, col * t);
                    let (r1, c1) = ((r0 + t).min(rows), (c0 + t).min(cols));
                    let ranges = if interleaved {
                        vec![r0..r1, c0..c1, 0..n]
                    } else {
                        vec![0..n, r0..r1, c0..c1]
                    };
                    let mut values = Vec::new();
                    let mut push = |v: f32| values.push(v);
                    if interleaved {
                        for i in r0..r1 {
                            for j in c0..c1 {
                                for c in 0..n {
                                    push(self.value(k, i as u32, j as u32, c as u32));
                                }
                            }
                        }
                    } else {
                        for c in 0..n {
                            for i in r0..r1 {
                                for j in c0..c1 {
                                    push(self.value(k, i as u32, j as u32, c as u32));
                                }
                            }
                        }
                    }
                    let subset = ArraySubset::new_with_ranges(&ranges);
                    if wide {
                        let v: Vec<u16> = values.iter().map(|&v| v as u16).collect();
                        array.store_array_subset(&subset, v.as_slice())
                    } else {
                        let v: Vec<u8> = values.iter().map(|&v| v as u8).collect();
                        array.store_array_subset(&subset, v.as_slice())
                    }
                    .expect("the tile's values");
                }
            }
        }
    }
}

/// `bytes` (elements of `typesize` bytes) compressed by `codec`.
fn compress(codec: SlideCodec, bytes: &[u8], typesize: usize) -> Vec<u8> {
    let zstd = |b: &[u8]| {
        ruzstd::encoding::compress_to_vec(b, ruzstd::encoding::CompressionLevel::Fastest)
    };
    let zlib = |b: &[u8]| miniz_oxide::deflate::compress_to_vec_zlib(b, 6);
    match codec {
        SlideCodec::BloscLz4 => blosc::encode(bytes, typesize, 1, lz4_flex::block::compress),
        SlideCodec::BloscZstd => blosc::encode(bytes, typesize, 4, zstd),
        SlideCodec::BloscZlib => blosc::encode(bytes, typesize, 3, zlib),
        SlideCodec::Zlib => zlib(bytes),
        SlideCodec::Gzip => gzip(bytes),
        SlideCodec::Zstd => zstd(bytes),
        SlideCodec::Raw => bytes.to_vec(),
    }
}

/// `bytes` as a gzip member (RFC 1952).
pub fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut crc = !0u32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    out.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(bytes, 6));
    out.extend_from_slice(&(!crc).to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out
}

//! Small result stores for tests, written as the engines write them (voxstrata
//! `docs/contracts.md`). result/5: sharded float32 pyramids with the `range` of each level, a time
//! not written holding no chunk, the vessel pieces and the totals. result/4: [`Result4Builder`].
//! OME-Zarr slides: [`SlideBuilder`]. The maps of a scene: [`MapBuilder`].

mod map;
mod result4;
mod slide;

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use contracts::{Derivation, GridMeta, ImageKind, RESULT_VOXEL_CONTRACT, TagKind, VoxelResultMeta};
use serde_json::{Value, json};
use zarrs::array::{Array, ArraySubset};
use zarrs::filesystem::FilesystemStore;

pub use map::MapBuilder;
pub use result4::Result4Builder;
pub use slide::{SLIDE_UM_PER_PX, SlideBuilder, SlideCodec, SlideFormat, gzip};

/// The locks this process holds on its kept directories ([`kept_dir`]), until it ends.
static HELD: Mutex<Vec<(PathBuf, File)>> = Mutex::new(Vec::new());

/// The geometry/1 store `name` (`geometry-cube-quad.zarr`, `geometry-slide-field.zarr`) which
/// `scripts/make-geometry-fixtures.sh` made of voxstrata's golden cases: read it, never change
/// it (copy it first).
pub fn geometry_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
        .join(name)
}

/// A copy of the geometry/1 fixture `name` at `to` (a directory not there yet), its raster `raster`
/// changed: each value given by `change` of its column, its row and the value it had. The
/// listing holds as it was: only the raster's chunks are written again.
pub fn geometry_copy_with_raster(
    name: &str,
    to: &Path,
    raster: &str,
    change: impl Fn(u64, u64, f64) -> f64,
) {
    copy_tree(&geometry_fixture(name), to);
    let storage = Arc::new(FilesystemStore::new(to).expect("the store"));
    let array = Array::open(storage, &format!("/rasters/{raster}/values")).expect("the raster");
    let subset = array.subset_all();
    let values: Vec<f64> = array
        .retrieve_array_subset(&subset)
        .expect("the raster's values");
    let cols = array.shape()[1];
    let changed: Vec<f64> = values
        .iter()
        .enumerate()
        .map(|(i, &v)| change(i as u64 % cols, i as u64 / cols, v))
        .collect();
    array
        .store_array_subset(&subset, &changed[..])
        .expect("the raster's values written");
}

/// Copy the directory `from` to `to`, files and directories.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a directory");
    for entry in std::fs::read_dir(from).expect("a directory") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("a copy");
        }
    }
}

/// A directory for the files a test holds until its process ends (a store which a worker's
/// thread of the tests reads: no test can remove it when it is done): `name` with the
/// process's id, in `voxstrata-tests` under the system's temporary directory, made empty. The
/// process holds a lock on it while it lives; the directories of `name` whose process ended
/// (its lock let go) are removed, so they do not pile up, and none of a run still going is
/// touched.
pub fn kept_dir(name: &str) -> PathBuf {
    kept_dir_in(&std::env::temp_dir().join("voxstrata-tests"), name)
}

/// The lock file of the kept directory `dir`: beside it.
fn lock_of(dir: &Path) -> PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_owned();
    name.push(".lock");
    dir.with_file_name(name)
}

/// [`kept_dir`] under `base`.
pub fn kept_dir_in(base: &Path, name: &str) -> PathBuf {
    let dir = base.join(format!("{name}-{}", std::process::id()));
    std::fs::create_dir_all(base).expect("a directory for the tests' files");
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if !held.iter().any(|(d, _)| *d == dir) {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_of(&dir))
            .expect("the lock of the tests' directory");
        lock.lock().expect("the lock of the tests' directory");
        held.push((dir.clone(), lock));
    }
    // the directories of processes which ended: their locks are free. One with no lock file is
    // not known to be such, and stays. (Another process may remove the same one at the same
    // time: no error then.)
    let prefix = format!("{name}-");
    for left in std::fs::read_dir(base).into_iter().flatten().flatten() {
        let left = left.path();
        let of_name = left
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_prefix(&prefix))
            .is_some_and(|id| id.parse::<u32>().is_ok());
        if !of_name || left == dir {
            continue;
        }
        let Ok(lock) = OpenOptions::new().write(true).open(lock_of(&left)) else {
            continue;
        };
        if lock.try_lock().is_ok() {
            let _ = std::fs::remove_dir_all(&left);
            let _ = std::fs::remove_file(lock_of(&left));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a directory for the tests' files");
    dir
}

/// The value of a field at (t, z, y, x).
type FieldFn = Box<dyn Fn(u32, u32, u32, u32) -> f32>;
/// The value of a property at (z, y, x).
type PropertyFn = Box<dyn Fn(u32, u32, u32) -> f32>;

/// The bits of a voxel (z, y, x): its tags, or 1 in the domain.
type BitsFn = Box<dyn Fn(u32, u32, u32) -> u8>;

/// The vessel pieces of a store.
#[derive(Clone, Debug, Default)]
pub struct VesselSpec {
    /// The end of each piece towards its tree's root in um.
    pub start: Vec<[f64; 3]>,
    /// The other end of each piece in um.
    pub end: Vec<[f64; 3]>,
    /// The radius of each piece in um.
    pub radius: Vec<f64>,
    /// The tree of each piece, an index into `trees`.
    pub tree: Vec<u8>,
    /// The flow into each piece in um^3/s.
    pub flow: Vec<f64>,
    /// The letters of the trees.
    pub trees: Vec<String>,
    /// Per field its concentration in the lumen of each piece at each output time.
    pub lumen: Vec<(String, Vec<Vec<f32>>)>,
}

/// A time course of the totals.
#[derive(Clone, Debug)]
pub struct TotalSpec {
    /// Its name.
    pub name: String,
    /// Its attribute `long_name` (`None`: as a store before the engine named them).
    pub long_name: Option<String>,
    /// Its units.
    pub units: String,
    /// Its values at the totals' times.
    pub values: Vec<f64>,
}

/// Writes a small result/5 store.
pub struct Result5Builder {
    dims: [u32; 3],
    voxel_um: f64,
    times: Vec<f64>,
    chunk: u32,
    fields: Vec<(String, String, FieldFn)>,
    properties: Vec<(String, String, PropertyFn)>,
    vessels: Option<VesselSpec>,
    totals: Option<(Vec<f64>, Vec<TotalSpec>)>,
    written: Option<u32>,
    provenance: Option<Value>,
    level0_every: usize,
    tags: Vec<(String, TagKind)>,
    tag_bits: Option<BitsFn>,
    domain: Option<BitsFn>,
    shuffled: bool,
    movie: Option<MovieSpec>,
}

/// The movie of a store.
struct MovieSpec {
    times: Vec<f64>,
    level: usize,
    bits: u8,
    written: Option<u32>,
    images: Vec<(String, FieldFn)>,
}

/// The voxels of each level: halving (rounding up) until a level fits one chunk.
fn level_dims(dims: [u32; 3], chunk: u32) -> Vec<[u32; 3]> {
    let mut levels = vec![dims];
    let mut d = dims;
    while d.iter().any(|&n| n > chunk) {
        d = d.map(|n| n.div_ceil(2));
        levels.push(d);
    }
    levels
}

fn write_json(dir: &Path, node: &str, value: &Value) {
    let path = dir.join(node);
    std::fs::create_dir_all(&path).expect("the node's directory");
    std::fs::write(path.join("zarr.json"), value.to_string()).expect("zarr.json");
}

fn group(attributes: Value) -> Value {
    json!({"zarr_format": 3, "node_type": "group", "attributes": attributes})
}

/// The values of level `k` (dims `d`) from those of level 0 (dims `d0`, x fastest): the plain
/// mean of the finite voxels of level 0 in each block, NaN where there is none.
fn downsample(level0: &[f32], d0: [u32; 3], k: usize, d: [u32; 3]) -> Vec<f32> {
    let b = 1u32 << k;
    let mut out = Vec::with_capacity((d[0] * d[1] * d[2]) as usize);
    for z in 0..d[2] {
        for y in 0..d[1] {
            for x in 0..d[0] {
                let (mut sum, mut n) = (0f64, 0u32);
                for zz in z * b..((z + 1) * b).min(d0[2]) {
                    for yy in y * b..((y + 1) * b).min(d0[1]) {
                        for xx in x * b..((x + 1) * b).min(d0[0]) {
                            let v = level0[(xx + d0[0] * (yy + d0[1] * zz)) as usize];
                            if v.is_finite() {
                                sum += f64::from(v);
                                n += 1;
                            }
                        }
                    }
                }
                out.push(if n == 0 {
                    f32::NAN
                } else {
                    (sum / f64::from(n)) as f32
                });
            }
        }
    }
    out
}

/// The codecs of a chunk in its shard: `bytes`, the bytes of its elements of `element` bytes
/// shuffled where given (`numcodecs.shuffle`), and zstd.
fn chunk_codecs(element: Option<u32>) -> Value {
    let mut codecs = vec![json!({"name": "bytes", "configuration": {"endian": "little"}})];
    if let Some(element) = element {
        codecs.push(json!({
            "name": "numcodecs.shuffle", "configuration": {"elementsize": element},
        }));
    }
    codecs.push(json!({"name": "zstd", "configuration": {"level": 3, "checksum": false}}));
    Value::Array(codecs)
}

/// `[min, max]` of the finite values, `null` without one.
fn range(values: &[f32]) -> Value {
    let finite = values.iter().filter(|v| v.is_finite());
    let lo = finite.clone().copied().fold(f32::INFINITY, f32::min);
    let hi = finite.copied().fold(f32::NEG_INFINITY, f32::max);
    if lo > hi {
        Value::Null
    } else {
        json!([lo, hi])
    }
}

impl Result5Builder {
    /// A store of `dims` voxels (x, y, z) of `voxel_um` um at the output times `times` (s), in
    /// chunks of 16 voxels per axis, every time written.
    pub fn new(dims: [u32; 3], voxel_um: f64, times: &[f64]) -> Result5Builder {
        Result5Builder {
            dims,
            voxel_um,
            times: times.to_vec(),
            chunk: 16,
            fields: Vec::new(),
            properties: Vec::new(),
            vessels: None,
            totals: None,
            written: None,
            provenance: None,
            level0_every: 1,
            tags: Vec::new(),
            tag_bits: None,
            domain: None,
            shuffled: false,
            movie: None,
        }
    }

    /// Chunks of `edge` voxels per axis (shards of two chunks per axis).
    pub fn chunk(mut self, edge: u32) -> Self {
        self.chunk = edge;
        self
    }

    /// The field `name` in `units` of value `f(t, z, y, x)`.
    pub fn field(
        mut self,
        name: &str,
        units: &str,
        f: impl Fn(u32, u32, u32, u32) -> f32 + 'static,
    ) -> Self {
        self.fields
            .push((name.to_owned(), units.to_owned(), Box::new(f)));
        self
    }

    /// The property `name` in `units` of value `f(z, y, x)`.
    pub fn property(
        mut self,
        name: &str,
        units: &str,
        f: impl Fn(u32, u32, u32) -> f32 + 'static,
    ) -> Self {
        self.properties
            .push((name.to_owned(), units.to_owned(), Box::new(f)));
        self
    }

    /// The tags `tags` (at most 8, a bit each, and the kind of each) of the voxels, bit `k` of
    /// `bits(z, y, x)` the tag `tags[k]`: the image `tags`.
    pub fn tags(
        mut self,
        tags: &[(&str, TagKind)],
        bits: impl Fn(u32, u32, u32) -> u8 + 'static,
    ) -> Self {
        self.tags = tags.iter().map(|(n, k)| ((*n).to_owned(), *k)).collect();
        self.tag_bits = Some(Box::new(bits));
        self
    }

    /// The domain of the field: the voxels (z, y, x) where `inside` is true, the image
    /// `domain`.
    pub fn domain(mut self, inside: impl Fn(u32, u32, u32) -> bool + 'static) -> Self {
        self.domain = Some(Box::new(move |z, y, x| u8::from(inside(z, y, x))));
        self
    }

    /// The vessel pieces.
    pub fn vessels(mut self, vessels: VesselSpec) -> Self {
        self.vessels = Some(vessels);
        self
    }

    /// The totals at the times `time`.
    pub fn totals(mut self, time: Vec<f64>, series: Vec<TotalSpec>) -> Self {
        self.totals = Some((time, series));
        self
    }

    /// The record of the run, as written (a damaged section too).
    pub fn provenance(mut self, record: Value) -> Self {
        self.provenance = Some(record);
        self
    }

    /// Level 0 of the timed images written at every `n`th output time only (the first among
    /// them), as the engine writes the finest level of a large grid; the coarser levels at each.
    pub fn level0_every(mut self, n: usize) -> Self {
        self.level0_every = n.max(1);
        self
    }

    /// Only the first `n` output times written (a run still going).
    pub fn written(mut self, n: u32) -> Self {
        self.written = Some(n);
        self
    }

    /// The float values of the fields with their bytes shuffled before zstd (the codec
    /// `numcodecs.shuffle`), as the engine writes them with `voxel.image_bits`.
    pub fn shuffled(mut self) -> Self {
        self.shuffled = true;
        self
    }

    /// A movie at the movie times `times` (s), from level `level` on, as integers of `bits`
    /// bits (8 or 16), every movie time written; its images are those of
    /// [`Result5Builder::movie_image`].
    pub fn movie(mut self, times: &[f64], level: usize, bits: u8) -> Self {
        self.movie = Some(MovieSpec {
            times: times.to_vec(),
            level,
            bits,
            written: None,
            images: Vec::new(),
        });
        self
    }

    /// The field `name` in the movie, of value `f(m, z, y, x)` at the movie time of index `m`
    /// (after [`Result5Builder::movie`]).
    pub fn movie_image(
        mut self,
        name: &str,
        f: impl Fn(u32, u32, u32, u32) -> f32 + 'static,
    ) -> Self {
        let movie = self.movie.as_mut().expect("a movie before its images");
        movie.images.push((name.to_owned(), Box::new(f)));
        self
    }

    /// Only the first `n` movie times written (a run still going).
    pub fn movie_written(mut self, n: u32) -> Self {
        self.movie.as_mut().expect("a movie").written = Some(n);
        self
    }

    /// Write the store into `dir` (over what is there: a run that went on).
    pub fn write(&self, dir: &Path) {
        let written = self.written.unwrap_or(self.times.len() as u32);
        let meta = VoxelResultMeta {
            contract: RESULT_VOXEL_CONTRACT.to_owned(),
            grid: GridMeta {
                min_um: [10.0, 20.0, 30.0],
                voxel_um: self.voxel_um,
                dims: self.dims.map(|d| d as usize),
            },
            times: self.times.clone(),
            fields: self.fields.iter().map(|f| f.0.clone()).collect(),
            properties: self.properties.iter().map(|p| p.0.clone()).collect(),
            tags: self.tags.iter().map(|t| t.0.clone()).collect(),
            tag_kinds: self.tags.iter().map(|t| t.1).collect(),
            domain: self.domain.is_some(),
            mri_level: None,
            written: Some(written),
            provenance: None,
        };
        meta.check().expect("the builder writes valid attributes");
        let mut meta = serde_json::to_value(&meta).expect("the attributes are JSON");
        if let Some(record) = &self.provenance {
            meta["provenance"] = record.clone();
        }
        write_json(dir, "", &group(json!({"voxstrata": meta})));
        let storage = Arc::new(FilesystemStore::new(dir).expect("the store"));
        write_json(dir, "fields", &group(json!({})));
        write_json(dir, "properties", &group(json!({})));
        for (name, units, f) in &self.fields {
            let values = |t: u32| {
                let mut out = Vec::new();
                let [nx, ny, nz] = self.dims;
                for z in 0..nz {
                    for y in 0..ny {
                        for x in 0..nx {
                            out.push(f(t, z, y, x));
                        }
                    }
                }
                out
            };
            let times: Vec<Vec<f32>> = (0..written).map(values).collect();
            self.image(
                &storage,
                dir,
                &format!("fields/{name}"),
                name,
                units,
                ImageKind::Field,
                Some(&times),
            );
        }
        for (name, units, f) in &self.properties {
            let mut out = Vec::new();
            let [nx, ny, nz] = self.dims;
            for z in 0..nz {
                for y in 0..ny {
                    for x in 0..nx {
                        out.push(f(z, y, x));
                    }
                }
            }
            self.image(
                &storage,
                dir,
                &format!("properties/{name}"),
                name,
                units,
                ImageKind::Property,
                None,
            );
            self.levels(&storage, dir, &format!("properties/{name}"), &[out], false);
        }
        for (node, kind, bits) in [
            ("tags", ImageKind::Tags, &self.tag_bits),
            ("domain", ImageKind::Domain, &self.domain),
        ] {
            let Some(bits) = bits else {
                continue;
            };
            let mut out = Vec::new();
            let [nx, ny, nz] = self.dims;
            for z in 0..nz {
                for y in 0..ny {
                    for x in 0..nx {
                        out.push(bits(z, y, x));
                    }
                }
            }
            self.image(&storage, dir, node, node, "", kind, None);
            self.bits_levels(&storage, dir, node, &out);
        }
        if let Some(movie) = &self.movie {
            self.write_movie(&storage, dir, movie);
        }
        if let Some(v) = &self.vessels {
            self.write_vessels(&storage, dir, v, written);
        }
        if let Some((time, series)) = &self.totals {
            self.write_totals(&storage, dir, time, series);
        }
    }

    /// The group of an image and, for a field, its levels (`times`: the values of each time
    /// written).
    #[allow(clippy::too_many_arguments)]
    fn image(
        &self,
        storage: &Arc<FilesystemStore>,
        dir: &Path,
        node: &str,
        name: &str,
        units: &str,
        kind: ImageKind,
        times: Option<&[Vec<f32>]>,
    ) {
        let levels = level_dims(self.dims, self.chunk).len();
        let info = contracts::ImageInfo {
            long_name: format!("{name} (long)"),
            units: units.to_owned(),
            kind,
            description: format!("What {name} shows."),
            derivation: Derivation {
                method: String::new(),
                inputs: Vec::new(),
                parameters: Vec::new(),
                level: None,
            },
        };
        let datasets: Vec<Value> = (0..levels)
            .map(|k| json!({"path": k.to_string()}))
            .collect();
        write_json(
            dir,
            node,
            &group(json!({
                "voxstrata": info,
                "ome": {"version": "0.5", "multiscales": [{"name": name, "datasets": datasets}]}
            })),
        );
        if let Some(times) = times {
            self.levels(storage, dir, node, times, true);
        }
    }

    /// The levels of an image from the values of level 0 at each time written.
    fn levels(
        &self,
        storage: &Arc<FilesystemStore>,
        dir: &Path,
        node: &str,
        times: &[Vec<f32>],
        timed: bool,
    ) {
        let all = level_dims(self.dims, self.chunk);
        let c = u64::from(self.chunk);
        for (k, d) in all.iter().enumerate() {
            let values: Vec<Vec<f32>> = times
                .iter()
                .map(|v| downsample(v, self.dims, k, *d))
                .collect();
            let space = [d[2], d[1], d[0]].map(u64::from);
            let shard = space.map(|n| (n.div_ceil(c) * c).min(2 * c));
            // the times this level holds: level 0 of a timed image every `level0_every`th
            let holds = |t: usize| !timed || k > 0 || t.is_multiple_of(self.level0_every);
            let (shape, chunk, inner, ranges) = if timed {
                let mut ranges: Vec<Value> = values
                    .iter()
                    .enumerate()
                    .map(|(t, v)| if holds(t) { range(v) } else { Value::Null })
                    .collect();
                ranges.resize(self.times.len(), Value::Null);
                (
                    [&[self.times.len() as u64][..], &space].concat(),
                    [&[1][..], &shard].concat(),
                    vec![1, c, c, c],
                    Value::Array(ranges),
                )
            } else {
                (
                    space.to_vec(),
                    shard.to_vec(),
                    vec![c, c, c],
                    range(&values[0]),
                )
            };
            let meta = json!({
                "zarr_format": 3,
                "node_type": "array",
                "shape": shape,
                "data_type": "float32",
                "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": chunk}},
                "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
                "fill_value": "NaN",
                "codecs": [{"name": "sharding_indexed", "configuration": {
                    "chunk_shape": inner,
                    "codecs": chunk_codecs(self.shuffled.then_some(4)),
                    "index_codecs": [
                        {"name": "bytes", "configuration": {"endian": "little"}},
                        {"name": "crc32c"}
                    ],
                    "index_location": "end"
                }}],
                "dimension_names": if timed { json!(["t", "z", "y", "x"]) } else { json!(["z", "y", "x"]) },
                "attributes": {"range": ranges}
            });
            let path = format!("{node}/{k}");
            write_json(dir, &path, &meta);
            if values.is_empty() {
                continue;
            }
            let array = Array::open(storage.clone(), &format!("/{path}")).expect("the level");
            if !timed {
                let ranges: Vec<_> = space.iter().map(|&n| 0..n).collect();
                array
                    .store_array_subset(
                        &ArraySubset::new_with_ranges(&ranges),
                        values[0].as_slice(),
                    )
                    .expect("the level's values");
                continue;
            }
            for (t, v) in values.iter().enumerate().filter(|&(t, _)| holds(t)) {
                let mut ranges: Vec<_> = space.iter().map(|&n| 0..n).collect();
                ranges.insert(0, t as u64..t as u64 + 1);
                array
                    .store_array_subset(&ArraySubset::new_with_ranges(&ranges), v.as_slice())
                    .expect("the level's values");
            }
        }
    }

    /// The movie: its group and, per image, the group of the image (described as its field is)
    /// and its levels from the movie's finest on, of the movie times written.
    fn write_movie(&self, storage: &Arc<FilesystemStore>, dir: &Path, movie: &MovieSpec) {
        let written = movie.written.unwrap_or(movie.times.len() as u32);
        let names: Vec<&str> = movie.images.iter().map(|i| i.0.as_str()).collect();
        write_json(
            dir,
            "movie",
            &group(json!({"movie": {
                "times": movie.times, "written": written, "bits": movie.bits,
                "level": movie.level, "images": names,
            }})),
        );
        let all = level_dims(self.dims, self.chunk);
        let c = u64::from(self.chunk);
        let [nx, ny, nz] = self.dims;
        let top = f64::from((1u32 << movie.bits) - 2);
        for (name, f) in &movie.images {
            let node = format!("movie/{name}");
            let units = self.fields.iter().find(|field| field.0 == *name);
            let units = units.map_or("", |field| field.1.as_str());
            self.image(storage, dir, &node, name, units, ImageKind::Field, None);
            let level0 = |m: u32| -> Vec<f32> {
                let voxels = (0..nz).flat_map(|z| (0..ny).map(move |y| (z, y)));
                voxels
                    .flat_map(|(z, y)| (0..nx).map(move |x| (z, y, x)))
                    .map(|(z, y, x)| f(m, z, y, x))
                    .collect()
            };
            let times: Vec<Vec<f32>> = (0..written).map(level0).collect();
            for (k, d) in all.iter().enumerate().skip(movie.level) {
                let values: Vec<Vec<f32>> = times
                    .iter()
                    .map(|v| downsample(v, self.dims, k, *d))
                    .collect();
                let space = [d[2], d[1], d[0]].map(u64::from);
                let shard = space.map(|n| (n.div_ceil(c) * c).min(2 * c));
                let mut ranges: Vec<Value> = values.iter().map(|v| range(v)).collect();
                ranges.resize(movie.times.len(), Value::Null);
                let shape = [&[movie.times.len() as u64][..], &space].concat();
                let stored_chunk = [&[1][..], &shard].concat();
                let meta = json!({
                    "zarr_format": 3,
                    "node_type": "array",
                    "shape": shape,
                    "data_type": if movie.bits == 8 { "uint8" } else { "uint16" },
                    "chunk_grid": {"name": "regular", "configuration": {
                        "chunk_shape": stored_chunk,
                    }},
                    "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
                    "fill_value": 0,
                    "codecs": [{"name": "sharding_indexed", "configuration": {
                        "chunk_shape": [1, c, c, c],
                        "codecs": chunk_codecs((movie.bits == 16).then_some(2)),
                        "index_codecs": [
                            {"name": "bytes", "configuration": {"endian": "little"}},
                            {"name": "crc32c"}
                        ],
                        "index_location": "end"
                    }}],
                    "dimension_names": ["t", "z", "y", "x"],
                    "attributes": {"range": ranges}
                });
                let path = format!("{node}/{k}");
                write_json(dir, &path, &meta);
                let array = Array::open(storage.clone(), &format!("/{path}")).expect("the level");
                for (m, v) in values.iter().enumerate() {
                    let mut subset: Vec<_> = space.iter().map(|&n| 0..n).collect();
                    subset.insert(0, m as u64..m as u64 + 1);
                    let subset = ArraySubset::new_with_ranges(&subset);
                    let [lo, hi] = match range(v).as_array() {
                        Some(r) => [r[0].as_f64().unwrap(), r[1].as_f64().unwrap()],
                        None => [0.0, 0.0],
                    };
                    // as the contract writes a value: 0 for none, else 1 and up on the scale
                    let stored = v.iter().map(|&v| {
                        if !v.is_finite() {
                            0
                        } else if hi > lo {
                            1 + ((f64::from(v) - lo) / (hi - lo) * top).round() as u16
                        } else {
                            1
                        }
                    });
                    if movie.bits == 8 {
                        let stored: Vec<u8> = stored.map(|q| q as u8).collect();
                        array.store_array_subset(&subset, stored.as_slice())
                    } else {
                        let stored: Vec<u16> = stored.collect();
                        array.store_array_subset(&subset, stored.as_slice())
                    }
                    .expect("the level's values");
                }
            }
        }
    }

    /// The levels of a fixed image of bits (uint8): a coarse voxel the OR of its block.
    fn bits_levels(&self, storage: &Arc<FilesystemStore>, dir: &Path, node: &str, level0: &[u8]) {
        let c = u64::from(self.chunk);
        let d0 = self.dims;
        for (k, d) in level_dims(self.dims, self.chunk).iter().enumerate() {
            let b = 1u32 << k;
            let mut values = Vec::with_capacity((d[0] * d[1] * d[2]) as usize);
            for z in 0..d[2] {
                for y in 0..d[1] {
                    for x in 0..d[0] {
                        let mut v = 0u8;
                        for zz in z * b..((z + 1) * b).min(d0[2]) {
                            for yy in y * b..((y + 1) * b).min(d0[1]) {
                                for xx in x * b..((x + 1) * b).min(d0[0]) {
                                    v |= level0[(xx + d0[0] * (yy + d0[1] * zz)) as usize];
                                }
                            }
                        }
                        values.push(v);
                    }
                }
            }
            let space = [d[2], d[1], d[0]].map(u64::from);
            let shard = space.map(|n| (n.div_ceil(c) * c).min(2 * c));
            let or = values.iter().fold(0u8, |a, v| a | v);
            let meta = json!({
                "zarr_format": 3,
                "node_type": "array",
                "shape": space,
                "data_type": "uint8",
                "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": shard}},
                "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
                "fill_value": 0,
                "codecs": [{"name": "sharding_indexed", "configuration": {
                    "chunk_shape": [c, c, c],
                    "codecs": [
                        {"name": "bytes"},
                        {"name": "zstd", "configuration": {"level": 3, "checksum": false}}
                    ],
                    "index_codecs": [
                        {"name": "bytes", "configuration": {"endian": "little"}},
                        {"name": "crc32c"}
                    ],
                    "index_location": "end"
                }}],
                "dimension_names": ["z", "y", "x"],
                "attributes": {"range": [0, or]}
            });
            let path = format!("{node}/{k}");
            write_json(dir, &path, &meta);
            let array = Array::open(storage.clone(), &format!("/{path}")).expect("the level");
            let ranges: Vec<_> = space.iter().map(|&n| 0..n).collect();
            array
                .store_array_subset(&ArraySubset::new_with_ranges(&ranges), values.as_slice())
                .expect("the level's values");
        }
    }

    fn array_1d(
        storage: &Arc<FilesystemStore>,
        dir: &Path,
        path: &str,
        shape: &[u64],
        dtype: &str,
        attributes: Value,
    ) -> Array<FilesystemStore> {
        let fill = if dtype == "uint8" {
            json!(0)
        } else {
            json!("NaN")
        };
        let chunk: Vec<u64> = shape.iter().map(|&n| n.max(1)).collect();
        write_json(
            dir,
            path,
            &json!({
                "zarr_format": 3,
                "node_type": "array",
                "shape": shape,
                "data_type": dtype,
                "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": chunk}},
                "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
                "fill_value": fill,
                "codecs": [
                    {"name": "bytes", "configuration": {"endian": "little"}},
                    {"name": "zstd", "configuration": {"level": 3, "checksum": false}}
                ],
                "attributes": attributes
            }),
        );
        Array::open(storage.clone(), &format!("/{path}")).expect("the array")
    }

    fn write_vessels(
        &self,
        storage: &Arc<FilesystemStore>,
        dir: &Path,
        v: &VesselSpec,
        written: u32,
    ) {
        write_json(dir, "vessels", &group(json!({"trees": v.trees})));
        let n = v.radius.len() as u64;
        let all = |shape: &[u64]| {
            ArraySubset::new_with_ranges(&shape.iter().map(|&s| 0..s).collect::<Vec<_>>())
        };
        let um = json!({"units": "um"});
        for (name, points) in [("start", &v.start), ("end", &v.end)] {
            let a = Self::array_1d(
                storage,
                dir,
                &format!("vessels/{name}"),
                &[n, 3],
                "float64",
                um.clone(),
            );
            a.store_array_subset(&all(&[n, 3]), points.concat().as_slice())
                .expect("points");
        }
        let a = Self::array_1d(storage, dir, "vessels/radius", &[n], "float64", um);
        a.store_array_subset(&all(&[n]), v.radius.as_slice())
            .expect("radius");
        let a = Self::array_1d(storage, dir, "vessels/tree", &[n], "uint8", json!({}));
        a.store_array_subset(&all(&[n]), v.tree.as_slice())
            .expect("tree");
        let a = Self::array_1d(
            storage,
            dir,
            "vessels/flow",
            &[n],
            "float64",
            json!({"units": "um^3/s"}),
        );
        a.store_array_subset(&all(&[n]), v.flow.as_slice())
            .expect("flow");
        let t = self.times.len() as u64;
        for (field, values) in &v.lumen {
            let path = format!("vessels/{field}");
            write_json(
                dir,
                &path,
                &json!({
                    "zarr_format": 3,
                    "node_type": "array",
                    "shape": [t, n],
                    "data_type": "float32",
                    "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": [1, n.max(1)]}},
                    "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
                    "fill_value": "NaN",
                    "codecs": [
                        {"name": "bytes", "configuration": {"endian": "little"}},
                        {"name": "zstd", "configuration": {"level": 3, "checksum": false}}
                    ],
                    "attributes": {"units": "mM"}
                }),
            );
            let a = Array::open(storage.clone(), &format!("/{path}")).expect("the lumen");
            let w = u64::from(written).min(values.len() as u64);
            if w > 0 {
                let flat: Vec<f32> = values[..w as usize].concat();
                a.store_array_subset(
                    &ArraySubset::new_with_ranges(&[0..w, 0..n]),
                    flat.as_slice(),
                )
                .expect("the lumen's values");
            }
        }
    }

    fn write_totals(
        &self,
        storage: &Arc<FilesystemStore>,
        dir: &Path,
        time: &[f64],
        series: &[TotalSpec],
    ) {
        let names: Vec<&str> = series.iter().map(|s| s.name.as_str()).collect();
        write_json(dir, "totals", &group(json!({"names": names})));
        let c = time.len() as u64;
        let all = ArraySubset::new_with_shape(vec![c]);
        let a = Self::array_1d(
            storage,
            dir,
            "totals/time",
            &[c],
            "float64",
            json!({"units": "s"}),
        );
        a.store_array_subset(&all, time).expect("the times");
        for s in series {
            let mut attributes =
                json!({"units": s.units, "description": format!("The total {}.", s.name)});
            if let Some(long) = &s.long_name {
                attributes["long_name"] = json!(long);
            }
            let a = Self::array_1d(
                storage,
                dir,
                &format!("totals/{}", s.name),
                &[c],
                "float64",
                attributes,
            );
            a.store_array_subset(&all, s.values.as_slice())
                .expect("the course");
        }
    }
}

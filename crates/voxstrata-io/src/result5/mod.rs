//! The stores of the voxel engine, contract `result/5` (voxstrata `docs/contracts.md`): OME-Zarr
//! 0.5 multiscale images `fields/<name>` (t, z, y, x), `properties/<name>` and `tags` (z, y, x),
//! the vessel pieces `vessels/*` and the time courses `totals/*`.
//!
//! A store may still be written: the root's `written` counts the leading output times done, a
//! later time reads as [`voxstrata_data::DataError::NotWritten`], and [`ResultStore::refresh`]
//! sees the times added since.
//!
//! A store may hold a movie (`movie/<name>`, [`Movie`]): some of its fields a second time at
//! movie times of their own, coarser and as integers, for playback. Such a store is shown at its
//! output times and its movie times together, in order: every image has these times, the movie's
//! `written` counts the movie times done as the root's counts the output times, and a time is
//! written once the store holds what is shown at it. At an output time an image reads its own
//! values; at a movie time between two, a field of the movie reads the movie's (from the
//! movie's finest level on, to half a step of its integers what the run computed), and an image
//! the movie does not hold, like the vessels' lumen, stays at the output time before.

mod field;
mod held;
mod images;
mod movie;
pub(crate) mod totals;
mod vessels;
#[cfg(not(target_arch = "wasm32"))]
mod zarr;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock, Weak};

use contracts::{
    ContractError, ImageKind, PRE_VOXSTRATA_REFUSED, RESULT_VOXEL_CONTRACT, VoxelResultMeta,
};
use glam::Vec3;
use serde_json::Value;
use voxstrata_data::volume::BrickSource;
use voxstrata_data::{DataError, ImageInfo, TagKind};

pub use field::ResultField;
use images::ImageSpec;
pub use movie::Movie;
use movie::{Axis, MovieOf, Ranges};
pub use totals::{TotalGroup, TotalSeries, Totals, total_group};
pub use vessels::Vessels;
#[cfg(not(target_arch = "wasm32"))]
pub use zarr::ZarrField;

use crate::IoError;
use crate::zarr3::{Store, metadata, metadata_if_any};

/// The root key of a store written before the rename to voxstrata.
const OLD_KEY: &str = "slidesim";

/// The most levels of an image which names none (they are then asked for one after another,
/// each half the one before: a host which answers every path is not asked for ever).
pub(crate) const MAX_LEVELS: usize = 32;

/// The most bytes read of an input a store keeps: as many as Studio holds of all the files of a
/// study together. A store on a server may say any size.
pub const MAX_INPUT_BYTES: u64 = 512 << 20;

/// An image open whose levels' holdings the store reads again as it grows: its group, the paths
/// of its levels, its output times and what they hold (gone with the image); and the same of
/// its part of the movie.
#[derive(Clone)]
struct Tracked {
    group: String,
    paths: Vec<String>,
    times: u32,
    held: Weak<RwLock<held::Held>>,
    film: Option<Filmed>,
}

/// The part of the movie of an image open: the paths of its levels and the ranges they record.
#[derive(Clone)]
struct Filmed {
    paths: Vec<String>,
    ranges: Weak<RwLock<Ranges>>,
}

/// A result/5 store: its attributes, the descriptions of its images, its vessels; its images and
/// totals are read on demand.
pub struct ResultStore {
    store: Arc<dyn Store>,
    /// The root attributes as last read.
    meta: RwLock<VoxelResultMeta>,
    /// The record as last read (it gains the runtimes when the run ends).
    provenance: RwLock<Option<Value>>,
    images: Vec<ImageInfo>,
    /// Per image: its group and the paths of its levels.
    groups: HashMap<String, (String, Option<Vec<String>>)>,
    vessels: Option<Vessels>,
    has_totals: bool,
    /// The times the store is shown at, and how many are written.
    axis: Arc<Axis>,
    /// The movie, where the store holds one.
    movie: Option<Movie>,
    /// The images open with the pure-Rust reader, whose caches forget what was missing on
    /// [`ResultStore::refresh`].
    opened: Mutex<Vec<Weak<ResultField>>>,
    /// What the levels of the images open hold, read again on [`ResultStore::refresh`].
    held: Mutex<Vec<Tracked>>,
}

impl std::fmt::Debug for ResultStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResultStore")
            .field("images", &self.images)
            .field("written", &self.written())
            .field("movie", &self.movie)
            .finish()
    }
}

/// The root attributes of `store`, checked against the contract, and its record of the run as
/// written (a damaged record leaves `provenance` empty, not the store unread).
async fn read_meta(store: &dyn Store) -> Result<(VoxelResultMeta, Option<Value>), IoError> {
    meta_of(&metadata(store, "").await?)
}

/// The root attributes of the root group `root` (its `zarr.json`), checked against the contract,
/// and its record of the run.
fn meta_of(root: &Value) -> Result<(VoxelResultMeta, Option<Value>), IoError> {
    let attributes = &root["attributes"];
    let Some(value) = attributes.get("voxstrata") else {
        return Err(IoError::Contract(if attributes.get(OLD_KEY).is_some() {
            PRE_VOXSTRATA_REFUSED.to_owned()
        } else {
            "the store has no voxstrata attributes: it is no result/5 store".to_owned()
        }));
    };
    let contract = value["contract"].as_str().unwrap_or_default();
    if contract != RESULT_VOXEL_CONTRACT {
        // the contract's own words where the attributes read as its type (an old version)
        let refused = serde_json::from_value::<VoxelResultMeta>(value.clone())
            .ok()
            .and_then(|m| m.check().err());
        let refused = refused.unwrap_or(ContractError::UnsupportedVersion {
            found: contract.to_owned(),
            expected: RESULT_VOXEL_CONTRACT,
        });
        return Err(IoError::Contract(refused.to_string()));
    }
    let mut value = value.clone();
    let provenance = value.as_object_mut().and_then(|o| o.remove("provenance"));
    let mut meta: VoxelResultMeta = serde_json::from_value(value)
        .map_err(|e| IoError::Contract(format!("result/5 attributes: {e}")))?;
    meta.provenance = provenance
        .clone()
        .and_then(|p| serde_json::from_value(p).ok());
    meta.check().map_err(|e| IoError::Contract(e.to_string()))?;
    Ok((meta, provenance))
}

/// When the run of the record `provenance` started, as it says.
fn started(provenance: &Option<Value>) -> Option<&str> {
    provenance.as_ref()?["run"]["started_utc"].as_str()
}

/// The leading output times written: the root's `written`, else (a store written before the
/// engine kept it) the times of the coarsest level of the first field with a `range`.
async fn written(
    store: &dyn Store,
    meta: &VoxelResultMeta,
    groups: &HashMap<String, (String, Option<Vec<String>>)>,
) -> Result<u32, IoError> {
    if let Some(w) = meta.written {
        return Ok(w);
    }
    let times = meta.times.len() as u32;
    let Some((group, Some(levels))) = meta.fields.first().and_then(|f| groups.get(f)) else {
        return Ok(times);
    };
    let Some(coarsest) = levels.last() else {
        return Ok(times);
    };
    let level = metadata(store, &format!("{group}/{coarsest}")).await?;
    Ok(match level["attributes"]["range"].as_array() {
        Some(ranges) => ranges.iter().take_while(|r| !r.is_null()).count() as u32,
        None => times,
    })
}

impl ResultStore {
    /// Open the result/5 store `store`: its root attributes, the descriptions of its images and
    /// its vessels. A store of another contract is refused, saying which.
    pub async fn open(store: Arc<dyn Store>) -> Result<ResultStore, IoError> {
        let root = metadata(store.as_ref(), "").await?;
        ResultStore::open_root(store, &root).await
    }

    /// Open the result/5 store `store` whose root group `root` (its `zarr.json`) was read.
    pub(crate) async fn open_root(
        store: Arc<dyn Store>,
        root: &Value,
    ) -> Result<ResultStore, IoError> {
        let (meta, provenance) = meta_of(root)?;
        let named = images::named(&meta);
        let s = store.as_ref();
        let groups_read =
            futures_util::future::join_all(named.iter().map(|n| metadata_if_any(s, &n.group)));
        let (groups_read, totals, film) = futures_util::future::join3(
            groups_read,
            metadata_if_any(s, "totals"),
            metadata_if_any(s, "movie"),
        )
        .await;
        let mut images = Vec::with_capacity(named.len());
        let mut groups = HashMap::new();
        for (n, group) in named.iter().zip(groups_read) {
            let group = group?;
            images.push(images::info(n, group.as_ref()));
            groups.insert(
                n.name.clone(),
                (n.group.clone(), images::level_paths(group.as_ref())),
            );
        }
        let written = written(s, &meta, &groups).await?;
        let film = film?.map(|group| Movie::of_group(&group)).transpose()?;
        let (axis, movie) = match film.flatten() {
            Some((movie, filmed)) => (
                Axis::with_movie(&meta.times, written, &movie.times, filmed)?,
                Some(movie),
            ),
            None => (Axis::of_outputs(&meta.times, written), None),
        };
        let axis = Arc::new(axis);
        let vessels = Vessels::open(store.clone(), Some(axis.clone())).await?;
        Ok(ResultStore {
            meta: RwLock::new(meta),
            provenance: RwLock::new(provenance),
            images,
            groups,
            vessels,
            has_totals: totals?.is_some(),
            axis,
            movie,
            opened: Mutex::new(Vec::new()),
            held: Mutex::new(Vec::new()),
            store,
        })
    }

    /// The root attributes, as last read.
    pub fn meta(&self) -> VoxelResultMeta {
        self.meta.read().expect("the root attributes").clone()
    }

    /// The times there are (written or not): the output times, and with a movie its times too.
    pub fn times(&self) -> u32 {
        self.axis.len()
    }

    /// The times in s, in order: the output times ([`ResultStore::meta`] has them alone), and
    /// with a movie its times too.
    pub fn time_values(&self) -> Vec<f64> {
        self.axis.times().to_vec()
    }

    /// The movie (`None`: the store holds none).
    pub fn movie(&self) -> Option<&Movie> {
        self.movie.as_ref()
    }

    /// When the store last raised the output times written (the root attributes last written),
    /// s since 1970-01-01 UTC: the time of its last output once it has one; `None` where the
    /// store does not tell, or keeps no `written` in its root (a writer before it did, which
    /// rewrites the root at no output).
    pub async fn written_at(&self) -> Result<Option<f64>, IoError> {
        if self
            .meta
            .read()
            .expect("the root attributes")
            .written
            .is_none()
        {
            return Ok(None);
        }
        Ok(self.store.modified("zarr.json").await?)
    }

    /// The record of the run as written (`None`: the store keeps none), each section read on
    /// its own so a damaged one leaves the others.
    pub fn provenance_json(&self) -> Option<Value> {
        self.provenance.read().expect("the record").clone()
    }

    /// The record of the run as the store holds it now, read again from its root (the engine
    /// records the run's end there after its last output, when the store is followed no more);
    /// kept as [`ResultStore::provenance_json`] says it.
    pub async fn read_provenance(&self) -> Result<Option<Value>, IoError> {
        let (_, provenance) = read_meta(self.store.as_ref()).await?;
        *self.provenance.write().expect("the record") = provenance.clone();
        Ok(provenance)
    }

    /// The copy of an input of the run the store keeps at `stored` (`inputs/<copy>`, as its
    /// record names it), its plain bytes: at most [`MAX_INPUT_BYTES`] of them.
    pub async fn input(&self, stored: &str) -> Result<Vec<u8>, IoError> {
        self.input_within(stored, MAX_INPUT_BYTES).await
    }

    /// [`ResultStore::input`] of at most `most` bytes: a longer one is refused, and no more of it
    /// read than that.
    pub async fn input_within(&self, stored: &str, most: u64) -> Result<Vec<u8>, IoError> {
        let copy = stored
            .strip_prefix("inputs/")
            .filter(|c| !c.is_empty() && !c.starts_with('.') && !c.contains(['/', '\\', '\0']));
        if copy.is_none() {
            return Err(IoError::Contract(format!(
                "the record names {stored:?}, which is no input a store keeps"
            )));
        }
        let bytes = self.store.whole(stored, most).await?;
        bytes.ok_or_else(|| IoError::Contract(format!("the store holds no {stored}")))
    }

    /// The tags of the image `tags` (bit `k` of a voxel: `tags()[k]`) and the kind of each,
    /// which says how it is outlined; none without the image.
    pub fn tags(&self) -> Vec<(String, TagKind)> {
        let meta = self.meta.read().expect("the root attributes");
        meta.tags
            .iter()
            .cloned()
            .zip(meta.tag_kinds.iter().copied())
            .collect()
    }

    /// The images: the fields, then the properties, then the tags and the domain.
    pub fn images(&self) -> &[ImageInfo] {
        &self.images
    }

    /// The leading times written (of [`ResultStore::times`]).
    pub fn written(&self) -> u32 {
        self.axis.written()
    }

    /// What a reader of image `name` needs, and what the image is.
    fn spec(&self, name: &str) -> Result<(ImageSpec, ImageKind), IoError> {
        let (Some(info), Some((group, levels))) = (
            self.images.iter().find(|i| i.name == name),
            self.groups.get(name),
        ) else {
            return Err(IoError::Contract(format!("the store has no image {name}")));
        };
        let meta = self.meta.read().expect("the root attributes");
        let g = &meta.grid;
        let spec = ImageSpec {
            name: name.to_owned(),
            group: group.clone(),
            timed: group.starts_with("fields/"),
            dims: g.dims.map(|d| d as u32),
            origin: Vec3::from(g.min_um.map(|v| v as f32)),
            voxel_size: g.voxel_um as f32,
            axis: self.axis.clone(),
            units: info.units.clone(),
            levels: levels.clone(),
            held: Arc::new(RwLock::new(held::Held::default())),
            movie: self
                .movie
                .as_ref()
                .filter(|m| info.kind == ImageKind::Field && m.images.iter().any(|i| i == name))
                .map(|m| MovieOf {
                    group: format!("movie/{name}"),
                    level: m.level,
                    bits: m.bits,
                    ranges: Arc::new(RwLock::new(Ranges::new())),
                }),
        };
        Ok((spec, info.kind))
    }

    /// The image `name`, read brick by brick: natively from a directory with zarrs, else (the
    /// browser, and the tags) with the pure-Rust reader.
    pub async fn field(&self, name: &str) -> Result<Arc<dyn BrickSource>, IoError> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(dir) = self.store.local_dir() {
            let (spec, kind) = self.spec(name)?;
            if !matches!(kind, ImageKind::Tags | ImageKind::Domain) {
                let field = ZarrField::open(dir, spec.clone())?;
                self.track(&spec, field.grid().levels);
                return Ok(Arc::new(field));
            }
        }
        Ok(self.field_zarr3(name).await?)
    }

    /// The image `name` read with the pure-Rust reader, wherever the store is.
    pub async fn field_zarr3(&self, name: &str) -> Result<Arc<ResultField>, IoError> {
        let (spec, _) = self.spec(name)?;
        let field = Arc::new(ResultField::open(self.store.clone(), spec.clone()).await?);
        self.track(&spec, field.grid().levels);
        let mut opened = self.opened.lock().expect("the open images");
        opened.retain(|f| f.strong_count() > 0);
        opened.push(Arc::downgrade(&field));
        Ok(field)
    }

    /// Keep what the levels of image `spec` (of `levels` levels) hold up to date with the store.
    fn track(&self, spec: &ImageSpec, levels: u32) {
        let paths = spec
            .levels
            .clone()
            .unwrap_or_else(|| (0..levels).map(|l| l.to_string()).collect());
        let mut held = self.held.lock().expect("the images' levels");
        held.retain(|t| t.held.strong_count() > 0);
        held.push(Tracked {
            group: spec.group.clone(),
            paths,
            times: spec.outputs(),
            held: Arc::downgrade(&spec.held),
            film: spec.movie.as_ref().map(|m| Filmed {
                paths: (u32::from(m.level)..levels).map(|l| m.path(l)).collect(),
                ranges: Arc::downgrade(&m.ranges),
            }),
        });
    }

    /// The vessel pieces (`None`: the store has none).
    pub fn vessels(&self) -> Option<&Vessels> {
        self.vessels.as_ref()
    }

    /// Whether the store has time courses (`totals`).
    pub fn has_totals(&self) -> bool {
        self.has_totals
    }

    /// The time courses as written so far (`None`: the store has none).
    pub async fn totals(&self) -> Result<Option<Totals>, IoError> {
        if !self.has_totals {
            return Ok(None);
        }
        totals::read(self.store.as_ref()).await
    }

    /// Read the root attributes again, and the movie's: the times written since (true when
    /// there are more), seen by the images already open too, whose caches forget what was missing. A store
    /// made again since is no longer this one ([`DataError::MadeAgain`]): open it anew.
    pub async fn refresh(&self) -> Result<bool, IoError> {
        let (meta, provenance) = read_meta(self.store.as_ref()).await?;
        {
            let now = self.meta.read().expect("the root attributes");
            let ours = self.provenance.read().expect("the record");
            // a run into the same directory: another start time, whatever else is the same
            if meta.times != now.times
                || meta.grid != now.grid
                || matches!((started(&provenance), started(&ours)), (Some(now), Some(ours)) if now != ours)
            {
                return Err(DataError::MadeAgain.into());
            }
        }
        let written = written(self.store.as_ref(), &meta, &self.groups).await?;
        // the movie times written since: of the same movie
        let filmed = match &self.movie {
            Some(movie) => {
                let group = metadata(self.store.as_ref(), "movie").await?;
                match Movie::of_group(&group)? {
                    Some((now, filmed)) if now == *movie => filmed,
                    _ => return Err(DataError::MadeAgain.into()),
                }
            }
            None => 0,
        };
        if written < self.axis.outputs_written() || filmed < self.axis.movie_written() {
            return Err(DataError::MadeAgain.into());
        }
        // what the levels hold at the times written since, known before the times count as
        // written: a movie's values are made of its levels' ranges
        let tracked: Vec<_> = self.held.lock().expect("the images' levels").clone();
        for t in tracked {
            let Some(held) = t.held.upgrade() else {
                continue;
            };
            let mut levels = Vec::with_capacity(t.paths.len());
            for path in &t.paths {
                levels.push(metadata(self.store.as_ref(), &format!("{}/{path}", t.group)).await?);
            }
            *held.write().expect("the image's levels") = held::Held::from_levels(&levels, t.times);
            let Some((film, ranges)) = t.film.as_ref().and_then(|f| Some((f, f.ranges.upgrade()?)))
            else {
                continue;
            };
            let mut levels = Vec::with_capacity(film.paths.len());
            for path in &film.paths {
                levels.push(metadata(self.store.as_ref(), path).await?);
            }
            *ranges.write().expect("the movie's ranges") = movie::ranges_of(&levels);
        }
        let before = self.axis.set_written(written, filmed);
        *self.meta.write().expect("the root attributes") = meta;
        *self.provenance.write().expect("the record") = provenance;
        for field in self
            .opened
            .lock()
            .expect("the open images")
            .iter()
            .filter_map(Weak::upgrade)
        {
            field.forget_missing();
        }
        Ok(self.axis.written() > before)
    }
}

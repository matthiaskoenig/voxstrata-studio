//! The values of a result/4 store, read on demand and kept within a budget: a row of a field or
//! a cell value per output time (one chunk), a property whole, and the extents of each output
//! time as the store records them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use voxstrata_data::DataError;

use super::mesh::{check_shape, whole_f64};
use crate::IoError;
use crate::zarr3::{Array, Gates, Store};

/// The bytes of values a store keeps by default (float64).
pub const DEFAULT_VALUE_CACHE: usize = 256 << 20;

/// The values of a key at a time index (0 for fixed values).
type ValueId = (String, u32);

/// The values read with the tick of their last use.
type Entry = (Arc<[f64]>, u64);

/// The values read, least recently used out first, within a budget of bytes.
#[derive(Debug)]
struct ValueCache {
    entries: HashMap<ValueId, Entry>,
    tick: u64,
    bytes: usize,
    budget: usize,
}

impl ValueCache {
    fn new(budget: usize) -> ValueCache {
        ValueCache {
            entries: HashMap::new(),
            tick: 0,
            bytes: 0,
            budget,
        }
    }

    fn get(&mut self, key: &ValueId) -> Option<Arc<[f64]>> {
        self.tick += 1;
        let tick = self.tick;
        self.entries.get_mut(key).map(|(v, t)| {
            *t = tick;
            v.clone()
        })
    }

    fn insert(&mut self, key: ValueId, values: Arc<[f64]>) {
        let size = values.len() * 8;
        if size > self.budget {
            return;
        }
        self.tick += 1;
        self.bytes += size;
        if let Some((old, _)) = self.entries.insert(key, (values, self.tick)) {
            self.bytes -= old.len() * 8;
        }
        while self.bytes > self.budget {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(k, _)| k.clone())
                .expect("a value");
            if let Some((v, _)) = self.entries.remove(&oldest) {
                self.bytes -= v.len() * 8;
            }
        }
    }
}

/// An array of values: a row per output time (a field, a cell value) or one row (a property).
#[derive(Debug)]
pub(super) struct ValueArray {
    pub array: Array,
    pub timed: bool,
}

/// The smallest and the largest finite value of each output time of the arrays, by key.
pub(super) type Extents = HashMap<String, Vec<[f64; 2]>>;

/// The values of the variables of a store, by key ([`voxstrata_data::mesh::MeshVar::key`]).
#[derive(Debug)]
pub(super) struct Values {
    arrays: HashMap<String, ValueArray>,
    cache: Mutex<ValueCache>,
    /// The rows being read: a second reader of one waits for the first.
    reading: Gates<ValueId>,
    /// The extents of the timed arrays, as the store records them.
    extents: RwLock<Extents>,
    /// The extents of the fixed values read (the pressure, the properties).
    fixed: Mutex<HashMap<String, [f64; 2]>>,
}

/// The smallest and the largest finite value of `values`; `None` without one.
pub(super) fn extent_of(values: &[f64]) -> Option<[f64; 2]> {
    values
        .iter()
        .filter(|v| v.is_finite())
        .fold(None, |e: Option<[f64; 2]>, &v| {
            Some(e.map_or([v, v], |[lo, hi]| [lo.min(v), hi.max(v)]))
        })
}

/// The extents of the timed arrays `keys` of `store` (`extents/<key>`, `[T, 2]`), read whole.
pub(super) async fn read_extents(
    store: &dyn Store,
    keys: &[String],
    times: u64,
) -> Result<Extents, IoError> {
    let paths: Vec<String> = keys.iter().map(|k| format!("extents/{k}")).collect();
    let read = futures_util::future::join_all(paths.iter().map(|p| whole_f64(store, p))).await;
    let mut out = HashMap::with_capacity(keys.len());
    for ((key, path), read) in keys.iter().zip(&paths).zip(read) {
        let (whole, _) = read?;
        check_shape(path, &whole, Some(times), Some(2))?;
        let pairs = whole.values.as_chunks::<2>().0.iter().copied();
        out.insert(key.clone(), pairs.collect());
    }
    Ok(out)
}

impl Values {
    /// The values of `arrays` with the extents `extents`, keeping up to `budget` bytes.
    pub(super) fn new(
        arrays: HashMap<String, ValueArray>,
        extents: Extents,
        budget: usize,
    ) -> Values {
        Values {
            arrays,
            cache: Mutex::new(ValueCache::new(budget)),
            reading: Gates::default(),
            extents: RwLock::new(extents),
            fixed: Mutex::new(HashMap::new()),
        }
    }

    /// Keep up to `bytes` of values from now on (0: none), forgetting those kept.
    pub(super) fn set_budget(&self, bytes: usize) {
        *self.cache.lock().expect("the values") = ValueCache::new(bytes);
    }

    /// The extents the store records now.
    pub(super) fn set_extents(&self, extents: Extents) {
        *self.extents.write().expect("the extents") = extents;
    }

    /// The extent of fixed values `key` (the pressure, read with the mesh).
    pub(super) fn set_fixed_extent(&self, key: &str, values: &[f64]) {
        if let Some(e) = extent_of(values) {
            self.fixed
                .lock()
                .expect("the extents")
                .insert(key.to_owned(), e);
        }
    }

    /// The values of `key` at time index `time` (any time for fixed values), of the
    /// `written` leading times written.
    pub(super) async fn get(
        &self,
        store: &dyn Store,
        key: &str,
        time: u32,
        written: u32,
    ) -> Result<Arc<[f64]>, DataError> {
        let Some(values) = self.arrays.get(key) else {
            return Err(DataError::Metadata(format!(
                "the store has no values {key}"
            )));
        };
        let time = if values.timed {
            if time >= written {
                return Err(DataError::NotWritten);
            }
            time
        } else {
            0
        };
        let id = (key.to_owned(), time);
        if let Some(hit) = self.cache.lock().expect("the values").get(&id) {
            return Ok(hit);
        }
        let _gate = self.reading.enter(id.clone()).await;
        if let Some(hit) = self.cache.lock().expect("the values").get(&id) {
            return Ok(hit);
        }
        let shape = values.array.shape();
        let read: Arc<[f64]> = if shape.contains(&0) {
            Arc::from([])
        } else if values.timed {
            let t = u64::from(time);
            values
                .array
                .read_region_f64(store, &[t, 0], &[t + 1, shape[1]])
                .await?
                .into()
        } else {
            let read: Arc<[f64]> = values
                .array
                .read_region_f64(store, &[0], &[shape[0]])
                .await?
                .into();
            self.set_fixed_extent(key, &read);
            read
        };
        self.cache
            .lock()
            .expect("the values")
            .insert(id, read.clone());
        Ok(read)
    }

    /// The extent of `key` at time index `time`, or over the `written` leading times where
    /// `time` is `None`; for fixed values (once read), the same at every time.
    pub(super) fn extent(&self, key: &str, time: Option<u32>, written: u32) -> Option<[f64; 2]> {
        if let Some(e) = self.fixed.lock().expect("the extents").get(key) {
            return Some(*e);
        }
        let extents = self.extents.read().expect("the extents");
        let rows = extents.get(key)?;
        let finite = |e: &[f64; 2]| (e[0].is_finite() && e[1].is_finite()).then_some(*e);
        let written = (written as usize).min(rows.len());
        match time {
            Some(t) => rows[..written].get(t as usize).and_then(finite),
            None => rows[..written]
                .iter()
                .filter_map(finite)
                .reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])]),
        }
    }
}

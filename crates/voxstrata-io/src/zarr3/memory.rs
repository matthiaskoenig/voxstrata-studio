//! Keys held in memory as a [`Store`]: the store a run in the browser writes while it is read.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use super::{BoxFuture, ByteRange, Store};
use voxstrata_data::DataError;

/// A map of keys to their bytes, each with when it was set. Its clones share the map: a writer
/// inserts what a reader of a clone reads.
#[derive(Clone, Debug, Default)]
pub struct MemoryStore {
    keys: Arc<RwLock<Keys>>,
}

/// The keys, and the bytes of them all together, which nothing has to walk them for.
#[derive(Debug, Default)]
struct Keys {
    kept: HashMap<String, Kept>,
    bytes: u64,
}

/// The bytes of a key and when they were set, s since 1970-01-01 UTC.
type Kept = (Arc<[u8]>, f64);

/// Now, s since 1970-01-01 UTC.
fn now() -> f64 {
    #[cfg(target_arch = "wasm32")]
    {
        js_sys::Date::now() / 1000.0
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64())
    }
}

impl MemoryStore {
    /// A store of no keys.
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }

    /// Set the bytes of `key` (over what it held).
    pub fn insert(&self, key: &str, bytes: impl Into<Arc<[u8]>>) {
        let bytes = bytes.into();
        let mut keys = self.keys.write().expect("the keys");
        keys.bytes += bytes.len() as u64;
        if let Some((before, _)) = keys.kept.insert(key.to_owned(), (bytes, now())) {
            keys.bytes -= before.len() as u64;
        }
    }

    /// Remove `key`.
    pub fn remove(&self, key: &str) {
        let mut keys = self.keys.write().expect("the keys");
        if let Some((before, _)) = keys.kept.remove(key) {
            keys.bytes -= before.len() as u64;
        }
    }

    /// The bytes `key` holds now (none: no such key), read at once: what a writer of the store
    /// asks of what it wrote.
    pub fn bytes(&self, key: &str) -> Option<Arc<[u8]>> {
        self.keys
            .read()
            .expect("the keys")
            .kept
            .get(key)
            .map(|(bytes, _)| bytes.clone())
    }

    /// Every key and its bytes, in the order of the keys.
    pub fn entries(&self) -> Vec<(String, Arc<[u8]>)> {
        let mut entries: Vec<(String, Arc<[u8]>)> = self
            .keys
            .read()
            .expect("the keys")
            .kept
            .iter()
            .map(|(k, (bytes, _))| (k.clone(), bytes.clone()))
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries
    }

    /// The bytes of every key, together.
    pub fn size(&self) -> u64 {
        self.keys.read().expect("the keys").bytes
    }

    /// The bytes of `key` in `range`, read at once (none: no such key): what [`Store::get`]
    /// answers.
    pub fn read(&self, key: &str, range: ByteRange) -> Result<Option<Vec<u8>>, DataError> {
        let kept = self.keys.read().expect("the keys").kept.get(key).cloned();
        let Some((bytes, _)) = kept else {
            return Ok(None);
        };
        let size = bytes.len() as u64;
        let (start, len) = match range {
            ByteRange::All => (0, size),
            ByteRange::At { start, len } => (start, len),
            ByteRange::Suffix(n) => (size.saturating_sub(n), n.min(size)),
        };
        if start.saturating_add(len) > size {
            return Err(DataError::Store {
                what: key.to_owned(),
                message: format!("{len} bytes from {start} are past its {size} bytes"),
            });
        }
        Ok(Some(bytes[start as usize..(start + len) as usize].to_vec()))
    }
}

impl Store for MemoryStore {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(std::future::ready(self.read(key, range)))
    }

    fn modified<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<f64>, DataError>> {
        Box::pin(std::future::ready(Ok(self.set_at(key))))
    }
}

impl MemoryStore {
    /// When `key` was set, s since 1970-01-01 UTC (none: no such key): what
    /// [`Store::modified`] answers.
    pub fn set_at(&self, key: &str) -> Option<f64> {
        self.keys
            .read()
            .expect("the keys")
            .kept
            .get(key)
            .map(|(_, at)| *at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_follows_what_is_set_again_and_removed() {
        let store = MemoryStore::new();
        let walked = |store: &MemoryStore| {
            let entries = store.entries().into_iter();
            entries.map(|(_, bytes)| bytes.len() as u64).sum::<u64>()
        };
        for (key, bytes) in [("a", 5), ("b", 7), ("a", 2), ("a", 9), ("c", 0)] {
            store.clone().insert(key, vec![0; bytes]);
            assert_eq!(store.size(), walked(&store), "{key} {bytes}");
        }
        assert_eq!(store.size(), 16);
        store.remove("a");
        store.remove("nothing");
        assert_eq!((store.size(), walked(&store)), (7, 7));
    }
}

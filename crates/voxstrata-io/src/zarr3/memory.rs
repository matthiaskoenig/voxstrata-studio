//! Keys held in memory as a [`Store`]: the store a run in the browser writes while it is read.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use super::{BoxFuture, ByteRange, Store};
use voxstrata_data::DataError;

/// A map of keys to their bytes. Its clones share the map: a writer inserts what a reader of a
/// clone reads.
#[derive(Clone, Debug, Default)]
pub struct MemoryStore {
    keys: Arc<RwLock<HashMap<String, Arc<[u8]>>>>,
}

impl MemoryStore {
    /// A store of no keys.
    pub fn new() -> MemoryStore {
        MemoryStore::default()
    }

    /// Set the bytes of `key` (over what it held).
    pub fn insert(&self, key: &str, bytes: impl Into<Arc<[u8]>>) {
        self.keys
            .write()
            .expect("the keys")
            .insert(key.to_owned(), bytes.into());
    }

    /// Remove `key`.
    pub fn remove(&self, key: &str) {
        self.keys.write().expect("the keys").remove(key);
    }

    /// The bytes of `key` in `range`.
    fn read(&self, key: &str, range: ByteRange) -> Result<Option<Vec<u8>>, DataError> {
        let Some(bytes) = self.keys.read().expect("the keys").get(key).cloned() else {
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
}

//! The files of a directory as a [`Store`].

use std::fs::File;
use std::io::{Error, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use super::{BoxFuture, ByteRange, MAX_METADATA_BYTES, Store, too_large};
use voxstrata_data::DataError;

/// The most bytes of a file read whole: twice the largest chunk
/// ([`MAX_CHUNK_BYTES`](super::MAX_CHUNK_BYTES)).
const MAX_FILE_BYTES: u64 = 2 << 30;

/// A store in a directory: key `a/b` is the file `<root>/a/b`.
#[derive(Debug, Clone)]
pub struct FsStore {
    root: PathBuf,
}

/// The name of the file of `key`, without its folders.
fn name_of(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

impl FsStore {
    /// The store in `root`.
    pub fn new(root: impl Into<PathBuf>) -> FsStore {
        FsStore { root: root.into() }
    }

    /// The bytes of `key` in `range`, without a future.
    pub fn get_blocking(&self, key: &str) -> Result<Option<Vec<u8>>, DataError> {
        self.read(key, ByteRange::All)
    }

    /// The file of `key`, refused where it is outside the store.
    fn path(&self, key: &str) -> Result<PathBuf, DataError> {
        let relative = Path::new(key);
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(DataError::Metadata(format!(
                "the key {key} leaves the store"
            )));
        }
        Ok(self.root.join(relative))
    }

    /// When the file of `key` was last written (its modification time).
    fn modified_at(&self, key: &str) -> Result<Option<f64>, DataError> {
        let path = self.path(key)?;
        let error = |e: std::io::Error| DataError::Store {
            what: path.display().to_string(),
            message: e.to_string(),
        };
        let modified = match std::fs::metadata(&path) {
            Ok(m) => m.modified().map_err(error)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(error(e)),
        };
        Ok(Some(match modified.duration_since(std::time::UNIX_EPOCH) {
            Ok(after) => after.as_secs_f64(),
            Err(before) => -before.duration().as_secs_f64(),
        }))
    }

    fn read(&self, key: &str, range: ByteRange) -> Result<Option<Vec<u8>>, DataError> {
        // (those of Zarr v2 are named .zarray, .zattrs and .zgroup)
        let is_metadata = key.ends_with(".json") || name_of(key).starts_with(".z");
        let most = match is_metadata {
            true => MAX_METADATA_BYTES,
            false => MAX_FILE_BYTES,
        };
        self.read_most(key, range, most)
    }

    /// The bytes of `key` in `range`, of which all are at most `most`.
    fn read_most(
        &self,
        key: &str,
        range: ByteRange,
        most: u64,
    ) -> Result<Option<Vec<u8>>, DataError> {
        let path = self.path(key)?;
        let error = |e: std::io::Error| DataError::Store {
            what: path.display().to_string(),
            message: e.to_string(),
        };
        // (looked at before it is opened: that waits for ever at a pipe)
        match std::fs::metadata(&path) {
            Ok(there) if there.is_file() => {}
            Ok(_) => return Err(error(Error::other("it is no file"))),
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(error(e)),
        }
        let mut file = match File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(error(e)),
        };
        // (of the file that is open: another one may be in its place since)
        let there = file.metadata().map_err(error)?.len();
        let (start, len) = match range {
            ByteRange::All => {
                let mut out = Vec::new();
                let read = file.take(most + 1).read_to_end(&mut out);
                if read.map_err(error)? as u64 > most {
                    return Err(too_large(&path.display().to_string(), most));
                }
                return Ok(Some(out));
            }
            ByteRange::At { start, len } => {
                // (no room is made for what a store only says is there)
                if start.checked_add(len).is_none_or(|end| end > there) {
                    return Err(error(ErrorKind::UnexpectedEof.into()));
                }
                (start, len)
            }
            ByteRange::Suffix(n) => (there.saturating_sub(n), n.min(there)),
        };
        file.seek(SeekFrom::Start(start)).map_err(error)?;
        let mut out = vec![0u8; len as usize];
        file.read_exact(&mut out).map_err(error)?;
        Ok(Some(out))
    }
}

impl Store for FsStore {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(std::future::ready(self.read(key, range)))
    }

    fn whole<'a>(
        &'a self,
        key: &'a str,
        most: u64,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        Box::pin(std::future::ready(self.read_most(
            key,
            ByteRange::All,
            most,
        )))
    }

    fn local_dir(&self) -> Option<&Path> {
        Some(&self.root)
    }

    fn modified<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<f64>, DataError>> {
        Box::pin(std::future::ready(self.modified_at(key)))
    }
}

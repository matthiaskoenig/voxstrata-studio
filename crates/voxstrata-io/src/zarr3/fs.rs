//! The files of a directory as a [`Store`].

use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use super::{BoxFuture, ByteRange, Store};
use voxstrata_data::DataError;

/// A store in a directory: key `a/b` is the file `<root>/a/b`.
#[derive(Debug, Clone)]
pub struct FsStore {
    root: PathBuf,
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

    fn read(&self, key: &str, range: ByteRange) -> Result<Option<Vec<u8>>, DataError> {
        let relative = Path::new(key);
        if relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(DataError::Metadata(format!(
                "the key {key} leaves the store"
            )));
        }
        let path = self.root.join(relative);
        let error = |e: std::io::Error| DataError::Store {
            what: path.display().to_string(),
            message: e.to_string(),
        };
        let mut file = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(error(e)),
        };
        let (start, len) = match range {
            ByteRange::All => {
                let mut out = Vec::new();
                file.read_to_end(&mut out).map_err(error)?;
                return Ok(Some(out));
            }
            ByteRange::At { start, len } => (start, len),
            ByteRange::Suffix(n) => {
                let size = file.metadata().map_err(error)?.len();
                (size.saturating_sub(n), n.min(size))
            }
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

    fn local_dir(&self) -> Option<&Path> {
        Some(&self.root)
    }
}

//! An image of a result/5 store on this machine's disk read with zarrs (twice as fast on one
//! thread as the pure-Rust reader: M0, spike c), for the images of float32.

use std::path::Path;
use std::sync::Arc;

use voxstrata_data::DataError;
use voxstrata_data::volume::{BrickSource, assemble_brick};
use voxstrata_render::volume::{BrickKey, VolumeGrid};
use zarrs::array::{Array, ArraySubset};
use zarrs::filesystem::FilesystemStore;

use super::images::{Frame, ImageSpec, or_unit, widen};
use voxstrata_data::BoxFuture;

/// One image of a result store on disk, every level open.
pub struct ZarrField {
    spec: ImageSpec,
    grid: VolumeGrid,
    range: [f32; 2],
    levels: Vec<Array<FilesystemStore>>,
    /// The levels of the image in the movie, from the movie's finest level on (none: the store
    /// has no movie of it).
    film: Vec<Array<FilesystemStore>>,
}

impl std::fmt::Debug for ZarrField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZarrField")
            .field("name", &self.spec.name)
            .field("grid", &self.grid)
            .finish()
    }
}

fn store_error(what: &str, e: impl std::fmt::Display) -> DataError {
    DataError::Store {
        what: what.to_owned(),
        message: e.to_string(),
    }
}

/// Why zarrs could not read an array, by its cause: the store not answering, else its data
/// damaged (a chunk which does not decode or decodes to the wrong size, a file shorter than
/// its shard says; a decoder's failure is an IO error of its own, not the store's).
fn array_error(what: &str, e: zarrs::array::ArrayError) -> DataError {
    use zarrs::array::ArrayError;
    use zarrs::array::codec::api::CodecError;
    let storage = match &e {
        ArrayError::StorageError(s) | ArrayError::CodecError(CodecError::StorageError(s)) => s,
        _ => return DataError::Metadata(format!("{what}: {e}")),
    };
    if unanswered(storage) {
        store_error(what, e)
    } else {
        DataError::Metadata(format!("{what}: {e}"))
    }
}

/// Whether the store did not answer (a disk, a network), rather than answered with data which
/// is not what it says (cut short, of metadata which does not parse).
fn unanswered(e: &zarrs::storage::StorageError) -> bool {
    use zarrs::storage::StorageError;
    match e {
        StorageError::IOError(io) => io.kind() != std::io::ErrorKind::UnexpectedEof,
        StorageError::InvalidMetadata(..)
        | StorageError::MissingMetadata(_)
        | StorageError::InvalidByteRangeError(_) => false,
        _ => true,
    }
}

impl ZarrField {
    /// Open the image `spec` of the store in the directory `dir`.
    pub(crate) fn open(dir: &Path, spec: ImageSpec) -> Result<ZarrField, DataError> {
        let shown = dir.display().to_string();
        let storage = Arc::new(FilesystemStore::new(dir).map_err(|e| store_error(&shown, e))?);
        let mut levels = Vec::new();
        let open = |path: &str| Array::open(storage.clone(), &format!("/{}/{path}", spec.group));
        match &spec.levels {
            Some(paths) => {
                for path in paths {
                    levels.push(open(path).map_err(|e| store_error(&shown, e))?);
                }
            }
            None => {
                while levels.len() < super::MAX_LEVELS
                    && let Ok(array) = open(&levels.len().to_string())
                {
                    levels.push(array);
                }
            }
        }
        let metas = |levels: &[Array<FilesystemStore>]| -> Vec<serde_json::Value> {
            levels
                .iter()
                .map(|l| serde_json::json!({ "attributes": l.attributes() }))
                .collect()
        };
        *spec.held.write().expect("the image's levels") =
            super::held::Held::from_levels(&metas(&levels), spec.outputs());
        let mut film = Vec::new();
        if let Some(movie) = &spec.movie {
            for level in u32::from(movie.level)..levels.len() as u32 {
                let path = format!("/{}", movie.path(level));
                film.push(Array::open(storage.clone(), &path).map_err(|e| store_error(&shown, e))?);
            }
            *movie.ranges.write().expect("the movie's ranges") =
                super::movie::ranges_of(&metas(&film));
        }
        let Some(coarsest) = levels.last() else {
            return Err(DataError::Metadata(format!(
                "{shown} has no image {}",
                spec.name
            )));
        };
        // the range of the coarsest level at the first, middle and last output time written
        let shape = coarsest.shape().to_vec();
        let mut range = [f32::INFINITY, f32::NEG_INFINITY];
        for t in spec.range_times() {
            let lead = ImageSpec::lead(spec.at_output(t));
            let mut ranges: Vec<_> = lead.into_iter().map(|t| t..t + 1).collect();
            ranges.extend(shape[shape.len() - 3..].iter().map(|&n| 0..n));
            let values: Vec<f32> = coarsest
                .retrieve_array_subset(&ArraySubset::new_with_ranges(&ranges))
                .map_err(|e| array_error(&format!("{shown} {}", spec.name), e))?;
            widen(&mut range, &values);
        }
        Ok(ZarrField {
            grid: spec.grid(levels.len()),
            range: or_unit(range),
            spec,
            levels,
            film,
        })
    }

    /// The voxels in `[lo, hi)` (x, y, z) of `level` at time index `time`, z slowest: the
    /// image's own, or the movie's made floats again ([`ImageSpec::frame`]).
    fn region(
        &self,
        time: u32,
        level: u8,
        lo: [u32; 3],
        hi: [u32; 3],
    ) -> Result<Vec<f32>, DataError> {
        let frame = self.spec.frame(time, level)?;
        let missing = || DataError::Metadata(format!("{} has no level {level}", self.spec.name));
        let failed = |e| array_error(&format!("{} level {level} time {time}", self.spec.name), e);
        let mut ranges: Vec<_> = ImageSpec::lead(frame)
            .into_iter()
            .map(|t| t..t + 1)
            .collect();
        ranges.extend([2, 1, 0].map(|a| u64::from(lo[a])..u64::from(hi[a])));
        let subset = ArraySubset::new_with_ranges(&ranges);
        let (Frame::Movie { range, .. }, Some(movie)) = (frame, &self.spec.movie) else {
            let array = self.levels.get(usize::from(level)).ok_or_else(missing)?;
            return array
                .retrieve_array_subset::<Vec<f32>>(&subset)
                .map_err(failed);
        };
        let array = usize::from(level)
            .checked_sub(usize::from(movie.level))
            .and_then(|l| self.film.get(l))
            .ok_or_else(missing)?;
        Ok(if movie.bits == 8 {
            let stored: Vec<u8> = array.retrieve_array_subset(&subset).map_err(failed)?;
            movie.values(stored.into_iter().map(u32::from), range)
        } else {
            let stored: Vec<u16> = array.retrieve_array_subset(&subset).map_err(failed)?;
            movie.values(stored.into_iter().map(u32::from), range)
        })
    }
}

impl BrickSource for ZarrField {
    fn grid(&self) -> VolumeGrid {
        self.grid
    }

    fn times(&self) -> u32 {
        self.spec.times()
    }

    fn written(&self) -> u32 {
        self.spec.written()
    }

    fn finest_level(&self, time: u32) -> u8 {
        self.spec.finest_level(time)
    }

    fn extent_at(&self, time: u32) -> Option<[f32; 2]> {
        self.spec.extent_at(time)
    }

    fn value_range(&self) -> [f32; 2] {
        self.spec.extent_written().unwrap_or(self.range)
    }

    fn time_values(&self) -> Vec<f64> {
        self.spec.time_values()
    }

    fn time_unit(&self) -> String {
        self.spec.time_unit()
    }

    fn units(&self) -> String {
        self.spec.units.clone()
    }

    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        assemble_brick(&self.grid, key, |lo, hi| {
            self.region(key.time, key.level, lo, hi)
        })
    }

    fn sample(
        &self,
        time: u32,
        level: u8,
        voxel: [u32; 3],
    ) -> BoxFuture<'_, Result<Option<f32>, DataError>> {
        let v = self
            .region(time, level, voxel, voxel.map(|v| v + 1))
            .map(|v| (!v[0].is_nan()).then_some(v[0]));
        Box::pin(std::future::ready(v))
    }
}

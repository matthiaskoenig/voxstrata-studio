//! An image of a result/5 store read with the pure-Rust Zarr reader ([`crate::zarr3`]), from any
//! [`Store`]: a directory natively, `voxstrata serve` in the browser.

use std::sync::Arc;

use voxstrata_data::volume::{BrickSource, assemble_brick, brick_region};
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_render::volume::{BrickKey, VolumeGrid};

use super::images::{Frame, ImageSpec, or_unit, widen};
use crate::zarr3::{Array, Store, metadata};

/// One image of a result store, every level open.
pub struct ResultField {
    spec: ImageSpec,
    grid: VolumeGrid,
    range: [f32; 2],
    levels: Vec<Array>,
    /// The levels of the image in the movie, from the movie's finest level on (none: the store
    /// has no movie of it).
    film: Vec<Array>,
    store: Arc<dyn Store>,
}

impl std::fmt::Debug for ResultField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResultField")
            .field("name", &self.spec.name)
            .field("grid", &self.grid)
            .finish()
    }
}

impl ResultField {
    /// Open the image `spec` of `store`.
    pub(crate) async fn open(
        store: Arc<dyn Store>,
        spec: ImageSpec,
    ) -> Result<ResultField, DataError> {
        // the levels the OME multiscales list; without them, 0, 1, ... until one is missing (a
        // request that fails, a 404 in a browser's console)
        let mut levels = Vec::new();
        let mut metas = Vec::new();
        match &spec.levels {
            Some(paths) => {
                for path in paths {
                    let path = format!("{}/{path}", spec.group);
                    let meta = metadata(store.as_ref(), &path).await?;
                    levels.push(Array::from_metadata(&path, &meta)?);
                    metas.push(meta);
                }
            }
            // (each level halves the one before: more than these there cannot be, and a host
            // which answers every path is not asked for ever)
            None => {
                while levels.len() < super::MAX_LEVELS {
                    let path = format!("{}/{}", spec.group, levels.len());
                    let Ok(meta) = metadata(store.as_ref(), &path).await else {
                        break;
                    };
                    let Ok(array) = Array::from_metadata(&path, &meta) else {
                        break;
                    };
                    levels.push(array);
                    metas.push(meta);
                }
            }
        }
        *spec.held.write().expect("the image's levels") =
            super::held::Held::from_levels(&metas, spec.outputs());
        let mut film = Vec::new();
        if let Some(movie) = &spec.movie {
            let mut metas = Vec::new();
            for level in u32::from(movie.level)..levels.len() as u32 {
                let path = movie.path(level);
                let meta = metadata(store.as_ref(), &path).await?;
                film.push(Array::from_metadata(&path, &meta)?);
                metas.push(meta);
            }
            *movie.ranges.write().expect("the movie's ranges") = super::movie::ranges_of(&metas);
        }
        let Some(coarsest) = levels.last() else {
            return Err(DataError::Metadata(format!(
                "the store has no image {}",
                spec.name
            )));
        };
        // the range of the coarsest level at the first, middle and last output time written
        let shape = coarsest.shape().to_vec();
        let mut range = [f32::INFINITY, f32::NEG_INFINITY];
        for t in spec.range_times() {
            let mut lo = ImageSpec::lead(spec.at_output(t));
            let mut hi: Vec<u64> = lo.iter().map(|t| t + 1).collect();
            let space = shape.len() - 3;
            lo.extend([0, 0, 0]);
            hi.extend(&shape[space..]);
            widen(
                &mut range,
                &coarsest.read_region(store.as_ref(), &lo, &hi).await?,
            );
        }
        Ok(ResultField {
            grid: spec.grid(levels.len()),
            range: or_unit(range),
            spec,
            levels,
            film,
            store,
        })
    }

    /// Empty the decoded-chunk caches and keep up to `bytes` per level from now on.
    pub fn set_chunk_cache(&self, bytes: usize) {
        for level in self.levels.iter().chain(&self.film) {
            level.set_chunk_cache(bytes);
        }
    }

    /// Keep up to `bytes` of shard indices per level.
    pub fn set_index_cache(&self, bytes: usize) {
        for level in self.levels.iter().chain(&self.film) {
            level.set_index_cache(bytes);
        }
    }

    /// The bytes of decoded chunks and shard indices kept, over the levels.
    pub fn cache_bytes(&self) -> usize {
        let levels = self.levels.iter().chain(&self.film);
        levels.map(|l| l.cache_bytes()).sum()
    }

    /// Forget the chunks and shard indices read as missing (the store grew).
    pub(crate) fn forget_missing(&self) {
        for level in self.levels.iter().chain(&self.film) {
            level.forget_missing();
        }
    }

    /// The voxels in `[lo, hi)` (x, y, z) of `level` at time index `time`, z slowest: the
    /// image's own, or the movie's made floats again ([`ImageSpec::frame`]).
    async fn region(
        &self,
        time: u32,
        level: u8,
        lo: [u32; 3],
        hi: [u32; 3],
    ) -> Result<Vec<f32>, DataError> {
        let frame = self.spec.frame(time, level)?;
        let array = match (frame, &self.spec.movie) {
            (Frame::Movie { .. }, Some(movie)) => usize::from(level)
                .checked_sub(usize::from(movie.level))
                .and_then(|l| self.film.get(l)),
            _ => self.levels.get(usize::from(level)),
        };
        let array = array.ok_or_else(|| {
            DataError::Metadata(format!("{} has no level {level}", self.spec.name))
        })?;
        let mut from = ImageSpec::lead(frame);
        let mut to: Vec<u64> = from.iter().map(|t| t + 1).collect();
        from.extend([lo[2], lo[1], lo[0]].map(u64::from));
        to.extend([hi[2], hi[1], hi[0]].map(u64::from));
        let values = array.read_region(self.store.as_ref(), &from, &to).await?;
        Ok(match (frame, &self.spec.movie) {
            // (the integers of 8 and 16 bits are read as the floats they are, exactly)
            (Frame::Movie { range, .. }, Some(movie)) => {
                movie.values(values.into_iter().map(|q| q as u32), range)
            }
            _ => values,
        })
    }

    async fn read_brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        let (lo, hi) = brick_region(&self.grid, key);
        let region = self.region(key.time, key.level, lo, hi).await?;
        assemble_brick(&self.grid, key, |_, _| Ok(region))
    }
}

impl BrickSource for ResultField {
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

    fn time_values(&self) -> Vec<f64> {
        self.spec.time_values()
    }

    fn time_unit(&self) -> String {
        self.spec.time_unit()
    }

    fn units(&self) -> String {
        self.spec.units.clone()
    }

    fn value_range(&self) -> [f32; 2] {
        self.spec.extent_written().unwrap_or(self.range)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        pollster::block_on(self.read_brick(key))
    }

    #[cfg(target_arch = "wasm32")]
    fn brick(&self, _key: BrickKey) -> Result<Vec<f32>, DataError> {
        Err(DataError::Metadata(
            "in the browser bricks are read with brick_async".into(),
        ))
    }

    fn brick_async(&self, key: BrickKey) -> BoxFuture<'_, Result<Vec<f32>, DataError>> {
        Box::pin(self.read_brick(key))
    }

    fn sample(
        &self,
        time: u32,
        level: u8,
        voxel: [u32; 3],
    ) -> BoxFuture<'_, Result<Option<f32>, DataError>> {
        Box::pin(async move {
            let v = self
                .region(time, level, voxel, voxel.map(|v| v + 1))
                .await?[0];
            Ok((!v.is_nan()).then_some(v))
        })
    }
}

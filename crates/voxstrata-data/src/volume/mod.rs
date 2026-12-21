//! Volume sources: multiscale scalar fields cut into the bricks the renderer streams.
//!
//! A source knows its grid and hands out bricks of [`BRICK`]^3 texels (x fastest): the
//! [`CORE`]^3 voxels of the brick plus a one-voxel apron, repeated at the edge of the grid
//! ([`assemble_brick`]). Sources are shared across fetch threads.

mod synthetic;

pub use synthetic::Synthetic;

use voxstrata_render::volume::{BRICK, Brick, BrickKey, CORE, VolumeGrid};

use crate::{BoxFuture, DataError};

/// A multiscale scalar field over time, read brick by brick.
pub trait BrickSource: Send + Sync {
    /// The grid of the field.
    fn grid(&self) -> VolumeGrid;
    /// The number of output times.
    fn times(&self) -> u32;
    /// The number of leading output times written (all of them but in a store still being
    /// written): a brick of a later time is [`DataError::NotWritten`].
    fn written(&self) -> u32 {
        self.times()
    }
    /// The finest level written at time index `time`: a store may hold its finest levels at
    /// some output times only (the engine's large grids), the coarser ones at every time. A
    /// view draws, and a probe reads, no level finer than it. Default 0.
    fn finest_level(&self, time: u32) -> u8 {
        let _ = time;
        0
    }
    /// The extent of the values at time index `time`, as the source records it (the colour
    /// range's "this time"); none where it records none.
    fn extent_at(&self, time: u32) -> Option<[f32; 2]> {
        let _ = time;
        None
    }
    /// The output times in the source's time unit (default: their indices).
    fn time_values(&self) -> Vec<f64> {
        (0..self.times()).map(f64::from).collect()
    }
    /// The time unit ("s"; default none).
    fn time_unit(&self) -> String {
        String::new()
    }
    /// The unit of the values ("mM"; default none).
    fn units(&self) -> String {
        String::new()
    }
    /// Whether the bricks are the field resampled from another discretization (a mesh's): a
    /// value read of them is a picture's, not the store's own, and the probe says so. Default
    /// false.
    fn resampled(&self) -> bool {
        false
    }
    /// The values the field takes (for the default colour range).
    fn value_range(&self) -> [f32; 2];
    /// Brick `key`: [`BRICK`]^3 texels, x fastest, core plus apron.
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError>;
    /// Brick `key` without blocking (the browser, where reads are fetches): by default
    /// [`BrickSource::brick`].
    fn brick_async(&self, key: BrickKey) -> BoxFuture<'_, Result<Vec<f32>, DataError>> {
        Box::pin(std::future::ready(self.brick(key)))
    }
    /// Brick `key` as the atlas takes it, with its guide ([`Brick::new`]), without blocking:
    /// made where the read runs (a loader's thread, a worker), never on the thread drawing the
    /// frames. By default [`BrickSource::brick_async`]'s texels, their guide made here; a source
    /// whose bricks are made elsewhere (a mesh worker) brings the guide made there.
    fn brick_made(&self, key: BrickKey) -> BoxFuture<'_, Result<Brick, DataError>> {
        Box::pin(async move { self.brick_async(key).await.map(Brick::new) })
    }
    /// The value at point `point` (um), in voxel `voxel` of `level`, at time index `time`: by
    /// default the voxel's ([`BrickSource::sample`]); a source whose bricks are resampled from
    /// another discretization reads that at the point itself.
    fn sample_at(
        &self,
        time: u32,
        level: u8,
        voxel: [u32; 3],
        point: [f64; 3],
    ) -> BoxFuture<'_, Result<Option<f32>, DataError>> {
        let _ = point;
        self.sample(time, level, voxel)
    }
    /// The value of voxel `voxel` (x, y, z) of `level` at time index `time`, as stored (float32);
    /// `None` where it has none (NaN: outside the field's phase, a lumen). By default read from
    /// the brick holding it.
    fn sample(
        &self,
        time: u32,
        level: u8,
        voxel: [u32; 3],
    ) -> BoxFuture<'_, Result<Option<f32>, DataError>> {
        let key = BrickKey {
            time,
            level,
            brick: voxel.map(|v| v / CORE),
        };
        let [i, j, k] = [0, 1, 2].map(|a| voxel[a] % CORE + 1);
        Box::pin(async move {
            let brick = self.brick_async(key).await?;
            let v = brick[(i + BRICK * (j + BRICK * k)) as usize];
            Ok((!v.is_nan()).then_some(v))
        })
    }
}

/// The voxels of brick `key` that [`assemble_brick`] reads: `[lo, hi)` per axis, x first.
pub fn brick_region(grid: &VolumeGrid, key: BrickKey) -> ([u32; 3], [u32; 3]) {
    let dims = grid.level_dims(key.level.into());
    let start = key.brick.map(|b| b * CORE);
    let lo = [0, 1, 2].map(|a| start[a].saturating_sub(1).min(dims[a] - 1));
    let hi = [0, 1, 2].map(|a| (start[a] + BRICK - 1).min(dims[a]));
    (lo, hi)
}

/// The texels of brick `key` of `grid` from `fetch`, which reads the voxels of the brick's level
/// in `[lo, hi)` per axis (x fastest). The apron repeats the voxels at the edge of the grid.
pub fn assemble_brick(
    grid: &VolumeGrid,
    key: BrickKey,
    fetch: impl FnOnce([u32; 3], [u32; 3]) -> Result<Vec<f32>, DataError>,
) -> Result<Vec<f32>, DataError> {
    let dims = grid.level_dims(key.level.into());
    let start = key.brick.map(|b| b * CORE);
    let (lo, hi) = brick_region(grid, key);
    let region = fetch(lo, hi)?;
    let n = [0, 1, 2].map(|a| (hi[a] - lo[a]) as usize);
    if region.len() != n[0] * n[1] * n[2] {
        return Err(DataError::Metadata(format!(
            "a region of {n:?} voxels came back as {} values",
            region.len()
        )));
    }
    // the region voxel holding texel t along axis a
    let index = |a: usize, t: u32| {
        let v = (i64::from(start[a]) + i64::from(t) - 1).clamp(0, i64::from(dims[a]) - 1) as u32;
        (v - lo[a]) as usize
    };
    let columns: Vec<usize> = (0..BRICK).map(|i| index(0, i)).collect();
    let mut out = Vec::with_capacity((BRICK * BRICK * BRICK) as usize);
    for k in 0..BRICK {
        let z = index(2, k);
        for j in 0..BRICK {
            let row = (z * n[1] + index(1, j)) * n[0];
            out.extend(columns.iter().map(|&x| region[row + x]));
        }
    }
    Ok(out)
}

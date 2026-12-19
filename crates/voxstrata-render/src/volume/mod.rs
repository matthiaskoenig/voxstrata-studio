//! Volumes: multiscale grids streamed as bricks into a GPU atlas.
//!
//! A volume is a grid of voxels at several levels, each level halving the previous one (rounding
//! up), as OME-Zarr pyramids are. The GPU holds bricks of [`BRICK`]^3 texels: [`CORE`]^3 voxels
//! of one level plus a one-voxel apron on every side, so linear filtering never reads across a
//! brick. Which bricks a view needs comes from [`select_bricks`] (screen-space error: the level
//! whose voxel is about one pixel); the atlas slots are reused least recently used first
//! ([`SlotAllocator`]). The renderer never reads files: the host fetches the bricks it is asked
//! for and uploads them.

pub(crate) mod gpu;
mod residency;

pub use residency::{Allocation, SlotAllocator, select_bricks};

use glam::Vec3;

/// Texels per axis of a GPU brick (core plus apron).
pub const BRICK: u32 = 64;
/// Voxels per axis of a brick's core.
pub const CORE: u32 = BRICK - 2;

/// The geometry of a multiscale volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VolumeGrid {
    /// Voxels per axis (x, y, z) at level 0.
    pub dims: [u32; 3],
    /// Number of levels (level 0 the finest).
    pub levels: u32,
    /// Edge of a level-0 voxel in world units.
    pub voxel_size: f32,
    /// World position of the lower corner of voxel (0, 0, 0).
    pub origin: Vec3,
}

/// A brick of a volume at one time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BrickKey {
    /// The output time (index).
    pub time: u32,
    /// The level (0 the finest).
    pub level: u8,
    /// The brick's index per axis (x, y, z) in its level.
    pub brick: [u32; 3],
}

impl BrickKey {
    /// The brick of the next coarser level that contains this one.
    pub fn parent(&self) -> BrickKey {
        BrickKey {
            time: self.time,
            level: self.level + 1,
            brick: self.brick.map(|b| b / 2),
        }
    }
}

impl VolumeGrid {
    /// Voxels per axis at `level`.
    pub fn level_dims(&self, level: u32) -> [u32; 3] {
        self.dims.map(|d| d.div_ceil(1 << level).max(1))
    }

    /// Bricks per axis at `level`.
    pub fn bricks(&self, level: u32) -> [u32; 3] {
        self.level_dims(level).map(|d| d.div_ceil(CORE))
    }

    /// Edge of a voxel of `level` in world units.
    pub fn voxel_size_at(&self, level: u32) -> f32 {
        self.voxel_size * (1u32 << level) as f32
    }

    /// The number of bricks over all levels: the length of the page table.
    pub fn page_count(&self) -> u32 {
        (0..self.levels)
            .map(|l| self.bricks(l).iter().product::<u32>())
            .sum()
    }

    /// The first page of `level`.
    pub fn level_offset(&self, level: u32) -> u32 {
        (0..level)
            .map(|l| self.bricks(l).iter().product::<u32>())
            .sum()
    }

    /// The page of brick `brick` of `level` (x fastest).
    pub fn page_index(&self, level: u8, brick: [u32; 3]) -> u32 {
        let [bx, by, _] = self.bricks(level.into());
        self.level_offset(level.into()) + brick[0] + bx * (brick[1] + by * brick[2])
    }

    /// The voxels of `level` a brick's core covers: `[lo, hi)` per axis, clipped to the grid.
    pub fn brick_core_voxels(&self, level: u8, brick: [u32; 3]) -> ([u32; 3], [u32; 3]) {
        let dims = self.level_dims(level.into());
        let lo = [0, 1, 2].map(|a| (brick[a] * CORE).min(dims[a]));
        let hi = [0, 1, 2].map(|a| ((brick[a] + 1) * CORE).min(dims[a]));
        (lo, hi)
    }

    /// World bounds of a brick's core.
    pub fn brick_bounds(&self, level: u8, brick: [u32; 3]) -> (Vec3, Vec3) {
        let (lo, hi) = self.brick_core_voxels(level, brick);
        let s = self.voxel_size_at(level.into());
        (
            self.origin + Vec3::from(lo.map(|v| v as f32)) * s,
            self.origin + Vec3::from(hi.map(|v| v as f32)) * s,
        )
    }

    /// World bounds of the whole volume.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        (
            self.origin,
            self.origin + Vec3::from(self.dims.map(|d| d as f32)) * self.voxel_size,
        )
    }
}

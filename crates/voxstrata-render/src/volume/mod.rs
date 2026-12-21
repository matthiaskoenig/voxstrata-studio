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

pub use gpu::{Brick, BrickGuide, guides_built_here};
pub use residency::{Allocation, SlotAllocator, select_bricks};

use glam::Vec3;

/// Texels per axis of a GPU brick (core plus apron).
pub const BRICK: u32 = 64;
/// Voxels per axis of a brick's core.
pub const CORE: u32 = BRICK - 2;

/// The geometry of a multiscale volume.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct VolumeGrid {
    /// Voxels per axis (x, y, z) at level 0.
    pub dims: [u32; 3],
    /// Number of levels (level 0 the finest).
    pub levels: u32,
    /// Edge of a level-0 voxel in world units.
    pub voxel_size: f32,
    /// World position of the lower corner of voxel (0, 0, 0).
    pub origin: Vec3,
    /// The value subtracted before a brick becomes half floats on the GPU (see
    /// [`VolumeGrid::with_values`]).
    pub value_offset: f32,
    /// The factor applied after the offset: texel = (v - offset) * scale.
    pub value_scale: f32,
}

/// A brick of a volume at one time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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

/// The most levels the volume passes address (their uniforms hold a row per level).
pub const MAX_LEVELS: u32 = 16;

/// The bytes of a page in the largest of a volume's page tables (its bricks' value ranges).
const PAGE_BYTES: u64 = 8;

/// What a device holds of a volume's grid: the pages its tables may have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct VolumeLimits {
    /// The most pages (bricks over all levels) a page table holds: those a storage buffer
    /// binds.
    pub max_pages: u64,
    /// The bytes a storage buffer binds.
    pub binding_bytes: u64,
}

impl VolumeLimits {
    /// The limits of a device of `limits`.
    pub fn of(limits: &wgpu::Limits) -> VolumeLimits {
        let binding_bytes = limits
            .max_storage_buffer_binding_size
            .min(limits.max_buffer_size);
        VolumeLimits {
            max_pages: binding_bytes / PAGE_BYTES,
            binding_bytes,
        }
    }
}

impl Default for VolumeLimits {
    /// The limits every WebGPU device has.
    fn default() -> VolumeLimits {
        VolumeLimits::of(&wgpu::Limits::default())
    }
}

/// Why a grid is not drawn (as a clause: "it has 21 levels, ...").
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum VolumeRefused {
    /// More levels than the volume passes address ([`MAX_LEVELS`], a limit of the passes, not
    /// of the device).
    #[error("it has {levels} levels, and the volume passes address at most {MAX_LEVELS}")]
    Levels {
        /// The grid's levels.
        levels: u32,
    },
    /// More bricks than a page table on this device holds.
    #[error(
        "its {pages} bricks need page tables of more than the {} MiB a buffer of this device binds",
        binding_bytes >> 20
    )]
    Pages {
        /// The bricks over all levels.
        pages: u64,
        /// The bytes a buffer binds.
        binding_bytes: u64,
    },
}

/// The largest finite half float.
const HALF_MAX: f32 = 65504.0;

/// Where the values of a volume's extent go in half floats: the largest distance from the
/// offset becomes 2^12, so that values reach 16 times past the extent before they saturate and
/// half floats keep their relative precision down to 2^-26 of the extent (about 8 decades).
const VALUE_TOP: f32 = 4096.0;

impl VolumeGrid {
    /// A grid whose values go to the GPU as they are.
    pub fn new(dims: [u32; 3], levels: u32, voxel_size: f32, origin: Vec3) -> VolumeGrid {
        VolumeGrid {
            dims,
            levels,
            voxel_size,
            origin,
            value_offset: 0.0,
            value_scale: 1.0,
        }
    }

    /// The grid with its values normalised for half floats from their extent `[lo, hi]` (the
    /// store's): measured from the end of the extent nearer 0 where it lies on one side of 0 (a
    /// fraction of 0.80 to 0.82, a pressure of 1e6 Pa varying by 10 Pa), else from 0; scaled by
    /// a power of two so the extent's far end lies near 2^12. A value's error is then a part of
    /// its distance from that end, at most of the value itself, so log scales keep the precision
    /// of small values too. A missing or non-finite extent keeps the values as they are.
    pub fn with_values(self, [lo, hi]: [f32; 2]) -> VolumeGrid {
        if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
            return self;
        }
        let offset = if lo > 0.0 {
            lo
        } else if hi < 0.0 {
            hi
        } else {
            0.0
        };
        let reach = (lo - offset).abs().max((hi - offset).abs());
        if reach == 0.0 || !reach.is_normal() {
            return VolumeGrid {
                value_offset: offset,
                value_scale: 1.0,
                ..self
            };
        }
        let scale = (VALUE_TOP / reach).log2().floor().exp2();
        VolumeGrid {
            value_offset: offset,
            value_scale: if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            },
            ..self
        }
    }

    /// Whether the values of extent `[lo, hi]` keep their colours in this grid's half floats:
    /// none is clamped, and the normalisation is no more than 16 times coarser than the
    /// extent's own ([`VolumeGrid::with_values`]).
    pub fn holds_values(&self, [lo, hi]: [f32; 2]) -> bool {
        if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
            return true;
        }
        let own = self.with_values([lo, hi]);
        [lo, hi]
            .iter()
            .all(|&v| ((v - self.value_offset) * self.value_scale).abs() < HALF_MAX)
            && own.value_scale <= 16.0 * self.value_scale
    }

    /// The texel of value `v`: normalised, and within the half floats' finite range (NaN stays
    /// NaN, no value).
    pub fn texel(&self, v: f32) -> f32 {
        ((v - self.value_offset) * self.value_scale).clamp(-HALF_MAX, HALF_MAX)
    }

    /// Why a device of `limits` cannot draw the grid; none where it can.
    pub fn refusal(&self, limits: &VolumeLimits) -> Option<VolumeRefused> {
        if self.levels > MAX_LEVELS {
            return Some(VolumeRefused::Levels {
                levels: self.levels,
            });
        }
        let pages: u128 = (0..self.levels)
            .map(|l| {
                self.bricks(l)
                    .iter()
                    .map(|&b| u128::from(b))
                    .product::<u128>()
            })
            .sum();
        (pages > u128::from(limits.max_pages) || pages > u128::from(u32::MAX)).then(|| {
            VolumeRefused::Pages {
                pages: u64::try_from(pages).unwrap_or(u64::MAX),
                binding_bytes: limits.binding_bytes,
            }
        })
    }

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

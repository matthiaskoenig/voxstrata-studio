//! The values of a field on a slice's plane, read on the CPU from the bricks crossing it at a
//! level: what pressure lines and flow arrows are made of.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_render::Axis;
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};

/// The most voxels of a plane read for its lines and arrows: a finer level is read where its
/// plane holds no more.
pub const MAX_PLANE_VOXELS: u64 = 1 << 18;

/// A field's values on a plane: `width` x `height` voxels (the plane's first axis fastest), the
/// first at `origin_um` (its centre on the plane), the next along each in-plane axis
/// `step_um` apart. NaN where the field has no value.
#[derive(Clone, Debug, PartialEq)]
pub struct SliceValues {
    /// The values, row by row.
    pub values: Vec<f32>,
    /// Voxels along the plane's first axis.
    pub width: u32,
    /// Voxels along its second.
    pub height: u32,
    /// Where the first voxel's centre meets the plane (um).
    pub origin_um: [f64; 3],
    /// The step from a voxel to the next along each in-plane axis (um).
    pub step_um: [[f64; 3]; 2],
}

impl SliceValues {
    /// The value of voxel (`i`, `j`).
    pub fn value(&self, i: u32, j: u32) -> f32 {
        self.values[(i + self.width * j) as usize]
    }

    /// The point at (`x`, `y`) in voxels from the first voxel's centre.
    pub fn point(&self, x: f64, y: f64) -> Vec3 {
        let [o, a, b] = [self.origin_um, self.step_um[0], self.step_um[1]];
        Vec3::from([0, 1, 2].map(|k| (o[k] + x * a[k] + y * b[k]) as f32))
    }

    /// The length of a step along each in-plane axis (um).
    pub fn steps(&self) -> [f64; 2] {
        self.step_um
            .map(|s| (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt())
    }

    /// The unit vectors of the in-plane axes.
    pub fn axes(&self) -> [Vec3; 2] {
        self.step_um
            .map(|s| Vec3::from(s.map(|v| v as f32)).normalize_or_zero())
    }

    /// The voxel holding the point `p` of the plane (its in-plane coordinates); none off it.
    pub fn voxel_at(&self, p: Vec3) -> Option<(u32, u32)> {
        let [x, y] = self.coordinates(p);
        let (i, j) = ((x + 0.5).floor(), (y + 0.5).floor());
        (i >= 0.0 && j >= 0.0 && i < f64::from(self.width) && j < f64::from(self.height))
            .then_some((i as u32, j as u32))
    }

    /// The coordinates of `p` on the plane in voxels from the first voxel's centre.
    pub fn coordinates(&self, p: Vec3) -> [f64; 2] {
        let d = [0, 1, 2].map(|k| f64::from(p[k]) - self.origin_um[k]);
        self.step_um.map(|s| {
            let n = s[0] * s[0] + s[1] * s[1] + s[2] * s[2];
            (d[0] * s[0] + d[1] * s[1] + d[2] * s[2]) / n
        })
    }
}

/// The three components of a vector field on a plane.
#[derive(Clone, Debug, PartialEq)]
pub struct SliceValues3 {
    /// Along x.
    pub x: SliceValues,
    /// Along y.
    pub y: SliceValues,
    /// Along z.
    pub z: SliceValues,
}

impl SliceValues3 {
    /// The vector at voxel (`i`, `j`).
    pub fn vector(&self, i: u32, j: u32) -> Vec3 {
        Vec3::new(self.x.value(i, j), self.y.value(i, j), self.z.value(i, j))
    }
}

/// The level whose plane across `axis` holds no more than [`MAX_PLANE_VOXELS`], from `ideal`
/// on.
pub fn flow_level(grid: &VolumeGrid, axis: Axis, ideal: u8) -> u8 {
    let top = grid.levels.saturating_sub(1) as u8;
    let mut level = ideal.min(top);
    let [u, v] = axis.in_plane();
    while level < top {
        let dims = grid.level_dims(level.into());
        if u64::from(dims[u]) * u64::from(dims[v]) <= MAX_PLANE_VOXELS {
            break;
        }
        level += 1;
    }
    level
}

/// The values of `source` at time index `time` on the plane across `axis` at `position_um`, from
/// the voxels of `level` it crosses (the plane's axes in increasing order: x and y across z, y
/// and z across x).
pub async fn read_slice(
    source: &dyn BrickSource,
    time: u32,
    level: u8,
    axis: Axis,
    position_um: f64,
) -> Result<SliceValues, DataError> {
    let grid = source.grid();
    let dims = grid.level_dims(level.into());
    let size = f64::from(grid.voxel_size_at(level.into()));
    let origin = grid.origin;
    let a = axis.index();
    let [u, v] = axis.in_plane();
    let k = ((position_um - f64::from(origin[a])) / size)
        .floor()
        .clamp(0.0, f64::from(dims[a] - 1)) as u32;
    let (width, height) = (dims[u], dims[v]);
    let mut values = vec![f32::NAN; (width * height) as usize];
    let bricks = grid.bricks(level.into());
    for bv in 0..bricks[v] {
        for bu in 0..bricks[u] {
            let mut brick = [0; 3];
            brick[a] = k / CORE;
            brick[u] = bu;
            brick[v] = bv;
            let texels = source.brick_async(BrickKey { time, level, brick }).await?;
            for j in bv * CORE..((bv + 1) * CORE).min(height) {
                for i in bu * CORE..((bu + 1) * CORE).min(width) {
                    let mut t = [0; 3];
                    t[a] = k - brick[a] * CORE + 1;
                    t[u] = i - bu * CORE + 1;
                    t[v] = j - bv * CORE + 1;
                    values[(i + width * j) as usize] =
                        texels[(t[0] + BRICK * (t[1] + BRICK * t[2])) as usize];
                }
            }
        }
    }
    let mut origin_um = [0.0; 3];
    origin_um[a] = position_um;
    origin_um[u] = f64::from(origin[u]) + 0.5 * size;
    origin_um[v] = f64::from(origin[v]) + 0.5 * size;
    let mut step_um = [[0.0; 3]; 2];
    step_um[0][u] = size;
    step_um[1][v] = size;
    Ok(SliceValues {
        values,
        width,
        height,
        origin_um,
        step_um,
    })
}

/// The three components of a vector field, each a field of its own.
#[derive(Clone)]
pub struct VectorSource {
    /// Along x.
    pub x: Arc<dyn BrickSource>,
    /// Along y.
    pub y: Arc<dyn BrickSource>,
    /// Along z.
    pub z: Arc<dyn BrickSource>,
}

impl VectorSource {
    /// The components in order.
    pub fn components(&self) -> [&Arc<dyn BrickSource>; 3] {
        [&self.x, &self.y, &self.z]
    }

    /// The largest speed the components' ranges allow (`hypot` of their largest magnitudes).
    pub fn bound(&self) -> f32 {
        let m = self.components().map(|c| {
            c.value_range()
                .map(f32::abs)
                .into_iter()
                .fold(0.0, f32::max)
        });
        (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt()
    }

    /// Its values on the plane across `axis` at `position_um` (see [`read_slice`]).
    pub async fn read_slice(
        &self,
        time: u32,
        level: u8,
        axis: Axis,
        position_um: f64,
    ) -> Result<SliceValues3, DataError> {
        Ok(SliceValues3 {
            x: read_slice(self.x.as_ref(), time, level, axis, position_um).await?,
            y: read_slice(self.y.as_ref(), time, level, axis, position_um).await?,
            z: read_slice(self.z.as_ref(), time, level, axis, position_um).await?,
        })
    }
}

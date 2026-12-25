//! The rasters of a geometry store: `rasters/<id>/values` (`[rows, cols]`, rows along y, NaN for
//! no data) placed by their group's `origin_um` (the centre of pixel (0, 0)) and `spacing_um`.
//! A raster is drawn as a field of one level, one voxel thick, its pixels' centres on z = 0
//! ([`RasterBricks`]).

use std::sync::Arc;

use voxstrata_data::volume::{BrickSource, assemble_brick, brick_region};
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_render::volume::{BrickKey, VolumeGrid};

use super::{Listing, check_shape, whole_f64};
use crate::IoError;
use crate::zarr3::Store;

/// A raster: a value per pixel, um.
#[derive(Clone, Debug, PartialEq)]
pub struct Raster {
    /// Its id.
    pub id: String,
    /// The id of the source it was imported from.
    pub source: String,
    /// The centre of pixel (0, 0), um.
    pub origin_um: [f64; 2],
    /// The size of a pixel along x and y, um.
    pub spacing_um: [f64; 2],
    /// Its rows and columns.
    pub shape: [u32; 2],
    /// The unit of its values.
    pub units: String,
    /// Its values, row after row (NaN: no data).
    pub values: Arc<[f64]>,
}

/// The values a raster takes: the least and the greatest of those with data ([0, 1] where it
/// has none).
fn range_of(values: &[f64]) -> [f32; 2] {
    let (lo, hi) = values
        .iter()
        .filter(|v| v.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    if lo <= hi {
        [lo as f32, hi as f32]
    } else {
        [0.0, 1.0]
    }
}

impl Raster {
    /// The raster as a field of one level and one time ([`RasterBricks`]); refused where its
    /// pixels are not square, which a grid of cubes cannot hold.
    pub fn bricks(&self) -> Result<Arc<RasterBricks>, String> {
        let [dx, dy] = self.spacing_um;
        if !(dx > 0.0 && dy > 0.0 && dx.is_finite() && dy.is_finite())
            || (dx - dy).abs() > 1e-9 * dx.max(dy)
        {
            return Err(format!(
                "The raster {} has pixels of {dx} by {dy} um: only square pixels are drawn.",
                self.id
            ));
        }
        let [rows, cols] = self.shape;
        let half = 0.5 * dx;
        let origin = glam::Vec3::new(
            (self.origin_um[0] - half) as f32,
            (self.origin_um[1] - half) as f32,
            -half as f32,
        );
        let range = range_of(&self.values);
        let grid = VolumeGrid::new([cols.max(1), rows.max(1), 1], 1, dx as f32, origin);
        Ok(Arc::new(RasterBricks {
            grid,
            range,
            units: self.units.clone(),
            values: self.values.clone(),
        }))
    }
}

/// A raster as the bricks of a field of one level and one time: column j and row i are voxel
/// (j, i, 0), its centre at the pixel's in um and at z = 0.
pub struct RasterBricks {
    grid: VolumeGrid,
    range: [f32; 2],
    units: String,
    values: Arc<[f64]>,
}

impl std::fmt::Debug for RasterBricks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RasterBricks")
            .field("grid", &self.grid)
            .finish()
    }
}

impl RasterBricks {
    /// The values of the voxels `[lo, hi)` (x, y; z is 0).
    fn region(&self, lo: [u32; 3], hi: [u32; 3]) -> Vec<f32> {
        let cols = self.grid.dims[0] as usize;
        let mut out = Vec::with_capacity(((hi[0] - lo[0]) * (hi[1] - lo[1])) as usize);
        for y in lo[1]..hi[1] {
            let row = y as usize * cols;
            out.extend(
                self.values[row + lo[0] as usize..row + hi[0] as usize]
                    .iter()
                    .map(|&v| v as f32),
            );
        }
        out
    }

    fn read_brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        if key.time != 0 || key.level != 0 {
            return Err(DataError::Metadata(format!(
                "a raster has one level and one time, not level {} at time {}",
                key.level, key.time
            )));
        }
        let (lo, hi) = brick_region(&self.grid, key);
        assemble_brick(&self.grid, key, |_, _| Ok(self.region(lo, hi)))
    }
}

impl BrickSource for RasterBricks {
    fn grid(&self) -> VolumeGrid {
        self.grid
    }

    fn times(&self) -> u32 {
        1
    }

    fn units(&self) -> String {
        self.units.clone()
    }

    fn value_range(&self) -> [f32; 2] {
        self.range
    }

    fn extent_at(&self, _time: u32) -> Option<[f32; 2]> {
        Some(self.range)
    }

    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        self.read_brick(key)
    }

    fn brick_async(&self, key: BrickKey) -> BoxFuture<'_, Result<Vec<f32>, DataError>> {
        Box::pin(std::future::ready(self.read_brick(key)))
    }

    fn sample(
        &self,
        time: u32,
        level: u8,
        voxel: [u32; 3],
    ) -> BoxFuture<'_, Result<Option<f32>, DataError>> {
        let [cols, rows, _] = self.grid.dims;
        let read = if time != 0 || level != 0 || voxel[0] >= cols || voxel[1] >= rows {
            Ok(None)
        } else {
            let v = self.values[voxel[1] as usize * cols as usize + voxel[0] as usize];
            Ok(v.is_finite().then_some(v as f32))
        };
        Box::pin(std::future::ready(read))
    }
}

/// The raster `id` of the listing.
pub(super) async fn read(
    store: &dyn Store,
    listing: &Listing,
    id: &str,
) -> Result<Raster, IoError> {
    let group = format!("rasters/{id}");
    let attributes = listing.attributes(&group)?;
    let pair = |key: &str| -> Result<[f64; 2], IoError> {
        match attributes[key].as_array().map(Vec::as_slice) {
            Some([a, b]) => match (a.as_f64(), b.as_f64()) {
                (Some(a), Some(b)) if a.is_finite() && b.is_finite() => Ok([a, b]),
                _ => Err(bad_pair(&group, key)),
            },
            _ => Err(bad_pair(&group, key)),
        }
    };
    let (origin_um, spacing_um) = (pair("origin_um")?, pair("spacing_um")?);
    let path = format!("{group}/values");
    let (shape, values) = whole_f64(store, listing, &path).await?;
    check_shape(&path, &shape, &[None, None])?;
    let shape = [shape[0], shape[1]].map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    Ok(Raster {
        id: id.to_owned(),
        source: attributes["source"].as_str().unwrap_or_default().to_owned(),
        origin_um,
        spacing_um,
        shape,
        units: listing.units(&path),
        values: values.into(),
    })
}

/// The refusal of a raster without the pair `key` of finite numbers.
fn bad_pair(group: &str, key: &str) -> IoError {
    IoError::Contract(format!(
        "The geometry store's raster {group} has no {key}, two finite numbers, which geometry/1 \
         requires."
    ))
}

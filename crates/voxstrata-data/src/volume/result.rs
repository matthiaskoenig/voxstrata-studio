//! A field of a result/5 store read with the pure-Rust Zarr reader ([`crate::zarr3`]), from any
//! [`Store`]: a directory natively, `voxstrata serve` in the browser.

use std::sync::Arc;

use glam::Vec3;
use voxstrata_render::volume::{BrickKey, VolumeGrid};

use super::{BrickSource, FieldInfo, assemble_brick, brick_region};
use crate::DataError;
use crate::zarr3::{Array, BoxFuture, Store, metadata};

/// One field of a result store, every level open.
pub struct ResultField {
    name: String,
    grid: VolumeGrid,
    time_values: Vec<f64>,
    units: String,
    range: [f32; 2],
    levels: Vec<Array>,
    store: Arc<dyn Store>,
}

impl std::fmt::Debug for ResultField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ResultField")
            .field("name", &self.name)
            .field("grid", &self.grid)
            .finish()
    }
}

/// The fields of the result store `store` (its `voxstrata.fields` attribute), with their units
/// (read at once).
pub async fn store_fields(store: &dyn Store) -> Result<Vec<FieldInfo>, DataError> {
    let root = metadata(store, "").await?;
    let names: Vec<String> = root["attributes"]["voxstrata"]["fields"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|f| f.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let groups = futures_util::future::join_all(
        names
            .iter()
            .map(|name| async move { metadata(store, &format!("fields/{name}")).await.ok() }),
    )
    .await;
    Ok(names
        .into_iter()
        .zip(groups)
        .map(|(name, group)| FieldInfo {
            name,
            units: group.as_ref().map(units_of).unwrap_or_default(),
        })
        .collect())
}

/// The units a field's group names (its `voxstrata.units` attribute).
fn units_of(group: &serde_json::Value) -> String {
    group["attributes"]["voxstrata"]["units"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

impl ResultField {
    /// Open field `name` of the result store `store`.
    pub async fn open(store: Arc<dyn Store>, name: &str) -> Result<ResultField, DataError> {
        let root = metadata(store.as_ref(), "").await?;
        let meta = &root["attributes"]["voxstrata"];
        if meta.is_null() {
            return Err(DataError::Metadata(
                "the store has no voxstrata attributes".into(),
            ));
        }
        let grid = &meta["grid"];
        let number = |v: &serde_json::Value, what: &str| {
            v.as_f64()
                .ok_or_else(|| DataError::Metadata(format!("grid.{what} is missing")))
        };
        let mut dims = [0u32; 3];
        let mut min = [0f32; 3];
        for a in 0..3 {
            dims[a] = number(&grid["dims"][a], "dims")? as u32;
            min[a] = number(&grid["min_um"][a], "min_um")? as f32;
        }
        let voxel_size = number(&grid["voxel_um"], "voxel_um")? as f32;
        let time_values: Vec<f64> = meta["times"]
            .as_array()
            .map(|a| a.iter().filter_map(serde_json::Value::as_f64).collect())
            .unwrap_or_default();
        let group = metadata(store.as_ref(), &format!("fields/{name}"))
            .await
            .ok();
        let units = group.as_ref().map(units_of).unwrap_or_default();
        // the levels the OME multiscales list, finest first; without them, 0, 1, ... until one
        // is missing (a request that fails, a 404 in a browser's console)
        let listed: Option<Vec<String>> = group.as_ref().and_then(|g| {
            g["attributes"]["ome"]["multiscales"][0]["datasets"]
                .as_array()
                .map(|d| {
                    d.iter()
                        .filter_map(|d| d["path"].as_str().map(str::to_owned))
                        .collect()
                })
        });
        let mut levels = Vec::new();
        match listed {
            Some(paths) => {
                for path in paths {
                    levels
                        .push(Array::open(store.as_ref(), &format!("fields/{name}/{path}")).await?);
                }
            }
            None => {
                while let Ok(array) =
                    Array::open(store.as_ref(), &format!("fields/{name}/{}", levels.len())).await
                {
                    levels.push(array);
                }
            }
        }
        if levels.is_empty() {
            return Err(DataError::Metadata(format!(
                "the store has no field {name}"
            )));
        }
        let grid = VolumeGrid {
            dims,
            levels: levels.len() as u32,
            voxel_size,
            origin: Vec3::from(min),
        };
        // the range of the coarsest level at the first, middle and last time
        let coarsest = levels.last().expect("a level");
        let shape = coarsest.shape().to_vec();
        let times = time_values.len() as u64;
        let mut range = [f32::INFINITY, f32::NEG_INFINITY];
        for t in [0, times / 2, times.saturating_sub(1)] {
            let values = coarsest
                .read_region(
                    store.as_ref(),
                    &[t, 0, 0, 0],
                    &[t + 1, shape[1], shape[2], shape[3]],
                )
                .await?;
            for v in values.into_iter().filter(|v| v.is_finite()) {
                range = [range[0].min(v), range[1].max(v)];
            }
        }
        if range[0] > range[1] {
            range = [0.0, 1.0];
        }
        Ok(ResultField {
            name: name.to_owned(),
            grid,
            time_values,
            units,
            range,
            levels,
            store,
        })
    }

    /// Empty the decoded-chunk caches and keep up to `bytes` per level from now on.
    pub fn set_chunk_cache(&self, bytes: usize) {
        for level in &self.levels {
            level.set_chunk_cache(bytes);
        }
    }

    async fn read_brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        let array = self.levels.get(usize::from(key.level)).ok_or_else(|| {
            DataError::Metadata(format!("{} has no level {}", self.name, key.level))
        })?;
        let (lo, hi) = brick_region(&self.grid, key);
        let t = u64::from(key.time);
        // (t, z, y, x)
        let region = array
            .read_region(
                self.store.as_ref(),
                &[t, lo[2].into(), lo[1].into(), lo[0].into()],
                &[t + 1, hi[2].into(), hi[1].into(), hi[0].into()],
            )
            .await?;
        assemble_brick(&self.grid, key, |_, _| Ok(region))
    }
}

impl BrickSource for ResultField {
    fn grid(&self) -> VolumeGrid {
        self.grid
    }

    fn times(&self) -> u32 {
        self.time_values.len() as u32
    }

    fn time_values(&self) -> Vec<f64> {
        self.time_values.clone()
    }

    fn time_unit(&self) -> String {
        "s".to_owned()
    }

    fn units(&self) -> String {
        self.units.clone()
    }

    fn value_range(&self) -> [f32; 2] {
        self.range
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
}

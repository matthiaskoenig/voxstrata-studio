//! Fields of a voxstrata result store (contract result/5): OME-Zarr 0.5 pyramids `fields/<name>/<level>`
//! of shape (t, z, y, x).

use std::path::Path;
use std::sync::Arc;

use glam::Vec3;
use voxstrata_render::volume::{BrickKey, VolumeGrid};
use zarrs::array::{Array, ArraySubset};
use zarrs::filesystem::FilesystemStore;
use zarrs::group::Group;

use super::{BrickSource, FieldInfo, assemble_brick};
use crate::DataError;

/// One field of a result store on disk, every level open.
pub struct ZarrField {
    name: String,
    grid: VolumeGrid,
    times: u32,
    time_values: Vec<f64>,
    units: String,
    range: [f32; 2],
    levels: Vec<Array<FilesystemStore>>,
}

impl std::fmt::Debug for ZarrField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZarrField")
            .field("name", &self.name)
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

impl ZarrField {
    /// Open field `name` of the result store at `path`.
    pub fn open(path: &Path, name: &str) -> Result<ZarrField, DataError> {
        let shown = path.display().to_string();
        let storage = Arc::new(FilesystemStore::new(path).map_err(|e| store_error(&shown, e))?);
        let root = Group::open(storage.clone(), "/").map_err(|e| store_error(&shown, e))?;
        let meta = root
            .attributes()
            .get("voxstrata")
            .ok_or_else(|| DataError::Metadata(format!("{shown} has no voxstrata attributes")))?;
        let grid = &meta["grid"];
        let number = |v: &serde_json::Value, what: &str| {
            v.as_f64()
                .ok_or_else(|| DataError::Metadata(format!("{shown}: grid.{what} is missing")))
        };
        let dims = [0, 1, 2].map(|a| number(&grid["dims"][a], "dims").map(|v| v as u32));
        let min = [0, 1, 2].map(|a| number(&grid["min_um"][a], "min_um").map(|v| v as f32));
        let [dx, dy, dz] = dims;
        let [mx, my, mz] = min;
        let voxel_size = number(&grid["voxel_um"], "voxel_um")? as f32;
        let time_values: Vec<f64> = meta["times"]
            .as_array()
            .map(|a| a.iter().filter_map(serde_json::Value::as_f64).collect())
            .unwrap_or_default();
        let times = time_values.len() as u32;
        let units = field_units(&storage, name);
        let mut levels = Vec::new();
        while let Ok(array) =
            Array::open(storage.clone(), &format!("/fields/{name}/{}", levels.len()))
        {
            levels.push(array);
        }
        if levels.is_empty() {
            return Err(DataError::Metadata(format!("{shown} has no field {name}")));
        }
        let grid = VolumeGrid {
            dims: [dx?, dy?, dz?],
            levels: levels.len() as u32,
            voxel_size,
            origin: Vec3::new(mx?, my?, mz?),
        };
        // the range of the coarsest level at the first, middle and last time
        let coarsest = levels.last().expect("a level");
        let mut range = [f32::INFINITY, f32::NEG_INFINITY];
        let shape = coarsest.shape().to_vec();
        for t in [0, times / 2, times.saturating_sub(1)] {
            let t = u64::from(t);
            let subset =
                ArraySubset::new_with_ranges(&[t..t + 1, 0..shape[1], 0..shape[2], 0..shape[3]]);
            let values: Vec<f32> = coarsest
                .retrieve_array_subset(&subset)
                .map_err(|e| store_error(&format!("{shown} field {name}"), e))?;
            for v in values.into_iter().filter(|v| v.is_finite()) {
                range = [range[0].min(v), range[1].max(v)];
            }
        }
        if range[0] > range[1] {
            range = [0.0, 1.0];
        }
        Ok(ZarrField {
            name: name.to_owned(),
            grid,
            times,
            time_values,
            units,
            range,
            levels,
        })
    }
}

impl BrickSource for ZarrField {
    fn grid(&self) -> VolumeGrid {
        self.grid
    }

    fn times(&self) -> u32 {
        self.times
    }

    fn value_range(&self) -> [f32; 2] {
        self.range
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

    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        let array = &self.levels[usize::from(key.level)];
        let t = u64::from(key.time);
        assemble_brick(&self.grid, key, |lo, hi| {
            let r = |a: usize| u64::from(lo[a])..u64::from(hi[a]);
            let subset = ArraySubset::new_with_ranges(&[t..t + 1, r(2), r(1), r(0)]);
            array
                .retrieve_array_subset::<Vec<f32>>(&subset)
                .map_err(|e| store_error(&format!("{} {key:?}", self.name), e))
        })
    }
}

/// The fields of the result store at `path` (its `voxstrata.fields` attribute), with their units.
pub fn result_fields(path: &Path) -> Result<Vec<FieldInfo>, DataError> {
    let shown = path.display().to_string();
    let storage = Arc::new(FilesystemStore::new(path).map_err(|e| store_error(&shown, e))?);
    let root = Group::open(storage.clone(), "/").map_err(|e| store_error(&shown, e))?;
    let names: Vec<String> = root
        .attributes()
        .get("voxstrata")
        .and_then(|m| m.get("fields"))
        .and_then(serde_json::Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|f| f.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    Ok(names
        .into_iter()
        .map(|name| FieldInfo {
            units: field_units(&storage, &name),
            name,
        })
        .collect())
}

/// The units of field `name` (its group's `voxstrata.units` attribute; empty: none).
fn field_units(storage: &Arc<FilesystemStore>, name: &str) -> String {
    Group::open(storage.clone(), &format!("/fields/{name}"))
        .ok()
        .and_then(|g| {
            g.attributes()
                .get("voxstrata")?
                .get("units")?
                .as_str()
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

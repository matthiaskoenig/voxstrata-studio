//! Maps of a scene for tests: 2D Zarr v3 arrays as `scene/1` names them.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use zarrs::array::Array;
use zarrs::filesystem::FilesystemStore;

/// A 2D array of numbers, written with zarrs.
pub struct MapBuilder {
    size: [u64; 2],
    chunk: [u64; 2],
    data_type: &'static str,
    fill: Value,
    value: Box<dyn Fn(u64, u64) -> f64>,
}

impl MapBuilder {
    /// A float32 map of `size` pixels, `[rows, cols]`, each the `value` of its row and column.
    pub fn new(size: [u64; 2], value: impl Fn(u64, u64) -> f64 + 'static) -> MapBuilder {
        MapBuilder {
            size,
            chunk: size.map(|n| n.min(64)),
            data_type: "float32",
            fill: json!("NaN"),
            value: Box::new(value),
        }
    }

    /// In chunks of `chunk` rows and columns.
    pub fn chunk(mut self, chunk: [u64; 2]) -> Self {
        self.chunk = chunk;
        self
    }

    /// Of `data_type`: `float32`, `float64` or `uint8`.
    pub fn data_type(mut self, data_type: &'static str) -> Self {
        self.data_type = data_type;
        self
    }

    /// With this value where no chunk is written: one that holds nothing else is not.
    pub fn fill(mut self, fill: Value) -> Self {
        self.fill = fill;
        self
    }

    /// Its `zarr.json`.
    pub fn metadata(&self) -> Value {
        json!({
            "zarr_format": 3, "node_type": "array", "shape": self.size,
            "data_type": self.data_type,
            "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": self.chunk}},
            "chunk_key_encoding": {"name": "default", "configuration": {"separator": "/"}},
            "fill_value": self.fill,
            "codecs": [
                {"name": "bytes", "configuration": {"endian": "little"}},
                {"name": "zstd", "configuration": {"level": 1, "checksum": false}},
            ],
        })
    }

    /// Writes it into the folder `dir`, which it makes.
    pub fn write(&self, dir: &Path) {
        std::fs::create_dir_all(dir).expect("the folder of the map");
        std::fs::write(dir.join("zarr.json"), self.metadata().to_string()).expect("zarr.json");
        let storage = Arc::new(FilesystemStore::new(dir).expect("the store"));
        let array = Array::open(storage, "/").expect("the map");
        let subset = array.subset_all();
        let [rows, cols] = self.size;
        let values = (0..rows).flat_map(|r| (0..cols).map(move |c| (r, c)));
        let values = values.map(|(r, c)| (self.value)(r, c));
        let written = match self.data_type {
            "float32" => {
                let values: Vec<f32> = values.map(|v| v as f32).collect();
                array.store_array_subset(&subset, values.as_slice())
            }
            "float64" => {
                let values: Vec<f64> = values.collect();
                array.store_array_subset(&subset, values.as_slice())
            }
            "uint8" => {
                let values: Vec<u8> = values.map(|v| v as u8).collect();
                array.store_array_subset(&subset, values.as_slice())
            }
            other => panic!("no map of {other}"),
        };
        written.expect("the values");
    }
}

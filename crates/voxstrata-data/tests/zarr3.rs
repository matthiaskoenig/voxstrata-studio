//! The pure-Rust Zarr v3 reader against zarrs: arrays zarrs wrote (sharded or not, zstd or not,
//! index at either end, both key encodings, both byte orders, chunks left unwritten) read back
//! the same, region by region.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use voxstrata_data::zarr3::{Array, FsStore};
use zarrs::array::{Array as ZArray, ArraySubset};
use zarrs::filesystem::FilesystemStore;

const SHAPE: [u64; 4] = [3, 13, 37, 41];

fn value(t: u64, z: u64, y: u64, x: u64) -> f32 {
    (t * 1_000_000 + z * 10_000 + y * 100 + x) as f32 * 0.5
}

fn codecs(sharded: bool, zstd: bool, index_at_end: bool, big: bool) -> Value {
    let mut chain = vec![
        json!({"name": "bytes", "configuration": {"endian": if big { "big" } else { "little" }}}),
    ];
    if zstd {
        chain.push(json!({"name": "zstd", "configuration": {"level": 3, "checksum": false}}));
    }
    if !sharded {
        return Value::Array(chain);
    }
    json!([{"name": "sharding_indexed", "configuration": {
        "chunk_shape": [1, 4, 8, 8],
        "codecs": chain,
        "index_codecs": [{"name": "bytes", "configuration": {"endian": "little"}}, {"name": "crc32c"}],
        "index_location": if index_at_end { "end" } else { "start" }
    }}])
}

/// Write an array with zarrs: every time but the last, and nothing at z >= 9 (unwritten chunks).
fn write(dir: &Path, path: &str, codecs: Value, v2_keys: bool) {
    let meta = json!({
        "zarr_format": 3,
        "node_type": "array",
        "shape": SHAPE,
        "data_type": "float32",
        "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": [1, 8, 16, 16]}},
        "chunk_key_encoding": if v2_keys {
            json!({"name": "v2", "configuration": {"separator": "."}})
        } else {
            json!({"name": "default", "configuration": {"separator": "/"}})
        },
        "fill_value": "NaN",
        "codecs": codecs,
    });
    let full = dir.join(path.trim_start_matches('/'));
    std::fs::create_dir_all(&full).unwrap();
    std::fs::write(full.join("zarr.json"), meta.to_string()).unwrap();
    let storage = Arc::new(FilesystemStore::new(dir).unwrap());
    let array = ZArray::open(storage, path).unwrap();
    let (t1, z1) = (SHAPE[0] - 1, 9);
    let mut values = Vec::new();
    for t in 0..t1 {
        for z in 0..z1 {
            for y in 0..SHAPE[2] {
                for x in 0..SHAPE[3] {
                    values.push(value(t, z, y, x));
                }
            }
        }
    }
    let subset = ArraySubset::new_with_ranges(&[0..t1, 0..z1, 0..SHAPE[2], 0..SHAPE[3]]);
    array
        .store_array_subset(&subset, values.as_slice())
        .unwrap();
}

fn zarrs_region(dir: &Path, path: &str, lo: &[u64], hi: &[u64]) -> Vec<f32> {
    let storage = Arc::new(FilesystemStore::new(dir).unwrap());
    let array = ZArray::open(storage, path).unwrap();
    let ranges: Vec<_> = lo.iter().zip(hi).map(|(a, b)| *a..*b).collect();
    array
        .retrieve_array_subset::<Vec<f32>>(&ArraySubset::new_with_ranges(&ranges))
        .unwrap()
}

/// Equal, NaN included.
fn same(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()))
}

fn regions() -> Vec<([u64; 4], [u64; 4])> {
    vec![
        ([0, 0, 0, 0], SHAPE),
        ([1, 2, 5, 7], [2, 11, 30, 33]),
        ([0, 7, 15, 15], [1, 10, 17, 17]),
        ([2, 0, 0, 0], [3, 13, 37, 41]),
        ([1, 12, 36, 40], [2, 13, 37, 41]),
        ([0, 3, 0, 9], [3, 4, 37, 10]),
    ]
}

#[test]
fn every_layout_reads_as_zarrs_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::new(dir.path());
    let layouts = [
        ("/sharded", codecs(true, true, true, false), false),
        ("/index-first", codecs(true, true, false, false), false),
        ("/sharded-raw", codecs(true, false, true, true), false),
        ("/plain-zstd", codecs(false, true, true, false), false),
        ("/plain-v2", codecs(false, false, true, true), true),
    ];
    for (path, codecs, v2) in layouts {
        write(dir.path(), path, codecs, v2);
        let array = pollster::block_on(Array::open(&store, path)).unwrap();
        assert_eq!(array.shape(), SHAPE);
        for (lo, hi) in regions() {
            let ours = pollster::block_on(array.read_region(&store, &lo, &hi)).unwrap();
            let theirs = zarrs_region(dir.path(), path, &lo, &hi);
            assert!(same(&ours, &theirs), "{path} {lo:?}..{hi:?}");
        }
        // spot values: written, and the fill of what was not
        let at = |t, z, y, x| {
            pollster::block_on(array.read_region(
                &store,
                &[t, z, y, x],
                &[t + 1, z + 1, y + 1, x + 1],
            ))
            .unwrap()[0]
        };
        assert_eq!(at(1, 4, 20, 30), value(1, 4, 20, 30), "{path}");
        assert!(
            at(2, 4, 20, 30).is_nan() && at(0, 10, 0, 0).is_nan(),
            "{path}"
        );
    }
}

#[test]
fn a_damaged_shard_index_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "/a", codecs(true, true, true, false), false);
    let shard = dir.path().join("a/c/0/0/0/0");
    let mut bytes = std::fs::read(&shard).unwrap();
    let n = bytes.len();
    bytes[n - 10] ^= 0xff;
    std::fs::write(&shard, bytes).unwrap();
    let store = FsStore::new(dir.path());
    let array = pollster::block_on(Array::open(&store, "a")).unwrap();
    let e =
        pollster::block_on(array.read_region(&store, &[0, 0, 0, 0], &[1, 1, 1, 1])).unwrap_err();
    assert!(e.to_string().contains("checksum"), "{e}");
}

#[test]
fn a_region_outside_the_array_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "/a", codecs(true, true, true, false), false);
    let store = FsStore::new(dir.path());
    let array = pollster::block_on(Array::open(&store, "a")).unwrap();
    assert!(pollster::block_on(array.read_region(&store, &[0, 0, 0, 0], &[1, 14, 1, 1])).is_err());
    assert!(FsStore::new(dir.path()).get_blocking("../x").is_err());
}

//! The maps of a scene: where one lies, the range of its values, its tiles, and what is said of a
//! folder that holds none.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use contracts::MapSpec;
use pollster::block_on;
use serde_json::{Value, json};
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_io::map::{
    Fault, MAX_CHUNK_PIXELS, MAX_DRAWN, MapImage, OVERVIEW, TILE, check, files_of,
};
use voxstrata_io::testing::MapBuilder;
use voxstrata_io::zarr3::{self, ByteRange, FsStore, Store};
use voxstrata_io::{IoError, Opened};
use voxstrata_render::{Colormap, TileKey};

fn spec(um_per_px: f64, origin_um: [f64; 2], no_value: Option<f64>) -> MapSpec {
    MapSpec {
        id: "m".into(),
        path: PathBuf::from("m.zarr"),
        units: "1".into(),
        um_per_px,
        origin_um,
        no_value,
    }
}

fn open(dir: &Path, spec: &MapSpec) -> Result<MapImage, IoError> {
    block_on(MapImage::open(Arc::new(FsStore::new(dir)), spec))
}

fn opened(map: &MapBuilder, spec: &MapSpec) -> (tempfile::TempDir, MapImage) {
    let dir = tempfile::tempdir().unwrap();
    map.write(dir.path());
    let image = open(dir.path(), spec).expect("the map opens");
    (dir, image)
}

fn plain() -> MapSpec {
    spec(1.0, [0.0, 0.0], None)
}

fn key(level: u8, row: u32, col: u32) -> TileKey {
    TileKey {
        level,
        tile: [row, col],
    }
}

fn range(image: &MapImage) -> Option<[f64; 2]> {
    block_on(image.range()).expect("the range")
}

// --- where it lies ------------------------------------------------------------------------------

/// `origin_um` is the centre of pixel (0, 0), rows go along y and columns along x, as the
/// simulator samples a map: `origin_um + [c, r] * um_per_px`.
#[test]
fn a_map_lies_where_its_spec_places_it() {
    let map = MapBuilder::new([3, 4], |r, c| (10 * r + c) as f64);
    let (_dir, image) = opened(&map, &spec(2.0, [10.0, 20.0], None));
    assert_eq!(image.size(), [3, 4]);
    assert_eq!(image.every(), 1);
    assert_eq!(image.bounds_um(), [[9.0, 19.0], [17.0, 25.0]]);
    let level = image.pyramid().levels[0];
    assert_eq!(level.size, [3, 4]);
    assert_eq!(level.bounds(), [9.0, 19.0, 17.0, 25.0]);
    // each corner has the value of its own row and column
    let values = block_on(image.values(key(0, 0, 0))).unwrap();
    assert_eq!(values.len(), 12);
    let at = |x: f64, y: f64| {
        let [x0, y0, ..] = level.tile_box([0, 0]);
        let of = |v: f64| (v / level.um_per_px).floor() as usize;
        values[of(y - y0) * 4 + of(x - x0)]
    };
    assert_eq!(at(10.0, 20.0), 0.0);
    assert_eq!(at(16.0, 20.0), 3.0);
    assert_eq!(at(10.0, 24.0), 20.0);
    assert_eq!(at(16.0, 24.0), 23.0);
}

// --- its values ---------------------------------------------------------------------------------

#[test]
fn the_range_leaves_out_what_has_no_value() {
    let value = |r: u64, c: u64| match (r, c) {
        (0, 0) => f64::NAN,
        (0, 1) => -1.0,
        (0, 2) => f64::INFINITY,
        (70, 70) => 7.5,
        _ => 2.0 + (c % 3) as f64,
    };
    let (_dir, image) = opened(
        &MapBuilder::new([100, 90], value),
        &spec(1.0, [0.0; 2], None),
    );
    assert_eq!(range(&image), Some([-1.0, 7.5]));
    let with = spec(1.0, [0.0; 2], Some(-1.0));
    let (_dir, image) = opened(&MapBuilder::new([100, 90], value), &with);
    assert_eq!(range(&image), Some([2.0, 7.5]));
    let values = block_on(image.values(key(0, 0, 0))).unwrap();
    assert!(values[0].is_nan() && values[1].is_nan() && values[3] == 2.0);
    // what has no value is clear, and the ends of the range have the ends of the colours
    let tile = image.tile(key(0, 0, 0), [2.0, 7.5], Colormap::Viridis);
    let tile = block_on(tile).unwrap();
    assert_eq!(tile.size, [100, 90]);
    let pixel = |r: usize, c: usize| tile.pixels[(r * 90 + c) * 4..][..4].to_vec();
    let end = |i: usize| {
        let [r, g, b] = Colormap::Viridis.table()[i];
        vec![r, g, b, 255]
    };
    assert_eq!((pixel(0, 0), pixel(0, 1)), (vec![0; 4], vec![0; 4]));
    assert_eq!((pixel(0, 3), pixel(70, 70)), (end(0), end(255)));
    assert_eq!(pixel(0, 2), end(255));
}

/// The simulator matches `no_value` in the precision of the array, before it widens.
#[test]
fn no_value_is_matched_in_the_precision_of_the_array() {
    let map = |data_type| {
        MapBuilder::new([4, 4], |r, _| [0.1, 0.5, 0.7, 0.9][r as usize]).data_type(data_type)
    };
    let (_dir, image) = opened(&map("float32"), &spec(1.0, [0.0; 2], Some(0.1)));
    assert_eq!(range(&image), Some([0.5, f64::from(0.9f32)]));
    let (_dir, image) = opened(&map("float64"), &spec(1.0, [0.0; 2], Some(0.1)));
    assert_eq!(range(&image), Some([0.5, 0.9]));
    // beside it by less than a float32 tells it is a value of a float64 map
    let (_dir, image) = opened(&map("float64"), &spec(1.0, [0.0; 2], Some(0.1 + 1e-12)));
    assert_eq!(range(&image), Some([0.1, 0.9]));
}

#[test]
fn a_chunk_that_is_not_there_holds_the_fill_value() {
    let value = |r: u64, _| if r < 64 { 5.0 } else { -7.25 };
    let map = MapBuilder::new([128, 64], value).fill(json!(-7.25));
    let (dir, image) = opened(&map, &plain());
    assert!(!dir.path().join("c/1/0").exists());
    assert_eq!(range(&image), Some([-7.25, 5.0]));
    let (_dir, image) = opened(&map, &spec(1.0, [0.0; 2], Some(-7.25)));
    assert_eq!(range(&image), Some([5.0, 5.0]));
    // the least float64 is what some programs write for no data: a float32 does not hold it
    let least = f64::MIN;
    let value = move |r: u64, _| if r < 64 { 5.0 } else { least };
    let map = MapBuilder::new([128, 64], value)
        .data_type("float64")
        .fill(json!(least));
    let (_dir, image) = opened(&map, &spec(1.0, [0.0; 2], Some(least)));
    assert_eq!(range(&image), Some([5.0, 5.0]));
}

#[test]
fn a_map_without_a_value_has_no_range() {
    let (_dir, image) = opened(&MapBuilder::new([10, 10], |_, _| f64::NAN), &plain());
    assert_eq!(range(&image), None);
    let map = MapBuilder::new([10, 10], |_, _| 3.0);
    let (_dir, image) = opened(&map, &spec(1.0, [0.0; 2], Some(3.0)));
    assert_eq!(range(&image), None);
}

// --- a large one --------------------------------------------------------------------------------

/// Of a map past the most pixels every nth is drawn, at the place it has, and the range is of all.
#[test]
fn of_a_large_map_every_nth_pixel_is_drawn() {
    let rows = u64::from(2 * MAX_DRAWN + 8);
    let value = move |r: u64, c: u64| match (r, c) {
        (1, 1) => 1e6,
        _ => (r + c) as f64,
    };
    let map = MapBuilder::new([rows, 90], value);
    let (_dir, image) = opened(&map, &spec(0.5, [100.0, 0.0], None));
    assert_eq!((image.size(), image.every()), ([8200, 90], 3));
    let levels = image.pyramid().levels;
    assert_eq!(levels[0].size, [2734, 30]);
    assert_eq!(
        (levels[0].um_per_px, levels[0].origin_um),
        (1.5, [100.0, 0.0])
    );
    assert!(levels.last().unwrap().size[0] <= TILE);
    // (pixel (1, 1) is not among them, and the range is of all)
    assert_eq!(range(&image), Some([0.0, 1e6]));
    for (k, level) in levels.iter().enumerate() {
        let step = 3u64 << k;
        let last = [level.tiles()[0] - 1, 0];
        let values = block_on(image.values(key(k as u8, last[0], last[1]))).unwrap();
        let first = u64::from(last[0] * level.tile[0]) * step;
        assert_eq!(values[0], first as f64, "level {k}");
        assert_eq!(values[1], (first + step) as f64, "level {k}");
    }
    let (_dir, image) = opened(&MapBuilder::new([4096, 4], |_, _| 1.0), &plain());
    assert_eq!(image.every(), 1);
}

/// The coarse tiles are the same whether the range was read before or not.
#[test]
fn a_coarse_tile_is_the_same_before_and_after_the_range() {
    let map = || MapBuilder::new([2100, 1300], |r, c| (r * 7 + c * 3) as f64);
    let (_dir, image) = opened(&map(), &plain());
    let levels = image.pyramid().levels;
    assert!(levels.len() >= 3);
    let all = |image: &MapImage| -> Vec<Vec<f64>> {
        let keys = levels.iter().enumerate().flat_map(|(k, level)| {
            let [rows, cols] = level.tiles();
            (0..rows).flat_map(move |r| (0..cols).map(move |c| key(k as u8, r, c)))
        });
        keys.map(|key| block_on(image.values(key)).unwrap())
            .collect()
    };
    let before = all(&image);
    range(&image);
    assert_eq!(before, all(&image));
}

/// A map read again tells whether its values are others.
#[test]
fn a_map_that_changed_has_another_fingerprint() {
    let of = |peak: f64| {
        let value = move |r: u64, c: u64| {
            if (r, c) == (5, 6) {
                peak
            } else {
                (r + c) as f64
            }
        };
        let (_dir, image) = opened(&MapBuilder::new([80, 80], value), &plain());
        block_on(image.survey(&|| true)).unwrap().unwrap()
    };
    assert_eq!(of(4.0), of(4.0));
    assert_eq!(of(4.0).range, of(5.0).range);
    assert_ne!(of(4.0).fingerprint, of(5.0).fingerprint);
}

#[test]
fn reading_the_range_stops_when_it_is_told_to() {
    let (_dir, image) = opened(&MapBuilder::new([640, 640], |r, _| r as f64), &plain());
    let asked = std::sync::atomic::AtomicU32::new(0);
    let go_on = || asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3;
    assert_eq!(block_on(image.survey(&go_on)).unwrap(), None);
    assert_eq!(asked.into_inner(), 4);
}

// --- what is no map -----------------------------------------------------------------------------

/// What is said of a folder whose `zarr.json` is that of a map with `change` made in it.
fn refusal(change: impl FnOnce(&mut Value)) -> String {
    let dir = tempfile::tempdir().unwrap();
    let mut meta = MapBuilder::new([100, 100], |_, _| 1.0).metadata();
    change(&mut meta);
    std::fs::write(dir.path().join("zarr.json"), meta.to_string()).unwrap();
    open(dir.path(), &plain())
        .expect_err("it is no map")
        .to_string()
}

#[test]
fn what_is_no_map_is_refused_with_what_it_is() {
    let of = |key: &'static str, value: Value| refusal(move |meta| meta[key] = value);
    let chunks = |shape: Value| {
        refusal(move |meta| meta["chunk_grid"]["configuration"]["chunk_shape"] = shape)
    };
    let cases = [
        (of("shape", json!([4, 100, 100])), "3 dimensions"),
        (of("shape", json!([100])), "1 dimension"),
        (of("shape", json!([])), "no dimensions"),
        (of("shape", json!("wide")), "shape"),
        (of("shape", json!([-1, 100])), "shape"),
        (of("shape", json!([0, 100])), "0 x 100 pixels"),
        (of("shape", json!([100, 1])), "100 x 1 pixels"),
        (of("shape", json!([u64::MAX, u64::MAX])), "pixels"),
        (of("shape", json!([1u64 << 40, 2])), "pixels"),
        (of("node_type", json!("group")), "group"),
        (of("zarr_format", json!(2)), "not Zarr v3"),
        (of("data_type", json!("complex64")), "complex64"),
        (of("data_type", json!("bool")), "bool"),
        (of("data_type", json!({"name": "r16"})), "r16"),
        (of("fill_value", json!({"a": 1})), "fill_value"),
        (of("fill_value", json!("nothing")), "fill_value"),
        (of("fill_value", Value::Null), "fill_value"),
        (
            of("codecs", json!([{"name": "bytes"}, {"name": "secret"}])),
            "secret",
        ),
        (of("codecs", json!([])), "codec"),
        (of("codecs", json!(7)), "codecs"),
        (
            of("chunk_grid", json!({"name": "rectangular"})),
            "chunk grid",
        ),
        (chunks(json!([0, 10])), "chunks"),
        (chunks(json!([10])), "chunks"),
        (chunks(json!([1u64 << 40, 1u64 << 40])), "chunk"),
        (chunks(json!([u64::MAX, 2])), "chunk"),
    ];
    for (said, part) in cases {
        assert!(said.contains(part), "{part:?} is not in {said:?}");
        assert!(
            !said.starts_with([':', ' ']) && !said.contains("[]"),
            "{said:?}"
        );
    }
}

#[test]
fn a_folder_without_a_zarr_v3_array_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let said = || open(dir.path(), &plain()).unwrap_err().to_string();
    assert!(said().contains("no zarr.json"), "{}", said());
    std::fs::write(dir.path().join(".zarray"), "{}").unwrap();
    assert!(said().contains("Zarr v2"), "{}", said());
    std::fs::write(dir.path().join("zarr.json"), "{\"zarr_format\": 3,").unwrap();
    assert!(said().contains("zarr.json"), "{}", said());
}

#[test]
fn a_place_that_is_no_place_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    MapBuilder::new([10, 10], |_, _| 1.0).write(dir.path());
    let said = |um, origin| {
        open(dir.path(), &spec(um, origin, None))
            .unwrap_err()
            .to_string()
    };
    for um in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e308] {
        assert!(said(um, [0.0; 2]).contains("um_per_px"), "{um}");
    }
    for origin in [[f64::NAN, 0.0], [0.0, f64::INFINITY]] {
        assert!(said(1.0, origin).contains("origin_um"), "{origin:?}");
    }
}

/// Opening one reads no more than its metadata; what would take too much is said before a byte of
/// it is read.
#[test]
fn a_map_of_too_much_is_not_begun() {
    let dir = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let mut meta = MapBuilder::new([1 << 31, 1 << 31], |_, _| 1.0).metadata();
    for chunk in [[1u64, 1], [1 << 12, 1 << 12]] {
        meta["chunk_grid"]["configuration"]["chunk_shape"] = json!(chunk);
        std::fs::write(dir.path().join("zarr.json"), meta.to_string()).unwrap();
        let said = open(dir.path(), &plain()).unwrap_err().to_string();
        assert!(said.contains("more than Studio reads"), "{said}");
        let fault = block_on(check(&FsStore::new(dir.path())));
        assert_eq!(fault, Some(Fault::Drawing(said)));
    }
    assert!(start.elapsed().as_secs() < 5);
}

#[test]
fn a_chunk_that_is_broken_and_a_tile_that_is_not_there_are_errors() {
    let (dir, image) = opened(&MapBuilder::new([10, 10], |_, _| 1.0), &plain());
    for key in [
        key(0, 1, 0),
        key(0, 0, 9),
        key(9, 0, 0),
        key(0, u32::MAX, u32::MAX),
    ] {
        assert!(block_on(image.values(key)).is_err(), "{key:?}");
    }
    std::fs::write(dir.path().join("c/0/0"), b"not zstd").unwrap();
    assert!(block_on(image.range()).is_err());
    assert!(block_on(image.values(key(0, 0, 0))).is_err());
}

#[test]
fn whole_numbers_are_read_and_told() {
    let map = MapBuilder::new([8, 8], |r, c| (r * 8 + c) as f64).data_type("uint8");
    let map = map.fill(json!(0));
    let (_dir, image) = opened(&map, &spec(1.0, [0.0; 2], Some(0.0)));
    assert_eq!(image.data_type(), "uint8");
    assert_eq!(range(&image), Some([1.0, 63.0]));
    let (_dir, image) = opened(&MapBuilder::new([8, 8], |_, _| 1.0), &plain());
    assert_eq!(image.data_type(), "float32");
}

#[test]
fn a_map_is_no_result() {
    let dir = tempfile::tempdir().unwrap();
    MapBuilder::new([10, 10], |_, _| 1.0).write(dir.path());
    let opened: Result<Opened, _> =
        block_on(voxstrata_io::open_any(Arc::new(FsStore::new(dir.path()))));
    assert!(opened.is_err());
}

// --- what the simulator reads -------------------------------------------------------------------

/// What `check` finds against a map whose `zarr.json` is that of a small one with `change` made in
/// it, and whether zarrs opens it: here it is built as the simulator builds it.
fn judged(change: impl FnOnce(&mut Value)) -> (Option<Fault>, bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut meta = MapBuilder::new([100, 100], |_, _| 1.0).metadata();
    change(&mut meta);
    judged_in(dir.path(), "zarr.json", &meta)
}

fn judged_in(dir: &Path, name: &str, meta: &Value) -> (Option<Fault>, bool) {
    std::fs::write(dir.join(name), meta.to_string()).unwrap();
    let store = zarrs::filesystem::FilesystemStore::new(dir).unwrap();
    let opened = zarrs::array::Array::open(Arc::new(store), "/");
    (block_on(check(&FsStore::new(dir))), opened.is_ok())
}

/// The table of what the simulator reads (`SIMULATOR_READS`) is held against zarrs of its version
/// and features: a codec is refused where zarrs has none of its name, and nowhere else.
#[test]
fn a_codec_is_an_error_of_a_run_where_the_simulator_lacks_it() {
    let float = json!({"name": "bytes", "configuration": {"endian": "little"}});
    let after = |codec: Value| json!([float, codec]);
    let shard = |inner: Value, index: Value| {
        json!([{"name": "sharding_indexed", "configuration": {
            "chunk_shape": [32, 32], "codecs": inner, "index_codecs": index,
        }}])
    };
    let zstd = json!({"name": "zstd", "configuration": {"level": 1, "checksum": false}});
    let gzip = json!({"name": "gzip", "configuration": {"level": 5}});
    let blosc = json!({"name": "blosc", "configuration": {
        "cname": "lz4", "clevel": 5, "shuffle": "shuffle", "typesize": 4, "blocksize": 0,
    }});
    let crc = json!({"name": "crc32c"});
    let transpose = json!({"name": "transpose", "configuration": {"order": [1, 0]}});
    let scaled = json!({"name": "numcodecs.fixedscaleoffset", "configuration": {
        "offset": 0, "scale": 1, "dtype": "f4", "astype": "f4",
    }});
    let shuffle = json!({"name": "numcodecs.shuffle", "configuration": {"elementsize": 4}});
    let spare = json!({"name": "secret", "must_understand": false});
    // the codecs, whether the simulator reads them and whether Studio draws them as well
    let cases = [
        (json!([float]), true, true),
        // (another name of `bytes`)
        (
            json!([{"name": "endian", "configuration": {"endian": "little"}}]),
            true,
            false,
        ),
        (after(zstd.clone()), true, true),
        (after(crc.clone()), true, true),
        (shard(after(zstd.clone()), after(crc.clone())), true, true),
        (after(shuffle), true, false),
        (json!([scaled, float]), true, false),
        (
            json!([{"name": "reshape", "configuration": {"shape": [[0], [1]]}}, float]),
            true,
            false,
        ),
        (json!([{"name": "zarrs.squeeze"}, float]), true, false),
        (json!([{"name": "packbits"}]), true, false),
        (after(spare), true, false),
        (after(gzip.clone()), false, true),
        (after(blosc), false, true),
        (json!([transpose, float]), false, false),
        (after(json!({"name": "secret"})), false, false),
        (
            after(json!({"name": "numcodecs.zlib", "configuration": {"level": 1}})),
            false,
            false,
        ),
        (
            after(json!({"name": "bz2", "configuration": {"level": 1}})),
            false,
            false,
        ),
        (shard(after(gzip.clone()), after(crc)), false, true),
        (shard(after(zstd.clone()), after(gzip)), false, false),
        (json!([zstd]), false, false),
        (json!([float, float]), false, false),
        (json!([]), false, false),
    ];
    for (codecs, runs, draws) in cases {
        let (fault, opens) = judged(|meta| {
            meta["chunk_grid"]["configuration"]["chunk_shape"] = json!([64, 64]);
            meta["codecs"] = codecs.clone();
        });
        assert_eq!(opens, runs, "zarrs, {codecs}");
        match (runs, draws) {
            (true, true) => assert_eq!(fault, None, "{codecs}"),
            (true, false) => assert!(
                matches!(fault, Some(Fault::Drawing(_))),
                "{codecs} {fault:?}"
            ),
            (false, _) => assert!(matches!(fault, Some(Fault::Run(_))), "{codecs} {fault:?}"),
        }
    }
}

/// `Map::read` of the simulator takes these data types of an array of two dimensions.
#[test]
fn a_data_type_is_an_error_of_a_run_where_the_simulator_does_not_take_it() {
    for (name, runs) in [
        ("float32", true),
        ("float64", true),
        ("float16", false),
        ("uint8", false),
        ("int32", false),
        ("bool", false),
    ] {
        let (fault, _) = judged(|meta| {
            meta["data_type"] = json!(name);
            meta["fill_value"] = json!(0);
        });
        match fault {
            None => assert!(runs, "{name}"),
            Some(Fault::Run(why)) => assert!(!runs && why.contains(name), "{name}: {why}"),
            other => panic!("{name}: {other:?}"),
        }
    }
    // the simulator refuses what zarrs does, too
    for (key, value) in [
        ("shape", json!([100, 100, 100])),
        ("shape", json!([1, 100])),
        ("fill_value", json!("nothing")),
        ("node_type", json!("group")),
        ("codecs", json!(7)),
        ("chunk_grid", json!(7)),
        (
            "chunk_grid",
            json!({"name": "regular", "configuration": {"chunk_shape": [0, 9]}}),
        ),
        (
            "chunk_grid",
            json!({"name": "regular", "configuration": {"chunk_shape": [9]}}),
        ),
    ] {
        let (fault, _) = judged(|meta| meta[key] = value.clone());
        assert!(
            matches!(fault, Some(Fault::Run(_))),
            "{key} {value}: {fault:?}"
        );
    }
    // Studio's own bound is none of the simulator's
    let (fault, opens) = judged(|meta| {
        meta["shape"] = json!([8000, 8000]);
        meta["chunk_grid"]["configuration"]["chunk_shape"] = json!([8000, 8000]);
    });
    assert!(
        opens && matches!(fault, Some(Fault::Drawing(_))),
        "{fault:?}"
    );
}

/// The simulator's reader opens an array of Zarr v2 as well, which Studio does not draw.
#[test]
fn a_map_of_zarr_v2_is_judged_as_the_simulator_reads_it() {
    let plain = json!({
        "zarr_format": 2, "shape": [100, 100], "chunks": [64, 64], "dtype": "<f4", "order": "C",
        "compressor": null, "filters": null, "fill_value": 0,
    });
    let with = |key: &str, value: Value| {
        let mut meta = plain.clone();
        meta[key] = value;
        meta
    };
    let scaled = json!({
        "id": "fixedscaleoffset", "offset": 0, "scale": 1, "dtype": "<f4", "astype": "<f4",
    });
    let cases = [
        (plain.clone(), true),
        (with("dtype", json!(">f8")), true),
        (with("compressor", json!({"id": "zstd", "level": 1})), true),
        (with("compressor", json!({"id": "gzip", "level": 1})), false),
        (with("order", json!("F")), false),
        (with("filters", json!([])), true),
        (
            with("filters", json!([{"id": "shuffle", "elementsize": 4}])),
            true,
        ),
        (with("filters", json!([scaled])), true),
        (
            with("filters", json!([scaled, {"id": "zstd", "level": 1}])),
            true,
        ),
        (
            with("filters", json!([{"id": "delta", "dtype": "<f4"}])),
            false,
        ),
        (with("filters", json!([{"id": "crc32c"}])), false),
        (
            with("filters", json!([{"id": "bitround", "keepbits": 3}])),
            false,
        ),
        (
            with("compressor", json!({"id": "shuffle", "elementsize": 4})),
            true,
        ),
        (with("compressor", scaled.clone()), true),
        (with("compressor", json!({"id": "crc32c"})), false),
        (
            with(
                "compressor",
                json!({"id": "blosc", "cname": "lz4", "clevel": 5, "shuffle": 1}),
            ),
            false,
        ),
    ];
    for (meta, runs) in cases {
        let dir = tempfile::tempdir().unwrap();
        let (fault, opens) = judged_in(dir.path(), ".zarray", &meta);
        assert_eq!(opens, runs, "zarrs, {meta}");
        assert_eq!(
            matches!(fault, Some(Fault::Drawing(_))),
            runs,
            "{meta} {fault:?}"
        );
        assert_eq!(
            matches!(fault, Some(Fault::Run(_))),
            !runs,
            "{meta} {fault:?}"
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let (fault, _) = judged_in(dir.path(), ".zarray", &with("dtype", json!("|u1")));
    assert!(matches!(fault, Some(Fault::Run(_))), "{fault:?}");
}

// --- what is kept -------------------------------------------------------------------------------

/// A store that counts what is read of it.
struct Counted(FsStore, AtomicUsize);

impl Store for Counted {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.get(key, range)
    }
}

/// What a map keeps for the next tiles is bounded, and nothing is kept of one that is not shown.
#[test]
fn a_map_keeps_no_more_than_it_says_and_nothing_unless_it_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let map = MapBuilder::new([2100, 1300], |r, c| (r * 7 + c * 3) as f64).chunk([700, 650]);
    map.write(dir.path());
    let store = Arc::new(Counted(FsStore::new(dir.path()), AtomicUsize::new(0)));
    let image = block_on(MapImage::open(store.clone(), &plain())).unwrap();
    let reads = || store.1.swap(0, Ordering::Relaxed);
    // reading the range keeps nothing
    range(&image);
    assert_eq!((reads(), image.pixels_kept()), (1 + 6, 0));
    let levels = image.pyramid().levels;
    let coarse = levels
        .iter()
        .position(|l| l.size.iter().all(|n| *n <= OVERVIEW));
    let coarse = key(coarse.unwrap() as u8, 0, 0);
    let of = |key| block_on(image.values(key)).unwrap();
    let first = [of(key(0, 0, 0)), of(coarse)];
    assert!(image.pixels_kept() > 0);
    reads();
    assert_eq!([of(key(0, 0, 0)), of(coarse)], first);
    assert_eq!(reads(), 0);
    // and none of it is left once it is not shown, though its tiles are read all the same
    image.keep(false);
    assert_eq!(image.pixels_kept(), 0);
    assert_eq!([of(key(0, 0, 0)), of(coarse)], first);
    assert!(reads() > 0);
    assert_eq!(image.pixels_kept(), 0);
    image.keep(true);
    of(coarse);
    assert!(image.pixels_kept() > 0);
}

/// A map of a chunk past the bound is refused, and one of chunks as large as that is not.
#[test]
fn a_chunk_past_the_bound_is_refused() {
    let side = MAX_CHUNK_PIXELS.isqrt();
    let said = |chunk: [u64; 2]| {
        refusal(move |meta| {
            meta["shape"] = json!([side + 1, side + 1]);
            meta["chunk_grid"]["configuration"]["chunk_shape"] = json!(chunk);
        })
    };
    let why = said([side, side + 1]);
    assert!(
        why.contains("4096 x 4097 pixels") && why.contains("4096 x 4096"),
        "{why}"
    );
    // (none of its four chunks is written: each is the fill value)
    let dir = tempfile::tempdir().unwrap();
    let mut meta = MapBuilder::new([1, 1], |_, _| 1.0).metadata();
    meta["shape"] = json!([2 * side, 2 * side]);
    meta["fill_value"] = json!(3);
    meta["chunk_grid"]["configuration"]["chunk_shape"] = json!([side, side]);
    std::fs::write(dir.path().join("zarr.json"), meta.to_string()).unwrap();
    let image = open(dir.path(), &plain()).unwrap();
    assert_eq!(range(&image), Some([3.0, 3.0]));
}

// --- what is said of a broken one ----------------------------------------------------------------

/// What is wrong with a map is said in words: which file it is and what to do, and no error of the
/// program that reads it.
#[test]
fn a_broken_map_is_said_in_words() {
    let dir = tempfile::tempdir().unwrap();
    let map = MapBuilder::new([10, 10], |_, _| 1.0);
    map.write(dir.path());
    let gzip = |meta: &mut Value| {
        meta["codecs"][1] = json!({"name": "gzip", "configuration": {"level": 5}});
    };
    let blosc = |meta: &mut Value| {
        meta["codecs"][1] = json!({"name": "blosc", "configuration": {"cname": "lz4"}});
    };
    let bare = |meta: &mut Value| meta["codecs"] = json!([meta["codecs"][0]]);
    let crc = |meta: &mut Value| meta["codecs"][1] = json!({"name": "crc32c"});
    let zstd = |_: &mut Value| {};
    for change in [&zstd as &dyn Fn(&mut Value), &gzip, &blosc, &bare, &crc] {
        let mut meta = map.metadata();
        change(&mut meta);
        std::fs::write(dir.path().join("zarr.json"), meta.to_string()).unwrap();
        for bytes in [
            &b""[..],
            b"no chunk",
            &[
                0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0, 9, 9, 9, 9, 9, 9, 9, 9, 9,
            ],
        ] {
            std::fs::write(dir.path().join("c/0/0"), bytes).unwrap();
            let image = open(dir.path(), &plain()).unwrap();
            let survey = block_on(image.range()).unwrap_err().to_string();
            let tile = block_on(image.values(key(0, 0, 0)))
                .unwrap_err()
                .to_string();
            // (with what the reader found, which is all anyone learns of it)
            let said = "its chunk c/0/0 is damaged. Write the map again (the reader says: ";
            assert!(
                survey.starts_with(said) && survey.ends_with(')'),
                "{survey}"
            );
            let reason = &survey[said.len()..survey.len() - 1];
            assert!(
                !reason.is_empty() && reason.chars().count() <= 100 && !reason.contains('\n'),
                "{reason:?}"
            );
            // (in words: not as a program prints one of its errors)
            let printed = |word: &str| {
                let inner = word.chars().skip(1).any(char::is_uppercase);
                inner && word.chars().any(char::is_lowercase)
            };
            assert!(
                !reason.contains(['(', '{']) && !reason.split([' ', ':']).any(printed),
                "{reason:?}"
            );
            assert_eq!(tile, survey);
        }
    }
    // a chunk that is there and is no file
    std::fs::remove_file(dir.path().join("c/0/0")).unwrap();
    std::fs::create_dir(dir.path().join("c/0/0")).unwrap();
    let said = block_on(open(dir.path(), &plain()).unwrap().range())
        .unwrap_err()
        .to_string();
    assert!(
        said.starts_with("its chunk c/0/0 cannot be read: it is no file."),
        "{said}"
    );
    // and its metadata
    for name in ["zarr.json", ".zarray"] {
        let dir = tempfile::tempdir().unwrap();
        for text in ["{\"zarr_format\": 3,", "", "no JSON"] {
            std::fs::write(dir.path().join(name), text).unwrap();
            let Some(Fault::Run(said)) = block_on(check(&FsStore::new(dir.path()))) else {
                panic!("{name} {text}");
            };
            // (what the reader of the JSON found stands behind it where there is a reader)
            let advice = format!("its {name} is damaged. Write the map again");
            assert!(said.starts_with(&advice), "{said}");
        }
    }
}

// --- its files ----------------------------------------------------------------------------------

/// The files below `dir`, sorted.
fn files_in(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let below = path.strip_prefix(dir).unwrap();
                out.push(below.to_str().unwrap().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn the_files_of_a_map_are_told_by_its_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let map = MapBuilder::new([700, 1100], |r, c| (r + c + 1) as f64);
    map.write(dir.path());
    let meta = std::fs::read(dir.path().join("zarr.json")).unwrap();
    let mut files = files_of("zarr.json", &meta, 1000).unwrap();
    files.push("zarr.json".into());
    files.sort();
    assert_eq!(files, files_in(dir.path()));

    // the other ways to name a chunk
    let mut meta: Value = serde_json::from_slice(&meta).unwrap();
    meta["shape"] = json!([3, 2]);
    meta["chunk_grid"]["configuration"]["chunk_shape"] = json!([2, 2]);
    meta["chunk_key_encoding"] = json!({"name": "v2"});
    let of = |name: &str, meta: &Value| files_of(name, meta.to_string().as_bytes(), 1000);
    assert_eq!(of("zarr.json", &meta).unwrap(), ["0.0", "1.0"]);
    meta["chunk_key_encoding"] = json!({"name": "default", "configuration": {"separator": "."}});
    assert_eq!(of("zarr.json", &meta).unwrap(), ["c.0.0", "c.1.0"]);
    let old = json!({"zarr_format": 2, "shape": [2, 3], "chunks": [2, 2]});
    assert_eq!(of(".zarray", &old).unwrap(), ["0.0", "0.1"]);
}

#[test]
fn the_files_of_a_hostile_map_are_not_counted_out() {
    let of = |shape: Value, chunk: Value| {
        let meta = json!({
            "zarr_format": 3, "node_type": "array", "shape": shape,
            "chunk_grid": {"name": "regular", "configuration": {"chunk_shape": chunk}},
        });
        files_of("zarr.json", meta.to_string().as_bytes(), 1000)
    };
    let why = of(json!([u64::MAX, u64::MAX]), json!([1, 1])).unwrap_err();
    assert!(why.contains("more than"), "{why}");
    assert!(of(json!([1001, 1]), json!([1, 1])).is_err());
    assert_eq!(of(json!([1000, 1]), json!([1, 1])).unwrap().len(), 1000);
    for (shape, chunk) in [
        (json!([2, 2]), json!([0, 1])),
        (json!([2, 2]), json!([1])),
        (json!([1, 1, 1]), json!([1, 1, 1])),
        (json!([-1, 2]), json!([1, 1])),
        (json!("a"), json!(null)),
    ] {
        assert!(of(shape.clone(), chunk).is_err(), "{shape}");
    }
    assert!(files_of("zarr.json", b"{", 10).is_err());
}

/// `meta` as a document of `bytes` bytes, which reads as well: blanks follow it.
fn padded(meta: &Value, bytes: usize) -> Vec<u8> {
    let mut meta = meta.to_string().into_bytes();
    meta.resize(bytes, b' ');
    meta
}

#[test]
fn the_metadata_of_a_map_past_their_limit_are_refused() {
    let map = MapBuilder::new([10, 10], |_, _| 1.0);
    let dir = tempfile::tempdir().unwrap();
    map.write(dir.path());
    let large = padded(&map.metadata(), (1 << 20) + 1);
    std::fs::write(dir.path().join("zarr.json"), large).unwrap();
    let why = format!("{:?}", block_on(check(&FsStore::new(dir.path()))));
    assert!(why.contains("1 MiB"), "{why}");
    let why = open(dir.path(), &plain()).expect_err("it is refused");
    assert!(why.to_string().contains("1 MiB"), "{why}");
}

#[test]
fn the_metadata_of_a_store_past_their_limit_are_refused() {
    let map = MapBuilder::new([10, 10], |_, _| 1.0);
    let dir = tempfile::tempdir().unwrap();
    map.write(dir.path());
    let large = padded(&map.metadata(), (32 << 20) + 1);
    for name in ["zarr.json", ".zattrs"] {
        std::fs::write(dir.path().join(name), &large).unwrap();
    }
    // from a host that says how long they are, from one that does not, and on the disk
    let host = voxstrata_devhost::serve(dir.path().to_owned(), 0).unwrap();
    let path = dir.path().display().to_string();
    for place in [host.url(""), host.url("/gzip"), path] {
        let store = zarr3::store_at(&place, None);
        let read = block_on(zarr3::metadata(store.as_ref(), ""));
        let why = read.err().map(|why| why.to_string()).unwrap_or_default();
        assert!(why.contains("32 MiB"), "{place}: {why}");
        assert!(block_on(zarr3::metadata_if_any(store.as_ref(), "")).is_err());
        // (a slide's, of Zarr v2)
        let old = block_on(voxstrata_io::zarr2::attributes(store.as_ref(), ""));
        assert!(old.is_err(), "{place}");
    }
}

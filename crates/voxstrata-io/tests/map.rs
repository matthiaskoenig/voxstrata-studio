//! The maps of a scene: where one lies, the range of its values, its tiles, and what is said of a
//! folder that holds none.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use contracts::MapSpec;
use pollster::block_on;
use serde_json::{Value, json};
use voxstrata_io::map::{MAX_DRAWN, MapImage, TILE};
use voxstrata_io::testing::MapBuilder;
use voxstrata_io::zarr3::FsStore;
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

/// Of a map past the most pixels every nth is drawn, at the place it has, and the range is theirs.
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
    // (pixel (1, 1) is not among them)
    assert_eq!(range(&image), Some([0.0, (8199 + 87) as f64]));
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

/// The coarse tiles are the same whether the range was read before, which keeps them, or not.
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
    for chunk in [[1u64, 1], [1 << 14, 1 << 13]] {
        meta["chunk_grid"]["configuration"]["chunk_shape"] = json!(chunk);
        std::fs::write(dir.path().join("zarr.json"), meta.to_string()).unwrap();
        let image = open(dir.path(), &plain()).expect("its metadata is in order");
        let said = block_on(image.range()).unwrap_err().to_string();
        assert!(said.contains("more than Studio reads"), "{said}");
        let tile = block_on(image.values(key(0, 0, 0)));
        assert!(tile.is_err());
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
    assert_eq!((image.data_type(), image.runs()), ("uint8", false));
    assert_eq!(range(&image), Some([1.0, 63.0]));
    let (_dir, image) = opened(&MapBuilder::new([8, 8], |_, _| 1.0), &plain());
    assert_eq!((image.data_type(), image.runs()), ("float32", true));
}

#[test]
fn a_map_is_no_result() {
    let dir = tempfile::tempdir().unwrap();
    MapBuilder::new([10, 10], |_, _| 1.0).write(dir.path());
    let opened: Result<Opened, _> =
        block_on(voxstrata_io::open_any(Arc::new(FsStore::new(dir.path()))));
    assert!(opened.is_err());
}

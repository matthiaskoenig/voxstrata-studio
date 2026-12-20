//! Volume sources cut bricks (core plus a clamped apron) out of multiscale fields.

use std::sync::Arc;

use voxstrata_data::volume::{BrickSource, Synthetic, ZarrField, assemble_brick};
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};
use zarrs::array::{ArrayBuilder, ArraySubset, data_type};
use zarrs::filesystem::FilesystemStore;

fn texel(b: &[f32], i: u32, j: u32, k: u32) -> f32 {
    b[(i + BRICK * (j + BRICK * k)) as usize]
}

/// The value of voxel (x, y, z): every voxel distinct, exact in f32.
fn code(x: u32, y: u32, z: u32) -> f32 {
    (x + 1000 * y + 100_000 * z) as f32
}

#[test]
fn a_brick_is_its_core_plus_an_apron_clamped_at_the_grid() {
    let grid = VolumeGrid {
        dims: [100, 70, 10],
        levels: 1,
        voxel_size: 1.0,
        origin: glam::Vec3::ZERO,
    };
    let fetch = |lo: [u32; 3], hi: [u32; 3]| {
        let mut out = Vec::new();
        for z in lo[2]..hi[2] {
            for y in lo[1]..hi[1] {
                for x in lo[0]..hi[0] {
                    out.push(code(x, y, z));
                }
            }
        }
        Ok(out)
    };
    let b = assemble_brick(
        &grid,
        BrickKey {
            time: 0,
            level: 0,
            brick: [0, 0, 0],
        },
        fetch,
    )
    .unwrap();
    assert_eq!(b.len() as u32, BRICK.pow(3));
    assert_eq!(
        texel(&b, 1, 1, 1),
        code(0, 0, 0),
        "the core starts after the apron"
    );
    assert_eq!(
        texel(&b, 0, 0, 0),
        code(0, 0, 0),
        "the apron repeats the edge of the grid"
    );
    assert_eq!(
        texel(&b, 63, 2, 3),
        code(62, 1, 2),
        "the apron reaches into the next brick"
    );
    assert_eq!(
        texel(&b, 5, 5, 20),
        code(4, 4, 9),
        "beyond the grid the last voxel repeats"
    );
    let b = assemble_brick(
        &grid,
        BrickKey {
            time: 0,
            level: 0,
            brick: [1, 1, 0],
        },
        fetch,
    )
    .unwrap();
    assert_eq!(texel(&b, 0, 0, 1), code(CORE - 1, CORE - 1, 0));
    assert_eq!(
        texel(&b, 1 + 37, 1 + 7, 1),
        code(99, 69, 0),
        "the last voxel of the grid"
    );
    assert_eq!(texel(&b, 60, 60, 1), code(99, 69, 0));
}

#[test]
fn the_synthetic_volume_has_1_6e9_voxels_with_empty_space_and_moves_in_time() {
    let s = Synthetic::new(1170, 6, 50);
    let g = s.grid();
    assert_eq!(g.dims, [1170, 1170, 1170]);
    assert!(u64::from(g.dims[0]).pow(3) > 1_600_000_000);
    assert_eq!(g.bricks(5), [1, 1, 1], "the coarsest level is one brick");
    assert_eq!(s.times(), 50);
    let coarse = s
        .brick(BrickKey {
            time: 0,
            level: 5,
            brick: [0, 0, 0],
        })
        .unwrap();
    let later = s
        .brick(BrickKey {
            time: 25,
            level: 5,
            brick: [0, 0, 0],
        })
        .unwrap();
    let [lo, hi] = s.value_range();
    assert!(coarse.iter().all(|v| (lo..=hi).contains(v)));
    let empty = coarse.iter().filter(|v| **v < 0.02 * hi).count();
    assert!(
        empty > coarse.len() / 4,
        "a quarter or more is empty: {empty}"
    );
    assert!(coarse.iter().any(|v| *v > 0.5 * hi), "and some is bright");
    assert_ne!(coarse, later, "the field moves");
}

/// A result/5 store of one field with two levels and three times, value = code(x, y, z) + 1e6 t.
fn store(dir: &std::path::Path) {
    let root = serde_json::json!({
        "zarr_format": 3,
        "node_type": "group",
        "attributes": {"voxstrata": {
            "contract": "result/5",
            "grid": {"min_um": [10.0, 20.0, 30.0], "voxel_um": 5.0, "dims": [70, 40, 9]},
            "times": [0.0, 1.0, 2.0],
            "fields": ["f"]
        }}
    });
    std::fs::write(dir.join("zarr.json"), root.to_string()).unwrap();
    std::fs::create_dir_all(dir.join("fields/f")).unwrap();
    let field = serde_json::json!({"zarr_format": 3, "node_type": "group", "attributes": {
        "voxstrata": {"units": "mM"},
        "ome": {"version": "0.5", "multiscales": [{"name": "f", "datasets": [{"path": "0"}, {"path": "1"}]}]}
    }});
    std::fs::write(dir.join("fields/f/zarr.json"), field.to_string()).unwrap();
    let storage = Arc::new(FilesystemStore::new(dir).unwrap());
    for level in 0..2u32 {
        let dims = [70u32, 40, 9].map(|d| d.div_ceil(1 << level));
        let shape = vec![
            3,
            u64::from(dims[2]),
            u64::from(dims[1]),
            u64::from(dims[0]),
        ];
        let array = ArrayBuilder::new(
            shape.clone(),
            vec![1, 8, 16, 16],
            data_type::float32(),
            f32::NAN,
        )
        .build(storage.clone(), &format!("/fields/f/{level}"))
        .unwrap();
        array.store_metadata().unwrap();
        let mut values = Vec::new();
        for t in 0..3 {
            for z in 0..dims[2] {
                for y in 0..dims[1] {
                    for x in 0..dims[0] {
                        values.push(code(x, y, z) + 1e6 * t as f32);
                    }
                }
            }
        }
        let all = ArraySubset::new_with_shape(shape);
        array.store_array_subset(&all, values.as_slice()).unwrap();
    }
}

#[test]
fn a_result_store_field_reads_as_bricks() {
    let dir = tempfile::tempdir().unwrap();
    store(dir.path());
    let field = ZarrField::open(dir.path(), "f").unwrap();
    let g = field.grid();
    assert_eq!((g.dims, g.levels, g.voxel_size), ([70, 40, 9], 2, 5.0));
    assert_eq!(g.origin, glam::Vec3::new(10.0, 20.0, 30.0));
    assert_eq!(field.times(), 3);
    assert_eq!(field.time_values(), vec![0.0, 1.0, 2.0]);
    assert_eq!(
        (field.units().as_str(), field.time_unit().as_str()),
        ("mM", "s")
    );
    assert_eq!(
        voxstrata_data::volume::result_fields(dir.path()).unwrap(),
        vec![voxstrata_data::volume::FieldInfo {
            name: "f".to_owned(),
            units: "mM".to_owned()
        }]
    );
    assert_eq!(
        field.value_range(),
        [0.0, code(34, 19, 4) + 2e6],
        "from the coarsest level"
    );
    let b = field
        .brick(BrickKey {
            time: 2,
            level: 0,
            brick: [1, 0, 0],
        })
        .unwrap();
    assert_eq!(texel(&b, 1, 1, 1), code(62, 0, 0) + 2e6);
    assert_eq!(texel(&b, 1 + 7, 1 + 39, 1 + 8), code(69, 39, 8) + 2e6);
    let b = field
        .brick(BrickKey {
            time: 1,
            level: 1,
            brick: [0, 0, 0],
        })
        .unwrap();
    assert_eq!(
        texel(&b, 35, 20, 5),
        code(34, 19, 4) + 1e6,
        "level 1 is its own array"
    );
    assert!(ZarrField::open(dir.path(), "missing").is_err());
}

#[test]
fn the_pure_rust_reader_cuts_the_same_bricks() {
    use voxstrata_data::volume::{ResultField, store_fields};
    use voxstrata_data::zarr3::FsStore;
    let dir = tempfile::tempdir().unwrap();
    store(dir.path());
    let ours =
        pollster::block_on(ResultField::open(Arc::new(FsStore::new(dir.path())), "f")).unwrap();
    let zarrs = ZarrField::open(dir.path(), "f").unwrap();
    assert_eq!(ours.grid(), zarrs.grid());
    assert_eq!(ours.time_values(), zarrs.time_values());
    assert_eq!(ours.value_range(), zarrs.value_range());
    assert_eq!(ours.units(), "mM");
    let g = ours.grid();
    for level in 0..2u8 {
        let [bx, by, bz] = g.bricks(level.into());
        for t in [0, 2] {
            for brick in [[0, 0, 0], [bx - 1, by - 1, bz - 1]] {
                let key = BrickKey {
                    time: t,
                    level,
                    brick,
                };
                assert_eq!(
                    ours.brick(key).unwrap(),
                    zarrs.brick(key).unwrap(),
                    "{key:?}"
                );
                let blocking = pollster::block_on(ours.brick_async(key)).unwrap();
                assert_eq!(blocking, zarrs.brick(key).unwrap());
            }
        }
    }
    assert_eq!(
        pollster::block_on(store_fields(&FsStore::new(dir.path()))).unwrap(),
        voxstrata_data::volume::result_fields(dir.path()).unwrap()
    );
}

/// A store that records the keys it was asked for.
struct Recording(
    voxstrata_data::zarr3::FsStore,
    std::sync::Mutex<Vec<String>>,
);

impl voxstrata_data::zarr3::Store for Recording {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: voxstrata_data::zarr3::ByteRange,
    ) -> voxstrata_data::zarr3::BoxFuture<'a, Result<Option<Vec<u8>>, voxstrata_data::DataError>>
    {
        self.1.lock().unwrap().push(key.to_owned());
        self.0.get(key, range)
    }
}

#[test]
fn a_field_opens_the_levels_its_multiscales_list_and_asks_for_no_other() {
    use voxstrata_data::volume::ResultField;
    use voxstrata_data::zarr3::FsStore;
    let dir = tempfile::tempdir().unwrap();
    store(dir.path());
    let recording = Arc::new(Recording(FsStore::new(dir.path()), Default::default()));
    let field = pollster::block_on(ResultField::open(recording.clone(), "f")).unwrap();
    assert_eq!(field.grid().levels, 2);
    let asked = recording.1.lock().unwrap().clone();
    // in a browser every missing key is a 404 in the console
    assert!(
        !asked.iter().any(|k| k.starts_with("fields/f/2")),
        "{asked:?}"
    );
}

/// A store whose reads arrive a poll later, as fetches do, recording the chunk keys.
struct Slow(
    voxstrata_data::zarr3::FsStore,
    std::sync::Mutex<Vec<String>>,
);

impl voxstrata_data::zarr3::Store for Slow {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: voxstrata_data::zarr3::ByteRange,
    ) -> voxstrata_data::zarr3::BoxFuture<'a, Result<Option<Vec<u8>>, voxstrata_data::DataError>>
    {
        self.1.lock().unwrap().push(key.to_owned());
        let mut yielded = false;
        let read = self.0.get(key, range);
        Box::pin(async move {
            std::future::poll_fn(|cx| {
                if yielded {
                    std::task::Poll::Ready(())
                } else {
                    yielded = true;
                    cx.waker().wake_by_ref();
                    std::task::Poll::Pending
                }
            })
            .await;
            read.await
        })
    }
}

#[test]
fn bricks_read_at_once_fetch_and_decode_each_chunk_once() {
    use voxstrata_data::volume::ResultField;
    use voxstrata_data::zarr3::FsStore;
    let dir = tempfile::tempdir().unwrap();
    store(dir.path());
    let slow = Arc::new(Slow(FsStore::new(dir.path()), Default::default()));
    let field = pollster::block_on(ResultField::open(slow.clone(), "f")).unwrap();
    slow.1.lock().unwrap().clear();
    let [bx, by, bz] = field.grid().bricks(0);
    let keys: Vec<BrickKey> = (0..bz)
        .flat_map(|z| (0..by).flat_map(move |y| (0..bx).map(move |x| [x, y, z])))
        .map(|brick| BrickKey {
            time: 1,
            level: 0,
            brick,
        })
        .collect();
    assert!(keys.len() > 1);
    let bricks = pollster::block_on(futures_util::future::join_all(
        keys.iter().map(|k| field.brick_async(*k)),
    ));
    for (k, b) in keys.iter().zip(bricks) {
        assert_eq!(b.unwrap(), field.brick(*k).unwrap());
    }
    let asked = slow.1.lock().unwrap().clone();
    let mut unique = asked.clone();
    unique.sort();
    unique.dedup();
    // the second pass (brick) came from the cache
    assert_eq!(asked.len(), unique.len(), "{asked:?}");
}

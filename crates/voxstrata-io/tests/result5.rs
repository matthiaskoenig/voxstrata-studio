//! result/5 stores: their images, written times, vessels and totals, read by both readers.

use std::path::Path;
use std::sync::Arc;

use voxstrata_data::DataError;
use voxstrata_io::result5::{ResultStore, TotalGroup};
use voxstrata_io::testing::{Result5Builder, TotalSpec, VesselSpec};
use voxstrata_io::zarr3::{BoxFuture, ByteRange, FsStore, Store};
use voxstrata_render::volume::{BRICK, BrickKey};

/// The value of voxel (x, y, z) at time t: every voxel distinct, exact in f32.
fn code(t: u32, x: u32, y: u32, z: u32) -> f32 {
    (x + 100 * y + 10_000 * z) as f32 + 1e6 * t as f32
}

fn texel(b: &[f32], i: u32, j: u32, k: u32) -> f32 {
    b[(i + BRICK * (j + BRICK * k)) as usize]
}

/// A store of 40 x 24 x 9 voxels of 5 um (three levels in chunks of 16) with four output times.
fn builder() -> Result5Builder {
    Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0, 2.0, 4.0])
        .field("glucose", "mM", |t, z, y, x| code(t, x, y, z))
        .property("pressure", "Pa", |z, y, x| 100.0 + code(0, x, y, z))
}

/// The files of a directory without its path: the pure-Rust reader reads them, as in the browser.
struct Plain(FsStore);

impl Store for Plain {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        self.0.get(key, range)
    }
}

fn open(dir: &Path) -> ResultStore {
    pollster::block_on(ResultStore::open(Arc::new(FsStore::new(dir)))).unwrap()
}

fn open_plain(dir: &Path) -> ResultStore {
    pollster::block_on(ResultStore::open(Arc::new(Plain(FsStore::new(dir))))).unwrap()
}

fn error_of(dir: &Path) -> String {
    match pollster::block_on(ResultStore::open(Arc::new(FsStore::new(dir)))) {
        Ok(_) => panic!("the store opened"),
        Err(e) => e.to_string(),
    }
}

/// Change the root attributes of the store in `dir`.
fn patch_root(dir: &Path, change: impl FnOnce(&mut serde_json::Value)) {
    let path = dir.join("zarr.json");
    let mut root: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    change(&mut root["attributes"]);
    std::fs::write(&path, root.to_string()).unwrap();
}

#[test]
fn a_result5_store_lists_its_images_with_names_units_and_kinds() {
    let dir = tempfile::tempdir().unwrap();
    builder().write(dir.path());
    let store = open(dir.path());
    let images = store.images();
    let names: Vec<&str> = images.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["glucose", "pressure"]);
    assert_eq!(images[0].long_name, "glucose (long)");
    assert_eq!(images[0].units, "mM");
    assert_eq!(images[0].kind, contracts::ImageKind::Field);
    assert_eq!(images[1].units, "Pa");
    assert_eq!(images[1].kind, contracts::ImageKind::Property);
    assert_eq!(store.meta().times, vec![0.0, 1.0, 2.0, 4.0]);
    let field = pollster::block_on(store.field("glucose")).unwrap();
    let g = field.grid();
    assert_eq!((g.dims, g.levels, g.voxel_size), ([40, 24, 9], 3, 5.0));
    assert_eq!(field.units(), "mM");
    let pressure = pollster::block_on(store.field("pressure")).unwrap();
    assert_eq!((pressure.times(), pressure.written()), (1, 1));
    let b = pressure
        .brick(BrickKey {
            time: 0,
            level: 0,
            brick: [0, 0, 0],
        })
        .unwrap();
    assert_eq!(texel(&b, 1 + 3, 1 + 2, 1 + 1), 100.0 + code(0, 3, 2, 1));
    assert!(pollster::block_on(store.field("missing")).is_err());
}

#[test]
fn a_kept_input_is_read_up_to_a_limit() {
    // (a store on a server may say any size, and all of it would be held in the memory)
    let dir = tempfile::tempdir().unwrap();
    builder().write(dir.path());
    std::fs::create_dir(dir.path().join("inputs")).unwrap();
    std::fs::write(
        dir.path().join("inputs/study.json"),
        vec![b' '; (1 << 20) + 1],
    )
    .unwrap();
    std::fs::write(dir.path().join("inputs/cell.xml"), b"<sbml/>").unwrap();
    for store in [open(dir.path()), open_plain(dir.path())] {
        let small = pollster::block_on(store.input_within("inputs/cell.xml", 1 << 20));
        assert_eq!(small.unwrap(), b"<sbml/>");
        let large = pollster::block_on(store.input_within("inputs/study.json", 1 << 20));
        // (a store on the disk names the whole path)
        let large = large.unwrap_err().to_string();
        let said = "inputs/study.json is larger than 1 MiB, the most Studio reads of it";
        assert!(large.ends_with(said), "{large}");
        assert!(pollster::block_on(store.input("inputs/study.json")).is_ok());
        let none = pollster::block_on(store.input("inputs/none.json")).unwrap_err();
        assert_eq!(none.to_string(), "the store holds no inputs/none.json");
    }
}

#[test]
fn another_contract_is_refused_naming_its_version() {
    let dir = tempfile::tempdir().unwrap();
    builder().write(dir.path());
    patch_root(dir.path(), |a| {
        a["voxstrata"]["contract"] = "result/9".into()
    });
    let e = error_of(dir.path());
    assert!(e.contains("result/9"), "{e}");
}

#[test]
fn a_slidesim_store_is_refused_with_the_contracts_message() {
    let dir = tempfile::tempdir().unwrap();
    builder().write(dir.path());
    patch_root(dir.path(), |a| {
        let meta = a["voxstrata"].take();
        *a = serde_json::json!({ "slidesim": meta });
    });
    assert_eq!(error_of(dir.path()), contracts::PRE_VOXSTRATA_REFUSED);
}

#[test]
fn an_image_with_level_0_at_some_times_names_the_finest_level_of_each() {
    // the engine writes the finest level at some output times only (bile-200um: every 60th);
    // the others hold the coarser levels
    let dir = tempfile::tempdir().unwrap();
    builder().level0_every(2).write(dir.path());
    for store in [open(dir.path()), open_plain(dir.path())] {
        let field = pollster::block_on(store.field("glucose")).unwrap();
        assert_eq!(field.grid().levels, 3);
        assert_eq!(
            (0..4).map(|t| field.finest_level(t)).collect::<Vec<_>>(),
            [0, 1, 0, 1]
        );
    }
    // a store whose levels are written at every time
    let dir = tempfile::tempdir().unwrap();
    builder().write(dir.path());
    let field = pollster::block_on(open(dir.path()).field("glucose")).unwrap();
    assert_eq!(
        (0..4).map(|t| field.finest_level(t)).collect::<Vec<_>>(),
        [0, 0, 0, 0]
    );
}

#[test]
fn a_time_not_written_reads_as_missing_not_as_nan() {
    let dir = tempfile::tempdir().unwrap();
    builder().written(2).write(dir.path());
    for store in [open(dir.path()), open_plain(dir.path())] {
        let field = pollster::block_on(store.field("glucose")).unwrap();
        assert_eq!((field.times(), field.written()), (4, 2));
        let key = |time| BrickKey {
            time,
            level: 0,
            brick: [0, 0, 0],
        };
        assert!(matches!(field.brick(key(3)), Err(DataError::NotWritten)));
        assert!(matches!(
            pollster::block_on(field.brick_async(key(2))),
            Err(DataError::NotWritten)
        ));
        assert!(matches!(
            pollster::block_on(field.sample(2, 0, [1, 1, 1])),
            Err(DataError::NotWritten)
        ));
        assert_eq!(
            texel(&field.brick(key(1)).unwrap(), 2, 2, 2),
            code(1, 1, 1, 1)
        );
    }
}

#[test]
fn refresh_sees_new_times() {
    let dir = tempfile::tempdir().unwrap();
    builder().written(2).write(dir.path());
    let store = open(dir.path());
    let field = pollster::block_on(store.field("glucose")).unwrap();
    assert!(!pollster::block_on(store.refresh()).unwrap(), "nothing new");
    builder().written(3).write(dir.path());
    assert!(pollster::block_on(store.refresh()).unwrap());
    assert_eq!(field.written(), 3, "a field already open sees it too");
    assert_eq!(store.meta().written, Some(3));
    let b = field
        .brick(BrickKey {
            time: 2,
            level: 0,
            brick: [0, 0, 0],
        })
        .unwrap();
    assert_eq!(texel(&b, 1, 1, 1), code(2, 0, 0, 0));
}

#[test]
fn a_store_made_again_in_place_must_be_opened_again() {
    let of = |started: &str| {
        builder().provenance(serde_json::json!({
            "run": {"started_utc": started, "ended_utc": null}
        }))
    };
    let first = "2026-12-20T10:00:00Z";
    let remakes: [(&str, Result5Builder); 3] = [
        ("another run of the same study", of("2026-12-21T10:00:00Z")),
        (
            "other times",
            Result5Builder::new([40, 24, 9], 5.0, &[0.0, 3.0, 5.0]).field(
                "glucose",
                "mM",
                |t, z, y, x| code(t, x, y, z),
            ),
        ),
        ("fewer times written", of(first).written(1)),
    ];
    for (what, remake) in remakes {
        let dir = tempfile::tempdir().unwrap();
        of(first).written(3).write(dir.path());
        let store = open(dir.path());
        remake.write(dir.path());
        let e = pollster::block_on(store.refresh()).unwrap_err();
        assert!(
            matches!(e, voxstrata_io::IoError::Data(DataError::MadeAgain)),
            "{what}: {e:?}"
        );
        assert_eq!(store.written(), 3, "{what}");
        assert!(open(dir.path()).written() > 0, "{what}: it opens again");
    }
}

#[test]
fn a_store_that_grows_names_the_finest_level_and_extent_of_its_new_times() {
    // a run still writing, its level 0 at every second time: the times written since the store
    // opened draw from their own finest level, not the coarsest
    let dir = tempfile::tempdir().unwrap();
    builder().level0_every(2).written(2).write(dir.path());
    for (store, plain) in [(open(dir.path()), false), (open_plain(dir.path()), true)] {
        let field = pollster::block_on(store.field("glucose")).unwrap();
        assert_eq!(field.finest_level(1), 1, "plain {plain}");
        builder().level0_every(2).written(4).write(dir.path());
        assert!(pollster::block_on(store.refresh()).unwrap());
        assert_eq!(
            (0..4).map(|t| field.finest_level(t)).collect::<Vec<_>>(),
            [0, 1, 0, 1],
            "plain {plain}"
        );
        // the extent of a time: of the finest level it holds
        let at_2 = field.extent_at(2).expect("time 2's extent");
        assert_eq!(
            at_2,
            [code(2, 0, 0, 0), code(2, 39, 23, 8)],
            "plain {plain}"
        );
        builder().level0_every(2).written(2).write(dir.path());
    }
}

#[test]
fn a_level_a_time_does_not_hold_is_not_read_as_nan() {
    let dir = tempfile::tempdir().unwrap();
    builder().level0_every(2).write(dir.path());
    for store in [open(dir.path()), open_plain(dir.path())] {
        let field = pollster::block_on(store.field("glucose")).unwrap();
        let key = |time, level| BrickKey {
            time,
            level,
            brick: [0, 0, 0],
        };
        assert!(matches!(field.brick(key(1, 0)), Err(DataError::NotWritten)));
        assert!(field.brick(key(1, 1)).is_ok());
        assert!(field.brick(key(2, 0)).is_ok());
    }
}

#[test]
fn refresh_forgets_missing_chunks_and_changed_shard_indices() {
    let dir = tempfile::tempdir().unwrap();
    // at first time 1 is empty (no shard) and time 0 has values only below x = 16 (a shard
    // index with empty inner chunks)
    let partial = |t: u32, z: u32, y: u32, x: u32| {
        if t == 1 || x >= 16 {
            f32::NAN
        } else {
            code(t, x, y, z)
        }
    };
    Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0, 2.0, 4.0])
        .field("glucose", "mM", partial)
        .written(2)
        .write(dir.path());
    let store = open_plain(dir.path());
    let field = pollster::block_on(store.field("glucose")).unwrap();
    let key = |time| BrickKey {
        time,
        level: 0,
        brick: [0, 0, 0],
    };
    assert!(texel(&field.brick(key(1)).unwrap(), 2, 2, 2).is_nan());
    assert!(texel(&field.brick(key(0)).unwrap(), 1 + 20, 1, 1).is_nan());
    builder().written(2).write(dir.path());
    assert!(!pollster::block_on(store.refresh()).unwrap());
    assert_eq!(
        texel(&field.brick(key(1)).unwrap(), 2, 2, 2),
        code(1, 1, 1, 1),
        "the shard that was missing"
    );
    assert_eq!(
        texel(&field.brick(key(0)).unwrap(), 1 + 20, 1, 1),
        code(0, 20, 0, 0),
        "the shard with more inner chunks"
    );
}

#[test]
fn both_readers_agree_on_a_partly_written_store() {
    let dir = tempfile::tempdir().unwrap();
    builder().written(2).write(dir.path());
    let (zarrs, ours) = (open(dir.path()), open_plain(dir.path()));
    for name in ["glucose", "pressure"] {
        let a = pollster::block_on(zarrs.field(name)).unwrap();
        let b = pollster::block_on(ours.field(name)).unwrap();
        assert_eq!(a.grid(), b.grid());
        assert_eq!(a.time_values(), b.time_values());
        assert_eq!(a.value_range(), b.value_range());
        assert_eq!((a.times(), a.written()), (b.times(), b.written()));
        let g = a.grid();
        for level in 0..g.levels as u8 {
            let [bx, by, bz] = g.bricks(level.into());
            for time in 0..a.times() {
                for x in 0..bx {
                    for y in 0..by {
                        for z in 0..bz {
                            let key = BrickKey {
                                time,
                                level,
                                brick: [x, y, z],
                            };
                            match (a.brick(key), b.brick(key)) {
                                (Ok(p), Ok(q)) => assert!(
                                    p.iter().zip(&q).all(|(p, q)| p.to_bits() == q.to_bits()),
                                    "{name} {key:?}"
                                ),
                                (Err(DataError::NotWritten), Err(DataError::NotWritten)) => {}
                                (p, q) => panic!("{name} {key:?}: {p:?} against {q:?}"),
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn vessels_and_totals_read_as_written() {
    let dir = tempfile::tempdir().unwrap();
    let vessels = VesselSpec {
        start: vec![[0.0, 0.0, 0.0], [10.0, 5.0, 2.5]],
        end: vec![[10.0, 5.0, 2.5], [30.0, 5.0, 2.5]],
        radius: vec![4.0, 2.5],
        tree: vec![0, 1],
        flow: vec![1.5e3, -2.0e3],
        trees: vec!["A".into(), "V".into()],
        lumen: vec![("glucose".into(), vec![vec![1.0, 2.0]; 4])],
    };
    let totals = vec![
        TotalSpec {
            name: "glucose.amount.blood".into(),
            long_name: Some("glucose in the blood".into()),
            units: "mM um^3".into(),
            values: vec![1.0, 2.0, 3.0, 4.0, 5.0],
        },
        TotalSpec {
            name: "glucose.residual".into(),
            long_name: None,
            units: "1".into(),
            values: vec![0.0, 1e-15, 2e-15, 3e-15, 4e-15],
        },
    ];
    builder()
        .vessels(vessels.clone())
        .totals(vec![0.0, 0.5, 1.0, 2.0, 4.0], totals)
        .written(3)
        .write(dir.path());
    let store = open(dir.path());
    let v = store.vessels().expect("the vessels");
    assert_eq!(v.start, vec![[0.0, 0.0, 0.0], [10.0, 5.0, 2.5]]);
    assert_eq!(v.end, vec![[10.0, 5.0, 2.5], [30.0, 5.0, 2.5]]);
    assert_eq!(v.radius, vec![4.0, 2.5]);
    assert_eq!(v.tree, vec![0, 1]);
    assert_eq!(v.flow, vec![1.5e3, -2.0e3]);
    assert_eq!(v.trees, vec!["A", "V"]);
    assert_eq!(
        pollster::block_on(v.lumen("glucose", 2)).unwrap(),
        vec![1.0, 2.0]
    );
    assert!(
        pollster::block_on(v.lumen("glucose", 3)).is_err(),
        "not written"
    );
    let t = pollster::block_on(store.totals())
        .unwrap()
        .expect("the totals");
    assert_eq!(t.time, vec![0.0, 0.5, 1.0, 2.0, 4.0]);
    assert_eq!(t.series.len(), 2);
    assert_eq!(t.series[0].name, "glucose.amount.blood");
    assert_eq!(
        t.series[0].long_name.as_deref(),
        Some("glucose in the blood")
    );
    assert_eq!(t.series[0].units, "mM um^3");
    assert_eq!(t.series[0].group, TotalGroup::Amounts);
    assert_eq!(t.series[0].values, vec![1.0, 2.0, 3.0, 4.0, 5.0]);
    assert_eq!(t.series[1].long_name, None);
    assert_eq!(t.series[1].group, TotalGroup::Balance);
    assert_eq!(t.series[1].values[1], 1e-15, "f64, not f32");
    // a store without them
    let bare = tempfile::tempdir().unwrap();
    builder().write(bare.path());
    let store = open(bare.path());
    assert!(store.vessels().is_none());
    assert!(pollster::block_on(store.totals()).unwrap().is_none());
}

#[test]
fn sample_reads_the_float32_value_and_none_in_lumens() {
    let dir = tempfile::tempdir().unwrap();
    let odd = |t: u32, z: u32, y: u32, x: u32| {
        if (x, y, z) == (5, 6, 7) {
            f32::NAN
        } else {
            1e-9 * (1.0 + code(t, x, y, z))
        }
    };
    Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0])
        .field("tiny", "mM", odd)
        .write(dir.path());
    for store in [open(dir.path()), open_plain(dir.path())] {
        let field = pollster::block_on(store.field("tiny")).unwrap();
        let v = pollster::block_on(field.sample(1, 0, [33, 20, 8]))
            .unwrap()
            .unwrap();
        assert_eq!(v.to_bits(), odd(1, 8, 20, 33).to_bits());
        assert_eq!(
            pollster::block_on(field.sample(1, 0, [5, 6, 7])).unwrap(),
            None
        );
    }
}

#[test]
fn the_classes_of_totals_follow_their_names() {
    use voxstrata_io::result5::total_group;
    assert_eq!(total_group("ged.amount.blood"), TotalGroup::Amounts);
    assert_eq!(total_group("ged.amount.lumen"), TotalGroup::Amounts);
    assert_eq!(total_group("ged.inflow.A_root"), TotalGroup::Flows);
    assert_eq!(total_group("ged.outflow.V_root"), TotalGroup::Flows);
    assert_eq!(total_group("ged.amount.cells"), TotalGroup::Uptake);
    assert_eq!(total_group("ged.exchanged.cells"), TotalGroup::Uptake);
    assert_eq!(total_group("cells.ged_c.amount"), TotalGroup::Uptake);
    assert_eq!(total_group("ged.residual"), TotalGroup::Balance);
    assert_eq!(total_group("ged.continuity"), TotalGroup::Balance);
    assert_eq!(
        total_group("region.all.ged.amount.blood"),
        TotalGroup::Regions
    );
    assert_eq!(total_group("region.all.mri"), TotalGroup::Regions);
}

/// A store that records the keys and byte ranges it was asked for; with `slow`, its reads arrive
/// a poll later, as fetches do.
struct Recording {
    inner: Plain,
    asked: std::sync::Mutex<Vec<String>>,
    slow: bool,
}

impl Store for Recording {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        self.asked.lock().unwrap().push(format!("{key} {range:?}"));
        let read = self.inner.get(key, range);
        if !self.slow {
            return read;
        }
        let mut yielded = false;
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

fn recording(dir: &Path, slow: bool) -> Arc<Recording> {
    Arc::new(Recording {
        inner: Plain(FsStore::new(dir)),
        asked: Default::default(),
        slow,
    })
}

#[test]
fn an_image_opens_the_levels_its_multiscales_list_and_asks_for_no_other() {
    let dir = tempfile::tempdir().unwrap();
    builder().write(dir.path());
    let store = recording(dir.path(), false);
    let result = pollster::block_on(ResultStore::open(store.clone())).unwrap();
    let field = pollster::block_on(result.field("glucose")).unwrap();
    assert_eq!(field.grid().levels, 3);
    let asked = store.asked.lock().unwrap().clone();
    // in a browser every missing key is a 404 in the console
    assert!(
        !asked.iter().any(|k| k.starts_with("fields/glucose/3")),
        "{asked:?}"
    );
}

#[test]
fn bricks_read_at_once_fetch_and_decode_each_chunk_once() {
    let dir = tempfile::tempdir().unwrap();
    Result5Builder::new([130, 70, 9], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |t, z, y, x| code(t, x, y, z))
        .write(dir.path());
    let store = recording(dir.path(), true);
    let result = pollster::block_on(ResultStore::open(store.clone())).unwrap();
    let field = pollster::block_on(result.field("glucose")).unwrap();
    store.asked.lock().unwrap().clear();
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
    let asked = store.asked.lock().unwrap().clone();
    let mut unique = asked.clone();
    unique.sort();
    unique.dedup();
    // each shard index and inner chunk once; the second pass (brick) came from the cache
    assert_eq!(asked.len(), unique.len(), "{asked:?}");
}

#[test]
fn the_tags_and_the_domain_are_read_with_their_kinds_a_coarse_voxel_the_or_of_its_block() {
    use voxstrata_data::{ImageKind, TagKind};
    let dir = tempfile::tempdir().unwrap();
    Result5Builder::new([40, 24, 9], 5.0, &[0.0])
        .field("glucose", "mM", |_, _, _, x| x as f32)
        .tags(
            &[
                ("vein", TagKind::BoundaryOutside),
                ("bead", TagKind::Region),
            ],
            |_, _, x| match x {
                20 => 1,
                21 => 2,
                _ => 0,
            },
        )
        .domain(|_, _, x| x < 20)
        .write(dir.path());
    let store = open(dir.path());
    assert_eq!(
        store.tags(),
        vec![
            ("vein".to_owned(), TagKind::BoundaryOutside),
            ("bead".to_owned(), TagKind::Region)
        ]
    );
    let kinds: Vec<_> = store
        .images()
        .iter()
        .map(|i| (i.name.as_str(), i.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("glucose", ImageKind::Field),
            ("tags", ImageKind::Tags),
            ("domain", ImageKind::Domain)
        ]
    );
    for read in [open, open_plain] {
        let store = read(dir.path());
        let tags = pollster::block_on(store.field("tags")).unwrap();
        let domain = pollster::block_on(store.field("domain")).unwrap();
        let fine = pollster::block_on(tags.brick_async(BrickKey {
            time: 0,
            level: 0,
            brick: [0, 0, 0],
        }))
        .unwrap();
        // brick (0, 0, 0) of level 0 holds voxels 0..CORE; x = 20, 21 are in the next
        assert_eq!(texel(&fine, 1, 1, 1), 0.0);
        let coarse = pollster::block_on(tags.brick_async(BrickKey {
            time: 0,
            level: 1,
            brick: [0, 0, 0],
        }))
        .unwrap();
        // level 1: voxel 10 holds 20 and 21 of level 0
        assert_eq!(texel(&coarse, 11, 1, 1), 3.0);
        assert_eq!(texel(&coarse, 10, 1, 1), 0.0);
        let inside = pollster::block_on(domain.brick_async(BrickKey {
            time: 0,
            level: 1,
            brick: [0, 0, 0],
        }))
        .unwrap();
        assert_eq!(texel(&inside, 10, 1, 1), 1.0);
        assert_eq!(texel(&inside, 11, 1, 1), 0.0);
    }
}

/// The output times of [`filmed`], its movie times, and the two in order: the times it is
/// shown at.
const OUTPUTS: [f64; 3] = [0.0, 20.0, 40.0];
const FILMED: [f64; 6] = [0.0, 5.0, 10.0, 20.0, 30.0, 40.0];

/// The value of voxel (x, y, z) at the movie time of index `m`: none in the first four columns.
fn film(m: u32, x: f32, y: f32, z: f32) -> f32 {
    if x < 4.0 {
        return f32::NAN;
    }
    0.25 * x + 2.0 * y + 50.0 * z + 1000.0 * m as f32
}

/// The value of voxel (x, y, z) of level 1 at the movie time of index `m`, the mean of its
/// block (the last layer of the 9 has one voxel in z).
fn film_1(m: u32, x: u32, y: u32, z: u32) -> f32 {
    let z = if z == 4 { 8.0 } else { 2.0 * z as f32 + 0.5 };
    film(m, 2.0 * x as f32 + 0.5, 2.0 * y as f32 + 0.5, z)
}

/// [`builder`] with three output times, its floats shuffled, a second field and a movie of
/// `bits` bits of the first field from level 1 on, at six movie times.
fn filmed(bits: u8) -> Result5Builder {
    Result5Builder::new([40, 24, 9], 5.0, &OUTPUTS)
        .field("glucose", "mM", |t, z, y, x| code(t, x, y, z))
        .field("lactate", "mM", |t, z, y, x| 0.5 * code(t, x, y, z))
        .shuffled()
        .movie(&FILMED, 1, bits)
        .movie_image("glucose", |m, z, y, x| {
            film(m, x as f32, y as f32, z as f32)
        })
}

fn first_brick(time: u32, level: u8) -> BrickKey {
    BrickKey {
        time,
        level,
        brick: [0, 0, 0],
    }
}

#[test]
fn a_movie_is_read_at_its_times_between_the_output_times() {
    for bits in [8, 16] {
        let dir = tempfile::tempdir().unwrap();
        filmed(bits).write(dir.path());
        for store in [open(dir.path()), open_plain(dir.path())] {
            let movie = store.movie().expect("the movie");
            assert_eq!(
                (movie.bits, movie.level, movie.step()),
                (bits, 1, Some(5.0))
            );
            assert_eq!(movie.images, ["glucose"]);
            assert_eq!((store.times(), store.written()), (6, 6));
            assert_eq!(store.time_values(), FILMED);
            assert_eq!(store.meta().times, OUTPUTS, "the output times as written");
            let field = pollster::block_on(store.field("glucose")).unwrap();
            assert_eq!(field.time_values(), FILMED);
            assert_eq!((field.times(), field.written()), (6, 6));
            // an output time holds every level, a movie time between two the movie's
            let finest: Vec<u8> = (0..6).map(|t| field.finest_level(t)).collect();
            assert_eq!(finest, [0, 1, 1, 0, 1, 0]);
            // at an output time the float values, as written
            let b = field.brick(first_brick(3, 0)).unwrap();
            assert_eq!(texel(&b, 6, 3, 2), code(1, 5, 2, 1));
            // at a movie time the movie's values, to half a step of the scale of their range
            for (time, m) in [(1, 1), (2, 2), (4, 4)] {
                let (lo, hi) = (film_1(m, 2, 0, 0), film_1(m, 19, 11, 4));
                assert_eq!(field.extent_at(time), Some([lo, hi]));
                // (and the last digits of a float32 of their size)
                let half =
                    (hi - lo) / (2.0 * ((1u32 << bits) - 2) as f32) + 4.0 * f32::EPSILON * hi;
                let b = field.brick(first_brick(time, 1)).unwrap();
                for (x, y, z) in [(2, 0, 0), (19, 11, 4), (7, 3, 2), (12, 11, 0), (3, 5, 4)] {
                    let (read, written) = (texel(&b, x + 1, y + 1, z + 1), film_1(m, x, y, z));
                    assert!((read - written).abs() <= half, "{read} for {written}");
                }
                // the ends of the range are exact, and a voxel without a value has none
                assert_eq!(texel(&b, 3, 1, 1), lo);
                assert_eq!(texel(&b, 20, 12, 5), hi);
                assert!(texel(&b, 2, 5, 3).is_nan());
                let sample = |x| pollster::block_on(field.sample(time, 1, [x, 11, 4])).unwrap();
                assert_eq!((sample(19), sample(1)), (Some(hi), None));
                // the movie holds no finer level
                assert!(matches!(
                    field.brick(first_brick(time, 0)),
                    Err(DataError::NotWritten)
                ));
            }
            assert_eq!(
                field.value_range(),
                [
                    code(0, 0, 0, 0),
                    film_1(4, 19, 11, 4).max(code(2, 39, 23, 8))
                ]
            );
            // a field the movie does not hold stays at the output time before
            let held = pollster::block_on(store.field("lactate")).unwrap();
            assert_eq!(held.time_values(), FILMED);
            assert!((0..6).all(|t| held.finest_level(t) == 0));
            for (time, output) in [(0, 0), (1, 0), (2, 0), (3, 1), (4, 1), (5, 2)] {
                let b = held.brick(first_brick(time, 0)).unwrap();
                assert_eq!(texel(&b, 6, 3, 2), 0.5 * code(output, 5, 2, 1), "{time}");
            }
        }
    }
}

#[test]
fn both_readers_agree_on_a_movie() {
    for bits in [8, 16] {
        let dir = tempfile::tempdir().unwrap();
        filmed(bits).written(2).movie_written(5).write(dir.path());
        let (zarrs, ours) = (open(dir.path()), open_plain(dir.path()));
        for name in ["glucose", "lactate"] {
            let a = pollster::block_on(zarrs.field(name)).unwrap();
            let b = pollster::block_on(ours.field(name)).unwrap();
            assert_eq!(a.value_range(), b.value_range());
            assert_eq!((a.times(), a.written()), (b.times(), b.written()));
            let g = a.grid();
            for level in 0..g.levels as u8 {
                let [bx, by, bz] = g.bricks(level.into());
                for time in 0..a.times() {
                    assert_eq!(a.finest_level(time), b.finest_level(time));
                    assert_eq!(a.extent_at(time), b.extent_at(time));
                    for brick in (0..bx).flat_map(|x| (0..by).map(move |y| [x, y, 0])) {
                        for z in 0..bz {
                            let key = BrickKey {
                                time,
                                level,
                                brick: [brick[0], brick[1], z],
                            };
                            match (a.brick(key), b.brick(key)) {
                                (Ok(p), Ok(q)) => assert!(
                                    p.iter().zip(&q).all(|(p, q)| p.to_bits() == q.to_bits()),
                                    "{name} {key:?}"
                                ),
                                (Err(DataError::NotWritten), Err(DataError::NotWritten)) => {}
                                (p, q) => panic!("{name} {key:?}: {p:?} against {q:?}"),
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_movie_that_grows_is_seen_as_its_times_are_written() {
    let dir = tempfile::tempdir().unwrap();
    // the output times 0 and 20 s and the movie times 0, 5 and 10 s: 20 s is not filmed yet
    filmed(8).written(2).movie_written(3).write(dir.path());
    for store in [open(dir.path()), open_plain(dir.path())] {
        let field = pollster::block_on(store.field("glucose")).unwrap();
        let held = pollster::block_on(store.field("lactate")).unwrap();
        assert_eq!((store.times(), store.written()), (6, 3));
        assert_eq!((field.written(), held.written()), (3, 3));
        for source in [&field, &held] {
            assert!(matches!(
                source.brick(first_brick(3, 1)),
                Err(DataError::NotWritten)
            ));
        }
        assert_eq!(
            field.extent_at(3),
            Some([code(1, 0, 0, 0), code(1, 39, 23, 8)])
        );
        assert!(!pollster::block_on(store.refresh()).unwrap(), "nothing new");
        // the movie goes on to 30 s: 40 s waits for its output time
        filmed(8).written(2).movie_written(6).write(dir.path());
        assert!(pollster::block_on(store.refresh()).unwrap());
        assert_eq!(
            (store.written(), field.written(), held.written()),
            (5, 5, 5)
        );
        let (lo, hi) = (film_1(4, 2, 0, 0), film_1(4, 19, 11, 4));
        assert_eq!(
            field.extent_at(4),
            Some([lo, hi]),
            "the range of a new time"
        );
        let b = field.brick(first_brick(4, 1)).unwrap();
        assert_eq!((texel(&b, 3, 1, 1), texel(&b, 20, 12, 5)), (lo, hi));
        assert!(matches!(
            field.brick(first_brick(5, 1)),
            Err(DataError::NotWritten)
        ));
        // the last output time ends the run
        filmed(8).write(dir.path());
        assert!(pollster::block_on(store.refresh()).unwrap());
        assert_eq!(store.written(), 6);
        assert_eq!(
            texel(&field.brick(first_brick(5, 0)).unwrap(), 6, 3, 2),
            code(2, 5, 2, 1)
        );
        // a movie of other times is another run's
        filmed(8).movie(&[0.0, 40.0], 1, 8).write(dir.path());
        assert!(matches!(
            pollster::block_on(store.refresh()),
            Err(voxstrata_io::IoError::Data(DataError::MadeAgain))
        ));
        filmed(8).written(2).movie_written(3).write(dir.path());
    }
}

#[test]
fn the_lumen_of_the_vessels_stays_at_the_output_time_before_a_movie_time() {
    let dir = tempfile::tempdir().unwrap();
    let vessels = VesselSpec {
        start: vec![[0.0, 0.0, 0.0]],
        end: vec![[10.0, 5.0, 2.5]],
        radius: vec![4.0],
        tree: vec![0],
        flow: vec![1.5e3],
        trees: vec!["A".into()],
        lumen: vec![("glucose".into(), vec![vec![1.0], vec![2.0], vec![3.0]])],
    };
    filmed(8)
        .vessels(vessels)
        .movie_written(5)
        .written(2)
        .write(dir.path());
    let store = open(dir.path());
    let v = store.vessels().expect("the vessels");
    let lumen = |time| pollster::block_on(v.lumen("glucose", time));
    for (time, value) in [(0, 1.0), (2, 1.0), (3, 2.0), (4, 2.0)] {
        assert_eq!(lumen(time).unwrap(), [value], "{time}");
    }
    assert!(lumen(5).is_err(), "not written");
}

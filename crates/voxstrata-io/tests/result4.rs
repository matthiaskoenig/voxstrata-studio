//! result/4 stores: the mesh, its tags and variables, the times written, the extents, the
//! refusals of other stores, and the store in memory.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::FutureExt;

use voxstrata_data::DataError;
use voxstrata_data::mesh::{Location, Locator, MeshSource, MeshVar, MeshVarKind, NO_INDEX};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::result5::TotalGroup;
use voxstrata_io::testing::{Result4Builder, Result5Builder, TotalSpec, VesselSpec};
use voxstrata_io::zarr3::{BoxFuture, ByteRange, FsStore, MemoryStore, Store};
use voxstrata_io::{Opened, open_any};

/// The value of a field at time index `t` and point `p`: distinct per vertex and time.
fn nodal(t: u32, p: [f64; 3]) -> f64 {
    1000.0 * f64::from(t) + p[0] + 10.0 * p[1] + 100.0 * p[2] + 0.125
}

/// The value of the cell value at time index `t` of the `c`th element with cells.
fn per_element(t: u32, c: usize) -> f64 {
    -(10.0 * f64::from(t) + c as f64)
}

/// 2 x 1 x 1 cubes of 10 um (12 tetrahedra, two elements of six) at four output times, with a
/// field, a cell value of the second element, tags, flow, vessels, properties and totals.
fn builder3() -> Result4Builder {
    Result4Builder::cubes([2, 1, 1], 10.0, &[0.0, 1.0, 2.0, 4.0])
        .field("glucose", nodal)
        .cell_elements(vec![1])
        .cell_value("ged", per_element)
        .cell_tag("tissue", (0..12).collect())
        .facet_tag("wall", vec![[0, 1, 4], [0, 3, 4]])
        .flow(|p| 2.0 * p[0], |c| [c as f64, 1.0, -1.0])
        .vessels(VesselSpec {
            start: vec![[0.0, 0.0, 0.0], [5.0, 5.0, 5.0]],
            end: vec![[5.0, 5.0, 5.0], [20.0, 10.0, 10.0]],
            radius: vec![3.0, 2.0],
            tree: vec![0, 1],
            trees: vec!["A".to_owned(), "V".to_owned()],
            ..VesselSpec::default()
        })
        .property(
            "mesh.volume",
            "um^3",
            Location::Cell,
            vec![1000.0 / 6.0; 12],
        )
        .property(
            "zonation",
            "1",
            Location::Point,
            (0..12).map(f64::from).collect(),
        )
        .totals(vec![
            total("glucose.amount", "mM*um^3"),
            total("glucose.inflow.wall", "mM*um^3/s"),
            total("glucose.residual", "mM*um^3/s"),
            total("glucose.storage_rate", "mM*um^3/s"),
            total("glucose.from_cells", "mM*um^3"),
            total("cells.ged.amount", "mM*um^3"),
        ])
}

fn total(name: &str, units: &str) -> TotalSpec {
    TotalSpec {
        name: name.to_owned(),
        long_name: None,
        units: units.to_owned(),
        values: vec![1.0, 2.0, 3.0, 4.0],
    }
}

/// 2 x 2 squares of 5 um (eight triangles) at three output times, with a field and an edge tag.
fn builder2() -> Result4Builder {
    Result4Builder::squares([2, 2], 5.0, &[0.0, 0.5, 1.0])
        .field("glucose", nodal)
        .facet_tag("left", vec![[0, 3, 0], [3, 6, 0]])
        .flow(|p| p[1], |c| [1.0, c as f64, 0.0])
}

fn open(store: Arc<dyn Store>) -> Result4Store {
    pollster::block_on(Result4Store::open(store)).unwrap()
}

fn open_dir(dir: &Path) -> Result4Store {
    open(Arc::new(FsStore::new(dir)))
}

fn values(store: &Result4Store, var: &str, time: u32) -> Result<Arc<[f64]>, DataError> {
    pollster::block_on(store.values(var, time))
}

/// Change the root attributes of the store in `dir`.
fn patch_root(dir: &Path, change: impl FnOnce(&mut serde_json::Value)) {
    let path = dir.join("zarr.json");
    let mut root: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    change(&mut root["attributes"]);
    std::fs::write(&path, root.to_string()).unwrap();
}

/// A store that records the keys and byte ranges it was asked for.
struct Recording {
    inner: FsStore,
    asked: std::sync::Mutex<Vec<String>>,
}

impl Store for Recording {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        self.asked.lock().unwrap().push(format!("{key} {range:?}"));
        self.inner.get(key, range)
    }
}

fn recording(dir: &Path) -> Arc<Recording> {
    Arc::new(Recording {
        inner: FsStore::new(dir),
        asked: Default::default(),
    })
}

/// A variable as the builder writes it: a property described as "What `name` is.".
fn var(name: &str, units: &str, kind: MeshVarKind) -> MeshVar {
    let description = match kind {
        MeshVarKind::Property { .. } => format!("What {name} is."),
        _ => String::new(),
    };
    MeshVar {
        name: name.to_owned(),
        units: units.to_owned(),
        kind,
        description,
    }
}

#[test]
fn a_result4_store_reads_its_mesh_tags_and_variables() {
    let dir = tempfile::tempdir().unwrap();
    builder3().write(dir.path());
    let store = open_dir(dir.path());
    let mesh = store.mesh();
    assert_eq!(mesh.dim, 3);
    assert_eq!(mesh.vertices.len(), 12);
    assert_eq!(mesh.cells.len(), 12);
    assert_eq!(mesh.vertices[1], [10.0, 0.0, 0.0]);
    assert_eq!(mesh.bounds(), [[0.0; 3], [20.0, 10.0, 10.0]]);
    assert!(mesh.cells.iter().all(|c| c.iter().all(|&v| v < 12)));
    assert_eq!(mesh.element, [[0u64; 6], [1; 6]].concat());
    assert_eq!(mesh.cell_tags, [("tissue".to_owned(), (0..12).collect())]);
    assert_eq!(
        mesh.facet_tags,
        [("wall".to_owned(), vec![[0, 1, 4], [0, 3, 4]])]
    );
    assert_eq!(store.times(), [0.0, 1.0, 2.0, 4.0]);
    assert_eq!(store.written(), 4);
    let property = |location| MeshVarKind::Property { location };
    assert_eq!(
        store.variables(),
        [
            var("glucose", "mM", MeshVarKind::Field),
            var("ged", "", MeshVarKind::CellValue),
            var("pressure", "Pa", MeshVarKind::Pressure),
            var("mesh.volume", "um^3", property(Location::Cell)),
            var("zonation", "1", property(Location::Point)),
        ]
    );
    let keys: Vec<String> = store.variables().iter().map(MeshVar::key).collect();
    assert_eq!(
        keys,
        [
            "fields/glucose",
            "cells/ged",
            "flow/pressure",
            "properties/mesh.volume",
            "properties/zonation"
        ]
    );
    // the field per vertex in float64, the cell value per element with cells
    let glucose = values(&store, "fields/glucose", 2).unwrap();
    let expected: Vec<f64> = mesh.vertices.iter().map(|&p| nodal(2, p)).collect();
    assert_eq!(*glucose, *expected);
    assert_eq!(
        *values(&store, "cells/ged", 3).unwrap(),
        [per_element(3, 0)]
    );
    assert_eq!(*store.cell_of_value(), [[NO_INDEX; 6], [0; 6]].concat());
    // the fixed ones whatever the time
    let zonation = values(&store, "properties/zonation", 0).unwrap();
    assert_eq!(zonation.len(), 12);
    assert_eq!(zonation[5], 5.0);
    assert_eq!(
        values(&store, "properties/mesh.volume", 3).unwrap().len(),
        12
    );
    let pressure = values(&store, "flow/pressure", 0).unwrap();
    assert_eq!(pressure[1], 20.0);
    assert_eq!(store.extent("flow/pressure", None), Some([0.0, 40.0]));
    assert_eq!(
        store.extent("properties/zonation", Some(2)),
        Some([0.0, 11.0])
    );
    assert!(values(&store, "fields/missing", 0).is_err());
    let flow = store.flow().unwrap();
    assert_eq!(*flow.pressure, *pressure);
    assert_eq!(flow.velocity.len(), 12);
    assert_eq!(flow.velocity[7], [7.0, 1.0, -1.0]);
    let properties = store.properties();
    assert_eq!(properties.len(), 2);
    assert_eq!(
        (
            properties[1].name.as_str(),
            properties[1].units.as_str(),
            properties[1].location
        ),
        ("zonation", "1", Location::Point)
    );
    assert_eq!(properties[1].description, "What zonation is.");
    let vessels = store.vessels().unwrap();
    assert_eq!(vessels.radius, [3.0, 2.0]);
    assert_eq!(vessels.end[1], [20.0, 10.0, 10.0]);
    assert_eq!(vessels.trees, ["A", "V"]);
    assert!(vessels.flow.iter().all(|f| f.is_nan()));
    let totals = pollster::block_on(store.totals()).unwrap().unwrap();
    assert_eq!(totals.time, [0.0, 1.0, 2.0, 4.0]);
    let groups: Vec<TotalGroup> = totals.series.iter().map(|s| s.group).collect();
    assert_eq!(
        groups,
        [
            TotalGroup::Amounts,
            TotalGroup::Flows,
            TotalGroup::Balance,
            TotalGroup::Balance,
            TotalGroup::Uptake,
            TotalGroup::Uptake,
        ]
    );
    assert_eq!(totals.series[1].units, "mM*um^3/s");
    assert_eq!(totals.series[1].values, [1.0, 2.0, 3.0, 4.0]);
    // a result/4 total has no long name: the reader says none, the window names it
    assert!(totals.series.iter().all(|s| s.long_name.is_none()));
    assert!(pollster::block_on(store.run()).unwrap().is_none());

    // 2D: triangles, z 0, edges as facets, a velocity in the plane, no cell values
    let dir = tempfile::tempdir().unwrap();
    builder2().write(dir.path());
    let store = open_dir(dir.path());
    let mesh = store.mesh();
    assert_eq!((mesh.dim, mesh.vertices.len(), mesh.cells.len()), (2, 9, 8));
    assert!(mesh.vertices.iter().all(|v| v[2] == 0.0));
    assert!(mesh.cells.iter().all(|c| c[3] == NO_INDEX && c[2] < 9));
    assert_eq!(mesh.bounds(), [[0.0; 3], [10.0, 10.0, 0.0]]);
    assert_eq!(
        mesh.facet_tags,
        [("left".to_owned(), vec![[0, 3, NO_INDEX], [3, 6, NO_INDEX]])]
    );
    assert_eq!(
        store
            .variables()
            .iter()
            .map(MeshVar::key)
            .collect::<Vec<_>>(),
        ["fields/glucose", "flow/pressure"]
    );
    assert!(store.cell_of_value().iter().all(|&c| c == NO_INDEX));
    assert_eq!(store.flow().unwrap().velocity[3], [1.0, 3.0, 0.0]);
    assert!(store.vessels().is_none() && store.properties().is_empty());
    assert!(pollster::block_on(store.totals()).unwrap().is_none());
    let glucose = values(&store, "fields/glucose", 1).unwrap();
    assert_eq!(glucose[4], nodal(1, [5.0, 5.0, 0.0]));
}

#[test]
fn a_time_not_written_is_missing_not_nan() {
    let dir = tempfile::tempdir().unwrap();
    builder3().written(2).write(dir.path());
    let store = open_dir(dir.path());
    assert_eq!((store.times().len(), store.written()), (4, 2));
    for var in ["fields/glucose", "cells/ged"] {
        assert!(
            values(&store, var, 1)
                .unwrap()
                .iter()
                .all(|v| v.is_finite())
        );
        assert!(matches!(values(&store, var, 2), Err(DataError::NotWritten)));
        assert!(matches!(values(&store, var, 9), Err(DataError::NotWritten)));
        assert_eq!(store.extent(var, Some(2)), None);
        assert_eq!(store.extent(var, Some(3)), None);
    }
    let vertices = &store.mesh().vertices;
    let last = vertices
        .iter()
        .map(|&p| nodal(1, p))
        .fold(f64::MIN, f64::max);
    assert_eq!(store.extent("fields/glucose", None), Some([0.125, last]));
}

#[test]
fn values_of_a_time_are_one_chunk_read() {
    let dir = tempfile::tempdir().unwrap();
    builder3().write(dir.path());
    let recorded = recording(dir.path());
    let store = open(recorded.clone());
    let asked = |clear: bool| {
        let mut a = recorded.asked.lock().unwrap();
        let out = a.clone();
        if clear {
            a.clear();
        }
        out
    };
    // the store asks for no key that is not there (a 404 in a browser's console)
    let opened = asked(true);
    assert!(
        opened
            .iter()
            .all(|k| !k.starts_with("raster") && !k.starts_with("run/")),
        "{opened:?}"
    );
    let first = values(&store, "fields/glucose", 1).unwrap();
    assert_eq!(asked(true), ["fields/glucose/c/1/0 All"]);
    // a second read is cached; two at once read once
    let again = values(&store, "fields/glucose", 1).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert!(asked(true).is_empty());
    let (a, b) = pollster::block_on(futures_util::future::join(
        store.values("cells/ged", 2),
        store.values("cells/ged", 2),
    ));
    assert_eq!(*a.unwrap(), *b.unwrap());
    assert_eq!(asked(true), ["cells/ged/c/2/0 All"]);
    // with no room for values, each read reads again
    store.set_value_cache(0);
    values(&store, "fields/glucose", 1).unwrap();
    values(&store, "fields/glucose", 1).unwrap();
    assert_eq!(asked(true).len(), 2);
}

#[test]
fn extents_come_from_the_store() {
    let dir = tempfile::tempdir().unwrap();
    builder3().written(3).write(dir.path());
    // extents the values do not have: they are read, not computed
    let storage = Arc::new(zarrs::filesystem::FilesystemStore::new(dir.path()).unwrap());
    let extents = zarrs::array::Array::open(storage, "/extents/fields/glucose").unwrap();
    let rows = [-5.0, 5.0, f64::NAN, f64::NAN, -1.0, 7.0, f64::NAN, f64::NAN];
    extents
        .store_array_subset(
            &zarrs::array::ArraySubset::new_with_ranges(&[0..4, 0..2]),
            rows.as_slice(),
        )
        .unwrap();
    let recorded = recording(dir.path());
    let store = open(recorded.clone());
    let key = "fields/glucose";
    assert_eq!(store.extent(key, Some(0)), Some([-5.0, 5.0]));
    // a time without a finite value has none
    assert_eq!(store.extent(key, Some(1)), None);
    assert_eq!(store.extent(key, Some(2)), Some([-1.0, 7.0]));
    // over the times written
    assert_eq!(store.extent(key, None), Some([-5.0, 7.0]));
    assert_eq!(store.extent("cells/ged", Some(1)), Some([-10.0, -10.0]));
    assert_eq!(store.extent("cells/ged", None), Some([-20.0, 0.0]));
    assert_eq!(store.extent("fields/missing", None), None);
    // without reading a row of values
    let asked = recorded.asked.lock().unwrap().clone();
    assert!(
        !asked
            .iter()
            .any(|k| k.starts_with("fields/glucose/c") || k.starts_with("cells/ged/c")),
        "{asked:?}"
    );
    // properties and the pressure have theirs once their values are read
    assert_eq!(store.extent("properties/mesh.volume", None), None);
    values(&store, "properties/mesh.volume", 0).unwrap();
    assert_eq!(
        store.extent("properties/mesh.volume", None),
        Some([1000.0 / 6.0; 2])
    );
}

#[test]
fn a_growing_store_refreshes_written_and_extents() {
    let dir = tempfile::tempdir().unwrap();
    builder3().written(1).write(dir.path());
    let store = open_dir(dir.path());
    let key = "fields/glucose";
    assert_eq!(store.written(), 1);
    assert_eq!(store.extent(key, Some(1)), None);
    assert!(matches!(values(&store, key, 2), Err(DataError::NotWritten)));
    let first = store.extent(key, None).unwrap();
    // nothing new
    assert!(!pollster::block_on(store.refresh()).unwrap());
    // the run went on
    builder3().written(3).write(dir.path());
    assert!(pollster::block_on(store.refresh()).unwrap());
    assert_eq!(store.written(), 3);
    let vertices = &store.mesh().vertices;
    let top = vertices
        .iter()
        .map(|&p| nodal(2, p))
        .fold(f64::MIN, f64::max);
    assert_eq!(store.extent(key, None), Some([first[0], top]));
    assert_eq!(store.extent("cells/ged", Some(2)), Some([-20.0, -20.0]));
    assert_eq!(values(&store, key, 2).unwrap()[0], nodal(2, vertices[0]));
    // a store made again with other times is no longer this one
    Result4Builder::cubes([2, 1, 1], 10.0, &[0.0, 3.0])
        .field("glucose", nodal)
        .write(dir.path());
    let e = pollster::block_on(store.refresh()).unwrap_err().to_string();
    assert!(e.contains("open it again"), "{e}");
}

/// The message of opening the store in `dir`, as a result/4 store and as any store.
fn refusals(dir: &Path) -> [String; 2] {
    let fs = || Arc::new(FsStore::new(dir)) as Arc<dyn Store>;
    let mesh = match pollster::block_on(Result4Store::open(fs())) {
        Ok(_) => panic!("the store opened"),
        Err(e) => e.to_string(),
    };
    let any = match pollster::block_on(open_any(fs())) {
        Ok(_) => panic!("the store opened"),
        Err(e) => e.to_string(),
    };
    [mesh, any]
}

#[test]
fn a_result1_or_pre_voxstrata_store_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    type Change = fn(&mut serde_json::Value);
    let cases: [(Change, &str); 4] = [
        (
            |a| a["version"] = "result/1".into(),
            "result/1 is no longer read: rerun with this voxstrata",
        ),
        (
            |a| a["version"] = "result/2".into(),
            contracts::PRE_VOXSTRATA_REFUSED,
        ),
        (
            |a| *a = serde_json::json!({ "slidesim": a.take() }),
            contracts::PRE_VOXSTRATA_REFUSED,
        ),
        (|a| a["version"] = "result/9".into(), "result/9"),
    ];
    for (change, said) in cases {
        builder2().write(dir.path());
        patch_root(dir.path(), change);
        for e in refusals(dir.path()) {
            assert!(e.contains(said), "{e}");
            // what is read
            assert!(e.contains("result/4") && e.contains("result/5"), "{e}");
        }
    }
}

#[test]
fn open_any_names_the_kind_of_store() {
    let open = |dir: &Path| pollster::block_on(open_any(Arc::new(FsStore::new(dir))));
    let dir = tempfile::tempdir().unwrap();
    builder3().write(dir.path());
    assert!(matches!(open(dir.path()), Ok(Opened::Mesh(s)) if s.mesh().dim == 3));
    let dir = tempfile::tempdir().unwrap();
    Result5Builder::new([8, 8, 4], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |t, z, y, x| (t + z + y + x) as f32)
        .write(dir.path());
    assert!(matches!(open(dir.path()), Ok(Opened::Voxels(s)) if s.written() == 2));
    // a geometry store, and one whose attributes break geometry/1
    let geometry = voxstrata_io::testing::geometry_fixture("geometry-cube-quad.zarr");
    assert!(matches!(open(&geometry), Ok(Opened::Geometry(g)) if g.dimension() == 3));
    let dir = tempfile::tempdir().unwrap();
    let root = serde_json::json!({"zarr_format": 3, "node_type": "group",
        "attributes": {"voxstrata": {"format": "geometry/1", "dimension": 3}}});
    std::fs::write(dir.path().join("zarr.json"), root.to_string()).unwrap();
    let e = open(dir.path()).unwrap_err().to_string();
    assert!(e.contains("geometry/1") && e.contains("frame"), "{e}");
    // a group of no contract, and no store at all
    let root = serde_json::json!({"zarr_format": 3, "node_type": "group", "attributes": {}});
    std::fs::write(dir.path().join("zarr.json"), root.to_string()).unwrap();
    let e = open(dir.path()).unwrap_err().to_string();
    assert!(e.contains("result/4") && e.contains("result/5"), "{e}");
    let empty = tempfile::tempdir().unwrap();
    assert!(open(empty.path()).is_err());
}

/// Every file of `dir` into `memory` under its key.
fn copy_into(memory: &MemoryStore, dir: &Path) {
    fn walk(memory: &MemoryStore, root: &Path, at: &Path) {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(memory, root, &path);
            } else {
                let key = path.strip_prefix(root).unwrap().to_str().unwrap();
                memory.insert(&key.replace('\\', "/"), std::fs::read(&path).unwrap());
            }
        }
    }
    walk(memory, dir, dir);
}

#[test]
fn the_memory_store_reads_as_a_directory() {
    let dir = tempfile::tempdir().unwrap();
    builder3().written(2).write(dir.path());
    let writer = MemoryStore::new();
    copy_into(&writer, dir.path());
    // the reader shares the writer's keys
    let memory = open(Arc::new(writer.clone()));
    let disk = open_dir(dir.path());
    assert_eq!(*memory.mesh(), *disk.mesh());
    assert_eq!(memory.variables(), disk.variables());
    assert_eq!(memory.written(), 2);
    for var in disk.variables() {
        let key = var.key();
        assert_eq!(
            *values(&memory, &key, 1).unwrap(),
            *values(&disk, &key, 1).unwrap()
        );
        assert_eq!(memory.extent(&key, None), disk.extent(&key, None));
    }
    // ranges as a directory answers them
    let bytes = std::fs::read(dir.path().join("zarr.json")).unwrap();
    let get = |range| pollster::block_on(writer.get("zarr.json", range)).unwrap();
    assert_eq!(get(ByteRange::All).unwrap(), bytes);
    // what its writer reads of what it wrote, at once
    assert_eq!(writer.bytes("zarr.json").as_deref(), Some(&bytes[..]));
    assert!(writer.bytes("nothing/zarr.json").is_none());
    assert!(writer.size() > bytes.len() as u64);
    assert_eq!(
        get(ByteRange::At { start: 2, len: 5 }).unwrap(),
        &bytes[2..7]
    );
    assert_eq!(
        get(ByteRange::Suffix(4)).unwrap(),
        &bytes[bytes.len() - 4..]
    );
    assert!(
        pollster::block_on(writer.get("nothing/zarr.json", ByteRange::All))
            .unwrap()
            .is_none()
    );
    // what the writer adds, the reader refreshes to
    builder3().written(4).write(dir.path());
    copy_into(&writer, dir.path());
    assert!(pollster::block_on(memory.refresh()).unwrap());
    assert!(pollster::block_on(disk.refresh()).unwrap());
    assert_eq!(memory.written(), 4);
    assert_eq!(
        *values(&memory, "fields/glucose", 3).unwrap(),
        *values(&disk, "fields/glucose", 3).unwrap()
    );
    writer.remove("zarr.json");
    assert!(pollster::block_on(memory.refresh()).is_err());
}

/// The example stores of voxstrata, read when they are on this machine.
#[test]
fn the_example_stores_read_when_present() {
    let examples = Path::new("/datam2/workspaces/voxstrata-examples");
    for (path, vertices, cells, times) in [
        ("lobules7-h150-308f3c9/result.zarr", 88618, 451779, 12),
        (
            "example-vessels-ged-308f3c9/run/result.zarr",
            103132,
            553482,
            7,
        ),
    ] {
        let dir = examples.join(path);
        if !dir.join("zarr.json").exists() {
            eprintln!("skipped: {} is not here", dir.display());
            continue;
        }
        let Ok(Opened::Mesh(store)) = pollster::block_on(open_any(Arc::new(FsStore::new(&dir))))
        else {
            panic!("{path} opens as a mesh");
        };
        let mesh = store.mesh();
        assert_eq!(
            (mesh.dim, mesh.vertices.len(), mesh.cells.len()),
            (3, vertices, cells)
        );
        assert_eq!(
            (store.times().len(), store.written()),
            (times, times as u32)
        );
        assert_eq!(store.cell_of_value().len(), cells);
        let field = store
            .variables()
            .into_iter()
            .find(|v| v.kind == MeshVarKind::Field)
            .unwrap()
            .key();
        let last = values(&store, &field, times as u32 - 1).unwrap();
        assert_eq!(last.len(), vertices);
        let [lo, hi] = store.extent(&field, Some(times as u32 - 1)).unwrap();
        let finite = last.iter().copied().filter(|v| v.is_finite());
        assert_eq!(finite.clone().fold(f64::MAX, f64::min), lo);
        assert_eq!(finite.fold(f64::MIN, f64::max), hi);
        assert_eq!(store.flow().unwrap().velocity.len(), cells);
        let run = pollster::block_on(store.run()).unwrap().unwrap();
        assert!(run["finished"].is_string(), "{run}");
        assert!(
            !pollster::block_on(store.totals())
                .unwrap()
                .unwrap()
                .series
                .is_empty()
        );
        // the centroid of a cell locates into it
        let locator = Locator::new(&mesh);
        for c in [0, cells / 2, cells - 1] {
            let cell = mesh.cells[c];
            let mut p = [0.0; 3];
            for &v in &cell {
                for a in 0..3 {
                    p[a] += mesh.vertices[v as usize][a] / 4.0;
                }
            }
            assert_eq!(locator.locate(p).map(|(c, _)| c), Some(c as u32));
        }
        if path.starts_with("example-vessels") {
            assert!(store.vessels().is_some());
            let ged = values(&store, "cells/ged", 1).unwrap();
            let elements = store.cell_of_value();
            assert!(
                elements
                    .iter()
                    .all(|&c| c == NO_INDEX || (c as usize) < ged.len())
            );
        }
    }
}

#[test]
fn a_vertex_that_is_not_finite_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    builder3().write(dir.path());
    let storage = Arc::new(zarrs::filesystem::FilesystemStore::new(dir.path()).unwrap());
    let vertices = zarrs::array::Array::open(storage, "/mesh/vertices").unwrap();
    vertices
        .store_array_subset(
            &zarrs::array::ArraySubset::new_with_ranges(&[5..6, 0..3]),
            [1.0, f64::NAN, 2.0].as_slice(),
        )
        .unwrap();
    let [mesh, any] = refusals(dir.path());
    for e in [mesh, any] {
        assert!(e.contains("mesh/vertices") && e.contains("vertex 5"), "{e}");
    }
}

#[test]
fn a_store_without_totals_or_run_asks_for_neither() {
    let dir = tempfile::tempdir().unwrap();
    builder2().write(dir.path());
    let recorded = recording(dir.path());
    let store = open(recorded.clone());
    assert!(pollster::block_on(store.totals()).unwrap().is_none());
    assert!(pollster::block_on(store.run()).unwrap().is_none());
    let asked = recorded.asked.lock().unwrap().clone();
    assert!(
        !asked
            .iter()
            .any(|k| k.starts_with("totals") || k.starts_with("run")),
        "{asked:?}"
    );
}

#[test]
fn a_store_made_again_in_place_must_be_opened_again() {
    let remakes: [fn() -> Result4Builder; 4] = [
        // the same study run again
        || builder3().run(serde_json::json!({"started": "2026-12-21T10:00:00Z"})),
        // another mesh
        || {
            Result4Builder::cubes([3, 1, 1], 10.0, &[0.0, 1.0, 2.0, 4.0])
                .field("glucose", nodal)
                .cell_elements(vec![1])
                .cell_value("ged", per_element)
        },
        // another field
        || builder3().field("lactate", nodal),
        // other cell values
        || builder3().cell_value("tsim", per_element),
    ];
    for remake in remakes {
        let dir = tempfile::tempdir().unwrap();
        builder3()
            .run(serde_json::json!({"started": "2026-12-20T10:00:00Z"}))
            .written(1)
            .write(dir.path());
        let store = open_dir(dir.path());
        remake().written(2).write(dir.path());
        let e = pollster::block_on(store.refresh()).unwrap_err().to_string();
        assert!(e.contains("open it again"), "{e}");
        assert_eq!(store.written(), 1);
        // it opens again as what it is now
        let again = open_dir(dir.path());
        assert_eq!(again.written(), 2);
        assert_eq!(*again.mesh(), *open_dir(dir.path()).mesh());
    }
}

/// A store in memory whose next read of the root, once armed, holds the root as it is then and
/// hands it over only when released: a refresh that reads an older root than a later one.
struct Held {
    inner: MemoryStore,
    armed: AtomicBool,
    taken: AtomicBool,
    released: AtomicBool,
}

impl Store for Held {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        let read = self.inner.get(key, range);
        if key != "zarr.json" || !self.armed.swap(false, Ordering::SeqCst) {
            return read;
        }
        let bytes = read
            .now_or_never()
            .expect("a store in memory answers at once");
        self.taken.store(true, Ordering::SeqCst);
        Box::pin(async move {
            std::future::poll_fn(|cx| {
                if self.released.load(Ordering::SeqCst) {
                    std::task::Poll::Ready(())
                } else {
                    cx.waker().wake_by_ref();
                    std::task::Poll::Pending
                }
            })
            .await;
            bytes
        })
    }
}

/// Wait until `flag` is set, a poll at a time.
async fn until(flag: &AtomicBool) {
    std::future::poll_fn(|cx| {
        if flag.load(Ordering::SeqCst) {
            std::task::Poll::Ready(())
        } else {
            cx.waker().wake_by_ref();
            std::task::Poll::Pending
        }
    })
    .await
}

#[test]
fn overlapping_refreshes_never_lower_written() {
    let dir = tempfile::tempdir().unwrap();
    let memory = MemoryStore::new();
    builder3().written(1).write(dir.path());
    copy_into(&memory, dir.path());
    let held = Arc::new(Held {
        inner: memory.clone(),
        armed: AtomicBool::new(false),
        taken: AtomicBool::new(false),
        released: AtomicBool::new(false),
    });
    let store = open(held.clone());
    builder3().written(2).write(dir.path());
    copy_into(&memory, dir.path());
    held.armed.store(true, Ordering::SeqCst);
    // the first refresh reads the root of two times; the second, after the run went on, three
    let first = store.refresh();
    let second = async {
        until(&held.taken).await;
        builder3().written(3).write(dir.path());
        copy_into(&memory, dir.path());
        store.refresh().await
    };
    let release = async {
        until(&held.taken).await;
        for _ in 0..20 {
            let mut yielded = false;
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
        }
        held.released.store(true, Ordering::SeqCst);
    };
    let (first, second, ()) =
        pollster::block_on(futures_util::future::join3(first, second, release));
    first.unwrap();
    second.unwrap();
    assert_eq!(store.written(), 3);
    assert!(store.extent("cells/ged", Some(2)).is_some());
    assert!(values(&store, "fields/glucose", 2).is_ok());
}

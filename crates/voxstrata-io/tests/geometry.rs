//! geometry/1 stores: the graphs, the point sets, the polygon sets and the rasters of the stores
//! `voxstrata import` writes of its golden cases (`scripts/make-geometry-fixtures.sh`), and the
//! refusal of a store whose root does not list its nodes as they are.

use std::path::Path;
use std::sync::Arc;

use voxstrata_data::volume::BrickSource;
use voxstrata_io::geometry::GeometryStore;
use voxstrata_io::testing::geometry_fixture;
use voxstrata_io::zarr3::{FsStore, Store};
use voxstrata_io::{Opened, open_any};
use voxstrata_render::volume::BrickKey;

fn open(dir: &Path) -> Result<GeometryStore, String> {
    let store: Arc<dyn Store> = Arc::new(FsStore::new(dir));
    pollster::block_on(GeometryStore::open(store)).map_err(|e| e.to_string())
}

/// A copy of the fixture `name` in a new temporary directory, to change.
fn copy(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().expect("a temporary directory");
    let to = tmp.path().join(name);
    copy_dir(&geometry_fixture(name), &to);
    (tmp, to)
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a directory");
    for entry in std::fs::read_dir(from).expect("a directory") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("a file type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("a copy");
        }
    }
}

/// The JSON of `path`, changed by `change` and written back.
fn edit(path: &Path, change: impl FnOnce(&mut serde_json::Value)) {
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).expect("the file")).expect("JSON");
    change(&mut json);
    std::fs::write(path, serde_json::to_vec(&json).expect("JSON")).expect("written");
}

#[test]
fn a_geometry_store_reads_its_graphs_points_polygons_and_rasters() {
    let cube = open(&geometry_fixture("geometry-cube-quad.zarr")).expect("the cube's store");
    assert_eq!(cube.dimension(), 3);
    assert!(cube.frame_slide().is_none());
    let [lo, hi] = cube.bounds_um();
    assert!((lo[0] - -9787.169102922158).abs() < 1e-9, "{lo:?}");
    assert!((hi[2] - 114330.87716030548).abs() < 1e-9, "{hi:?}");

    let graphs = cube.graphs();
    let trees: Vec<&str> = graphs.iter().map(|g| g.tree.as_deref().unwrap()).collect();
    assert_eq!(trees, ["A", "B", "P", "V"]);
    for g in graphs {
        assert_eq!(g.source, "trees");
        assert_eq!((g.positions.len(), g.edges.len()), (22, 21));
        assert_eq!(g.radius_um.len(), 21);
        assert!(g.radius_um.iter().all(|r| r.is_finite() && *r > 0.0));
        assert!(g.edges.iter().flatten().all(|&n| n < 22));
        // every position in the box of the store
        for p in &g.positions {
            assert!((0..3).all(|a| p[a] >= lo[a] - 1e-6 && p[a] <= hi[a] + 1e-6));
        }
    }

    let points = cube.points();
    assert_eq!(points.len(), 1);
    let terminals = &points[0];
    assert_eq!(
        (terminals.id.as_str(), terminals.source.as_str()),
        ("trees.terminals", "trees")
    );
    assert_eq!(terminals.positions.len(), 44);
    assert_eq!(terminals.label_names, ["A", "B", "P", "V"]);
    assert_eq!(terminals.labels.len(), 44);
    // the terminals of every tree, eleven each
    for code in 0..4 {
        assert_eq!(terminals.labels.iter().filter(|&&l| l == code).count(), 11);
    }
    let names: Vec<&str> = terminals.values.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["flow_scaled", "pressure", "pressure_flow"]);
    assert!(terminals.values.iter().all(|v| v.values.len() == 44));
    assert_eq!(terminals.values[1].units, "Pa");
    assert!(cube.polygons().is_empty() && cube.rasters().is_empty());

    let field = open(&geometry_fixture("geometry-slide-field.zarr")).expect("the field's store");
    assert_eq!(field.dimension(), 2);
    let slide = field.frame_slide().expect("the slide of the field");
    assert_eq!(slide.name, "mouse_apap_281mg_m1_he");
    assert_eq!(slide.um_per_px, 0.2210677572676025);
    assert!(field.graphs().is_empty() && field.points().is_empty());

    let polygons = field.polygons();
    assert_eq!(polygons.len(), 1);
    let p = &polygons[0];
    assert_eq!((p.id.as_str(), p.source.as_str()), ("field", "field"));
    assert_eq!(p.areas.len(), 9);
    assert_eq!(p.areas.iter().map(|a| a.rings.len()).sum::<usize>(), 11);
    assert_eq!(
        p.areas
            .iter()
            .flat_map(|a| &a.rings)
            .map(Vec::len)
            .sum::<usize>(),
        853
    );
    assert_eq!(p.area_tags, ["necrotic", "surviving"]);
    assert!(p.areas.iter().all(|a| (a.tag as usize) < p.area_tags.len()));
    assert_eq!(p.chains.len(), 17);
    assert_eq!(p.chains.iter().map(|c| c.points.len()).sum::<usize>(), 542);
    assert_eq!(p.chain_tags.len(), 6);
    assert!(p.chain_tags.contains(&"section_edge".to_owned()));

    let rasters = field.rasters();
    let ids: Vec<&str> = rasters.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["cyp2e1", "necrosis", "zonation"]);
    for r in rasters {
        assert_eq!(r.shape, [288, 288]);
        assert_eq!(r.values.len(), 288 * 288);
        assert_eq!(r.origin_um, [6135.218667867113, 2322.1510841480313]);
        assert_eq!(r.spacing_um, [1.7685842225042125; 2]);
        assert_eq!(r.units, "1");
        assert!(r.values.iter().any(|v| v.is_finite()));
    }
    // the pixels' outer edges are the store's box
    let [lo, hi] = field.bounds_um();
    let r = &rasters[0];
    assert!((lo[0] - (r.origin_um[0] - 0.5 * r.spacing_um[0])).abs() < 1e-6);
    assert!((hi[1] - (r.origin_um[1] + 287.5 * r.spacing_um[1])).abs() < 1e-6);
}

#[test]
fn a_raster_is_a_field_of_one_level_in_the_um_frame() {
    let field = open(&geometry_fixture("geometry-slide-field.zarr")).expect("the field's store");
    let r = &field.rasters()[2];
    let bricks = r.bricks().expect("square pixels");
    let grid = bricks.grid();
    assert_eq!(
        (grid.dims, grid.levels, bricks.times()),
        ([288, 288, 1], 1, 1)
    );
    assert_eq!(grid.voxel_size, r.spacing_um[0] as f32);
    // the centre of pixel (0, 0) at the origin, the plane at z 0
    let centre = grid.origin + glam::Vec3::splat(0.5 * grid.voxel_size);
    assert!((f64::from(centre.x) - r.origin_um[0]).abs() < 1e-3);
    assert!((f64::from(centre.y) - r.origin_um[1]).abs() < 1e-3);
    assert!(centre.z.abs() < 1e-6);
    // pixel (row 5, column 7) is voxel (7, 5, 0)
    let stored = r.values[5 * 288 + 7];
    let read = pollster::block_on(bricks.sample(0, 0, [7, 5, 0])).expect("a read");
    assert_eq!(read, stored.is_finite().then_some(stored as f32));
    let brick = bricks.brick(BrickKey {
        time: 0,
        level: 0,
        brick: [0, 0, 0],
    });
    assert!(brick.is_ok());
    let [lo, hi] = bricks.value_range();
    assert!(lo <= hi && lo.is_finite());
}

#[test]
fn a_geometry_store_opens_by_what_it_says_it_is() {
    let store: Arc<dyn Store> = Arc::new(FsStore::new(geometry_fixture("geometry-cube-quad.zarr")));
    let opened = pollster::block_on(open_any(store)).expect("the store");
    assert!(matches!(opened, Opened::Geometry(g) if g.graphs().len() == 4));
}

#[test]
fn a_store_without_consolidated_metadata_is_refused() {
    let (_tmp, dir) = copy("geometry-cube-quad.zarr");
    edit(&dir.join("zarr.json"), |root| {
        root.as_object_mut()
            .unwrap()
            .remove("consolidated_metadata");
    });
    let why = open(&dir).expect_err("no listing");
    assert_eq!(
        why,
        "The geometry store does not list its nodes in its root (Zarr's inline consolidated \
         metadata), so it cannot be read over HTTP. Import it again with voxstrata import."
    );
}

#[test]
fn a_store_whose_listing_disagrees_with_its_nodes_is_refused_naming_the_node() {
    const AGAIN: &str = "It was changed after it was written: import it again with voxstrata \
                         import.";
    // a node changed
    let (_tmp, dir) = copy("geometry-cube-quad.zarr");
    edit(&dir.join("graphs/trees.P/edges/radius_um/zarr.json"), |m| {
        m["attributes"]["units"] = "mm".into();
    });
    assert_eq!(
        open(&dir).expect_err("a changed node"),
        format!(
            "The geometry store's node graphs/trees.P/edges/radius_um is not as its root lists \
             it. {AGAIN}"
        )
    );
    // a node removed
    let (_tmp, dir) = copy("geometry-cube-quad.zarr");
    std::fs::remove_dir_all(dir.join("points/trees.terminals/pressure")).unwrap();
    assert_eq!(
        open(&dir).expect_err("a removed node"),
        format!(
            "The geometry store's root lists the node points/trees.terminals/pressure, which the \
             store does not hold. {AGAIN}"
        )
    );
    // a node added
    let (_tmp, dir) = copy("geometry-cube-quad.zarr");
    std::fs::create_dir_all(dir.join("rasters/extra")).unwrap();
    std::fs::write(
        dir.join("rasters/extra/zarr.json"),
        r#"{"zarr_format": 3, "node_type": "group"}"#,
    )
    .unwrap();
    assert_eq!(
        open(&dir).expect_err("an added node"),
        format!(
            "The geometry store holds the node rasters/extra, which its root does not list. {AGAIN}"
        )
    );
}

#[test]
fn a_store_of_another_format_is_refused_naming_both() {
    let (_tmp, dir) = copy("geometry-cube-quad.zarr");
    edit(&dir.join("zarr.json"), |root| {
        root["attributes"]["voxstrata"]["format"] = "geometry/2".into();
    });
    let why = open(&dir).expect_err("another format");
    assert!(
        why.contains("geometry/2") && why.contains("geometry/1"),
        "{why}"
    );
}

#[test]
fn a_store_of_another_format_is_refused_naming_both_where_any_store_opens() {
    let (_tmp, dir) = copy("geometry-cube-quad.zarr");
    edit(&dir.join("zarr.json"), |root| {
        root["attributes"]["voxstrata"]["format"] = "geometry/2".into();
    });
    let why = pollster::block_on(voxstrata_io::open_any(Arc::new(FsStore::new(&dir))))
        .expect_err("another format")
        .to_string();
    assert_eq!(
        why,
        "the store is of the format geometry/2. Studio reads result/4 (meshes), result/5 \
         (voxels) and geometry/1 (the geometry voxstrata import writes)."
    );
}

/// A store that records the keys it was asked for.
struct Recording {
    inner: FsStore,
    asked: std::sync::Mutex<Vec<String>>,
}

impl Store for Recording {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: voxstrata_io::zarr3::ByteRange,
    ) -> futures_util::future::BoxFuture<'a, Result<Option<Vec<u8>>, voxstrata_io::DataError>> {
        self.asked.lock().unwrap().push(key.to_owned());
        self.inner.get(key, range)
    }
}

#[test]
fn one_raster_is_read_without_the_rest_of_the_store() {
    let dir = geometry_fixture("geometry-slide-field.zarr");
    let store = Arc::new(Recording {
        inner: FsStore::new(&dir),
        asked: Default::default(),
    });
    let raster = pollster::block_on(GeometryStore::open_raster(store.clone(), "necrosis"))
        .expect("the raster");
    let asked = store.asked.lock().unwrap().clone();
    assert!(
        asked
            .iter()
            .all(|k| k == "zarr.json" || k.starts_with("rasters/necrosis/values/")),
        "{asked:?}"
    );
    let whole = open(&dir).unwrap();
    let all = whole.raster("necrosis").unwrap();
    assert_eq!(raster.shape, all.shape);
    assert_eq!(raster.origin_um, all.origin_um);
    let same = raster
        .values
        .iter()
        .zip(all.values.iter())
        .all(|(a, b)| a == b || (a.is_nan() && b.is_nan()));
    assert!(same);
    // a raster it has not is said
    let none = pollster::block_on(GeometryStore::open_raster(store, "glucose"));
    assert_eq!(
        none.err().map(|e| e.to_string()).as_deref(),
        Some("The geometry store has no raster glucose.")
    );
}

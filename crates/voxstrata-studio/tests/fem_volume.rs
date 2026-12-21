//! The volume of a mesh: its variables resampled into the bricks of a grid of its median edge,
//! drawn by the volume pass as voxels are; missing values clear; each panel its own field; a
//! grid beyond the device refused with why.

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use common::settle;
use egui_kittest::Harness;
use image::RgbaImage;
use voxstrata_data::mesh::MeshSource;
use voxstrata_data::volume::BrickSource;
use voxstrata_doc::{Mode3d, RangeMode};
use voxstrata_io::result4::Result4Store;
use voxstrata_io::testing::Result4Builder;
use voxstrata_io::zarr3::FsStore;
use voxstrata_render::Hit;
use voxstrata_render::volume::{BRICK, BrickKey, CORE, VolumeGrid};
use voxstrata_studio::bridge::{decode, encode};
use voxstrata_studio::courses::Courses;
use voxstrata_studio::mesh_bricks::{MeshBricks, MeshVolume, Resampler};
use voxstrata_studio::mesh_worker::{Answered, FromMesh, MeshServer, RemoteMesh, ToMesh};
use voxstrata_studio::pins::Pins;
use voxstrata_studio::probe::{Aim, Probe, ProbeReading};
use voxstrata_studio::{Dataset, StudioApp};

/// A linear field.
fn linear(t: u32, p: [f64; 3]) -> f64 {
    0.5 * p[0] - 2.0 * p[1] + 3.0 * p[2] + 10.0 * f64::from(t)
}

/// A store of 70 x 2 x 2 cubes of 1 um (a grid of two levels): a linear field `linear`, a field
/// `glucose` of 1 everywhere, and a field `half` of 1 for x below 35 um, missing beyond.
fn long(dir: &Path) -> PathBuf {
    let path = dir.join("long.zarr");
    Result4Builder::cubes([70, 2, 2], 1.0, &[0.0, 60.0])
        .field("linear", linear)
        .field("glucose", |_, _| 1.0)
        .field("half", |_, p| if p[0] < 35.0 { 1.0 } else { f64::NAN })
        .field("none", |_, _| f64::NAN)
        .cell_elements((0..280).collect())
        .cell_value("ATP", |_, cube| cube as f64 * 2.0 + 1.0)
        .write(&path);
    path
}

fn open(path: &Path) -> Arc<Result4Store> {
    Arc::new(pollster::block_on(Result4Store::open(Arc::new(FsStore::new(path)))).unwrap())
}

/// The bricks of variable `key` of `store`, resampled here.
fn bricks_here(store: &Arc<Result4Store>, key: &str) -> MeshBricks {
    let source: Arc<dyn MeshSource> = store.clone();
    let var = source
        .variables()
        .into_iter()
        .find(|v| v.key() == key)
        .expect("the variable");
    let volume = MeshVolume::new(source.clone());
    MeshBricks::new(source, &var, Resampler::Here(volume)).expect("a 3D mesh")
}

/// The centre of the voxel texel `t` of brick `b` (of `key`'s level) samples along axis `a`.
fn centre(grid: &VolumeGrid, key: BrickKey, a: usize, t: u32) -> f64 {
    let dims = grid.level_dims(key.level.into());
    let size = f64::from(grid.voxel_size_at(key.level.into()));
    let v = (i64::from(key.brick[a] * CORE) + i64::from(t) - 1).clamp(0, i64::from(dims[a]) - 1);
    f64::from(grid.origin[a]) + (v as f64 + 0.5) * size
}

/// A message to the worker and where its answer goes.
type Call = (Vec<u8>, Sender<Result<Vec<u8>, String>>);

/// The worker's inbox.
static WORKER: OnceLock<Mutex<Sender<Call>>> = OnceLock::new();

/// The window's link to the worker.
fn ask(request: Vec<u8>) -> Answered {
    let (reply, answer) = channel();
    if let Some(worker) = WORKER.get() {
        let _ = worker.lock().unwrap().send((request, reply));
    }
    Box::pin(async move { answer.recv().map_err(|_| "no mesh worker".to_owned())? })
}

/// The worker's store: the long store, in a directory kept for the test run.
static WORKER_STORE: OnceLock<PathBuf> = OnceLock::new();

/// A worker on a thread of its own (one for the tests) holding the long store once it is
/// opened: the store's path, and the window's link to the worker.
fn worker() -> (PathBuf, Arc<RemoteMesh>) {
    let path = WORKER_STORE
        .get_or_init(|| {
            let dir = tempfile::tempdir().unwrap().keep();
            let path = long(&dir);
            let (inbox, calls) = channel::<Call>();
            assert!(WORKER.set(Mutex::new(inbox)).is_ok(), "one worker");
            let held = path.clone();
            std::thread::spawn(move || {
                let mut server: Option<MeshServer> = None;
                for (bytes, reply) in calls {
                    let answer = match decode::<ToMesh>(&bytes).unwrap() {
                        ToMesh::Open { .. } => {
                            let opened = pollster::block_on(MeshServer::new(open(&held), None));
                            let state = opened.state();
                            server = Some(opened);
                            FromMesh::Opened(Ok(state))
                        }
                        request => pollster::block_on(server.as_ref().unwrap().answer(request)),
                    };
                    let _ = reply.send(Ok(encode(&answer)));
                }
            });
            path
        })
        .clone();
    let remote = pollster::block_on(RemoteMesh::open("long.zarr", None, ask)).unwrap();
    (path, Arc::new(remote))
}

#[test]
fn the_texture_of_a_linear_field_matches_the_field_at_its_samples() {
    let dir = tempfile::tempdir().unwrap();
    let path = long(dir.path());
    let store = open(&path);
    let bricks = bricks_here(&store, "fields/linear");
    // voxels of the median edge over the mesh's box, levels until one brick
    let grid = bricks.grid();
    assert_eq!(grid.voxel_size, 1.0);
    assert_eq!(grid.dims, [70, 2, 2]);
    assert_eq!(grid.levels, 2);
    assert_eq!(grid.bricks(1), [1, 1, 1]);
    assert!(bricks.resampled());
    assert_eq!(bricks.times(), 2);
    // the same bricks made by the mesh worker
    let (_, remote) = worker();
    let var = remote
        .variables()
        .into_iter()
        .find(|v| v.key() == "fields/linear")
        .unwrap();
    let theirs = MeshBricks::new(remote.clone(), &var, Resampler::Worker(remote.clone()))
        .expect("a 3D mesh");
    assert_eq!(theirs.grid(), grid);
    for time in [0, 1] {
        for level in [0u8, 1] {
            let [bx, by, bz] = grid.bricks(level.into());
            for brick in
                (0..bx).flat_map(|i| (0..by).flat_map(move |j| (0..bz).map(move |k| [i, j, k])))
            {
                let key = BrickKey { time, level, brick };
                let texels = bricks.brick(key).expect("a brick");
                assert_eq!(texels.len(), (BRICK * BRICK * BRICK) as usize);
                for (n, v) in texels.iter().enumerate() {
                    let t = [
                        n as u32 % BRICK,
                        n as u32 / BRICK % BRICK,
                        n as u32 / (BRICK * BRICK),
                    ];
                    let p = [0, 1, 2].map(|a| centre(&grid, key, a, t[a]));
                    let want = linear(time, p);
                    assert!(
                        (f64::from(*v) - want).abs() <= 1e-4 * want.abs().max(1.0),
                        "{key:?} texel {t:?} at {p:?}: {v}, the field {want}"
                    );
                }
                let made = pollster::block_on(theirs.brick_async(key)).expect("a brick");
                assert!(
                    made == texels,
                    "{key:?}: the worker's brick is the window's"
                );
            }
        }
    }
}

/// The probe's reading of `sources` at `p` once its value arrived.
fn probed(
    probe: &mut Probe,
    sources: &[(String, Arc<dyn BrickSource>)],
    p: [f32; 3],
) -> ProbeReading {
    probed_at(probe, sources, p, 1)
}

/// The probe's reading of `sources` at `p` at time `time` once its value arrived.
fn probed_at(
    probe: &mut Probe,
    sources: &[(String, Arc<dyn BrickSource>)],
    p: [f32; 3],
    time: u32,
) -> ProbeReading {
    let hit = Some(Hit {
        layer: 1,
        position: glam::Vec3::from(p),
        item: 0,
        error: 0.0,
    });
    let start = std::time::Instant::now();
    loop {
        let reading = probe.at(hit, Aim::Solid, sources, time);
        if !probe.loading() {
            return reading.expect("a reading");
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the probe never read"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn the_probe_reads_the_store_at_the_point_it_names() {
    let (path, remote) = worker();
    let store = open(&path);
    for key in ["fields/linear", "cells/ATP"] {
        let here: Arc<dyn BrickSource> = Arc::new(bricks_here(&store, key));
        let var = remote
            .variables()
            .into_iter()
            .find(|v| v.key() == key)
            .unwrap();
        let theirs: Arc<dyn BrickSource> = Arc::new(
            MeshBricks::new(remote.clone(), &var, Resampler::Worker(remote.clone()))
                .expect("a 3D mesh"),
        );
        let mut probe = Probe::new();
        // points off the voxels' centres, the field there in float64
        for p in [[12.3f32, 1.7, 0.2], [40.9, 0.05, 1.95], [0.6, 1.1, 1.3]] {
            let at = p.map(f64::from);
            let want = if key == "fields/linear" {
                linear(1, at)
            } else {
                // the number of the cube holding it
                (at[0].floor() + 70.0 * (at[1].floor() + 2.0 * at[2].floor())) * 2.0 + 1.0
            };
            for (who, bricks) in [("here", &here), ("the worker", &theirs)] {
                let sources = vec![(key.to_owned(), bricks.clone())];
                let ProbeReading::Value { per_panel, .. } = probed(&mut probe, &sources, p) else {
                    panic!("a value");
                };
                let read = per_panel[0].1.clone().expect("read").expect("a value");
                assert!(
                    (read - want).abs() <= 1e-6 * want.abs().max(1.0),
                    "{key} at {p:?} read {who}: {read}, the store {want}"
                );
            }
        }
    }
}

#[test]
fn a_pins_course_is_the_probe_at_its_point_at_every_time() {
    let (path, remote) = worker();
    let store = open(&path);
    for key in ["fields/linear", "cells/ATP"] {
        let here: Arc<dyn BrickSource> = Arc::new(bricks_here(&store, key));
        let var = remote
            .variables()
            .into_iter()
            .find(|v| v.key() == key)
            .unwrap();
        let theirs: Arc<dyn BrickSource> = Arc::new(
            MeshBricks::new(remote.clone(), &var, Resampler::Worker(remote.clone()))
                .expect("a 3D mesh"),
        );
        // a point off the voxels' centres
        let p = [12.3f32, 1.7, 0.2];
        for (who, bricks) in [("here", &here), ("the worker", &theirs)] {
            let sources = vec![(key.to_owned(), bricks.clone())];
            let mut pins = Pins::default();
            pins.set_grid(Some(([0.0; 3], [70.0, 2.0, 2.0])));
            pins.add(p.map(f64::from)).unwrap();
            let mut courses = Courses::default();
            let start = std::time::Instant::now();
            let lanes = loop {
                let lanes = courses.poll(&pins, &sources, 0);
                if courses.failure().is_none() && courses.status().is_none() && !courses.busy() {
                    break lanes;
                }
                assert!(courses.failure().is_none(), "{:?}", courses.failure());
                assert!(start.elapsed() < Duration::from_secs(20), "{lanes:?}");
                std::thread::sleep(Duration::from_millis(2));
            };
            let course = &lanes[0].lines[0].values;
            assert_eq!(course.len(), 2);
            assert_eq!(
                courses.level_text().as_deref(),
                Some("Values from the mesh")
            );
            let mut probe = Probe::new();
            for (time, value) in course.iter().enumerate() {
                let ProbeReading::Value { per_panel, .. } =
                    probed_at(&mut probe, &sources, p, time as u32)
                else {
                    panic!("a value");
                };
                let probed = per_panel[0].1.clone().expect("read").expect("a value");
                let course = value.expect("a value");
                assert!(
                    (course - probed).abs() <= 1e-6 * probed.abs().max(1.0),
                    "{key} at time {time} read {who}: the course {course}, the probe {probed}"
                );
            }
        }
    }
}

#[test]
fn the_inspector_names_what_the_panel_draws() {
    use egui_kittest::kittest::Queryable;
    let dir = tempfile::tempdir().unwrap();
    let path = long(dir.path());
    let mut h = window(Dataset::open(&path, Some("glucose")).unwrap());
    h.state_mut().set_all_3d();
    show(&mut h, 0, "glucose");
    settle(&mut h);
    // the volume mode draws the mesh's volume: the inspector says so, as its layer does
    assert!(
        h.query_by_label("glucose \u{00b7} volume").is_some(),
        "the layer"
    );
    assert!(
        h.query_by_label("volume").is_some(),
        "the inspector's title"
    );
    assert!(h.query_by_label("mesh").is_none(), "the inspector's title");
    // the cutaway draws the mesh itself
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Cutaway;
    settle(&mut h);
    assert!(h.query_by_label("mesh").is_some(), "the inspector's title");
    assert!(
        h.query_by_label("volume").is_none(),
        "the inspector's title"
    );
}

/// A window on `dataset`, its panels in 3D.
fn window(dataset: Dataset) -> Harness<'static, StudioApp> {
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::new(cc, dataset).expect("the window"));
    h.state_mut().set_all_3d();
    h
}

/// Panel `index` shows `variable` in the volume mode, its range fixed to [0, 2].
fn show(h: &mut Harness<'static, StudioApp>, index: usize, variable: &str) {
    let panel = &mut h.state_mut().document_mut().panels[index];
    panel.variable = variable.to_owned();
    panel.settings.range = RangeMode::Fixed { lo: 0.0, hi: 2.0 };
    panel.settings.mode = Mode3d::Volume;
}

/// Panel 0's picture with the data shown and hidden (the Volume switch).
fn with_and_without(h: &mut Harness<'static, StudioApp>) -> (RgbaImage, RgbaImage) {
    use egui_kittest::kittest::Queryable;
    let shown = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_label("Show mesh").click();
    settle(h);
    let hidden = h.state_mut().capture_panel(0).expect("the panel");
    h.get_by_label("Show mesh").click();
    settle(h);
    (shown, hidden)
}

/// The pixels of `a` and `b` that differ.
fn differ(a: &RgbaImage, b: &RgbaImage) -> usize {
    assert_eq!(a.dimensions(), b.dimensions());
    a.pixels().zip(b.pixels()).filter(|(p, q)| p != q).count()
}

#[test]
fn missing_values_in_the_voxels_are_clear() {
    let dir = tempfile::tempdir().unwrap();
    let path = long(dir.path());
    // off the mesh and where a vertex of the cell has no value, a texel is missing
    let store = open(&path);
    let bricks = bricks_here(&store, "fields/half");
    let grid = bricks.grid();
    let texels = bricks
        .brick(BrickKey {
            time: 0,
            level: 0,
            brick: [0, 0, 0],
        })
        .unwrap();
    for (n, v) in texels.iter().enumerate() {
        let i = n as u32 % BRICK;
        let x = centre(
            &grid,
            BrickKey {
                time: 0,
                level: 0,
                brick: [0; 3],
            },
            0,
            i,
        );
        // the cubes holding x < 34 have every vertex below 35
        if x < 34.0 {
            assert_eq!(*v, 1.0, "texel {n} at x {x}");
        } else if x > 35.0 {
            assert!(v.is_nan(), "texel {n} at x {x}: {v}");
        }
    }
    // a field missing everywhere draws nothing; one missing in part draws its other part
    let mut h = window(Dataset::open(&path, Some("none")).unwrap());
    show(&mut h, 0, "none");
    settle(&mut h);
    let (shown, hidden) = with_and_without(&mut h);
    assert_eq!(
        differ(&shown, &hidden),
        0,
        "nothing of a field without values"
    );
    show(&mut h, 0, "half");
    settle(&mut h);
    let (shown, hidden) = with_and_without(&mut h);
    assert!(
        differ(&shown, &hidden) > 1000,
        "the half with values is drawn"
    );
    // the other half is not drawn as a value: the picture is not that of a field of 1
    let half = shown;
    show(&mut h, 0, "glucose");
    settle(&mut h);
    let (whole, _) = with_and_without(&mut h);
    assert!(
        differ(&half, &whole) > 1000,
        "the half without values is clear"
    );
}

/// A mesh store whose values are read once `gate` opens.
struct Gated {
    store: Arc<Result4Store>,
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl MeshSource for Gated {
    fn mesh(&self) -> Arc<voxstrata_data::mesh::FemMesh> {
        self.store.mesh()
    }
    fn times(&self) -> Vec<f64> {
        self.store.times()
    }
    /// A unit of its own: its volume's times are in it.
    fn time_unit(&self) -> String {
        "min".to_owned()
    }
    fn written(&self) -> u32 {
        self.store.written()
    }
    fn variables(&self) -> Vec<voxstrata_data::mesh::MeshVar> {
        self.store.variables()
    }
    fn values(
        &self,
        var: &str,
        time: u32,
    ) -> voxstrata_data::BoxFuture<'_, Result<Arc<[f64]>, voxstrata_data::DataError>> {
        let (lock, open) = &*self.gate;
        let mut opened = lock.lock().unwrap();
        while !*opened {
            opened = open.wait(opened).unwrap();
        }
        self.store.values(var, time)
    }
    fn extent(&self, var: &str, time: Option<u32>) -> Option<[f64; 2]> {
        self.store.extent(var, time)
    }
    fn cell_of_value(&self) -> Arc<[u32]> {
        self.store.cell_of_value()
    }
    fn refresh(&self) -> voxstrata_data::BoxFuture<'_, Result<bool, voxstrata_data::DataError>> {
        self.store.refresh()
    }
}

#[test]
fn a_texture_is_missing_everywhere_until_it_is_filled() {
    let dir = tempfile::tempdir().unwrap();
    let path = long(dir.path());
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let gated = Arc::new(Gated {
        store: open(&path),
        gate: gate.clone(),
    });
    let var = gated
        .variables()
        .into_iter()
        .find(|v| v.name == "glucose")
        .unwrap();
    let bricks = MeshBricks::new(
        gated.clone(),
        &var,
        Resampler::Here(MeshVolume::new(gated.clone())),
    )
    .expect("a 3D mesh");
    assert_eq!(bricks.time_unit(), "min", "the store's time unit");
    let dataset =
        Dataset::of_mesh_source("long".to_owned(), gated, Some("glucose")).expect("the store");
    let mut h = window(dataset);
    show(&mut h, 0, "glucose");
    // the bricks are being made: the window draws on, and nothing of the volume shows
    for _ in 0..40 {
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!h.state().settled(), "the bricks are not made yet");
    let waiting = h.state_mut().capture_panel(0).expect("the panel");
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    settle(&mut h);
    let (shown, hidden) = with_and_without(&mut h);
    assert_eq!(
        differ(&waiting, &hidden),
        0,
        "nothing before the bricks arrive"
    );
    assert!(differ(&shown, &hidden) > 1000, "the volume once they did");
}

#[test]
fn panels_on_one_grid_keep_their_own_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = long(dir.path());
    let mut h = window(Dataset::open(&path, Some("linear")).unwrap());
    h.state_mut().show_variables(&["linear", "glucose"]);
    h.state_mut().set_all_3d();
    show(&mut h, 0, "linear");
    show(&mut h, 1, "glucose");
    h.state_mut().document_mut().panels[0].settings.range = RangeMode::Fixed {
        lo: -10.0,
        hi: 50.0,
    };
    settle(&mut h);
    let linear = h.state_mut().capture_panel(0).expect("panel 0");
    let glucose = h.state_mut().capture_panel(1).expect("panel 1");
    assert!(differ(&linear, &glucose) > 1000, "two fields, two pictures");
    // swapped: each panel draws the other's field, as the other drew it
    show(&mut h, 0, "glucose");
    show(&mut h, 1, "linear");
    h.state_mut().document_mut().panels[1].settings.range = RangeMode::Fixed {
        lo: -10.0,
        hi: 50.0,
    };
    settle(&mut h);
    let now_glucose = h.state_mut().capture_panel(0).expect("panel 0");
    let now_linear = h.state_mut().capture_panel(1).expect("panel 1");
    assert_eq!(differ(&now_glucose, &glucose), 0, "glucose as before");
    assert_eq!(
        differ(&now_linear, &linear),
        0,
        "the linear field as before"
    );
}

#[test]
fn the_bricks_of_a_mesh_are_made_off_the_window_thread_and_the_probe_says_resampled() {
    let dir = tempfile::tempdir().unwrap();
    let path = long(dir.path());
    let work = voxstrata_pipeline::mesh::mesh_work_here();
    let guides = voxstrata_render::volume::guides_built_here();
    let mut h = window(Dataset::open(&path, Some("glucose")).unwrap());
    // panel 1 shows glucose too, its cutaway: what it draws is the mesh's own
    h.state_mut().show_variables(&["glucose", "glucose"]);
    h.state_mut().set_all_3d();
    show(&mut h, 0, "glucose");
    show(&mut h, 1, "glucose");
    h.state_mut().document_mut().panels[1].settings.mode = Mode3d::Cutaway;
    settle(&mut h);
    let (shown, hidden) = with_and_without(&mut h);
    assert!(differ(&shown, &hidden) > 1000, "the volume is drawn");
    assert_eq!(
        voxstrata_pipeline::mesh::mesh_work_here(),
        work,
        "no brick resampled on the window's thread"
    );
    assert_eq!(
        voxstrata_render::volume::guides_built_here(),
        guides,
        "no brick's guide built on the window's thread"
    );
    // the layers name what the panel selected draws
    use egui_kittest::kittest::Queryable;
    assert!(
        h.query_by_label("glucose \u{00b7} volume").is_some(),
        "the volume's layer"
    );
    // over the cutaway the probe does not say resampled
    let rect = h.state().panel_chrome(1).expect("panel 1").panel;
    h.hover_at(rect.center());
    settle(&mut h);
    let report = h.state().report();
    assert_eq!(report["probe"]["panel"], 1, "{report}");
    assert_eq!(report["probe"]["resampled"], false, "{}", report["probe"]);
    // the probe at the panel's centre reads the volume's value, and says it is resampled
    let rect = h.state().panel_chrome(0).expect("the panel").panel;
    h.hover_at(rect.center());
    settle(&mut h);
    let report = h.state().report();
    let probe = &report["probe"];
    assert_eq!(probe["resampled"], true, "{probe}");
    let value = probe["values"][0][1].as_f64();
    assert_eq!(value, Some(1.0), "{probe}");
    // read at the point of the mesh, of no level
    assert!(probe["level"].is_null(), "{probe}");
    assert!(
        h.query_by_label_contains("\u{00b5}m \u{00b7} resampled")
            .is_some(),
        "the readout says so"
    );
}

#[test]
fn a_grid_beyond_the_device_is_refused_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stretched.zarr");
    // nine cubes of 1 um and one stretched to 100 m: a grid of 10^8 voxels along x
    Result4Builder::cubes([10, 1, 1], 1.0, &[0.0])
        .moved(|p| if p[0] > 9.5 { [1e8, p[1], p[2]] } else { p })
        .field("glucose", |_, _| 1.0)
        .write(&path);
    let mut h = window(Dataset::open(&path, None).unwrap());
    show(&mut h, 0, "glucose");
    settle(&mut h);
    assert_eq!(
        h.state().document().panels[0].settings.mode,
        Mode3d::Volume,
        "the panel keeps its mode"
    );
    // what happened (in Studio's voxels, the mesh is too long) and what shows it instead
    let edge = bricks_grid(&path).voxel_size;
    let notes = h.state().notes();
    let want = format!(
        "No volume: in voxels of its median edge ({}) this mesh is {} long, and Studio draws at \
         most 2,031,616. The cutaway and the iso-surfaces show it.",
        voxstrata_doc::format::format_quantity(f64::from(edge), "um", 3),
        voxstrata_doc::format::format_count(u64::from(bricks_grid(&path).dims[0])),
    );
    assert!(notes.contains(&want), "{notes:?}");
    assert!(want.chars().count() < 160, "short: {want}");
    let (shown, hidden) = with_and_without(&mut h);
    assert_eq!(differ(&shown, &hidden), 0, "no cloud");
}

#[test]
fn the_volume_of_a_mesh_reaches_its_faces() {
    // A box of 6^3 cubes turned 30 degrees about z: no face lies on the grid's voxels. Its
    // volume's outline is the cutaway's within a few pixels on average, with no part of a voxel
    // lost along its faces (which drew 4.9 px in from them).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("turned.zarr");
    let (sin, cos) = 30f64.to_radians().sin_cos();
    Result4Builder::cubes([6, 6, 6], 1.0, &[0.0])
        .moved(|p| [cos * p[0] - sin * p[1], sin * p[0] + cos * p[1], p[2]])
        .field("glucose", |_, _| 1.0)
        .write(&path);
    let mut h = window(Dataset::open(&path, None).unwrap());
    show(&mut h, 0, "glucose");
    h.state_mut().document_mut().shared.clip = false;
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Cutaway;
    settle(&mut h);
    let cutaway = h.state_mut().capture_panel(0).expect("the panel");
    h.state_mut().document_mut().panels[0].settings.mode = Mode3d::Volume;
    settle(&mut h);
    let volume = h.state_mut().capture_panel(0).expect("the panel");
    let (w, ht) = cutaway.dimensions();
    // a voxel in pixels, at the box's centre
    let camera = h.state().camera(0);
    let edge = f64::from(bricks_grid(&path).voxel_size);
    let view_proj = camera.view_proj(w as f32 / ht as f32);
    let px = |p: glam::Vec3| {
        let c = view_proj * p.extend(1.0);
        glam::Vec2::new(c.x / c.w * w as f32 / 2.0, c.y / c.w * ht as f32 / 2.0)
    };
    let centre = glam::Vec3::new(0.0, 3.0, 3.0);
    let voxel = (px(centre + glam::Vec3::X * edge as f32) - px(centre)).length();
    let background = *cutaway.get_pixel(1, 1);
    let mask = |p: &RgbaImage| -> Vec<bool> {
        p.pixels()
            .map(|q| q.0.iter().zip(background.0).any(|(a, b)| a.abs_diff(b) > 6))
            .collect()
    };
    let (cut, vol) = (mask(&cutaway), mask(&volume));
    let at = |m: &[bool], x: i64, y: i64| {
        x >= 0 && y >= 0 && x < w as i64 && y < ht as i64 && m[(y as u32 * w + x as u32) as usize]
    };
    let mut edges = 0;
    for y in 0..ht as i64 {
        for x in 0..w as i64 {
            if at(&cut, x, y)
                && [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .any(|(dx, dy)| !at(&cut, x + dx, y + dy))
            {
                edges += 1;
            }
        }
    }
    let missing = cut.iter().zip(&vol).filter(|(c, v)| **c && !**v).count();
    let bleed = cut.iter().zip(&vol).filter(|(c, v)| !**c && **v).count();
    let (missing, bleed) = (missing as f32 / edges as f32, bleed as f32 / edges as f32);
    // on average along the outline: a voxel lost at a face would be a large part of one
    assert!(
        missing <= 2.5 && bleed <= 2.5,
        "the outline within 2.5 px of the faces (a voxel {voxel:.1} px): {missing:.1} px in, \
         {bleed:.1} px out"
    );
}

/// The grid of the volume of the store at `path`.
fn bricks_grid(path: &Path) -> VolumeGrid {
    bricks_here(&open(path), "fields/glucose").grid()
}

#[test]
fn the_volume_at_a_time_not_written_draws_nothing_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("half.zarr");
    Result4Builder::cubes([6, 2, 2], 1.0, &[0.0, 60.0])
        .field("glucose", |_, _| 1.0)
        .written(1)
        .write(&path);
    let mut h = window(Dataset::open(&path, None).unwrap());
    show(&mut h, 0, "glucose");
    settle(&mut h);
    let (shown, hidden) = with_and_without(&mut h);
    assert!(
        differ(&shown, &hidden) > 1000,
        "the volume at the time written"
    );
    h.state_mut().set_time(1);
    settle(&mut h);
    let (shown, hidden) = with_and_without(&mut h);
    assert_eq!(differ(&shown, &hidden), 0, "nothing of a time not written");
    let notes = h.state().notes();
    assert!(
        notes.iter().any(|n| n == "Not written at this time."),
        "{notes:?}"
    );
}

#[test]
fn a_mesh_of_more_bricks_than_the_device_holds_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vast.zarr");
    // cubes of 1 um and one corner moved a metre out in x, y and z: 15 levels (within what
    // Studio draws) of 10^18 voxels, past what any device's page tables hold
    Result4Builder::cubes([4, 4, 4], 1.0, &[0.0])
        .moved(|p| {
            if p.iter().all(|&c| c > 3.5) {
                [1e6; 3]
            } else {
                p
            }
        })
        .field("glucose", |_, _| 1.0)
        .write(&path);
    let grid = bricks_grid(&path);
    assert_eq!(grid.levels, 15);
    let mut h = window(Dataset::open(&path, None).unwrap());
    show(&mut h, 0, "glucose");
    settle(&mut h);
    let pages: u64 = (0..grid.levels)
        .map(|l| {
            grid.bricks(l)
                .iter()
                .map(|&b| u64::from(b))
                .product::<u64>()
        })
        .sum();
    let want = format!(
        "No volume: in voxels of its median edge ({}) this mesh takes {} bricks, more than this \
         graphics device holds. The cutaway and the iso-surfaces show it.",
        voxstrata_doc::format::format_quantity(f64::from(grid.voxel_size), "um", 3),
        voxstrata_doc::format::format_count(pages),
    );
    let notes = h.state().notes();
    assert!(notes.contains(&want), "{notes:?}");
    let (shown, hidden) = with_and_without(&mut h);
    assert_eq!(differ(&shown, &hidden), 0, "no cloud");
}

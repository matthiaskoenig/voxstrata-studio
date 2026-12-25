//! `voxstrata-batch` as a job script runs it: pictures and movies of documents over a store the
//! builder writes, on the software adapter in CI (`WGPU_ADAPTER_NAME=llvmpipe`).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::Duration;

use voxstrata_batch::{Batch, BatchError};
use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_doc::{Document, Source, ViewKind};
use voxstrata_io::result5::ResultStore;
use voxstrata_io::testing::Result5Builder;
use voxstrata_render::Gpu;
use voxstrata_render::volume::{BrickKey, VolumeGrid};

const TIMES: [f64; 3] = [0.0, 1.0, 2.0];

/// A store of a field whose value varies in space and time, in `dir`.
fn store(dir: &Path) -> PathBuf {
    let path = dir.join("run.zarr");
    Result5Builder::new([48, 40, 32], 5.0, &TIMES)
        .field("glucose", "mM", |t, z, y, x| {
            ((x as f32 * 0.3).sin() + (y as f32 * 0.2).cos() + z as f32 * 0.05 + t as f32) / 4.0
        })
        .write(&path);
    path
}

/// A document over the store at `path`: one panel, in 2D or 3D.
fn document(path: &Path, view: ViewKind) -> Document {
    let mut doc = Document::new(Some(Source::Store {
        url: path.display().to_string(),
        server: None,
    }));
    doc.panels[0].variable = "glucose".into();
    doc.panels[0].settings.view = view;
    doc
}

fn write_doc(dir: &Path, doc: &Document) -> PathBuf {
    let path = dir.join("doc.json");
    std::fs::write(&path, serde_json::to_string_pretty(doc).unwrap()).unwrap();
    path
}

fn gpu() -> Gpu {
    pollster::block_on(Gpu::headless()).expect("a GPU (WGPU_ADAPTER_NAME=llvmpipe in CI)")
}

fn batch(args: &[&str], path: Option<&std::ffi::OsStr>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_voxstrata-batch"));
    command.args(args);
    if let Some(path) = path {
        command.env("PATH", path);
    }
    command.output().expect("voxstrata-batch runs")
}

/// A source that takes its time over each brick (a slow network store).
struct Slow(Arc<dyn BrickSource>);

impl BrickSource for Slow {
    fn grid(&self) -> VolumeGrid {
        self.0.grid()
    }
    fn times(&self) -> u32 {
        self.0.times()
    }
    fn time_values(&self) -> Vec<f64> {
        self.0.time_values()
    }
    fn value_range(&self) -> [f32; 2] {
        self.0.value_range()
    }
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        std::thread::sleep(Duration::from_millis(20));
        self.0.brick(key)
    }
}

#[test]
fn render_waits_for_every_brick() {
    let dir = tempfile::tempdir().unwrap();
    let path = store(dir.path());
    let gpu = gpu();
    for view in [ViewKind::TwoD, ViewKind::ThreeD] {
        let doc = document(&path, view);
        let fast = pollster::block_on(voxstrata_batch::render(&gpu, &doc, [320, 240], Some(1.0)))
            .expect("the picture");
        // the same document over a slow source: the picture waits for every brick
        let store = pollster::block_on(ResultStore::open(Arc::new(
            voxstrata_io::zarr3::FsStore::new(&path),
        )))
        .unwrap();
        let source = pollster::block_on(store.field("glucose")).unwrap();
        let slow: Arc<dyn BrickSource> = Arc::new(Slow(source));
        let mut b = Batch::with_sources(&gpu, &doc, None, vec![("glucose".into(), slow)]).unwrap();
        b.set_look(voxstrata_batch::default_look(&b_grid(&path)));
        let waited = pollster::block_on(b.frame([320, 240], Some(1.0))).expect("the picture");
        assert!(
            b.slice_levels().iter().all(|&l| l == 0),
            "{view:?}: a slice drawn from a coarse level: {:?}",
            b.slice_levels()
        );
        assert!(
            fast == waited,
            "{view:?}: the picture over a slow source differs: it did not wait for every brick"
        );
        let distinct: std::collections::HashSet<[u8; 4]> = fast.pixels().map(|p| p.0).collect();
        assert!(distinct.len() > 20, "{view:?}: the picture shows the field");
    }
}

fn b_grid(path: &Path) -> VolumeGrid {
    let store = pollster::block_on(ResultStore::open(Arc::new(
        voxstrata_io::zarr3::FsStore::new(path),
    )))
    .unwrap();
    pollster::block_on(store.field("glucose")).unwrap().grid()
}

#[test]
fn a_picture_of_another_time_differs() {
    let dir = tempfile::tempdir().unwrap();
    let doc = document(&store(dir.path()), ViewKind::TwoD);
    let gpu = gpu();
    let mut b = pollster::block_on(Batch::open(&gpu, &doc)).unwrap();
    let first = pollster::block_on(b.frame([200, 150], Some(0.0))).unwrap();
    let last = pollster::block_on(b.frame([200, 150], Some(2.0))).unwrap();
    assert!(first != last);
    assert_eq!(b.times(), TIMES.to_vec());
}

#[test]
fn an_image_over_more_than_three_decades_is_drawn_in_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.zarr");
    Result5Builder::new([24, 20, 9], 5.0, &[0.0])
        .field("glucose", "mM", |_, _, _, x| {
            10f32.powf(-6.0 + 6.0 * x as f32 / 23.0)
        })
        .write(&path);
    let gpu = gpu();
    let of = |log: Option<bool>| {
        let mut doc = document(&path, ViewKind::TwoD);
        doc.panels[0].settings.log = log;
        pollster::block_on(voxstrata_batch::render(&gpu, &doc, [200, 150], None)).unwrap()
    };
    let own = of(None);
    assert!(own != of(Some(false)), "not linear");
    assert!(
        own == of(Some(true)),
        "its own scale is the log one, as in Studio"
    );
}

/// A source whose bricks of time `time` cannot be read while `down`.
struct Down {
    source: Arc<dyn BrickSource>,
    time: u32,
    down: Arc<std::sync::atomic::AtomicBool>,
}

impl BrickSource for Down {
    fn grid(&self) -> VolumeGrid {
        self.source.grid()
    }
    fn times(&self) -> u32 {
        self.source.times()
    }
    fn time_values(&self) -> Vec<f64> {
        self.source.time_values()
    }
    fn value_range(&self) -> [f32; 2] {
        self.source.value_range()
    }
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        if key.time == self.time && self.down.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(DataError::Failed("the disk was busy".into()));
        }
        self.source.brick(key)
    }
}

/// The sample which says whether an image is drawn in log is of the last time written: where it
/// cannot be read the picture of another time fails with the reason, instead of coming out in a
/// scale Studio does not show; asked for again, it is drawn once the read succeeds. An image
/// whose document says linear needs no sample.
#[test]
fn a_picture_whose_sample_cannot_be_read_fails_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wide.zarr");
    Result5Builder::new([24, 20, 9], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |_, _, _, x| {
            10f32.powf(-6.0 + 6.0 * x as f32 / 23.0)
        })
        .write(&path);
    let gpu = gpu();
    let mut doc = document(&path, ViewKind::TwoD);
    let store = pollster::block_on(ResultStore::open(Arc::new(
        voxstrata_io::zarr3::FsStore::new(&path),
    )))
    .unwrap();
    let down = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let source: Arc<dyn BrickSource> = Arc::new(Down {
        source: pollster::block_on(store.field("glucose")).unwrap(),
        time: 1,
        down: down.clone(),
    });
    let of = |doc: &Document| {
        let sources = vec![("glucose".into(), source.clone())];
        let mut b = Batch::with_sources(&gpu, doc, None, sources).unwrap();
        b.set_look(voxstrata_batch::default_look(&b_grid(&path)));
        b
    };
    let mut b = of(&doc);
    let failed = pollster::block_on(b.frame([200, 150], Some(0.0)));
    let Err(BatchError::Data(why)) = failed else {
        panic!("a picture was drawn without its sample");
    };
    assert!(
        why.contains("glucose") && why.contains("the disk was busy"),
        "{why}"
    );
    doc.panels[0].settings.log = Some(false);
    pollster::block_on(of(&doc).frame([200, 150], Some(0.0))).expect("linear needs no sample");
    down.store(false, std::sync::atomic::Ordering::Relaxed);
    let again = pollster::block_on(b.frame([200, 150], Some(0.0))).expect("the picture");
    doc.panels[0].settings.log = Some(true);
    let log = pollster::block_on(of(&doc).frame([200, 150], Some(0.0))).unwrap();
    assert!(again == log, "in log, as Studio shows it");
}

#[test]
fn movie_without_ffmpeg_writes_numbered_frames() {
    let dir = tempfile::tempdir().unwrap();
    let doc = write_doc(dir.path(), &document(&store(dir.path()), ViewKind::TwoD));
    let out = dir.path().join("movie.mp4");
    let empty = tempfile::tempdir().unwrap();
    let done = batch(
        &[
            "movie",
            doc.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
            "--size",
            "160x120",
            "--times",
            "0:2",
        ],
        Some(empty.path().as_os_str()),
    );
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let frames = dir.path().join("movie_frames");
    let mut names: Vec<String> = std::fs::read_dir(&frames)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["frame_00001.png", "frame_00002.png", "frame_00003.png"]
    );
    let frame = image::open(frames.join("frame_00002.png")).unwrap();
    assert_eq!((frame.width(), frame.height()), (160, 120));
    assert!(!out.exists());
}

#[test]
fn movie_with_ffmpeg_writes_an_mp4() {
    if voxstrata_batch::movie::ffmpeg().is_none() {
        println!("skipped: no ffmpeg on the PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let doc = write_doc(dir.path(), &document(&store(dir.path()), ViewKind::ThreeD));
    let out = dir.path().join("movie.mp4");
    let done = batch(
        &[
            "movie",
            doc.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
            "--size",
            "161x121",
            "--fps",
            "5",
        ],
        None,
    );
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.len() > 1000);
    assert_eq!(&bytes[4..8], b"ftyp", "an MP4");
}

#[test]
fn json_progress_is_one_object_per_line() {
    let dir = tempfile::tempdir().unwrap();
    let doc = write_doc(dir.path(), &document(&store(dir.path()), ViewKind::TwoD));
    let empty = tempfile::tempdir().unwrap();
    let out = dir.path().join("movie.mp4");
    let done = batch(
        &[
            "movie",
            doc.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
            "--size",
            "96x64",
            "--times",
            "1:2",
            "--json",
        ],
        Some(empty.path().as_os_str()),
    );
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let lines: Vec<serde_json::Value> = String::from_utf8(done.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).expect("a JSON object a line"))
        .collect();
    assert_eq!(
        lines[..2],
        [
            serde_json::json!({ "event": "frame", "index": 1, "of": 2 }),
            serde_json::json!({ "event": "frame", "index": 2, "of": 2 }),
        ]
    );
    assert_eq!(lines[2]["event"], "done");
    assert!(lines[2]["path"].as_str().unwrap().ends_with("movie_frames"));
    assert_eq!(lines.len(), 3);
    // a picture says its one frame and where it went
    let png = dir.path().join("out.png");
    let done = batch(
        &[
            "render",
            doc.to_str().unwrap(),
            "-o",
            png.to_str().unwrap(),
            "--json",
        ],
        None,
    );
    assert!(done.status.success());
    let last: serde_json::Value = serde_json::from_str(
        String::from_utf8(done.stdout)
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(last["event"], "done");
    let picture = image::open(&png).unwrap();
    assert_eq!((picture.width(), picture.height()), (1280, 720));
}

#[test]
fn a_bad_document_exits_2_naming_the_field() {
    let dir = tempfile::tempdir().unwrap();
    let path = store(dir.path());
    let doc = serde_json::to_value(document(&path, ViewKind::TwoD)).unwrap();
    let png = dir.path().join("out.png");
    let mut unknown = doc.clone();
    unknown["panelz"] = serde_json::json!([]);
    let mut no_variable = doc.clone();
    no_variable["panels"][0]["variable"] = "lactate".into();
    for (bad, field) in [(unknown, "panelz"), (no_variable, "lactate")] {
        let file = dir.path().join("bad.json");
        std::fs::write(&file, bad.to_string()).unwrap();
        let done = batch(
            &[
                "render",
                file.to_str().unwrap(),
                "-o",
                png.to_str().unwrap(),
            ],
            None,
        );
        assert_eq!(done.status.code(), Some(2));
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(said.contains(field), "{said}");
    }
    assert!(!png.exists());
    // a bad command line, too
    assert_eq!(batch(&["render"], None).status.code(), Some(2));
}

#[test]
fn a_store_that_cannot_be_read_is_an_error_not_a_hang() {
    let dir = tempfile::tempdir().unwrap();
    let doc = document(&dir.path().join("nowhere.zarr"), ViewKind::TwoD);
    let gpu = gpu();
    let failed = pollster::block_on(voxstrata_batch::render(&gpu, &doc, [64, 64], None));
    assert!(matches!(failed, Err(BatchError::Data(_))), "{failed:?}");
}

#[test]
fn a_geometry_store_is_refused_saying_where_it_opens() {
    let path = voxstrata_io::testing::geometry_fixture("geometry-cube-quad.zarr");
    let doc = document(&path, ViewKind::ThreeD);
    let gpu = gpu();
    let failed = pollster::block_on(Batch::open(&gpu, &doc)).map(|_| ());
    assert_eq!(
        failed.unwrap_err().to_string(),
        format!("the data: {}", voxstrata_batch::GEOMETRY_REFUSED)
    );
    assert_eq!(
        voxstrata_batch::GEOMETRY_REFUSED,
        "the store is a geometry store (geometry/1), which voxstrata-batch does not draw yet: \
         open it in Voxstrata Studio, alone or over the result of its model"
    );
}

#[test]
fn batch_builds_without_ui_or_studio() {
    let tree = Command::new(env!("CARGO"))
        .args([
            "tree",
            "-p",
            "voxstrata-batch",
            "-e",
            "normal",
            "--prefix",
            "none",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree runs");
    assert!(tree.status.success());
    let tree = String::from_utf8(tree.stdout).unwrap();
    assert!(tree.contains("voxstrata-render"));
    for crate_ in [
        "voxstrata-ui",
        "voxstrata-studio",
        "egui",
        "eframe",
        "winit",
    ] {
        assert!(
            !tree.lines().any(|l| l.starts_with(&format!("{crate_} "))),
            "voxstrata-batch depends on {crate_}"
        );
    }
}

#[test]
fn a_time_without_level_0_draws_from_the_finest_level_written() {
    // the engine writes level 0 of a large grid at some times only (bile-200um: every 60th
    // output time); the others are drawn from level 1, not left empty
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sparse.zarr");
    Result5Builder::new([96, 80, 24], 5.0, &TIMES)
        .level0_every(2)
        .field("glucose", "mM", |t, z, y, x| {
            ((x as f32 * 0.3).sin() + (y as f32 * 0.2).cos() + z as f32 * 0.05 + t as f32) / 4.0
        })
        .write(&path);
    let gpu = gpu();
    for view in [ViewKind::TwoD, ViewKind::ThreeD] {
        let doc = document(&path, view);
        let mut b = pollster::block_on(Batch::open(&gpu, &doc)).unwrap();
        for (time, level) in [(0.0, 0), (1.0, 1)] {
            let picture = pollster::block_on(b.frame([480, 400], Some(time))).unwrap();
            let distinct: std::collections::HashSet<[u8; 4]> =
                picture.pixels().map(|p| p.0).collect();
            assert!(
                distinct.len() > 20,
                "{view:?} at {time}: the field is drawn"
            );
            // the lumen's grey: voxels without a value
            let grey = picture
                .pixels()
                .filter(|p| {
                    let [r, g, b, _] = p.0;
                    (100..160).contains(&r) && r.abs_diff(g) < 3 && g.abs_diff(b) < 3
                })
                .count();
            assert!(
                grey < picture.len() / 400,
                "{view:?} at {time}: {grey} pixels of voxels without a value"
            );
            if view == ViewKind::TwoD {
                assert_eq!(b.slice_levels(), [level], "at {time}");
            }
        }
    }
}

#[test]
fn help_prints_the_usage_and_succeeds() {
    for flag in ["--help", "-h", "help"] {
        let out = batch(&[flag], None);
        assert!(out.status.success(), "{flag}: {out:?}");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            text.contains("voxstrata-batch render doc.json -o out.png"),
            "{flag}: {text}"
        );
    }
}

#[test]
fn a_result4_document_renders_headless() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mesh.zarr");
    voxstrata_io::testing::Result4Builder::cubes([4, 4, 4], 10.0, &TIMES)
        .field("glucose", |t, p| p[0] / 40.0 + f64::from(t))
        .write(&path);
    for view in [ViewKind::TwoD, ViewKind::ThreeD] {
        let doc = write_doc(dir.path(), &document(&path, view));
        let out = dir.path().join("mesh.png");
        let run = batch(
            &[
                "render",
                doc.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
                "--size",
                "160x120",
            ],
            None,
        );
        assert!(
            run.status.success(),
            "{view:?}: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let picture = image::open(&out).unwrap().to_rgba8();
        assert_eq!(picture.dimensions(), (160, 120));
        // the mesh over the background: colours of the field across it
        let background = *picture.get_pixel(0, 0);
        let centre = *picture.get_pixel(80, 60);
        assert_ne!(centre, background, "{view:?}: the mesh is drawn");
        let colours: std::collections::HashSet<[u8; 4]> = picture.pixels().map(|p| p.0).collect();
        assert!(colours.len() > 20, "{view:?}: a field of many colours");
    }
    // the same picture twice: a final frame is complete
    let doc = document(&path, ViewKind::ThreeD);
    let gpu = gpu();
    let a = pollster::block_on(voxstrata_batch::render(&gpu, &doc, [96, 64], Some(1.0))).unwrap();
    let b = pollster::block_on(voxstrata_batch::render(&gpu, &doc, [96, 64], Some(1.0))).unwrap();
    assert!(a == b, "repeatable");
}

/// A mesh store whose values cannot be read: reading them panics.
struct Faulty(Arc<dyn voxstrata_data::mesh::MeshSource>);

impl voxstrata_data::mesh::MeshSource for Faulty {
    fn mesh(&self) -> Arc<voxstrata_data::mesh::FemMesh> {
        self.0.mesh()
    }
    fn times(&self) -> Vec<f64> {
        self.0.times()
    }
    fn written(&self) -> u32 {
        self.0.written()
    }
    fn variables(&self) -> Vec<voxstrata_data::mesh::MeshVar> {
        self.0.variables()
    }
    fn values(
        &self,
        _: &str,
        _: u32,
    ) -> voxstrata_data::BoxFuture<'_, Result<Arc<[f64]>, DataError>> {
        panic!("a fault in the reader")
    }
    fn extent(&self, var: &str, time: Option<u32>) -> Option<[f64; 2]> {
        self.0.extent(var, time)
    }
    fn cell_of_value(&self) -> Arc<[u32]> {
        self.0.cell_of_value()
    }
    fn refresh(&self) -> voxstrata_data::BoxFuture<'_, Result<bool, DataError>> {
        self.0.refresh()
    }
}

#[test]
fn a_piece_of_a_mesh_whose_making_panics_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mesh.zarr");
    voxstrata_io::testing::Result4Builder::cubes([4, 4, 4], 10.0, &TIMES)
        .field("glucose", |_, p| p[0])
        .write(&path);
    let store = pollster::block_on(voxstrata_io::result4::Result4Store::open(Arc::new(
        voxstrata_io::zarr3::FsStore::new(&path),
    )))
    .unwrap();
    let source: Arc<dyn voxstrata_data::mesh::MeshSource> = Arc::new(Faulty(Arc::new(store)));
    let doc = document(&path, ViewKind::TwoD);
    let gpu = gpu();
    let mut b = Batch::with_mesh(&gpu, &doc, source, None).unwrap();
    let e = pollster::block_on(b.frame([64, 48], Some(1.0))).unwrap_err();
    assert!(
        e.to_string()
            .contains("A piece of the mesh could not be made: a fault in the reader"),
        "{e}"
    );
}

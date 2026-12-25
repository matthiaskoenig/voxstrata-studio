//! Playback: a step once the next time's bricks have arrived, on a beat that slows to what the
//! store delivers and says so; and the window's frames never wait for a brick.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use egui_kittest::Harness;
use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_render::volume::{BrickKey, VolumeGrid};
use voxstrata_studio::playback::{Playback, SPEEDS, Step};
use voxstrata_studio::{Dataset, StudioApp};

fn playing(count: u32) -> Playback {
    let mut p = Playback::new(count);
    p.toggle(0.0);
    p
}

#[test]
fn the_speeds_are_the_viewers() {
    assert_eq!(SPEEDS, [0.5, 1.0, 2.0, 5.0, 10.0]);
    let p = Playback::new(10);
    assert_eq!(
        (p.speed, p.looping, p.playing, p.time),
        (2.0, true, false, 0)
    );
}

#[test]
fn playback_steps_once_the_next_bricks_have_arrived() {
    let mut p = playing(5);
    // at 2/s a step is due every 0.5 s
    assert_eq!(p.tick(0.3, |_| true), Step::Hold);
    assert_eq!(p.tick(0.5, |_| false), Step::Hold, "time 1 has not arrived");
    assert_eq!(p.time, 0);
    assert_eq!(p.tick(0.52, |t| t == 1), Step::Advance(1));
    assert_eq!(p.time, 1);
    // a step that waited starts the beat again from itself: no burst to catch up
    assert_eq!(p.tick(0.9, |_| true), Step::Hold);
    assert_eq!(p.tick(1.03, |_| true), Step::Advance(2));
}

#[test]
fn a_store_too_slow_for_the_speed_says_so() {
    let mut p = playing(100);
    p.speed = 5.0;
    let mut now = 0.0;
    let mut said = Vec::new();
    // each time arrives 0.5 s after the last step: 2/s against 5/s
    let mut last = 0.0;
    for _ in 0..400 {
        now += 0.01;
        let arrived = now - last >= 0.5;
        match p.tick(now, |_| arrived) {
            Step::Advance(_) => last = now,
            Step::TooSlow => said.push(p.note().expect("a note")),
            Step::Hold => {}
        }
    }
    assert!(
        said.iter()
            .any(|n| n == "The store cannot keep 5/s: waiting for the next time."),
        "{said:?}"
    );
    assert_eq!(
        p.note().as_deref(),
        Some("The store cannot keep 5/s: playing at 2/s.")
    );
    // a store that keeps up says nothing
    let mut q = playing(100);
    let mut now = 0.0;
    for _ in 0..300 {
        now += 0.01;
        assert_ne!(q.tick(now, |_| true), Step::TooSlow);
    }
    assert_eq!(q.note(), None);
}

#[test]
fn with_loop_off_play_at_the_end_shows_the_first_time() {
    let mut p = Playback::new(3);
    p.looping = false;
    p.time = 2;
    p.toggle(0.0);
    assert!(p.playing);
    assert_eq!(p.time, 0, "play at the end starts from the first time");
    assert_eq!(p.tick(0.5, |_| true), Step::Advance(1));
    assert_eq!(p.tick(1.0, |_| true), Step::Advance(2));
    // the end: playback stops there
    assert_eq!(p.tick(1.5, |_| true), Step::Hold);
    assert!(!p.playing);
    assert_eq!(p.time, 2);
    // looping: after the last the first
    let mut p = playing(2);
    p.time = 1;
    assert_eq!(p.tick(0.5, |_| true), Step::Advance(0));
}

#[test]
fn playback_holds_while_the_time_is_dragged() {
    let mut p = playing(10);
    p.hold = true;
    assert_eq!(p.tick(5.0, |_| true), Step::Hold);
    assert_eq!(p.time, 0);
    // let go: the beat starts again from there
    p.hold = false;
    assert_eq!(p.tick(5.1, |_| true), Step::Hold);
    assert_eq!(p.tick(5.62, |_| true), Step::Advance(1));
}

#[test]
fn playback_loads_ahead_what_the_budget_holds() {
    let mut p = Playback::new(20);
    p.time = 18;
    // at 2/s two times ahead, around the end while looping
    assert_eq!(p.ahead(1 << 30, 1 << 20), [19, 0]);
    p.speed = 10.0;
    assert_eq!(p.ahead(1 << 30, 1 << 20).len(), 8, "at most 8");
    assert_eq!(
        p.ahead(3 << 20, 1 << 20).len(),
        3,
        "as many as the budget holds"
    );
    p.looping = false;
    assert_eq!(p.ahead(1 << 30, 1 << 20), [19]);
}

/// A synthetic source whose bricks fail twice each before they are read.
struct Flaky {
    inner: Arc<dyn BrickSource>,
    tries: std::sync::Mutex<std::collections::HashMap<BrickKey, usize>>,
    reads: AtomicUsize,
}

impl BrickSource for Flaky {
    fn grid(&self) -> VolumeGrid {
        self.inner.grid()
    }
    fn times(&self) -> u32 {
        self.inner.times()
    }
    fn value_range(&self) -> [f32; 2] {
        self.inner.value_range()
    }
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let mut tries = self.tries.lock().expect("the tries");
        let n = tries.entry(key).or_default();
        *n += 1;
        if *n <= 2 {
            return Err(DataError::Store {
                what: format!("brick {:?}", key.brick),
                message: "HTTP 503".to_owned(),
            });
        }
        drop(tries);
        // a slow store: no frame may wait for it
        std::thread::sleep(Duration::from_millis(30));
        self.inner.brick(key)
    }
}

#[test]
fn a_failing_brick_is_retried_and_never_blocks_a_frame() {
    let synthetic = Dataset::synthetic(64, 1, 2);
    let flaky = Arc::new(Flaky {
        inner: synthetic.bricks().expect("bricks"),
        tries: Default::default(),
        reads: AtomicUsize::new(0),
    });
    let dataset = Dataset::new(
        "flaky",
        "result/5",
        synthetic.fields,
        "blobs",
        flaky.clone(),
        None,
    );
    let mut h = Harness::builder()
        .with_size([1024.0, 700.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| StudioApp::new(cc, dataset).expect("the window"));
    let start = std::time::Instant::now();
    let mut slowest = Duration::ZERO;
    while start.elapsed() < Duration::from_secs(60) {
        let frame = std::time::Instant::now();
        h.step();
        slowest = slowest.max(frame.elapsed());
        if h.state().settled() && h.state().uploads_total() > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.state().settled(), "{}", h.state().unsettled());
    // every brick was read on its third try: two failures (0.5 s and 1 s apart) then the data
    let tries = flaky.tries.lock().expect("the tries");
    assert!(!tries.is_empty());
    assert!(tries.values().all(|&n| n == 3), "{tries:?}");
    assert_eq!(
        h.state().messages_shown(),
        0,
        "a brick that arrives in the end is not an error"
    );
    // the frames never waited for the store's 30 ms reads (a software rasterizer's frame is
    // slow on its own: the bound is generous, the point is that it does not add up per brick)
    assert!(slowest < Duration::from_secs(2), "{slowest:?}");
}

/// The files of a directory without its path: read by the pure-Rust reader (with its caches),
/// as in the browser.
struct Plain(voxstrata_io::zarr3::FsStore);

impl voxstrata_io::zarr3::Store for Plain {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: voxstrata_io::zarr3::ByteRange,
    ) -> voxstrata_data::BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        self.0.get(key, range)
    }
}

#[test]
fn stepping_through_many_times_keeps_the_tables_bounded() {
    use voxstrata_io::result5::ResultStore;
    use voxstrata_io::testing::Result5Builder;
    use voxstrata_render::{
        Budgets, Camera, Colormap, Layer, LayerKind, RenderScene, Renderer, Scale, View,
        VolumeLayer, VolumeMode,
    };

    let times: Vec<f64> = (0..200).map(f64::from).collect();
    let dir = tempfile::tempdir().expect("a directory");
    Result5Builder::new([40, 40, 40], 5.0, &times)
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32)
        .write(dir.path());
    let store = pollster::block_on(ResultStore::open(Arc::new(Plain(
        voxstrata_io::zarr3::FsStore::new(dir.path()),
    ))))
    .expect("the store");
    let field = pollster::block_on(store.field_zarr3("glucose")).expect("the field");
    let (chunks, indices) = (256 << 10, 16 << 10);
    field.set_chunk_cache(chunks);
    field.set_index_cache(indices);
    let gpu = pollster::block_on(voxstrata_render::Gpu::headless()).expect("a GPU");
    let mut budgets = Budgets::for_caps(&gpu.caps, false);
    budgets.gpu_atlas_bytes = 8 * 64 * 64 * 64 * 2; // 8 slots
    let mut renderer = Renderer::with_budgets(&gpu, budgets);
    let grid = field.grid();
    renderer
        .add_volume(&gpu, 1, grid)
        .expect("a grid the device holds");
    let levels = grid.levels;
    // the window draws the time shown each frame
    let scene = |time| RenderScene {
        volume_bricks: None,
        views: vec![View {
            id: 1,
            camera: Camera::orbit(glam::Vec3::splat(100.0), 600.0, 0.5, 0.3),
            background: [0.0, 0.0, 0.0, 1.0],
            layers: vec![1],
            volume_scale: 1.0,
        }],
        layers: vec![Layer {
            id: 1,
            visible: true,
            kind: LayerKind::Volume(VolumeLayer {
                min_level: 0,
                volume: 1,
                time,
                scale: Scale::Linear { lo: 0.0, hi: 400.0 },
                colormap: Colormap::Viridis,
                density: 0.05,
                opacity: [0.0, 1.0],
                mode: VolumeMode::Composite,
                step: 1.0,
                clip: None,
            }),
        }],
    };
    for time in 0..200u32 {
        pollster::block_on(renderer.capture(&gpu, &scene(time), 1, (32, 32)));
        for level in (0..levels).rev() {
            let [bx, by, bz] = grid.bricks(level);
            for i in 0..bx * by * bz {
                let key = BrickKey {
                    time,
                    level: level as u8,
                    brick: [i % bx, (i / bx) % by, i / (bx * by)],
                };
                let brick =
                    voxstrata_render::volume::Brick::new(field.brick(key).expect("the brick"));
                renderer.upload_brick(&gpu, 1, key, &brick);
            }
        }
        assert!(
            field.cache_bytes() <= chunks * levels as usize + indices * levels as usize,
            "time {time}: {} bytes cached",
            field.cache_bytes()
        );
        assert!(renderer.atlas_used() <= renderer.atlas_slots());
    }
    // the atlas holds the last times only
    let resident = renderer.resident_times(1);
    assert!(resident.len() <= 8, "{resident:?}");
    assert!(resident.iter().all(|(t, _)| *t >= 192), "{resident:?}");
}

#[test]
fn playback_runs_through_times_without_level_0() {
    // the engine writes level 0 at some times only (bile-200um: every 60th): each time plays
    // from the finest level it holds, and nothing is asked of a level a time does not hold
    use voxstrata_io::testing::Result5Builder;
    let times: Vec<f64> = (0..6).map(f64::from).collect();
    let dir = tempfile::tempdir().expect("a directory");
    Result5Builder::new([80, 80, 80], 5.0, &times)
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32)
        .level0_every(2)
        .write(dir.path());
    let dataset = Dataset::open(dir.path(), Some("glucose")).expect("the store");
    let mut h = Harness::builder()
        .with_size([1024.0, 700.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| StudioApp::new(cc, dataset).expect("the window"));
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(60) && !h.state().settled() {
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.state().settled(), "{}", h.state().unsettled());
    h.key_press(egui::Key::Space);
    let mut seen = std::collections::BTreeSet::new();
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(60) && seen.len() < 6 {
        h.step();
        seen.insert(h.state().time());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(seen.len(), 6, "the times played: {seen:?}");
    assert_eq!(h.state().messages_shown(), 0, "no brick failed");
    // a time loaded from the finest level it holds is marked loaded, not coarse
    let (loaded, coarse) = h.state().loaded_times();
    assert!(
        loaded.contains(&1) || loaded.contains(&3),
        "{loaded:?} {coarse:?}"
    );
    assert!(coarse.is_empty(), "{loaded:?} {coarse:?}");
}

//! The probe, the pinned points and their time courses: the stored value under the pointer at
//! the finest level, "no value" in a lumen, "Off the grid" beside it; at most eight points,
//! numbered for good; their courses loaded a few times at once, nearest the time shown first.

mod common;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use glam::Vec3;
use voxstrata_data::DataError;
use voxstrata_data::volume::BrickSource;
use voxstrata_io::testing::Result5Builder;
use voxstrata_render::Hit;
use voxstrata_render::volume::{BRICK, BrickKey, VolumeGrid};
use voxstrata_studio::Dataset;
use voxstrata_studio::courses::{Courses, Lane};
use voxstrata_studio::pins::{PinRefused, Pins};
use voxstrata_studio::probe::{Aim, Probe, ProbeReading, value_text};

/// The value of the test store at (t, x, y, z): every voxel its own; a lumen at the origin.
fn code(t: u32, x: u32, y: u32, z: u32) -> f32 {
    if (x, y, z) == (0, 0, 0) {
        return f32::NAN;
    }
    x as f32 + 100.0 * y as f32 + 10_000.0 * z as f32 + 0.5 * t as f32
}

/// A store of 40 x 24 x 9 voxels of 5 um at four times, opened.
fn store() -> (tempfile::TempDir, Arc<dyn BrickSource>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.zarr");
    Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0, 2.0, 4.0])
        .field("glucose", "mM", |t, z, y, x| code(t, x, y, z))
        .write(&path);
    let dataset = Dataset::open(&path, Some("glucose")).unwrap();
    (dir, dataset.bricks().expect("bricks"))
}

/// The world point at the centre of voxel `v` of `grid`.
fn centre(grid: &VolumeGrid, v: [u32; 3]) -> Vec3 {
    grid.origin + (Vec3::from(v.map(|c| c as f32)) + 0.5) * grid.voxel_size
}

fn hit(position: Vec3) -> Option<Hit> {
    Some(Hit {
        layer: 1,
        position,
        item: 0,
        error: 0.0,
    })
}

/// The probe's reading once its value arrived.
fn settled(
    probe: &mut Probe,
    at: Option<Hit>,
    sources: &[(String, Arc<dyn BrickSource>)],
    time: u32,
) -> ProbeReading {
    let start = Instant::now();
    loop {
        let reading = probe.at(at, Aim::Solid, sources, time);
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
fn the_probe_reads_the_stored_value_and_its_level() {
    let (_dir, source) = store();
    let grid = source.grid();
    let sources = vec![("glucose".to_owned(), source)];
    let mut probe = Probe::new();
    let at = centre(&grid, [3, 5, 2]);
    match settled(&mut probe, hit(at), &sources, 1) {
        ProbeReading::Value {
            per_panel,
            level,
            position_um,
            flow,
        } => {
            assert_eq!(
                per_panel,
                vec![("glucose".to_owned(), Ok(Some(f64::from(code(1, 3, 5, 2)))))]
            );
            assert_eq!(level, Some(0));
            assert_eq!(flow, None, "the store has no perfusion");
            assert_eq!(position_um, at.to_array().map(f64::from));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(ProbeReading::level_text(0, false), "level 0");
    assert_eq!(
        ProbeReading::level_text(0, true),
        "level 0 \u{00b7} resampled"
    );
    // another time empties the value until its own arrives
    let next = probe
        .at(hit(at), Aim::Solid, &sources, 2)
        .expect("a reading");
    if let ProbeReading::Value { per_panel, .. } = next {
        assert!(probe.loading());
        assert_eq!(per_panel, vec![("glucose".to_owned(), Ok(None))]);
    }
}

#[test]
fn at_a_time_without_level_0_the_probe_reads_the_finest_level_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.zarr");
    Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0, 2.0, 4.0])
        .level0_every(2)
        .field("glucose", "mM", |t, z, y, x| code(t, x, y, z))
        .write(&path);
    let source = Dataset::open(&path, Some("glucose"))
        .unwrap()
        .bricks()
        .expect("bricks");
    let grid = source.grid();
    let sources = vec![("glucose".to_owned(), source)];
    let mut probe = Probe::new();
    // level-0 voxel (3, 5, 2) lies in level-1 voxel (1, 2, 1): the mean of (2..4, 4..6, 2..4)
    let at = centre(&grid, [3, 5, 2]);
    match settled(&mut probe, hit(at), &sources, 1) {
        ProbeReading::Value {
            per_panel, level, ..
        } => {
            assert_eq!(level, Some(1));
            assert_eq!(
                per_panel,
                vec![("glucose".to_owned(), Ok(Some(2.5 + 450.0 + 25_000.0 + 0.5)))]
            );
        }
        other => panic!("{other:?}"),
    }
    match settled(&mut probe, hit(at), &sources, 2) {
        ProbeReading::Value {
            per_panel, level, ..
        } => {
            assert_eq!(level, Some(0));
            assert_eq!(
                per_panel,
                vec![("glucose".to_owned(), Ok(Some(f64::from(code(2, 3, 5, 2)))))]
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_read_that_ends_after_the_pointer_left_leaves_the_probe_idle() {
    let (_dir, source) = store();
    let grid = source.grid();
    let sources = vec![("glucose".to_owned(), source)];
    let mut probe = Probe::new();
    probe.at(hit(centre(&grid, [3, 5, 2])), Aim::Solid, &sources, 1);
    assert!(probe.busy());
    // the pointer leaves while the read runs: the probe still takes its end
    probe.leave();
    let start = Instant::now();
    while probe.busy() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the read never ended"
        );
        std::thread::sleep(Duration::from_millis(2));
        probe.leave();
    }
    assert!(!probe.loading());
}

#[test]
fn a_voxel_without_a_value_reads_no_value() {
    let (_dir, source) = store();
    let grid = source.grid();
    let sources = vec![("glucose".to_owned(), source)];
    let mut probe = Probe::new();
    match settled(&mut probe, hit(centre(&grid, [0, 0, 0])), &sources, 0) {
        ProbeReading::Value { per_panel, .. } => {
            assert_eq!(per_panel[0].1, Ok(None));
            assert_eq!(value_text(None, "mM"), "no value");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(value_text(Some(1.5), "mM"), "1.50\u{a0}mM");
}

#[test]
fn off_the_grid_is_said() {
    let (_dir, source) = store();
    let grid = source.grid();
    let sources = vec![("glucose".to_owned(), source)];
    let mut probe = Probe::new();
    // beside the grid on a slice: no point of the plane
    let off = probe.at(None, Aim::Plane, &sources, 0);
    assert_eq!(off, Some(ProbeReading::OffTheGrid));
    assert_eq!(ProbeReading::OffTheGrid.text(), Some("Off the grid"));
    // a point beyond the grid's box
    let (_, hi) = grid.bounds();
    let beyond = probe.at(hit(hi + Vec3::ONE), Aim::Solid, &sources, 0);
    assert_eq!(beyond, Some(ProbeReading::OffTheGrid));
    // the iso mode: only a surface gives a point
    let none = probe.at(None, Aim::Surfaces, &sources, 0);
    assert_eq!(none, Some(ProbeReading::PointAtASurface));
    assert_eq!(
        ProbeReading::PointAtASurface.text(),
        Some("Point at a surface")
    );
    // the 3D view beside the box reads nothing
    assert_eq!(probe.at(None, Aim::Solid, &sources, 0), None);
}

fn grid_box() -> ([f64; 3], [f64; 3]) {
    ([0.0; 3], [200.0, 120.0, 45.0])
}

#[test]
fn the_ninth_click_is_refused() {
    let mut pins = Pins::default();
    pins.set_grid(Some(grid_box()));
    for n in 1..=8u8 {
        assert_eq!(pins.add([f64::from(n), 1.0, 1.0]), Ok(n));
    }
    let ninth = pins.add([50.0, 1.0, 1.0]);
    assert_eq!(ninth, Err(PinRefused::Ninth));
    assert_eq!(
        PinRefused::Ninth.text(),
        "At most 8 points: remove one first."
    );
    pins.remove(3);
    // off the grid, and in the iso mode on no surface
    assert_eq!(pins.add([500.0, 1.0, 1.0]), Err(PinRefused::OffTheGrid));
    assert_eq!(
        PinRefused::OffTheGrid.text(),
        "That click is not on the grid, so no point was pinned: click inside the grid."
    );
    assert_eq!(
        PinRefused::NoSurface.text(),
        "Click a surface to pin a point."
    );
    assert_eq!(
        PinRefused::OffTheMesh.text(),
        "That click is not on the mesh, so no point was pinned: click the mesh's surface."
    );
    // the box's faces are of the grid
    assert_eq!(pins.add([200.0, 120.0, 45.0]), Ok(3));
}

#[test]
fn numbers_stay_when_another_store_opens() {
    let mut pins = Pins::default();
    pins.set_grid(Some(grid_box()));
    for x in [10.0, 20.0, 30.0] {
        pins.add([x, 1.0, 1.0]).unwrap();
    }
    pins.remove(2);
    pins.set_grid(Some(([0.0; 3], [400.0, 400.0, 400.0])));
    let numbers: Vec<u8> = pins.iter().map(|p| p.number).collect();
    assert_eq!(numbers, vec![1, 3]);
    // a new point takes the lowest free number
    assert_eq!(pins.add([40.0, 1.0, 1.0]), Ok(2));
    // a reload numbers them in their order
    pins.renumber();
    let order: Vec<(u8, f64)> = pins.iter().map(|p| (p.number, p.at[0])).collect();
    assert_eq!(order, vec![(1, 10.0), (2, 30.0), (3, 40.0)]);
    // the colours are the viewer's categorical set, by number
    assert_ne!(Pins::colour(1, true), Pins::colour(2, true));
    assert_eq!(Pins::colour(1, true), egui::Color32::from_rgb(51, 140, 237));
    assert_eq!(
        Pins::colour(1, false),
        egui::Color32::from_rgb(37, 125, 224)
    );
}

/// A source of `times` times whose bricks wait for the test to let them through, one by one.
struct Gated {
    grid: VolumeGrid,
    times: u32,
    gate: Arc<(Mutex<u32>, Condvar)>,
    /// The times asked for, in the order the reads began.
    asked: Arc<Mutex<Vec<u32>>>,
}

impl BrickSource for Gated {
    fn grid(&self) -> VolumeGrid {
        self.grid
    }
    fn times(&self) -> u32 {
        self.times
    }
    fn value_range(&self) -> [f32; 2] {
        [0.0, 10.0]
    }
    fn brick(&self, key: BrickKey) -> Result<Vec<f32>, DataError> {
        self.asked.lock().unwrap().push(key.time);
        let (lock, open) = &*self.gate;
        let mut allowed = lock.lock().unwrap();
        while *allowed == 0 {
            allowed = open.wait(allowed).unwrap();
        }
        *allowed -= 1;
        Ok(vec![key.time as f32; (BRICK * BRICK * BRICK) as usize])
    }
}

fn let_through(gate: &(Mutex<u32>, Condvar), n: u32) {
    *gate.0.lock().unwrap() += n;
    gate.1.notify_all();
}

/// Poll `courses` until `done` holds of its lanes.
fn poll_until(
    courses: &mut Courses,
    pins: &Pins,
    sources: &[(String, Arc<dyn BrickSource>)],
    shown: u32,
    done: impl Fn(&[Lane]) -> bool,
) -> Vec<Lane> {
    let start = Instant::now();
    loop {
        let lanes = courses.poll(pins, sources, shown);
        if done(&lanes) {
            return lanes;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{lanes:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_pins_course_loads_progressively_and_names_its_level() {
    let gate = Arc::new((Mutex::new(0), Condvar::new()));
    let asked = Arc::new(Mutex::new(Vec::new()));
    let source: Arc<dyn BrickSource> = Arc::new(Gated {
        grid: VolumeGrid::new([16, 16, 16], 1, 1.0, Vec3::ZERO),
        times: 6,
        gate: gate.clone(),
        asked: asked.clone(),
    });
    let sources = vec![("glucose".to_owned(), source)];
    let mut pins = Pins::default();
    pins.set_grid(Some(([0.0; 3], [16.0; 3])));
    pins.add([4.0, 4.0, 4.0]).unwrap();
    let mut courses = Courses::default();
    let loaded = |lanes: &[Lane]| lanes[0].lines[0].values.iter().flatten().count();
    let shown = 3;
    let lanes = courses.poll(&pins, &sources, shown);
    // a lane per variable with a line per point at once, before any value
    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].lines.len(), 1);
    assert_eq!(lanes[0].lines[0].values.len(), 6);
    // four times at once, those nearest the time shown
    let start = Instant::now();
    while asked.lock().unwrap().len() < 4 {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(2));
    }
    std::thread::sleep(Duration::from_millis(20));
    let mut first: Vec<u32> = asked.lock().unwrap().clone();
    first.sort_unstable();
    assert_eq!(first, vec![1, 2, 3, 4]);
    let_through(&gate, 1);
    poll_until(&mut courses, &pins, &sources, shown, |l| loaded(l) == 1);
    assert_eq!(courses.status().as_deref(), Some("Loading 1 of 6 times"));
    let_through(&gate, 5);
    let lanes = poll_until(&mut courses, &pins, &sources, shown, |l| loaded(l) == 6);
    assert_eq!(
        lanes[0].lines[0].values,
        (0..6).map(|t| Some(f64::from(t))).collect::<Vec<_>>()
    );
    assert_eq!(courses.status(), None);
    assert_eq!(courses.level_text().as_deref(), Some("Values from level 0"));
}

#[test]
fn a_pin_off_the_slice_is_drawn_hollow() {
    let mut harness = Harness::builder()
        .with_size([120.0, 40.0])
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_ui(|ui| {
            voxstrata_ui::install(ui.ctx(), voxstrata_ui::ThemeKind::GraphiteDark);
            let painter = ui.painter();
            painter.rect_filled(ui.max_rect(), 0.0, egui::Color32::from_gray(20));
            voxstrata_studio::pins::marker(
                painter,
                egui::pos2(30.0, 20.0),
                1,
                Pins::colour(1, true),
                false,
            );
            voxstrata_studio::pins::marker(
                painter,
                egui::pos2(80.0, 20.0),
                2,
                Pins::colour(2, true),
                true,
            );
        });
    harness.run();
    common::try_snapshot(&mut harness, "pin_markers").unwrap();
}

/// The number in a hollow pin stands on the view, light on dark: in the light theme it takes the
/// heavier weight that all text over a view takes there.
#[test]
fn the_number_of_a_hollow_pin_is_as_strong_in_both_themes() {
    let ink = |kind: voxstrata_ui::ThemeKind| {
        let mut harness = Harness::builder()
            .with_size([40.0, 40.0])
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_ui(move |ui| {
                voxstrata_ui::install(ui.ctx(), kind);
                let painter = ui.painter();
                painter.rect_filled(ui.max_rect(), 0.0, egui::Color32::from_gray(20));
                let colour = Pins::colour(2, true);
                voxstrata_studio::pins::marker(painter, egui::pos2(20.0, 20.0), 2, colour, true);
            });
        harness.run();
        let picture = harness.render().expect("a picture");
        // (inside the ring)
        let pixels = (16..24).flat_map(|x| (15..25).map(move |y| (x, y)));
        let light = |(x, y)| -> f32 {
            let pixel = picture.get_pixel(x, y).0;
            pixel[..3].iter().map(|c| f32::from(*c)).sum()
        };
        let pixels: Vec<f32> = pixels.map(light).collect();
        let floor = pixels.iter().copied().fold(f32::INFINITY, f32::min);
        pixels.iter().map(|l| l - floor).sum::<f32>()
    };
    let dark = ink(voxstrata_ui::ThemeKind::GraphiteDark);
    let ratio = ink(voxstrata_ui::ThemeKind::GraphiteLight) / dark;
    assert!(
        (0.9..=1.1).contains(&ratio),
        "light against dark: {ratio:.3}"
    );
}

#[test]
fn the_legend_by_keyboard() {
    let mut pins = Pins::default();
    pins.set_grid(Some(grid_box()));
    for x in [10.0, 20.0, 30.0] {
        pins.add([x, 1.0, 1.0]).unwrap();
    }
    let mut harness = Harness::builder()
        .with_size([320.0, 160.0])
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_ui_state(
            |ui, pins: &mut Pins| {
                voxstrata_ui::install(ui.ctx(), voxstrata_ui::ThemeKind::GraphiteDark);
                voxstrata_studio::pins::legend(ui, pins);
            },
            pins,
        );
    harness.run();
    // Tab reaches each entry in turn
    harness.key_press(Key::Tab);
    harness.run();
    assert!(harness.get_by_label("Remove point 1").is_focused());
    harness.key_press(Key::Tab);
    harness.run();
    assert!(harness.get_by_label("Remove point 2").is_focused());
    // Delete removes it, and the focus goes to the next
    harness.key_press(Key::Delete);
    harness.run();
    harness.run();
    let numbers: Vec<u8> = harness.state().iter().map(|p| p.number).collect();
    assert_eq!(numbers, vec![1, 3]);
    assert!(harness.get_by_label("Remove point 3").is_focused());
}

#[test]
fn a_course_over_times_without_level_0_reads_a_level_held_at_every_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("result.zarr");
    Result5Builder::new([40, 24, 9], 5.0, &[0.0, 1.0, 2.0, 4.0])
        .level0_every(2)
        .field("glucose", "mM", |t, z, y, x| code(t, x, y, z))
        .write(&path);
    let source = Dataset::open(&path, Some("glucose"))
        .unwrap()
        .bricks()
        .expect("bricks");
    let grid = source.grid();
    let sources = vec![("glucose".to_owned(), source)];
    let mut pins = Pins::default();
    let (lo, hi) = grid_box();
    pins.set_grid(Some((lo, hi)));
    pins.add(centre(&grid, [3, 5, 2]).to_array().map(f64::from))
        .unwrap();
    let mut courses = Courses::default();
    let lanes = poll_until(&mut courses, &pins, &sources, 0, |l| {
        l[0].lines[0].values.iter().flatten().count() == 4
    });
    // level 1 at every time: one line without gaps, not level 0 at times 0 and 2 alone
    assert_eq!(courses.level_text().as_deref(), Some("Values from level 1"));
    assert_eq!(
        lanes[0].lines[0].values,
        (0..4)
            .map(|t| Some(2.5 + 450.0 + 25_000.0 + 0.5 * f64::from(t)))
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_point_picked_just_past_the_grid_s_face_is_pinned_on_it() {
    // a grid of 16 voxels of 1 um: its box 0 to 16 um
    let grid = VolumeGrid::new([16, 16, 16], 1, 1.0, Vec3::ZERO);
    let mut pins = Pins::default();
    pins.set_grid(Some(([0.0; 3], [16.0; 3])));
    // a pick 0.3 um past the top face, its error 0.5 um: pinned on the face, in a voxel the
    // course reads
    assert_eq!(pins.add_picked([8.0, 8.0, 16.3], 0.5), Ok(1));
    let pin = *pins.iter().next().unwrap();
    assert_eq!(pin.at, [8.0, 8.0, 16.0]);
    assert!(voxstrata_studio::probe::voxel_at(&grid, 0, pin.at).is_some());
    // farther than its error: off the grid
    assert_eq!(
        pins.add_picked([8.0, 8.0, 16.6], 0.5),
        Err(PinRefused::OffTheGrid)
    );
}

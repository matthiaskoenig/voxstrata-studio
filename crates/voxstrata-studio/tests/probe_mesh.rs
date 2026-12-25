//! The probe, the pinned points and their time courses on a mesh: the point located in the cell
//! holding it, a field's value read by the point's barycentric weights and a cell value's flat,
//! in float64; "Off the mesh" beside it; a click pins a point whose course reads the mesh; the
//! points of a link off the mesh or of the other dimension dropped, each said; the perfusion at
//! the point highlighted while the pointer is away; a point the clip cuts away faded.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::settle;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_data::mesh::MeshSource;
use voxstrata_io::result4::Result4Store;
use voxstrata_io::testing::{Result4Builder, Result5Builder};
use voxstrata_io::zarr3::FsStore;
use voxstrata_render::Hit;
use voxstrata_studio::mesh_bricks::{MeshVolume, Resampler};
use voxstrata_studio::probe::{Aim, MeshPoints, MeshProbeVar, Probe, ProbeReading, Readable};
use voxstrata_studio::{Dataset, StudioApp};

/// A field of the vertices whose linear interpolation differs from it inside a cell, offset by
/// a value float32 does not hold.
fn curved(t: u32, p: [f64; 3]) -> f64 {
    p[0] * p[1] + 0.1 + f64::from(t)
}

fn open(path: &Path) -> Arc<Result4Store> {
    Arc::new(pollster::block_on(Result4Store::open(Arc::new(FsStore::new(path)))).unwrap())
}

/// The variable of key `key` of `store`, read here as the window reads it natively.
fn readable(store: &Arc<Result4Store>, key: &str) -> Readable {
    let source: Arc<dyn MeshSource> = store.clone();
    let var = source
        .variables()
        .into_iter()
        .find(|v| v.key() == key)
        .expect("the variable");
    Readable::Mesh(MeshPoints {
        source: source.clone(),
        vars: vec![MeshProbeVar {
            name: var.name.clone(),
            key: var.key(),
            units: var.units.clone(),
        }],
        reader: Resampler::Here(MeshVolume::new(source)),
        flow: None,
    })
}

/// The probe's reading of `what` at `p` at time `time` once its value arrived.
fn probed(probe: &mut Probe, what: &Readable, p: [f64; 3], time: u32) -> ProbeReading {
    let hit = Some(Hit {
        layer: 1,
        position: glam::Vec3::from(p.map(|c| c as f32)),
        item: 0,
        error: 0.0,
    });
    let start = Instant::now();
    loop {
        let reading = probe.at(hit, Aim::Solid, what, time);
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

/// The value of the probe's only variable.
fn value(reading: &ProbeReading) -> Option<f64> {
    match reading {
        ProbeReading::Value { per_panel, .. } => per_panel[0].1.clone().expect("read"),
        other => panic!("a value, not {other:?}"),
    }
}

#[test]
fn the_probe_reads_the_p1_value_by_its_weights() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("squares.zarr");
    // the triangles of square (0, 0): (0,0) (1,0) (1,1) and (0,0) (1,1) (0,1), of 1 um
    Result4Builder::squares([4, 3], 1.0, &[0.0, 60.0])
        .field("curved", curved)
        .write(&path);
    let store = open(&path);
    let what = readable(&store, "fields/curved");
    let mut probe = Probe::new();
    for time in [0, 1] {
        // in the second triangle, by weights 0.375, 0.25 and 0.375 of its corners (a point
        // the pick's float32 holds)
        let p = [0.25, 0.625, 0.0];
        let at = |q: [f64; 3]| curved(time, q);
        let want =
            0.375 * at([0.0, 0.0, 0.0]) + 0.25 * at([1.0, 1.0, 0.0]) + 0.375 * at([0.0, 1.0, 0.0]);
        let read = value(&probed(&mut probe, &what, p, time)).expect("a value");
        // float64, not the field at the point: the P1 value
        assert!(
            (read - want).abs() < 1e-12,
            "at time {time}: read {read}, by the weights {want}"
        );
        assert!(
            (read - curved(time, p)).abs() > 0.05,
            "not the field itself"
        );
        assert_ne!(read, f64::from(want as f32), "float64, not float32");
        // in the first triangle, by weights 0.25, 0.5 and 0.25
        let p = [0.75, 0.25, 0.0];
        let want =
            0.25 * at([0.0, 0.0, 0.0]) + 0.5 * at([1.0, 0.0, 0.0]) + 0.25 * at([1.0, 1.0, 0.0]);
        let read = value(&probed(&mut probe, &what, p, time)).expect("a value");
        assert!(
            (read - want).abs() < 1e-12,
            "at time {time}: read {read}, by the weights {want}"
        );
    }
}

#[test]
fn a_cell_value_reads_flat() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cubes.zarr");
    // one element per cube of 1 um, each holding cells; the value of element c is c / 3 + 0.1
    Result4Builder::cubes([4, 2, 2], 1.0, &[0.0])
        .cell_elements((0..16).collect())
        .cell_value("ATP", |_, c| c as f64 / 3.0 + 0.1)
        .write(&path);
    let store = open(&path);
    let what = readable(&store, "cells/ATP");
    let mut probe = Probe::new();
    // cube (2, 1, 0), element 2 + 4 * 1 = 6: the same value anywhere in it, in float64
    let want = 6.0 / 3.0 + 0.1;
    for p in [[2.1, 1.1, 0.1], [2.9, 1.5, 0.8], [2.5, 1.9, 0.3]] {
        let read = value(&probed(&mut probe, &what, p, 0)).expect("a value");
        assert_eq!(read, want, "at {p:?}");
    }
    // beside the mesh: off it
    assert_eq!(
        probed(&mut probe, &what, [9.0, 1.0, 1.0], 0),
        ProbeReading::OffTheMesh
    );
}

/// A window of `size` on the store at `path`, showing `field`.
fn window(path: &Path, field: &str, size: [f32; 2]) -> Harness<'static, StudioApp> {
    let path = path.to_owned();
    let field = field.to_owned();
    Harness::builder()
        .with_size(size)
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let dataset = Dataset::open(&path, Some(&field)).expect("the store opens");
            StudioApp::new(cc, dataset).expect("the window")
        })
}

/// Step `h` until `done` holds, at most a minute.
fn until(
    h: &mut Harness<'static, StudioApp>,
    what: &str,
    done: impl Fn(&Harness<'static, StudioApp>) -> bool,
) {
    let start = Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{what}: {}",
            h.state().report()
        );
        common::step(h);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A 2D store of 8 x 6 squares of 10 um: the field `curved`.
fn squares(dir: &Path) -> PathBuf {
    let path = dir.join("squares.zarr");
    Result4Builder::squares([8, 6], 10.0, &[0.0, 60.0])
        .field("curved", curved)
        .write(&path);
    path
}

#[test]
fn the_probe_on_a_mesh_reads_it_and_says_off_the_mesh_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = squares(dir.path());
    let mut h = window(&path, "curved", [1280.0, 800.0]);
    settle(&mut h);
    let rect = h.state().panel_chrome(0).expect("the panel").panel;
    // on the mesh: the store's value at the point, no level
    h.hover_at(rect.center());
    until(&mut h, "the probe reads the mesh", |h| {
        h.state().report()["probe"]["values"][0][1].is_number()
    });
    let probe = h.state().report()["probe"].clone();
    let at: Vec<f64> = serde_json::from_value(probe["at"].clone()).unwrap();
    let read = probe["values"][0][1].as_f64().unwrap();
    let want = curved(0, [at[0], at[1], at[2]]);
    // the P1 value of a field of products differs from it by at most a quarter of a cell's
    // area (25 um^2 of a square of 10 um)
    assert!((read - want).abs() <= 25.0, "read {read}, the field {want}");
    assert!(probe["level"].is_null(), "{probe}");
    assert!(h.query_by_label_contains("Off the grid").is_none());
    // beside the mesh, on the panel: off the mesh, not the grid
    h.hover_at(rect.left_top() + egui::vec2(4.0, rect.height() * 0.5));
    until(&mut h, "the probe says off the mesh", |h| {
        h.query_by_label("Off the mesh").is_some()
    });
    assert_eq!(h.state().report()["probe"]["text"], "Off the mesh");
    assert!(h.query_by_label_contains("Off the grid").is_none());
}

/// A 3D store of 8 x 6 x 4 cubes of 10 um at three times: the field `glucose`, linear (its P1
/// value is the field's), and a perfusion: the pressure falling along x, the velocity (3, 4, 0).
fn cubes(dir: &Path) -> PathBuf {
    let path = dir.join("cubes.zarr");
    Result4Builder::cubes([8, 6, 4], 10.0, &[0.0, 60.0, 120.0])
        .field("glucose", |t, p| 1.0 + 0.01 * p[0] + 0.5 * f64::from(t))
        .flow(|p| 1000.0 - 2.0 * p[0], |_| [3.0, 4.0, 0.0])
        .write(&path);
    path
}

#[test]
fn a_click_pins_a_3d_point_and_its_course_appears() {
    let dir = tempfile::tempdir().unwrap();
    let path = cubes(dir.path());
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    h.state_mut().set_all_3d();
    settle(&mut h);
    let rect = h.state().panel_chrome(0).expect("the panel").panel;
    h.hover_at(rect.center());
    until(&mut h, "the probe reads the mesh's surface", |h| {
        h.state().report()["probe"]["values"][0][1].is_number()
    });
    h.get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .click();
    until(&mut h, "a point is pinned", |h| {
        h.query_by_label("Remove point 1").is_some()
    });
    settle(&mut h);
    let report = h.state().report();
    let at: Vec<f64> = serde_json::from_value(report["pins"][0]["at"].clone()).unwrap();
    let course = &report["courses"][0]["lines"][0]["values"];
    let values: Vec<Option<f64>> = serde_json::from_value(course.clone()).unwrap();
    assert_eq!(values.len(), 3, "{course}");
    for (t, v) in values.iter().enumerate() {
        let want = 1.0 + 0.01 * at[0] + 0.5 * t as f64;
        let v = v.unwrap_or_else(|| panic!("a value at time {t}: {course}"));
        assert!((v - want).abs() < 1e-9, "time {t}: {v}, the field {want}");
    }
    assert!(
        h.query_by_label("Values from the mesh").is_some(),
        "the courses say what they read"
    );
}

/// Whether a toast says `text` now.
fn told(h: &Harness<'static, StudioApp>, text: &str) -> bool {
    h.query_all_by(|n| n.value().is_some_and(|v| v == text))
        .next()
        .is_some()
}

/// The points `pins` of a link pinned in `h`: the points pinned once all were located.
fn pinned_from_link(
    h: &mut Harness<'static, StudioApp>,
    pins: &[Vec<f64>],
    n: usize,
) -> serde_json::Value {
    h.state_mut().pin_points(pins);
    until(h, "the link's points located", |h| {
        h.state().report()["pins"].as_array().map(Vec::len) == Some(n)
    });
    // the toasts of the points dropped are up
    h.run_steps(2);
    h.state().report()["pins"].clone()
}

#[test]
fn points_of_the_url_off_the_mesh_are_dropped_with_a_message() {
    let dir = tempfile::tempdir().unwrap();
    // 3D: a point of 2 coordinates and one beside the mesh dropped, the one on it pinned
    let path = cubes(dir.path());
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    settle(&mut h);
    let link = [
        vec![15.0, 25.0],
        vec![35.0, 25.0, 15.0],
        vec![500.0, 25.0, 15.0],
    ];
    let pins = pinned_from_link(&mut h, &link, 1);
    assert_eq!(pins[0]["at"], serde_json::json!([35.0, 25.0, 15.0]));
    assert!(told(
        &h,
        "The link's point 15, 25 was not pinned: it has 2 coordinates, and the store is 3D."
    ));
    assert!(told(
        &h,
        "The link's point 500, 25, 15 was not pinned: it is off the mesh."
    ));
    // 2D: a point of 3 coordinates dropped, one of 2 pinned on the mesh's plane
    let path = squares(dir.path());
    let mut h = window(&path, "curved", [1280.0, 800.0]);
    settle(&mut h);
    let link = [vec![15.0, 25.0, 1.0], vec![15.0, 25.0], vec![15.0, 75.0]];
    let pins = pinned_from_link(&mut h, &link, 1);
    assert_eq!(pins[0]["at"], serde_json::json!([15.0, 25.0, 0.0]));
    assert!(told(
        &h,
        "The link's point 15, 25, 1 was not pinned: it has 3 coordinates, and the store is 2D."
    ));
    assert!(told(
        &h,
        "The link's point 15, 75 was not pinned: it is off the mesh."
    ));
}

/// With the pointer over the legend's entry of point 1 (`entry`: its coordinates), the
/// perfusion the probe reads there.
fn perfusion_at_point_1(h: &mut Harness<'static, StudioApp>, entry: &str) -> serde_json::Value {
    let entry = h.get_by_label(entry).rect();
    h.hover_at(entry.center());
    until(h, "the perfusion at point 1", |h| {
        h.state().report()["probe"]["flow"]["pressure"].is_number()
    });
    assert!(
        h.query_by_label("at point 1").is_some(),
        "the readout says where"
    );
    assert!(h.query_by_label("Perfusion").is_some());
    h.state().report()["probe"].clone()
}

#[test]
fn the_probe_shows_the_perfusion_at_a_pinned_point_when_the_pointer_is_away() {
    let dir = tempfile::tempdir().unwrap();
    // a mesh: the pressure at the point by its weights, the speed of its cell
    let path = cubes(dir.path());
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    settle(&mut h);
    h.state_mut().pin_points(&[vec![35.0, 25.0, 15.0]]);
    settle(&mut h);
    let probe = perfusion_at_point_1(&mut h, "35.0, 25.0, 15.0\u{a0}\u{00b5}m");
    assert_eq!(probe["at_pin"], 1, "{probe}");
    let pressure = probe["flow"]["pressure"].as_f64().unwrap();
    assert!((pressure - (1000.0 - 2.0 * 35.0)).abs() < 1e-9, "{probe}");
    assert_eq!(probe["flow"]["speed"].as_f64(), Some(5.0), "{probe}");
    let velocity: Vec<f64> = serde_json::from_value(probe["flow"]["velocity"].clone()).unwrap();
    let speed = velocity.iter().map(|v| v * v).sum::<f64>().sqrt();
    assert!((speed - 5.0).abs() < 1e-9, "its components: {velocity:?}");
    // a voxel store: the pressure and the velocity's images at the point's voxel
    let path = dir.path().join("voxels.zarr");
    Result5Builder::new([12, 10, 6], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0)
        .field("pressure", "Pa", |_, _, _, x| 1000.0 - 20.0 * x as f32)
        .field("velocity_x", "um/s", |_, _, _, _| 6.0)
        .field("velocity_y", "um/s", |_, _, _, _| 8.0)
        .field("velocity_z", "um/s", |_, _, _, _| 0.0)
        .write(&path);
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    settle(&mut h);
    // in voxel (3, 2, 1) (the grid starts at 10, 20, 30 um)
    h.state_mut().pin_points(&[vec![27.5, 32.5, 37.5]]);
    settle(&mut h);
    let probe = perfusion_at_point_1(&mut h, "27.5, 32.5, 37.5\u{a0}\u{00b5}m");
    assert_eq!(probe["flow"]["pressure"].as_f64(), Some(940.0), "{probe}");
    assert_eq!(probe["flow"]["speed"].as_f64(), Some(10.0), "{probe}");
    assert!(
        h.query_by_label("6.00, 8.00, 0.00\u{a0}\u{00b5}m/s")
            .is_some(),
        "the velocity's components"
    );
    // the pointer on a panel: the probe reads there again
    let rect = h.state().panel_chrome(0).expect("the panel").panel;
    h.hover_at(rect.center());
    until(&mut h, "the probe reads under the pointer", |h| {
        h.state().report()["probe"]["at_pin"].is_null()
            && h.state().report()["probe"]["values"][0][1].is_number()
    });
    assert!(h.query_by_label("at point 1").is_none());
}

#[test]
fn a_pin_in_the_clipped_part_is_faded() {
    let dir = tempfile::tempdir().unwrap();
    let path = cubes(dir.path());
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    h.state_mut().show_variables(&["glucose", "glucose"]);
    h.state_mut().set_all_3d();
    // the 3D views cut by the slice's plane across z at 20 um
    {
        let doc = h.state_mut().document_mut();
        doc.shared.clip = true;
        doc.shared.slice.axis = voxstrata_doc::Axis::Z;
        doc.shared.slice.position_um = [None, None, Some(20.0)];
    }
    settle(&mut h);
    // a point either side of the plane, the kept one on the cut face (deeper it is hidden)
    h.state_mut()
        .pin_points(&[vec![35.0, 25.0, 19.5], vec![45.0, 25.0, 35.0]]);
    settle(&mut h);
    let markers = h.state().panel_chrome(0).expect("the panel").markers;
    assert_eq!(markers.len(), 2, "{markers:?}");
    let faded: Vec<u8> = markers
        .iter()
        .filter(|m| m.faded)
        .map(|m| m.number)
        .collect();
    assert_eq!(faded.len(), 1, "one point is cut away: {markers:?}");
    // the kept one is drawn whole, the other faded, also on the other panel
    let other = h.state().panel_chrome(1).expect("panel 2").markers;
    assert_eq!(
        other
            .iter()
            .filter(|m| m.faded)
            .map(|m| m.number)
            .collect::<Vec<_>>(),
        faded
    );
}

/// Spoil every chunk of the array `array` of the store at `path`: reading it fails.
fn spoil(path: &Path, array: &str) {
    fn chunks(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let p = entry.path();
            if p.is_dir() {
                chunks(&p, out);
            } else if p.file_name().is_some_and(|n| n != "zarr.json") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    chunks(&path.join(array), &mut files);
    assert!(!files.is_empty(), "{array} has chunks");
    for f in files {
        std::fs::write(f, b"spoilt").unwrap();
    }
}

/// The probe's reading under the pointer at the centre of panel 1 once it read: the rows read
/// and the rows that could not be read, each with why.
fn probed_rows(h: &mut Harness<'static, StudioApp>) -> serde_json::Value {
    let rect = h.state().panel_chrome(0).expect("the panel").panel;
    h.hover_at(rect.center());
    until(h, "the probe read", |h| {
        let probe = h.state().report()["probe"].clone();
        probe["values"][0][1].is_number() && !probe["unread"].as_array().is_none_or(Vec::is_empty)
    });
    h.run_steps(2);
    h.state().report()["probe"].clone()
}

#[test]
fn a_read_that_fails_says_why_and_the_other_rows_still_read() {
    let dir = tempfile::tempdir().unwrap();
    // a mesh whose oxygen cannot be read at time 1: the glucose and the perfusion still read
    let path = dir.path().join("cubes.zarr");
    Result4Builder::cubes([8, 6, 4], 10.0, &[0.0, 60.0, 120.0])
        .field("glucose", |t, p| 1.0 + 0.01 * p[0] + 0.5 * f64::from(t))
        .field("oxygen", |t, p| 2.0 + 0.01 * p[1] + f64::from(t))
        .flow(|p| 1000.0 - 2.0 * p[0], |_| [3.0, 4.0, 0.0])
        .write(&path);
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    h.state_mut().show_variables(&["glucose", "oxygen"]);
    settle(&mut h);
    spoil(&path, "fields/oxygen");
    h.state_mut().set_time(1);
    settle(&mut h);
    let probe = probed_rows(&mut h);
    assert!(probe["values"][0][1].is_number(), "{probe}");
    assert!(probe["values"][1][1].is_null(), "{probe}");
    assert!(probe["flow"]["pressure"].is_number(), "{probe}");
    assert_eq!(probe["flow"]["speed"].as_f64(), Some(5.0), "{probe}");
    let unread = probe["unread"].as_array().expect("the rows not read");
    assert_eq!(unread.len(), 1, "{probe}");
    assert_eq!(unread[0][0], "oxygen", "{probe}");
    let why = unread[0][1].as_str().unwrap().to_owned();
    // what happened in Studio's words (not the decoder's), and the one thing to do: moving
    // the pointer reads the damaged data again to no end
    assert_eq!(why, damaged("oxygen"));
    assert!(h.query_by_label("not read").is_some(), "the row says so");
    // the readout says why, and the panel showing oxygen says the same
    assert_eq!(
        h.query_all_by_label(&why).count(),
        2,
        "the readout and the panel say why"
    );
    let notes = h.state().notes();
    assert!(notes.contains(&damaged("oxygen")), "{notes:?}");
    // a voxel store whose pressure cannot be read: the same
    let path = dir.path().join("voxels.zarr");
    Result5Builder::new([12, 10, 6], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32 / 10.0)
        .field("pressure", "Pa", |_, _, _, x| 1000.0 - 20.0 * x as f32)
        .field("velocity_x", "um/s", |_, _, _, _| 6.0)
        .field("velocity_y", "um/s", |_, _, _, _| 8.0)
        .field("velocity_z", "um/s", |_, _, _, _| 0.0)
        .write(&path);
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    settle(&mut h);
    spoil(&path, "fields/pressure");
    let probe = probed_rows(&mut h);
    assert!(probe["values"][0][1].is_number(), "{probe}");
    assert!(probe["flow"]["pressure"].is_null(), "{probe}");
    assert_eq!(probe["flow"]["speed"].as_f64(), Some(10.0), "{probe}");
    let unread = probe["unread"].as_array().expect("the rows not read");
    assert_eq!(unread.len(), 1, "{probe}");
    assert_eq!(unread[0][0], "pressure", "{probe}");
    let why = unread[0][1].as_str().unwrap().to_owned();
    assert_eq!(why, damaged("pressure"));
    assert!(h.query_by_label("not read").is_some(), "the row says so");
    assert!(h.query_by_label(&why).is_some(), "the readout says why");
}

/// What Studio says of the values of `name` whose data is damaged: no decoder's words, and no
/// advice to read them again.
fn damaged(name: &str) -> String {
    format!(
        "The values of {name} could not be read: the store's data is damaged or not in a \
         format Studio reads. Write the store again, or open another."
    )
}

#[test]
fn a_point_clearly_off_the_mesh_reads_off_the_mesh() {
    let dir = tempfile::tempdir().unwrap();
    // cubes of 10 um, the top at z = 40 um
    let path = cubes(dir.path());
    let store = open(&path);
    let what = readable(&store, "fields/glucose");
    let mut probe = Probe::new();
    // on the top face within the float32 error of a pick: read
    let at = |p: [f64; 3]| {
        let mut probe = Probe::new();
        probed(&mut probe, &what, p, 0)
    };
    let on = at([35.0, 25.0, 40.0001]);
    assert!(matches!(on, ProbeReading::Value { .. }), "{on:?}");
    // a fortieth of a cell above it, and a tenth: off the mesh
    for z in [40.25, 41.0] {
        let reading = probed(&mut probe, &what, [35.0, 25.0, z], 0);
        assert_eq!(reading, ProbeReading::OffTheMesh, "at z = {z}");
    }
}

#[test]
fn the_readout_and_the_legend_write_a_point_alike() {
    use voxstrata_doc::format::format_point;
    assert_eq!(
        format_point([50278.94, -49575.0, 9785.36]),
        "50278.9, \u{2212}49575.0, 9785.4\u{a0}\u{00b5}m"
    );
    let dir = tempfile::tempdir().unwrap();
    // cubes of 1 mm: coordinates of thousands of um
    let path = dir.path().join("cubes.zarr");
    Result4Builder::cubes([8, 6, 4], 1000.0, &[0.0, 60.0])
        .field("glucose", |t, p| 1.0 + 1e-5 * p[0] + 0.5 * f64::from(t))
        .write(&path);
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    settle(&mut h);
    h.state_mut().pin_points(&[vec![3500.0, 2500.0, 1500.0]]);
    settle(&mut h);
    assert!(
        h.query_by_label("3500.0, 2500.0, 1500.0\u{a0}\u{00b5}m")
            .is_some(),
        "the legend's point"
    );
    let rect = h.state().panel_chrome(0).expect("the panel").panel;
    h.hover_at(rect.center() + egui::vec2(13.0, 7.0));
    until(&mut h, "the probe reads", |h| {
        h.state().report()["probe"]["values"][0][1].is_number()
    });
    h.run_steps(2);
    let at: Vec<f64> = serde_json::from_value(h.state().report()["probe"]["at"].clone()).unwrap();
    let written = format_point([at[0], at[1], at[2]]);
    assert!(
        h.query_by_label(&written).is_some(),
        "the readout writes the point as the legend does: {written}"
    );
}

#[test]
fn zoomed_far_out_a_point_on_the_surface_reads_and_its_pin_s_course_shows() {
    let dir = tempfile::tempdir().unwrap();
    let path = cubes(dir.path());
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    h.state_mut().set_all_3d();
    settle(&mut h);
    let distance = |h: &Harness<'static, StudioApp>| {
        h.state().report()["cameras"][0]["distance"]
            .as_f64()
            .unwrap()
    };
    let home = distance(&h);
    // the wheel zooms out to 50 times the home distance: the mesh a speck at the centre
    let canvas = h
        .get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .rect();
    let centre = egui::pos2(canvas.center().x as f32, canvas.center().y as f32);
    h.hover_at(centre);
    while distance(&h) < 50.0 * home {
        let step = (50.0 * home / distance(&h)).ln().min(0.5) as f32 / 0.002;
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -step - 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    settle(&mut h);
    let far = distance(&h) / home;
    assert!((50.0..55.0).contains(&far), "{far} times the home distance");
    // the surface around the centre reads a value wherever the pointer finds it, never "Off
    // the mesh" (the pick's error grows with the distance; the mesh is some 9 px across)
    let mut read = 0;
    for dy in -4..=4 {
        for dx in -4..=4 {
            // off the panel first: a reading is of the pixel hovered last
            h.event(egui::Event::PointerGone);
            settle(&mut h);
            h.hover_at(centre + egui::vec2(dx as f32, dy as f32));
            settle(&mut h);
            let probe = h.state().report()["probe"].clone();
            // (beside the speck the pointer finds nothing, and the probe says nothing)
            if !probe.is_null() {
                assert!(
                    probe["values"][0][1].is_number(),
                    "{dx}, {dy} px from the centre: {probe}"
                );
                read += 1;
            }
        }
    }
    assert!(read >= 9, "{read} pixels read");
    h.hover_at(centre);
    h.run_steps(2);
    // a click there pins the point, and its course shows
    h.get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .click();
    until(&mut h, "a point is pinned", |h| {
        h.query_by_label("Remove point 1").is_some()
    });
    until(&mut h, "the pin's course", |h| {
        h.state().report()["courses"][0]["lines"][0]["values"]
            .as_array()
            .is_some_and(|v| !v.is_empty() && v.iter().all(serde_json::Value::is_number))
    });
}

#[test]
fn a_pinned_point_off_the_mesh_says_why_it_has_no_course() {
    use voxstrata_studio::courses::Courses;
    use voxstrata_studio::pins::Pins;
    let dir = tempfile::tempdir().unwrap();
    // cubes of 10 um, the top at z = 40 um: a point pinned on another store's mesh lies above
    let store = open(&cubes(dir.path()));
    let what = readable(&store, "fields/glucose");
    let mut pins = Pins::default();
    pins.add([15.0, 15.0, 15.0]).unwrap();
    pins.add([15.0, 15.0, 45.0]).unwrap();
    let mut courses = Courses::default();
    let start = Instant::now();
    let lanes = loop {
        let lanes = courses.poll(&pins, what.clone(), 0);
        if courses.status().is_none() && !lanes[0].lines[0].values.is_empty() {
            break lanes;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the courses read"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(lanes[0].lines[0].values.iter().all(Option::is_some));
    assert!(lanes[0].lines[1].values.iter().all(Option::is_none));
    // not a silent empty course: what happened, and what to do
    assert_eq!(courses.lost(), [2]);
    assert_eq!(
        courses.lost_text().as_deref(),
        Some(
            "Point 2 lies off the mesh, which has no values there: remove it and pin a point on \
             the mesh."
        )
    );
}

#[test]
fn pinned_points_off_the_mesh_are_said_in_the_plural() {
    use voxstrata_studio::courses::Courses;
    use voxstrata_studio::pins::Pins;
    let dir = tempfile::tempdir().unwrap();
    let store = open(&cubes(dir.path()));
    let what = readable(&store, "fields/glucose");
    let mut pins = Pins::default();
    pins.add([15.0, 15.0, 15.0]).unwrap();
    for z in [45.0, 50.0, 55.0] {
        pins.add([15.0, 15.0, z]).unwrap();
    }
    let mut courses = Courses::default();
    let start = Instant::now();
    while courses.lost().len() < 3 {
        courses.poll(&pins, what.clone(), 0);
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the courses read"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        courses.lost_text().as_deref(),
        Some(
            "Points 2, 3 and 4 lie off the mesh, which has no values there: remove them and pin \
             points on the mesh."
        )
    );
}

#[test]
fn points_picked_on_a_3d_mesh_s_surface_pin_again_from_a_link() {
    let dir = tempfile::tempdir().unwrap();
    // cubes of 10 um turned about two axes and moved far out: their faces at no axis, at
    // coordinates of thousands of um, where a tenth of a um is a coarse step
    let path = dir.path().join("turned.zarr");
    let turned = |p: [f64; 3]| {
        let (a, b) = (0.37f64, 0.61f64);
        let (x, y, z) = (
            p[0],
            p[1] * a.cos() - p[2] * a.sin(),
            p[1] * a.sin() + p[2] * a.cos(),
        );
        let (x, z) = (x * b.cos() + z * b.sin(), -x * b.sin() + z * b.cos());
        [x + 5123.4567, y - 3210.9876, z + 777.7777]
    };
    Result4Builder::cubes([8, 6, 4], 10.0, &[0.0, 60.0])
        .moved(turned)
        .field("glucose", |t, p| 1.0 + 0.001 * p[0] + f64::from(t))
        .write(&path);
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    h.state_mut().set_all_3d();
    settle(&mut h);
    // points on each of its six faces (of the box 80 x 60 x 40 um before it was turned), as a
    // pick finds them: in float32
    let on_faces = [
        [0.0, 23.7, 11.3],
        [80.0, 41.1, 29.9],
        [17.3, 0.0, 33.3],
        [61.9, 60.0, 7.7],
        [44.4, 13.1, 0.0],
        [29.3, 51.7, 40.0],
        [71.1, 0.0, 19.1],
        [3.3, 60.0, 31.1],
    ];
    let picked: Vec<Vec<f64>> = on_faces
        .iter()
        .map(|&p| turned(p).map(|c| f64::from(c as f32)).to_vec())
        .collect();
    // written to a link and read back: each pins again
    let mut doc = h.state().document().clone();
    doc.shared.pins = picked.clone();
    let (back, notes) = voxstrata_doc::Document::from_query(&doc.to_query());
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(back.shared.pins.len(), picked.len());
    h.state_mut().pin_points(&back.shared.pins);
    let told = |h: &Harness<'static, StudioApp>| -> Vec<String> {
        h.query_all_by(|n| n.value().is_some_and(|v| v.contains("not pinned")))
            .filter_map(|n| n.value())
            .collect()
    };
    until(&mut h, "the link's points are located", |h| {
        h.state().report()["pins"].as_array().map(Vec::len) == Some(picked.len())
            || !told(h).is_empty()
    });
    assert_eq!(told(&h), Vec::<String>::new());
    assert_eq!(
        h.state().report()["pins"].as_array().map(Vec::len),
        Some(picked.len())
    );
    // and each reads its course
    until(&mut h, "the points' courses", |h| {
        h.state().report()["courses"][0]["lines"]
            .as_array()
            .is_some_and(|lines| {
                lines.len() == picked.len()
                    && lines.iter().all(|l| {
                        l["values"].as_array().is_some_and(|v| {
                            !v.is_empty() && v.iter().all(serde_json::Value::is_number)
                        })
                    })
            })
    });
}

/// The lobules' store (3D, 88618 vertices), where it is held.
const LOBULES: &str = "/datam2/workspaces/voxstrata-examples/lobules7-h150-308f3c9/result.zarr";

/// Click the panel's canvas at `at`.
fn click_at(h: &mut Harness<'static, StudioApp>, at: egui::Pos2) {
    h.hover_at(at);
    h.run_steps(2);
    h.drag_at(at);
    h.step();
    h.drop_at(at);
    h.step();
}

/// Where world point `p` (um) lies on the first panel of `h`.
fn on_panel(h: &Harness<'static, StudioApp>, p: [f32; 3]) -> egui::Pos2 {
    let rect = h.state().panel_chrome(0).expect("the panel").panel;
    let camera = h.state().camera(0);
    let clip = camera.view_proj(rect.width() / rect.height()) * glam::Vec3::from(p).extend(1.0);
    let ndc = clip.truncate() / clip.w;
    egui::pos2(
        rect.min.x + (ndc.x + 1.0) * 0.5 * rect.width(),
        rect.min.y + (1.0 - ndc.y) * 0.5 * rect.height(),
    )
}

/// The toasts of points not pinned.
fn not_pinned(h: &Harness<'static, StudioApp>) -> Vec<String> {
    h.query_all_by(|n| {
        n.value()
            .is_some_and(|v| v.contains("not pinned") || v.contains("no point was pinned"))
    })
    .filter_map(|n| n.value())
    .collect()
}

#[test]
fn points_clicked_on_a_real_mesh_s_surface_pin_again_when_their_link_is_opened() {
    let path = Path::new(LOBULES);
    if !path.exists() {
        eprintln!("skipped: no store at {LOBULES}");
        return;
    }
    let mut h = window(path, "tracer", [1280.0, 800.0]);
    h.state_mut().set_all_3d();
    // no cut: the clicks land on the mesh's own surface, not inside it on the cut
    h.state_mut().document_mut().shared.clip = false;
    settle(&mut h);
    let camera = |h: &Harness<'static, StudioApp>, what: &str| {
        h.state().report()["cameras"][0][what].as_f64().unwrap()
    };
    let canvas = h
        .get_by_role_and_label(Role::Canvas, "Panel 1: tracer")
        .rect();
    let centre = canvas.center();
    // turned to look at the lobules from the side: at their walls, which lie along no axis
    // (a point a little off a face of the mesh's box is put on it, one off a wall is not)
    let (home, pitch) = (camera(&h, "distance"), camera(&h, "pitch"));
    h.drag_at(centre);
    h.step();
    h.hover_at(centre + egui::vec2(0.0, 4.0));
    h.step();
    let down: f32 = if camera(&h, "pitch") < pitch {
        1.0
    } else {
        -1.0
    };
    let mut by = 4.0 * down;
    while camera(&h, "pitch").abs() > 2.0 {
        assert!(by.abs() < 400.0, "the view does not turn level");
        by += down;
        h.hover_at(centre + egui::vec2(0.0, by));
        h.step();
    }
    // held still before it is let go: the view does not go on turning
    h.run_steps(4);
    h.drop_at(centre + egui::vec2(0.0, by));
    settle(&mut h);
    // and zoomed out to three times the home distance: the lobules still a hundred px wide,
    // the camera some 9 mm from them, where the depth a pick reads is a tenth of a um coarse
    h.hover_at(centre);
    while camera(&h, "distance") < 3.0 * home {
        let step = (3.0 * home / camera(&h, "distance")).ln().min(0.5) as f32 / 0.002;
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -step - 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    settle(&mut h);
    let distance = camera(&h, "distance");
    assert!(
        (8000.0..10000.0).contains(&distance),
        "the camera is {distance} um away"
    );
    let pins = |h: &Harness<'static, StudioApp>| -> Vec<Vec<f64>> {
        serde_json::from_value(
            h.state().report()["pins"]
                .as_array()
                .map(|pins| pins.iter().map(|p| p["at"].clone()).collect())
                .unwrap_or_default(),
        )
        .unwrap()
    };
    // eight clicks along the walls
    for (i, dx) in [-35.0, -25.0, -15.0, -5.0, 5.0, 15.0, 25.0, 35.0]
        .into_iter()
        .enumerate()
    {
        click_at(&mut h, centre + egui::vec2(dx, 0.0));
        until(&mut h, "the click pins a point", |h| {
            pins(h).len() == i + 1 || !not_pinned(h).is_empty()
        });
        assert_eq!(not_pinned(&h), Vec::<String>::new(), "click {i}");
    }
    let clicked = pins(&h);
    // their link, opened in a window of its own
    let mut doc = h.state().document().clone();
    doc.shared.pins = clicked.clone();
    let (back, notes) = voxstrata_doc::Document::from_query(&doc.to_query());
    assert!(notes.is_empty(), "{notes:?}");
    drop(h);
    let mut h = window(path, "tracer", [1280.0, 800.0]);
    settle(&mut h);
    h.state_mut().pin_points(&back.shared.pins);
    until(&mut h, "the link's points are located", |h| {
        pins(h).len() == clicked.len() || !not_pinned(h).is_empty()
    });
    h.run_steps(2);
    assert_eq!(
        not_pinned(&h),
        Vec::<String>::new(),
        "points clicked with the camera {distance:.0} um away"
    );
    assert_eq!(pins(&h).len(), clicked.len());
    // each where it was clicked, to the link's rounding
    for (linked, clicked) in pins(&h).iter().zip(&clicked) {
        let off = (0..3)
            .map(|a| (linked[a] - clicked[a]).powi(2))
            .sum::<f64>()
            .sqrt();
        assert!(off <= voxstrata_doc::LINK_POINT_REACH, "{off} um off");
    }
    // and each reads its course
    until(&mut h, "the points' courses", |h| {
        h.state().report()["courses"][0]["lines"]
            .as_array()
            .is_some_and(|lines| {
                lines.len() == clicked.len()
                    && lines.iter().all(|l| {
                        l["values"].as_array().is_some_and(|v| {
                            !v.is_empty() && v.iter().all(serde_json::Value::is_number)
                        })
                    })
            })
    });
}

/// Spoil the chunks of `array` of the store at `path` ([`spoil`]); what they held, to
/// [`mend`] them with.
fn spoilt(path: &Path, array: &str) -> tempfile::TempDir {
    let kept = tempfile::tempdir().unwrap();
    copy_dir(&path.join(array), kept.path());
    spoil(path, array);
    kept
}

/// Write the chunks of `array` of the store at `path` again as they were `kept`.
fn mend(path: &Path, array: &str, kept: &tempfile::TempDir) {
    copy_dir(kept.path(), &path.join(array));
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let (p, q) = (entry.path(), to.join(entry.file_name()));
        if p.is_dir() {
            copy_dir(&p, &q);
        } else {
            std::fs::copy(&p, &q).unwrap();
        }
    }
}

#[test]
fn the_probe_reads_a_value_that_failed_again_once_it_is_asked_to() {
    let dir = tempfile::tempdir().unwrap();
    let path = cubes(dir.path());
    let kept = spoilt(&path, "fields/glucose");
    let store = open(&path);
    let what = readable(&store, "fields/glucose");
    let mut probe = Probe::new();
    let p = [15.0, 25.0, 15.0];
    let read = |probe: &mut Probe| match probed(probe, &what, p, 1) {
        ProbeReading::Value { per_panel, .. } => per_panel[0].1.clone(),
        other => panic!("a value, not {other:?}"),
    };
    // the value cannot be read
    let failed = read(&mut probe);
    assert!(failed.is_err(), "{failed:?}");
    // the store is whole again: the probe does not read the point again by itself
    mend(&path, "fields/glucose", &kept);
    for _ in 0..50 {
        assert_eq!(read(&mut probe), failed);
        std::thread::sleep(Duration::from_millis(2));
    }
    // asked to read what failed again, it does
    probe.retry();
    let start = Instant::now();
    let value = loop {
        if let Ok(value) = read(&mut probe) {
            break value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the value was not read again"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    let want = 1.0 + 0.01 * 15.0 + 0.5;
    assert!((value.expect("a value") - want).abs() < 1e-9, "{value:?}");
    // a value that was read is not read again
    probe.retry();
    assert_eq!(read(&mut probe), Ok(value));
    assert!(!probe.loading() && !probe.busy());
}

#[test]
fn the_courses_read_on_after_a_failure_once_they_are_asked_to() {
    use voxstrata_studio::courses::Courses;
    use voxstrata_studio::pins::Pins;
    let dir = tempfile::tempdir().unwrap();
    let path = cubes(dir.path());
    let kept = spoilt(&path, "fields/glucose");
    let store = open(&path);
    let what = readable(&store, "fields/glucose");
    let mut pins = Pins::default();
    pins.add([15.0, 25.0, 15.0]).unwrap();
    let mut courses = Courses::default();
    let poll_until = |courses: &mut Courses, what_for: &str, done: &dyn Fn(&Courses) -> bool| {
        let start = Instant::now();
        loop {
            let lanes = courses.poll(&pins, what.clone(), 0);
            if done(courses) && !courses.busy() {
                return lanes;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "{what_for}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    // the course cannot be read: the courses stop, and say why
    let lanes = poll_until(&mut courses, "the courses fail", &|c| c.failure().is_some());
    assert!(lanes[0].lines[0].values.iter().all(Option::is_none));
    let why = courses.failure().unwrap().to_owned();
    // the store is whole again: they do not read on by themselves
    mend(&path, "fields/glucose", &kept);
    for _ in 0..50 {
        let lanes = courses.poll(&pins, what.clone(), 0);
        assert_eq!(courses.failure(), Some(why.as_str()));
        assert!(lanes[0].lines[0].values.iter().all(Option::is_none));
        std::thread::sleep(Duration::from_millis(2));
    }
    // asked to read what failed again, they read the course
    courses.retry();
    assert_eq!(courses.failure(), None);
    let lanes = poll_until(&mut courses, "the course is read", &|c| {
        c.status().is_none() && c.failure().is_none()
    });
    let values = &lanes[0].lines[0].values;
    assert_eq!(values.len(), 3);
    for (t, v) in values.iter().enumerate() {
        let want = 1.0 + 0.01 * 15.0 + 0.5 * t as f64;
        assert!((v.expect("a value") - want).abs() < 1e-9, "time {t}: {v:?}");
    }
}

#[test]
fn clicks_on_the_top_face_of_a_real_mesh_at_the_home_view_each_pin_a_point() {
    let path = Path::new(LOBULES);
    if !path.exists() {
        eprintln!("skipped: no store at {LOBULES}");
        return;
    }
    let mut h = window(path, "tracer", [1280.0, 800.0]);
    h.state_mut().set_all_3d();
    // no cut: the top face of the lobules is a face of the mesh's box, whose vertices lie a
    // float64's rounding above and below the box the window draws (in float32)
    h.state_mut().document_mut().shared.clip = false;
    settle(&mut h);
    let pins = |h: &Harness<'static, StudioApp>| -> Vec<Vec<f64>> {
        serde_json::from_value(
            h.state().report()["pins"]
                .as_array()
                .map(|pins| pins.iter().map(|p| p["at"].clone()).collect())
                .unwrap_or_default(),
        )
        .unwrap()
    };
    // clicks on points of the top face between its vessels, wherever the panel shows them (it
    // is shorter beside the store's totals): each pins its point, which is then unpinned for
    // the next
    let around: [[f32; 2]; 16] = [
        [74.1, -128.2],
        [-105.7, 124.1],
        [485.2, 10.6],
        [318.1, 391.2],
        [121.0, 557.1],
        [516.7, 284.6],
        [-245.9, 347.6],
        [290.5, -24.1],
        [-34.2, -99.5],
        [64.7, 357.6],
        [534.4, 174.0],
        [239.3, 243.0],
        [-301.1, 176.2],
        [443.9, -156.8],
        [360.3, 507.4],
        [432.6, 320.9],
    ];
    let mut refused = Vec::new();
    for by in around {
        let at = on_panel(&h, [by[0], by[1], 150.0]);
        click_at(&mut h, at);
        until(&mut h, "the click pins a point or says why not", |h| {
            pins(h).len() == 1 || !not_pinned(h).is_empty()
        });
        match pins(&h).pop() {
            Some(at) => {
                // on the face, or just off it within the depth's precision at this distance:
                // the worst of these picks is 0.021 um on llvmpipe and 0.012 um on the Intel
                // UHD 770, so 0.05 um holds with room to spare and still tells the top face
                // from any wall or vessel (micrometres away)
                assert!((at[2] - 150.0).abs() < 0.05, "on the top face: {at:?}");
                h.get_by_label("Remove point 1").click();
                until(&mut h, "the point is unpinned", |h| pins(h).is_empty());
            }
            None => {
                refused.push((by, not_pinned(&h)));
                // until the toast is gone
                until(&mut h, "the toast goes", |h| not_pinned(h).is_empty());
            }
        }
    }
    assert!(refused.is_empty(), "clicks refused: {refused:?}");
}

#[test]
fn a_click_beside_the_mesh_pins_nothing_and_says_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let path = cubes(dir.path());
    let mut h = window(&path, "glucose", [1280.0, 800.0]);
    h.state_mut().set_all_3d();
    settle(&mut h);
    // a corner of the panel: the view fits the mesh around its centre, nothing is drawn there
    let canvas = h
        .get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .rect();
    click_at(&mut h, canvas.left_bottom() + egui::vec2(12.0, -70.0));
    let said = |h: &Harness<'static, StudioApp>| -> Vec<String> {
        h.query_all_by(|n| n.value().is_some_and(|v| v.contains("pinned")))
            .filter_map(|n| n.value())
            .collect()
    };
    until(&mut h, "the click is answered", |h| !said(h).is_empty());
    assert!(
        told(
            &h,
            "That click is not on the mesh, so no point was pinned: click the mesh's surface."
        ),
        "{:?}",
        said(&h)
    );
    assert_eq!(h.state().report()["pins"].as_array().map(Vec::len), Some(0));
}

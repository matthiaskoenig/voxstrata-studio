//! The Frame time pane: its axis has room above the longest frame shown, a frame past its ceiling
//! is drawn capped at the top, and its header never runs past the pane.

mod common;

use common::settle;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_io::testing::Result5Builder;
use voxstrata_studio::frame_times::{
    CEILING_MS, Drawn, LABEL_ROOM, MARKER_RADIUS, MOST_LABELS, axis_step, axis_top, show,
};
use voxstrata_studio::{Dataset, StudioApp};

#[test]
fn the_axis_has_room_above_the_longest_frame() {
    assert_eq!(axis_top(&[]), 20.0);
    assert_eq!(axis_top(&[16.0, 12.0]), 20.0);
    // a round number above, with room: the sample is not drawn at the edge
    assert_eq!(axis_top(&[19.5]), 30.0);
    assert_eq!(axis_top(&[12.0, 250.0]), 300.0);
    assert_eq!(axis_top(&[480.0]), 1000.0);
    // past the ceiling: the ceiling (the frame is drawn capped)
    assert_eq!(axis_top(&[5000.0]), CEILING_MS);
}

#[test]
fn the_axis_labels_a_few_round_steps() {
    // a tall pane: steps of 5 ms, not of 1
    assert_eq!(axis_step(20.0, 600.0), 5.0);
    // a short one: fewer labels, apart by their room
    assert_eq!(axis_step(20.0, 100.0), 10.0);
    assert_eq!(axis_step(300.0, 600.0), 100.0);
    assert_eq!(axis_step(1000.0, 600.0), 500.0);
    for top in [20.0, 30.0, 50.0, 100.0, 200.0, 300.0, 500.0, 1000.0] {
        for height in [60.0, 120.0, 240.0, 600.0, 1400.0] {
            let step = axis_step(top, height);
            let power = 10f64.powf(step.log10().floor());
            assert!(
                [1.0, 2.0, 5.0]
                    .iter()
                    .any(|m| (step / power - m).abs() < 1e-9),
                "{step} ms is not round"
            );
            assert!(
                ((top / step).floor() as usize) < MOST_LABELS,
                "{top} by {step}"
            );
            assert!(
                step * height / top >= LABEL_ROOM,
                "{top} by {step} in {height} pt"
            );
        }
    }
}

#[test]
fn the_plot_labels_its_axis_in_round_steps_at_any_height() {
    // frames of about 60 fps: an axis to 30 ms
    let samples: Vec<f32> = (0..300).map(|i| 16.7 + (i % 11) as f32 * 0.3).collect();
    for height in [160.0, 320.0, 720.0, 1200.0] {
        let samples = samples.clone();
        let mut h = Harness::builder()
            .with_size([260.0, height])
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_ui_state(
                move |ui, drawn: &mut Drawn| *drawn = show(ui, &samples, 300),
                Drawn::default(),
            );
        h.run();
        let labels = h.state().labels.clone();
        assert_eq!(h.state().top, 30.0 * 1.06, "{height} pt");
        assert!(
            labels.len() >= 2 && labels.len() <= MOST_LABELS,
            "{labels:?} at {height} pt"
        );
        assert_eq!(labels[0], 0.0, "{labels:?}");
        // apart by room to read them, in round steps
        let step = labels[1] - labels[0];
        assert!(
            step >= 5.0,
            "labels every {step} ms at {height} pt: {labels:?}"
        );
    }
    // the window's pane, as drawn
    let mut h = Harness::builder()
        .with_size([1280.0, 1440.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| StudioApp::new(cc, Dataset::synthetic(32, 1, 2)).expect("the window"));
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.state_mut().note_frame_time(16.7);
    h.step();
    let labels = h.state().frame_times_labels();
    assert!(
        labels.len() >= 2 && labels.len() <= MOST_LABELS,
        "{labels:?}"
    );
}

#[test]
fn the_header_never_runs_past_the_pane() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.zarr");
    Result5Builder::new([16, 16, 4], 5.0, &[0.0, 1.0])
        .field("glucose", "mM", |t, z, y, x| (t + x + y + z) as f32)
        .write(&path);
    for width in [1280.0, 760.0, 700.0, 640.0] {
        let p = path.clone();
        let mut h = Harness::builder()
            .with_size([width, 800.0])
            .with_max_steps(64)
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_eframe(move |cc| {
                StudioApp::new(cc, Dataset::open(&p, Some("glucose")).expect("the store"))
                    .expect("the window")
            });
        settle(&mut h);
        // a window too narrow for the panes side by side shows them as tabs: the frame
        // times' asked for
        if h.state().frame_times_rect().is_none() {
            h.get_by_label("Performance").click();
            settle(&mut h);
        }
        h.state_mut().clear_frame_times();
        // a slow frame: the header shows its time
        h.state_mut().note_frame_time(1250.0);
        h.step();
        // where there is room, the header shows it
        if width >= 1280.0 {
            assert!(
                h.query_all_by_label_contains(" ms").next().is_some(),
                "a frame's time at {width} pt"
            );
        }
        let Some(pane) = h.state().frame_times_rect() else {
            panic!("no Frame time pane at {width} pt");
        };
        let title = h.get_by_label("Frame time");
        let mut parts = vec![("the title", title.rect())];
        for node in h.query_all_by_label_contains(" ms") {
            parts.push(("the time", node.rect()));
        }
        if let Some(node) = h.query_by_label("60 fps") {
            parts.push(("the legend", node.rect()));
        }
        for (what, r) in parts {
            assert!(
                r.right() <= pane.right() + 0.5 && r.left() >= pane.left() - 0.5,
                "{what} at {width} pt: {r:?} past the pane {pane:?}"
            );
        }
    }
}

#[test]
fn the_plot_draws_its_axis_above_the_frames_shown() {
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| StudioApp::new(cc, Dataset::synthetic(32, 1, 2)).expect("the window"));
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.step();
    let top = |h: &Harness<'static, StudioApp>| h.state().frame_times_top().expect("a plot");
    assert!(top(&h) >= 20.0 && top(&h) < 25.0, "{}", top(&h));
    // a slow frame after the plot was drawn: the axis grows above it
    h.state_mut().note_frame_time(250.0);
    h.step();
    assert!(top(&h) >= 300.0, "the axis tops at {}", top(&h));
    // past the ceiling: the ceiling, the frame capped
    h.state_mut().note_frame_time(5000.0);
    h.step();
    assert!(
        top(&h) >= CEILING_MS && top(&h) < 1.1 * CEILING_MS,
        "{}",
        top(&h)
    );
}

#[test]
fn the_axis_0_has_its_line_and_its_label_inside_the_plot() {
    // the 0 of the axis is drawn above the plot's bottom edge, by half its label's height and
    // a little: its grid line shows and its label is whole, at any height of the pane
    for height in [120.0, 200.0, 420.0] {
        let mut h = Harness::builder()
            .with_size([260.0, height])
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_ui_state(
                move |ui, drawn: &mut Drawn| *drawn = show(ui, &[16.7, 12.0, 0.0], 300),
                Drawn::default(),
            );
        h.run();
        let drawn = h.state();
        let under = drawn.frame.bottom() - drawn.zero;
        assert!(
            (7.0..=9.0).contains(&under),
            "at {height}: the axis' 0 at {} in the plot {:?}, {under} above its bottom",
            drawn.zero,
            drawn.frame
        );
        assert_eq!(drawn.labels.first(), Some(&0.0));
    }
}

#[test]
fn the_first_frame_is_drawn_whole_inside_the_plot() {
    // the first frame alone (its marker of the last frame), and one capped past the ceiling (its
    // marker pointing up)
    for samples in [vec![16.7f32], vec![5000.0, 12.0]] {
        let shown = samples.clone();
        let mut h = Harness::builder()
            .with_size([260.0, 200.0])
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_ui_state(
                move |ui, drawn: &mut Drawn| *drawn = show(ui, &shown, 300),
                Drawn::default(),
            );
        h.run();
        let drawn = h.state();
        let first = drawn.first.expect("the first frame drawn");
        let frame = drawn.frame;
        assert!(
            first.x - MARKER_RADIUS >= frame.left() - 1e-3
                && first.x + MARKER_RADIUS <= frame.right() + 1e-3,
            "{samples:?}: the first marker at {first:?} (radius {MARKER_RADIUS}) past the plot \
             {frame:?}"
        );
        assert!(
            first.y - MARKER_RADIUS >= frame.top() - 1e-3,
            "{samples:?}: the first marker at {first:?} past the top of {frame:?}"
        );
    }
}

#[test]
fn a_low_window_shows_the_plot_with_its_axis_in_a_tab() {
    // a phone's element, 480 pt high: the views and the dock's panes are tabs, the plot has
    // the height of the window's middle for its axis
    for size in [[344.0, 480.0], [300.0, 480.0], [640.0, 400.0]] {
        let mut h = Harness::builder()
            .with_size(size)
            .with_max_steps(64)
            .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
            .build_eframe(|cc| {
                StudioApp::new(cc, Dataset::synthetic(32, 1, 2)).expect("the window")
            });
        settle(&mut h);
        h.get_by_label("Performance").click();
        settle(&mut h);
        h.state_mut().clear_frame_times();
        h.state_mut().note_frame_time(16.0);
        h.step();
        let pane = h.state().frame_times_rect().expect("the Frame time pane");
        let frame = h.state().frame_times_frame().expect("the plot");
        let labels = h.state().frame_times_labels();
        assert!(
            pane.height() >= 120.0 && pane.contains_rect(frame) && frame.height() >= 60.0,
            "at {size:?}: the plot {frame:?} within its pane {pane:?}"
        );
        assert!(
            labels.len() >= 2,
            "at {size:?}: the axis labelled {labels:?}"
        );
        // and the views' tab shows them again
        h.get_by_label("Views").click();
        settle(&mut h);
        assert!(
            h.state()
                .panel_chrome(0)
                .is_some_and(|c| c.panel.height() >= 120.0),
            "at {size:?}: the view"
        );
    }
}

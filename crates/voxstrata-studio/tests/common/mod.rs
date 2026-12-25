//! What the window tests share.

use std::path::Path;
use std::time::{Duration, Instant};

use egui_kittest::{Harness, SnapshotResult};
use voxstrata_studio::StudioApp;

#[allow(dead_code, reason = "not every test asks")]
#[path = "../../../voxstrata-ui/tests/picture/mod.rs"]
pub mod picture;

/// The directory `path` as a link names it: on Windows the `\` between its parts is escaped, as
/// all of a query's values are but for the characters which keep an address readable.
#[allow(dead_code, reason = "not every test asks")]
pub fn in_a_link(path: &Path) -> String {
    path.display().to_string().replace('\\', "%5C")
}

/// The seconds a frame moves the window's clock on while the window works.
const WORKING: f64 = 0.005;

/// Step the window once. A frame of the harness moves the window's clock on by 0.25 s, however
/// short it took; while something is read or drawn (and no time plays) it is moved on by
/// [`WORKING`] instead, no more than the frame takes with the wait after it. So the clock never
/// outruns the work: a store read again every second of it rests between two reads, and a message
/// shows its seconds, however long a read takes.
#[allow(dead_code, reason = "not every test asks")]
pub fn step(h: &mut Harness<'static, StudioApp>) {
    let playing = h.state().store_name().is_some() && h.state().playing();
    if !h.state().settled() && !playing {
        let now = h.ctx.input(|i| i.time);
        h.input_mut().time = Some(now + WORKING);
    }
    h.step();
    // (the time given would stand still else)
    h.input_mut().time = None;
}

/// Step until what the window reads and draws arrived. Unlike [`settle`] it ends also where the
/// window is drawn again by a timer (a run which goes on).
#[allow(dead_code, reason = "not every test asks")]
pub fn arrive(h: &mut Harness<'static, StudioApp>) {
    let start = Instant::now();
    loop {
        step(h);
        if h.state().settled() {
            // one more frame shows what arrived last
            step(h);
            if h.state().settled() {
                return;
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "not all arrived: {}",
            h.state().unsettled()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Step until every brick the views asked for arrived and was drawn and the interface rests
/// (no animation, no popup opening, no repaint asked for). A software rasterizer (WARP on
/// Windows CI) takes far more frames for that than a harness's `max_steps`, and up to minutes
/// (`VOXSTRATA_SETTLE_S` seconds, 300 by default).
#[allow(dead_code, reason = "not every test asks")]
pub fn settle(h: &mut Harness<'static, StudioApp>) {
    let start = Instant::now();
    while start.elapsed()
        < Duration::from_secs(
            std::env::var("VOXSTRATA_SETTLE_S")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(300),
        )
    {
        step(h);
        if h.state().settled() && !h.ctx.has_requested_repaint() {
            // one more frame draws what arrived last
            h.step();
            if h.state().settled() && !h.ctx.has_requested_repaint() {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "the window did not settle in {:?}: {}; it is drawn again for {:?}",
        start.elapsed(),
        h.state().unsettled(),
        h.ctx.repaint_causes()
    );
}

/// Studio's window compared with its snapshot `name` ([`try_snapshot`]), without the frame times
/// so far: how many frames it took to settle differs from run to run.
#[allow(dead_code, reason = "not every test asks")]
pub fn window_snapshot(h: &mut Harness<'_, StudioApp>, name: &str) -> SnapshotResult {
    if h.state().store_name().is_some() {
        // the plot's axis is as wide as the labels of the frame before it: where frames were timed
        // since the picture before, those of a frame of the harness (0.25 s), not of what `step`
        // made of as many frames as the machine happened to draw
        let timed = h.state().report()["frame_ms"]
            .as_array()
            .is_some_and(|f| !f.is_empty());
        if timed {
            h.state_mut().clear_frame_times();
            h.state_mut().note_frame_time(250.0);
            h.step();
        }
        h.state_mut().clear_frame_times();
    }
    h.step();
    try_snapshot(h, name)
}

/// The picture `h` draws compared with its snapshot `name` ([`picture::compare`]), where the
/// tests draw on a software rasterizer: the snapshots were made on one (lavapipe). On a GPU
/// (`WGPU_ADAPTER_NAME`, see `voxstrata_studio::test_adapter`) the picture is drawn, which has
/// to succeed, and not compared: its pixels differ a little by the adapter.
#[allow(dead_code, reason = "not every test asks")]
pub fn try_snapshot<S>(h: &mut Harness<'_, S>, name: &str) -> SnapshotResult {
    if drawn_uncompared(h, name) {
        return Ok(());
    }
    let drawn = h
        .render()
        .unwrap_or_else(|e| panic!("the picture of {name}: {e}"));
    picture::compare(&drawn, name)
}

/// Whether the tests draw on a GPU: then the picture of `h` is drawn here, and `name` is said
/// not to be compared.
fn drawn_uncompared<S>(h: &mut Harness<'_, S>, name: &str) -> bool {
    let Some(adapter) = voxstrata_studio::test_adapter::hardware() else {
        return false;
    };
    let picture = h
        .render()
        .unwrap_or_else(|e| panic!("the picture of {name} on {adapter}: {e}"));
    assert!(
        picture.width() > 0 && picture.height() > 0,
        "the picture of {name} on {adapter} is empty"
    );
    eprintln!("snapshot {name}: not compared on {adapter} (snapshots are made on lavapipe)");
    true
}

/// Assert the parts of panel `index` of `h` keep apart: its overlays and scale bar meet
/// neither one another nor its slice, and lie within the panel.
#[allow(dead_code, reason = "not every test asks")]
pub fn assert_apart(h: &Harness<'static, StudioApp>, index: usize, what: &str) {
    let chrome = h.state().panel_chrome(index).expect("the panel's chrome");
    let mut parts: Vec<(&str, egui::Rect)> = chrome.overlays.clone();
    if let Some(bar) = chrome.scale_bar {
        parts.push(("scale bar", bar));
    }
    for (i, (a, ra)) in parts.iter().enumerate() {
        assert!(
            chrome.panel.contains_rect(*ra),
            "{what}: the {a} ({ra:?}) beyond its panel ({:?})",
            chrome.panel
        );
        for (b, rb) in &parts[i + 1..] {
            assert!(
                !ra.intersects(*rb),
                "{what}: the {a} ({ra:?}) meets the {b} ({rb:?})"
            );
        }
        if let Some(slice) = chrome.slice {
            assert!(
                !ra.intersects(slice),
                "{what}: the {a} ({ra:?}) over the slice ({slice:?})"
            );
        }
    }
}

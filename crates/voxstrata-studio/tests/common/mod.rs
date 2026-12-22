//! What the window tests share.

use std::time::{Duration, Instant};

use egui_kittest::{Harness, SnapshotOptions, SnapshotResult};
use voxstrata_studio::StudioApp;

/// Step until every brick the views asked for arrived and was drawn and the interface rests
/// (no animation, no popup opening, no repaint asked for). A software rasterizer (WARP on
/// Windows CI) takes far more frames for that than a harness's `max_steps`, and up to minutes
/// (`VOXSTRATA_SETTLE_S` seconds, 300 by default).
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
        h.step();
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

/// The picture `h` draws compared with its snapshot `name`, as `Harness::try_snapshot` does,
/// where the tests draw on a software rasterizer: the snapshots were made on one (lavapipe). On
/// a GPU (`WGPU_ADAPTER_NAME`, see `voxstrata_studio::test_adapter`) the picture is drawn, which
/// has to succeed, and not compared: its pixels differ a little by the adapter.
#[allow(dead_code, reason = "not every test asks")]
pub fn try_snapshot<S>(h: &mut Harness<'_, S>, name: &str) -> SnapshotResult {
    match drawn_uncompared(h, name) {
        true => Ok(()),
        false => h.try_snapshot(name),
    }
}

/// [`try_snapshot`] within `options`, as `Harness::try_snapshot_options` does.
#[allow(dead_code, reason = "not every test asks")]
pub fn try_snapshot_options<S>(
    h: &mut Harness<'_, S>,
    name: &str,
    options: &SnapshotOptions,
) -> SnapshotResult {
    match drawn_uncompared(h, name) {
        true => Ok(()),
        false => h.try_snapshot_options(name, options),
    }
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

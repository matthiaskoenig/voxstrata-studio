//! What the window tests share.

use std::time::{Duration, Instant};

use egui_kittest::Harness;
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
        "the window did not settle in {:?}: {}",
        start.elapsed(),
        h.state().unsettled()
    );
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

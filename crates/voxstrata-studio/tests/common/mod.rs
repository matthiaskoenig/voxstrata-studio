//! What the window tests share.

use std::time::{Duration, Instant};

use egui_kittest::Harness;
use voxstrata_studio::StudioApp;

/// Step until every brick the views asked for arrived and was drawn and the interface rests
/// (no animation, no popup opening, no repaint asked for). A software rasterizer (WARP on
/// Windows CI) takes far more frames for that than a harness's `max_steps`, and up to minutes.
pub fn settle(h: &mut Harness<'static, StudioApp>) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(300) {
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

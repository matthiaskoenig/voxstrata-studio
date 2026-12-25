//! The web build's render worker, natively: the window sends its panels' scenes over the bridge
//! (encoded as for `postMessage`) to a host that owns another device, renderer and loader, as
//! the worker does; the host draws what the window draws itself on its own thread.

mod common;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use common::{settle, step};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_studio::bridge::{FromWorker, ToWorker};
use voxstrata_studio::host::InProcess;
use voxstrata_studio::stage::{Link, Placement};
use voxstrata_studio::{Dataset, StudioApp};

fn local() -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| StudioApp::new(cc, Dataset::synthetic(64, 2, 4)).expect("the window"))
}

fn remote(link: impl Link + 'static) -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            StudioApp::with_link(cc, Dataset::synthetic(64, 2, 4), Rc::new(link))
                .expect("the window")
        })
}

#[test]
fn a_panel_drawn_by_the_worker_matches_the_window() {
    let mut h = local();
    settle(&mut h);
    let mine = h.state_mut().capture_panel(0).expect("the panel's picture");

    let link = InProcess::new();
    let host = link.host();
    let mut h = remote(link);
    settle(&mut h);
    assert!(
        host.borrow().uploads() > 0,
        "the worker read the bricks itself"
    );
    let theirs = host.borrow_mut().capture(0).expect("the worker's picture");
    assert_eq!(mine.dimensions(), theirs.dimensions());
    let corner = *mine.get_pixel(0, 0);
    assert!(
        mine.pixels().any(|p| *p != corner),
        "the panel shows the field"
    );
    assert!(
        mine == theirs,
        "the worker draws the panel as the window does"
    );
}

#[test]
fn a_3d_panel_drawn_by_the_worker_matches_the_window() {
    let mut h = local();
    h.state_mut().set_all_3d();
    settle(&mut h);
    let mine = h.state_mut().capture_panel(0).expect("the panel's picture");

    let link = InProcess::new();
    let host = link.host();
    let mut h = remote(link);
    h.state_mut().set_all_3d();
    settle(&mut h);
    let theirs = host.borrow_mut().capture(0).expect("the worker's picture");
    assert!(mine == theirs, "the worker's rays ask for their own bricks");
}

#[test]
fn a_pick_in_the_worker_finds_what_the_window_finds() {
    let link = InProcess::new();
    let mut h = remote(link);
    settle(&mut h);
    let remote_hit = h.state_mut().pick_center(0);
    let mut l = local();
    settle(&mut l);
    let local_hit = l.state_mut().pick_center(0);
    assert!(local_hit.is_some());
    assert_eq!(remote_hit, local_hit);
}

#[test]
fn a_worker_panel_is_a_clear_rect_whose_pointer_stays_the_window_s() {
    let mut h = remote(InProcess::new());
    settle(&mut h);
    let views = &h.output().platform_output.embedded_views;
    assert_eq!(views.len(), 1, "one canvas, of the one panel");
    let view = &views[0];
    assert!(view.rect.width() > 400.0 && view.rect.height() > 300.0);
    assert!(
        view.view_input_areas().is_empty(),
        "the panel's own widgets take the pointer over its canvas: {:?}",
        view.egui_input_areas
    );
}

#[test]
fn the_probe_reads_under_the_pointer_over_a_worker_panel() {
    let mut h = remote(InProcess::new());
    settle(&mut h);
    let centre = h
        .get_by_role_and_label(egui::accesskit::Role::Canvas, "Panel 1: blobs")
        .rect()
        .center();
    h.hover_at(centre);
    let start = std::time::Instant::now();
    while h.query_by_label_contains("level 0").is_none() {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(30),
            "the probe never read: {}",
            h.state().report()["probe"]
        );
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    settle(&mut h);
    let report = h.state().report();
    assert!(report["probe"]["values"][0][1].is_number(), "{report}");
}

/// A worker whose answers to picks wait while `held`.
struct SlowPicks {
    worker: InProcess,
    held: Rc<Cell<bool>>,
    waiting: Rc<RefCell<Vec<FromWorker>>>,
}

impl Link for SlowPicks {
    fn send(&self, message: &ToWorker) {
        self.worker.send(message);
    }
    fn receive(&self) -> Vec<FromWorker> {
        let (picks, mut arrived): (Vec<_>, Vec<_>) = self
            .worker
            .receive()
            .into_iter()
            .partition(|m| matches!(m, FromWorker::Picked { .. }));
        let mut waiting = self.waiting.borrow_mut();
        waiting.extend(picks);
        if !self.held.get() {
            arrived.append(&mut waiting);
        }
        arrived
    }
    fn place(&self, views: &[Placement]) {
        self.worker.place(views);
    }
    fn adapter(&self) -> String {
        self.worker.adapter()
    }
    fn atlas_slots(&self) -> u32 {
        self.worker.atlas_slots()
    }
}

#[test]
fn a_pick_answered_after_the_pointer_left_is_not_read() {
    let (held, waiting) = (Rc::new(Cell::new(false)), Rc::default());
    let mut h = remote(SlowPicks {
        worker: InProcess::new(),
        held: held.clone(),
        waiting: Rc::clone(&waiting),
    });
    settle(&mut h);
    let panel = h
        .get_by_role_and_label(egui::accesskit::Role::Canvas, "Panel 1: blobs")
        .rect();
    let until_waiting = |h: &mut Harness<'static, StudioApp>| {
        let start = std::time::Instant::now();
        while waiting.borrow().is_empty() {
            assert!(start.elapsed().as_secs() < 30, "no pick was answered");
            step(h);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    // the pointer leaves the panel before its pick is answered
    held.set(true);
    h.hover_at(panel.center());
    until_waiting(&mut h);
    h.event(egui::Event::PointerGone);
    step(&mut h);
    held.set(false);
    settle(&mut h);
    assert_eq!(h.state().probe_point(), None, "the pointer is away");
    // it leaves and comes back elsewhere: the probe reads there, not where it was
    held.set(true);
    h.hover_at(panel.center());
    until_waiting(&mut h);
    h.event(egui::Event::PointerGone);
    step(&mut h);
    let back = panel.center() + egui::vec2(60.0, 0.0);
    h.hover_at(back);
    step(&mut h);
    held.set(false);
    settle(&mut h);
    let (_, there) = h.state().probe_point().expect("read where it came back");
    h.hover_at(panel.center());
    step(&mut h);
    settle(&mut h);
    let (_, before) = h.state().probe_point().expect("read where it was");
    assert!(there[0] > before[0] + 1.0, "{there:?} beside {before:?}");
}

/// The most common colour of `image` in `[x0, x1) x [y0, y1)`.
fn commonest(image: &image::RgbaImage, [x0, y0, x1, y1]: [u32; 4]) -> [u8; 3] {
    let mut counts = std::collections::HashMap::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let p = image.get_pixel(x, y).0;
            *counts.entry([p[0], p[1], p[2]]).or_insert(0usize) += 1;
        }
    }
    counts
        .into_iter()
        .max_by_key(|(_, n)| *n)
        .map(|(c, _)| c)
        .unwrap_or_default()
}

#[test]
fn the_window_shows_a_panel_in_the_colours_it_was_drawn_in() {
    // the window paints the panel's picture as the worker's canvas shows it: the colours drawn,
    // not darkened by reading the stored sRGB colours as linear ones
    let mut h = local();
    settle(&mut h);
    let drawn = h.state_mut().capture_panel(0).expect("the panel's picture");
    let shown = h.render().expect("the window's picture");
    let rect = h
        .get_by_role_and_label(egui::accesskit::Role::Canvas, "Panel 1: blobs")
        .rect();
    let scale = shown.width() as f32 / 1280.0;
    let c = rect.center();
    let at = |x: f32, y: f32| [(x * scale) as u32, (y * scale) as u32];
    let [x0, y0] = at(c.x - 60.0, c.y - 60.0);
    let [x1, y1] = at(c.x + 60.0, c.y + 60.0);
    let window = commonest(&shown, [x0, y0, x1, y1]);
    let (w, h2) = drawn.dimensions();
    let picture = commonest(&drawn, [w / 2 - 60, h2 / 2 - 60, w / 2 + 60, h2 / 2 + 60]);
    let close = (0..3).all(|i| window[i].abs_diff(picture[i]) <= 3);
    assert!(
        close,
        "the window shows {window:?} where the picture is {picture:?}"
    );
}

#[test]
fn a_lost_device_in_the_worker_comes_back_with_the_same_picture() {
    // a browser tab put away, a driver reset: the worker's device is lost
    let link = InProcess::new();
    let host = link.host();
    let mut h = remote(link);
    h.state_mut().set_all_3d();
    settle(&mut h);
    let before = host.borrow_mut().capture(0).expect("the worker's picture");
    h.state_mut().lose_worker_device();
    // the worker makes a new device and reads again what it showed, without a reload
    h.step();
    settle(&mut h);
    assert!(!host.borrow().device_lost());
    let after = host.borrow_mut().capture(0).expect("the worker's picture");
    assert_eq!(before.dimensions(), after.dimensions());
    assert!(before == after, "the same picture comes back");
}

#[test]
fn the_window_and_its_worker_draw_on_the_adapter_the_tests_run_on() {
    // `WGPU_ADAPTER_NAME` names the adapter of a run of the tests, as for the renderer's own:
    // the window draws on it and the worker beside it too. (On two adapters their pictures
    // would differ; on another than the one named, that one would not be tested at all.)
    let mut h = remote(InProcess::new());
    settle(&mut h);
    let report = h.state().report();
    let window = report["adapter"].as_str().expect("the window's adapter");
    let worker = report["worker_adapter"]
        .as_str()
        .expect("the worker's adapter");
    assert_eq!(window, worker, "the window's adapter and its worker's");
    if let Ok(name) = std::env::var("WGPU_ADAPTER_NAME") {
        let named = pollster::block_on(voxstrata_render::Gpu::headless())
            .expect("the adapter named")
            .caps
            .adapter_name;
        assert!(
            window.contains(&named),
            "WGPU_ADAPTER_NAME={name:?} names {named}, and the window draws on {window}"
        );
    }
}

#[test]
fn a_volume_the_worker_refuses_says_why_in_its_panels() {
    // the worker's device binds eight pages a table, the window's many more: the worker refuses
    // the 9 bricks of the synthetic grid, and the window's panels say so
    let mut gpu = InProcess::gpu();
    gpu.caps.limits.max_storage_buffer_binding_size = 8 * 8;
    let mut h = remote(InProcess::on(gpu));
    h.state_mut().set_all_3d();
    settle(&mut h);
    let want = "No picture: this grid's 9 bricks are more than this graphics device holds. \
                Open it on a device with more memory.";
    let notes = h.state().notes();
    assert!(notes.iter().any(|n| n == want), "{notes:?}");
}

#[test]
fn a_new_budget_makes_the_workers_atlas_again_and_its_panel_draws_on() {
    let link = InProcess::new();
    let host = link.host();
    let mut h = remote(link);
    settle(&mut h);
    let own = host.borrow().atlas_budget();
    let own_slots = h.state().atlas_slots();
    let before = host.borrow_mut().capture(0).expect("the worker's picture");
    let uploads = host.borrow().uploads();
    // a budget below the device's own: the worker's atlas made again, smaller, its bricks read
    // again, the panel drawn as it was
    h.state_mut().document_mut().shared.budget_mib = Some(16);
    settle(&mut h);
    assert_eq!(host.borrow().atlas_budget(), 16 << 20);
    assert!(h.state().atlas_slots() < own_slots, "{own_slots}");
    assert!(host.borrow().uploads() > uploads, "the bricks read again");
    let after = host.borrow_mut().capture(0).expect("the worker's picture");
    assert!(before == after, "the panel draws on as it did");
    // the device's own again
    h.state_mut().document_mut().shared.budget_mib = None;
    settle(&mut h);
    assert_eq!(host.borrow().atlas_budget(), own);
    assert_eq!(h.state().atlas_slots(), own_slots);
    let again = host.borrow_mut().capture(0).expect("the worker's picture");
    assert!(before == again, "and on");
}

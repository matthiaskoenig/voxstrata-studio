//! The run panel of M2 (`voxstrata_studio::run_panel`), which runs the HCC demo alone now: what
//! stands in its side of the window, over a fake run whose worker's messages the test gives.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use voxstrata_studio::run_panel::{
    Isolation, Meshed, Mode, Phase, RunMessage, RunPanel, RunRequest, Runner, worker_why,
};
use voxstrata_studio::{PageLink, StudioApp};

use super::{TIMES, chunks_of_the_run, click, common};

/// A run whose worker's messages the test gives.
#[derive(Clone, Default)]
struct FakeRun(Arc<Mutex<VecDeque<RunMessage>>>);

impl Runner for FakeRun {
    fn start(&mut self, _: &RunRequest) {}

    fn stop(&mut self) {}

    fn take(&mut self) -> Vec<RunMessage> {
        self.0.lock().unwrap().drain(..).collect()
    }
}

/// Its window, the run started and meshed.
fn meshed() -> Harness<'static, StudioApp> {
    let fake = FakeRun::default();
    let post = |message| fake.0.lock().unwrap().push_back(message);
    post(RunMessage::Settled(Isolation::found(true, "isolated")));
    let (given, link) = (fake.clone(), PageLink::read("scene=lobule2d"));
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| {
            let panel = RunPanel::new(Box::new(given), &link, 8);
            StudioApp::run(cc, panel)
                .expect("the window")
                .with_view(link, None)
        });
    until(&mut h, "the page settled", |a| {
        a.run_panel().unwrap().phase() == Phase::Ready
    });
    click(&mut h, "Run");
    post(RunMessage::Meshing);
    post(RunMessage::Meshed(Meshed {
        elements: 24,
        dimension: 2,
        quality_deg: 30.0,
        seconds: 0.4,
        bytes_per_time: 320,
        times: TIMES.len() as u32,
        mode: Mode {
            cores: 8,
            why: None,
        },
    }));
    post(RunMessage::Chunks(chunks_of_the_run(6)[0].clone()));
    post(RunMessage::Written(0));
    until(&mut h, "the run's store open", |a| {
        a.times_written() == Some(0)
    });
    h
}

fn until(h: &mut Harness<'static, StudioApp>, what: &str, done: impl Fn(&StudioApp) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "waited for {what}: {}",
            h.state().unsettled()
        );
        common::step(h);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn panel<'h>(h: &'h Harness<'static, StudioApp>) -> &'h RunPanel {
    h.state().run_panel().expect("a run page")
}

#[test]
fn the_workers_reasons_for_one_core_say_what_to_do() {
    assert_eq!(
        worker_why("not-isolated").as_deref(),
        Some("the page is not cross-origin isolated")
    );
    assert_eq!(
        worker_why("pool-failed").as_deref(),
        Some("the kernel workers did not start; Run tries them again")
    );
    assert_eq!(worker_why(""), None);
}

/// The variables' rows of the run's store in the panel: their names and where they are, from the
/// top.
fn variable_rows(h: &Harness<'static, StudioApp>, names: &[String]) -> Vec<(String, egui::Rect)> {
    let right = panel(h).inputs_rect().expect("the inputs").right();
    let mut rows: Vec<(String, egui::Rect)> = names
        .iter()
        .flat_map(|name| {
            h.query_all_by(move |n| n.label().is_some_and(|l| l == *name))
                .map(|n| (name.clone(), n.rect()))
        })
        .filter(|(_, at)| at.right() <= right && at.height() > 20.0)
        .collect();
    rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    rows
}

#[test]
fn the_runs_variables_end_on_a_whole_row_and_say_that_more_follow() {
    let mut h = meshed();
    let names: Vec<String> = ["S", "P"]
        .into_iter()
        .map(str::to_owned)
        .chain((0..6).map(|k| format!("cells.state{k}")))
        .collect();
    let mut seen = [false; 2];
    for height in (640..1150).step_by(9) {
        h.set_size(egui::vec2(1280.0, height as f32));
        for _ in 0..4 {
            h.step();
        }
        let area = panel(&h).inputs_rect().expect("the inputs");
        let rows = variable_rows(&h, &names);
        for (name, at) in &rows {
            assert!(
                at.bottom() <= area.bottom() + 0.5 || at.top() >= area.bottom() - 0.5,
                "at {height} pt: the row {name} at {at:?} cut by the end of {area:?}"
            );
        }
        let hidden = names.len()
            - rows
                .iter()
                .filter(|(_, at)| at.bottom() <= area.bottom() + 0.5)
                .count();
        let more: Vec<egui::Rect> = h
            .query_all_by_label(&format!("{hidden} more below"))
            .map(|n| n.rect())
            .collect();
        // said where the list is in view and goes on, and nowhere else
        let listed = hidden < names.len();
        if hidden > 0 && listed {
            seen[0] = true;
            assert_eq!(more.len(), 1, "at {height} pt: {hidden} more said");
            assert!(more[0].top() >= area.bottom() - 0.5, "under the last row");
        } else {
            seen[1] |= hidden == 0;
            assert!(
                h.query_all_by_label_contains("more below").next().is_none(),
                "at {height} pt: nothing more to say"
            );
        }
    }
    assert_eq!(seen, [true, true], "a list cut and one whole");
    // the list goes on to its last row as it is scrolled
    h.set_size(egui::vec2(1280.0, 800.0));
    h.step();
    let area = panel(&h).inputs_rect().expect("the inputs");
    h.hover_at(area.center());
    for _ in 0..30 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -60.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    for _ in 0..30 {
        h.step();
    }
    let area = panel(&h).inputs_rect().expect("the inputs");
    let rows = variable_rows(&h, &names);
    let last = rows.last().expect("rows");
    assert_eq!(last.0, "cells.state5");
    assert!(last.1.bottom() <= area.bottom() + 0.5, "{last:?} {area:?}");
    assert!(h.query_all_by_label_contains("more below").next().is_none());
}

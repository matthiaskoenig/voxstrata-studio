//! The window closing: what Studio started ends with it, and what was set is kept. Alone in its
//! file, because no process starts in the test binary afterwards.

mod common;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use eframe::App as _;
use egui_kittest::Harness;
use serde_json::json;
use voxstrata_compute::process::{Ended, Launch, Process, ProcessEvent};
use voxstrata_devhost::fakes;
use voxstrata_studio::StudioApp;
use voxstrata_studio::settings::{FILE, Settings};

#[test]
fn the_app_ends_every_process_and_writes_its_settings_as_it_exits() {
    let settings = tempfile::tempdir().unwrap();
    let folder = settings.path().to_owned();
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(|cc| {
            let app = StudioApp::launch(cc, None, None).expect("the window");
            app.with_settings(folder)
        });
    common::settle(&mut h);
    let dir = tempfile::tempdir().unwrap();
    // it does not obey, so an exit that only asks it to end would leave it
    let program: PathBuf = fakes::simulator(
        &json!({"lines": ["up"], "step_ms": 90_000, "ignore_sigterm": true}),
        dir.path(),
    );
    let (wake, woken) = channel();
    let process = Process::start(
        Launch {
            program,
            args: vec!["run".into()],
            dir: None,
            log: None,
            kill_after: Duration::from_millis(200),
        },
        Arc::new(move || {
            let _ = wake.send(());
        }),
    )
    .unwrap();
    woken
        .recv_timeout(Duration::from_secs(60))
        .expect("it says that it is up");
    // changed just before: no frame is drawn any more in which it would be written
    h.state_mut().set_settings(Settings {
        runs: Some("/runs".into()),
        ..Settings::default()
    });
    // eframe calls it as its loop ends: on macOS Cmd+Q comes no further than this
    h.state_mut().on_exit();
    assert!(!process.running(), "it runs on past the window");
    assert_eq!(
        process.take().last(),
        Some(&ProcessEvent::Ended(Ended::Stopped))
    );
    let kept = std::fs::read_to_string(settings.path().join(FILE)).unwrap();
    assert_eq!(kept, "{\n  \"runs\": \"/runs\"\n}\n");
}

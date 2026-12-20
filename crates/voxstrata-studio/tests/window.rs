//! The main window on a small synthetic field: a snapshot once every brick arrived (made on
//! lavapipe), and the window operated through its accessibility tree.

use std::time::Duration;

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotResults};
use voxstrata_render::VolumeMode;
use voxstrata_studio::{Dataset, StudioApp};

fn harness() -> Harness<'static, StudioApp> {
    Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu()
        .build_eframe(|cc| StudioApp::new(cc, Dataset::synthetic(128, 2, 6)).expect("the window"))
}

/// Step until every brick the views asked for arrived and was drawn (a software rasterizer,
/// WARP on Windows CI, takes up to minutes).
fn settle(h: &mut Harness<'static, StudioApp>) {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(300) {
        h.step();
        if h.state().settled() {
            // one more frame draws what arrived last
            h.step();
            if h.state().settled() {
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

/// Snapshots are compared unless VOXSTRATA_GOLDEN=skip (CI off Linux: other rasterizers).
fn check(results: SnapshotResults) {
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        let _ = results.into_inner();
    } else {
        results.unwrap();
    }
}

#[test]
fn the_main_window() {
    let mut h = harness();
    settle(&mut h);
    h.state_mut().clear_frame_times();
    h.step();
    let mut results = SnapshotResults::new();
    results.add(h.try_snapshot("studio_main_window"));
    results.extend_harness(&mut h);
    check(results);
}

#[test]
fn the_command_palette_switches_to_mip() {
    let mut h = harness();
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Search commands")
        .click();
    h.run();
    h.get_by_role(Role::TextInput).type_text("intensity");
    h.run();
    h.key_press(egui::Key::Enter);
    // one frame applies the command; the volume then refines (settle below), which a slow
    // rasterizer (WARP on Windows CI) takes more than `max_steps` frames for
    h.step();
    assert_eq!(h.state().layer().mode, VolumeMode::Mip);
    settle(&mut h);
    assert!(h.query_all_by_label("MIP \u{00b7} 3D").next().is_some());
}

#[test]
fn the_timeline_steps_through_the_times() {
    let mut h = harness();
    settle(&mut h);
    assert_eq!(h.state().time(), 0);
    h.get_by_label("Next time").click();
    settle(&mut h);
    assert_eq!(h.state().time(), 1);
    h.get_by_label("Next time").click();
    settle(&mut h);
    h.get_by_label("Previous time").click();
    settle(&mut h);
    assert_eq!(h.state().time(), 1);
}

/// A result store in the window, saved as a picture: `VOXSTRATA_STORE=<store> [VOXSTRATA_FIELD=f]
/// VOXSTRATA_SHOT=<png> cargo test -p voxstrata-studio --test window -- --ignored`.
#[test]
#[ignore = "needs a result store"]
fn a_result_store() {
    let Ok(store) = std::env::var("VOXSTRATA_STORE") else {
        return;
    };
    let field = std::env::var("VOXSTRATA_FIELD").ok();
    let mut h = Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu()
        .build_eframe(move |cc| {
            StudioApp::open(cc, std::path::Path::new(&store), field.as_deref()).expect("the store")
        });
    settle(&mut h);
    // VOXSTRATA_STEPS: times to step forward first
    let steps: usize = std::env::var("VOXSTRATA_STEPS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    for _ in 0..steps {
        h.get_by_label("Next time").click();
        h.step();
    }
    let started = std::time::Instant::now();
    settle(&mut h);
    eprintln!("settled in {:.2} s", started.elapsed().as_secs_f64());
    let image = h.render().expect("a picture");
    let out = std::env::var("VOXSTRATA_SHOT").unwrap_or_else(|_| "studio_store.png".to_owned());
    image.save(&out).expect("the picture saved");
}

/// Two fields, the second opened by the dataset's opener (as a store's other field is).
fn two_fields(field: &str) -> Dataset {
    use std::sync::Arc;
    use voxstrata_data::volume::FieldInfo;
    let fields = vec![
        FieldInfo {
            name: "a".to_owned(),
            units: "mM".to_owned(),
        },
        FieldInfo {
            name: "b".to_owned(),
            units: String::new(),
        },
    ];
    let source = Dataset::synthetic(64, 2, 6).source;
    let opener: voxstrata_studio::FieldOpener = Arc::new(|name, sender| {
        let _ = sender.send(Ok(two_fields(&name)));
    });
    Dataset::new("two", "result/5", fields, field, source, Some(opener))
}

#[test]
fn a_click_on_another_field_shows_it_with_its_own_units() {
    let mut h = Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu()
        .build_eframe(|cc| StudioApp::new(cc, two_fields("a")).expect("the window"));
    settle(&mut h);
    // the units tag only the field they belong to
    let units = |h: &Harness<'static, StudioApp>, field: &str| {
        h.get_by_role_and_label(Role::ListItem, field)
            .accesskit_node()
            .description()
            .map(|d| d.to_string())
    };
    assert_eq!(
        (units(&h, "a"), units(&h, "b")),
        (Some("mM".to_owned()), None)
    );
    h.get_by_role_and_label(Role::ListItem, "b").click();
    settle(&mut h);
    assert_eq!(h.state().field(), "b");
    assert_eq!(
        (units(&h, "a"), units(&h, "b")),
        (Some("mM".to_owned()), None)
    );
}

/// A store whose every brick fails to read (a server answering 403).
struct Refusing(Arc<dyn voxstrata_data::volume::BrickSource>);

use std::sync::Arc;

impl voxstrata_data::volume::BrickSource for Refusing {
    fn grid(&self) -> voxstrata_render::volume::VolumeGrid {
        self.0.grid()
    }
    fn times(&self) -> u32 {
        self.0.times()
    }
    fn value_range(&self) -> [f32; 2] {
        self.0.value_range()
    }
    fn brick(
        &self,
        key: voxstrata_render::volume::BrickKey,
    ) -> Result<Vec<f32>, voxstrata_data::DataError> {
        Err(voxstrata_data::DataError::Store {
            what: format!("brick {:?}", key.brick),
            message: "HTTP 403".to_owned(),
        })
    }
}

#[test]
fn a_store_that_refuses_every_brick_is_told_once_and_the_window_rests() {
    let source = Dataset::synthetic(128, 2, 6).source;
    let dataset = Dataset::new(
        "refusing",
        "result/5",
        Dataset::synthetic(128, 2, 6).fields,
        "blobs",
        Arc::new(Refusing(source)),
        None,
    );
    let mut h = Harness::builder()
        .with_size([1440.0, 900.0])
        .with_max_steps(64)
        .wgpu()
        .build_eframe(|cc| StudioApp::new(cc, dataset).expect("the window"));
    let told = |h: &Harness<'static, StudioApp>| {
        h.query_all_by_label_contains("Bricks could not be read")
            .count()
    };
    let first = std::time::Instant::now();
    while told(&h) == 0 && first.elapsed() < Duration::from_secs(120) {
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(told(&h), 1, "one message for all the bricks that failed");
    // failed bricks wait before they are asked for again: the window comes to rest
    settle(&mut h);
    // they are tried again after 5 s and fail again: the failure is not told again
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    // and the first message (8 s) has gone by the end of the next rest
    while start.elapsed() < Duration::from_secs(9) {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    settle(&mut h);
    assert_eq!(told(&h), 0, "the message is not repeated");
    assert!(
        h.query_all_by_label_contains("bricks could not be read")
            .next()
            .is_some(),
        "the status bar keeps saying so"
    );
}

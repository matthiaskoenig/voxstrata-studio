//! The gallery in every theme, as snapshots (made on lavapipe, compared on Linux CI), and the
//! components operated through the accessibility tree.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotResults};
use voxstrata_ui::gallery::{GalleryState, gallery};
use voxstrata_ui::widgets::{format_value, fuzzy_score};
use voxstrata_ui::{ThemeKind, install};

fn harness(kind: ThemeKind) -> Harness<'static, GalleryState> {
    let mut state = GalleryState::default();
    state.theme = kind;
    Harness::builder()
        .with_size([1280.0, 760.0])
        .with_max_steps(64)
        .with_context_setup(move |ctx| install(ctx, kind))
        .wgpu()
        .build_ui_state(
            |ui, s: &mut GalleryState| {
                // the whole window, margins included
                let bg = voxstrata_ui::theme(ui.ctx()).palette.bg;
                ui.ctx()
                    .layer_painter(egui::LayerId::background())
                    .rect_filled(ui.ctx().content_rect(), 0.0, bg);
                egui::Frame::new()
                    .fill(voxstrata_ui::theme(ui.ctx()).palette.bg)
                    .inner_margin(12)
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        if gallery(ui, s) {
                            install(ui.ctx(), s.theme);
                        }
                    });
            },
            state,
        )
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
fn the_gallery_in_every_theme() {
    let mut results = SnapshotResults::new();
    for (kind, name) in [
        (ThemeKind::GraphiteDark, "gallery_graphite_dark"),
        (ThemeKind::GraphiteLight, "gallery_graphite_light"),
        (ThemeKind::HighContrast, "gallery_high_contrast"),
    ] {
        let mut h = harness(kind);
        h.run();
        results.add(h.try_snapshot(name));
        results.extend_harness(&mut h);
    }
    check(results);
}

#[test]
fn a_chip_toggles_and_the_slider_reports_its_value() {
    let mut h = harness(ThemeKind::GraphiteDark);
    h.run();
    assert!(!h.state().chip_on(1));
    h.get_by_label("z < 96 \u{00b5}m").click();
    h.run();
    assert!(h.state().chip_on(1));
    let sliders: Vec<_> = h.query_all_by_role(Role::Slider).collect();
    assert!(sliders.len() >= 3, "density, step and the timeline");
}

#[test]
fn the_command_palette_finds_and_runs_a_command() {
    let mut h = harness(ThemeKind::GraphiteDark);
    h.run();
    h.get_by_label("\u{e1c4}  Command palette").click();
    h.run();
    h.get_by_role(Role::TextInput).type_text("slurm");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().last_command(), Some("submit"));
}

#[test]
fn fuzzy_matching_prefers_word_starts_and_runs() {
    assert!(fuzzy_score("opst", "Data Open store...").is_some());
    assert!(fuzzy_score("xyz", "Data Open store...").is_none());
    let start = fuzzy_score("op", "Data Open store").unwrap();
    let inner = fuzzy_score("op", "Data Loop").unwrap();
    assert!(start > inner, "{start} {inner}");
}

#[test]
fn values_read_with_few_digits() {
    assert_eq!(format_value(0.0), "0");
    assert_eq!(format_value(1.2), "1.2");
    assert_eq!(format_value(0.734), "0.734");
    assert_eq!(format_value(300.0), "300");
    assert_eq!(format_value(1.5e-5), "1.5e-5");
}

#[test]
fn timeline_ticks_sit_between_the_times_they_fall_between() {
    use voxstrata_ui::widgets::fractional_index;
    let even = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
    assert_eq!(fractional_index(&even, 0.5), 0.5);
    assert_eq!(fractional_index(&even, 5.0), 5.0);
    assert_eq!(fractional_index(&[0.0, 10.0, 100.0], 55.0), 1.5);
    assert_eq!(fractional_index(&[0.0, 10.0], 20.0), 1.0);
    assert_eq!(fractional_index(&[3.0], 3.0), 0.0);
}

#[test]
fn a_row_too_narrow_for_its_label_ends_it_in_an_ellipsis_and_gives_it_whole_on_hover() {
    let long = "glucose_uptake_by_the_periportal_hepatocytes";
    let row = |width: f32| {
        let mut h = Harness::builder()
            .with_size([width, 40.0])
            .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
            .build_ui(move |ui| {
                voxstrata_ui::widgets::ListRow::new(long).show(ui);
            });
        h.run();
        h.get_by_label(long).hover();
        h.run();
        // the row, and its tooltip where it says the label whole
        h.query_all_by_label(long).count()
    };
    assert_eq!(row(160.0), 2, "a narrow row's tooltip");
    assert_eq!(row(900.0), 1, "a wide row has none");
}

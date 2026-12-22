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

#[test]
fn a_row_too_narrow_keeps_its_kind_whole_and_shortens_its_label() {
    let name = "geometry-slide-field.zarr";
    let whole = format!("{name} \u{00b7} areas");
    let mut h = Harness::builder()
        .with_size([150.0, 40.0])
        .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
        .build_ui(move |ui| {
            voxstrata_ui::widgets::ListRow::new(name)
                .kind("areas")
                .show(ui);
        });
    h.run();
    // the texts drawn: the label shortened, the kind whole after it, within the row
    let texts: Vec<(String, bool, egui::Rect)> = h
        .output()
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                t.galley.elided,
                t.visual_bounding_rect(),
            )),
            _ => None,
        })
        .collect();
    let [(label, shortened, _), (kind, whole_kind, at)] = &texts[..] else {
        panic!("{texts:?}");
    };
    assert_eq!((label.as_str(), *shortened), (name, true));
    assert_eq!((kind.as_str(), *whole_kind), (" \u{00b7} areas", false));
    assert!(at.right() <= 150.0, "{at:?}");
    // the row says both whole, and so does its tooltip
    h.get_by_label(&whole).hover();
    h.run();
    assert_eq!(h.query_all_by_label(&whole).count(), 2);
}

#[test]
fn a_field_on_an_overlay_is_dark_in_every_theme() {
    // overlays are dark in every theme, on any view: a field on one is dark, its text light
    for kind in [ThemeKind::GraphiteDark, ThemeKind::GraphiteLight] {
        let mut h = Harness::builder()
            .with_size([240.0, 120.0])
            .with_context_setup(move |ctx| install(ctx, kind))
            .wgpu()
            .build_ui(|ui| {
                let view = ui.max_rect();
                ui.painter()
                    .rect_filled(view, 0.0, voxstrata_ui::theme(ui.ctx()).palette.view);
                voxstrata_ui::widgets::overlay(
                    ui,
                    view,
                    voxstrata_ui::widgets::Corner::TopLeft,
                    ui.scope_id().with("o"),
                    |ui| {
                        let label = ui.label("Iso");
                        let mut text = "0.258".to_owned();
                        ui.add(egui::TextEdit::singleline(&mut text).desired_width(120.0))
                            .labelled_by(label.id);
                    },
                );
            });
        h.run();
        let field = h.get_by_role(Role::TextInput).rect();
        let picture = h.render().expect("a picture");
        let p = picture.get_pixel((field.left() + 3.0) as u32, (field.center().y) as u32);
        let luminance =
            0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
        assert!(luminance < 80.0, "{kind:?}: the field is dark: {p:?}");
    }
}

/// The luminance of pixel `p`.
fn luminance(p: [u8; 4]) -> f32 {
    0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
}

#[test]
fn every_widget_on_an_overlay_takes_its_palette_in_every_theme() {
    use std::sync::{Arc, Mutex};
    // the visuals and the theme inside the overlay, as its widgets see them
    type Seen = Arc<Mutex<Option<(egui::Visuals, voxstrata_ui::Theme)>>>;
    for kind in [
        ThemeKind::GraphiteDark,
        ThemeKind::GraphiteLight,
        ThemeKind::HighContrast,
    ] {
        let seen: Seen = Arc::default();
        let inside = seen.clone();
        let mut h = Harness::builder()
            .with_size([320.0, 120.0])
            .with_context_setup(move |ctx| install(ctx, kind))
            .wgpu()
            .build_ui(move |ui| {
                let view = ui.max_rect();
                ui.painter()
                    .rect_filled(view, 0.0, voxstrata_ui::theme(ui.ctx()).palette.view);
                voxstrata_ui::widgets::overlay(
                    ui,
                    view,
                    voxstrata_ui::widgets::Corner::TopLeft,
                    ui.scope_id().with("o"),
                    |ui| {
                        let mut view = 0;
                        voxstrata_ui::widgets::segmented(ui, &mut view, &["2D", "3D"], Some(96.0));
                        voxstrata_ui::widgets::icon_button(ui, "R", "Reset the view", None);
                        *inside.lock().unwrap() =
                            Some((ui.visuals().clone(), voxstrata_ui::theme_in(ui)));
                    },
                );
            });
        h.run();
        let tabs = h.get_by_role(Role::TabList).rect();
        let picture = h.render().expect("a picture");
        // the thumb (2D, chosen) and the track (3D) of the segmented control: dark
        for (what, x) in [("thumb", tabs.left() + 5.0), ("track", tabs.right() - 5.0)] {
            let p = picture.get_pixel(x as u32, tabs.top() as u32 + 4).0;
            assert!(luminance(p) < 80.0, "{kind:?}: the {what} is dark: {p:?}");
        }
        let (visuals, theme) = seen.lock().unwrap().take().expect("drawn");
        let p = voxstrata_ui::theme(&h.ctx).palette;
        for (what, colour) in [
            ("a pressed button", visuals.widgets.active.bg_fill),
            (
                "a pressed button's weak fill",
                visuals.widgets.active.weak_bg_fill,
            ),
            ("a hovered button", visuals.widgets.hovered.bg_fill),
            ("a button", visuals.widgets.inactive.weak_bg_fill),
            ("a control", theme.palette.control),
            ("a control hovered", theme.palette.control_hover),
            ("a raised surface", theme.palette.raised),
        ] {
            let c = egui::Rgba::from(colour);
            let l = 255.0 * (0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b());
            assert!(
                l < 80.0,
                "{kind:?}: {what} on an overlay is dark: {colour:?}"
            );
        }
        assert_eq!(theme.palette.text, p.overlay_text, "{kind:?}: the text");
        assert_eq!(
            theme.palette.muted, p.overlay_muted,
            "{kind:?}: the muted text"
        );
        assert!(theme.is_dark(), "{kind:?}: an overlay is dark");
    }
}

#[test]
fn a_timeline_in_a_narrow_window_keeps_within_it() {
    // the time's width (its value, the last time when there is room) is the timeline's own:
    // in a phone's width the row ends where the window does
    for width in [320.0f32, 360.0, 480.0, 1280.0] {
        let right = std::sync::Arc::new(std::sync::Mutex::new((0.0f32, 0.0f32)));
        let seen = right.clone();
        let mut h = Harness::builder()
            .with_size([width, 60.0])
            .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
            .build_ui(move |ui| {
                let times = [0.0, 1.0, 2.0, 4.0];
                let (mut current, mut playing, mut held, mut speed) = (1, false, false, 2.0);
                let (row, _, places) = voxstrata_ui::widgets::Timeline {
                    times: &times,
                    current: &mut current,
                    playing: &mut playing,
                    held: &mut held,
                    speed: &mut speed,
                    resident: &[],
                    coarse: &[],
                    unit: "s",
                }
                .show_with_rail(ui);
                *seen.lock().unwrap() = (row.rect.right(), places[1].width());
            });
        h.run();
        let (row, rail) = *right.lock().unwrap();
        assert!(row <= width + 0.5, "at {width}: the row ends at {row}");
        assert!(rail >= 60.0, "at {width}: a rail of {rail}");
    }
}

#[test]
fn a_narrow_timeline_s_time_takes_its_width_and_the_rail_the_rest() {
    // in a phone's width the time is as wide as its text (no empty gap before it), the rail
    // takes what is left; in a wide window the time keeps a steady width
    let times = [0.0, 1.0, 2.0, 4.0];
    for (width, theme) in [
        (360.0f32, ThemeKind::GraphiteDark),
        (390.0, ThemeKind::GraphiteLight),
        (1280.0, ThemeKind::GraphiteDark),
    ] {
        let seen = std::sync::Arc::new(std::sync::Mutex::new((0.0f32, 0.0f32, 0.0f32)));
        let into = seen.clone();
        let mut h = Harness::builder()
            .with_size([width, 60.0])
            .with_context_setup(move |ctx| install(ctx, theme))
            .build_ui(move |ui| {
                let (mut current, mut playing, mut held, mut speed) = (1, false, false, 2.0);
                let (row, _, places) = voxstrata_ui::widgets::Timeline {
                    times: &times,
                    current: &mut current,
                    playing: &mut playing,
                    held: &mut held,
                    speed: &mut speed,
                    resident: &[],
                    coarse: &[],
                    unit: "s",
                }
                .show_with_rail(ui);
                // the time's text, monospace
                let font = egui::FontId::monospace(voxstrata_ui::theme_in(ui).text.body);
                let text = ui.fonts_mut(|f| {
                    f.layout_no_wrap("1.0 s / 4 s".into(), font, egui::Color32::WHITE)
                        .size()
                        .x
                });
                *into.lock().unwrap() = (
                    row.rect.right() - places[1].right(),
                    text,
                    places[1].width(),
                );
            });
        h.run();
        let (beside, text, rail) = *seen.lock().unwrap();
        // the rail, a gap of 12, the time and its 8 of padding
        let gap = beside - 12.0 - 8.0 - text;
        if width < 600.0 {
            assert!(
                gap <= 4.0,
                "at {width}: an empty gap of {gap} before the time"
            );
        } else {
            assert!(
                beside >= 150.0,
                "at {width}: the time's steady width, {beside}"
            );
        }
        assert!(rail >= 60.0, "at {width}: a rail of {rail}");
    }
}

#[test]
fn a_backed_scale_bar_reads_on_a_light_picture() {
    // a white picture (a slide's paper) under a bare bar and a backed one, side by side
    for kind in [ThemeKind::GraphiteDark, ThemeKind::GraphiteLight] {
        let mut h = Harness::builder()
            .with_size([240.0, 60.0])
            .with_context_setup(move |ctx| install(ctx, kind))
            .wgpu()
            .build_ui(|ui| {
                let all = ui.ctx().content_rect();
                ui.painter().rect_filled(all, 0.0, egui::Color32::WHITE);
                for (k, backed) in [false, true].into_iter().enumerate() {
                    let centre = egui::pos2(60.0 + 120.0 * k as f32, 30.0);
                    let rect = egui::Rect::from_center_size(centre, egui::vec2(80.0, 20.0));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    if backed {
                        voxstrata_ui::widgets::scale_bar_backed(&mut child, 60.0, "200 µm");
                    } else {
                        voxstrata_ui::widgets::scale_bar(&mut child, 60.0, "200 µm");
                    }
                }
            });
        h.run();
        let image = h.render().expect("the picture");
        // the darkest pixel of each half: the bare bar's ink is its view's (light on the dark
        // theme's views, lost on white; dark on the light theme's), the backed one sits on the
        // overlays' dark fill
        let darkest = |x0: u32, x1: u32| {
            (x0..x1)
                .flat_map(|x| (0..image.height()).map(move |y| (x, y)))
                .map(|(x, y)| {
                    let p = image.get_pixel(x, y).0;
                    u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2])
                })
                .min()
                .unwrap_or(0)
        };
        let w = image.width();
        if kind == ThemeKind::GraphiteDark {
            assert!(darkest(0, w / 2) > 450, "{kind:?}: the bare bar is light");
        } else {
            assert!(darkest(0, w / 2) < 200, "{kind:?}: the bare bar is dark");
        }
        assert!(
            darkest(w / 2, w) < 300,
            "{kind:?}: the backed bar is on a dark backing"
        );
    }
}

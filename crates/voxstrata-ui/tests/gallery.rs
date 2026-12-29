//! The gallery in every theme, as snapshots (made on lavapipe, compared on Linux CI), and the
//! components operated through the accessibility tree.

#[allow(dead_code, reason = "tests/pictures.rs asks for the rest")]
mod picture;

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use egui_kittest::{Harness, SnapshotResults};
use voxstrata_ui::gallery::{FormGallery, GalleryState, form_gallery, gallery};
use voxstrata_ui::widgets::{format_value, fuzzy_score};
use voxstrata_ui::{ThemeKind, install, text_in, weight};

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
        let picture = h.render().expect("the gallery");
        results.add(picture::compare(&picture, name));
        results.extend_harness(&mut h);
    }
    check(results);
}

/// The gallery's form in columns of the widths `columns`, the second one read only.
fn form(kind: ThemeKind, columns: &'static [f32], height: f32) -> Harness<'static, FormGallery> {
    let width = columns.iter().map(|w| w + 24.0).sum();
    let mut h = Harness::builder()
        .with_size([width, height])
        .with_max_steps(64)
        .with_context_setup(move |ctx| install(ctx, kind))
        .wgpu()
        .build_ui_state(
            |ui, s: &mut FormGallery| {
                let window = ui.ctx().content_rect();
                let panel = voxstrata_ui::theme(ui.ctx()).palette.panel;
                ui.ctx()
                    .layer_painter(egui::LayerId::background())
                    .rect_filled(window, 0.0, panel);
                let mut left = window.left() + 12.0;
                for (i, width) in columns.iter().enumerate() {
                    let room = egui::Rect::from_min_size(
                        egui::pos2(left, window.top() + 12.0),
                        egui::vec2(*width, window.height() - 24.0),
                    );
                    let builder = egui::UiBuilder::new().id_salt(i).max_rect(room);
                    ui.scope_builder(builder, |ui| form_gallery(ui, s, i == 1));
                    left += width + 24.0;
                }
            },
            FormGallery::default(),
        );
    h.run();
    // a number half typed and left, the last condition open, the focus on a field
    let number = |h: &Harness<'static, FormGallery>, text: Option<&str>| {
        let all: Vec<_> = h
            .query_all_by_role_and_label(Role::TextInput, "initial")
            .collect();
        match text {
            Some(text) => all[0].type_text(text),
            None => all[0].focus(),
        }
    };
    number(&h, None);
    h.run();
    number(&h, Some("1e"));
    h.run();
    h.state_mut().reveal = Some("/diffusion".into());
    h.run();
    h
}

#[test]
fn the_form_in_light_and_dark_and_narrow() {
    let mut results = SnapshotResults::new();
    let wide: &[f32] = &[340.0, 300.0];
    for (kind, columns, height, name) in [
        (ThemeKind::GraphiteLight, wide, 1420.0, "form_light"),
        (ThemeKind::GraphiteDark, wide, 1420.0, "form_dark"),
        (ThemeKind::GraphiteDark, &[200.0], 1920.0, "form_narrow"),
    ] {
        let mut h = form(kind, columns, height);
        let picture = h.render().expect("the form");
        results.add(picture::compare(&picture, name));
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
    // overlays sit on the views, dark in every theme: a field on one is dark, its text light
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
                // (its room before it is drawn: a row past it would widen it)
                let room = ui.max_rect();
                let (row, _, places) = voxstrata_ui::widgets::Timeline {
                    times: &times,
                    current: &mut current,
                    playing: &mut playing,
                    held: &mut held,
                    speed: &mut speed,
                    resident: &[],
                    coarse: &[],
                    unit: "s",
                    pace: None,
                }
                .show_with_rail(ui);
                // (how far the row runs past the room it was given)
                *seen.lock().unwrap() = (row.rect.right() - room.right(), places[1].width());
            });
        h.run();
        let (past, rail) = *right.lock().unwrap();
        assert!(past <= 0.5, "at {width}: the row runs {past} past its room");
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
                    pace: None,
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
        // the darkest pixel of each half: the bare bar's light ink is lost on white, the
        // backed one sits on the overlays' dark fill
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
        assert!(darkest(0, w / 2) > 450, "{kind:?}: the bare bar is light");
        assert!(
            darkest(w / 2, w) < 300,
            "{kind:?}: the backed bar is on a dark backing"
        );
    }
}

/// What a closure drawn in a harness saw, kept for the test.
type Seen<T> = std::sync::Arc<std::sync::Mutex<Option<T>>>;

#[test]
fn log_ticks_are_decades_and_their_labels_keep_apart() {
    let seen: Seen<voxstrata_ui::widgets::ColorbarLayout> = Seen::default();
    let wide: Seen<voxstrata_ui::widgets::ColorbarLayout> = Seen::default();
    let (into, into_wide) = (seen.clone(), wide.clone());
    let mut h = Harness::builder()
        .with_size([400.0, 120.0])
        .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
        .build_ui(move |ui| {
            let grey = |t: f32| egui::Color32::from_gray((t * 255.0) as u8);
            let bar = |range: [f32; 2], width: f32| voxstrata_ui::widgets::Colorbar {
                sample: &grey,
                range,
                label: "ged [mM]",
                width,
                log: true,
                marks: &[],
            };
            *into.lock().unwrap() = Some(bar([0.01, 1000.0], 150.0).layout(ui));
            // six decades in a narrow bar: some decades' labels have no room
            *into_wide.lock().unwrap() = Some(bar([1e-3, 1e5], 120.0).layout(ui));
        });
    h.run();
    for layout in [seen, wide].map(|s| s.lock().unwrap().take().expect("laid out")) {
        assert!(
            layout.note.ends_with("log"),
            "the note says log: {:?}",
            layout.note
        );
        let ends = &layout.ticks[..2];
        let decades = &layout.ticks[2..];
        assert!(
            !decades.is_empty(),
            "a decade between the ends is labelled: {:?}",
            layout.ticks
        );
        for tick in decades {
            let k = tick.value.log10();
            assert!(
                (k - k.round()).abs() < 1e-4,
                "{} is a decade ({:?})",
                tick.value,
                layout.ticks
            );
        }
        assert!(ends.iter().all(|e| e.rect.top() == decades[0].rect.top()));
        let mut rects: Vec<egui::Rect> = layout.ticks.iter().map(|t| t.rect).collect();
        rects.sort_by(|a, b| a.left().total_cmp(&b.left()));
        for pair in rects.windows(2) {
            assert!(
                pair[1].left() - pair[0].right() >= 4.0,
                "labels apart: {:?}",
                layout.ticks
            );
        }
        // the note is clear of the labels
        assert!(rects.iter().all(|r| !r.intersects(layout.note_rect)));
    }
}

#[test]
fn timeline_labels_never_crowd_at_uneven_steps() {
    // the vessel store's output times: dense at first, then a minute apart
    let times = [
        0.0, 1.0, 2.0, 5.0, 10.0, 20.0, 30.0, 60.0, 120.0, 180.0, 240.0, 300.0,
    ];
    let width_of = |text: &str| 7.0 * text.chars().count() as f32;
    for rail in [1500.0f32, 900.0, 400.0, 160.0] {
        let labels = voxstrata_ui::widgets::time_labels(&times, "s", rail, &width_of);
        assert!(labels.len() >= 2, "at {rail}: {labels:?}");
        let pitch = rail / (times.len() - 1) as f32;
        for label in &labels {
            // every label is an output time, under its place on the rail (an end kept within it)
            let value = label.text.trim_end_matches(" s");
            let k = times
                .iter()
                .position(|t| voxstrata_ui::widgets::format_value(*t as f32) == value)
                .unwrap_or_else(|| panic!("at {rail}: {:?} is no output time", label.text));
            let centre = label.left + label.width / 2.0;
            let at = (k as f32 * pitch).clamp(label.width / 2.0, rail - label.width / 2.0);
            assert!(
                (centre - at).abs() < 0.5,
                "at {rail}: {label:?} under time {k}"
            );
            assert!(label.left >= 0.0 && label.left + label.width <= rail + 0.01);
        }
        for pair in labels.windows(2) {
            let gap = pair[1].left - (pair[0].left + pair[0].width);
            assert!(gap >= 16.0, "at {rail}: {pair:?} crowd ({gap})");
        }
        assert!(
            labels.last().unwrap().text.ends_with(" s"),
            "the unit on the last"
        );
    }
}

#[test]
fn a_phone_timeline_shows_the_last_time() {
    // Studio as an element on a 360 px phone: 296 px, 272 inside its margins
    for width in [272.0f32, 300.0, 1280.0] {
        let rail = std::sync::Arc::new(std::sync::Mutex::new(egui::Rect::NOTHING));
        let into = rail.clone();
        let mut h = Harness::builder()
            .with_size([width, 90.0])
            .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
            .build_ui(move |ui| {
                let times: Vec<f64> = (0..16).map(f64::from).collect();
                let (mut current, mut playing, mut held, mut speed) = (0, false, false, 2.0);
                let (_, _, places) = voxstrata_ui::widgets::Timeline {
                    times: &times,
                    current: &mut current,
                    playing: &mut playing,
                    held: &mut held,
                    speed: &mut speed,
                    resident: &[],
                    coarse: &[],
                    unit: "",
                    pace: None,
                }
                .show_with_rail(ui);
                *into.lock().unwrap() = places[1];
            });
        h.run();
        assert!(
            h.query_by_label("0.0 / 15").is_some(),
            "at {width}: the time and the last time"
        );
        let rail = *rail.lock().unwrap();
        assert!(
            rail.width() >= 160.0,
            "at {width}: a rail of {}",
            rail.width()
        );
        assert!(rail.right() <= width + 0.5);
    }
}

/// The contrast ratio of two colours (WCAG).
fn contrast(a: [u8; 4], b: [u8; 4]) -> f32 {
    let l = |p: [u8; 4]| {
        let c = egui::Rgba::from(egui::Color32::from_rgb(p[0], p[1], p[2]));
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    let (x, y) = (l(a), l(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The pairs of single glyphs that `font` kerns, and how many pairs of classes.
fn kerning(font: &[u8]) -> (Vec<(u32, u32)>, usize) {
    use read_fonts::tables::gpos::{PairPos, PositionSubtables};
    use read_fonts::{FontRef, TableProvider};
    let gpos = FontRef::new(font).unwrap().gpos().unwrap();
    let (mut single, mut classes) = (Vec::new(), 0);
    for lookup in gpos.lookup_list().unwrap().lookups().iter() {
        let PositionSubtables::Pair(tables) = lookup.unwrap().subtables().unwrap() else {
            continue;
        };
        for table in tables.iter() {
            match table.unwrap() {
                PairPos::Format1(table) => {
                    let firsts = table.coverage().unwrap();
                    for (first, set) in firsts.iter().zip(table.pair_sets().iter()) {
                        for pair in set.unwrap().pair_value_records().iter() {
                            let second = pair.unwrap().second_glyph();
                            single.push((first.to_u32(), second.to_u32()));
                        }
                    }
                }
                PairPos::Format2(table) => {
                    for row in table.class1_records().iter() {
                        for pair in row.unwrap().class2_records().iter() {
                            let by = pair.unwrap().value_record1().x_advance();
                            classes += usize::from(by.is_some_and(|by| by != 0));
                        }
                    }
                }
                _ => panic!("a format of kerning that public_sans_spaces.py does not know"),
            }
        }
    }
    (single, classes)
}

#[test]
fn the_font_kerns_no_space_with_a_dash() {
    use read_fonts::{FontRef, TableProvider};
    let font = include_bytes!("../assets/fonts/public-sans-latin.ttf");
    let cmap = FontRef::new(font).unwrap().cmap().unwrap();
    let glyph = |c: char| cmap.map_codepoint(c).expect("a glyph").to_u32();
    let (single, classes) = kerning(font);
    let space = glyph(' ');
    for dash in ['-', '\u{ad}', '\u{2013}'] {
        let dash = glyph(dash);
        for pair in [(space, dash), (dash, space)] {
            assert!(
                !single.contains(&pair),
                "a new font: run assets/fonts/public_sans_spaces.py on it"
            );
        }
    }
    // and all the others are there, as the script counts them
    assert_eq!((single.len(), classes), (227, 557));
}

#[test]
fn a_space_beside_a_minus_or_a_dash_keeps_its_width() {
    let h = harness(ThemeKind::GraphiteDark);
    let width = |text: &str, weight: Option<f32>, size: f32| {
        let font = egui::FontId::proportional(size);
        let mut job =
            egui::text::LayoutJob::simple_singleline(text.to_owned(), font, egui::Color32::WHITE);
        if let Some(weight) = weight {
            for section in &mut job.sections {
                section.format.coords.push(b"wght", weight);
            }
        }
        h.ctx.fonts_mut(|f| f.layout_job(job)).size().x
    };
    // (large, where a rounded advance is small against the space)
    for weight in [None, Some(400.0), Some(600.0)] {
        let width = |text: &str| width(text, weight, 100.0);
        let space = width("n n") - width("nn");
        for dash in ["-", "\u{2013}"] {
            for with in [format!(" {dash}"), format!("{dash} ")] {
                let kept = width(&format!("n{with}n")) - width(&format!("n{}n", with.trim()));
                assert!(
                    kept > 0.9 * space,
                    "{with:?} at {weight:?}: {kept} of {space}"
                );
            }
        }
    }
}

#[test]
fn text_of_no_stated_weight_is_regular() {
    // the font file's own default is its thinnest
    let h = harness(ThemeKind::GraphiteDark);
    let width = |weight: Option<f32>| {
        let mut job = egui::text::LayoutJob::simple_singleline(
            "missing, not set".to_owned(),
            egui::FontId::proportional(100.0),
            egui::Color32::WHITE,
        );
        if let Some(weight) = weight {
            job.sections[0].format.coords.push(b"wght", weight);
        }
        h.ctx.fonts_mut(|f| f.layout_job(job)).size().x
    };
    let regular = width(Some(voxstrata_ui::weight::REGULAR));
    assert_eq!(width(None), regular);
    assert!(width(Some(voxstrata_ui::weight::SEMIBOLD)) > regular);
}

#[test]
fn warnings_read_as_small_text_on_every_surface_of_the_light_theme() {
    let p = voxstrata_ui::Theme::new(ThemeKind::GraphiteLight).palette;
    // a pill's own wash is over the panel
    let wash = |over: egui::Color32| over.lerp_to_gamma(p.warning, 0.14);
    for (name, surface) in [
        ("panel", p.panel),
        ("window", p.bg),
        ("raised", p.raised),
        ("control", p.control),
        ("pill", wash(p.panel)),
        ("pill on the window", wash(p.bg)),
    ] {
        let ratio = contrast(p.warning.to_array(), surface.to_array());
        println!("{name}: {ratio:.2}");
        assert!(ratio >= 4.5, "{name}: {ratio:.2}");
    }
}

#[test]
fn thumbs_and_a_disabled_primary_read_on_a_light_panel() {
    let mut h = Harness::builder()
        .with_size([320.0, 140.0])
        .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteLight))
        .wgpu()
        .build_ui(|ui| {
            let panel = voxstrata_ui::theme(ui.ctx()).palette.panel;
            ui.painter()
                .rect_filled(ui.ctx().content_rect(), 0.0, panel);
            let mut v = 0.0f32;
            voxstrata_ui::widgets::ValueSlider::new("Opacity", &mut v, 0.0..=1.0).show(ui);
            let mut off = false;
            voxstrata_ui::widgets::switch(ui, &mut off, "Bounds");
            ui.add_enabled_ui(false, |ui| {
                voxstrata_ui::widgets::primary_button(ui, "Run study");
            });
        });
    h.run();
    let picture = h.render().expect("a picture");
    let panel = voxstrata_ui::theme(&h.ctx).palette.panel.to_array();
    let ppp = h.ctx.pixels_per_point();
    let px = |x: f32, y: f32| picture.get_pixel((x * ppp) as u32, (y * ppp) as u32).0;
    // the most a region's pixels stand out from `against`
    let most = |r: egui::Rect, against: [u8; 4]| {
        let mut best = 1.0f32;
        let mut y = r.top();
        while y < r.bottom() {
            let mut x = r.left();
            while x < r.right() {
                best = best.max(contrast(px(x, y), against));
                x += 0.5;
            }
            y += 0.5;
        }
        best
    };
    // the slider's thumb at its start: its top edge, above the track
    let slider = h.get_by_role(Role::Slider).rect();
    let (x, cy) = (slider.left() + 7.0, slider.center().y);
    let top =
        egui::Rect::from_min_max(egui::pos2(x - 3.0, cy - 9.0), egui::pos2(x + 3.0, cy - 4.0));
    let edge = most(top, panel);
    assert!(
        edge >= 3.0,
        "the slider's thumb stands out from the panel: {edge}"
    );
    // the switch's thumb, off: its edge from its track
    let switch = h.get_by_role(Role::Switch).rect();
    let track = px(switch.left() + 2.0, switch.center().y);
    let thumb = egui::Rect::from_center_size(
        egui::pos2(switch.left() + 8.0, switch.center().y - 5.0),
        egui::vec2(6.0, 4.0),
    );
    let edge = most(thumb, track);
    assert!(
        edge >= 3.0,
        "the switch's thumb stands out from its track: {edge}"
    );
    // the disabled primary: its label reads on its fill
    let button = h.get_by_label("Run study").rect();
    let fill = px(button.left() + 3.0, button.center().y);
    let label = most(button.shrink2(egui::vec2(10.0, 6.0)), fill);
    assert!(
        label >= 4.5,
        "the disabled button's label on its fill: {label}"
    );
}

/// The ink of the text in `r` of `picture` (scale `ppp`): its pixels' luminance over the
/// darkest's, summed.
fn ink(picture: &image::RgbaImage, r: egui::Rect, ppp: f32) -> f32 {
    let pixels: Vec<f32> = (((r.left() * ppp) as u32)..((r.right() * ppp) as u32))
        .flat_map(|x| (((r.top() * ppp) as u32)..((r.bottom() * ppp) as u32)).map(move |y| (x, y)))
        .map(|(x, y)| luminance(picture.get_pixel(x, y).0))
        .collect();
    let floor = pixels.iter().copied().fold(f32::INFINITY, f32::min);
    pixels.iter().map(|l| l - floor).sum()
}

/// The text over a view whose ink is compared between the themes: what it is, and its words.
const OVER_VIEWS: [(&str, &str); 9] = [
    ("regular", "Opening glucose"),
    ("muted", "pressure"),
    ("semibold", "trees.terminals"),
    ("medium", "Cutaway"),
    ("strong mono", "792.5 Pa"),
    ("small", "Panel 1 glucose"),
    ("small muted", "log over 6 decades"),
    ("small mono", "100 \u{00b5}m"),
    ("caption muted", "glucose [mM]"),
];

/// The ink and the rect of each of [`OVER_VIEWS`] on an overlay over a view of `ground`, at
/// `ppp` pixels a point.
fn over_view_inks(kind: ThemeKind, ground: egui::Color32, ppp: f32) -> Vec<(f32, egui::Rect)> {
    use egui::RichText;
    let mut h = Harness::builder()
        .with_size([260.0, 320.0])
        .with_pixels_per_point(ppp)
        .with_context_setup(move |ctx| install(ctx, kind))
        .wgpu()
        .build_ui(move |ui| {
            let view = ui.max_rect();
            let scale = voxstrata_ui::theme(ui.ctx()).text;
            ui.painter().rect_filled(view, 0.0, ground);
            let corner = voxstrata_ui::widgets::Corner::TopLeft;
            voxstrata_ui::widgets::overlay(ui, view, corner, ui.scope_id().with("o"), |ui| {
                ui.vertical(|ui| {
                    for (what, words) in OVER_VIEWS {
                        let plain = RichText::new(words);
                        ui.label(match what {
                            "regular" => plain,
                            "muted" => plain.weak(),
                            "semibold" => text_in(ui, words, weight::SEMIBOLD),
                            "medium" => text_in(ui, words, weight::MEDIUM),
                            "strong mono" => plain.monospace().strong(),
                            "small" => plain.size(scale.small),
                            "small muted" => plain.weak().size(scale.small),
                            "small mono" => plain.monospace().size(scale.small),
                            _ => plain.weak().size(scale.caption),
                        });
                    }
                });
            });
        });
    h.run();
    let picture = h.render().expect("a picture");
    OVER_VIEWS
        .iter()
        .map(|(_, words)| {
            let rect = h.get_by_label(words).rect();
            (ink(&picture, rect, ppp), rect)
        })
        .collect()
}

#[test]
fn text_over_a_view_looks_the_same_in_both_themes() {
    // the views are dark in every theme, and so are the overlays on them: the same words have
    // the same strength there. egui makes the glyphs of a dark theme heavier (one setting for all
    // text of a theme), and the light theme takes a heavier weight of the font over the views,
    // whose letters are a little wider (the numbers' are not)
    let dark = voxstrata_ui::Theme::new(ThemeKind::GraphiteDark)
        .palette
        .view;
    let mut wrong = Vec::new();
    for (ground, at) in [(dark, "dark"), (egui::Color32::from_gray(235), "a slide")] {
        for ppp in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let of = |kind| over_view_inks(kind, ground, ppp);
            let (dark, light) = (of(ThemeKind::GraphiteDark), of(ThemeKind::GraphiteLight));
            for (((what, _), (a, ra)), (b, rb)) in OVER_VIEWS.iter().zip(dark).zip(light) {
                let (ratio, wider) = (b / a, rb.width() / ra.width());
                println!("{at} x{ppp} {what}: ink {ratio:.3}, width {wider:.4}");
                if !(0.93..=1.08).contains(&ratio) {
                    wrong.push(format!("{what} on {at} at {ppp}: ink {ratio:.3}"));
                }
                if (wider - 1.0).abs() > 0.04 || (ra.height() - rb.height()).abs() > 0.01 {
                    wrong.push(format!("{what} at {ppp}: {ra:?} and {rb:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "light against dark: {wrong:#?}");
}

#[test]
fn a_scroll_fade_leaves_the_scroll_bar_clear() {
    // rows past the bottom of a scroll area: the fade over the last one stops short of the
    // scroll bar's room on the right, where the bar is drawn over the rows as they are
    let mut h = Harness::builder()
        .with_size([200.0, 120.0])
        .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
        .wgpu()
        .build_ui(|ui| {
            let fill = voxstrata_ui::theme(ui.ctx()).palette.panel;
            ui.painter().rect_filled(ui.max_rect(), 0.0, fill);
            let output = egui::ScrollArea::vertical()
                .max_height(100.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for _ in 0..10 {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 24.0),
                            egui::Sense::hover(),
                        );
                        ui.painter()
                            .rect_filled(rect, 0.0, egui::Color32::from_rgb(200, 40, 40));
                    }
                });
            voxstrata_ui::widgets::scroll_fades(ui, &output, fill);
            ui.data_mut(|d| d.insert_temp(egui::Id::unique("area"), output.inner_rect));
        });
    h.run();
    let area: egui::Rect = h
        .ctx
        .data(|d| d.get_temp(egui::Id::unique("area")))
        .expect("the area");
    let picture = h.render().expect("a picture");
    let ppp = h.ctx.pixels_per_point();
    let y = ((area.bottom() - 1.0) * ppp) as u32;
    // the content under the fade: the panel's colour; under the bar's room: the row's red
    // (under the bar's own track)
    let at = |x: f32| picture.get_pixel((x * ppp) as u32, y).0;
    let content = at(area.left() + 20.0);
    let bar = at(area.right() - 1.0);
    assert!(content[0] < 100, "the last row faded: {content:?}");
    assert!(
        bar[0] > 90,
        "the scroll bar's room clear of the fade: {bar:?}"
    );
}

#[test]
fn a_disabled_play_button_reads_on_a_light_panel() {
    // a run's time bar before its store opens is disabled: its play button is a quiet control
    // whose icon reads on it, not a faded accent
    let place = std::sync::Arc::new(std::sync::Mutex::new(egui::Rect::NOTHING));
    let seen = place.clone();
    let mut h = Harness::builder()
        .with_size([390.0, 80.0])
        .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteLight))
        .wgpu()
        .build_ui(move |ui| {
            let panel = voxstrata_ui::theme(ui.ctx()).palette.panel;
            ui.painter()
                .rect_filled(ui.ctx().content_rect(), 0.0, panel);
            let times = [0.0, 300.0, 600.0];
            let (mut current, mut playing, mut held, mut speed) = (0, false, false, 2.0);
            ui.add_enabled_ui(false, |ui| {
                let (_, _, places) = voxstrata_ui::widgets::Timeline {
                    times: &times,
                    current: &mut current,
                    playing: &mut playing,
                    held: &mut held,
                    speed: &mut speed,
                    resident: &[],
                    coarse: &[],
                    unit: "s",
                    pace: None,
                }
                .show_with_rail(ui);
                *seen.lock().unwrap() = places[0];
            });
        });
    h.run();
    let play = *place.lock().unwrap();
    let picture = h.render().expect("a picture");
    let ppp = h.ctx.pixels_per_point();
    let px = |x: f32, y: f32| picture.get_pixel((x * ppp) as u32, (y * ppp) as u32).0;
    // the button's fill beside its icon, and the icon's most contrast on it
    let fill = px(play.left() + 4.0, play.center().y);
    let mut icon = 1.0f32;
    let mut y = play.center().y - 5.0;
    while y < play.center().y + 5.0 {
        let mut x = play.center().x - 5.0;
        while x < play.center().x + 5.0 {
            icon = icon.max(contrast(px(x, y), fill));
            x += 0.5;
        }
        y += 0.5;
    }
    assert!(icon >= 3.0, "the play icon on its fill: {icon}");
}

#[test]
fn a_switch_that_is_off_is_seen_on_the_grounds_of_the_light_theme() {
    // its track is as light as the ground it lies on: its edge is what is seen of it
    for ground in [0, 1] {
        let place = std::sync::Arc::new(std::sync::Mutex::new(egui::Rect::NOTHING));
        let seen = place.clone();
        let mut h = Harness::builder()
            .with_size([120.0, 40.0])
            .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteLight))
            .wgpu()
            .build_ui(move |ui| {
                let p = voxstrata_ui::theme(ui.ctx()).palette;
                let fill = [p.panel, p.bg][ground];
                ui.painter().rect_filled(ui.ctx().content_rect(), 0.0, fill);
                let mut on = false;
                *seen.lock().unwrap() = voxstrata_ui::widgets::switch(ui, &mut on, "off").rect;
            });
        h.run();
        let track = *place.lock().unwrap();
        let picture = h.render().expect("a picture");
        let ppp = h.ctx.pixels_per_point();
        let px = |x: f32, y: f32| picture.get_pixel((x * ppp) as u32, (y * ppp) as u32).0;
        let around = px(track.right() + 6.0, track.center().y);
        // the upper edge, right of the knob, where the track is straight
        let x = track.right() - 9.0;
        let mut edge = 1.0f32;
        let mut y = track.top() - 1.0;
        while y < track.top() + 2.0 {
            edge = edge.max(contrast(px(x, y), around));
            y += 0.25;
        }
        assert!(
            edge >= 3.0,
            "ground {ground}: the edge of the track: {edge}"
        );
    }
}

#[test]
fn timeline_labels_keep_apart_where_the_first_is_wide() {
    // a run which starts late: five digits a label, the first held at the rail's left end
    let times: Vec<f64> = (0..40).map(|k| 10_000.0 + 100.0 * f64::from(k)).collect();
    let width_of = |t: &str| 7.0 * t.chars().count() as f32;
    for rail in [300.0, 420.0, 640.0, 900.0, 1400.0] {
        let labels = voxstrata_ui::widgets::time_labels(&times, "s", rail, &width_of);
        for pair in labels.windows(2) {
            assert!(
                pair[1].left >= pair[0].left + pair[0].width + 16.0 - 1e-3,
                "at {rail}: {:?} and {:?} apart",
                pair[0],
                pair[1]
            );
        }
    }
}

/// Draws `content` alone.
fn alone(size: [f32; 2], content: impl FnMut(&mut egui::Ui) + 'static) -> Harness<'static> {
    let mut h = Harness::builder()
        .with_size(size)
        .with_context_setup(|ctx| install(ctx, ThemeKind::GraphiteDark))
        .wgpu()
        .build_ui(content);
    h.run();
    h
}

#[test]
fn a_list_row_says_its_messages_and_shows_the_focus() {
    use egui_kittest::kittest::NodeT;
    use voxstrata_ui::widgets::ListRow;
    let mut h = alone([240.0, 40.0], |ui| {
        ListRow::new("Cells").messages(2, 1).show(ui);
    });
    let row = h.get_by_role_and_label(Role::ListItem, "Cells");
    let said = row.accesskit_node().description();
    assert_eq!(said.as_deref(), Some("2 errors, 1 warning"));
    let before = h.render().unwrap();
    h.get_by_role_and_label(Role::ListItem, "Cells").focus();
    h.run();
    assert!(before != h.render().unwrap(), "the focus is not shown");
}

#[test]
fn a_message_is_a_button_that_grows_with_its_text() {
    use voxstrata_ui::widgets::{MessageKind, message_row};
    let long = "The boundary names no tag. The scene has x_min, x_max, y_min. ".repeat(6);
    let h = alone([400.0, 400.0], move |ui| {
        message_row(ui, MessageKind::Error, "Field S", "It is wrong.");
        message_row(ui, MessageKind::Warning, "Perfusion", &long);
    });
    let short = h.get_by_role_and_label(Role::Button, "Error, Field S: It is wrong.");
    let long = h.get_by(|n| {
        n.label()
            .is_some_and(|l| l.starts_with("Warning, Perfusion: "))
    });
    assert!(long.rect().height() > short.rect().height() + 30.0);
    assert!(long.rect().top() >= short.rect().bottom());
    assert!(long.rect().right() <= 400.0);
}

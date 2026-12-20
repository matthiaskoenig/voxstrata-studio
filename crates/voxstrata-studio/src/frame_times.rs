//! The Frame time pane: the time each frame took against the 60 fps line, the last frame's in
//! its header. Its axis has room above the longest frame shown, up to a ceiling: a frame past it
//! is drawn capped at the top (a marker pointing up), never at the plot's edge. Its header shows
//! the title, the last frame's time and the legend as far as they fit, in that order.

use egui::{Stroke, Ui, vec2};
use voxstrata_ui::{text, theme_in, weight};

/// The least top of the plot's axis, ms: the 60 fps line and a little above.
pub const TOP_LEAST_MS: f64 = 20.0;

/// The most top of the plot's axis, ms: a frame which took longer is drawn at the top, capped.
pub const CEILING_MS: f64 = 1000.0;

/// The room above the longest frame, a share of it.
const ROOM: f64 = 0.1;

/// The plot's room above its axis's top, a share of it.
const HEADROOM: f64 = 0.06;

/// The top of the plot's axis for `samples` (ms): a round number (1, 2, 3 or 5 times a power of
/// ten) with room above the longest, between [`TOP_LEAST_MS`] and [`CEILING_MS`].
pub fn axis_top(samples: &[f32]) -> f64 {
    let longest = samples.iter().copied().fold(0.0f32, f32::max);
    let wanted = f64::from(longest) * (1.0 + ROOM);
    if wanted <= TOP_LEAST_MS {
        return TOP_LEAST_MS;
    }
    let power = 10f64.powf(wanted.log10().floor());
    let round = [1.0, 2.0, 3.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * power)
        .find(|&r| r >= wanted)
        .unwrap_or(10.0 * power);
    round.min(CEILING_MS)
}

/// The pane in `ui`: the frames' times `samples` (ms, oldest first) of at most `capacity`. The
/// top of the plot's axis as drawn, ms.
pub fn show(ui: &mut Ui, samples: &[f32], capacity: usize) -> f64 {
    let t = theme_in(ui);
    let p = t.palette;
    header(ui, samples.last().copied());
    let top = axis_top(samples);
    let capped = |ms: f32| f64::from(ms).min(top);
    let line: egui_plot::PlotPoints = samples
        .iter()
        .enumerate()
        .map(|(i, &ms)| [i as f64, capped(ms)])
        .collect();
    // past the ceiling: a marker pointing up, inside the plot
    let over: egui_plot::PlotPoints = samples
        .iter()
        .enumerate()
        .filter(|&(_, &ms)| f64::from(ms) > top)
        .map(|(i, _)| [i as f64, top])
        .collect();
    let last: Option<egui_plot::PlotPoints> = samples
        .last()
        .map(|&ms| vec![[samples.len() as f64 - 1.0, capped(ms)]].into());
    egui_plot::Plot::new("frame-times")
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .show_background(false)
        .show_grid([false, true])
        // a little above the top, for its gridline's label and the capped frames' markers
        .default_y_bounds(0.0, top * (1.0 + HEADROOM))
        .default_x_bounds(0.0, capacity as f64)
        .y_axis_min_width(28.0)
        .show_x(false)
        .show_axes([false, true])
        .y_axis_formatter(|m, _| format!("{:.0}", m.value))
        .show(ui, |plot| {
            // the plot keeps its bounds from frame to frame: they follow the frames shown
            plot.set_plot_bounds_x(0.0..=capacity as f64);
            plot.set_plot_bounds_y(0.0..=top * (1.0 + HEADROOM));
            plot.hline(
                egui_plot::HLine::new("60 fps", 1000.0 / 60.0)
                    .color(p.muted)
                    .style(egui_plot::LineStyle::dashed_dense()),
            );
            plot.line(
                egui_plot::Line::new("frame time", line)
                    .color(p.accent)
                    .width(1.5),
            );
            plot.points(
                egui_plot::Points::new("past the axis", over)
                    .shape(egui_plot::MarkerShape::Up)
                    .filled(true)
                    .radius(3.5)
                    .color(p.accent),
            );
            // the last frame (the header's), alone at first
            if let Some(last) = last {
                plot.points(
                    egui_plot::Points::new("last frame", last)
                        .filled(true)
                        .radius(2.0)
                        .color(p.accent),
                );
            }
        })
        .transform
        .bounds()
        .max()[1]
}

/// The header: the title, the last frame's time `last` (ms) and the 60 fps legend, as far as
/// they fit in that order.
fn header(ui: &mut Ui, last: Option<f32>) {
    let t = theme_in(ui);
    let p = t.palette;
    let galley = |ui: &Ui, rich: egui::RichText| {
        egui::WidgetText::from(rich).into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::FontSelection::Default,
        )
    };
    let title = galley(ui, text("Frame time", weight::SEMIBOLD));
    let value = last.map(|ms| {
        galley(
            ui,
            egui::RichText::new(format!("{ms:.1} ms"))
                .monospace()
                .color(p.muted),
        )
    });
    let legend = galley(
        ui,
        egui::RichText::new("60 fps")
            .color(p.muted)
            .size(t.text.small),
    );
    let (room, gap) = (ui.available_width(), ui.spacing().item_spacing.x);
    let swatch = 14.0;
    let mut used = title.size().x;
    let value = value.filter(|v| used + gap + v.size().x <= room);
    if let Some(v) = &value {
        used += gap + v.size().x;
    }
    let legend = Some(legend).filter(|l| used + gap + swatch + gap + l.size().x <= room);
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(title).truncate());
        if let Some(v) = value {
            ui.label(v);
        }
        if let Some(l) = legend {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(l);
                let (r, _) = ui.allocate_exact_size(vec2(swatch, 8.0), egui::Sense::hover());
                ui.painter()
                    .hline(r.x_range(), r.center().y, Stroke::new(1.0, p.muted));
            });
        }
    });
}

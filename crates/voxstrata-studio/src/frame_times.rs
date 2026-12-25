//! The Frame time pane: the time each frame took against the 60 fps line, the last frame's in
//! its header. Its axis has room above the longest frame shown, up to a ceiling: a frame past it
//! is drawn capped at the top (a marker pointing up), never at the plot's edge; the first
//! frame's marker is drawn whole, with room beside it. Its header shows the title, the last
//! frame's time and the legend as far as they fit, in that order. Its axis is labelled in round
//! steps, a few labels apart by room enough to read them, its 0 with its grid line a little above
//! the plot's bottom edge.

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

/// The plot's room under its axis' 0, points: half the label's height and a little, so that the
/// 0 has its grid line and its label whole inside the plot.
pub const FOOT: f64 = 8.0;

/// The most labels on the plot's axis, 0 among them.
pub const MOST_LABELS: usize = 5;

/// The least room between two labels of the plot's axis, points (where egui_plot draws them at
/// full strength).
pub const LABEL_ROOM: f64 = 30.0;

/// The step between the labels of an axis to `top` (ms) drawn `height` points tall: the least
/// round number (1, 2 or 5 times a power of ten) giving at most [`MOST_LABELS`] labels from 0 to
/// the top, [`LABEL_ROOM`] apart.
pub fn axis_step(top: f64, height: f64) -> f64 {
    let least = (top / (MOST_LABELS - 1) as f64).max(LABEL_ROOM * top / height.max(1.0));
    let power = 10f64.powf(least.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * power)
        .find(|&r| r >= least * (1.0 - 1e-9))
        .unwrap_or(10.0 * power)
}

/// The radius of the largest marker of a frame (one past the axis's top), points.
pub const MARKER_RADIUS: f32 = 3.5;

/// The plot as drawn: the top of its axis and its labels, ms; where it is and where its first
/// frame is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Drawn {
    /// The top of the axis, ms.
    pub top: f64,
    /// The values labelled on the axis, ms, from 0 up.
    pub labels: Vec<f64>,
    /// The plot's area, points.
    pub frame: egui::Rect,
    /// Where the first frame is drawn, points (none: no frame).
    pub first: Option<egui::Pos2>,
    /// Where the axis' 0 is drawn (its height in the window), points.
    pub zero: f32,
}

impl Default for Drawn {
    fn default() -> Drawn {
        Drawn {
            top: 0.0,
            labels: Vec::new(),
            frame: egui::Rect::NOTHING,
            first: None,
            zero: 0.0,
        }
    }
}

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
/// plot as drawn.
pub fn show(ui: &mut Ui, samples: &[f32], capacity: usize) -> Drawn {
    let t = theme_in(ui);
    let p = t.palette;
    header(ui, samples.last().copied());
    let top = axis_top(samples);
    // the plot fills the rest of the pane
    let height = (f64::from(ui.available_height()) - FOOT).max(1.0);
    let step = axis_step(top * (1.0 + HEADROOM), height);
    let labels: Vec<f64> = (0..)
        .map(|i| f64::from(i) * step)
        .take_while(|&v| v <= top * (1.0 + HEADROOM))
        .collect();
    let marks: Vec<egui_plot::GridMark> = labels
        .iter()
        .map(|&value| egui_plot::GridMark {
            value,
            step_size: step,
        })
        .collect();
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
    let shown = egui_plot::Plot::new("frame-times")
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
        // a few round steps, not a label a millisecond on a tall pane
        .y_grid_spacer(move |_| marks.clone())
        .show(ui, |plot| {
            // the plot keeps its bounds from frame to frame: they follow the frames shown,
            // with room beside them for a marker's radius (the first frame's drawn whole)
            let width = f64::from(plot.transform().frame().width());
            let room = f64::from(MARKER_RADIUS) + 1.0;
            let side = capacity as f64 * room / (width - 2.0 * room).max(1.0);
            plot.set_plot_bounds_x(-side..=capacity as f64 + side);
            // (the 0 above the plot's bottom edge by its foot)
            let high = top * (1.0 + HEADROOM);
            let height = f64::from(plot.transform().frame().height());
            let foot = high * FOOT / (height - FOOT).max(1.0);
            plot.set_plot_bounds_y(-foot..=high);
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
                    .radius(MARKER_RADIUS)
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
        });
    Drawn {
        top: shown.transform.bounds().max()[1],
        labels,
        frame: *shown.transform.frame(),
        first: samples.first().map(|&ms| {
            shown
                .transform
                .position_from_point(&egui_plot::PlotPoint::new(0.0, capped(ms)))
        }),
        zero: shown
            .transform
            .position_from_point(&egui_plot::PlotPoint::new(0.0, 0.0))
            .y,
    }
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

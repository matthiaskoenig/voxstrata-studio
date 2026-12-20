//! The window's probe, pinned points and time courses: picks under the pointer and at clicks,
//! the readout of the probe, the points' markers in every panel, and the courses' pane.

use egui::{Pos2, Rect, Response, RichText, Stroke, Ui};
use glam::Vec3;
use voxstrata_data::volume::BrickSource;
use voxstrata_render::{Camera, Hit, LayerId};
use voxstrata_ui::widgets::icon_button;
use voxstrata_ui::{icons, text, theme_in, weight};

use super::Studio;
use crate::pins::{self, MARKER_RADIUS, PinRefused, Pins};
use crate::probe::{Aim, ProbeReading, value_text};

/// A pick of a panel on its way: the panel, what it picks and the pick.
pub(super) struct PendingPick {
    panel: usize,
    aim: Aim,
    pick: crate::stage::PendingPick,
}

/// A click waiting for the double click which would make it a reset, then a pick.
pub(super) struct PendingClick {
    panel: usize,
    aim: Aim,
    pixel: [u32; 2],
    among: Option<Vec<LayerId>>,
    at: f64,
}

/// The window's points: the probe, the pins, their courses and the picks on their way.
#[derive(Default)]
pub(super) struct Points {
    pub(super) probe: crate::probe::Probe,
    /// The last pick of the probe: its panel, what it picks and what it found.
    probe_hit: Option<(usize, Aim, Option<Hit>)>,
    /// What the probe says, and of which panel.
    pub(super) reading: Option<(usize, ProbeReading)>,
    pub(super) pins: Pins,
    pub(super) courses: crate::courses::Courses,
    pub(super) lanes: Vec<crate::courses::Lane>,
    hover: Option<PendingPick>,
    /// The panel and pixel the probe last picked at.
    last_hover: Option<(usize, [u32; 2])>,
    click: Option<PendingClick>,
    click_pick: Option<PendingPick>,
    /// The point hovered or focused in the legend.
    pub(super) highlighted: Option<u8>,
    /// Whether the courses' failure was told.
    failure_told: bool,
}

impl Points {
    /// Whether picks or reads are running.
    /// What keeps the points busy (for a test that waited too long).
    pub(super) fn report(&self) -> String {
        format!(
            "hover {}, click {}, click pick {}, probe busy {}, probe loading {}, courses {}",
            self.hover.is_some(),
            self.click.is_some(),
            self.click_pick.is_some(),
            self.probe.busy(),
            self.probe.loading(),
            self.courses.busy()
        )
    }

    pub(super) fn busy(&self) -> bool {
        self.hover.is_some()
            || self.click.is_some()
            || self.click_pick.is_some()
            || self.probe.busy()
            || self.probe.loading()
            || self.courses.busy()
    }
}

/// Where world point `p` lies on the picture `rect` of a view of `camera`; none behind it.
pub(super) fn project(camera: &Camera, rect: Rect, p: [f64; 3]) -> Option<Pos2> {
    let aspect = rect.width() / rect.height().max(1.0);
    let clip = camera.view_proj(aspect) * Vec3::from(p.map(|c| c as f32)).extend(1.0);
    if clip.w <= 0.0 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    Some(Pos2::new(
        rect.min.x + (ndc.x + 1.0) * 0.5 * rect.width(),
        rect.min.y + (1.0 - ndc.y) * 0.5 * rect.height(),
    ))
}

impl Studio {
    /// The variables the panels show and their sources, each once.
    pub(super) fn probe_sources(&self) -> Vec<(String, std::sync::Arc<dyn BrickSource>)> {
        let mut out: Vec<(String, std::sync::Arc<dyn BrickSource>)> = Vec::new();
        for panel in &self.doc.panels {
            if out.iter().any(|(n, _)| *n == panel.variable) {
                continue;
            }
            if let Some(source) = self.presenter.source(&panel.variable) {
                out.push((panel.variable.clone(), source.clone()));
            }
        }
        out
    }

    /// Take the picks and reads that arrived; start the click's pick once no double click
    /// followed; read the courses on.
    pub(super) fn update_points(&mut self, ctx: &egui::Context) {
        let sources = self.probe_sources();
        let time = self.time as u32;
        let points = &mut self.points;
        if let Some(pending) = &mut points.hover
            && let Some(hit) = pending.pick.try_get()
        {
            points.probe_hit = Some((pending.panel, pending.aim, hit));
            points.hover = None;
        }
        // the probe's reading, again each frame: a value that arrived, a new time
        points.reading = match points.probe_hit {
            Some((panel, aim, hit)) => points
                .probe
                .at(hit, aim, &sources, time)
                .map(|r| (panel, r)),
            None => {
                points.probe.leave();
                None
            }
        };
        let now = ctx.input(|i| i.time);
        let delay = ctx.options(|o| o.input_options.max_double_click_delay);
        if let Some(click) = points.click.take() {
            if now - click.at >= delay {
                let id = voxstrata_doc::present::Presenter::view_id(click.panel);
                let pick = self.stage.pick(id, click.pixel, click.among.as_deref());
                self.points.click_pick = Some(PendingPick {
                    panel: click.panel,
                    aim: click.aim,
                    pick,
                });
            } else {
                self.points.click = Some(click);
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(delay));
            }
        }
        let points = &mut self.points;
        if let Some(pending) = &mut points.click_pick
            && let Some(hit) = pending.pick.try_get()
        {
            let aim = pending.aim;
            points.click_pick = None;
            let result = match hit {
                Some(hit) => points
                    .pins
                    .add(hit.position.to_array().map(f64::from))
                    .map(|_| ()),
                None if aim == Aim::Surfaces => Err(PinRefused::NoSurface),
                None => Err(PinRefused::OffTheGrid),
            };
            if let Err(why) = result {
                self.toasts.add(
                    ctx,
                    voxstrata_ui::widgets::ToastKind::Warning,
                    why.text(),
                    4.0,
                );
            }
        }
        let points = &mut self.points;
        points.lanes = points.courses.poll(&points.pins, &sources, time);
        match points.courses.failure() {
            Some(why) if !points.failure_told => {
                points.failure_told = true;
                let why = why.to_owned();
                self.toasts
                    .add(ctx, voxstrata_ui::widgets::ToastKind::Error, why, 6.0);
            }
            None => self.points.failure_told = false,
            _ => {}
        }
    }

    /// The pointer's part on panel `index`'s picture `rect`: a pick under it for the probe (at a
    /// new pixel, or a new picture), a click pinning a point or removing the one whose marker it
    /// hit, a double click cancelling the click (it resets the view).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn point_input(
        &mut self,
        ui: &Ui,
        index: usize,
        response: &Response,
        aim: Aim,
        among: Option<Vec<LayerId>>,
        redrawn: bool,
        markers: &[(u8, Pos2)],
    ) {
        let rect = response.rect;
        let pixel = |pos: Pos2| {
            rect.contains(pos).then(|| {
                let d = (pos - rect.min) * ui.pixels_per_point();
                [d.x.max(0.0) as u32, d.y.max(0.0) as u32]
            })
        };
        let id = voxstrata_doc::present::Presenter::view_id(index);
        let points = &mut self.points;
        match response.hover_pos().and_then(pixel) {
            Some(px) => {
                let moved = points.last_hover != Some((index, px));
                if (moved || redrawn) && points.hover.is_none() {
                    points.last_hover = Some((index, px));
                    let pick = self.stage.pick(id, px, among.as_deref());
                    self.points.hover = Some(PendingPick {
                        panel: index,
                        aim,
                        pick,
                    });
                }
            }
            None => {
                if points.last_hover.is_some_and(|(p, _)| p == index) {
                    points.last_hover = None;
                    points.probe_hit = None;
                    points.reading = None;
                }
            }
        }
        let points = &mut self.points;
        if response.double_clicked() {
            points.click = None;
            return;
        }
        if response.clicked()
            && !response.dragged()
            && let Some(pos) = response.interact_pointer_pos()
        {
            // a click on a marker removes its point
            if let Some(&(number, _)) = markers
                .iter()
                .find(|(_, at)| at.distance(pos) <= MARKER_RADIUS + 1.0)
            {
                points.pins.remove(number);
                points.click = None;
                return;
            }
            if let Some(px) = pixel(pos) {
                points.click = Some(PendingClick {
                    panel: index,
                    aim,
                    pixel: px,
                    among,
                    at: ui.input(|i| i.time),
                });
            }
        }
    }

    /// The points' markers on panel `index` (its picture `rect` of a view of `camera`): hollow
    /// where off the slice `plane` (axis, position) shows; the probed point where another panel
    /// probes. Their numbers and places.
    pub(super) fn draw_markers(
        &self,
        ui: &Ui,
        index: usize,
        rect: Rect,
        camera: &Camera,
        plane: Option<(usize, f64)>,
    ) -> Vec<(u8, Pos2)> {
        let t = theme_in(ui);
        let dark = t.is_dark();
        let painter = ui.painter_at(rect);
        let half = 0.5 * f64::from(self.grid.voxel_size);
        let mut out = Vec::new();
        for pin in self.points.pins.iter() {
            let Some(at) = project(camera, rect, pin.at) else {
                continue;
            };
            if !rect.expand(MARKER_RADIUS).contains(at) {
                continue;
            }
            let hollow =
                plane.is_some_and(|(axis, position)| (pin.at[axis] - position).abs() > half);
            let colour = Pins::colour(pin.number, dark);
            if self.points.highlighted == Some(pin.number) {
                painter.circle_stroke(at, MARKER_RADIUS + 3.0, Stroke::new(2.0, t.palette.text));
            }
            pins::marker(&painter, at, pin.number, colour, hollow);
            out.push((pin.number, at));
        }
        if let Some((panel, ProbeReading::Value { position_um, .. })) = &self.points.reading
            && *panel != index
            && let Some(at) = project(camera, rect, *position_um)
        {
            painter.circle_stroke(at, 5.0, Stroke::new(1.5, t.palette.text));
            painter.circle_stroke(
                at,
                6.5,
                Stroke::new(1.0, egui::Color32::from_black_alpha(160)),
            );
        }
        out
    }

    /// Whether the probe reads on panel `index` (its readout shown there).
    pub(super) fn reads_on(&self, index: usize) -> bool {
        self.points
            .reading
            .as_ref()
            .is_some_and(|(panel, _)| *panel == index)
    }

    /// The probe's readout over panel `index`, where it probes.
    pub(super) fn probe_readout(&self, ui: &mut Ui, index: usize) {
        let Some((panel, reading)) = &self.points.reading else {
            return;
        };
        if *panel != index {
            return;
        }
        let t = theme_in(ui);
        match reading {
            ProbeReading::Value {
                per_panel,
                level,
                position_um,
            } => {
                let resampled = self.presenter.draws_resampled(&self.doc, index);
                let loading = self.points.probe.loading();
                for (name, value) in per_panel {
                    let units = self
                        .presenter
                        .source(name)
                        .map(|s| s.units())
                        .unwrap_or_default();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).weak());
                        let shown = if loading && value.is_none() {
                            "\u{2026}".to_owned()
                        } else {
                            value_text(*value, &units)
                        };
                        ui.label(RichText::new(shown).monospace().strong());
                    });
                }
                let [x, y, z] = position_um.map(|c| voxstrata_doc::format::format_number(c, 3));
                ui.label(
                    RichText::new(format!(
                        "{x}, {y}, {z} \u{00b5}m \u{00b7} {}",
                        ProbeReading::level_text(*level, resampled)
                    ))
                    .size(t.text.small)
                    .weak(),
                );
            }
            other => {
                if let Some(said) = other.text() {
                    ui.label(RichText::new(said).weak());
                }
            }
        }
    }

    /// The pane of the points' time courses: a lane per variable, a line per point in its colour,
    /// the time shown marked; the loading or the level under it; the legend beside it.
    pub(super) fn courses_ui(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect(
            rect,
            t.radii.control,
            p.panel,
            Stroke::new(1.0, p.line),
            egui::StrokeKind::Inside,
        );
        let inner = rect.shrink(8.0);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        let ui = &mut ui;
        let points = &mut self.points;
        ui.horizontal(|ui| {
            ui.label(text("Time courses", weight::SEMIBOLD));
            let said = points
                .courses
                .status()
                .or_else(|| points.courses.level_text());
            if let Some(said) = said.filter(|_| !points.pins.is_empty()) {
                ui.label(RichText::new(said).color(p.muted).size(t.text.small));
            }
            if !points.pins.is_empty() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, icons::TRASH, "Clear the pinned points", None).clicked() {
                        points.pins.clear();
                    }
                });
            }
        });
        if points.pins.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Click a point of a view to pin it, up to 8: its time course shows here.",
                )
                .color(p.muted),
            );
            return;
        }
        let dark = t.is_dark();
        let unit = voxstrata_doc::format::time_unit(&self.times);
        let shown = self.times.get(self.time).copied().unwrap_or(0.0) / unit.seconds;
        let legend_width = 210.0;
        let avail = ui.available_size();
        ui.horizontal_top(|ui| {
            let plot_width = (avail.x - legend_width - 8.0).max(120.0);
            ui.vertical(|ui| {
                ui.set_width(plot_width);
                let lanes = points.lanes.len().max(1);
                let height = ((avail.y - 4.0) / lanes as f32).max(40.0);
                for (i, lane) in points.lanes.iter().enumerate() {
                    let name = if lane.units.is_empty() {
                        lane.variable.clone()
                    } else {
                        format!(
                            "{} ({})",
                            lane.variable,
                            voxstrata_doc::format::display_units(&lane.units)
                        )
                    };
                    egui_plot::Plot::new(("course", i))
                        .height(height)
                        .width(plot_width)
                        .allow_drag(false)
                        .allow_zoom(false)
                        .allow_scroll(false)
                        .allow_boxed_zoom(false)
                        .show_background(false)
                        .show_grid([false, true])
                        .custom_x_axes(vec![
                            egui_plot::AxisHints::new_x()
                                .label(if i + 1 == lanes { unit.name } else { "" })
                                .formatter(|m, _| axis_label(m.value))
                                .label_spacing(28.0..=48.0),
                        ])
                        .custom_y_axes(vec![
                            egui_plot::AxisHints::new_y()
                                .label(name)
                                .formatter(|m, _| axis_label(m.value))
                                .min_thickness(48.0)
                                .label_spacing(16.0..=28.0),
                        ])
                        .show(ui, |plot| {
                            plot.vline(egui_plot::VLine::new("time shown", shown).color(p.muted));
                            for line in &lane.lines {
                                let colour = Pins::colour(line.pin, dark);
                                let width = if points.highlighted == Some(line.pin) {
                                    2.5
                                } else {
                                    1.5
                                };
                                // a gap where there is no value
                                let mut run: Vec<[f64; 2]> = Vec::new();
                                let mut runs = Vec::new();
                                for (k, v) in line.values.iter().enumerate() {
                                    match (v, lane.times.get(k)) {
                                        (Some(v), Some(&t)) => {
                                            run.push([t / unit.seconds, f64::from(*v)]);
                                        }
                                        _ => runs.push(std::mem::take(&mut run)),
                                    }
                                }
                                runs.push(run);
                                for run in runs.into_iter().filter(|r| !r.is_empty()) {
                                    let name = format!("point {}", line.pin);
                                    if run.len() == 1 {
                                        plot.points(
                                            egui_plot::Points::new(name, run)
                                                .color(colour)
                                                .radius(2.0),
                                        );
                                    } else {
                                        plot.line(
                                            egui_plot::Line::new(name, run)
                                                .color(colour)
                                                .width(width),
                                        );
                                    }
                                }
                            }
                        });
                }
            });
            ui.vertical(|ui| {
                ui.set_width(legend_width);
                egui::ScrollArea::vertical()
                    .id_salt("pin-legend")
                    .show(ui, |ui| {
                        points.highlighted = pins::legend(ui, &mut points.pins);
                    });
            });
        });
    }
}

/// A label of a plot's axis: 3 significant digits without trailing zeros (0, 0.5, 1.25e−3).
pub(crate) fn axis_label(v: f64) -> String {
    if v.abs() < 1e-12 {
        return "0".to_owned();
    }
    let text = voxstrata_doc::format::format_number(v, 3);
    let (number, exponent) = match text.split_once('e') {
        Some((n, e)) => (n.to_owned(), format!("e{e}")),
        None => (text, String::new()),
    };
    let number = if number.contains('.') {
        number
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        number
    };
    format!("{number}{exponent}")
}

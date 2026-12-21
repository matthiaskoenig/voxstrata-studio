//! The window's probe, pinned points and time courses: picks under the pointer and at clicks,
//! the readout of the probe (and with the pointer away, the perfusion at the point highlighted
//! in the legend), the points' markers in every panel (hollow off the slice, faded in the part
//! a clip cuts away), the points of a link, and the courses' pane.

use egui::{Pos2, Rect, Response, RichText, Stroke, Ui};
use glam::Vec3;
use voxstrata_data::mesh::MeshVarKind;
use voxstrata_doc::present::PointsWant;
use voxstrata_render::{Camera, Clip, Hit, LayerId};
use voxstrata_ui::widgets::{ToastKind, icon_button};
use voxstrata_ui::{icons, text, theme_in, weight};

use super::Studio;
use crate::pins::{self, MARKER_RADIUS, MAX_PINS, PinRefused, Pins};
use crate::probe::{
    Aim, BrickFlow, FlowAt, MeshPoints, MeshProbeVar, NOT_READ, ProbeReading, ProbeValue, Readable,
    value_text,
};

/// The vessel under the pointer: its tree's letter and its radius (um).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct VesselAt {
    pub(super) tree: String,
    pub(super) radius: f64,
}

/// The points of a link being located on the mesh: each with what the link wrote.
type LinkPoints = Vec<(String, [f64; 3])>;

/// The opacity of the marker of a point in the part a clip cuts away.
const FADED: f32 = 0.35;

/// A marker drawn on a panel: its point's number, where, and whether it is hollow (off the
/// slice shown) or faded (in the part a clip cuts away).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marker {
    /// The point's number.
    pub number: u8,
    /// Where it is drawn.
    pub at: Pos2,
    /// Off the slice shown.
    pub hollow: bool,
    /// In the part a clip cuts away.
    pub faded: bool,
}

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
    /// The point the probe reads the perfusion of while the pointer is away (the one
    /// highlighted in the legend).
    pub(super) at_pin: Option<u8>,
    /// The vessel under the pointer, where the panel probed draws the trees (none there: no
    /// vessel rows).
    pub(super) vessel: Option<Option<VesselAt>>,
    /// What the probe and the courses read, as of this frame ([`Studio::readable`]).
    readable: Option<Readable>,
    /// The layers of the trees' tubes in the scene: a pick on one is of a vessel.
    pub(super) tube_layers: Vec<LayerId>,
    /// Whether the panel probed draws the trees.
    vessels_probed: bool,
    /// The points of a link being located on the mesh.
    link: crate::reads::Reads<(LinkPoints, Result<Vec<bool>, String>)>,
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
        self.link.in_flight() > 0
            || self.hover.is_some()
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
    /// The variables the panels show, each once.
    fn shown_variables(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for panel in &self.doc.panels {
            if !out.contains(&panel.variable) {
                out.push(panel.variable.clone());
            }
        }
        out
    }

    /// What the probe and the courses read: the variables the panels show, each once, and the
    /// store's perfusion. Of a mesh, read where the mesh is held (nothing in a page whose mesh
    /// worker did not start).
    pub(super) fn readable(&self) -> Readable {
        let names = self.shown_variables();
        if let Some(source) = self.dataset.mesh() {
            let Some(reader) = crate::mesh::resampler(&self.dataset, self.mesh_jobs.as_ref())
            else {
                return Readable::Bricks {
                    vars: Vec::new(),
                    flow: BrickFlow::default(),
                };
            };
            let vars = names
                .iter()
                .filter_map(|name| {
                    let v = self.presenter.mesh_var(name)?;
                    Some(MeshProbeVar {
                        name: name.clone(),
                        key: v.key(),
                        units: v.units.clone(),
                    })
                })
                .collect();
            let flow = source
                .variables()
                .into_iter()
                .find(|v| v.kind == MeshVarKind::Pressure)
                .map(|v| MeshProbeVar {
                    name: v.name.clone(),
                    key: v.key(),
                    units: v.units,
                });
            return Readable::Mesh(MeshPoints {
                source,
                vars,
                reader,
                flow,
            });
        }
        let vars = names
            .iter()
            .filter_map(|n| Some((n.clone(), self.presenter.source(n)?.clone())))
            .collect();
        let images = self.presenter.flow_images();
        let flow = BrickFlow {
            pressure: images.pressure.clone(),
            velocity: images
                .velocity
                .as_ref()
                .map(|v| v.source.components().map(|c| c.clone())),
        };
        Readable::Bricks { vars, flow }
    }

    /// The vessel of `hit`, where it is a pick of a tube of the trees.
    fn vessel_of(&self, hit: Option<&Hit>) -> Option<VesselAt> {
        let hit = hit.filter(|h| self.points.tube_layers.contains(&h.layer))?;
        let vessels = self.dataset.store.as_ref()?.vessels()?;
        let piece = hit.item as usize;
        Some(VesselAt {
            tree: vessels
                .trees
                .get(usize::from(*vessels.tree.get(piece)?))?
                .clone(),
            radius: f64::from(*vessels.radius.get(piece)?),
        })
    }

    /// Pin the points of a link (`?pins=`, each of 2 or 3 coordinates) after those pinned. A
    /// point of the other dimension than the store's, one off the mesh (off the grid), and one
    /// beyond the eighth are not pinned, each said.
    pub(super) fn pin_link_points(&mut self, points: &[Vec<f64>]) {
        let dim = if self.store_3d() { 3 } else { 2 };
        let z = self.store_bounds().0.z;
        let mut kept: LinkPoints = Vec::new();
        for p in points {
            let named = p
                .iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            if p.len() != dim {
                self.tell_link_point(
                    &named,
                    &format!("it has {} coordinates, and the store is {dim}D", p.len()),
                );
                continue;
            }
            let at = [p[0], p[1], if dim == 3 { p[2] } else { f64::from(z) }];
            kept.push((named, at));
        }
        match self.readable() {
            Readable::Mesh(mesh) => {
                let want = PointsWant {
                    points: kept.iter().map(|(_, at)| *at).collect(),
                    ..PointsWant::default()
                };
                self.points.link.spawn(async move {
                    let read = mesh.reader.read_points(&want).await;
                    (kept, read.map(|r| r.on_mesh))
                });
            }
            Readable::Bricks { .. } => {
                let on = vec![true; kept.len()];
                self.pin_located(kept, &on);
            }
        }
    }

    /// Pin the points of a link `points` located, each `on` the mesh or not.
    fn pin_located(&mut self, points: LinkPoints, on: &[bool]) {
        for ((named, at), &on) in points.into_iter().zip(on) {
            let result = if on {
                self.points.pins.add(at).map(|_| ())
            } else {
                Err(PinRefused::OffTheMesh)
            };
            let why = match result {
                Ok(()) => continue,
                Err(PinRefused::Ninth) => format!("at most {MAX_PINS} points are pinned"),
                Err(PinRefused::OffTheMesh) => "it is off the mesh".to_owned(),
                Err(_) => "it is off the grid".to_owned(),
            };
            self.tell_link_point(&named, &why);
        }
    }

    /// Say that the point `named` of a link was not pinned, and `why`.
    fn tell_link_point(&mut self, named: &str, why: &str) {
        self.toasts.add(
            &self.ctx,
            ToastKind::Warning,
            format!("The link's point {named} was not pinned: {why}."),
            6.0,
        );
    }

    /// Take the picks and reads that arrived; start the click's pick once no double click
    /// followed; read the courses on.
    pub(super) fn update_points(&mut self, ctx: &egui::Context) {
        let readable = self.readable();
        self.points.readable = Some(readable.clone());
        let time = self.time as u32;
        for (located, on) in self.points.link.take() {
            match on {
                Ok(on) => self.pin_located(located, &on),
                Err(e) => {
                    for (named, _) in located {
                        self.tell_link_point(&named, &format!("it could not be located ({e})"));
                    }
                }
            }
        }
        if let Some(pending) = &mut self.points.hover
            && let Some(hit) = pending.pick.try_get()
        {
            let (panel, aim) = (pending.panel, pending.aim);
            self.points.hover = None;
            self.points.vessel = self
                .points
                .vessels_probed
                .then(|| self.vessel_of(hit.as_ref()));
            self.points.probe_hit = Some((panel, aim, hit));
        }
        let points = &mut self.points;
        // with the pointer away, the perfusion at the point highlighted in the legend
        let at_pin = match points.probe_hit {
            None if readable.has_flow() => points
                .highlighted
                .and_then(|n| points.pins.iter().find(|p| p.number == n))
                .copied(),
            _ => None,
        };
        points.at_pin = at_pin.map(|p| p.number);
        // the probe's reading, again each frame: a value that arrived, a new time
        points.reading = match (points.probe_hit, at_pin) {
            (Some((panel, aim, hit)), _) => points
                .probe
                .at(hit, aim, &readable, time)
                .map(|r| (panel, r)),
            (None, Some(pin)) => {
                let hit = Hit {
                    layer: 0,
                    position: Vec3::from(pin.at.map(|c| c as f32)),
                    item: 0,
                };
                points.vessel = None;
                points
                    .probe
                    .at(Some(hit), Aim::Solid, &readable, time)
                    .map(|r| (0, r))
            }
            (None, None) => {
                points.probe.leave();
                points.vessel = None;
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
                None if readable.is_mesh() => Err(PinRefused::OffTheMesh),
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
        points.lanes = points.courses.poll(&points.pins, &readable, time);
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
        markers: &[Marker],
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
                    // a 3D panel drawing the trees probes their vessels too
                    points.vessels_probed = aim != Aim::Plane && self.presenter.vessels().is_some();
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
            if let Some(marker) = markers
                .iter()
                .find(|m| m.at.distance(pos) <= MARKER_RADIUS + 1.0)
            {
                points.pins.remove(marker.number);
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
    /// where off the slice `plane` (axis, position) shows, faded where in the part the panel's
    /// `clip` cuts away; the probed point where another panel probes. The markers drawn.
    pub(super) fn draw_markers(
        &self,
        ui: &Ui,
        index: usize,
        rect: Rect,
        camera: &Camera,
        plane: Option<(usize, f64)>,
        clip: Option<Clip>,
    ) -> Vec<Marker> {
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
            let faded = clip.is_some_and(|c| !c.keeps(Vec3::from(pin.at.map(|x| x as f32))));
            let colour = Pins::colour(pin.number, dark);
            // a point the clip cuts away shows through what is drawn, faded
            let painter = if faded {
                let mut p = painter.clone();
                p.multiply_opacity(FADED);
                p
            } else {
                painter.clone()
            };
            if self.points.highlighted == Some(pin.number) {
                painter.circle_stroke(at, MARKER_RADIUS + 3.0, Stroke::new(2.0, t.palette.text));
            }
            pins::marker(&painter, at, pin.number, colour, hollow);
            out.push(Marker {
                number: pin.number,
                at,
                hollow,
                faded,
            });
        }
        if let Some((panel, ProbeReading::Value { position_um, .. })) = &self.points.reading
            && *panel != index
            && self.points.at_pin.is_none()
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

    /// The probe's readout over panel `index`, where it probes: a row per variable, where the
    /// point is (and the level read, or that the panel draws a mesh resampled); below them the
    /// perfusion there (with the pointer away, at the point highlighted in the legend, said so)
    /// and in a 3D panel drawing the trees the vessel under the pointer.
    pub(super) fn probe_readout(&self, ui: &mut Ui, index: usize) {
        let Some((panel, reading)) = &self.points.reading else {
            return;
        };
        if *panel != index {
            return;
        }
        let t = theme_in(ui);
        let at_pin = self.points.at_pin;
        match reading {
            ProbeReading::Value {
                per_panel,
                level,
                position_um,
                flow,
            } => {
                let loading = self.points.probe.loading();
                let shown = |value: &ProbeValue, units: &str| match value {
                    Err(_) => NOT_READ.to_owned(),
                    Ok(None) if loading => "\u{2026}".to_owned(),
                    Ok(value) => value_text(*value, units),
                };
                let readable = self.points.readable.as_ref();
                if at_pin.is_none() {
                    for (name, value) in per_panel {
                        let units = readable.map(|r| r.units(name)).unwrap_or_default();
                        row(ui, name, &shown(value, &units));
                    }
                    let resampled = self.presenter.draws_resampled(&self.doc, index);
                    let [x, y, z] = position_um.map(|c| voxstrata_doc::format::format_number(c, 3));
                    let what = match level {
                        Some(level) => {
                            format!(" \u{00b7} {}", ProbeReading::level_text(*level, resampled))
                        }
                        None if resampled => " \u{00b7} resampled".to_owned(),
                        None => String::new(),
                    };
                    ui.label(
                        RichText::new(format!("{x}, {y}, {z} \u{00b5}m{what}"))
                            .size(t.text.small)
                            .weak(),
                    );
                }
                if let Some(flow) = flow
                    .clone()
                    .or_else(|| readable.is_some_and(Readable::has_flow).then(empty_flow))
                {
                    flow_rows(ui, &flow, at_pin, &shown);
                }
                // why a row shown was not read, each reason once
                let mut why: Vec<String> = Vec::new();
                let mut reason = |value: &ProbeValue| {
                    if let Err(w) = value
                        && !why.contains(w)
                    {
                        why.push(w.clone());
                    }
                };
                if at_pin.is_none() {
                    per_panel.iter().for_each(|(_, v)| reason(v));
                }
                if let Some(f) = flow {
                    reason(&f.pressure);
                    reason(&f.speed());
                }
                unread_reasons(ui, &why);
            }
            other => {
                if let Some(said) = other.text() {
                    ui.label(RichText::new(said).weak());
                }
            }
        }
        if let Some(vessel) = &self.points.vessel
            && at_pin.is_none()
        {
            ui.add_space(4.0);
            ui.label(RichText::new("Vessel").size(t.text.small).strong());
            match vessel {
                Some(v) => {
                    row(ui, "tree", &v.tree);
                    row(
                        ui,
                        "radius",
                        &voxstrata_doc::format::format_quantity(v.radius, "um", 3),
                    );
                }
                None => {
                    ui.label(RichText::new("No vessel here").weak());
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
                                            run.push([t / unit.seconds, *v]);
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

/// A row of the readout: the name, weak, and the value.
fn row(ui: &mut Ui, name: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).weak());
        ui.label(RichText::new(value).monospace().strong());
    });
}

/// Why the rows of the readout that say [`NOT_READ`] were not read: each message, wrapped, in
/// the colour of a warning.
fn unread_reasons(ui: &mut Ui, why: &[String]) {
    if why.is_empty() {
        return;
    }
    let t = theme_in(ui);
    ui.add_space(4.0);
    ui.scope(|ui| {
        ui.set_max_width(UNREAD_WIDTH);
        for w in why {
            ui.add(
                egui::Label::new(RichText::new(w).size(t.text.small).color(t.palette.warning))
                    .wrap(),
            );
        }
    });
}

/// The width the reasons of rows not read wrap at, in points.
const UNREAD_WIDTH: f32 = 260.0;

/// The perfusion before its values arrived.
fn empty_flow() -> FlowAt {
    FlowAt {
        pressure: Ok(None),
        pressure_units: String::new(),
        velocity: Ok(None),
        velocity_units: String::new(),
    }
}

/// The perfusion's rows: its heading (`at point n` with the pointer away), the pressure and the
/// speed.
fn flow_rows(
    ui: &mut Ui,
    flow: &FlowAt,
    at_pin: Option<u8>,
    shown: &dyn Fn(&ProbeValue, &str) -> String,
) {
    let t = theme_in(ui);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Perfusion").size(t.text.small).strong());
        if let Some(n) = at_pin {
            ui.label(
                RichText::new(format!("at point {n}"))
                    .size(t.text.small)
                    .weak(),
            );
        }
    });
    row(ui, "pressure", &shown(&flow.pressure, &flow.pressure_units));
    row(ui, "speed", &shown(&flow.speed(), &flow.velocity_units));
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

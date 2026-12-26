//! The docked views: each panel's picture with its overlays, the canvases of a browser's panels,
//! the store followed while it is written, and the performance plot.

use egui::{Frame, RichText, Stroke, Ui, vec2};
use voxstrata_data::schedule::Request;
use voxstrata_doc::present::{PanelNote, Presenter, ViewPort};
use voxstrata_doc::{Mode3d, ViewKind as PanelView};
use voxstrata_render::{LayerKind, VolumeId, VolumeMode};
use voxstrata_ui::widgets::{
    Corner, OVERLAY_INSET, format_value, icon_button, over_view, overlay, overlay_rect, scale_bar,
    scale_bar_backed, segmented,
};
use voxstrata_ui::{icons, text_in, theme, theme_in, weight};

use super::legends::{
    CHROME_GAP, LEGEND_BAR, LegendParts, PanelChrome, bands, fitting_notes, format_length,
    hint_rooms, legend_extras,
};
use super::{GEOMETRY_KINDS, STATS, Studio, layer_clip, linear, nice_length};
use crate::legend::LegendPlace;
use crate::panel2d;
use crate::probe::Aim;
use crate::views::{ViewState, full_uv, pixels};

/// The least width of a panel's title beside its tools, points: less names nothing, and the
/// panel's number stands before the tools in its place.
const LEAST_TITLE: f32 = 24.0;

impl Studio {
    /// The chips of the variables over the panels, laid out by their number.
    pub(super) fn views_ui(&mut self, ui: &mut Ui) {
        let images = self.dataset.fields.clone();
        let store_3d = self.store_3d();
        let action = ui
            .horizontal(|ui| {
                // a geometry of no rasters has no variable to show or add; the chips wrap
                // before the buttons at the right end
                let t = theme_in(ui);
                let buttons = if store_3d {
                    2.0 * t.sizes.control + 2.0 * ui.spacing().item_spacing.x + 8.0
                } else {
                    0.0
                };
                let room = (ui.available_width() - buttons).max(0.0);
                let action = if images.is_empty() {
                    crate::chips::ChipAction::None
                } else {
                    ui.allocate_ui_with_layout(
                        vec2(room, t.sizes.control),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_max_width(room);
                            crate::chips::show(ui, &mut self.doc, &images)
                        },
                    )
                    .inner
                };
                if store_3d {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // on where every panel is in its view; neither where they differ
                        let mixed = self
                            .doc
                            .panels
                            .windows(2)
                            .any(|w| w[0].settings.view != w[1].settings.view)
                            .then_some("the panels differ: some are in 2D, some in 3D");
                        for (icon, label, kind) in [
                            (icons::CUBE, "Show all panels in 3D", PanelView::ThreeD),
                            (icons::SQUARE, "Show all panels in 2D", PanelView::TwoD),
                        ] {
                            let on = mixed.is_none()
                                && self
                                    .doc
                                    .panels
                                    .first()
                                    .is_some_and(|p| p.settings.view == kind);
                            let button = voxstrata_ui::widgets::choice_icon_button(
                                ui, icon, label, on, mixed,
                            );
                            if button.clicked() {
                                for panel in &mut self.doc.panels {
                                    panel.settings.view = kind;
                                }
                            }
                        }
                    });
                }
                action
            })
            .inner;
        match action {
            crate::chips::ChipAction::Added(i) => {
                self.reset_textures();
                let (lo, hi) = self.store_bounds();
                let mut view = ViewState::new(lo, hi);
                if let Some(first) = self.views.first() {
                    view.follow(first);
                }
                self.views.insert(i.min(self.views.len()), view);
                self.selected = i;
            }
            crate::chips::ChipAction::Removed(i) => {
                self.reset_textures();
                if i < self.views.len() && self.views.len() > 1 {
                    self.views.remove(i);
                }
                self.notes.clear();
            }
            crate::chips::ChipAction::Switched(_) | crate::chips::ChipAction::None => {}
        }
        self.fit_views();
        ui.add_space(4.0);
        if let Some(slide) = &mut self.slide {
            let was = slide.visible;
            let changed = crate::slide_bar::show(ui, slide);
            if changed.visible {
                let now = slide.visible;
                slide.visible = was;
                self.show_slide(now);
            }
            ui.add_space(4.0);
        }
        let area = ui.available_rect_before_wrap();
        let rects = crate::panels::layout(self.doc.panels.len(), area.width());
        for (i, r) in rects.iter().enumerate() {
            let rect = egui::Rect::from_min_max(
                area.min + r.min.to_vec2() * area.size(),
                area.min + r.max.to_vec2() * area.size(),
            );
            // a gap between panels, none at the area's border
            let gap = 3.0;
            let rect = egui::Rect::from_min_max(
                rect.min
                    + vec2(
                        if r.min.x > 0.0 { gap } else { 0.0 },
                        if r.min.y > 0.0 { gap } else { 0.0 },
                    ),
                rect.max
                    - vec2(
                        if r.max.x < 1.0 { gap } else { 0.0 },
                        if r.max.y < 1.0 { gap } else { 0.0 },
                    ),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .id_salt(("panel", i))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            self.view_ui(&mut child, i);
            if self.doc.panels.len() > 1 && i == self.selected {
                // the panel the inspector shows
                let p = theme_in(ui).palette;
                ui.painter().rect_stroke(
                    rect,
                    0.0,
                    Stroke::new(1.5, p.accent),
                    egui::StrokeKind::Inside,
                );
            }
        }
        self.place_canvases(ui.ctx());
        if let Some(why) = self.refresh.failed().map(str::to_owned) {
            self.refresh_failed_ui(ui, area, &why);
        }
        ui.advance_cursor_after_rect(area);
    }

    /// Why the store could not be read again, over the top of the views, with Retry.
    fn refresh_failed_ui(&mut self, ui: &Ui, area: egui::Rect, why: &str) {
        let t = theme_in(ui);
        let p = t.palette;
        egui::Area::new(egui::Id::unique("refresh-failed"))
            .pivot(egui::Align2::CENTER_TOP)
            // below the panels' own bars
            .fixed_pos(area.center_top() + vec2(0.0, 48.0))
            .constrain_to(area.shrink(8.0))
            .show(ui.ctx(), |ui| {
                Frame::new()
                    .fill(p.overlay)
                    // (the red of a dark ground, as that of its icon)
                    .stroke(Stroke::new(1.0, t.on_overlay().palette.error))
                    .corner_radius(t.radii.popover)
                    .inner_margin(egui::Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_max_width((area.width() - 48.0).max(200.0));
                        // (on the views, which are dark in every theme: its words and its button
                        // are those of an overlay)
                        over_view(ui, egui::UiBuilder::new(), |ui| {
                            self.refresh_failed_words(ui, why);
                        });
                    });
            });
    }

    /// What the notice says, and its button.
    fn refresh_failed_words(&mut self, ui: &mut Ui, why: &str) {
        let p = theme_in(ui).palette;
        ui.horizontal(|ui| {
            ui.label(RichText::new(icons::WARNING).color(p.error).size(16.0));
            let words = RichText::new(format!("{}: {why}", crate::refresh::FAILED));
            ui.add(egui::Label::new(words.color(p.text)).wrap());
            if ui.button("Retry").clicked() {
                self.refresh.ask();
            }
        });
    }

    /// Read the store again when due; at more times written, drop what the views hold of them
    /// and follow them from the last time.
    pub(super) fn follow_store(&mut self, ctx: &egui::Context, now: f64) {
        let followed = match (&self.dataset.store, self.dataset.mesh()) {
            (Some(store), _) => Some(crate::refresh::Followed::Voxels(store.clone())),
            (None, Some(mesh)) => Some(crate::refresh::Followed::Mesh(mesh)),
            (None, None) => None,
        };
        let Some((before, after)) = self.refresh.poll(ctx, followed, now) else {
            return;
        };
        // the mesh's values of the times written since are read (what was not written is asked
        // for again)
        self.presenter.retry_mesh();
        for &id in self.vars.values() {
            for t in before..after {
                self.stage.forget_time(id, t);
            }
        }
        // a variable whose values grew beyond what its half floats hold is normalised again,
        // and its bricks read again
        let vars: Vec<(String, VolumeId)> =
            self.vars.iter().map(|(n, &id)| (n.clone(), id)).collect();
        for (name, id) in vars {
            let Some(source) = self.presenter.source(&name).cloned() else {
                continue;
            };
            // its scale by its newest values
            self.take_sample(id, &name, source.clone());
            let holds = self
                .normalised
                .get(&id)
                .is_none_or(|g| g.holds_values(source.value_range()));
            if holds {
                continue;
            }
            let spec = self.spec_of(&name);
            if let Err(e) = self.add_volume(id, source.clone(), spec) {
                eprintln!("{name}: {e}");
                continue;
            }
            for t in 0..source.times() {
                self.stage.forget_time(id, t);
            }
        }
        // a view at the last time written follows the run
        if !self.playback.playing && self.time + 1 >= before as usize && after > 0 {
            self.show_time(after as usize - 1, now);
        }
        self.stage.retry_failed();
        self.samples.retry_failed();
    }

    fn view_ui(&mut self, ui: &mut Ui, index: usize) {
        let t = theme_in(ui);
        let p = t.palette;
        let Some(panel) = self.doc.panels.get(index) else {
            return;
        };
        let variable = panel.variable.clone();
        let three_d = panel.settings.view == PanelView::ThreeD && self.store_3d();
        let panel_mode = panel.settings.mode;
        let (rect, response) = panel2d::allocate(ui, &format!("Panel {}: {variable}", index + 1));
        let size = pixels(ui, rect);
        let oid = ui.scope_id().with(("view", index));
        // the legend over the panel where it holds it, else in the side panel where shown
        let in_panel = crate::legend::holds(rect, self.side_shown);
        if self.legend_aside.len() <= index {
            self.legend_aside.resize(index + 1, false);
        }
        // (in the side panel once it is opened, on a phone)
        self.legend_aside[index] = !in_panel;
        // the legend's box where it has something to show (a geometry alone has but its keys)
        let parts = in_panel.then(|| self.legend_parts(index));
        let body = parts.as_ref().is_some_and(LegendParts::body);
        let shown = [
            self.times.get(self.time).is_some(),
            body,
            rect.width() > 200.0,
        ];
        // the geometry's keys keep their room while a geometry is added, shown or not: the
        // fitted slice stays where it is as they come and go
        let keys = self.geometry.as_ref().filter(|_| in_panel).and_then(|_| {
            ui.ctx()
                .data(|d| d.get_temp::<egui::Vec2>(oid.with("keys")))
        });
        let bands = bands(ui.ctx(), rect, oid, shown, keys);
        let port = ViewPort {
            panel: index,
            size: [size.0, size.1],
            scale: ui.pixels_per_point(),
            clear: bands.clear,
        };
        if self.chrome.len() <= index {
            self.chrome.resize(
                index + 1,
                PanelChrome {
                    panel: egui::Rect::NOTHING,
                    slice: None,
                    overlays: Vec::new(),
                    scale_bar: None,
                    view_toggle: None,
                    floating: Vec::new(),
                    markers: Vec::new(),
                    hint_rooms: Vec::new(),
                    hint_over: None,
                },
            );
        }
        if self.clears.len() <= index {
            self.clears.resize(index + 1, ViewPort::CLEAR);
        }
        if self.legends.len() <= index {
            self.legends.resize(index + 1, None);
        }
        self.clears[index] = bands.clear;

        {
            let view = &mut self.views[index];
            // (fitted again where the view's shape changed and nobody moved its camera: one
            // address shows one picture at one size, whatever sizes the window had before)
            if rect.is_positive() {
                view.fit_to(rect.aspect_ratio());
            }
            view.rect = rect;
        }
        let mut points_per_um = None;
        if response.clicked() || response.drag_started() {
            self.selected = index;
        }
        if three_d {
            let view = &mut self.views[index];
            view.interact(ui, &response);
            points_per_um = Some(view.points_per_unit(rect.height()));
            // the 3D panels share one camera, which the document keeps
            if view.moving || view.spinning() || response.double_clicked() {
                let (head, tail) = self.views.split_at_mut(index);
                let (this, rest) = tail.split_first_mut().expect("the panel's view");
                for other in head.iter_mut().chain(rest.iter_mut()) {
                    other.follow(this);
                }
            }
            // a link holds the camera where the user (or a link) put it, not a fitted one
            let view = &self.views[index];
            self.doc.shared.camera = view.touched().then(|| view.state());
        } else if let Some(fitted) = self.presenter.view2d(&self.doc, &port) {
            panel2d::interact(ui, &response, &mut self.doc.shared, fitted);
            let framing = self.presenter.view2d(&self.doc, &port).unwrap_or(fitted);
            points_per_um = Some((1.0 / framing.um_per_point) as f32);
        }
        // the document's time and the panel's picture
        self.doc.shared.time = self.times.get(self.time).copied();
        self.presenter.look.background = linear(self.view_bg);
        // (drawn where the document shows them: the presenter's to hide)
        self.presenter.look.bounds = Some(linear(voxstrata_ui::tokens::VIEW_BOUNDS));
        // the tags' colours stand out on the views' background (dark in either theme)
        self.presenter.look.tags = crate::mesh::tag_colours();
        // a surface whose values could not be read: bare, in the theme's neutral
        self.presenter.look.bare = linear(voxstrata_ui::theme_in(ui).palette.muted);
        self.presenter.set_coarser(self.stage.volumes_coarser());
        for (id, why) in self.stage.take_volume_refusals() {
            self.presenter.volume_refused(id, why);
        }
        // the slide under the data as the document keeps it: the presenter draws the data over
        // it at its opacity over a slide, and shows and hides the layers as the document says
        if let Some(slide) = &self.slide {
            self.doc.shared.slide_shown = slide.visible;
            self.doc.shared.slide_opacity = slide.opacity;
            self.doc.shared.data_over_slide = slide.data_opacity.clamp(0.0, 1.0);
        }
        self.presenter
            .set_slide(self.slide.as_ref().map(crate::slide::Shown::layer));
        let (mut scene, requests, mut notes) = self.presenter.frame(&self.doc, &[port]);
        // the mesh's surfaces of this frame go on the stage before it draws
        crate::mesh::apply(&mut self.presenter, &mut self.stage);
        if scene
            .layers
            .iter()
            .any(|l| matches!(l.kind, LayerKind::Tubes(_)))
        {
            self.tubes_drawn += 1;
        }
        // (the geometry's chains are no flow)
        let flow_layers = scene
            .layers
            .iter()
            .filter(|l| !voxstrata_doc::present::is_geometry_layer(l.id));
        for layer in flow_layers {
            match &layer.kind {
                LayerKind::Lines(l) => {
                    self.flow_drawn[0] += l.segments.len();
                    if let Some(kept) = &mut self.drawn_flow {
                        kept.lines.push(l.clone());
                    }
                }
                LayerKind::Glyphs(g) => {
                    self.flow_drawn[1] += g.arrows.len();
                    if let Some(kept) = &mut self.drawn_flow {
                        kept.arrows.push(g.arrows.clone());
                    }
                }
                _ => {}
            }
        }
        let id = Presenter::view_id(index);
        if !scene.views.iter().any(|v| v.id == id) {
            // the variable is not open (yet)
            ui.painter().rect_filled(rect, 0.0, self.view_bg);
            let failed = self.unopened.contains(&variable);
            let what = if failed {
                format!("{variable} could not be opened.")
            } else {
                format!("Opening {variable}\u{2026}")
            };
            // the words in the middle, and under them the button to read it again
            let middle = egui::Rect::from_center_size(
                rect.center(),
                vec2(rect.width() - 16.0, t.sizes.control_large + 32.0),
            );
            let place = egui::UiBuilder::new()
                .max_rect(middle)
                .layout(egui::Layout::top_down(egui::Align::Center));
            let again = over_view(ui, place, |ui| {
                let muted = theme_in(ui).palette.muted;
                ui.add(
                    egui::Label::new(RichText::new(what).size(t.text.body).color(muted)).truncate(),
                );
                failed && {
                    let again = ui.button("Retry");
                    again.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            format!("Read {variable} again"),
                        )
                    });
                    again.clicked()
                }
            });
            if again {
                self.open_unopened(&variable);
            }
            return;
        }
        if three_d {
            // the orbit's camera: the view keeps its inertia
            let view = &self.views[index];
            for v in &mut scene.views {
                v.camera = view.camera();
                // moving at the scale whose frames meet the target; at rest at full resolution
                v.volume_scale =
                    if (view.moving || view.spinning()) && !self.doc.shared.volume.full_moving {
                        self.motion_scale.scale()
                    } else {
                        1.0
                    };
            }
        }
        let mut kinds = [0; GEOMETRY_KINDS.len()];
        for layer in &scene.layers {
            if voxstrata_doc::present::is_geometry_layer(layer.id) && layer.visible {
                kinds[match layer.kind {
                    LayerKind::Tubes(_) => 0,
                    LayerKind::Points(_) => 1,
                    LayerKind::Fem(_) => 2,
                    LayerKind::Lines(_) => 3,
                    _ => 4,
                }] += 1;
            }
        }
        if self.geometry_drawn.len() <= index {
            self.geometry_drawn.resize(index + 1, kinds);
        }
        self.geometry_drawn[index] = kinds;
        // how many of the geometry's points this panel draws: of a dense set a part
        let camera = scene.views.iter().find(|v| v.id == id).map(|v| v.camera);
        let points_drawn = camera.and_then(|camera| {
            let made = [self.dataset.geometry.as_ref(), self.geometry.as_ref()];
            let mut drawn = None;
            for layer in &scene.layers {
                if let LayerKind::Points(points) = &layer.kind
                    && layer.visible
                    && voxstrata_doc::present::is_geometry_layer(layer.id)
                    && let Some(of) = made
                        .iter()
                        .flatten()
                        .find_map(|m| m.points_drawn(points, &camera, size))
                {
                    drawn = Some(drawn.unwrap_or(0) + of.drawn);
                }
            }
            drawn
        });
        if self.points_drawn.len() <= index {
            self.points_drawn.resize(index + 1, None);
        }
        self.points_drawn[index] = points_drawn;
        // (after what is counted and picked above: the scene being built is neither)
        for view in &mut scene.views {
            view.layers.extend(self.scene_over.iter().map(|l| l.id));
        }
        scene.layers.extend(self.scene_over.iter().cloned());
        if self.kept_layers.is_some() {
            if self.kept_cameras.len() <= index {
                self.kept_cameras.resize(index + 1, None);
            }
            self.kept_cameras[index] = scene.views.iter().find(|v| v.id == id).map(|v| v.camera);
        }
        if let Some(kept) = &mut self.kept_layers {
            if kept.len() <= index {
                kept.resize(index + 1, Vec::new());
            }
            kept[index] = scene.layers.clone();
        }
        // the picture is drawn without the bricks which could not be read: said over it
        let time_shown = self.presenter.panel_time(&self.doc, index);
        let unread = self.stage.failed().into_iter().find(|(v, k, _)| {
            let of = |r: &Request| r.source == *v && r.key == *k;
            if three_d {
                self.vars.get(&variable) == Some(v) && k.time == time_shown
            } else {
                requests.iter().any(of)
            }
        });
        if let Some((_, _, why)) = unread {
            notes.push(PanelNote {
                panel: index,
                text: voxstrata_doc::said::unread_text(&format!("Some values of {variable}"), &why),
            });
        }
        self.wanted
            .extend(requests.into_iter().map(|r| (r.source, r.key)));
        self.notes.retain(|n| n.panel != index);
        self.notes.extend(notes);
        let drawn = self
            .stage
            .draw(index as u64, scene.clone(), id, size, three_d);
        self.wanted.extend(drawn.requests);
        match drawn.texture {
            Some(rendered) => {
                let view = &mut self.views[index];
                // egui shows the target drawn: registered again where it is another one (its
                // size changed, or it was made anew)
                let texture = match &view.texture {
                    Some((id, registered)) => {
                        let id = *id;
                        if *registered != rendered {
                            self.egui_renderer
                                .write()
                                .update_egui_texture_from_wgpu_texture(
                                    &self.gpu.device,
                                    &rendered,
                                    wgpu::FilterMode::Linear,
                                    id,
                                );
                        }
                        id
                    }
                    None => self.egui_renderer.write().register_native_texture(
                        &self.gpu.device,
                        &rendered,
                        wgpu::FilterMode::Linear,
                    ),
                };
                view.texture = Some((texture, rendered));
                egui::Image::new((texture, rect.size()))
                    .uv(full_uv())
                    .corner_radius(t.radii.control)
                    .paint_at(ui, rect);
            }
            None => self.show_canvas(ui, index, rect),
        }
        // the probe and the pinned points
        let aim = match (three_d, panel_mode) {
            (false, _) => Aim::Plane,
            (true, Mode3d::Iso) => Aim::Surfaces,
            (true, _) => Aim::Solid,
        };
        // the probe reads the data: the iso-surfaces in iso mode, else every layer but the
        // geometry's (its areas, lines and points lie over the data and are never hit)
        let geometry = scene
            .layers
            .iter()
            .any(|l| voxstrata_doc::present::is_geometry_layer(l.id));
        let among = if aim == Aim::Surfaces {
            Some(
                scene
                    .layers
                    .iter()
                    .filter(|l| matches!(l.kind, LayerKind::Mesh(_)))
                    .map(|l| l.id)
                    .collect::<Vec<_>>(),
            )
        } else if geometry {
            Some(
                scene
                    .layers
                    .iter()
                    .filter(|l| !voxstrata_doc::present::is_geometry_layer(l.id))
                    .map(|l| l.id)
                    .collect(),
            )
        } else {
            None
        };
        let plane = if three_d {
            None
        } else {
            self.presenter
                .slice_bar(&self.doc)
                .map(|bar| (bar.axis.index(), bar.position))
        };
        // the clip of the panel's layers (one for all of them)
        let view = scene.views.iter().find(|v| v.id == id);
        let clip = view.and_then(|v| {
            scene
                .layers
                .iter()
                .filter(|l| l.visible && v.layers.contains(&l.id))
                .find_map(|l| layer_clip(&l.kind))
        });
        if index == 0 {
            self.points.tube_layers.clear();
        }
        self.points.tube_layers.extend(
            scene
                .layers
                .iter()
                .filter(|l| matches!(l.kind, LayerKind::Tubes(_)))
                .filter(|l| view.is_some_and(|v| v.layers.contains(&l.id)))
                .map(|l| l.id),
        );
        self.follow_hidden(index, rect, ui.pixels_per_point(), &scene, drawn.redrawn);
        let markers = view
            .map(|v| self.draw_markers(ui, index, rect, &v.camera, plane, clip))
            .unwrap_or_default();
        self.point_input(ui, index, &response, aim, among, drawn.redrawn, &markers);
        let focused = response.has_focus();
        ui.painter().rect_stroke(
            rect,
            t.radii.control,
            Stroke::new(1.0, if focused { p.accent } else { p.line }),
            egui::StrokeKind::Inside,
        );
        let what = if three_d {
            let mode = match (panel_mode, self.volume_look().mode) {
                (Mode3d::Cutaway, _) => "cutaway",
                (Mode3d::Iso, _) => "iso",
                (Mode3d::Volume, VolumeMode::Composite) => "volume",
                (Mode3d::Volume, VolumeMode::Mip) => "MIP",
            };
            format!("{mode} \u{00b7} 3D")
        } else {
            match self.presenter.slice_bar(&self.doc) {
                Some(bar) => format!(
                    "{} = {} \u{00b5}m",
                    ["x", "y", "z"][bar.axis.index()],
                    format_value(bar.position as f32)
                ),
                None => "2D".to_owned(),
            }
        };
        let notes: Vec<String> = self
            .notes
            .iter()
            .filter(|n| n.panel == index)
            .map(|n| n.text.clone())
            .collect();
        // a narrow panel leaves 2D and 3D to the settings and the buttons over the panels, and
        // the plane to the slice bar
        let roomy = rect.width() >= 300.0;
        // a panel of the geometry alone (of no raster) is named by it
        let alone = self.geometry.as_ref().filter(|_| variable.is_empty());
        let (title, what) = match alone {
            Some(g) => (
                g.shown.name.clone(),
                if three_d {
                    "geometry \u{00b7} 3D"
                } else {
                    "geometry \u{00b7} 2D"
                }
                .to_owned(),
            ),
            None => (variable.clone(), what),
        };
        // the probe's readout comes and goes with the pointer: above the time and the scale
        // bar's row, over the picture, so that it never moves the fitted slice; in a panel too
        // low for it there, at the panel's top, and what it would cover (the title, which it
        // names, the time, the scale bar) is not drawn while it is
        let probe_id = oid.with("probe");
        let time =
            overlay_rect(ui.ctx(), rect, Corner::BottomLeft, oid.with("bl")).filter(|_| shown[0]);
        let floor = time
            .map(|t| t.top())
            .into_iter()
            .chain(bands.bar_row.map(|r| r.top()))
            .fold(f32::INFINITY, f32::min);
        let readout_height =
            overlay_rect(ui.ctx(), rect, Corner::BottomLeft, probe_id).map_or(0.0, |r| r.height());
        let above = rect.with_max_y(
            (floor - CHROME_GAP + OVERLAY_INSET)
                .max(rect.top() + readout_height + 2.0 * OVERLAY_INSET)
                .min(rect.bottom()),
        );
        let readout = self
            .reads_on(index)
            .then(|| overlay_rect(ui.ctx(), above, Corner::BottomLeft, probe_id))
            .flatten();
        let covered = |at: Option<egui::Rect>| {
            at.zip(readout)
                .is_some_and(|(at, readout)| at.intersects(readout))
        };
        let title_at = overlay_rect(ui.ctx(), rect, Corner::TopLeft, oid.with("tl"));
        // the legend and the geometry's keys likewise, and where the panel is too low to hold
        // the legend under its tools (their rooms kept, so that nothing moves as they go)
        let at = |corner, key: &str| overlay_rect(ui.ctx(), rect, corner, oid.with(key));
        let legend_drawn = {
            let legend = at(Corner::BottomRight, "br");
            let reaches_tools = legend
                .zip(at(Corner::TopRight, "tr"))
                .is_some_and(|(legend, tools)| legend.top() < tools.bottom() + CHROME_GAP);
            !covered(legend) && !reaches_tools
        };
        // what the tools leave of the panel's width at its top, for the content of an overlay
        // in its left corner (its margins and its line apart)
        // (what the panel's number took among them left out: whether it is there hangs on it)
        let number_id = oid.with("number");
        let number_took: f32 = ui.ctx().data(|d| d.get_temp(number_id)).unwrap_or_default();
        let left_by_tools = at(Corner::TopRight, "tr").map_or(f32::INFINITY, |tools| {
            tools.left() + number_took - CHROME_GAP - rect.left() - OVERLAY_INSET - 18.0
        });
        let beside_tools = left_by_tools.max(LEAST_TITLE);
        // (no title where not even a letter or two of it fits: it would lie under the tools)
        let title_fits = left_by_tools >= LEAST_TITLE;
        let title_drawn = !covered(title_at) && title_fits;
        if title_drawn {
            // the title ends before the tools: without what the view is where both do not fit,
            // and cut short where it alone does not (measured as it is drawn: in the overlay)
            overlay(ui, rect, Corner::TopLeft, oid.with("tl"), |ui| {
                let width = |text: egui::WidgetText| {
                    text.into_galley(
                        ui,
                        Some(egui::TextWrapMode::Extend),
                        f32::INFINITY,
                        egui::TextStyle::Body,
                    )
                    .size()
                    .x
                };
                let name = text_in(ui, title.as_str(), weight::SEMIBOLD);
                let what = RichText::new(what).weak();
                let both = width(name.clone().into())
                    + ui.spacing().item_spacing.x
                    + width(what.clone().into());
                ui.set_max_width(beside_tools);
                ui.add(egui::Label::new(name).truncate());
                if roomy && both <= beside_tools {
                    ui.label(what);
                }
            });
        }
        let store_3d = self.store_3d();
        let mut view_toggle = None;
        overlay(ui, rect, Corner::TopRight, oid.with("tr"), |ui| {
            // (the row as high as its buttons from the start: the number is in their middle)
            ui.spacing_mut().interact_size.y = t.sizes.control;
            ui.horizontal(|ui| {
                // the number the legends and the settings name the panel by
                let mut took = 0.0;
                if !title_fits {
                    let number = text_in(ui, (index + 1).to_string(), weight::SEMIBOLD);
                    let named = format!("Panel {} \u{00b7} {title}", index + 1);
                    let number = ui.label(number);
                    took = number.rect.width() + ui.spacing().item_spacing.x;
                    number.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Label, true, named.as_str())
                    });
                    number.on_hover_text(&named);
                }
                ui.ctx().data_mut(|d| d.insert_temp(number_id, took));
                if store_3d && roomy {
                    let mut kind = usize::from(three_d);
                    let toggle = segmented(ui, &mut kind, &["2D", "3D"], Some(84.0));
                    view_toggle = Some(toggle.rect);
                    if toggle.changed() {
                        self.doc.panels[index].settings.view =
                            [PanelView::TwoD, PanelView::ThreeD][kind];
                    }
                }
                if icon_button(
                    ui,
                    icons::ARROW_COUNTER_CLOCKWISE,
                    if three_d {
                        "Reset camera"
                    } else {
                        "Fit the slice"
                    },
                    Some(if three_d { "double-click" } else { "Home" }),
                )
                .clicked()
                {
                    if three_d {
                        self.views.iter_mut().for_each(ViewState::reset);
                    } else {
                        self.doc.shared.view2d = None;
                    }
                }
                if self.doc.panels.len() > 1 {
                    let gear = icon_button(
                        ui,
                        icons::GEAR_SIX,
                        &format!("Settings of panel {}", index + 1),
                        None,
                    );
                    let caps = self.presenter.caps(&self.doc, index);
                    let flow = self.presenter.flow_offer();
                    let tags = self.presenter.outline_tags();
                    let steady = self.steady(index);
                    let offered = crate::settings_popover::Offered {
                        caps: &caps,
                        flow: &flow,
                        tags: &tags,
                        steady,
                    };
                    crate::settings_popover::show(ui, &gear, index, &mut self.doc, &offered);
                }
            });
        });
        // (the time, as the legend, only where the panel holds it under what is at its top)
        let time_drawn = self.times.get(self.time).is_some()
            && !covered(time)
            && !time.zip(title_at).is_some_and(|(time, title)| {
                title_drawn && time.top() < title.bottom() + CHROME_GAP
            });
        if let Some(&now) = self.times.get(self.time)
            && time_drawn
        {
            let (per, unit) =
                voxstrata_ui::widgets::readable_unit(&self.times, &self.dataset.time_unit());
            let now = now / per;
            overlay(ui, rect, Corner::BottomLeft, oid.with("bl"), |ui| {
                ui.label(RichText::new("t").weak());
                ui.label(RichText::new(format_value(now as f32)).monospace().strong());
                if !unit.is_empty() {
                    ui.label(RichText::new(unit).weak());
                }
            });
        }
        // the legend over the panel where it holds it, else in the side panel (where that is
        // shown): its colour bar (and the iso levels, the mesh's line, the flow's) in the
        // corner, the geometry's keys in their own box above it, which comes and goes with the
        // geometry without moving the fitted slice
        let mut keys_rect = None;
        if let Some(parts) = parts {
            // the overlay's room: the panel's width but its insets, margins and stroke, and the
            // time's box beside it on the bottom row
            let beside = time.map_or(0.0, |t| t.width() + CHROME_GAP);
            let room = (rect.width() - 2.0 * OVERLAY_INSET - 18.0 - beside).max(0.0);
            let bar_width = LEGEND_BAR.min(room);
            let (shown_bar, br) = if body {
                let body = |ui: &mut Ui| {
                    ui.vertical(|ui| {
                        self.legend_body(ui, index, &parts, (bar_width, room), oid.with("iso"))
                    })
                    .inner
                };
                let (corner, id) = (Corner::BottomRight, oid.with("br"));
                let bar = if legend_drawn {
                    overlay(ui, rect, corner, id, body)
                } else {
                    voxstrata_ui::widgets::overlay_room(ui, rect, corner, id, body)
                };
                let at = overlay_rect(ui.ctx(), rect, Corner::BottomRight, oid.with("br"));
                (bar.filter(|_| legend_drawn), at)
            } else {
                (None, None)
            };
            let keys_at = |ui: &Ui| {
                let above = br.map_or(rect, |br| {
                    rect.with_max_y(br.top() - CHROME_GAP + OVERLAY_INSET)
                });
                overlay_rect(ui.ctx(), above, Corner::BottomRight, oid.with("keys"))
            };
            if parts.extras() && !covered(keys_at(ui)) {
                let above = br.map_or(rect, |br| {
                    rect.with_max_y(br.top() - CHROME_GAP + OVERLAY_INSET)
                });
                overlay(ui, above, Corner::BottomRight, oid.with("keys"), |ui| {
                    ui.vertical(|ui| legend_extras(ui, &parts, bar_width, room));
                });
                keys_rect = overlay_rect(ui.ctx(), above, Corner::BottomRight, oid.with("keys"));
            } else if parts.extras() {
                // (under the readout: their room alone)
                let above = br.map_or(rect, |br| {
                    rect.with_max_y(br.top() - CHROME_GAP + OVERLAY_INSET)
                });
                voxstrata_ui::widgets::overlay_room(
                    ui,
                    above,
                    Corner::BottomRight,
                    oid.with("keys"),
                    |ui| {
                        ui.vertical(|ui| legend_extras(ui, &parts, bar_width, room));
                    },
                );
            } else if !parts.hidden_keys.is_empty() {
                // the keys of a geometry which is hidden: their room alone
                let above = br.map_or(rect, |br| {
                    rect.with_max_y(br.top() - CHROME_GAP + OVERLAY_INSET)
                });
                voxstrata_ui::widgets::overlay_room(
                    ui,
                    above,
                    Corner::BottomRight,
                    oid.with("keys"),
                    |ui| {
                        ui.vertical(|ui| legend_extras(ui, &parts, bar_width, room));
                    },
                );
            }
            if let (Some(at), Some(bar)) = (br, shown_bar) {
                self.legends[index] = Some(parts.shown(bar, LegendPlace::Panel(at)));
            }
        }
        // the readout over the legend where a low panel has no room beside it
        let mut probe_rect = None;
        if self.reads_on(index) {
            let legend = overlay_rect(ui.ctx(), rect, Corner::BottomRight, oid.with("br"))
                .filter(|_| shown[1]);
            if let Some(readout) = readout
                && (covered(legend) || covered(keys_rect))
            {
                ui.painter()
                    .rect_filled(readout.intersect(rect), t.radii.control, p.view);
            }
            // (its room: from the panel's top to the parts at its bottom, but its margins and its
            // line)
            let room = floor.min(rect.bottom() - OVERLAY_INSET + CHROME_GAP)
                - CHROME_GAP
                - rect.top()
                - OVERLAY_INSET
                - 10.0;
            // (beside the tools it ends before them: its place wraps there)
            let tools = overlay_rect(ui.ctx(), rect, Corner::TopRight, oid.with("tr"));
            let limit = readout
                .zip(tools)
                .filter(|(readout, tools)| readout.top() < tools.bottom() + CHROME_GAP)
                .map(|_| beside_tools);
            overlay(ui, above, Corner::BottomLeft, probe_id, |ui| {
                ui.vertical(|ui| {
                    if let Some(limit) = limit {
                        ui.set_max_width(limit);
                    }
                    self.probe_readout(ui, index, room);
                });
            });
            probe_rect = overlay_rect(ui.ctx(), above, Corner::BottomLeft, probe_id);
        }
        // the notes come and go (with the time, the budget): below the title and the controls,
        // over the picture, so that they never move the fitted slice; above the probe and the
        // overlays at the bottom, as many as there is room for
        let mut notes_rect = None;
        if !notes.is_empty() {
            let ctx = ui.ctx().clone();
            let at = |corner, key: &str| overlay_rect(&ctx, rect, corner, oid.with(key));
            let head = [at(Corner::TopLeft, "tl"), at(Corner::TopRight, "tr")]
                .into_iter()
                .flatten()
                .map(|r| r.bottom())
                .fold(rect.top() + OVERLAY_INSET, f32::max);
            let floor = [
                probe_rect,
                at(Corner::BottomLeft, "bl").filter(|_| shown[0]),
                at(Corner::BottomRight, "br").filter(|_| shown[1]),
                keys_rect,
            ]
            .into_iter()
            .flatten()
            .map(|r| r.top())
            .fold(rect.bottom() - OVERLAY_INSET, f32::min);
            let room = egui::Rect::from_min_max(
                egui::pos2(rect.left(), head + CHROME_GAP - OVERLAY_INSET),
                egui::pos2(rect.right(), floor - CHROME_GAP + OVERLAY_INSET),
            );
            // (measured as they are drawn: over the view)
            let measure = egui::UiBuilder::new().max_rect(room);
            let fitting = over_view(ui, measure, |ui| fitting_notes(ui, &notes, room));
            if !fitting.is_empty() {
                overlay(ui, room, Corner::TopLeft, oid.with("notes"), |ui| {
                    ui.vertical(|ui| {
                        let p = voxstrata_ui::theme_in(ui).palette;
                        for (note, left_out) in &fitting {
                            let colour = if *left_out { p.muted } else { p.warning };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(note).color(colour).size(t.text.small),
                                )
                                .wrap(),
                            );
                        }
                    });
                });
                notes_rect = overlay_rect(ui.ctx(), room, Corner::TopLeft, oid.with("notes"));
            }
        }
        // where the slice lies (a 2D panel's)
        let slice = (!three_d)
            .then(|| self.presenter.slice_rect(&self.doc, &port))
            .flatten()
            .map(|[x0, y0, x1, y1]| {
                egui::Rect::from_min_max(rect.min + vec2(x0, y0), rect.min + vec2(x1, y1))
            });
        // a scale bar of about a sixth of the view's width, in its row (between the overlays at
        // the bottom, else above them), centred on the picture as far as the row lets it
        let mut drawn_bar = None;
        if let Some(ppu) = points_per_um
            && ppu.is_finite()
            && ppu > 0.0
            && let Some(row) = bands.bar_row
            && !covered(Some(row))
        {
            let length = nice_length((rect.width() / 6.0).min(row.width() - 8.0) / ppu);
            let bar = length * ppu;
            let width = (bar.max(60.0) + 8.0).min(row.width());
            let middle = slice.map_or(rect.center().x, |s| s.center().x);
            let x = middle.clamp(
                row.left() + 0.5 * width,
                (row.right() - 0.5 * width).max(row.left() + 0.5 * width),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(egui::Rect::from_center_size(
                        egui::pos2(x, row.center().y),
                        vec2(width, row.height()),
                    ))
                    .layout(egui::Layout::top_down(egui::Align::Center)),
            );
            // over a slide (light where it has no tissue) on a backing, else lost there
            let label = format_length(length);
            let over_slide = self.slide.as_ref().is_some_and(|s| s.visible);
            drawn_bar = Some(if over_slide {
                scale_bar_backed(&mut child, bar, &label).rect
            } else {
                scale_bar(&mut child, bar, &label).rect
            });
        }
        // where it all is, for tests
        let ctx = ui.ctx().clone();
        let mut overlays: Vec<(&'static str, egui::Rect)> = [
            (Corner::TopLeft, "tl", title_drawn),
            (Corner::TopRight, "tr", true),
            (Corner::BottomLeft, "bl", shown[0] && time_drawn),
            (Corner::BottomRight, "br", shown[1] && legend_drawn),
        ]
        .into_iter()
        .filter(|(_, _, on)| *on)
        .filter_map(|(corner, key, _)| {
            Some((key, overlay_rect(&ctx, rect, corner, oid.with(key))?))
        })
        .collect();
        if let Some(keys) = keys_rect {
            overlays.push(("keys", keys));
        }
        let floating = [("notes", notes_rect), ("probe", probe_rect)]
            .into_iter()
            .filter_map(|(key, r)| Some((key, r?)))
            .collect();
        // the probe's readout where it is drawn, else where it was last (a pointer on the panel
        // brings it back)
        let readout =
            probe_rect.or_else(|| overlay_rect(&ctx, above, Corner::BottomLeft, probe_id));
        let hint_rooms = hint_rooms(rect, &overlays, view_toggle, notes_rect, drawn_bar, readout);
        let tools = overlay_rect(&ctx, rect, Corner::TopRight, oid.with("tr"))
            .map_or(rect.top(), |r| r.bottom());
        // (under the tools, and under the readout at the panel's top or above it at its bottom)
        let within = rect.shrink(CHROME_GAP).with_min_y(tools + CHROME_GAP);
        let hint_over = Some(match readout {
            Some(r) if r.center().y < rect.center().y => {
                within.with_min_y(within.top().max(r.bottom() + CHROME_GAP))
            }
            Some(r) => within.with_max_y(r.top() - CHROME_GAP),
            None => within,
        })
        .filter(|r| r.is_positive());
        self.chrome[index] = PanelChrome {
            panel: rect,
            slice,
            overlays,
            scale_bar: drawn_bar,
            view_toggle,
            floating,
            markers,
            hint_rooms,
            hint_over,
        };
    }

    /// Panel `index`'s picture is its canvas under the window (drawn by the render worker):
    /// egui leaves the panel's `rect` clear and says where the canvas goes. Its corners take the
    /// colour around the panel, as the picture's do on the window's own thread.
    fn show_canvas(&mut self, ui: &mut Ui, index: usize, rect: egui::Rect) {
        let t = theme_in(ui);
        let radius = f32::from(t.radii.control);
        ui.painter().add(egui::Shape::Clear(rect));
        ui.painter()
            .with_clip_rect(rect.intersect(ui.clip_rect()))
            .rect_stroke(
                rect,
                t.radii.control,
                Stroke::new(radius, t.palette.bg),
                egui::StrokeKind::Outside,
            );
        self.canvases
            .push((index, rect.intersect(ui.clip_rect()), rect));
    }

    /// The panels' canvases of this frame, in a layer behind the window's: the panels' own
    /// widgets, in front, keep the pointer over them (the canvases take none).
    fn place_canvases(&mut self, ctx: &egui::Context) {
        let canvases = std::mem::take(&mut self.canvases);
        if canvases.is_empty() {
            return;
        }
        let radius = f32::from(theme(ctx).radii.control);
        let area = egui::Id::unique("studio-view-canvases");
        let layer = egui::Area::new(area)
            .order(egui::Order::Background)
            .fixed_pos(egui::Pos2::ZERO)
            .interactable(false)
            .show(ctx, |ui| {
                for &(index, clip, rect) in &canvases {
                    let id = egui::Id::unique(("studio-view-canvas", index));
                    ui.set_clip_rect(clip);
                    egui::EmbeddedView::new(id).clear(false).show_in(ui, rect);
                    self.stage.show_below(id, index as u64, radius);
                }
            })
            .response
            .layer_id;
        // the window's own layer goes right after the canvases' (in front of them)
        ctx.set_sublayer(layer, egui::LayerId::background());
    }

    pub(super) fn performance_ui(&mut self, ui: &mut Ui) {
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
        self.frame_times_rect = Some(inner);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        let samples: Vec<f32> = self.stats.iter().map(|&(_, ms, _)| ms).collect();
        self.frame_times_drawn = Some(crate::frame_times::show(&mut ui, &samples, STATS));
    }
}

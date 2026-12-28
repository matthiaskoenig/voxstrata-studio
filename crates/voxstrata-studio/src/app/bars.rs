//! The window's bars: its title bar and status bar, and the timeline of the store open.

use egui::{RichText, Stroke, Ui, vec2};
use voxstrata_doc::ViewKind as PanelView;
use voxstrata_ui::widgets::{
    Timeline, TimelineAction, format_value, from_the_left, icon_button, kbd, off_because, pill,
    primary_button, section, segmented,
};
use voxstrata_ui::{ThemeKind, icons, set_theme, text, theme_in, weight};

use super::legends::MODES_DIFFER;
use super::{Marks, Studio, build, link, ranges};
use crate::slice_bar;

impl Studio {
    /// The title bar; what is asked there. Where a study is open beside the store (`study`), its
    /// tabs lead there; `editor`: whether the window opens the model editor.
    pub(super) fn title_bar(
        &mut self,
        ui: &mut Ui,
        study: bool,
        editor: bool,
    ) -> Option<build::Ask> {
        let mut ask = None;
        let t = theme_in(ui);
        let p = t.palette;
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if let Some(server) = &self.back_label {
                let back = icon_button(
                    ui,
                    icons::ARROW_LEFT,
                    &format!("Back to the server {server}"),
                    None,
                );
                self.marks.back = back.rect;
                if back.clicked() {
                    self.back_asked = true;
                }
            }
            if self.narrow {
                // a phone: the panels' buttons, the store's name, the search as an icon
                for (icon, label, id) in [
                    (icons::SIDEBAR, "Data", "panel.left"),
                    (icons::SLIDERS_HORIZONTAL, "Inspector", "panel.right"),
                ] {
                    if icon_button(ui, icon, label, None).clicked() {
                        self.run(ui.ctx(), id);
                    }
                }
                if study {
                    ask = build::mode_switch(ui, false);
                }
                // the name in the room the search leaves, cut short with an ellipsis beyond
                let room =
                    (ui.available_width() - t.sizes.control - ui.spacing().item_spacing.x).max(0.0);
                ui.allocate_ui_with_layout(
                    vec2(room, t.sizes.control),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_max_width(room);
                        ui.add(
                            egui::Label::new(text(self.dataset.name.as_str(), weight::MEDIUM))
                                .truncate(),
                        )
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, icons::MAGNIFYING_GLASS, "Search commands", None).clicked() {
                        self.palette.open = true;
                    }
                });
                return;
            }
            ui.label(text("voxstrata", weight::SEMIBOLD).size(t.text.title));
            ui.label(RichText::new("studio").color(p.muted).size(t.text.title));
            if study {
                ui.add_space(4.0);
                ask = build::mode_switch(ui, false);
            } else {
                ui.add_space(8.0);
            }
            ui.label(RichText::new("/").color(p.line));
            ui.label(text(self.dataset.name.as_str(), weight::MEDIUM));
            pill(ui, &self.dataset.contract, p.muted, false);
            // the search field opens the command palette
            let available = ui.available_width();
            let search_width = 320.0f32.min(available - 260.0).max(120.0);
            ui.add_space(((available - search_width) / 2.0 - 140.0).max(8.0));
            let (rect, response) =
                ui.allocate_exact_size(vec2(search_width, 26.0), egui::Sense::click());
            let response = response.on_hover_text("Search commands");
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "Search commands")
            });
            let fill = if response.hovered() {
                p.control_hover
            } else {
                p.control
            };
            ui.painter().rect(
                rect,
                t.radii.control,
                fill,
                Stroke::new(1.0, p.line),
                egui::StrokeKind::Inside,
            );
            // the label, and the shortcut where both fit: else the label alone, else "Search"
            let font = egui::FontId::proportional(t.text.body);
            let label = |words: &str| {
                ui.painter().layout_no_wrap(
                    format!("{}   {words}", icons::MAGNIFYING_GLASS),
                    font.clone(),
                    p.muted,
                )
            };
            let (shortcut, inset) = (54.0, 10.0);
            let full = label("Search commands");
            let room = rect.width() - 2.0 * inset;
            let (galley, with_kbd) = if full.size().x + 8.0 + shortcut <= room {
                (full, true)
            } else if full.size().x <= room {
                (full, false)
            } else {
                (label("Search"), false)
            };
            ui.painter().with_clip_rect(rect).galley(
                rect.left_center() + vec2(inset, -0.5 * galley.size().y),
                galley,
                p.muted,
            );
            if with_kbd {
                let mut k = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_max(
                            rect.right_top() - vec2(shortcut, 0.0),
                            rect.max,
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                kbd(&mut k, "Ctrl K");
            }
            if response.clicked() {
                self.palette.open = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // (in the order they read in, for the keyboard)
                from_the_left(ui, "title-bar-buttons", |ui| {
                    // a run in this page has its own Run, in its panel
                    if !self.dataset.live {
                        let why = match study {
                            true => "A study is run where it is built: go to Build to run it",
                            false => {
                                "A study is run where it is built: open one, or begin one, from \
                                 the commands (Ctrl K)"
                            }
                        };
                        ui.add_enabled_ui(false, |ui| {
                            let run = primary_button(ui, &format!("{}  Run study", icons::PLAY));
                            off_because(run, why);
                        });
                    }
                    if editor {
                        ask = ask.take().or(build::model_editor_button(ui));
                    }
                    let copy = icon_button(ui, icons::LINK, "Copy link", None);
                    self.marks.copy_link = copy.rect;
                    if copy.clicked() {
                        self.copy_asked = true;
                    }
                    let gear = icon_button(ui, icons::GEAR_SIX, "Settings", None);
                    egui::Popup::menu(&gear).show(|ui| {
                        ui.set_width(320.0);
                        section(ui, "Theme");
                        let mut index = ThemeKind::ALL
                            .iter()
                            .position(|k| *k == self.theme_kind)
                            .unwrap_or(0);
                        let labels: Vec<&str> = ThemeKind::ALL.iter().map(|k| k.label()).collect();
                        if segmented(ui, &mut index, &labels, None).changed() {
                            self.theme_kind = ThemeKind::ALL[index];
                            self.doc.shared.theme = Some(link::theme_of(self.theme_kind));
                            set_theme(ui.ctx(), self.theme_kind);
                        }
                        // (a page has no other settings)
                        if cfg!(not(target_arch = "wasm32")) {
                            ui.separator();
                            if ui.button("Open settings").clicked() {
                                ask = Some(build::Ask::Settings);
                            }
                        }
                    });
                });
            });
        });
        ask
    }

    /// The status bar. What the window says `beside` the store follows what is said of that, and has
    /// the room it `needs` (points) before the words on the store.
    pub(super) fn status_bar(
        &self,
        ui: &mut Ui,
        cpu_ms: Option<f32>,
        needs: f32,
        beside: impl FnOnce(&mut Ui),
    ) {
        let t = theme_in(ui);
        let p = t.palette;
        let mono = |s: String| {
            RichText::new(s)
                .monospace()
                .size(t.text.small)
                .color(p.muted)
        };
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let fetching = self.stage.pending();
            let (dot, state) = if let Some(field) = self.opening.first() {
                (p.warning, format!("opening {field}"))
            } else if let Some(note) = &self.play_note {
                (p.warning, note.clone())
            } else if fetching > 0 {
                (p.warning, format!("fetching {fetching} bricks"))
            } else if let Some(making) = self.mesh_jobs.as_ref().and_then(crate::mesh::making) {
                (p.warning, making)
            } else if let n @ 1.. = self.stage.failed().len() {
                let bricks = if n == 1 { "brick" } else { "bricks" };
                (p.error, format!("{n} {bricks} could not be read"))
            } else {
                (p.success, "ready".to_owned())
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (r, _) = ui.allocate_exact_size(vec2(6.0, 6.0), egui::Sense::hover());
                ui.painter().circle_filled(r.center(), 3.0, dot);
                ui.label(mono(state));
            });
            // (words that find no room are left out, rather than drawn over others)
            let fits = |ui: &Ui, words: &RichText, needs: f32| {
                let words = egui::WidgetText::from(words.clone()).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Monospace,
                );
                let after = match needs {
                    0.0 => 0.0,
                    needs => needs + ui.spacing().item_spacing.x,
                };
                words.size().x + after <= ui.available_width()
            };
            // on a phone, what is held where it fits beside the state, and no more
            let held = mono(crate::mesh::held(&self.stage, &self.dataset));
            if self.narrow {
                if fits(ui, &held, needs) {
                    ui.label(held);
                }
                beside(ui);
                return;
            }
            let holds = fits(ui, &held, needs);
            if holds {
                ui.label(held);
            }
            let g = &self.grid;
            let what = match (self.presenter.mesh_source(), &self.dataset.geometry) {
                (Some(mesh), _) => crate::mesh::describe(&mesh.summary()),
                (None, Some(geometry)) => {
                    geometry.describe(self.points_drawn.get(self.selected).copied().flatten())
                }
                (None, None) => format!(
                    "{} \u{00d7} {} \u{00d7} {} \u{00b7} {} \u{00b7} {} \u{00b5}m",
                    g.dims[0],
                    g.dims[1],
                    g.dims[2],
                    if g.levels == 1 {
                        "1 level".to_owned()
                    } else {
                        format!("{} levels", g.levels)
                    },
                    format_value(g.voxel_size)
                ),
            };
            let what = mono(what);
            if holds && fits(ui, &what, needs) {
                ui.label(what);
            }
            beside(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let adapter = self.stage.worker_adapter().unwrap_or(&self.adapter);
                let note = self.render_note.clone();
                let ms = cpu_ms.map(|ms| format!("{ms:.1} ms cpu"));
                let words = [Some(adapter.to_owned()), note, ms];
                for words in words.into_iter().flatten().map(mono) {
                    if !fits(ui, &words, 0.0) {
                        break;
                    }
                    ui.label(words);
                }
            });
        });
    }

    pub(super) fn timeline(&mut self, ui: &mut Ui) {
        self.marks.modes = egui::Rect::NOTHING;
        if self.presenter.slice_bar(&self.doc).is_some() {
            let (lo, hi) = self.store_bounds();
            let bounds = [0, 1, 2].map(|a| [f64::from(lo[a]), f64::from(hi[a])]);
            let any_3d = self
                .doc
                .panels
                .iter()
                .any(|p| p.settings.view == PanelView::ThreeD);
            let mut mode = self.mode();
            let off = slice_bar::modes_off(&self.presenter, &self.doc);
            let values = self.doc.panels.iter().any(|p| !p.variable.is_empty());
            // the 3D panels' modes, where they differ: none shown chosen
            let mut modes = self
                .doc
                .panels
                .iter()
                .filter(|p| p.settings.view == PanelView::ThreeD)
                .map(|p| p.settings.mode);
            let first = modes.next();
            let mixed = modes.any(|m| Some(m) != first).then_some(MODES_DIFFER);
            let mut chosen = false;
            let shared = &mut self.doc.shared;
            let three_d = any_3d.then_some(slice_bar::ThreeD {
                mode: &mut mode,
                clip: &mut shared.clip,
                side: &mut shared.side,
                off,
                tabs: &mut self.marks.modes,
                mixed,
                chosen: &mut chosen,
            });
            slice_bar::show(ui, &mut shared.slice, bounds, values, three_d);
            if chosen || mode != self.mode() {
                self.set_mode(mode);
            }
            ui.add_space(6.0);
        }
        if self.times.is_empty() {
            // (no times: the slice alone)
            return;
        }
        let (resident, coarse) = self.loaded_times();
        let (resident, coarse) = (ranges(resident), ranges(coarse));
        // (a long run's seconds read in hours or days)
        let (per, unit) =
            voxstrata_ui::widgets::readable_unit(&self.times, &self.dataset.time_unit());
        let shown: Vec<f64> = self.times.iter().map(|t| t / per).collect();
        // a movie plays in the time it simulates: what a second of it shows
        let pace = self.movie_step().map(|step| {
            let unit = self.dataset.time_unit();
            let per_second = step * f64::from(self.doc.shared.speed);
            format!(
                "{} {unit} of the run each second between the movie's times (its shortest step \
                 is {} {unit})",
                format_value(per_second as f32),
                format_value(step as f32)
            )
        });
        let (_, action, [play, rail]) = Timeline {
            times: &shown,
            current: &mut self.time,
            playing: &mut self.playback.playing,
            held: &mut self.playback.hold,
            speed: &mut self.doc.shared.speed,
            resident: &resident,
            coarse: &coarse,
            unit: &unit,
            pace: pace.as_deref(),
        }
        .show_with_rail(ui);
        self.marks = Marks {
            zoom: ui.ctx().zoom_factor(),
            play,
            rail,
            ..self.marks
        };
        let now = ui.ctx().input(|i| i.time);
        match action {
            TimelineAction::PlayToggled => {
                // the widget flipped it; the play command does it as the viewer does
                self.playback.playing = !self.playback.playing;
                self.toggle_play(now);
            }
            TimelineAction::Seek | TimelineAction::Speed => {
                self.playback.speed = self.doc.shared.speed;
                self.show_time(self.time, now);
            }
            TimelineAction::None => {}
        }
    }
}

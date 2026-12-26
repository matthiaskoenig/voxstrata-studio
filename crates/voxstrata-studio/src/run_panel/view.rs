//! What the panel draws: its inputs (the lobule's or the HCC demo's form), and its actions (Run
//! and Stop, the progress, the status and the run's lines, the HCC archive's download), pinned
//! under the inputs where the form is taller than a window; the bar of a narrow window; and
//! the rows of its inputs.

use egui::accesskit::Action;
use egui::{Key, Modifiers};

use super::*;

impl RunPanel {
    /// The panel, in a side panel of the window.
    pub fn ui(&mut self, ui: &mut Ui) {
        let top = ui.cursor().min;
        self.inputs_ui(ui);
        ui.add_space(10.0);
        self.actions_ui(ui);
        self.places.panel = Rect::from_min_max(top, ui.min_rect().max);
    }

    /// Whether the panel's actions (Run and Stop, the run's status) stay in view under its
    /// inputs, which scroll ([`RunPanel::inputs_ui`], [`RunPanel::actions_ui`]): a form of
    /// more inputs than a window's height holds, the HCC demo's.
    pub fn pins_actions(&self) -> bool {
        self.scene.is_hcc()
    }

    /// Where the panel is, its inputs and its actions apart ([`RunPanel::pins_actions`]).
    pub fn hold_place(&mut self, rect: Rect) {
        self.places.panel = rect;
    }

    /// The panel's title and its inputs.
    pub fn inputs_ui(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let idle = !self.phase.running() && self.phase != Phase::Settling;
        let title = if self.scene.is_hcc() {
            "HCC demo"
        } else {
            "Lobule demo"
        };
        ui.horizontal(|ui| {
            ui.label(text(title, weight::SEMIBOLD).size(t.text.title));
        });
        ui.add_space(6.0);
        if self.scene.is_hcc() {
            self.hcc_inputs_ui(ui, idle);
        } else {
            self.lobule_inputs_ui(ui, idle);
        }
    }

    /// Run and Stop, the progress, the run's status and what it took, and for a voxel run its
    /// download. Pinned under the inputs ([`RunPanel::pins_actions`]), what the run says stands
    /// above the buttons: they keep their place at the panel's end as its lines come.
    pub fn actions_ui(&mut self, ui: &mut Ui) {
        if self.pins_actions() {
            // the panel is laid out by its height in the last pass: where that changes, once
            // more before it shows, so that the buttons are nowhere else for a frame
            let id = ui.scope_id().with("run-lines-kept");
            let kept = self.keeps_lines();
            let before: Option<bool> = ui.data_mut(|d| {
                let before = d.get_temp(id);
                d.insert_temp(id, kept);
                before
            });
            if before.is_some_and(|b| b != kept) {
                ui.ctx()
                    .request_discard("the run's lines take or leave their room");
            }
            self.said_ui(ui);
            ui.add_space(4.0);
            self.progress_bar(ui);
            ui.add_space(4.0);
            self.buttons_row(ui);
            ui.add_space(8.0);
            self.download_ui(ui);
        } else {
            self.buttons_row(ui);
            ui.add_space(8.0);
            self.progress_bar(ui);
            ui.add_space(6.0);
            self.said_ui(ui);
            ui.add_space(8.0);
            leaving_note(ui);
        }
    }

    /// Whether the room of the run's lines is kept, said or not.
    fn keeps_lines(&self) -> bool {
        !self.pins_actions() || !matches!(self.phase, Phase::Settling | Phase::Ready)
    }

    /// Run and Stop, side by side.
    fn buttons_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            self.buttons(ui);
        });
    }

    /// The run's status, its cores and what it took; a voxel run's memory and states. Their
    /// room is kept from the run's start, so that nothing moves as they come; before a run whose
    /// inputs scroll above them, the inputs have it.
    fn said_ui(&self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        let kept = self.keeps_lines();
        let status_colour = if self.phase == Phase::Failed {
            p.error
        } else {
            p.text
        };
        // three lines kept for the status (a message of voxstrata's may take more)
        let lines = if kept { 3.0 } else { 1.0 };
        let rows = lines * ui.text_style_height(&egui::TextStyle::Body);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), rows),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_min_height(rows);
                ui.add(egui::Label::new(RichText::new(&self.status).color(status_colour)).wrap());
            },
        );
        ui.add_space(4.0);
        let said = |line: String| RichText::new(line).color(p.muted).size(t.text.small);
        ui.add(egui::Label::new(said(self.mode_line())).truncate());
        if !kept {
            return;
        }
        let line = |ui: &mut Ui, line: String| {
            let line = if line.is_empty() {
                " ".to_owned()
            } else {
                line
            };
            ui.add(egui::Label::new(said(line)).truncate());
        };
        line(ui, self.timings_line());
        if !self.scene.is_hcc() {
            line(ui, self.inflow_line());
        }
        if self.scene.is_hcc() {
            // the engine's memory and groups, and the states, in two lines kept each, whatever
            // they say
            for line in [self.runtime_line(), self.states_line()] {
                let rows = 2.0
                    * ui.text_style_height(&egui::TextStyle::Small)
                        .max(t.text.small + 3.0);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), rows),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_min_height(rows);
                        ui.add(egui::Label::new(said(line)).wrap());
                    },
                );
            }
        }
    }

    /// The HCC demo's inputs, enabled where `idle`: its form, the threads and the memory's
    /// limits.
    pub(super) fn hcc_inputs_ui(&mut self, ui: &mut Ui, idle: bool) {
        let t = theme_in(ui);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "A tumour of liver cancer in a 3 mm box of liver, given lenvatinib through \
                     its inlet face, simulated in this browser.",
                )
                .color(t.palette.muted)
                .size(t.text.small),
            )
            .wrap(),
        );
        ui.add_space(4.0);
        leaving_note(ui);
        let mut hcc = self.hcc;
        // where the dose's slider is seen whole (none: scrolled out of the inputs' view)
        let dose = crate::hcc_form::inputs_ui(ui, &mut hcc, idle);
        self.places.dose = if ui.clip_rect().contains_rect(dose) {
            dose
        } else {
            Rect::NOTHING
        };
        ui.add_enabled_ui(idle, |ui| {
            section(ui, "Resources");
            self.cores_ui(ui, "CPU threads");
            crate::hcc_form::limits_ui(ui, &mut hcc, idle, self.keep_bytes);
        });
        if idle {
            self.hcc = hcc;
        }
    }

    /// Download, once the voxel run's store holds an output time, and what it said.
    pub(super) fn download_ui(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let written = self.voxels.as_ref().map_or(0, |v| v.writer.written());
        let can = written > 0 && !self.phase.running();
        let response = ui
            .add_enabled(
                can,
                egui::Button::new(format!("{}  Download ZIP", icons::DOWNLOAD_SIMPLE))
                    .min_size(vec2(0.0, t.sizes.control)),
            )
            .on_disabled_hover_text(if written == 0 {
                "No output time is computed yet"
            } else {
                "Stop the run, or wait for its end"
            });
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can, "Download ZIP"));
        self.places.download = response.rect;
        if response.clicked() {
            self.download();
        }
        let (said, colour) = match &self.saved {
            Some(Ok(name)) => (format!("Saved {name}."), t.palette.muted),
            Some(Err(why)) => (why.clone(), t.palette.error),
            None => (
                "The images, the exact lineage, the events and the inputs, as result.zarr."
                    .to_owned(),
                t.palette.muted,
            ),
        };
        ui.add(egui::Label::new(RichText::new(said).color(colour).size(t.text.small)).wrap());
    }

    /// The cores of the next run, as `label` names them: at most the machine's, one where the
    /// page is not isolated (and why on hover).
    pub(super) fn cores_ui(&mut self, ui: &mut Ui, label: &str) {
        let isolated = self.isolation.as_ref().is_none_or(|i| i.isolated);
        let mut cores = if isolated { self.cores } else { 1 };
        let response = ui
            .add_enabled_ui(isolated, |ui| {
                whole(ui, label, &mut cores, 1..=self.max_cores)
            })
            .inner;
        let response = match &self.isolation {
            Some(Isolation { why: Some(why), .. }) => {
                response.on_disabled_hover_text(format!("One core: {why}."))
            }
            _ => response,
        };
        if isolated && response.changed() {
            self.cores = cores;
            self.mode = self.planned();
        }
    }

    /// The lobule demo's inputs, enabled where `idle`: the scene, the lobule, its mesh, the
    /// duration and the cores.
    pub(super) fn lobule_inputs_ui(&mut self, ui: &mut Ui, idle: bool) {
        let t = theme_in(ui);
        let p = t.palette;
        let mut index = Scene::LOBULE
            .iter()
            .position(|s| *s == self.scene)
            .unwrap_or(0);
        let labels: Vec<&str> = Scene::LOBULE.iter().map(|s| s.label()).collect();
        let changed = ui
            .add_enabled_ui(idle, |ui| segmented(ui, &mut index, &labels, None))
            .inner
            .changed();
        if changed {
            self.choose(Scene::LOBULE[index]);
        }
        if let Some(hint) = self.scene.hint() {
            ui.add_space(4.0);
            ui.label(RichText::new(hint).color(p.muted).size(t.text.small));
        }
        let free = idle && !self.scene.is_slab();
        let mut lobule = if self.scene.is_slab() {
            Lobule::SLAB
        } else {
            self.lobule
        };
        ui.add_enabled_ui(free, |ui| {
            section(ui, "Lobule");
            number(ui, "Radius (µm)", &mut lobule.radius_um, 100.0..=600.0, 0);
            whole(ui, "Rings", &mut lobule.rings, 0..=4);
            number(ui, "Jitter", &mut lobule.jitter, 0.0..=0.25, 2);
            whole(ui, "Seed", &mut lobule.seed, 0..=9999);
            number(
                ui,
                "Central vein (µm)",
                &mut lobule.central_um,
                1.0..=200.0,
                0,
            );
            number(
                ui,
                "Portal veins (µm)",
                &mut lobule.portal_um,
                1.0..=200.0,
                0,
            );
            section(ui, "Mesh");
            number(ui, "Wall size (µm)", &mut lobule.wall_um, 2.0..=100.0, 0);
            number(
                ui,
                "Interior size (µm)",
                &mut lobule.interior_um,
                2.0..=200.0,
                0,
            );
        });
        if free {
            self.lobule = lobule;
        }
        ui.add_enabled_ui(idle, |ui| {
            section(ui, "Simulation");
            whole(ui, "Duration (min)", &mut self.minutes, 1..=1440);
            self.cores_ui(ui, "Cores");
        });
    }

    /// The panel's bar where the window is narrow: Run, Stop and the progress (the inputs in
    /// the side panel, which the title bar opens).
    pub fn bar_ui(&mut self, ui: &mut Ui) {
        let top = ui.max_rect();
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            self.buttons(ui);
            let room = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(vec2(room, 18.0), Sense::hover());
            self.paint_progress(ui, rect);
        });
        self.places.panel = top;
    }

    /// Run and Stop.
    pub(super) fn buttons(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let can_run = !self.phase.running() && self.phase != Phase::Settling;
        let run = ui
            .add_enabled_ui(can_run, |ui| {
                primary_button(ui, &format!("{}  Run", icons::PLAY))
            })
            .inner;
        run.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_run, "Run"));
        self.places.run = run.rect;
        if run.clicked() {
            self.start();
        }
        let can_stop = self.phase.running();
        let stop = ui
            .add_enabled(
                can_stop,
                egui::Button::new(format!("{}  Stop", icons::STOP))
                    .min_size(vec2(0.0, t.sizes.control_large)),
            )
            .on_disabled_hover_text("No run goes on");
        stop.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_stop, "Stop"));
        self.places.stop = stop.rect;
        if stop.clicked() {
            self.stop();
        }
    }

    /// The progress: a bar of the output times the store holds, and their count.
    pub(super) fn progress_bar(&self, ui: &mut Ui) {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
        self.paint_progress(ui, rect);
    }

    pub(super) fn paint_progress(&self, ui: &Ui, rect: Rect) {
        let t = theme_in(ui);
        let p = t.palette;
        let label = self
            .progress
            .map_or(String::new(), |(w, n)| format!("{w} / {n}"));
        let font = egui::FontId::monospace(t.text.small);
        let g = ui.painter().layout_no_wrap(label.clone(), font, p.muted);
        // the count's room is that of the longest it can be, so the bar keeps its length
        let room = ui
            .painter()
            .layout_no_wrap(
                "9999 / 9999".to_owned(),
                egui::FontId::monospace(t.text.small),
                p.muted,
            )
            .size()
            .x;
        let track = Rect::from_min_max(
            rect.left_center() - vec2(0.0, 3.0),
            egui::pos2(rect.right() - room - 8.0, rect.center().y + 3.0),
        );
        ui.painter().rect_filled(track, 3.0, p.line);
        if let Some((w, n)) = self.progress.filter(|(_, n)| *n > 0) {
            let f = (w as f32 / n as f32).clamp(0.0, 1.0);
            let mut done = track;
            done.set_width(track.width() * f);
            let fill: Color32 = if self.phase == Phase::Failed {
                p.error
            } else {
                p.accent
            };
            ui.painter().rect_filled(done, 3.0, fill);
        }
        ui.painter().galley(
            egui::pos2(
                rect.right() - g.size().x,
                rect.center().y - g.size().y / 2.0,
            ),
            g,
            p.muted,
        );
        let said = self
            .progress
            .map_or("No output time yet".to_owned(), |(w, n)| {
                format!("{w} of {n} output times")
            });
        let response = ui.interact(rect, ui.scope_id().with("run-progress"), Sense::hover());
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, &said));
    }

    /// Choose `scene` for the next run.
    pub(super) fn choose(&mut self, scene: Scene) {
        self.scene = scene;
        if matches!(self.phase, Phase::Ready) {
            self.status = ready_status(scene);
        }
    }
}

/// A row of a decimal input `value` within `range`, shown with `decimals`.
pub(crate) fn number(
    ui: &mut Ui,
    label: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    decimals: usize,
) -> egui::Response {
    let step = 10f64.powi(-(decimals as i32));
    input(ui, label, |ui| {
        ui.add(
            egui::DragValue::new(value)
                .range(range)
                .speed(step)
                .fixed_decimals(decimals),
        )
    })
}

/// A row of a whole-number input `value` within `range`.
pub(crate) fn whole(
    ui: &mut Ui,
    label: &str,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
) -> egui::Response {
    input(ui, label, |ui| {
        // a step of the keys and of a screen reader is a whole one (the drag's, slower, a
        // tenth: egui's own step would round back to the value)
        let id = ui.next_auto_id();
        // (a field held, as the form is while a run goes, takes no step)
        let enabled = ui.is_enabled();
        let focused = enabled && ui.memory(|m| m.has_focus(id));
        let steps = if !enabled {
            0
        } else {
            ui.input_mut(|i| {
                let mut steps = 0i64;
                i.consume_accesskit_action_requests(id, |r| match r.action {
                    Action::Increment => {
                        steps += 1;
                        true
                    }
                    Action::Decrement => {
                        steps -= 1;
                        true
                    }
                    _ => false,
                });
                if focused {
                    steps += i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as i64
                        - i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as i64;
                }
                steps
            })
        };
        if steps != 0 {
            let stepped = (i64::from(*value) + steps)
                .clamp(i64::from(*range.start()), i64::from(*range.end()));
            *value = stepped as u32;
        }
        let mut response = ui.add(egui::DragValue::new(value).range(range).speed(0.1));
        if enabled && ui.memory(|m| m.has_focus(id)) {
            // the arrows up and down step the value, never move the focus to another field (set
            // after the field, whose text edit sets a filter of its own; egui keeps it from the
            // field's second frame focused, which is drawn at once, before a key comes)
            if !ui.memory(|m| m.had_focus_last_frame(id)) {
                ui.ctx().request_repaint();
            }
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                );
            });
        }
        if steps != 0 {
            response.mark_changed();
        }
        response
    })
}

/// A row of the panel: `label`, then its input, at the row's right, read out by its label.
pub(crate) fn input(
    ui: &mut Ui,
    label: &str,
    add: impl FnOnce(&mut Ui) -> egui::Response,
) -> egui::Response {
    let response = row(ui, label, add);
    let name = label.to_owned();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, &name));
    response
}

/// A row of the panel: `label`, then its input, at the row's right (read out as the input
/// says itself). Its ids are of its label, which no other row of the form has: a line that comes
/// or goes above it takes the focus from no field.
pub(crate) fn row(
    ui: &mut Ui,
    label: &str,
    add: impl FnOnce(&mut Ui) -> egui::Response,
) -> egui::Response {
    let t = theme_in(ui);
    let id = ui.scope_id().with(("input", label));
    let own = egui::UiBuilder::new().scope_id(id);
    let row = |ui: &mut Ui| {
        ui.horizontal(|ui| {
            ui.set_min_height(t.sizes.control);
            ui.label(RichText::new(label).color(t.palette.muted));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_sized([72.0, t.sizes.control], |ui: &mut Ui| add(ui))
            })
            .inner
        })
        .inner
    };
    ui.scope_builder(own, row).inner
}

/// That the run is the page's: it goes with the page.
fn leaving_note(ui: &mut Ui) {
    let t = theme_in(ui);
    ui.add(
        egui::Label::new(
            RichText::new(
                "The run is in this page: leaving the page stops it, and its output times go \
                 with it.",
            )
            .color(t.palette.muted)
            .size(t.text.small),
        )
        .wrap(),
    );
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// A whole input of `value` (0 to 4), enabled where `enabled`.
    fn field(value: u32, enabled: bool) -> Harness<'static, u32> {
        Harness::new_ui_state(
            move |ui, value: &mut u32| {
                ui.add_enabled_ui(enabled, |ui| {
                    super::whole(ui, "Rings", value, 0..=4);
                });
            },
            value,
        )
    }

    #[test]
    fn a_whole_input_steps_by_its_arrow_keys_and_a_screen_reader_while_enabled() {
        let mut h = field(1, true);
        h.get_by_role_and_label(Role::SpinButton, "Rings").focus();
        h.run();
        h.key_press(egui::Key::ArrowUp);
        h.run();
        h.key_press(egui::Key::ArrowUp);
        h.run();
        assert_eq!(*h.state(), 3, "two whole steps up");
        h.key_press(egui::Key::ArrowDown);
        h.run();
        assert_eq!(*h.state(), 2);
        h.get_by_role_and_label(Role::SpinButton, "Rings")
            .increment_accesskit();
        h.run();
        assert_eq!(*h.state(), 3, "a screen reader's step");
    }

    #[test]
    fn a_held_whole_input_takes_no_step() {
        let mut h = field(1, false);
        h.get_by_role_and_label(Role::SpinButton, "Rings")
            .increment_accesskit();
        h.run();
        h.get_by_role_and_label(Role::SpinButton, "Rings").focus();
        h.run();
        h.key_press(egui::Key::ArrowUp);
        h.run();
        assert_eq!(*h.state(), 1, "a held field keeps its value");
    }
}

//! The panel of a run on a server: which server, the study's file there, the folder of the result
//! and the options, and what is known of the run.

use egui::{Color32, Key, Rect, RichText, ScrollArea, Ui, vec2};
use voxstrata_doc::builder::check::Engine;
use voxstrata_ui::widgets::form::{TextField, line_under};
use voxstrata_ui::widgets::section;
use voxstrata_ui::{icons, theme_in};

use super::{Server, ServerPart, taken};
use crate::app::build::Ask;
use crate::builder::Builder;
use crate::builder::run::{Target, pick, row};
use crate::new_run::ENGINES;

/// What a run on a server is of.
const OWN_FILE: &str = "The server runs the file it has. Studio cannot send it this study. What you \
                        changed here is not run unless you save it there.";

/// Where the panel has its controls, while they are shown, for the tests of a page.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Places {
    pub(super) target: Option<Rect>,
    pub(super) address: Option<Rect>,
    pub(super) study: Option<Rect>,
}

/// The choice of where the next run is: here, on `own`, or on a server. It `stays`
/// while one goes, or is about to.
pub(in crate::app) fn target_row(ui: &mut Ui, own: Target, part: &mut ServerPart, stays: bool) {
    let targets = [own, Target::Server];
    let at = ui.cursor().min;
    ui.add_enabled_ui(!stays, |ui| {
        let names = targets.map(Target::label);
        if let Some(picked) = pick(ui, "Target", usize::from(part.chosen), &names) {
            part.chosen = targets[picked] == Target::Server;
            // (what the window says of a run is of the other target now)
            ui.ctx().request_repaint();
        }
    });
    let end = egui::pos2(ui.max_rect().right(), ui.cursor().top());
    part.places.target = Some(Rect::from_min_max(at, end));
}

/// A row with a field for `text`: the field.
fn field(
    ui: &mut Ui,
    name: &'static str,
    hint: &str,
    unit: Option<&str>,
    text: &mut String,
) -> egui::Response {
    let muted = theme_in(ui).palette.muted;
    let mut drawn = None;
    row(ui, name, |ui| {
        let field = TextField {
            // (its own: what is said above it comes and goes while it is typed in)
            id: egui::Id::unique(("run-on-server", name)),
            name,
            hint,
            wrong: false,
            lines: 1,
        };
        let room = ui.available_width() - if unit.is_some() { 24.0 } else { 0.0 };
        ui.allocate_ui(vec2(room, ui.available_height()), |ui| {
            drawn = Some(field.show(ui, text));
        });
        if let Some(unit) = unit {
            ui.add_space(6.0);
            ui.label(RichText::new(unit).color(muted));
        }
    });
    drawn.unwrap_or_else(|| ui.label(""))
}

impl ServerPart {
    /// Draws the panel, `own` the other target there is and `above` what is over it; what its
    /// button asks.
    pub(in crate::app) fn panel(
        &mut self,
        ui: &mut Ui,
        builder: &mut Builder,
        own: Target,
        above: impl FnOnce(&mut Ui, &mut Builder),
    ) -> Option<Ask> {
        let mut stops = false;
        self.places = Places::default();
        let goes = self.goes();
        // (all of it can be reached, however low the window is)
        let shown = ScrollArea::vertical().id_salt("server-run").show(ui, |ui| {
            ui.set_width(ui.available_width());
            above(ui, builder);
            section(ui, "Run");
            ui.add_space(2.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            let stays = goes || self.wish.is_some();
            target_row(ui, own, self, stays);
            let p = theme_in(ui).palette;
            line_under(ui, (icons::INFO, p.muted), OWN_FILE, p.muted);
            // (they are of the next run)
            ui.add_enabled_ui(!goes, |ui| self.fields_ui(ui, builder));
            if let Some(run) = &mut self.run {
                stops = run.show(ui, builder);
            }
        });
        voxstrata_ui::widgets::scroll_fades(ui, &shown, theme_in(ui).palette.panel);
        let height = shown.content_size.y;
        if (self.height - height).abs() > 0.5 {
            self.height = height;
            ui.ctx().request_repaint();
        }
        stops.then_some(Ask::Stop)
    }

    fn fields_ui(&mut self, ui: &mut Ui, builder: &Builder) {
        let p = theme_in(ui).palette;
        let hint = "http://127.0.0.1:8787/";
        let address = field(ui, "Address", hint, None, &mut self.address);
        self.places.address = Some(address.rect);
        // the server is asked once the address is meant, and again with Enter
        let entered = address.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if entered || (address.lost_focus() && self.is_typed()) {
            self.meant = Some(self.address.clone());
            ui.ctx().request_repaint();
        }
        self.server_ui(ui);
        let hint = "studies/liver.json";
        let study = field(ui, "Study", hint, None, &mut self.fields.study);
        self.places.study = Some(study.rect);
        // (the folder that is taken where none is typed is what the empty field shows)
        let free = self.free(builder);
        field(ui, "Output", &free, None, &mut self.fields.out);
        let engine = ENGINES.iter().position(|(e, _)| *e == self.fields.engine);
        let names = ENGINES.map(|(_, name)| name);
        if let Some(picked) = pick(ui, "Engine", engine.unwrap_or(0), &names) {
            self.fields.engine = ENGINES[picked].0;
        }
        if self.fields.engine == Some(Engine::Voxel) {
            let edge = &mut self.fields.voxel_um;
            field(ui, "Voxel edge", "the study's", Some("\u{b5}m"), edge);
        }
        let threads = &mut self.fields.threads;
        field(ui, "Threads", "the server's", None, threads);
        // what is wrong with them, once there is a server they are for
        let is_here = matches!(&self.server, Server::Here(known) if known.runs);
        if is_here && !self.goes() {
            let info = (icons::INFO, p.muted);
            let wrong = (icons::WARNING_CIRCLE, p.error);
            match self.typed(builder) {
                // (a path that is not given yet is nothing wrong)
                Err(why) if self.fields.study.trim().is_empty() => {
                    line_under(ui, info, &why, p.text);
                }
                Err(why) => line_under(ui, wrong, &why, p.text),
                // (nor is what the last run wrote, though the next cannot go there)
                Ok(options) if self.is_taken(&options.out) && self.is_of_last(&options.out) => {
                    let word = format!(
                        "The output of the last run is in {}. Another run needs another folder.",
                        options.out
                    );
                    line_under(ui, info, &word, p.muted);
                }
                Ok(options) if self.is_taken(&options.out) => {
                    line_under(ui, wrong, &taken(&options.out), p.text);
                }
                Ok(_) => {}
            }
        }
    }

    /// What is known of the server, in the line under its address.
    fn server_ui(&mut self, ui: &mut Ui) {
        let p = theme_in(ui).palette;
        let said = |ui: &mut Ui, icon: &str, color: Color32, word: &str, text: Color32| {
            line_under(ui, (icon, color), word, text);
        };
        if self.is_typed() || self.server == Server::None {
            let word = self.refused().map(|off| off.why).unwrap_or_default();
            return said(ui, icons::INFO, p.muted, &word, p.muted);
        }
        match &self.server {
            Server::Asked => {
                let word = "Asking the server\u{2026}";
                said(ui, icons::CIRCLE_NOTCH, p.accent, word, p.muted);
            }
            Server::Here(known) if known.runs => {
                let word = format!("Connected: voxstrata {}", known.version);
                said(ui, icons::CHECK_CIRCLE, p.success, &word, p.muted);
            }
            server => {
                let asks =
                    *server == Server::Refused(voxstrata_compute::serve::ServeError::Unauthorized);
                let color = if asks { p.warning } else { p.error };
                let why = self.refused().map(|off| off.why).unwrap_or_default();
                said(ui, icons::WARNING_CIRCLE, color, &why, p.text);
                if asks && !self.token.open && ui.button("Give the token").clicked() {
                    self.token.ask(false);
                }
            }
        }
    }
}

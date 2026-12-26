//! What is typed to run a study on a server, and the form of the server's view that starts a run:
//! the study and the output directory (relative to the served directory), and optionally the
//! engine, the voxel edge and the threads. Enter starts, Escape closes; what the server refused
//! shows under the form. Build mode asks for the same in its panel of the run (`app/server_runs`),
//! and what is sent is made of `RunFields` for both.

use egui::RichText;
use voxstrata_compute::run::ServerOptions;
use voxstrata_compute::run::server::refusal;
use voxstrata_compute::serve::{Credential, RunRequest, Url};
use voxstrata_doc::builder::check::Engine;
use voxstrata_ui::widgets::{icon_button, primary_button};
use voxstrata_ui::{icons, text, theme, weight};

/// The title of the form.
pub const TITLE: &str = "New run";

/// What the form says where the server did not take the window's token.
pub const TOKEN_REFUSED: &str = "The server did not take the token.";

/// The engines offered: the study's own, or one named.
pub(crate) const ENGINES: [(Option<Engine>, &str); 3] = [
    (None, "The study's"),
    (Some(Engine::Voxel), "Voxels"),
    (Some(Engine::Fem), "Finite elements"),
];

/// What is typed to run a study on a server.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RunFields {
    /// The study's file and the folder of the result, as paths in the served directory.
    pub(crate) study: String,
    pub(crate) out: String,
    pub(crate) engine: Option<Engine>,
    /// The voxel edge, um, and the threads; empty where they are left to the study and the server.
    pub(crate) voxel_um: String,
    pub(crate) threads: String,
}

impl RunFields {
    /// The run on the server at `address`, asked with `token`; or what is wrong with it, and what to
    /// do.
    pub(crate) fn options(
        &self,
        address: &str,
        token: Option<Credential>,
    ) -> Result<ServerOptions, String> {
        let (edge, threads) = (self.voxel_um.trim(), self.threads.trim());
        let options = ServerOptions {
            address: address.to_owned(),
            token,
            study: self.study.trim().to_owned(),
            out: self.out.trim().to_owned(),
            engine: self.engine,
            // (what is no number is refused as one that is none of an edge or of threads)
            voxel_um: (!edge.is_empty()).then(|| edge.parse().unwrap_or(f64::NAN)),
            threads: (!threads.is_empty()).then(|| threads.parse().unwrap_or(0)),
        };
        match refusal(&options) {
            Some(why) => Err(why),
            None => Ok(options),
        }
    }
}

/// The form, kept between openings.
#[derive(Default)]
pub struct NewRunForm {
    /// Whether it shows.
    pub open: bool,
    fields: RunFields,
    /// Why the run did not start: the form's own check or the server's refusal.
    refusal: Option<String>,
    /// Whether the server is asked.
    starting: bool,
}

/// What the form was told.
pub enum NewRunAction {
    /// Nothing yet.
    None,
    /// Start this run.
    Start(RunRequest),
}

impl NewRunForm {
    /// Open the form.
    pub fn show_form(&mut self) {
        self.open = true;
        self.refusal = None;
        self.starting = false;
    }

    /// The run started: the form closes.
    pub fn started(&mut self) {
        self.open = false;
        self.starting = false;
        self.refusal = None;
    }

    /// The server refused the run: why, under the form.
    pub fn refused(&mut self, why: String) {
        self.starting = false;
        self.refusal = Some(why);
    }

    /// The server took the token it asked for: a refusal for want of it is over.
    pub fn token_taken(&mut self) {
        if self.refusal.as_deref() == Some(TOKEN_REFUSED) {
            self.refusal = None;
        }
    }

    /// Whether the server is asked.
    pub fn starting(&self) -> bool {
        self.starting
    }

    /// The form, when open, for the server at `server`.
    pub fn show(&mut self, ctx: &egui::Context, server: &Url) -> NewRunAction {
        if !self.open {
            return NewRunAction::None;
        }
        let t = theme(ctx);
        let p = t.palette;
        let mut action = NewRunAction::None;
        let mut submit = false;
        let response =
            voxstrata_ui::widgets::dialog(ctx, egui::Id::unique("new-run")).show(ctx, |ui| {
                // (in the window of a phone the labels and the fields share what it has)
                let width = 460.0f32.min(ctx.content_rect().width() - 48.0);
                ui.set_width(width);
                let labels = if width < 400.0 { 100.0 } else { 120.0 };
                let field = width - labels - 12.0;
                ui.horizontal(|ui| {
                    ui.label(text(TITLE, weight::SEMIBOLD).size(t.text.title));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(ui, icons::X, "Close", Some("Esc")).clicked() {
                            self.open = false;
                        }
                    });
                });
                ui.add_space(8.0);
                let mut first = None;
                egui::Grid::new("new-run-fields")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .min_col_width(labels)
                    .show(ui, |ui| {
                        let mut line =
                            |ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str| {
                                ui.label(RichText::new(label).color(p.muted));
                                let r = ui.add(
                                    egui::TextEdit::singleline(value)
                                        .hint_text(hint)
                                        .desired_width(field),
                                );
                                let name = label.to_owned();
                                r.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, &name)
                                });
                                submit |=
                                    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                ui.end_row();
                                r
                            };
                        first = Some(line(
                            ui,
                            "Study",
                            &mut self.fields.study,
                            "studies/liver.json",
                        ));
                        line(ui, "Output", &mut self.fields.out, "runs/liver");
                        ui.label(RichText::new("Engine").color(p.muted));
                        let shown = ENGINES
                            .iter()
                            .find(|(e, _)| *e == self.fields.engine)
                            .map_or("The study's", |(_, l)| l);
                        let combo = egui::ComboBox::from_id_salt("new-run-engine")
                            .selected_text(shown)
                            .width(field)
                            .show_ui(ui, |ui| {
                                for (engine, label) in ENGINES {
                                    ui.selectable_value(&mut self.fields.engine, engine, label);
                                }
                            });
                        combo.response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Engine")
                        });
                        ui.end_row();
                        line(
                            ui,
                            "Voxel edge (µm)",
                            &mut self.fields.voxel_um,
                            "the study's",
                        );
                        line(ui, "Threads", &mut self.fields.threads, "the server's");
                    });
                if let Some(first) = first
                    && ui.memory(|m| m.focused().is_none())
                    && self.fields.study.is_empty()
                {
                    first.request_focus();
                }
                if let Some(why) = &self.refusal {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(why).color(p.error)).wrap());
                }
                ui.add_space(10.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.starting {
                        "Starting…"
                    } else {
                        "Start"
                    };
                    let start = ui
                        .add_enabled_ui(!self.starting, |ui| primary_button(ui, label))
                        .inner;
                    submit |= start.clicked();
                    let cancel = egui::Button::new("Cancel")
                        .min_size(egui::vec2(0.0, t.sizes.control_large));
                    if ui.add(cancel).clicked() {
                        self.open = false;
                    }
                });
            });
        if response.should_close() {
            self.open = false;
        }
        if self.open && submit && !self.starting {
            match self.fields.options(server.as_str(), None) {
                Ok(options) => {
                    self.refusal = None;
                    self.starting = true;
                    action = NewRunAction::Start(options.request());
                }
                Err(why) => self.refusal = Some(why),
            }
        }
        action
    }
}

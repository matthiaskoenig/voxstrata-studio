//! A window that closes over a run: it asks, stops the run, and waits for its end.

use egui::RichText;
use voxstrata_ui::widgets::dialog;
use voxstrata_ui::{text, theme, weight};

use crate::app::StudioApp;
use crate::app::build::Question;

/// How far the window is with closing over a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Closing {
    #[default]
    No,
    /// The user is asked.
    Asked,
    /// The run is being stopped, and the window closes once it ended.
    Stopping,
}

impl StudioApp {
    /// Whether a run keeps the window open that is to close: then the user is asked, or was.
    pub(in crate::app) fn run_holds(&mut self) -> bool {
        if self.running.closing == Closing::No && self.running.goes() {
            self.running.closing = Closing::Asked;
        }
        self.running.closing != Closing::No
    }

    /// Whether the window waits for its run to end, to close then.
    pub(in crate::app) fn closes_soon(&self) -> bool {
        self.running.closing == Closing::Stopping
    }

    pub(super) fn follow_closing(&mut self, ctx: &egui::Context) {
        if self.running.closing == Closing::No || self.running.goes() {
            return;
        }
        let stopped = std::mem::take(&mut self.running.closing) == Closing::Stopping;
        ctx.request_repaint();
        // (one that ended while the user was asked leaves nothing to ask: the window stays)
        if stopped {
            self.close_now();
        }
    }

    /// Asks what is to be asked about runs, over whatever the window shows.
    pub(in crate::app) fn run_dialogs(&mut self, ctx: &egui::Context) {
        match self.running.closing {
            Closing::No => self.ask_runs_folder(ctx),
            Closing::Asked => self.ask_stop(ctx),
            Closing::Stopping => stopping(ctx),
        }
    }

    fn ask_stop(&mut self, ctx: &egui::Context) {
        let of = self.running.run.as_ref().and_then(|run| run.of.as_ref());
        let name = of.map_or("A study", |of| of.name.as_str());
        let question = Question {
            id: "stop-and-close",
            title: "Stop the run and close?".into(),
            body: vec![format!(
                "{name} is running on this machine. What is written of its result by then stays in \
                 its folder."
            )],
            buttons: &["Stop and close", "Cancel"],
            focus: 1,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) => {
                self.running.closing = Closing::Stopping;
                self.stop_run();
                ctx.request_repaint();
            }
            Some(_) => {
                self.running.closing = Closing::No;
                // (what was given up was given up for this)
                self.build.keep_open();
            }
        }
    }
}

/// Says over the window that it closes once the run ended.
fn stopping(ctx: &egui::Context) {
    let t = theme(ctx);
    let id = egui::Id::unique("stopping-the-run");
    dialog(ctx, id).show(ctx, |ui| {
        ui.set_width(400.0f32.min(ctx.content_rect().width() - 64.0));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(egui::Spinner::new().size(16.0));
            let title = text("Stopping the run\u{2026}", weight::SEMIBOLD);
            ui.label(title.size(t.text.title));
        });
        ui.add_space(6.0);
        let what = "Studio closes as soon as the simulator has ended.";
        ui.add(egui::Label::new(RichText::new(what).color(t.palette.muted)).wrap());
    });
}

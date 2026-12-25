//! A window that closes over a run or the build of a mesh: it asks, stops them, and waits for
//! their end.

use crate::app::StudioApp;
use crate::app::build::Question;
use crate::app::closing::waiting;

/// How far the window is with closing over a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Closing {
    #[default]
    No,
    /// The user is asked.
    Asked,
    /// They are being stopped, and the window closes once they ended.
    Stopping,
}

impl StudioApp {
    /// Whether a run or a mesh that is built keeps the window open that is to close: then the user
    /// is asked, or was.
    pub(in crate::app) fn run_holds(&mut self) -> bool {
        if self.running.closing == Closing::No && self.running.works() {
            self.running.closing = Closing::Asked;
        }
        self.running.closing != Closing::No
    }

    /// Whether the window waits for what works in it to end, to close then.
    pub(in crate::app) fn closes_soon(&self) -> bool {
        self.running.closing == Closing::Stopping
    }

    pub(super) fn follow_closing(&mut self, ctx: &egui::Context) {
        if self.running.closing == Closing::No || self.running.works() {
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
            Closing::Stopping => {
                let title = match self.running.runs_here() {
                    true => "Stopping the run\u{2026}",
                    false => "Stopping the mesh\u{2026}",
                };
                let body = "Studio closes as soon as the simulator has ended.";
                waiting(ctx, "stopping-the-run", title, body, None);
            }
        }
    }

    fn ask_stop(&mut self, ctx: &egui::Context) {
        let of = self.running.run.as_ref().and_then(|run| run.of.as_ref());
        let name = of.map_or("A study", |of| of.name.as_str());
        let mut body = Vec::new();
        let (runs, meshes) = (self.running.runs_here(), self.running.meshes());
        if runs {
            body.push(format!(
                "{name} is running on this machine. What is written of its result by then stays in \
                 its folder."
            ));
        }
        if meshes {
            let of = self.running.mesh.build.of.as_ref();
            let name = of.map_or("a study", |of| of.name.as_str());
            body.push(format!(
                "The mesh of {name} is being built. Nothing of it is kept."
            ));
        }
        let title = match (runs, meshes) {
            (true, true) => "Stop the run and the mesh, and close?",
            (false, true) => "Stop the mesh and close?",
            _ => "Stop the run and close?",
        };
        let question = Question {
            id: "stop-and-close",
            title: title.into(),
            body,
            buttons: &["Stop and close", "Cancel"],
            focus: 1,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) => {
                self.running.closing = Closing::Stopping;
                self.stop_run();
                self.stop_mesh();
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

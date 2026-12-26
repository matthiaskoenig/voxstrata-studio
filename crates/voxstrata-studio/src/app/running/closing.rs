//! A window that closes over a run, the build of a mesh or a simulation of the model editor: it
//! asks, stops them, and waits for their end.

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
    /// Whether a run, a mesh that is built or a simulation of the model editor keeps the window open
    /// that is to close: then the user is asked, or was.
    pub(in crate::app) fn run_holds(&mut self) -> bool {
        let works = self.running.works() || self.model_editor.simulates();
        if self.running.closing == Closing::No && works {
            self.running.closing = Closing::Asked;
        }
        self.running.closing != Closing::No
    }

    /// Whether the window waits for what works in it to end, to close then.
    pub(in crate::app) fn closes_soon(&self) -> bool {
        self.running.closing == Closing::Stopping
    }

    pub(super) fn follow_closing(&mut self, ctx: &egui::Context) {
        let works = self.running.works() || self.model_editor.simulates();
        if self.running.closing == Closing::No || works {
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
        let simulates = self.model_editor.simulates();
        if simulates {
            let what =
                "A simulation of the model editor is running. Nothing of its result is kept.";
            body.push(what.into());
        }
        let all = [
            (runs, "the run"),
            (meshes, "the mesh"),
            (simulates, "the simulation"),
        ];
        let all: Vec<_> = all.iter().filter(|(on, _)| *on).map(|(_, w)| *w).collect();
        let title = match all.as_slice() {
            [first @ .., last] if !first.is_empty() => {
                format!("Stop {} and {last}, and close?", first.join(", "))
            }
            // (one that ended just now is still asked about in this pass)
            all => format!("Stop {} and close?", all.first().unwrap_or(&"the run")),
        };
        let question = Question {
            id: "stop-and-close",
            title,
            body,
            buttons: &["Stop and close", "Cancel"],
            focus: 1,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) => {
                self.running.closing = Closing::Stopping;
                // what the question named, and no more: a run on a server goes on there
                if let Some(run) = self.running.run.as_mut().filter(|run| run.goes()) {
                    run.runner.stop();
                }
                self.stop_mesh();
                // (together with these, while the window still draws)
                if self.model_editor.simulates() {
                    self.model_editor.stop();
                }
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

//! From a click on Run to the start: the check, the folder of runs, the save, and what is sent.

use std::path::{Path, PathBuf};

use voxstrata_compute::run::{LocalOptions, RunRequest, TargetOptions};
use voxstrata_ui::widgets::ToastKind;

use super::closing::Closing;
use super::meshing::MeshWish;
use crate::app::StudioApp;
use crate::app::build::Question;
use crate::app::run_store::Opens;
use crate::app::start::FolderFor;
use crate::builder::run::RunOf;
use crate::builder::{Builder, Place};

/// How far a click on Run is.
pub(super) enum Wish {
    /// The study is checked, or a save before this one goes.
    Asked,
    /// The user is asked for the folder of runs, by a question and then by the system's dialog.
    Runs { picking: bool },
    /// The study is new and is saved in a folder first.
    Place,
    /// The study is saved; this is run then.
    Saving(Box<(RunRequest, RunOf)>),
}

impl StudioApp {
    /// Runs the study as it is now, once it is checked and saved.
    pub(in crate::app) fn ask_run(&mut self) {
        if self.running.server.chosen {
            return self.ask_server_run();
        }
        if self.running.page.is_some() {
            return self.ask_page_run();
        }
        let Some(builder) = &mut self.builder else {
            return;
        };
        if self.running.wish.is_some() || self.running.closing != Closing::No {
            return;
        }
        // (a table is put in order first: what is checked is what is saved)
        builder.sort_points_left();
        self.running.wish = Some((builder.document(), Wish::Asked));
        self.base.ctx.request_repaint();
    }

    /// Stops the run.
    pub(in crate::app) fn stop_run(&mut self) {
        if self.running.server.chosen {
            return self.running.server.stop();
        }
        if let Some(page) = &mut self.running.page {
            return page.stop();
        }
        if let Some(run) = &mut self.running.run {
            run.runner.stop();
        }
    }

    /// Forgets that Run was asked for: the study is left, or was not saved.
    pub(in crate::app) fn drop_wish(&mut self) -> bool {
        let on_server = self.running.server.drop_wish();
        if let Some(page) = &mut self.running.page {
            return page.drop_wish() || on_server;
        }
        self.running.mesh.wish = None;
        self.running.wish.take().is_some() || on_server
    }

    fn no_run(&mut self, ctx: &egui::Context, why: &str) {
        self.running.wish = None;
        self.note(
            ctx,
            ToastKind::Error,
            format!("The study does not run. {why}"),
        );
    }

    /// Goes on with a click on Run as far as it goes now.
    pub(super) fn follow_wish(&mut self, ctx: &egui::Context) {
        let Some((document, Wish::Asked)) = &self.running.wish else {
            return;
        };
        let document = *document;
        let Some(builder) = self.builder.as_mut().filter(|b| b.document() == document) else {
            self.running.wish = None;
            return;
        };
        // (a simulator that is being set is looked for once the settings are closed)
        if self.build.saves_go() || self.settings.shown() {
            return;
        }
        builder.sort_points_left();
        self.running.judge(builder);
        match self.running.off_now(builder) {
            Some(off) if off.waits => return,
            Some(off) => return self.no_run(ctx, &off.why),
            None => {}
        }
        let Some(runs) = self.settings().runs.clone() else {
            self.running.wish = Some((document, Wish::Runs { picking: false }));
            return;
        };
        let Some(builder) = &self.builder else {
            return;
        };
        let Place::Disk(path) = builder.place.clone() else {
            // (where it is saved its files are looked at anew, and it is checked again)
            self.running.wish = Some((document, Wish::Place));
            return self.ask_study_folder();
        };
        let (request, of) = match self.request(&path, runs) {
            Ok(sent) => sent,
            Err(why) => return self.no_run(ctx, &why),
        };
        let revision = of.revision;
        if !self.builder.as_ref().is_some_and(Builder::unsaved) {
            self.running.wish = None;
            return self.start_run(request, of);
        }
        self.running.wish = Some((document, Wish::Saving(Box::new((request, of)))));
        // what is written is that same revision: nothing was edited in between
        self.save_study_to(path);
        debug_assert_eq!(
            self.builder.as_ref().map(|b| b.doc.revision()),
            Some(revision)
        );
    }

    /// The study in the file `path` as it is now, as a run gets it.
    fn request(&self, path: &Path, runs: PathBuf) -> Result<(RunRequest, RunOf), String> {
        let missing = || "Something it needs is not known any more. Try again.".to_owned();
        let builder = self.builder.as_ref().ok_or_else(missing)?;
        let judged = self.running.judged.as_ref().ok_or_else(missing)?;
        let Some(Ok(simulator)) = &self.running.simulator.found else {
            return Err(missing());
        };
        let folder = path.parent().unwrap_or(path);
        let scene = builder.scene_beside(path);
        let scene = scene.as_deref().and_then(Path::parent).unwrap_or(folder);
        let absolute = builder.doc.absolute(folder, scene);
        let (study, scene) = absolute.map_err(|why| why.to_string())?;
        let options = LocalOptions {
            simulator: simulator.path.clone(),
            runs,
            ..judged.options.clone()
        };
        let request = RunRequest {
            name: builder.name(),
            study,
            scene,
            files: Vec::new(),
            options: TargetOptions::Local(options),
        };
        let of = RunOf {
            document: builder.document(),
            revision: builder.doc.revision(),
            name: builder.name(),
        };
        Ok((request, of))
    }

    fn start_run(&mut self, request: RunRequest, of: RunOf) {
        let Some(run) = &mut self.running.run else {
            return;
        };
        run.start(request, of);
        self.running.opens = Opens::of(run);
        // (its panel is where it is stopped)
        if let Some(builder) = &mut self.builder {
            builder.outline_shown = true;
        }
        self.base.ctx.request_repaint();
    }

    /// The study `of`, its document and revision, was saved: it is run where it was saved for that.
    pub(in crate::app) fn saved_for_run(&mut self, of: (u64, u64)) {
        match self.running.wish.take() {
            Some((_, Wish::Saving(sent))) if (sent.1.document, sent.1.revision) == of => {
                self.start_run(sent.0, sent.1);
            }
            // a new study has its folder now
            Some((document, Wish::Place)) if document == of.0 => {
                self.running.wish = Some((document, Wish::Asked));
            }
            other => self.running.wish = other,
        }
    }

    /// The folder of runs was chosen, or none was.
    pub(in crate::app) fn runs_chosen(&mut self, folder: Option<PathBuf>) {
        if let Some(folder) = &folder {
            let mut settings = self.settings().clone();
            settings.runs = Some(folder.clone());
            self.set_settings(settings);
        }
        if let Some((document, Wish::Runs { .. })) = self.running.wish {
            self.running.wish = folder.as_ref().map(|_| (document, Wish::Asked));
        }
        if let Some((document, MeshWish::Runs { .. })) = self.running.mesh.wish {
            self.running.mesh.wish = folder.map(|_| (document, MeshWish::Asked));
        }
    }

    pub(super) fn ask_runs_folder(&mut self, ctx: &egui::Context) {
        let of_run = matches!(self.running.wish, Some((_, Wish::Runs { picking: false })));
        let of_mesh = MeshWish::Runs { picking: false };
        let of_mesh = matches!(self.running.mesh.wish, Some((_, wish)) if wish == of_mesh);
        if !of_run && !of_mesh {
            return;
        }
        let question = Question {
            id: "folder-of-runs",
            title: "Where are runs kept?".into(),
            body: vec![
                "Each run gets a folder of its own in the one you choose, with the study as it ran \
                 and its result. The meshes of scenes are kept there too. The settings keep your \
                 choice."
                    .into(),
            ],
            buttons: &["Choose the folder", "Cancel"],
            focus: 0,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) if self.folders.in_flight() > 0 => {
                let why = "A folder is being chosen already. Finish or cancel that first.";
                if of_run {
                    self.no_run(ctx, why);
                }
                if of_mesh {
                    self.no_mesh(ctx, why);
                }
            }
            Some(0) => {
                if let Some((_, wish)) = self.running.wish.as_mut().filter(|_| of_run) {
                    *wish = Wish::Runs { picking: true };
                }
                if let Some((_, wish)) = self.running.mesh.wish.as_mut().filter(|_| of_mesh) {
                    *wish = MeshWish::Runs { picking: true };
                }
                self.ask_folder(FolderFor::Runs);
            }
            Some(_) => {
                if of_run {
                    self.running.wish = None;
                }
                if of_mesh {
                    self.running.mesh.wish = None;
                }
            }
        }
    }
}

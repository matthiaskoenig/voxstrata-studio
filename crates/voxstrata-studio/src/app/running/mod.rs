//! A study of Build mode run on this machine: when Run is on, what happens from the click to the
//! start, the store of the run in the views, and a window that closes over a run.
//!
//! What runs is what was checked. A click waits until the study is checked and the user said where it
//! goes; an edit until then is part of it, and is checked first. The study is then taken as it is at
//! that moment: its check, what this machine says of it, the bytes that are saved and what the
//! simulator is given are of one revision. An edit after that, while it is saved, changes none of it.

mod closing;
mod lookup;
mod meshing;
mod options;
mod store;
mod wish;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use egui::Ui;
use voxstrata_compute::find::{self, FindError, Simulator, Stop, VERSION_WITHIN};
use voxstrata_compute::process::Wake;
use voxstrata_compute::run::Runner;
use voxstrata_compute::run::local::LocalRunner;
use voxstrata_doc::builder::check::Engine;
use voxstrata_doc::command::Part;
use voxstrata_ui::widgets::section;

use self::closing::Closing;
use self::lookup::Lookup;
use self::meshing::{Kept, Meshing};
use self::options::{Judged, Options, judge, row, show_options};
use self::store::Opens;
use self::wish::Wish;
use super::StudioApp;
use super::build::Ask;
use crate::builder::mesh_build::MeshAsk;
use crate::builder::run::{BuilderRun, Phase, Target};
use crate::builder::{Builder, named};
use crate::settings::Environment;

/// Makes what runs studies; it is given what wakes the window.
pub type MakeRunner = Box<dyn FnOnce(Wake) -> Box<dyn Runner>>;

/// How soon the window looks again at what no thread wakes it for.
const LOOK_AGAIN: Duration = Duration::from_millis(50);

/// Why Run is off.
#[derive(Clone, Debug, PartialEq)]
struct Off {
    /// The reason, and what to do.
    why: String,
    /// Whether it goes by itself in a moment: a click waits for that.
    waits: bool,
}

/// The runs of the window.
#[derive(Default)]
pub(super) struct RunPart {
    make: Option<MakeRunner>,
    /// The run, once Build mode was shown.
    run: Option<BuilderRun>,
    options: Options,
    /// The document the options are of.
    options_of: u64,
    judged: Option<Judged>,
    simulator: Lookup<Option<PathBuf>, Simulator>,
    /// Ends the lookup under way.
    stop: Stop,
    compiler: Lookup<Engine, PathBuf>,
    /// Why Run is off as the window shows it. It stays through the moment a check takes.
    off: Option<Off>,
    /// The document Run was asked for, and how far that is.
    wish: Option<(u64, Wish)>,
    /// The meshes of scenes.
    mesh: Meshing,
    opens: Opens,
    closing: Closing,
    /// The height its panel needs for some lines of the log, as it was drawn last, points.
    height: f32,
}

impl RunPart {
    /// Whether nothing is looked for, saved or opened. A run that goes does not count.
    pub(super) fn settled(&self) -> bool {
        self.simulator.reads.in_flight() == 0
            && self.compiler.reads.in_flight() == 0
            && self.wish.is_none()
            && self.opens.reads.in_flight() == 0
            && self.mesh.settled()
    }

    /// Whether a question waits for its answer, or the window waits to close.
    pub(super) fn asks(&self) -> bool {
        self.closing != Closing::No
            || self.mesh.asks()
            || matches!(self.wish, Some((_, Wish::Runs { picking: false })))
    }

    /// Whether nothing was run yet: its panel is then as small as what it says.
    pub(super) fn idle(&self) -> bool {
        self.run.as_ref().is_none_or(|run| run.state == Phase::Idle)
    }

    /// The height its panel needs, points.
    pub(super) fn height(&self) -> Option<f32> {
        Some(self.height)
    }

    /// Whether a run goes.
    pub(super) fn goes(&self) -> bool {
        self.run.as_ref().is_some_and(BuilderRun::goes)
    }

    /// Whether a mesh is being built.
    pub(super) fn meshes(&self) -> bool {
        self.mesh.build.goes()
    }

    /// The meshes kept in the folder of runs, for the settings.
    pub(super) fn meshes_kept(&mut self) -> &mut Kept {
        &mut self.mesh.kept
    }

    /// Whether anything works here that a window which closes would end.
    fn works(&self) -> bool {
        self.goes() || self.meshes()
    }

    /// Whether Run is on; else why not.
    pub(super) fn state(&self) -> Result<(), String> {
        if self.wish.is_some() {
            return Err("The study runs in a moment: it is checked and saved first.".into());
        }
        self.off.as_ref().map_or(Ok(()), |off| Err(off.why.clone()))
    }

    /// Draws the panel of the run; what its button asks.
    pub(super) fn panel(&mut self, ui: &mut Ui, builder: &mut Builder) -> Option<Ask> {
        self.run.as_ref()?;
        let top = ui.max_rect().top();
        let mesh = self.mesh_panel(ui, builder).map(|ask| match ask {
            MeshAsk::Build => Ask::Mesh,
            MeshAsk::Stop => Ask::StopMesh,
        });
        mesh.or(self.run_panel(ui, builder, top))
    }

    /// Draws the run under what begins at `top`.
    fn run_panel(&mut self, ui: &mut Ui, builder: &mut Builder, top: f32) -> Option<Ask> {
        let RunPart {
            run,
            options,
            judged,
            height,
            ..
        } = self;
        let run = run.as_mut()?;
        let is_under = ui.cursor().top() > top;
        section(ui, "Run");
        ui.add_space(2.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        row(ui, "Target", |ui| {
            ui.label(run.target.label());
        });
        // (they are of the next run)
        ui.add_enabled_ui(!run.goes(), |ui| {
            if let Some(judged) = judged {
                show_options(ui, options, judged);
            }
        });
        let stop = run.show(ui, builder);
        // (without a log the mesh over it takes no room from it either)
        let ends = run.log_ends.or(is_under.then(|| ui.cursor().top()));
        let least = ends.map_or(0.0, |ends| ends - top);
        if *height != least {
            *height = least;
            ui.ctx().request_repaint();
        }
        stop.then_some(Ask::Stop)
    }

    /// Looks at the study as it is now, where that is not done yet.
    fn judge(&mut self, builder: &Builder) {
        if self.options_of != builder.document() {
            self.options_of = builder.document();
            self.options = Options::default();
        }
        let Some(checked) = builder.current() else {
            return;
        };
        let of = (builder.check_id(), self.options.clone());
        if self.judged.as_ref().is_some_and(|judged| judged.of == of) {
            return;
        }
        let [study, scene] = [Part::Study, Part::Scene].map(|part| builder.doc.value(part));
        self.judged = Some(judge(of, checked, study, scene));
    }

    /// Why the study does not run now; none: it does, with what is judged and found.
    fn off_now(&self, builder: &Builder) -> Option<Off> {
        let off = |why: String| Some(Off { why, waits: false });
        let waits = |why: &str| {
            let why = why.to_owned();
            Some(Off { why, waits: true })
        };
        if builder.doc.read_only() {
            let unknown = builder.doc.unknown();
            return off(format!(
                "This version of Studio does not know {}, and does not run what it cannot check. \
                 Open the study with a newer version, or take {} out in a text editor.",
                named(&builder.doc, unknown),
                if unknown.len() == 1 { "it" } else { "them" }
            ));
        }
        if self.goes() {
            return off("A run is going. Stop it first.".into());
        }
        if builder.current().is_none() {
            return waits("The study is being checked.");
        }
        if let Some(error) = builder.first_error() {
            return off(error);
        }
        let judged = self.judged.as_ref();
        let judged =
            judged.filter(|judged| judged.of == (builder.check_id(), self.options.clone()));
        let Some(judged) = judged else {
            return waits("The study is being checked.");
        };
        if let Some(why) = &judged.refused {
            return off(why.clone());
        }
        match &self.simulator.found {
            None => return waits("Studio looks for the simulator."),
            Some(Err(why)) => {
                return off(format!("{why} Name the simulator in the Settings."));
            }
            Some(Ok(_)) => {}
        }
        if judged.compiler.is_some() {
            // (one of another engine says nothing of this)
            match self.compiler.of(judged.compiler.as_ref()) {
                None => return waits("Studio looks for the compiler."),
                Some(Err(why)) => return off(why.clone()),
                Some(Ok(_)) => {}
            }
        }
        None
    }
}

/// What a lookup that failed says.
fn said(error: FindError) -> String {
    error.to_string()
}

impl StudioApp {
    /// The window, whose studies are run by what `make` makes in place of the runner of this
    /// machine.
    pub fn with_runner(mut self, make: MakeRunner) -> StudioApp {
        self.running.make = Some(make);
        self
    }

    /// The run of the window, once a study was open: the one that goes, or the last.
    pub fn study_run(&self) -> Option<&BuilderRun> {
        self.running.run.as_ref()
    }

    // --- in every pass --------------------------------------------------------------------------

    /// Follows the run and a click on Run, whether the window is drawn or not.
    pub(super) fn follow_runs(&mut self, ctx: &egui::Context) {
        if self.builder.is_none() {
            return self.follow_meshes_kept(ctx);
        }
        self.make_runner(ctx);
        let ended = self.running.run.as_mut().is_some_and(BuilderRun::follow);
        self.follow_run_store(ctx, ended);
        self.look(ctx);
        self.follow_meshing(ctx);
        self.follow_wish(ctx);
        self.follow_closing(ctx);
        if let Some(builder) = &self.builder {
            let off = self.running.off_now(builder);
            // (a check mostly takes a moment: the button does not blink with every key)
            if !off.as_ref().is_some_and(|off| off.waits) || builder.checking() {
                self.running.off = off;
            }
        }
        if !self.running.settled() {
            // (a thread that panicked wakes nobody)
            ctx.request_repaint_after(LOOK_AGAIN);
        }
    }

    fn make_runner(&mut self, ctx: &egui::Context) {
        if self.running.run.is_some() {
            return;
        }
        let wake: Wake = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        let runner = match self.running.make.take() {
            Some(make) => make(wake),
            None => {
                let env = self.settings.environment();
                Box::new(LocalRunner::new(wake).with_env(env))
            }
        };
        self.running.run = Some(BuilderRun::new(Target::ThisMachine, runner));
    }

    /// Looks for what a run needs: the simulator the settings or the environment name, and the
    /// compiler for a study that needs one. What was not found is looked for again as the user
    /// comes back to the window: they may have put it there.
    fn look(&mut self, ctx: &egui::Context) {
        let returned = |e: &egui::Event| matches!(e, egui::Event::WindowFocused(true));
        let again = ctx.input(|i| i.events.iter().any(returned));
        let part = &mut self.running;
        part.simulator.follow();
        part.compiler.follow();
        if let Some(builder) = &self.builder {
            part.judge(builder);
        }
        // (a program is started for its version: not for a name that is still being typed)
        if !self.settings.is_read() || self.settings.shown() {
            return;
        }
        let env: Environment = self.settings.environment();
        let setting = self.settings.simulator();
        if part.simulator.asked.as_ref() != Some(&setting) {
            part.stop.stop();
            part.stop = Stop::default();
        }
        let stop = part.stop.clone();
        let (of, with) = (setting.clone(), env.clone());
        part.simulator.ask(ctx, setting, again, move || {
            find::simulator_within(of.as_deref(), &*with, VERSION_WITHIN, &stop).map_err(said)
        });
        if let Some(engine) = part.judged.as_ref().and_then(|judged| judged.compiler) {
            let look = move || find::compiler(engine, &*env).map_err(said);
            part.compiler.ask(ctx, engine, again, look);
        }
    }
}

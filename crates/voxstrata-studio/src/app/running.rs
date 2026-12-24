//! A study of Build mode run on this machine: when Run is on, what happens from the click to the
//! start, the store of the run in the views, and a window that closes over a run.
//!
//! What runs is what was checked. A click takes the study as it is at that moment: its check, what
//! this machine says of it and the bytes that are saved are of one revision, and so is what the
//! simulator is given. An edit after the click changes none of it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{RichText, Ui, vec2};
use voxstrata_compute::find::{self, FindError, Simulator, Stop, VERSION_WITHIN};
use voxstrata_compute::process::Wake;
use voxstrata_compute::run::local::{LocalRunner, compiler_needed, refusal};
use voxstrata_compute::run::{
    Device, LocalOptions, RunEnd, RunRequest, Runner, StoreAt, TargetOptions,
};
use voxstrata_doc::builder::check::{Checked, Engine};
use voxstrata_doc::command::Part;
use voxstrata_ui::widgets::form::{Choice, ChoiceBox, TextField, line_under};
use voxstrata_ui::widgets::{ToastKind, dialog, readable_unit, section};
use voxstrata_ui::{icons, text, theme, theme_in, weight};

use super::StudioApp;
use super::build::{Ask, Question};
use super::start::FolderFor;
use crate::builder::checks::CheckId;
use crate::builder::run::{BuilderRun, Phase, Progress, RunOf, Target};
use crate::builder::{Builder, Place, named};
use crate::dataset::Dataset;
use crate::reads::Reads;
use crate::settings::Environment;

/// Makes what runs studies; it is given what wakes the window.
pub type MakeRunner = Box<dyn FnOnce(Wake) -> Box<dyn Runner>>;

/// How often the store of a run is opened until it holds a time.
const OPEN_EVERY: Duration = Duration::from_millis(250);

/// How often it is tried once the run ended.
const TRIES_AFTER: u32 = 4;

/// How soon the window looks again at what no thread wakes it for.
const LOOK_AGAIN: Duration = Duration::from_millis(50);

/// What the user chose of a run on this machine. What is not for the study is not used.
#[derive(Clone, Debug, Default, PartialEq)]
struct Options {
    engine: Option<Engine>,
    device: Device,
    /// The edge of the voxels as it is typed, um.
    edge: String,
}

/// What may be chosen for a study, as this machine takes it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Offer {
    /// The study's own engine.
    own: Option<Engine>,
    /// The engine it can be run with in place of its own.
    other: Option<Engine>,
    /// The devices beside the automatic choice.
    devices: Vec<Device>,
}

/// Why Run is off.
#[derive(Clone, Debug, PartialEq)]
struct Off {
    /// The reason, and what to do.
    why: String,
    /// Whether it goes by itself in a moment: a click waits for that.
    waits: bool,
}

/// What is known of the study of one check with some options.
struct Judged {
    of: (CheckId, Options),
    offer: Offer,
    /// The options it is run with. (The simulator and the folder are not in them yet.)
    options: LocalOptions,
    /// Why this machine does not run it.
    refused: Option<String>,
    /// Whether that is about the options and not about the study.
    of_options: bool,
    /// The engine whose compiler it needs.
    compiler: Option<Engine>,
}

/// Something looked for away from the window's thread: what was asked, and the answer.
struct Lookup<K, T> {
    asked: Option<K>,
    found: Option<Result<T, String>>,
    reads: Reads<(K, Result<T, String>)>,
}

impl<K, T: Send + 'static> Default for Lookup<K, T>
where
    K: Send + 'static,
{
    fn default() -> Self {
        Lookup {
            asked: None,
            found: None,
            reads: Reads::default(),
        }
    }
}

impl<K: Clone + PartialEq + Send + 'static, T: Send + 'static> Lookup<K, T> {
    /// Takes the answer to what was asked last.
    fn follow(&mut self) {
        for (of, found) in self.reads.take() {
            if self.asked.as_ref() == Some(&of) {
                self.found = Some(found);
            }
        }
        if let Some(why) = self.reads.panics().pop() {
            self.found = Some(Err(format!("Studio failed while it looked: {why}.")));
        }
    }

    /// Looks for `of` with `look`, unless that is known or being looked for. One that was not
    /// found is looked for `again`.
    fn ask(
        &mut self,
        ctx: &egui::Context,
        of: K,
        again: bool,
        look: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) {
        let failed = matches!(self.found, Some(Err(_)));
        if self.asked.as_ref() == Some(&of) && !(again && failed) {
            return;
        }
        self.asked = Some(of.clone());
        self.found = None;
        let ctx = ctx.clone();
        self.reads.spawn(async move {
            let found = look();
            ctx.request_repaint();
            (of, found)
        });
    }
}

/// How far a click on Run is.
enum Wish {
    /// The study is checked, or a save before this one goes.
    Asked,
    /// The user is asked for the folder of runs, by a question and then by the system's dialog.
    Runs { picking: bool },
    /// The study is new and is saved in a folder first.
    Place,
    /// The study is saved; this is run then.
    Saving(Box<(RunRequest, RunOf)>),
}

/// How far the window is with closing over a run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Closing {
    #[default]
    No,
    /// The user is asked.
    Asked,
    /// The run is being stopped, and the window closes once it ended.
    Stopping,
}

/// The store of a run on its way into the views.
#[derive(Default)]
struct Opens {
    /// The number of the run it is of.
    number: u64,
    /// Its folder, once it was shown.
    shown: Option<String>,
    reads: Reads<(u64, Result<Dataset, String>)>,
    next: Option<Instant>,
    /// How often it was tried since the run ended.
    tried: u32,
    /// Why it did not open the last time.
    failed: Option<String>,
    /// Whether nothing more is to be done.
    done: bool,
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
    opens: Opens,
    closing: Closing,
}

impl RunPart {
    /// Whether nothing is looked for, saved or opened. A run that goes does not count.
    pub(super) fn settled(&self) -> bool {
        self.simulator.reads.in_flight() == 0
            && self.compiler.reads.in_flight() == 0
            && self.wish.is_none()
            && self.opens.reads.in_flight() == 0
    }

    /// Whether a question waits for its answer, or the window waits to close.
    pub(super) fn asks(&self) -> bool {
        self.closing != Closing::No || matches!(self.wish, Some((_, Wish::Runs { picking: false })))
    }

    /// Whether nothing was run yet: its panel is then as small as what it says.
    pub(super) fn idle(&self) -> bool {
        self.run.as_ref().is_none_or(|run| run.state == Phase::Idle)
    }

    /// Whether a run goes.
    pub(super) fn goes(&self) -> bool {
        self.run.as_ref().is_some_and(BuilderRun::goes)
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
        let RunPart {
            run,
            options,
            judged,
            ..
        } = self;
        let run = run.as_mut()?;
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
        run.show(ui, builder).then_some(Ask::Stop)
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
            let found = self.compiler.found.as_ref();
            match found.filter(|_| self.compiler.asked == judged.compiler) {
                None => return waits("Studio looks for the compiler."),
                Some(Err(why)) => return off(why.clone()),
                Some(Ok(_)) => {}
            }
        }
        None
    }
}

/// The name of `engine` as it is offered.
fn engine_name(engine: Engine) -> &'static str {
    match engine {
        Engine::Voxel => "Voxels",
        Engine::Fem => "Finite elements",
    }
}

fn device_name(device: Device) -> &'static str {
    match device {
        Device::Auto => "Automatic",
        Device::Cpu => "CPU",
        Device::Cuda => "GPU (CUDA)",
    }
}

/// The edge that is typed as `text`, um; none where it is none.
fn edge_of(text: &str) -> Option<f64> {
    let edge = text.trim().parse().ok();
    edge.filter(|edge: &f64| edge.is_finite() && *edge > 0.0)
}

/// Asks this machine about the study: what may be chosen for it, and whether it runs as it is
/// chosen.
fn judge(
    of: (CheckId, Options),
    checked: &Checked,
    study: &serde_json::Value,
    scene: &serde_json::Value,
) -> Judged {
    // (neither has a say in what is asked here)
    let plain = LocalOptions {
        simulator: PathBuf::new(),
        runs: PathBuf::new(),
        engine: None,
        voxel_um: None,
        threads: None,
        device: Device::Auto,
    };
    let refused = |options: &LocalOptions| refusal(checked, study, scene, options);
    let of_study = refused(&plain);
    // an option is offered where it brings no refusal that the study does not have without it
    let takes = |options: &LocalOptions| refused(options).iter().all(|m| of_study.contains(m));
    let other = |own| match own {
        Engine::Voxel => LocalOptions {
            engine: Some(Engine::Fem),
            ..plain.clone()
        },
        // (with an edge, which it needs: which one is said in its own field)
        Engine::Fem => LocalOptions {
            engine: Some(Engine::Voxel),
            voxel_um: Some(10.0),
            ..plain.clone()
        },
    };
    // (what does not read as a study is not looked at for another engine)
    let own = checked.engine;
    let reads = checked.study.is_some() && checked.scene.is_some();
    let with_other = own.filter(|_| reads).map(other).filter(takes);
    let other = with_other.as_ref().and_then(|options| options.engine);
    let chosen = with_other.filter(|options| options.engine == of.1.engine);
    let base = chosen.unwrap_or_else(|| plain.clone());
    let devices = [Device::Cpu, Device::Cuda].into_iter().filter(|device| {
        let options = LocalOptions {
            device: *device,
            ..base.clone()
        };
        base.engine.or(own) == Some(Engine::Voxel) && takes(&options)
    });
    let devices: Vec<Device> = devices.collect();
    let mut options = base;
    if options.voxel_um.is_some() {
        options.voxel_um = edge_of(&of.1.edge);
    }
    options.device = match devices.contains(&of.1.device) {
        true => of.1.device,
        false => Device::Auto,
    };
    let first = of_study.into_iter().next();
    let of_options = first.is_none();
    let first = first.or_else(|| refused(&options).into_iter().next());
    let offer = Offer {
        own,
        other,
        devices,
    };
    Judged {
        of,
        offer,
        compiler: compiler_needed(study, scene, &options),
        options,
        of_options: of_options && first.is_some(),
        refused: first.map(|message| message.text),
    }
}

/// A row of the panel: its name and its `content` in the width that is left.
fn row(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    let t = theme_in(ui);
    ui.horizontal(|ui| {
        ui.set_min_height(t.sizes.control);
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = vec2(NAMES, t.sizes.control);
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(size, left, |ui| {
            ui.set_min_size(size);
            let name = RichText::new(name).color(t.palette.muted);
            ui.add(egui::Label::new(name).selectable(false));
        });
        content(ui);
    });
}

/// The width of the names of the options, points.
const NAMES: f32 = 76.0;

/// Draws the options that the study takes, and what is wrong with them.
fn show_options(ui: &mut Ui, options: &mut Options, judged: &Judged) {
    let p = theme_in(ui).palette;
    let offer = &judged.offer;
    let pick = |ui: &mut Ui, name: &str, chosen: usize, all: &[&str]| {
        let mut picked = None;
        row(ui, name, |ui| {
            let choice = ChoiceBox {
                salt: ui.make_persistent_id(("run-option", name)),
                name,
                shown: RichText::new(all[chosen]),
                wrong: false,
                width: ui.available_width(),
                chosen: Some(chosen),
            };
            let option = |i: usize| Choice {
                name: all[i].into(),
                ..Choice::default()
            };
            picked = choice.show(ui, all.len(), option).1;
        });
        picked
    };
    if let (Some(own), Some(other)) = (offer.own, offer.other) {
        let chosen = usize::from(judged.options.engine == Some(other));
        let names = [own, other].map(engine_name);
        if let Some(picked) = pick(ui, "Engine", chosen, &names) {
            options.engine = (picked == 1).then_some(other);
        }
        if chosen == 1 && other == Engine::Voxel {
            row(ui, "Voxel edge", |ui| {
                let room = ui.available_width() - 24.0;
                ui.allocate_ui(vec2(room, ui.available_height()), |ui| {
                    let field = TextField {
                        id: egui::Id::unique("run-voxel-edge"),
                        name: "Voxel edge",
                        hint: "",
                        wrong: judged.options.voxel_um.is_none(),
                        lines: 1,
                    };
                    field.show(ui, &mut options.edge);
                });
                ui.add_space(6.0);
                ui.label(RichText::new("\u{b5}m").color(p.muted));
            });
        }
    }
    if !offer.devices.is_empty() {
        let mut devices = vec![Device::Auto];
        devices.extend(&offer.devices);
        let chosen = devices.iter().position(|d| *d == judged.options.device);
        let names: Vec<&str> = devices.iter().map(|d| device_name(*d)).collect();
        if let Some(picked) = pick(ui, "Device", chosen.unwrap_or(0), &names) {
            options.device = devices[picked];
        }
    }
    if judged.of_options
        && let Some(why) = &judged.refused
    {
        line_under(ui, (icons::WARNING_CIRCLE, p.error), why, p.text);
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
            return;
        }
        self.make_runner(ctx);
        let ended = self.running.run.as_mut().is_some_and(BuilderRun::follow);
        self.follow_run_store(ctx, ended);
        self.look(ctx);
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

    // --- from the click to the start ------------------------------------------------------------

    /// Runs the study as it is now, once it is checked and saved.
    pub(super) fn ask_run(&mut self) {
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
    pub(super) fn stop_run(&mut self) {
        if let Some(run) = &mut self.running.run {
            run.runner.stop();
        }
    }

    /// Forgets that Run was asked for: the study is left, or was not saved.
    pub(super) fn drop_wish(&mut self) -> bool {
        self.running.wish.take().is_some()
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
    fn follow_wish(&mut self, ctx: &egui::Context) {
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
        self.running.opens = Opens {
            number: run.number,
            ..Opens::default()
        };
        // (its panel is where it is stopped)
        if let Some(builder) = &mut self.builder {
            builder.outline_shown = true;
        }
        self.base.ctx.request_repaint();
    }

    /// The study `of`, its document and revision, was saved: it is run where it was saved for that.
    pub(super) fn saved_for_run(&mut self, of: (u64, u64)) {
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
    pub(super) fn runs_chosen(&mut self, folder: Option<PathBuf>) {
        if let Some(folder) = &folder {
            let mut settings = self.settings().clone();
            settings.runs = Some(folder.clone());
            self.set_settings(settings);
        }
        if let Some((document, Wish::Runs { .. })) = self.running.wish {
            self.running.wish = folder.map(|_| (document, Wish::Asked));
        }
    }

    // --- the store ------------------------------------------------------------------------------

    /// Shows the store of the run once it holds a time, and says how much of it is written. From
    /// then on it is read again as any other that grows.
    fn follow_run_store(&mut self, ctx: &egui::Context, ended: bool) {
        let Some(run) = &self.running.run else {
            return;
        };
        let (goes, name) = (run.goes(), run.folder_name());
        let path = match &run.store {
            Some(StoreAt::Path(path)) => path.display().to_string(),
            _ => return,
        };
        let is_shown = |app: &StudioApp| {
            let shown = app.studio.as_ref().and_then(|s| s.dataset.address.clone());
            app.running.opens.shown.is_some() && app.running.opens.shown == shown
        };
        for (number, opened) in self.running.opens.reads.take() {
            if number != self.running.opens.number {
                continue;
            }
            // (it is opened a second time once: whatever comes of that)
            self.running.opens.done |= self.running.opens.shown.is_some();
            let opened = opened.and_then(|dataset| {
                let written = dataset.info().map_or(1, |info| info.written());
                match written {
                    0 => Err("It holds no time.".to_owned()),
                    _ => Ok(dataset),
                }
            });
            match opened {
                Ok(mut dataset) => {
                    let again = self.running.opens.shown.is_some();
                    // (the reader went on to another one meanwhile, or it has no more to show)
                    if again && !(is_shown(self) && tells_more(&dataset, self)) {
                        continue;
                    }
                    if let Some(name) = &name {
                        dataset.name.clone_from(name);
                    }
                    let link = again.then(|| self.link_again());
                    let shown = dataset.address.clone();
                    let time = self.studio.as_ref().map(|s| s.time);
                    self.open_dataset(dataset, None, link);
                    self.running.opens.shown = shown;
                    // (a whole store opens at the time that shows the most: here it goes on)
                    if let (true, Some(s), Some(time)) = (again, &mut self.studio, time) {
                        s.show_time(time, ctx.input(|i| i.time));
                    }
                }
                Err(why) => self.running.opens.failed = Some(why),
            }
        }
        if let Some(why) = self.running.opens.reads.panics().pop() {
            self.running.opens.failed = Some(format!("Studio failed while it read it: {why}."));
        }
        let shown = is_shown(self);
        if let Some(s) = self.studio.as_mut().filter(|_| shown) {
            if ended {
                // its last times, now and not at the next look
                s.refresh.ask();
            }
            let (scale, unit) = readable_unit(&s.times, &s.dataset.time_unit());
            let progress = Progress {
                written: s.times_written(),
                times: s.times.iter().map(|time| time * scale).collect(),
                unit,
            };
            let quiet = !s.refresh.busy() && !ended;
            if let Some(run) = &mut self.running.run {
                run.progress = Some(progress);
            }
            // what a simulator writes last (the totals) is known to a store that is opened then
            if !goes && quiet && !self.running.opens.done {
                self.open_run_store(ctx, path);
            }
            return;
        }
        if self.running.opens.shown.is_some() {
            // another one is looked at: how far this one is, nobody reads any more
            if goes && let Some(run) = &mut self.running.run {
                run.progress = None;
            }
            return;
        }
        if self.running.opens.done {
            return;
        }
        let waits = self.running.opens.reads.in_flight() > 0;
        if !goes && !waits && self.running.opens.tried >= TRIES_AFTER {
            self.running.opens.done = true;
            let done = matches!(
                self.running.run.as_ref().map(|run| &run.state),
                Some(Phase::Ended(RunEnd::Done { .. }))
            );
            // (one that was stopped or failed before its first time has nothing to show)
            if done && let Some(why) = self.running.opens.failed.take() {
                let why = format!("The result could not be opened. {why}");
                self.note(ctx, ToastKind::Error, why);
            }
            return;
        }
        // (one store opens at a time: this one once the other did)
        if self.opening.is_none() {
            self.open_run_store(ctx, path);
        }
        ctx.request_repaint_after(LOOK_AGAIN);
    }

    /// Opens the store of the run at `path`, off the window's thread, when it is time for that.
    fn open_run_store(&mut self, ctx: &egui::Context, path: String) {
        let part = &mut self.running;
        let goes = part.goes();
        let opens = &mut part.opens;
        let now = Instant::now();
        if opens.reads.in_flight() > 0 || opens.next.is_some_and(|next| now < next) {
            return;
        }
        opens.next = Some(now + OPEN_EVERY);
        opens.tried += u32::from(!goes);
        let (number, ctx) = (opens.number, ctx.clone());
        opens.reads.spawn(async move {
            let opened = Dataset::open_at(&path, None).await;
            ctx.request_repaint();
            (number, opened.map_err(|e| e.to_string()))
        });
    }

    // --- closing --------------------------------------------------------------------------------

    /// Whether a run keeps the window open that is to close: then the user is asked, or was.
    pub(super) fn run_holds(&mut self) -> bool {
        if self.running.closing == Closing::No && self.running.goes() {
            self.running.closing = Closing::Asked;
        }
        self.running.closing != Closing::No
    }

    /// Whether the window waits for its run to end, to close then.
    pub(super) fn closes_soon(&self) -> bool {
        self.running.closing == Closing::Stopping
    }

    fn follow_closing(&mut self, ctx: &egui::Context) {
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
    pub(super) fn run_dialogs(&mut self, ctx: &egui::Context) {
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

    fn ask_runs_folder(&mut self, ctx: &egui::Context) {
        let Some((_, Wish::Runs { picking: false })) = self.running.wish else {
            return;
        };
        let question = Question {
            id: "folder-of-runs",
            title: "Where are runs kept?".into(),
            body: vec![
                "Each run gets a folder of its own in the one you choose, with the study as it ran \
                 and its result. The settings keep your choice."
                    .into(),
            ],
            buttons: &["Choose the folder", "Cancel"],
            focus: 0,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) if self.folders.in_flight() > 0 => {
                self.no_run(
                    ctx,
                    "A folder is being chosen already. Finish or cancel that first.",
                );
            }
            Some(0) => {
                if let Some((_, wish)) = &mut self.running.wish {
                    *wish = Wish::Runs { picking: true };
                }
                self.ask_folder(FolderFor::Runs);
            }
            Some(_) => self.running.wish = None,
        }
    }
}

/// Whether `dataset`, the store shown opened anew, has something the one shown does not know of.
fn tells_more(dataset: &Dataset, app: &StudioApp) -> bool {
    let shown = app.studio.as_ref().and_then(|s| s.dataset.info());
    let (Some(new), Some(shown)) = (dataset.info(), shown) else {
        return false;
    };
    (new.has_totals() && !shown.has_totals()) || (new.has_record() && !shown.has_record())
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

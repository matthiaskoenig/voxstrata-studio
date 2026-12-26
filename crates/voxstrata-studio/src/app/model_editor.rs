//! The model editor in the window: its service, started when it is asked for from what the settings
//! name, its state in the status bar and in a dialog, and stopped as the window closes; and its
//! page, which a host of Studio's serves to the user's browser. The work is that of
//! [`voxstrata_compute::compose`]. What the editor gives to the window is in [`told`], the way back
//! from a study to its composition in [`edit`].

mod edit;
mod told;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{
    Align2, Color32, Context, FontId, Frame, Margin, OpenUrl, Panel, RichText, Sense, TextStyle,
    Ui, vec2,
};
use voxstrata_compute::compose::host::Host;
use voxstrata_compute::compose::rpc::Core;
use voxstrata_compute::compose::service::{Service, ServiceLaunch, ServiceState};
use voxstrata_compute::find::{self, Stop};
use voxstrata_ui::widgets::{
    ToastKind, dialog, from_the_left, icon_button, primary_button, secondary_button,
};
use voxstrata_ui::{icons, text, theme, theme_in, weight};

use self::edit::Editing;
pub(super) use self::told::{Entry, Offered};
use self::told::{Inbox, Simulated};
use super::StudioApp;
use super::closing::waiting;
use super::settings::named;
use crate::Url;
use crate::builder::log::{LOG_LINES, LogHeight, log_ui};
use crate::builder::take_in::{OriginService, OwnFolder};
use crate::reads::Reads;
use crate::settings::{Asked, ComposeSettings, Environment, Grade, Item, check};

/// What it is called over its dialog and in the status bar.
const TITLE: &str = "Model editor";

/// How many lines of its log the dialog shows at once.
const LINES: usize = 10;

/// How long the window that closes waits for the service before it says so (s): it mostly ends at
/// once, and a dialog would only flash.
const SAY_STOPPING_AFTER: f64 = 0.5;

/// How soon a window that closes looks again whether the service ended.
const LOOK_AGAIN: Duration = Duration::from_millis(50);

/// The service of the window.
#[derive(Default)]
pub(super) struct ModelEditorPart {
    /// Whether it is to be started, once the settings are there and the one before it ended.
    wanted: bool,
    /// What the settings name, looked for on the disk.
    looking: Reads<Result<(Plan, OriginService), String>>,
    service: Option<Service>,
    /// Which service it is, as a study says it that is taken in from there.
    origin: Option<OriginService>,
    /// What decides on the calls to it.
    core: Option<Arc<Core>>,
    /// What the editor asked for since the last pass.
    inbox: Inbox,
    /// The last study of the editor, until it is taken in or dismissed.
    offered: Option<Offered>,
    /// The last simulation that ended, until its result is opened or it is dismissed.
    simulated: Option<Simulated>,
    /// The way back from the study open to its composition.
    editing: Editing,
    /// What serves the editor's page before the service, from when that listens until the next is
    /// started: until then a page left open is told what is wrong.
    host: Option<Host>,
    /// Why there is no such host.
    no_host: Option<String>,
    /// Whether the page is to be opened, once the service is there.
    opens: bool,
    /// Why there was nothing to start.
    failed: Option<String>,
    /// Whether the end of the service was seen.
    end_seen: bool,
    /// Why the editor cannot run a study.
    no_simulator: Option<String>,
    log: VecDeque<String>,
    /// How long the longest line of the log drawn so far is, points.
    widest: f32,
    /// How many were started: the number of the last.
    started: u64,
    /// Whether its dialog is open.
    shown: bool,
    /// Since when the window waits for its end, to close then (the window's clock, s).
    closing: Option<f64>,
}

/// What the settings ask for.
enum Plan {
    /// A service of Studio's own, and why it gets no simulator.
    Own(ServiceLaunch, Option<String>),
    /// The one there.
    Named(Url),
}

/// How the service is, as the window says it.
enum Status {
    /// None was asked for, or it was stopped.
    Off,
    Starting,
    Running(Url),
    Stopping,
    Ended(String),
}

/// What is asked in the dialog.
#[derive(Clone, Copy)]
enum Act {
    Start,
    Stop,
    Settings,
    Open,
    Copy,
}

impl ModelEditorPart {
    /// Whether nothing is looked for or asked again and nothing is being stopped. A service that
    /// starts or runs does not count, as a run does not: it wakes the window itself.
    pub(super) fn settled(&self) -> bool {
        !self.wanted
            && self.looking.in_flight() == 0
            && !self.service.as_ref().is_some_and(Service::stopping)
            && !self.service.as_ref().is_some_and(Service::asking)
            && self.inbox.is_empty()
            && self.editing.settled()
    }

    /// Whether a question waits for its answer.
    pub(super) fn asks(&self) -> bool {
        self.editing.asks()
    }

    /// Whether the editor waits for a simulation of a service that ends with Studio. One that is
    /// stopped already is given up.
    pub(super) fn simulates(&self) -> bool {
        let stops = self.service.as_ref().is_some_and(Service::stopping);
        self.lives() && !stops && self.core.as_ref().is_some_and(|core| core.simulating())
    }

    /// Whether the study open has a way back to its model: whether that can be gone now.
    pub(super) fn way_back(&self) -> Option<bool> {
        self.editing.way_back()
    }

    /// Whether its dialog is open.
    pub(super) fn shown(&self) -> bool {
        self.shown
    }

    fn status(&self) -> Status {
        let state = self.service.as_ref().map(Service::state);
        if self.service.as_ref().is_some_and(Service::stopping) {
            return Status::Stopping;
        }
        if self.wanted || self.looking.in_flight() > 0 {
            return Status::Starting;
        }
        if let Some(why) = &self.failed {
            return Status::Ended(why.clone());
        }
        match state {
            None | Some(ServiceState::Stopped) => Status::Off,
            Some(ServiceState::Starting) => Status::Starting,
            Some(ServiceState::Listening(address)) => Status::Running(address),
            Some(ServiceState::Ended { why }) => Status::Ended(why),
        }
    }

    /// Whether a service is there that did not end: one that was only named leaves nothing.
    fn lives(&self) -> bool {
        let service = self.service.as_ref();
        service.is_some_and(|service| service.is_own() && !service.state().is_over())
    }

    /// Starts none that is not started yet, and stops the one there is.
    pub(super) fn stop(&mut self) {
        self.wanted = false;
        self.looking = Reads::default();
        if let Some(service) = &self.service {
            service.stop();
        }
    }

    /// Starts one, after the one there is.
    fn start(&mut self) {
        self.stop();
        self.wanted = true;
    }

    /// Has the service that was named say again whether it is there.
    fn ask(&mut self) {
        let named = self.service.as_ref().filter(|service| !service.is_own());
        match named.map(Service::state) {
            Some(ServiceState::Listening(_)) => self.service.iter().for_each(Service::ask),
            Some(ServiceState::Ended { .. }) => self.start(),
            _ => {}
        }
    }

    /// Puts a host before the service once that listens, and opens the page there where that is
    /// asked for.
    fn follow_host(&mut self, ctx: &Context) {
        let Some(service) = &self.service else {
            return;
        };
        if self.wanted || service.asking() || service.stopping() {
            return;
        }
        let Some(upstream) = service.upstream() else {
            return;
        };
        if self.host.is_none() && self.no_host.is_none() {
            let core = Arc::new(Core::new(
                upstream,
                self.inbox.told(ctx, self.origin.clone()),
            ));
            self.core = Some(core.clone());
            match Host::start(core, Arc::new(Instant::now)) {
                Ok(host) => self.host = Some(host),
                Err(e) => self.no_host = Some(e.to_string()),
            }
        }
        if std::mem::take(&mut self.opens)
            && let Some(host) = &self.host
        {
            ctx.open_url(OpenUrl::new_tab(host.address(None)));
        }
    }

    /// Draws what is known of it in its dialog; what is asked.
    fn body(&mut self, ui: &mut Ui) -> Option<Act> {
        let t = theme_in(ui);
        let p = t.palette;
        let own = self.service.as_ref().is_none_or(Service::is_own);
        let status = self.status();
        let going = |word: &str| (icons::CIRCLE_NOTCH, p.accent, word.to_owned());
        let (icon, color, word) = match &status {
            Status::Off => {
                let word = "The service does not run.".to_owned();
                (icons::CIRCLE_DASHED, p.muted, word)
            }
            Status::Starting => going("Starting the service\u{2026}"),
            Status::Stopping => going("Stopping the service\u{2026}"),
            Status::Running(address) => {
                let word = format!("The service runs at {address}");
                (icons::CHECK_CIRCLE, p.success, word)
            }
            Status::Ended(why) => (icons::WARNING_CIRCLE, p.error, why.clone()),
        };
        line(ui, (icon, color), RichText::new(word));
        if let Status::Running(_) = status {
            let about = match own {
                true => {
                    "Studio started it, and stops it when this window closes. Changed settings \
                     reach it only with \"Start again\"."
                }
                false => {
                    "The settings name it. It was started elsewhere, and Studio leaves it running. \
                     Changed settings count only with \"Ask again\"."
                }
            };
            line(
                ui,
                (icons::INFO, p.muted),
                RichText::new(about).color(p.muted),
            );
        }
        if matches!(status, Status::Starting) && self.opens {
            let then = "The editor opens in your browser once it runs.";
            line(
                ui,
                (icons::INFO, p.muted),
                RichText::new(then).color(p.muted),
            );
        }
        if let (Some(why), false) = (&self.no_simulator, matches!(status, Status::Off)) {
            let why = format!(
                "The model editor cannot run a study. {why} Name the simulator in the Settings."
            );
            line(
                ui,
                (icons::WARNING, p.warning),
                RichText::new(why).color(p.warning),
            );
        }
        if self.simulates() {
            // (the two buttons end it with the service, and ask nothing)
            let ends = match own {
                true => "\"Stop\" and \"Start again\" end it",
                // (the service goes on with it, and the page that waits for it is cut off)
                false => "\"Ask again\" cuts it off",
            };
            let what = format!(
                "A simulation of the model editor is running. {ends}, and nothing of its result \
                 is kept."
            );
            line(
                ui,
                (icons::WARNING, p.warning),
                RichText::new(what).color(p.warning),
            );
        }
        let mut act = None;
        if let Status::Running(_) = status {
            act = self.page_ui(ui);
        }
        if !self.log.is_empty() {
            ui.add_space(8.0);
            let ended = matches!(status, Status::Ended(_));
            let heading = if ended {
                "Its last lines"
            } else {
                "What it says"
            };
            ui.label(RichText::new(heading).color(p.muted).size(t.text.small));
            ui.add_space(2.0);
            let (log, widest) = (&self.log, &mut self.widest);
            let id = ("service-log", self.started);
            let most = LogHeight::Scrolled(LINES);
            ui.scope(|ui| log_ui(ui, log, widest, id, "Log of the service", most));
        }
        ui.add_space(14.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // (from the left in here: the keyboard goes in the order they are laid in)
            from_the_left(ui, "model-editor-buttons", |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if secondary_button(ui, "Settings", 72.0).clicked() {
                    act = Some(Act::Settings);
                }
                let start = match (&status, own) {
                    (Status::Ended(_), _) | (Status::Running(_), true) => "Start again",
                    (Status::Running(_), false) => "Ask again",
                    _ => "Start",
                };
                match status {
                    Status::Off | Status::Ended(_) => {
                        if primary_button(ui, start).clicked() {
                            act = Some(Act::Start);
                        }
                    }
                    Status::Running(_) => {
                        if secondary_button(ui, start, 72.0).clicked() {
                            act = Some(Act::Start);
                        }
                        if own && secondary_button(ui, "Stop", 72.0).clicked() {
                            act = Some(Act::Stop);
                        }
                    }
                    Status::Starting | Status::Stopping => {
                        let on = matches!(status, Status::Starting);
                        let stop = ui.add_enabled_ui(on, |ui| secondary_button(ui, "Stop", 72.0));
                        if stop.inner.clicked() {
                            act = Some(Act::Stop);
                        }
                    }
                }
            });
        });
        act
    }

    /// Draws the ways to the editor's page while its service runs; what is asked. (An address opens
    /// the editor for whoever has it, so none is shown.)
    fn page_ui(&self, ui: &mut Ui) -> Option<Act> {
        let p = theme_in(ui).palette;
        if let Some(why) = &self.no_host {
            let why = RichText::new(why).color(p.error);
            line(ui, (icons::WARNING_CIRCLE, p.error), why);
            return None;
        }
        let about = "The editor is a page in your browser. Where none opens, copy the address into \
                     one: it works once, within a minute.";
        let about = RichText::new(about).color(p.muted);
        line(ui, (icons::BROWSER, p.muted), about);
        ui.add_space(4.0);
        let mut act = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            // (beside the words above it)
            ui.add_space(20.0);
            if primary_button(ui, "Open in the browser").clicked() {
                act = Some(Act::Open);
            }
            if secondary_button(ui, "Copy the address", 72.0).clicked() {
                act = Some(Act::Copy);
            }
        });
        act
    }
}

/// Says `words` in the dialog after an `icon` in a colour of its own, on as many lines as it takes.
/// The words of all its lines begin at one place.
fn line(ui: &mut Ui, (icon, color): (&str, Color32), words: RichText) {
    let height = ui.text_style_height(&TextStyle::Body);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (at, _) = ui.allocate_exact_size(vec2(20.0, height), Sense::hover());
        let font = FontId::proportional(14.0);
        let painter = ui.painter();
        painter.text(at.left_center(), Align2::LEFT_CENTER, icon, font, color);
        ui.add(egui::Label::new(words).wrap());
    });
    ui.add_space(2.0);
}

/// The service that `compose` names, as an origin names it. This waits for the disk.
fn service_of(compose: &ComposeSettings) -> OriginService {
    edit::as_known(match &compose.address {
        Some(address) => OriginService::Named {
            address: address.clone(),
        },
        None => OriginService::Started {
            root: compose.root.clone(),
            own: (compose.root.is_none())
                .then(|| OwnFolder::of(&compose.command, compose.dir.clone())),
        },
    })
}

/// What `compose` and the setting of the `simulator` ask for, looked for on this machine; or why
/// nothing can be started. This waits for the disk.
fn plan(
    compose: ComposeSettings,
    simulator: Option<PathBuf>,
    env: Environment,
) -> Result<(Plan, OriginService), String> {
    let service = service_of(&compose);
    let change =
        |item: Item, why: String| format!("{why} Change \"{}\" in the Settings.", named(item).0);
    let texts = crate::settings::Settings {
        compose: compose.clone(),
        ..Default::default()
    };
    let wrong = |item: Item| {
        let asked = Asked {
            text: &item.text(&texts),
            meant: true,
            env: &*env,
            stop: &Stop::default(),
        };
        let found = check(item, &asked).into_iter();
        let error = found.into_iter().find(|f| f.grade == Grade::Error);
        error.map(|found| change(item, found.text))
    };
    if let Some(address) = &compose.address {
        if let Some(why) = wrong(Item::Address) {
            return Err(why);
        }
        let address = Url::parse(address).map_err(|e| change(Item::Address, format!("{e}.")))?;
        return Ok((Plan::Named(address), service));
    }
    let mut command = compose.command;
    let first = command.first().map(PathBuf::from).unwrap_or_default();
    let program = find::program(&first, &*env).map_err(|why| change(Item::Command, why))?;
    command[0] = program.display().to_string();
    let folders = [Item::Dir, Item::Root, Item::Results, Item::Vessels];
    if let Some(why) = folders.into_iter().find_map(wrong) {
        return Err(why);
    }
    let studio = std::env::current_exe()
        .map_err(|e| format!("Studio does not find its own program: {e}."))?;
    let (simulator, none) = match find::simulator_file(simulator.as_deref(), &*env) {
        Ok((path, _)) => (Some(path), None),
        Err(why) => (None, Some(why.to_string())),
    };
    let launch = ServiceLaunch {
        command,
        dir: compose.dir,
        root: compose.root,
        results: compose.results,
        vessels: compose.vessels,
        studio,
        simulator,
    };
    Ok((Plan::Own(launch, none), service))
}

impl StudioApp {
    /// How the model editor's service is; none: none was started.
    pub fn model_editor(&self) -> Option<ServiceState> {
        self.model_editor.service.as_ref().map(Service::state)
    }

    /// Opens the editor in the browser, after its service was started where none runs. The dialog
    /// tells how far that is.
    pub(super) fn open_model_editor(&mut self) {
        self.show_model_editor();
        let part = &mut self.model_editor;
        if part.closing.is_some() {
            return;
        }
        part.opens = true;
        // (one that did not come to be is tried again)
        part.no_host = None;
        if matches!(part.status(), Status::Off | Status::Ended(_)) {
            part.start();
        }
    }

    /// Shows how the service is. One that was named is asked again, as nothing else tells whether it
    /// is still there.
    pub(super) fn show_model_editor(&mut self) {
        let part = &mut self.model_editor;
        if part.closing.is_some() {
            return;
        }
        part.shown = true;
        part.ask();
        self.base.ctx.request_repaint();
    }

    /// Follows the service, whether the window is drawn or not.
    pub(super) fn follow_model_editor(&mut self, ctx: &Context) {
        let part = &mut self.model_editor;
        // (a program is started for what is meant, not for a name that is still being typed)
        let ready = self.settings.is_read() && !self.settings.shown();
        if part.wanted && ready && !part.lives() {
            part.wanted = false;
            part.failed = None;
            part.no_simulator = None;
            part.service = None;
            part.origin = None;
            part.core = None;
            part.host = None;
            part.no_host = None;
            part.log.clear();
            part.widest = 0.0;
            let compose = self.settings.compose().clone();
            let simulator = self.settings.simulator();
            let env = self.settings.environment();
            part.looking
                .spawn_waking(ctx, async move { plan(compose, simulator, env) });
        }
        let mut plans = part.looking.take();
        let panics = part.looking.panics().into_iter();
        plans.extend(panics.map(|why| Err(format!("Studio failed while it looked: {why}."))));
        let mut told = None;
        if let Some(found) = plans.pop() {
            part.started += 1;
            part.end_seen = false;
            let wake = {
                let ctx = ctx.clone();
                Arc::new(move || ctx.request_repaint())
            };
            match found {
                Ok((plan, origin)) => {
                    part.origin = Some(origin);
                    part.service = Some(match plan {
                        Plan::Own(launch, none) => {
                            part.no_simulator = none;
                            Service::start(launch, wake)
                        }
                        Plan::Named(address) => Service::named(address, wake),
                    });
                }
                Err(why) => {
                    part.failed = Some(why.clone());
                    told = Some(why);
                }
            }
        }
        if let Some(service) = &part.service {
            let state = service.state();
            // (what it said before its end is there once that is)
            part.log.extend(service.take_log());
            let over = part.log.len().saturating_sub(LOG_LINES);
            part.log.drain(..over);
            if let ServiceState::Ended { why } = state
                && !std::mem::replace(&mut part.end_seen, true)
            {
                told = Some(why);
            }
        }
        part.follow_host(ctx);
        // (its dialog says it, where that is open)
        if let Some(why) = told
            && !self.model_editor.shown
        {
            self.note(ctx, ToastKind::Error, why);
        }
        self.follow_told(ctx);
        self.follow_editing(ctx);
        self.follow_service_closing(ctx);
    }

    /// Draws the status bar of a window that shows no store, which has none else, while there is a
    /// service, or something of the editor's.
    pub(super) fn model_editor_bar(&mut self, ui: &mut Ui) {
        if !self.model_editor.has_bar() {
            return;
        }
        let p = theme_in(ui).palette;
        let frame = Frame::new()
            .fill(p.panel)
            .inner_margin(Margin::symmetric(12, 0));
        let bar = Panel::bottom("status-bar").exact_size(24.0).frame(frame);
        let shown = bar.show(ui, |ui| {
            ui.horizontal_centered(|ui| self.model_editor.bar_ui(ui))
                .inner
        });
        if let Some(asked) = shown.inner {
            self.do_in_bar(asked);
        }
    }

    /// Draws the dialog of the service while it is open.
    pub(super) fn model_editor_dialog(&mut self, ctx: &Context) {
        let part = &mut self.model_editor;
        if !part.shown {
            return;
        }
        let t = theme(ctx);
        let (mut closes, mut act) = (false, None);
        let shown = dialog(ctx, egui::Id::unique("model-editor")).show(ctx, |ui| {
            ui.set_width(520.0f32.min(ctx.content_rect().width() - 64.0));
            ui.horizontal(|ui| {
                ui.set_min_height(t.sizes.control_large);
                ui.label(text(TITLE, weight::SEMIBOLD).size(t.text.title));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    closes = icon_button(ui, icons::X, "Close", Some("Esc")).clicked();
                });
            });
            ui.add_space(4.0);
            act = part.body(ui);
        });
        if closes || shown.should_close() {
            part.shown = false;
            ctx.request_repaint();
        }
        let Some(act) = act else {
            return;
        };
        match act {
            Act::Start => part.start(),
            Act::Stop => {
                part.stop();
                part.opens = false;
                part.editing.give_up();
            }
            Act::Open => {
                part.opens = true;
                part.ask();
            }
            Act::Copy => {
                if let Some(host) = &part.host {
                    ctx.copy_text(host.address(None));
                    let said = "The address is copied. It works once, within a minute.";
                    self.note(ctx, ToastKind::Success, said.to_owned());
                }
            }
            Act::Settings => {
                part.shown = false;
                self.settings.ask();
            }
        }
        ctx.request_repaint();
    }

    // --- closing --------------------------------------------------------------------------------

    /// Whether the service keeps the window open that is to close: it is stopped without a question,
    /// and the window closes once nothing of it is left.
    pub(super) fn service_holds(&mut self) -> bool {
        let part = &mut self.model_editor;
        part.stop();
        part.opens = false;
        part.editing.give_up();
        part.shown = false;
        if part.lives() && part.closing.is_none() {
            part.closing = Some(self.base.ctx.input(|i| i.time));
        }
        part.closing.is_some()
    }

    /// Whether the window waits for the end of the service, to close then.
    pub(super) fn service_stops(&self) -> bool {
        self.model_editor.closing.is_some()
    }

    fn follow_service_closing(&mut self, ctx: &Context) {
        if self.model_editor.closing.is_none() {
            return;
        }
        if self.model_editor.lives() {
            ctx.request_repaint_after(LOOK_AGAIN);
            return;
        }
        self.model_editor.closing = None;
        ctx.request_repaint();
        self.close_now();
    }

    /// Says over the window that it waits for the service, where that takes a moment.
    pub(super) fn service_dialog(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        let since = self.model_editor.closing;
        if since.is_some_and(|since| now - since >= SAY_STOPPING_AFTER) {
            let title = "Stopping the model editor\u{2026}";
            let body = "Studio closes as soon as its service has ended.";
            waiting(ctx, "stopping-the-service", title, body, None);
        }
    }
}

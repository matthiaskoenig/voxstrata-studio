//! The run of a study from Build mode: what is known of it, and its panel. What starts and stops it,
//! and what the window does with its store, is in `app/running`.

use std::collections::VecDeque;
use std::path::PathBuf;

use egui::{Color32, Rect, RichText, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use voxstrata_compute::run::browser::{Broken, Isolation};
use voxstrata_compute::run::{RunEnd, RunEvent, RunRequest, RunState, Runner, StoreAt};
use voxstrata_doc::command::At;
use voxstrata_ui::widgets::form::{Choice, ChoiceBox, line_under};
use voxstrata_ui::widgets::{MESSAGE_INDENT, MessageKind, message_row, readable_unit};
use voxstrata_ui::{icons, theme_in};

use super::Builder;
use super::files::file_name;
pub use super::log::LOG_LINES;
use super::log::{LogHeight, keep_line, log_ui};
use super::messages::{place_elsewhere, place_name};
use super::run_page::Live;
use crate::dataset::Dataset;
use crate::run_panel::{clause, inflow_text, meshed_text, timings_text};

/// Where a study runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// On this machine.
    ThisMachine,
    /// In the browser.
    Browser,
    /// On a server.
    Server,
}

impl Target {
    /// Its name.
    pub fn label(self) -> &'static str {
        match self {
            Target::ThisMachine => "This machine",
            Target::Browser => "This browser",
            Target::Server => "A server",
        }
    }
}

/// How far a run is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    /// None was started.
    #[default]
    Idle,
    /// It goes.
    Going(RunState),
    /// It ended.
    Ended(RunEnd),
}

/// The study a run is of, as it was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunOf {
    /// The number of the document.
    pub document: u64,
    /// Its revision.
    pub revision: u64,
    /// What it is called.
    pub name: String,
}

/// How much of the store of a run is written.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// The output times written.
    pub written: usize,
    /// The output times there are, in `unit`.
    pub times: Vec<f64>,
    /// Their unit, one they read well in.
    pub unit: String,
    /// Whether it was so when the store was last shown, and may be more by now.
    pub last_shown: bool,
}

impl Progress {
    /// That of the store `dataset`, as it is now.
    pub(crate) fn of(dataset: &Dataset) -> Progress {
        let times = dataset.times();
        let (scale, unit) = readable_unit(&times, &dataset.time_unit());
        Progress {
            written: dataset.info().map_or(0, |info| info.written() as usize),
            times: times.iter().map(|time| time * scale).collect(),
            unit,
            last_shown: false,
        }
    }

    /// That of a store in the page, of whose `times` in s so many are `written`.
    fn of_page(times: &[f64], written: u32) -> Progress {
        let (scale, unit) = readable_unit(times, "s");
        Progress {
            written: written as usize,
            times: times.iter().map(|time| time * scale).collect(),
            unit,
            last_shown: false,
        }
    }

    /// The last time written of the last one there is, in words; none before the first.
    fn at(&self) -> Option<String> {
        let at = self.times.get(self.written.checked_sub(1)?)?;
        let end = self.times.last()?;
        Some(format!("{} of {} {}", short(*at), short(*end), self.unit))
    }
}

/// `value` with no more digits than are read at a glance.
pub(crate) fn short(value: f64) -> String {
    let digits = if value.abs() < 1.0 { 4 } else { 2 };
    let text = format!("{value:.digits$}");
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_owned(),
        false => text,
    }
}

/// The run of a study, one at a time. The last one stays to be read until the next is started.
pub struct BuilderRun {
    /// Where it runs.
    pub target: Target,
    /// What runs it.
    pub runner: Box<dyn Runner>,
    /// How far it is.
    pub state: Phase,
    /// What it was started with.
    pub of: Option<RunOf>,
    /// The lines it said, the newest [`LOG_LINES`].
    pub log: VecDeque<String>,
    /// The folder it has for itself.
    pub folder: Option<PathBuf>,
    /// Its store, once that is there.
    pub store: Option<StoreAt>,
    /// How much of the store is written, once it was opened.
    pub progress: Option<Progress>,
    /// Whether the page is cross-origin isolated, once its runner said so.
    pub isolation: Option<Isolation>,
    /// What the page holds of it, where it runs in the page.
    pub(crate) live: Option<Live>,
    /// The number of the run among those of the window.
    pub(crate) number: u64,
    /// How long the longest line of the log drawn so far is, points.
    widest: f32,
    /// Where the log needs its panel to end, on the window, for some of its lines.
    pub(crate) log_ends: Option<f32>,
    /// Where Stop is, while a run goes.
    pub(crate) stop_at: Option<egui::Rect>,
}

impl BuilderRun {
    /// Nothing runs on `target` yet; `runner` will do it.
    pub fn new(target: Target, runner: Box<dyn Runner>) -> BuilderRun {
        BuilderRun {
            target,
            runner,
            state: Phase::Idle,
            of: None,
            log: VecDeque::new(),
            folder: None,
            store: None,
            progress: None,
            isolation: None,
            live: None,
            number: 0,
            widest: 0.0,
            log_ends: None,
            stop_at: None,
        }
    }

    /// Whether a run goes.
    pub fn goes(&self) -> bool {
        matches!(self.state, Phase::Going(_))
    }

    /// Starts the run `request` of the study `of`. None goes.
    pub(crate) fn start(&mut self, request: RunRequest, of: RunOf) {
        self.state = Phase::Going(RunState::Starting);
        self.of = Some(of);
        self.log.clear();
        self.folder = None;
        self.store = None;
        self.progress = None;
        self.live = None;
        self.number += 1;
        self.widest = 0.0;
        self.runner.start(request);
    }

    /// Starts the run `request` of the study `of` in the page, which keeps `most` bytes of its output
    /// times. None goes. `less`: what the reader can change to have fewer, where it is a demo.
    pub(crate) fn start_in_page(
        &mut self,
        request: RunRequest,
        of: RunOf,
        most: u64,
        less: Option<&'static str>,
    ) {
        let live = Live::new(&request, most, less);
        self.start(request, of);
        self.live = Some(live);
    }

    /// Lets the run go on that told its plan.
    pub(crate) fn proceed(&mut self) {
        if let Some(live) = self.live.as_mut().filter(|live| live.waits) {
            live.waits = false;
            self.runner.proceed();
        }
    }

    /// Stops the run, which ends as `end` where that is given.
    pub(crate) fn stop(&mut self, end: Option<RunEnd>) {
        if let Some(live) = &mut self.live {
            live.waits = false;
            live.ends = live.ends.take().or(end);
        }
        if self.goes() {
            self.state = Phase::Going(RunState::Stopping);
        }
        self.runner.stop();
    }

    /// Takes what a run in the page tells of its result. One that goes wrong is stopped.
    fn take_live(&mut self, event: RunEvent) {
        let Some(live) = self.live.as_mut().filter(|live| live.ends.is_none()) else {
            return;
        };
        match live.take(event) {
            Ok(()) => self.wrote(),
            Err(end) => self.stop(Some(end)),
        }
    }

    /// Notes how far the result of a run in the page is written.
    fn wrote(&mut self) {
        if let Some(live) = self.live.as_ref().filter(|live| live.written > 0) {
            self.store = Some(StoreAt::Page(live.number));
            self.progress = Some(Progress::of_page(&live.times, live.written));
        }
    }

    /// How a run that the runner says ended as `end` ended.
    fn ends_as(&mut self, end: RunEnd) -> RunEnd {
        let Some(live) = &mut self.live else {
            return end;
        };
        live.waits = false;
        let is_sound = live.ends.is_none();
        let end = live.ends.take().unwrap_or(end);
        if is_sound && !matches!(end, RunEnd::Done { .. }) {
            live.settle();
            self.wrote();
        }
        let Some(live) = &mut self.live else {
            return end;
        };
        match end {
            RunEnd::Done { seconds } => match live.finish(seconds) {
                Ok(()) => RunEnd::Done { seconds },
                Err(end) => end,
            },
            RunEnd::Failed { message, at } if is_out_of_memory(&message) => RunEnd::Failed {
                message: format!(
                    "{}. Give the engine more memory under Run, or run it on this machine with \
                     Studio.",
                    clause(&message)
                ),
                at,
            },
            end => end,
        }
    }

    /// Takes what the run told; whether it ended just now.
    pub(crate) fn follow(&mut self) -> bool {
        let mut ended = false;
        for event in self.runner.take() {
            match event {
                // (one that is stopped for what it told says a little more)
                RunEvent::State(state) if !self.is_ending() => self.state = Phase::Going(state),
                RunEvent::State(_) => {}
                RunEvent::Folder(folder) => self.folder = Some(folder),
                RunEvent::Log(line) => keep_line(&mut self.log, line),
                RunEvent::Store(store) => self.store = Some(store),
                // (of a run in the page)
                RunEvent::Settled(isolation) => self.isolation = Some(isolation),
                event @ (RunEvent::Meshed(_)
                | RunEvent::Progress(_)
                | RunEvent::Chunks(_)
                | RunEvent::Written(_)
                | RunEvent::Planned(_)
                | RunEvent::VoxelSetup(_)
                | RunEvent::VoxelFrame(_)) => self.take_live(event),
                RunEvent::Ended(end) => {
                    let end = self.ends_as(end);
                    self.state = Phase::Ended(end);
                    ended = true;
                }
            }
        }
        ended
    }

    /// Whether it is stopped for what it told.
    fn is_ending(&self) -> bool {
        self.live.as_ref().is_some_and(|live| live.ends.is_some())
    }

    /// The name of its folder.
    pub(crate) fn folder_name(&self) -> Option<String> {
        self.folder.as_deref().map(file_name)
    }

    /// Whether the study is another one now than the one that was sent.
    fn is_of_another(&self, builder: &Builder) -> bool {
        self.of.as_ref().is_some_and(|of| {
            (of.document, of.revision) != (builder.document(), builder.doc.revision())
        })
    }

    /// Its state in words, with the icon and the colour of it.
    fn word(&self, ui: &Ui) -> (&'static str, Color32, String) {
        let p = theme_in(ui).palette;
        let going = |word: &str| (icons::CIRCLE_NOTCH, p.accent, word.to_owned());
        match &self.state {
            Phase::Idle => (
                icons::CIRCLE_DASHED,
                p.muted,
                "Nothing was run yet".to_owned(),
            ),
            Phase::Going(RunState::Starting) => going("Starting\u{2026}"),
            Phase::Going(RunState::Meshing) => going("Meshing\u{2026}"),
            Phase::Going(RunState::SettingUp) => going("Setting up\u{2026}"),
            Phase::Going(RunState::Running) => going("Running"),
            Phase::Going(RunState::Stopping) => going("Stopping\u{2026}"),
            Phase::Ended(RunEnd::Done { .. }) if self.store.is_none() => {
                let word = "Done without a result: the log may say why.";
                (icons::WARNING, p.warning, word.to_owned())
            }
            Phase::Ended(RunEnd::Done { seconds }) => (
                icons::CHECK_CIRCLE,
                p.success,
                format!("Done in {}", took(*seconds)),
            ),
            Phase::Ended(RunEnd::Stopped) => {
                let known = self.progress.as_ref().filter(|known| !known.last_shown);
                let word = match (known.map(Progress::at), &self.store) {
                    (Some(Some(at)), _) => format!("Stopped at {at}"),
                    (Some(None), _) | (None, None) => "Stopped before its first time".to_owned(),
                    // (its store is being read, or cannot be)
                    (None, Some(_)) => "Stopped".to_owned(),
                };
                (icons::STOP_CIRCLE, p.muted, word)
            }
            Phase::Ended(RunEnd::Failed { .. } | RunEnd::Broken(_)) => {
                (icons::WARNING_CIRCLE, p.error, "Failed".to_owned())
            }
        }
    }

    /// Draws what is known of the run, its log in the height that is left; whether Stop was
    /// pressed. A failure that names a place of `builder` leads there, but for one on a server,
    /// which runs a file of its own.
    pub(crate) fn show(&mut self, ui: &mut Ui, builder: &mut Builder) -> bool {
        let t = theme_in(ui);
        let p = t.palette;
        let mut stop = false;
        let (icon, color, word) = self.word(ui);
        let goes = self.goes();
        self.stop_at = None;
        ui.horizontal(|ui| {
            ui.set_min_height(t.sizes.control);
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(icon).color(color).size(14.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if goes {
                    let stopping = self.state == Phase::Going(RunState::Stopping);
                    let label = format!("{}  Stop", icons::STOP);
                    let button = ui.add_enabled(!stopping, egui::Button::new(label));
                    button.widget_info(|| WidgetInfo::labeled(Role::Button, !stopping, "Stop"));
                    stop = button.clicked();
                    self.stop_at = Some(button.rect);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(word).wrap());
                });
            });
        });
        if let Some(progress) = &self.progress {
            show_progress(ui, progress, goes);
            if progress.last_shown {
                let word = "as its result was last shown";
                line_under(ui, (icons::INFO, p.muted), word, p.muted);
            }
        }
        let on_server = self.target == Target::Server;
        if let Phase::Ended(RunEnd::Failed { message, at }) = &self.state
            && on_server
            && let Some(at) = at
        {
            // (its file may be another than the study that is open: the place is no link into that)
            let place = place_elsewhere(at);
            let why = format!("In the server's file: {place}. {message}");
            line_under(ui, (icons::WARNING_CIRCLE, p.error), &why, p.text);
        } else if let Phase::Ended(RunEnd::Failed { message, at }) = &self.state {
            let of = self.of.as_ref().map(|of| of.document);
            let at = at.as_ref().filter(|_| of == Some(builder.document()));
            if let Some(at) = show_failure(ui, builder, message, at) {
                builder.go_to(at);
            }
        }
        if let Phase::Ended(RunEnd::Broken(broken)) = &self.state {
            let why = broken_says(broken);
            line_under(ui, (icons::WARNING_CIRCLE, p.error), &why, p.text);
        }
        if let Some(live) = &self.live {
            show_live(ui, live);
        }
        if let (Some(folder), Some(name)) = (&self.folder, self.folder_name()) {
            let whole = folder.display().to_string();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(icons::FOLDER).color(p.muted).size(14.0));
                let name = egui::Label::new(RichText::new(name).color(p.muted)).truncate();
                let name = ui.add(name.sense(Sense::click()));
                let name = name.on_hover_text(format!("{whole}\nClick to copy the path."));
                if name.clicked() {
                    ui.ctx().copy_text(whole);
                }
            });
        }
        let is_of_another = match self.target {
            // (a server runs its own file, which its panel says: that is never the one open here)
            Target::Server => {
                let of = self.of.as_ref().map(|of| of.document);
                of.is_some_and(|of| of != builder.document())
            }
            _ => self.is_of_another(builder),
        };
        if is_of_another && let Some(of) = &self.of {
            let word = match of.document == builder.document() {
                true => "The result is of the study as it was at Run.".to_owned(),
                false => format!("The result is of {}, which is not open now.", of.name),
            };
            line_under(ui, (icons::INFO, p.muted), &word, p.muted);
        }
        self.log_ends = None;
        if !self.log.is_empty() {
            ui.add_space(4.0);
            let id = ("run-log", self.number);
            // (the panel of a run on a server scrolls: there is no height that is left)
            let most = match self.target {
                Target::Server => LogHeight::Scrolled(SCROLLED_LINES),
                _ => LogHeight::Left,
            };
            let ends = log_ui(ui, &self.log, &mut self.widest, id, "Log of the run", most);
            self.log_ends = Some(ends);
        }
        stop
    }
}

/// What the page knows of its run beside how far it is: its mesh, its cores, the time it took so far,
/// and what flows into the tissue.
fn show_live(ui: &mut Ui, live: &Live) {
    let p = theme_in(ui).palette;
    for (icon, line) in live_lines(live) {
        line_under(ui, (icon, p.muted), &line, p.muted);
    }
}

/// The lines of [`show_live`], each with its icon.
pub(crate) fn live_lines(live: &Live) -> Vec<(&'static str, String)> {
    let mut lines = Vec::new();
    if let Some(meshed) = &live.meshed {
        lines.push((icons::POLYGON, meshed_text(meshed)));
    }
    if let Some(mode) = &live.mode {
        lines.push((icons::CPU, mode.line()));
    }
    let Some(last) = &live.last else {
        return lines;
    };
    let times = [last.cells_s, last.transport_s, last.seconds];
    lines.push((icons::CLOCK, timings_text(times)));
    if let Some(inflow) = last.portal_inflow {
        let dimension = live.meshed.as_ref().map_or(2, |meshed| meshed.dimension);
        lines.push((icons::DROP, inflow_text(inflow, dimension)));
    }
    lines
}

/// Whether `message` is the engine's for a memory that was too small.
fn is_out_of_memory(message: &str) -> bool {
    message.contains("memory.maximumPages") || message.contains("out of memory")
}

/// What there is to do about a run that could not go on.
fn broken_says(broken: &Broken) -> String {
    match broken {
        Broken::Bundle(why) => format!(
            "The run could not start: {}. Reload the page to read the files of the engine again.",
            clause(why)
        ),
        Broken::Worker(why) => format!(
            "The run failed: {}. Run it again; if it fails again, reload the page.",
            clause(why)
        ),
    }
}

/// A row of the panel: its name and its `content` in the width that is left.
pub(crate) fn row(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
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

/// The most lines of a log that are in sight in a panel that scrolls.
const SCROLLED_LINES: usize = 12;

/// The width of the names of the options, points.
const NAMES: f32 = 76.0;

/// A row of the panel with a choice among `all`; which was picked.
pub(crate) fn pick(ui: &mut Ui, name: &str, chosen: usize, all: &[&str]) -> Option<usize> {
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
}

/// How long something took, in words.
pub(crate) fn took(seconds: f64) -> String {
    let whole = seconds.round() as u64;
    match whole {
        0..10 => format!("{} s", short((seconds * 10.0).round() / 10.0)),
        10..60 => format!("{whole} s"),
        60..3600 => format!("{} min {} s", whole / 60, whole % 60),
        _ => format!("{} h {} min", whole / 3600, whole % 3600 / 60),
    }
}

/// The times written of all, as a bar and in words.
fn show_progress(ui: &mut Ui, progress: &Progress, goes: bool) {
    let t = theme_in(ui);
    let p = t.palette;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
    let part = progress.written as f32 / progress.times.len().max(1) as f32;
    let filled = pos2(rect.left() + rect.width() * part.min(1.0), rect.bottom());
    let whole = progress.written == progress.times.len();
    let color = match (whole, goes) {
        (true, _) => p.success,
        (_, true) => p.accent,
        _ => p.muted,
    };
    ui.painter().rect_filled(rect, 2.0, p.line);
    ui.painter()
        .rect_filled(Rect::from_min_max(rect.min, filled), 2.0, color);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let small = |text: String| RichText::new(text).size(t.text.small).color(p.muted);
        let times = format!("{} of {} times", progress.written, progress.times.len());
        ui.label(small(times));
        if let Some(at) = progress.at() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(small(at));
            });
        }
    });
}

/// Why a run failed, or is not started. It is pressed to go to the place `at` where it names one,
/// which is given then.
pub(crate) fn show_failure(
    ui: &mut Ui,
    builder: &Builder,
    message: &str,
    at: Option<&At>,
) -> Option<At> {
    let p = theme_in(ui).palette;
    let Some(at) = at else {
        line_under(ui, (icons::WARNING_CIRCLE, p.error), message, p.text);
        return None;
    };
    let place = place_name(&builder.doc, at);
    // (its icon and its words stand under those of the state: what marks it reaches out of the row)
    let room = ui.available_rect_before_wrap();
    let room = room.with_min_x(room.left() - MESSAGE_INDENT);
    let mut row_ui = ui.new_child(egui::UiBuilder::new().max_rect(room));
    let row = message_row(&mut row_ui, MessageKind::Error, &place, message);
    let taken = row.rect.with_min_x(room.left() + MESSAGE_INDENT);
    ui.advance_cursor_after_rect(taken);
    row.clicked().then(|| at.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_shortly() {
        let progress = |written| Progress {
            written,
            times: vec![0.0, 0.0625, 2.5, 20.0],
            unit: "s".into(),
            last_shown: false,
        };
        let said = [0, 1, 2, 3, 4].map(|written| progress(written).at());
        let expected = [None, Some("0"), Some("0.0625"), Some("2.5"), Some("20")];
        assert_eq!(
            said,
            expected.map(|at| at.map(|at| format!("{at} of 20 s")))
        );
        assert_eq!(took(0.27), "0.3 s");
        assert_eq!(took(9.97), "10 s");
        assert_eq!(took(75.2), "1 min 15 s");
        assert_eq!(took(7384.0), "2 h 3 min");
    }
}

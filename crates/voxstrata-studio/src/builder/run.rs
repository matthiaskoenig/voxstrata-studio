//! The run of a study from Build mode: what is known of it, and its panel. What starts and stops it,
//! and what the window does with its store, is in `app/running`.

use std::collections::VecDeque;
use std::path::PathBuf;

use egui::{Color32, FontId, Rect, RichText, Role, Sense, TextStyle, Ui, WidgetInfo, pos2, vec2};
use voxstrata_compute::run::{RunEnd, RunEvent, RunRequest, RunState, Runner, StoreAt};
use voxstrata_doc::command::At;
use voxstrata_ui::widgets::form::line_under;
use voxstrata_ui::widgets::{
    MESSAGE_INDENT, MessageKind, message_row, readable_unit, scroll_bar_room, scroll_fades_at,
};
use voxstrata_ui::{icons, theme_in};

use super::Builder;
use super::files::file_name;
use super::messages::place_name;
use crate::dataset::Dataset;

/// The most lines of the log that are kept, the newest: as many as a runner keeps itself.
pub const LOG_LINES: usize = 10_000;

/// The lines of the log that its panel has room for whatever is over them, unless the window is low.
const LOG_SHOWN: usize = 4;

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

    /// The last time written of the last one there is, in words; none before the first.
    fn at(&self) -> Option<String> {
        let at = self.times.get(self.written.checked_sub(1)?)?;
        let end = self.times.last()?;
        Some(format!("{} of {} {}", short(*at), short(*end), self.unit))
    }
}

/// `value` with no more digits than are read at a glance.
fn short(value: f64) -> String {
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
    /// The number of the run among those of the window.
    pub(crate) number: u64,
    /// How long the longest line of the log drawn so far is, points.
    widest: f32,
    /// Where the log needs its panel to end, on the window, for [`LOG_SHOWN`] of its lines.
    pub(crate) log_ends: Option<f32>,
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
            number: 0,
            widest: 0.0,
            log_ends: None,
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
        self.number += 1;
        self.widest = 0.0;
        self.runner.start(request);
    }

    /// Takes what the run told; whether it ended just now.
    pub(crate) fn follow(&mut self) -> bool {
        let mut ended = false;
        for event in self.runner.take() {
            match event {
                RunEvent::State(state) => self.state = Phase::Going(state),
                RunEvent::Folder(folder) => self.folder = Some(folder),
                RunEvent::Log(mut line) => {
                    // (it says its own name in most lines, where there is little room for them;
                    // `run.log` in the run's folder has them as they are)
                    if let Some(said) = line.strip_prefix("voxstrata: ") {
                        line = said.to_owned();
                    }
                    if self.log.len() == LOG_LINES {
                        self.log.pop_front();
                    }
                    self.log.push_back(line);
                }
                RunEvent::Store(store) => self.store = Some(store),
                RunEvent::Ended(end) => {
                    self.state = Phase::Ended(end);
                    ended = true;
                }
            }
        }
        ended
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
            Phase::Ended(RunEnd::Failed { .. }) => {
                (icons::WARNING_CIRCLE, p.error, "Failed".to_owned())
            }
        }
    }

    /// Draws what is known of the run, its log in the height that is left; whether Stop was
    /// pressed. A failure that names a place of `builder` leads there.
    pub(crate) fn show(&mut self, ui: &mut Ui, builder: &mut Builder) -> bool {
        let t = theme_in(ui);
        let p = t.palette;
        let mut stop = false;
        let (icon, color, word) = self.word(ui);
        let goes = self.goes();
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
        if let Phase::Ended(RunEnd::Failed { message, at }) = &self.state {
            let of = self.of.as_ref().map(|of| of.document);
            let at = at.as_ref().filter(|_| of == Some(builder.document()));
            if let Some(at) = show_failure(ui, builder, message, at) {
                builder.go_to(at);
            }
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
        if self.is_of_another(builder)
            && let Some(of) = &self.of
        {
            let word = match of.document == builder.document() {
                true => "of the study as it was at Run".to_owned(),
                false => format!("of {}, which is not open now", of.name),
            };
            line_under(ui, (icons::INFO, p.muted), &word, p.muted);
        }
        self.log_ends = None;
        if !self.log.is_empty() {
            ui.add_space(4.0);
            self.show_log(ui);
        }
        stop
    }

    /// The log: lines of one height, of which those in sight are laid out. Their text can be
    /// selected. It shows its end as that comes, unless it was scrolled away from there.
    fn show_log(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        let font = FontId::new(
            t.text.small,
            TextStyle::Monospace.resolve(ui.style()).family,
        );
        let height = ui.fonts_mut(|f| f.row_height(&font)).ceil();
        ui.spacing_mut().item_spacing.y = 0.0;
        let count = self.log.len();
        // (the bars stand over the content: the last line and the ends keep clear of them)
        let bar = scroll_bar_room(ui);
        let top = ui.cursor().top();
        self.log_ends = Some(top + count.min(LOG_SHOWN) as f32 * height + bar);
        // as many lines as fit whole
        let lines = ((ui.available_height() - bar) / height).floor().max(1.0);
        let area = egui::ScrollArea::both()
            .id_salt(("run-log", self.number))
            .max_height(lines * height + bar)
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true);
        let shown = area.show_viewport(ui, |ui, view| {
            let left_top = ui.max_rect().left_top();
            let end = count as f32 * height + bar;
            ui.set_min_size(vec2(self.widest + bar, end));
            let first = (view.min.y / height).floor().max(0.0) as usize;
            let last = ((view.max.y / height).ceil().max(0.0) as usize).min(count);
            for i in first..last {
                let line = RichText::new(&self.log[i])
                    .font(font.clone())
                    .color(p.muted);
                let at = left_top + vec2(0.0, i as f32 * height);
                let room = Rect::from_min_size(at, vec2(f32::INFINITY, height));
                let place = egui::UiBuilder::new()
                    .scope_id(egui::Id::unique(("run-log", self.number, i)))
                    .max_rect(room);
                let mut line_ui = ui.new_child(place);
                let label = egui::Label::new(line).extend().selectable(true);
                self.widest = self.widest.max(line_ui.add(label).rect.width());
            }
        });
        let log = ui.interact(shown.inner_rect, shown.id.with("said"), Sense::hover());
        log.widget_info(|| WidgetInfo::labeled(Role::Label, true, "Log of the run"));
        // (at its end the top falls between two lines, and cuts none)
        let end = shown.content_size.y - shown.inner_rect.height();
        let cuts = shown.state.clamped_offset().y < end - 0.5;
        scroll_fades_at(ui, &shown, p.panel, [cuts, true]);
    }
}

/// How long something took, in words.
fn took(seconds: f64) -> String {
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

/// Why the run failed. It is pressed to go to the place `at` where it names one, which is given
/// then.
fn show_failure(ui: &mut Ui, builder: &Builder, message: &str, at: Option<&At>) -> Option<At> {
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

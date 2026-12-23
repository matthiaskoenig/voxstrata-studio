//! Build mode: the window while a study is edited in it. The study and what is known of it are
//! the [`Builder`]'s; here are the commands, the title bar, the panels' places, and what is asked
//! before a file is replaced or a study is left.

use std::path::{Path, PathBuf};

use egui::{Frame, Key, KeyboardShortcut, Margin, Modifiers, Panel, RichText, Ui, vec2};
use voxstrata_data::BoxFuture;
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::command::Command as Edit;
use voxstrata_ui::widgets::{
    Command, ToastKind, dialog, icon_button, off_because, pill, primary_button, scroll_bar_room,
    segmented,
};
use voxstrata_ui::{icons, text, theme, theme_in, weight};

use super::start::FolderFor;
use super::{NARROW, StudioApp, empty_state};
use crate::builder::checks::{Checks, ThreadChecks};
use crate::builder::files::{self, SaveError, file_name};
use crate::builder::{Builder, Place, SaveJob, Tab, study_name};
use crate::reads::Reads;

/// Asks the reader for a file, starting in the folder given; none: they chose none.
pub type FilePicker = Box<dyn Fn(Option<PathBuf>) -> BoxFuture<'static, Option<PathBuf>>>;

/// Whether this window builds studies: a page has no files to open or to save.
pub(super) const OFFERED: bool = cfg!(not(target_arch = "wasm32"));

/// What is asked of Build mode, by a button, a key or the palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ask {
    /// Choose a study and open it.
    Open,
    /// Begin a new one.
    New,
    Save,
    SaveAs,
    Undo,
    Redo,
    /// Go back to the store, the study kept.
    View,
    /// Show the study again.
    Build,
    /// Search the commands.
    Search,
    /// Show or hide a side panel.
    Outline,
    Form,
}

/// What follows once the study is left.
#[derive(Clone, Debug)]
enum Next {
    /// The study of this file is opened.
    Open(PathBuf),
    /// A new one is begun.
    New,
    /// The window closes.
    Close,
}

/// The question whether files are replaced.
struct Replace {
    /// What to save then: what was found is what was read.
    job: SaveJob,
    /// The files, and whether Studio had read them before another program changed them.
    files: Vec<(PathBuf, bool)>,
}

/// The mode's state beside the study.
#[derive(Default)]
pub(super) struct BuildMode {
    /// Whether the window shows the study.
    shown: bool,
    /// How many studies were opened: the number of the last.
    documents: u64,
    checks: Option<Box<dyn Checks>>,
    pick: Option<FilePicker>,
    picked: Reads<Option<PathBuf>>,
    /// The study on its way.
    opening: Option<PathBuf>,
    opened: Reads<(PathBuf, Result<StudyDoc, String>)>,
    /// Why the last one did not open.
    failed: Option<String>,
    saves: Reads<(SaveJob, Result<(), SaveError>)>,
    /// Whether Save was asked for while a save was under way.
    save_again: bool,
    /// Asked: whether the study is saved before this.
    leaving: Option<Next>,
    /// What follows once the save under way is done.
    then: Option<Next>,
    replace: Option<Replace>,
    /// Whether the window closes over what is not saved.
    given_up: bool,
}

impl BuildMode {
    pub(super) fn settled(&self) -> bool {
        self.picked.in_flight() == 0 && self.opening.is_none() && self.saves.in_flight() == 0
    }

    /// Why the study asked for last did not open.
    pub(super) fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Whether a question waits for its answer.
    fn asks(&self) -> bool {
        self.leaving.is_some() || self.replace.is_some()
    }
}

/// The system's own dialog.
#[cfg(not(target_arch = "wasm32"))]
fn pick_file(start: Option<PathBuf>) -> BoxFuture<'static, Option<PathBuf>> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title("Choose a study")
        .add_filter("Study", &["json"]);
    if let Some(start) = start {
        dialog = dialog.set_directory(start);
    }
    let asked = dialog.pick_file();
    Box::pin(async move { asked.await.map(|file| file.path().to_owned()) })
}

/// A page's picker comes with its studies.
#[cfg(target_arch = "wasm32")]
fn pick_file(_start: Option<PathBuf>) -> BoxFuture<'static, Option<PathBuf>> {
    Box::pin(std::future::ready(None))
}

/// Whether `path` is that of a study and not of a store, which is a folder.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn is_study(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "json") && !path.is_dir()
}

/// The commands of Build mode where `builder` is open, `shown` or not.
pub(super) fn commands(builder: Option<&Builder>, shown: bool) -> Vec<Command> {
    if !OFFERED {
        return Vec::new();
    }
    let new = |id: &str, title: &str| Command::new(id, "Build", title);
    let mut out = vec![
        new("build.open", "Open a study"),
        new("build.new", "New study"),
    ];
    let Some(builder) = builder else {
        return out;
    };
    if !shown {
        out.push(new("build.show", "Show the study"));
        return out;
    }
    if !builder.doc.read_only() {
        out.push(new("build.save", "Save").shortcut("Ctrl S"));
        out.push(new("build.save_as", "Save as"));
        out.push(new("build.undo", "Undo").shortcut("Ctrl Z"));
        out.push(new("build.redo", "Redo").shortcut("Ctrl Shift Z"));
    }
    out.extend([
        new("build.view", "Go back to the views"),
        new("build.outline", "Show or hide the outline").shortcut("Ctrl B"),
        new("build.form", "Show or hide the form").shortcut("Ctrl I"),
    ]);
    out
}

/// What the command `id` asks; none for one that is not of Build mode.
pub(super) fn asked_by(id: &str) -> Option<Ask> {
    Some(match id {
        "build.open" => Ask::Open,
        "build.new" => Ask::New,
        "build.save" => Ask::Save,
        "build.save_as" => Ask::SaveAs,
        "build.undo" => Ask::Undo,
        "build.redo" => Ask::Redo,
        "build.view" => Ask::View,
        "build.show" => Ask::Build,
        "build.outline" => Ask::Outline,
        "build.form" => Ask::Form,
        _ => return None,
    })
}

/// The width of the tabs that lead from the store to the study and back, points.
const SWITCH: f32 = 104.0;

/// The tabs of the two modes, in the title bar of either while a study is open; the one chosen
/// that is not `building` now.
pub(super) fn mode_switch(ui: &mut Ui, building: bool) -> Option<Ask> {
    let mut chosen = usize::from(building);
    let tabs = ui.push_id("mode", |ui| {
        segmented(ui, &mut chosen, &["View", "Build"], Some(SWITCH)).changed()
    });
    let other = tabs.inner && (chosen == 1) != building;
    other.then_some(if chosen == 1 { Ask::Build } else { Ask::View })
}

/// Draws the title bar of Build mode; what its buttons ask.
pub(super) fn title_bar(ui: &mut Ui, builder: &Builder, saving: bool) -> Vec<Ask> {
    let t = theme_in(ui);
    let p = t.palette;
    let narrow = ui.ctx().content_rect().width() < NARROW;
    let mut asks = Vec::new();
    Panel::top("title-bar")
        .exact_size(40.0)
        .frame(
            Frame::new()
                .fill(p.panel)
                .inner_margin(Margin::symmetric(12, 0)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if !narrow {
                    ui.label(text("voxstrata", weight::SEMIBOLD).size(t.text.title));
                    ui.label(RichText::new("studio").color(p.muted).size(t.text.title));
                    ui.add_space(4.0);
                }
                asks.extend(mode_switch(ui, true));
                // the buttons first: the name has the room they leave
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let search = icon_button(
                        ui,
                        icons::MAGNIFYING_GLASS,
                        "Search commands",
                        Some("Ctrl K"),
                    );
                    if search.clicked() {
                        asks.push(Ask::Search);
                    }
                    if !builder.doc.read_only() {
                        edit_buttons(ui, builder, saving, &mut asks);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        name_label(ui, builder);
                    });
                });
            });
        });
    asks
}

/// Save, Redo and Undo, from the right.
fn edit_buttons(ui: &mut Ui, builder: &Builder, saving: bool, asks: &mut Vec<Ask>) {
    let can_save = builder.unsaved() && !saving;
    let save = ui.add_enabled_ui(can_save, |ui| primary_button(ui, "Save"));
    let save = if saving {
        off_because(save.inner, "The study is being saved")
    } else {
        off_because(save.inner, "Nothing is changed since the study was saved")
            .on_hover_text("Save the study  (Ctrl S)")
    };
    if save.clicked() {
        asks.push(Ask::Save);
    }
    for (name, icon, keys, label, ask) in [
        (
            "Redo",
            icons::ARROW_U_UP_RIGHT,
            "Ctrl Shift Z",
            builder.doc.can_redo(),
            Ask::Redo,
        ),
        (
            "Undo",
            icons::ARROW_U_UP_LEFT,
            "Ctrl Z",
            builder.doc.can_undo(),
            Ask::Undo,
        ),
    ] {
        let button = ui.add_enabled_ui(label.is_some(), |ui| {
            icon_button(ui, icon, name, Some(keys))
        });
        let button = match label {
            Some(label) => button.inner.on_hover_text(label),
            None => off_because(button.inner, &format!("Nothing to {}", name.to_lowercase())),
        };
        if button.clicked() {
            asks.push(ask);
        }
    }
}

/// The study's name, cut short where there is no room for it, and whether it is saved.
fn name_label(ui: &mut Ui, builder: &Builder) {
    let p = theme_in(ui).palette;
    let read_only = builder.doc.read_only();
    let after = match (read_only, builder.unsaved()) {
        (true, _) => 80.0,
        (_, true) => 16.0,
        _ => 0.0,
    };
    let room = (ui.available_width() - after).max(0.0);
    ui.scope(|ui| {
        ui.set_max_width(room);
        ui.add(egui::Label::new(text(builder.name(), weight::MEDIUM)).truncate());
    });
    if read_only {
        pill(ui, "read only", p.warning, false);
    } else if builder.unsaved() {
        let (rect, dot) = ui.allocate_exact_size(vec2(8.0, 8.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 3.5, p.warning);
        dot.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "Not saved"));
        dot.on_hover_text("Not saved");
    }
}

/// Draws the panels of Build mode around the views; whether the views are in sight.
pub(super) fn panels(ui: &mut Ui, builder: &mut Builder) -> bool {
    let p = theme_in(ui).palette;
    let size = ui.ctx().content_rect().size();
    let panel = |x: i8, y: i8| {
        Frame::new()
            .fill(p.panel)
            .inner_margin(Margin::symmetric(x, y))
    };
    // (what scrolls keeps clear of its bar itself, which stands at the panel's edge)
    let bar = scroll_bar_room(ui) as i8;
    let scrolled = |x: i8, y: i8| {
        let margin = Margin {
            right: (x - bar).max(0),
            ..Margin::symmetric(x, y)
        };
        Frame::new().fill(p.panel).inner_margin(margin)
    };
    if builder.doc.read_only() {
        Panel::top("read-only")
            .frame(panel(12, 6))
            .show(ui, |ui| read_only_notice(ui, builder));
    }
    if size.x < NARROW {
        Panel::top("build-tabs").frame(panel(12, 6)).show(ui, |ui| {
            let messages = match builder.listed() {
                0 => "Messages".to_owned(),
                n => format!("Messages ({n})"),
            };
            let tabs = [Tab::Outline, Tab::Form, Tab::Messages, Tab::Views];
            let mut tab = tabs.iter().position(|t| *t == builder.tab).unwrap_or(0);
            segmented(ui, &mut tab, &["Outline", "Form", &messages, "Views"], None);
            builder.tab = tabs[tab];
        });
        if builder.tab == Tab::Views {
            return true;
        }
        egui::CentralPanel::default()
            .frame(scrolled(12, 8))
            .show(ui, |ui| match builder.tab {
                Tab::Outline => builder.outline(ui),
                Tab::Form => builder.inspector(ui),
                Tab::Messages => builder.messages_panel(ui),
                Tab::Views => {}
            });
        return false;
    }
    if builder.has_messages() {
        Panel::bottom("messages")
            .resizable(true)
            .default_size(150.0)
            .size_range(72.0..=(size.y * 0.5).max(72.0))
            .frame(scrolled(12, 4))
            .show(ui, |ui| builder.messages_panel(ui));
    } else {
        Panel::bottom("no-messages")
            .exact_size(36.0)
            .frame(panel(12, 4))
            .show(ui, |ui| builder.messages_panel(ui));
    }
    if builder.outline_shown {
        Panel::left("outline")
            .resizable(true)
            .default_size(220.0)
            .size_range(180.0..=340.0)
            .frame(scrolled(8, 10))
            .show(ui, |ui| builder.outline(ui));
    }
    if builder.form_shown {
        Panel::right("form")
            .resizable(true)
            .default_size(320.0)
            .size_range(260.0..=480.0)
            .frame(scrolled(12, 10))
            .show(ui, |ui| builder.inspector(ui));
    }
    true
}

/// The fields of a read-only study that are named one by one.
const UNKNOWN_NAMED: usize = 4;

fn read_only_notice(ui: &mut Ui, builder: &Builder) {
    let p = theme_in(ui).palette;
    let unknown = builder.doc.unknown();
    let named: Vec<String> = unknown
        .iter()
        .take(UNKNOWN_NAMED)
        .map(|at| at.to_string())
        .collect();
    let more = match unknown.len().saturating_sub(UNKNOWN_NAMED) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let why = format!(
        "This study is read only: it has fields that this version of Studio does not know and \
         would lose. They are {}{more}.",
        named.join(", ")
    );
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(icons::WARNING).color(p.warning).size(14.0));
        ui.add(egui::Label::new(why).wrap());
    });
}

impl StudioApp {
    /// The window, which checks its studies with `checks`.
    pub fn with_checks(mut self, checks: Box<dyn Checks>) -> StudioApp {
        self.build.checks = Some(checks);
        self
    }

    /// The window, which asks for the study to open with `pick` in place of the system's dialog.
    pub fn with_file_picker(mut self, pick: FilePicker) -> StudioApp {
        self.build.pick = Some(pick);
        self
    }

    /// The study open in the window.
    pub fn builder(&self) -> Option<&Builder> {
        self.builder.as_ref()
    }

    /// Whether the window shows the study (Build mode).
    pub fn building(&self) -> bool {
        self.build.shown && self.builder.is_some()
    }

    /// Does `command` on the study open, as a form's edit is done.
    pub fn edit_study(&mut self, command: Edit) {
        if let Some(builder) = &mut self.builder {
            builder.edit(command);
            self.base.ctx.request_repaint();
        }
    }

    /// Opens the study at `path` in Build mode, once the one open is saved or given up.
    pub fn open_study(&mut self, path: PathBuf) {
        self.leave(Next::Open(path));
    }

    /// The study on its way.
    pub(super) fn study_opening(&self) -> Option<&Path> {
        self.build.opening.as_deref()
    }

    // --- opening and leaving --------------------------------------------------------------------

    /// Goes on to `next`, at once where the study open loses nothing by it.
    fn leave(&mut self, next: Next) {
        if self.builder.as_ref().is_some_and(Builder::loses_work) {
            self.build.leaving = Some(next);
            self.base.ctx.request_repaint();
        } else {
            self.go(next);
        }
    }

    fn go(&mut self, next: Next) {
        let ctx = self.base.ctx.clone();
        ctx.request_repaint();
        match next {
            Next::New => self.show_study(StudyDoc::blank(), Place::New),
            Next::Close => {
                self.build.given_up = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Next::Open(path) => {
                self.build.failed = None;
                self.build.opening = Some(path.clone());
                self.build.opened.spawn(async move {
                    let opened = files::open(path.clone()).await;
                    ctx.request_repaint();
                    (path, opened)
                });
            }
        }
    }

    fn show_study(&mut self, doc: StudyDoc, place: Place) {
        self.build.documents += 1;
        self.build.failed = None;
        self.build.replace = None;
        self.build.shown = true;
        self.builder = Some(Builder::new(doc, place, self.build.documents));
    }

    /// Where a dialog for a file or a folder of a study starts.
    pub(super) fn study_folder(&self) -> Option<PathBuf> {
        match &self.builder.as_ref()?.place {
            Place::Disk(path) => path.parent().map(Path::to_owned),
            _ => None,
        }
    }

    fn pick_study(&mut self) {
        if self.build.picked.in_flight() > 0 {
            return;
        }
        let start = self.study_folder();
        let asked = match &self.build.pick {
            Some(pick) => pick(start),
            None => pick_file(start),
        };
        let ctx = self.base.ctx.clone();
        self.build.picked.spawn(async move {
            let path = asked.await;
            ctx.request_repaint();
            path
        });
    }

    // --- saving ---------------------------------------------------------------------------------

    fn save_study(&mut self) {
        let Some(builder) = &self.builder else {
            return;
        };
        if builder.doc.read_only() || !builder.unsaved() {
            return;
        }
        if self.build.saves.in_flight() > 0 {
            self.build.save_again = true;
            return;
        }
        match builder.place.clone() {
            Place::Disk(path) => self.save_study_to(path),
            Place::New | Place::Memory { .. } => self.ask_folder(FolderFor::Study),
        }
    }

    fn save_study_as(&mut self) {
        let writable = |b: &Builder| !b.doc.read_only();
        if self.builder.as_ref().is_some_and(writable) && self.build.saves.in_flight() == 0 {
            self.ask_folder(FolderFor::Study);
        }
    }

    /// Saves the study in the folder chosen; none: it is not saved, and not left either.
    pub(super) fn save_study_in(&mut self, folder: Option<&Path>) {
        match (&self.builder, folder) {
            (Some(builder), Some(folder)) => {
                let path = builder.file_in(folder);
                self.save_study_to(path);
            }
            _ => self.build.then = None,
        }
    }

    fn save_study_to(&mut self, path: PathBuf) {
        let Some(builder) = &self.builder else {
            return;
        };
        match builder.save_job(path) {
            Ok(job) => self.start_save(job),
            Err(why) => {
                self.build.then = None;
                let ctx = self.base.ctx.clone();
                self.note(
                    &ctx,
                    ToastKind::Error,
                    format!("The study is not saved. {why}"),
                );
            }
        }
    }

    fn start_save(&mut self, job: SaveJob) {
        let ctx = self.base.ctx.clone();
        self.build.saves.spawn(async move {
            let done = files::save(job.files.clone(), job.read.clone()).await;
            ctx.request_repaint();
            (job, done)
        });
    }

    fn take_save(&mut self, ctx: &egui::Context, mut job: SaveJob, done: Result<(), SaveError>) {
        let of = self.builder.as_mut();
        let of = of.filter(|builder| builder.document() == job.document);
        match done {
            Ok(()) => {
                if let Some(builder) = of {
                    builder.saved(job);
                    // (a save asked for since takes along what was edited since)
                    let again = self.build.save_again && builder.unsaved();
                    if !again && let Some(next) = self.build.then.take() {
                        // asks again where something was edited while it was saved
                        self.leave(next);
                    }
                }
            }
            Err(SaveError::Changed(theirs)) if of.is_some() => {
                let mut files = Vec::new();
                for ((path, _), read) in job.files.iter().zip(&mut job.read) {
                    if let Some((_, there)) = theirs.iter().find(|(of, _)| of == path) {
                        files.push((path.clone(), !read.is_empty()));
                        read.clone_from(there);
                    }
                }
                self.build.replace = Some(Replace { job, files });
            }
            Err(error) => {
                self.build.then = None;
                let why = match error {
                    SaveError::Failed { path, why } => format!("{}: {why}.", path.display()),
                    SaveError::Changed(_) => "Another program changed its file.".to_owned(),
                };
                self.note(
                    ctx,
                    ToastKind::Error,
                    format!("The study is not saved. {why}"),
                );
            }
        }
    }

    // --- in every pass --------------------------------------------------------------------------

    /// Takes what came for the study and what the keys ask, before the window is drawn.
    pub(super) fn follow_build(&mut self, ctx: &egui::Context) {
        for path in self.build.picked.take().into_iter().flatten() {
            self.open_study(path);
        }
        for (path, opened) in self.build.opened.take() {
            // (another was asked for since)
            if self.build.opening.as_ref() != Some(&path) {
                continue;
            }
            self.build.opening = None;
            match opened {
                Ok(doc) => self.show_study(doc, Place::Disk(path)),
                Err(why) => {
                    // the start says it beside the way to another one, a window with something
                    // in it in a message
                    if self.studio.is_some() || self.server.is_some() || self.building() {
                        let why = format!("The study could not be opened. {why}");
                        self.note(ctx, ToastKind::Error, why);
                    }
                    self.build.failed = Some(why);
                }
            }
        }
        for (job, done) in self.build.saves.take() {
            self.take_save(ctx, job, done);
        }
        if self.build.saves.in_flight() == 0 && std::mem::take(&mut self.build.save_again) {
            self.save_study();
        }
        self.hold_close(ctx);
        if self.building() && !self.build.asks() {
            for ask in self.build_keys(ctx) {
                self.do_build(ask);
            }
        }
        let Some(builder) = &mut self.builder else {
            return;
        };
        let checks = self
            .build
            .checks
            .get_or_insert_with(|| Box::new(ThreadChecks::new(ctx.clone())));
        builder.follow(ctx, checks.as_mut());
        let word = builder.take_saved_word();
        let refused = builder.take_refused();
        if !builder.settled() {
            // (an answer may come just after its thread woke the window)
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(word) = word {
            let kind = match word.as_str() {
                "Saved." => ToastKind::Success,
                _ => ToastKind::Warning,
            };
            self.note(ctx, kind, word);
        }
        for why in refused {
            self.note(ctx, ToastKind::Error, why);
        }
    }

    /// Keeps the window open over what is not saved, and asks.
    fn hold_close(&mut self, ctx: &egui::Context) {
        let closes = ctx.input(|i| i.viewport().close_requested());
        let loses = self.builder.as_ref().is_some_and(Builder::loses_work);
        if closes && loses && !self.build.given_up {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.build.leaving = Some(Next::Close);
        }
    }

    /// The keys of Build mode, taken before a field that has the focus sees them: its own undo
    /// knows nothing of the study's.
    fn build_keys(&self, ctx: &egui::Context) -> Vec<Ask> {
        let palette = match &self.studio {
            Some(s) => s.palette.open,
            None => self.palette.open,
        };
        if palette {
            return Vec::new();
        }
        // (with Shift first: the keys without it are in those with it)
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let keys = [
            (shift, Key::Z, Ask::Redo),
            (Modifiers::COMMAND, Key::Z, Ask::Undo),
            (Modifiers::COMMAND, Key::S, Ask::Save),
            (Modifiers::COMMAND, Key::B, Ask::Outline),
            (Modifiers::COMMAND, Key::I, Ask::Form),
        ];
        let pressed = |modifiers, key| {
            ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(modifiers, key)))
        };
        let mut asks = Vec::new();
        for (modifiers, key, ask) in keys {
            while pressed(modifiers, key) {
                asks.push(ask);
            }
        }
        asks
    }

    /// Does what is asked of Build mode.
    pub(super) fn do_build(&mut self, ask: Ask) {
        match (ask, &mut self.builder) {
            (Ask::Open, _) => self.pick_study(),
            (Ask::New, _) => self.leave(Next::New),
            (Ask::Save, _) => self.save_study(),
            (Ask::SaveAs, _) => self.save_study_as(),
            (Ask::View, _) => self.build.shown = false,
            (Ask::Build, _) => self.build.shown = true,
            (Ask::Search, _) => match &mut self.studio {
                Some(s) => s.palette.open = true,
                None => self.palette.open = true,
            },
            (_, None) => {}
            (Ask::Undo, Some(builder)) => builder.undo(),
            (Ask::Redo, Some(builder)) => builder.redo(),
            (Ask::Outline, Some(builder)) => builder.outline_shown = !builder.outline_shown,
            (Ask::Form, Some(builder)) => builder.form_shown = !builder.form_shown,
        }
        self.base.ctx.request_repaint();
    }

    /// Whether the study is being saved.
    pub(super) fn saving(&self) -> bool {
        self.build.saves.in_flight() > 0
    }

    /// The window of a study with no store open.
    pub(super) fn build_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.bare_palette(&ctx);
        let saving = self.saving();
        let Some(builder) = &mut self.builder else {
            return;
        };
        let p = theme(&ctx).palette;
        let asks = title_bar(ui, builder, saving);
        if panels(ui, builder) {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(p.bg).inner_margin(24))
                .show(ui, |ui| {
                    empty_state(
                        ui,
                        icons::CUBE,
                        "Nothing is drawn yet",
                        "Open a result to see it here beside the study.",
                    );
                });
        }
        self.toasts.show(&ctx);
        for ask in asks {
            self.do_build(ask);
        }
    }

    // --- questions ------------------------------------------------------------------------------

    /// Asks what is to be asked, over whatever the window shows.
    pub(super) fn build_dialogs(&mut self, ctx: &egui::Context) {
        self.ask_replace(ctx);
        self.ask_leave(ctx);
    }

    fn ask_leave(&mut self, ctx: &egui::Context) {
        let (Some(next), Some(builder)) = (&self.build.leaving, &self.builder) else {
            return;
        };
        if self.build.replace.is_some() {
            return;
        }
        let what = match next {
            Next::Open(path) if matches!(&builder.place, Place::Disk(open) if open == path) => {
                "The study is read again from its file.".to_owned()
            }
            Next::Open(path) => format!("{} is opened in its place.", study_name(path)),
            Next::New => "A new study is begun in its place.".to_owned(),
            Next::Close => "Studio closes.".to_owned(),
        };
        let question = Question {
            id: "leave-study",
            title: format!("Save the changes to {}?", builder.name()),
            body: vec![format!("{what} What is not saved is lost.")],
            buttons: &["Save", "Discard", "Cancel"],
            focus: 0,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) => {
                self.build.then = self.build.leaving.take();
                self.save_study();
            }
            Some(1) => {
                if let Some(next) = self.build.leaving.take() {
                    self.go(next);
                }
            }
            Some(_) => self.build.leaving = None,
        }
    }

    fn ask_replace(&mut self, ctx: &egui::Context) {
        let Some(replace) = &self.build.replace else {
            return;
        };
        let body = replace.files.iter().map(|(path, read)| {
            let name = file_name(path);
            if *read {
                format!("{name} was changed by another program since it was read here.")
            } else {
                let folder = path.parent().unwrap_or(path).display();
                format!("{name} is there already, in {folder}, and is another file.")
            }
        });
        let one = replace.files.len() == 1;
        let mut body: Vec<String> = body.collect();
        body.push(
            "What it holds is lost."
                .replace("it holds", if one { "it holds" } else { "they hold" }),
        );
        let question = Question {
            id: "replace-files",
            title: if one {
                "Replace the file?"
            } else {
                "Replace the files?"
            }
            .into(),
            body,
            buttons: &["Replace", "Cancel"],
            focus: 1,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) => {
                if let Some(replace) = self.build.replace.take() {
                    self.start_save(replace.job);
                }
            }
            Some(_) => {
                self.build.replace = None;
                self.build.then = None;
            }
        }
    }
}

/// A question over the window. The last button is the one that changes nothing; Escape is it.
struct Question {
    id: &'static str,
    title: String,
    body: Vec<String>,
    /// The first is the primary one.
    buttons: &'static [&'static str],
    /// The button that has the focus at first.
    focus: usize,
}

impl Question {
    /// Draws it; the number of the button pressed.
    fn ask(self, ctx: &egui::Context) -> Option<usize> {
        let t = theme(ctx);
        let mut pressed = None;
        let id = egui::Id::unique(self.id);
        let shown = dialog(ctx, id).show(ctx, |ui| {
            ui.set_width(400.0f32.min(ctx.content_rect().width() - 64.0));
            ui.add(egui::Label::new(text(self.title, weight::SEMIBOLD).size(t.text.title)).wrap());
            ui.add_space(6.0);
            for line in self.body {
                ui.add(egui::Label::new(RichText::new(line).color(t.palette.muted)).wrap());
            }
            ui.add_space(14.0);
            let mut focus = None;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (i, label) in self.buttons.iter().enumerate() {
                    let button = if i == 0 {
                        primary_button(ui, label)
                    } else {
                        let size = vec2(72.0, t.sizes.control_large);
                        ui.add(egui::Button::new(*label).min_size(size))
                    };
                    if button.clicked() {
                        pressed = Some(i);
                    }
                    if i == self.focus {
                        focus = Some(button);
                    }
                }
            });
            // the keyboard is in the question from its start
            if let Some(button) = focus
                && ui.memory(|m| m.focused().is_none())
            {
                button.request_focus();
            }
        });
        if pressed.is_none() && shown.should_close() {
            pressed = Some(self.buttons.len() - 1);
        }
        pressed
    }
}

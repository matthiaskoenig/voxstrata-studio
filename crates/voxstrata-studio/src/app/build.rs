//! Build mode: the window while a study is edited in it. The study and what is known of it are
//! the [`Builder`]'s; here are the commands, the title bar, the panels' places, and what is asked
//! before a file is replaced or a study is left.

use std::path::{Path, PathBuf};
use std::sync::Arc;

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
use crate::builder::files::{Disk, Files, SaveError, file_name};
use crate::builder::{Builder, Place, SaveJob, Tab, named, study_name};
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
    /// Show or hide the list of messages.
    Messages,
    /// Choose a result to see beside the study.
    Result,
}

/// What follows once the study is left.
#[derive(Clone, Debug)]
enum Next {
    /// The study of this file is read, to be opened.
    Open(PathBuf),
    /// This one, which was read from the file, is opened.
    Show(PathBuf, Box<StudyDoc>),
    /// A new one is begun.
    New,
    /// The window closes.
    Close,
}

/// The question whether files are replaced.
struct Replace {
    /// What to save then: what was found is what was read.
    job: SaveJob,
    /// The files, and what each is.
    files: Vec<(PathBuf, There)>,
}

/// What a file is that a save would replace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum There {
    /// The one Studio read, changed by another program since.
    Changed,
    /// Another one than the study's.
    Another,
    /// Another one than the scene's.
    AnotherScene,
    /// The scene of the study this one is saved from.
    Shared,
}

/// The mode's state beside the study.
pub(super) struct BuildMode {
    /// Where studies are read and saved.
    disk: Arc<dyn Files>,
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
    /// Told: what is wrong with the study as it was saved, before this follows.
    warned: Option<(Next, String)>,
    replace: Option<Replace>,
    /// The document and its revision that the user gave up for the study being read.
    discarded: Option<(u64, u64)>,
    /// Whether the window closes over what is not saved.
    given_up: bool,
}

impl Default for BuildMode {
    fn default() -> BuildMode {
        BuildMode {
            disk: Arc::new(Disk),
            shown: false,
            documents: 0,
            checks: None,
            pick: None,
            picked: Reads::default(),
            opening: None,
            opened: Reads::default(),
            failed: None,
            saves: Reads::default(),
            save_again: false,
            leaving: None,
            then: None,
            warned: None,
            replace: None,
            discarded: None,
            given_up: false,
        }
    }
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
        self.leaving.is_some() || self.warned.is_some() || self.replace.is_some()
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
        new("build.messages", "Show or hide the messages").shortcut("Ctrl J"),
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
        "build.messages" => Ask::Messages,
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
                Tab::Messages => {
                    builder.messages_bar(ui, BAR, false);
                    builder.messages(ui);
                }
                Tab::Views => {}
            });
        return false;
    }
    // the line of the messages stands at the same height whatever there are, and their list is
    // opened on request: the views do not jump while a value is typed
    let toggled = if builder.messages_shown {
        let panel = Panel::bottom("messages")
            .resizable(true)
            .default_size(150.0)
            .size_range(72.0..=(size.y * 0.5).max(72.0))
            .frame(scrolled(12, 4));
        let shown = panel.show(ui, |ui| {
            let toggled = builder.messages_bar(ui, BAR, true);
            builder.messages(ui);
            toggled
        });
        shown.inner
    } else {
        let panel = Panel::bottom("messages-closed")
            .exact_size(BAR + 8.0)
            .frame(panel(12, 4));
        panel
            .show(ui, |ui| builder.messages_bar(ui, BAR, true))
            .inner
    };
    if toggled {
        builder.messages_shown = !builder.messages_shown;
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

/// The height of the line over the messages, points.
const BAR: f32 = 28.0;

/// The most lines of the notice on a read-only study; the whole of it is in its hover text.
const NOTICE_LINES: usize = 3;

fn read_only_notice(ui: &mut Ui, builder: &Builder) {
    let p = theme_in(ui).palette;
    let unknown = builder.doc.unknown();
    // (what to do comes first: names that are long are cut at the end)
    let why = format!(
        "This study is read only. Edit it in a text editor, or open it with a newer version of \
         Studio: this one does not know {}, and would lose {}.",
        named(&builder.doc, unknown),
        if unknown.len() == 1 { "it" } else { "them" }
    );
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(icons::WARNING).color(p.warning).size(14.0));
        let font = egui::FontSelection::Default;
        let mut job = egui::WidgetText::from(RichText::new(&why)).into_layout_job(
            ui.style(),
            font,
            egui::Align::Min,
        );
        let job_mut = Arc::make_mut(&mut job);
        job_mut.wrap.max_width = ui.available_width();
        job_mut.wrap.max_rows = NOTICE_LINES;
        let galley = ui.fonts_mut(|f| f.layout_job(job_mut.clone()));
        ui.add(egui::Label::new(galley)).on_hover_text(&why);
    });
}

impl StudioApp {
    /// The window, which checks its studies with `checks`.
    pub fn with_checks(mut self, checks: Box<dyn Checks>) -> StudioApp {
        self.build.checks = Some(checks);
        self
    }

    /// The window, which reads and saves its studies with `files` in place of the disk's own.
    pub fn with_files(mut self, files: Arc<dyn Files>) -> StudioApp {
        self.build.disk = files;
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
        self.sort_points_left();
        if self.builder.as_ref().is_some_and(Builder::loses_work) {
            self.build.leaving = Some(next);
            self.base.ctx.request_repaint();
        } else {
            self.go(next);
        }
    }

    /// Puts the points of a table in order that a value was typed in last.
    fn sort_points_left(&mut self) {
        if let Some(builder) = &mut self.builder {
            builder.sort_points_left();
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
            Next::Show(path, doc) => self.show_study(*doc, Place::Disk(path)),
            Next::Open(path) => {
                self.build.failed = None;
                self.build.opening = Some(path.clone());
                let disk = self.build.disk.clone();
                self.build.opened.spawn(async move {
                    let opened = disk.open(path.clone()).await;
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
        self.build.warned = None;
        self.build.shown = true;
        // (what was to follow was to follow the study before)
        self.build.then = None;
        self.build.save_again = false;
        self.build.discarded = None;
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
            Place::New | Place::Memory { .. } => self.ask_study_folder(),
        }
    }

    fn save_study_as(&mut self) {
        let writable = |b: &Builder| !b.doc.read_only();
        if self.builder.as_ref().is_some_and(writable) && self.build.saves.in_flight() == 0 {
            self.ask_study_folder();
        }
    }

    /// Asks for the folder to save the study in. One dialog is open at a time: where there is one
    /// already the study is not saved, and not left.
    fn ask_study_folder(&mut self) {
        let Some(document) = self.builder.as_ref().map(Builder::document) else {
            return;
        };
        if self.folders.in_flight() > 0 {
            self.build.then = None;
            let ctx = self.base.ctx.clone();
            let why = "The study is not saved: a folder is being chosen already. Finish or cancel \
                       that first.";
            self.note(&ctx, ToastKind::Error, why.to_owned());
            return;
        }
        self.ask_folder(FolderFor::Study { document });
    }

    /// Saves the study `document` in the folder chosen for it; none: it is not saved, and not left
    /// either.
    pub(super) fn save_study_in(&mut self, document: u64, folder: Option<&Path>) {
        let open = self.builder.as_ref();
        match (open.filter(|b| b.document() == document), folder) {
            (Some(builder), Some(folder)) => {
                let path = builder.file_in(folder);
                self.save_study_to(path);
            }
            (Some(_), None) => self.build.then = None,
            (None, Some(_)) => {
                let ctx = self.base.ctx.clone();
                let why = "Nothing is saved: the study the folder was chosen for is not open any \
                           more.";
                self.note(&ctx, ToastKind::Error, why.to_owned());
            }
            (None, None) => {}
        }
    }

    fn save_study_to(&mut self, path: PathBuf) {
        let Some(builder) = &mut self.builder else {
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

    fn start_save(&mut self, mut job: SaveJob) {
        let ctx = self.base.ctx.clone();
        let disk = self.build.disk.clone();
        self.build.saves.spawn(async move {
            job.meet();
            let done = disk.save(job.files.clone(), job.read.clone()).await;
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
                        // (a message would go with the window, or stay behind a study it is not of)
                        match builder.take_too_large() {
                            Some(large) => self.build.warned = Some((next, large)),
                            // asks again where something was edited while it was saved
                            None => self.leave(next),
                        }
                    }
                }
            }
            Err(SaveError::Changed(theirs)) if of.is_some() => {
                let mut files = Vec::new();
                let shared = job.same_scene && job.sharer.is_some();
                let read = job.files.iter().zip(&mut job.read).enumerate();
                for (i, ((path, _), read)) in read {
                    let Some((_, there)) = theirs.iter().find(|(of, _)| of == path) else {
                        continue;
                    };
                    let what = match (i, read.is_empty()) {
                        (_, false) => There::Changed,
                        (0, true) if shared => There::Shared,
                        (0, true) => There::AnotherScene,
                        _ => There::Another,
                    };
                    files.push((path.clone(), what));
                    read.clone_from(there);
                }
                job.share_agreed |= files.iter().any(|(_, what)| *what == There::Shared);
                self.build.replace = Some(Replace { job, files });
            }
            Err(error) => {
                self.build.then = None;
                let why = match error {
                    SaveError::Failed { path, why, written } => {
                        if let Some(builder) = of {
                            builder.wrote(&job, &written);
                        }
                        let mut why = format!("{}: {why}.", path.display());
                        for path in written {
                            why.push_str(&format!(" {} is written already.", file_name(&path)));
                        }
                        why
                    }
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
        // (a study that was read waits while something is asked)
        if !self.build.asks() {
            self.take_opened(ctx);
        }
        for (job, done) in self.build.saves.take() {
            self.take_save(ctx, job, done);
        }
        for why in self.build.saves.panics() {
            self.build.then = None;
            self.build.save_again = false;
            let why = format!("The study is not saved. Studio failed while it wrote it: {why}.");
            self.note(ctx, ToastKind::Error, why);
        }
        if self.build.saves.in_flight() == 0 && std::mem::take(&mut self.build.save_again) {
            self.save_study();
        }
        self.hold_close(ctx);
        // (a dialog of the window has fields of its own, with an undo of theirs)
        #[cfg(not(target_arch = "wasm32"))]
        let beside = self.settings.shown();
        #[cfg(target_arch = "wasm32")]
        let beside = false;
        if self.building() && !self.build.asks() && !beside {
            for ask in self.build_keys(ctx) {
                self.do_build(ask);
            }
        }
        if self.build.opening.is_some() || self.saving() {
            // (an answer may come just after its thread woke the window, and one that panicked
            // wakes none)
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let Some(builder) = &mut self.builder else {
            return;
        };
        let checks = self
            .build
            .checks
            .get_or_insert_with(|| Box::new(ThreadChecks::new(ctx.clone())));
        builder.follow(ctx, checks.as_mut(), &self.build.disk);
        let word = builder.take_saved_word();
        let refused = builder.take_refused();
        if !builder.settled() {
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

    /// Shows the study that was read, or why it was not. What was edited while it was read is asked
    /// about first.
    fn take_opened(&mut self, ctx: &egui::Context) {
        for (path, opened) in self.build.opened.take() {
            // (another was asked for since)
            if self.build.opening.as_ref() != Some(&path) {
                continue;
            }
            self.build.opening = None;
            let present = self.builder.as_ref();
            let present = present.map(|b| (b.document(), b.doc.revision()));
            let discarded = self.build.discarded.take();
            match opened {
                Ok(doc) => {
                    let next = Next::Show(path, Box::new(doc));
                    if discarded.is_some() && discarded == present {
                        self.go(next);
                    } else {
                        self.leave(next);
                    }
                }
                Err(why) => self.open_study_failed(ctx, why),
            }
        }
        for why in self.build.opened.panics() {
            self.build.opening = None;
            let why = format!("Studio failed while it read the study: {why}.");
            self.open_study_failed(ctx, why);
        }
    }

    fn open_study_failed(&mut self, ctx: &egui::Context, why: String) {
        // the start says it beside the way to another one, a window with something in it in a
        // message
        if self.studio.is_some() || self.server.is_some() || self.building() {
            let why = format!("The study could not be opened. {why}");
            self.note(ctx, ToastKind::Error, why);
        }
        self.build.failed = Some(why);
    }

    /// Keeps the window open over what is not saved, and asks.
    fn hold_close(&mut self, ctx: &egui::Context) {
        let closes = ctx.input(|i| i.viewport().close_requested());
        let loses = self.builder.as_ref().is_some_and(Builder::loses_work);
        if closes && loses && !self.build.given_up {
            self.sort_points_left();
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
            (Modifiers::COMMAND, Key::J, Ask::Messages),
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
        let narrow = self.base.ctx.content_rect().width() < NARROW;
        match (ask, &mut self.builder) {
            (Ask::Open, _) => self.pick_study(),
            (Ask::New, _) => self.leave(Next::New),
            (Ask::Save, _) => self.save_study(),
            (Ask::SaveAs, _) => self.save_study_as(),
            (Ask::View, _) => {
                self.sort_points_left();
                self.build.shown = false;
            }
            (Ask::Build, _) => self.build.shown = true,
            (Ask::Result, _) => self.ask_folder(FolderFor::Open),
            (Ask::Search, _) => match &mut self.studio {
                Some(s) => s.palette.open = true,
                None => self.palette.open = true,
            },
            (_, None) => {}
            (Ask::Undo, Some(builder)) => builder.undo(),
            (Ask::Redo, Some(builder)) => builder.redo(),
            // (the parts are tabs in a narrow window)
            (Ask::Outline, Some(builder)) if narrow => builder.tab = Tab::Outline,
            (Ask::Form, Some(builder)) if narrow => builder.tab = Tab::Form,
            (Ask::Messages, Some(builder)) if narrow => builder.tab = Tab::Messages,
            (Ask::Outline, Some(builder)) => builder.outline_shown = !builder.outline_shown,
            (Ask::Form, Some(builder)) => builder.form_shown = !builder.form_shown,
            (Ask::Messages, Some(builder)) => builder.messages_shown = !builder.messages_shown,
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
        let mut asks = title_bar(ui, builder, saving);
        let opening = self.opening.as_ref().map(|opening| &opening.address);
        if panels(ui, builder) {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(p.bg).inner_margin(24))
                .show(ui, |ui| {
                    let body = match opening {
                        Some(address) => format!("Opening {address}\u{2026}"),
                        None => "Open a result to see it here beside the study.".into(),
                    };
                    empty_state(ui, icons::CUBE, "Nothing is drawn yet", &body);
                    ui.add_space(10.0);
                    ui.vertical_centered(|ui| {
                        let label = format!("{}  Open a result", icons::FOLDER_OPEN);
                        let height = theme_in(ui).sizes.control_large;
                        let button = egui::Button::new(label).min_size(vec2(0.0, height));
                        let button = ui.add_enabled(opening.is_none(), button);
                        button.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                opening.is_none(),
                                "Open a result",
                            )
                        });
                        if button.clicked() {
                            asks.push(Ask::Result);
                        }
                    });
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
        self.ask_warned(ctx);
    }

    /// Tells what is wrong with the study that was saved, while it is still open to be changed.
    fn ask_warned(&mut self, ctx: &egui::Context) {
        let (Some((_, large)), Some(builder)) = (&self.build.warned, &self.builder) else {
            return;
        };
        let question = Question {
            id: "saved-too-large",
            title: format!("Leave {}?", builder.name()),
            body: vec![format!("It is saved. {large}")],
            buttons: &["Go on", "Keep it open"],
            focus: 1,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) => {
                if let Some((next, _)) = self.build.warned.take() {
                    self.leave(next);
                }
            }
            Some(_) => self.build.warned = None,
        }
    }

    fn ask_leave(&mut self, ctx: &egui::Context) {
        let (Some(next), Some(builder)) = (&self.build.leaving, &self.builder) else {
            return;
        };
        if self.build.replace.is_some() {
            return;
        }
        let what = match next {
            Next::Open(path) | Next::Show(path, _) if matches!(&builder.place, Place::Disk(open) if open == path) => {
                "The study is read again from its file.".to_owned()
            }
            Next::Open(path) | Next::Show(path, _) => {
                format!("{} is opened in its place.", study_name(path))
            }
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
                // (the study stays while the other is read: what is edited then is asked about)
                self.build.discarded = Some((builder.document(), builder.doc.revision()));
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
        let sharer = replace.job.sharer.as_deref().map(|path| path.display());
        let body = replace.files.iter().map(|(path, there)| {
            let name = file_name(path);
            let folder = path.parent().unwrap_or(path).display();
            match (there, &sharer) {
                (There::Changed, _) => {
                    format!("{name} was changed by another program since it was read here.")
                }
                (There::Shared, Some(sharer)) => format!(
                    "{name} is the scene of {sharer} as well: both studies use it, and it changes \
                     for both. To keep that one as it is, cancel and give the scene another name."
                ),
                (There::AnotherScene, _) => format!(
                    "{name} is there already, in {folder}, and is another file. The scene open \
                     here is saved in its place; that file is not loaded."
                ),
                _ => format!("{name} is there already, in {folder}, and is another file."),
            }
        });
        let one = replace.files.len() == 1;
        let mut body: Vec<String> = body.collect();
        let lost = match replace.files.as_slice() {
            [(_, There::Shared)] => "The scene as it is now is lost.",
            [_] => "What it holds is lost.",
            _ => "What they hold is lost.",
        };
        body.push(lost.into());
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

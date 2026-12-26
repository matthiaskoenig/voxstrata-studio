//! Build mode: the window while a study is edited in it. The study and what is known of it are
//! the [`Builder`]'s; here are the commands, the title bar, the panels' places, and what is asked
//! before a file is replaced or a study is left.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Frame, Key, Margin, Modifiers, Panel, RichText, Ui, vec2};
use voxstrata_data::BoxFuture;
use voxstrata_doc::BrowserRun;
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::command::Command as Edit;
use voxstrata_doc::lobule::LobuleRun;
use voxstrata_ui::widgets::{
    Command, ToastKind, dialog, from_the_left, icon_button, off_because, pill, primary_button,
    scroll_bar_room, secondary_button, segmented,
};
use voxstrata_ui::{icons, text, theme, theme_in, weight};

use super::build_scene::SceneUi;
#[cfg(not(target_arch = "wasm32"))]
use super::closing::Writes;
#[cfg(not(target_arch = "wasm32"))]
use super::model_editor::Offered;
use super::page_runs::PagePart;
use super::page_studies::{self, Several};
use super::start::FolderFor;
use super::{NARROW, StudioApp, editor_pane};
use crate::builder::checks::{Checks, ThreadChecks};
use crate::builder::demos::{self, Demo, OfDemo, Wish};
use crate::builder::draft::Draft;
use crate::builder::editors::written;
use crate::builder::files::{Disk, Files, SaveError, file_name};
use crate::builder::gather::Shelf;
use crate::builder::{ArchiveJob, Builder, Place, SaveJob, Tab, WantedFile, named, study_name};
use crate::reads::Reads;
use crate::zip::Part;

/// Asks the reader for a file, starting in the folder given; none: they chose none.
pub type FilePicker = Box<dyn Fn(Option<PathBuf>) -> BoxFuture<'static, Option<PathBuf>>>;

/// What is asked of Build mode, by a button, a key or the palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ask {
    /// Choose a study and open it.
    Open,
    /// Open a demo of the page.
    Demo(Demo),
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
    /// Take in a study archive of the model editor; in a page open the archive of a study.
    TakeIn,
    /// Show the service of the model editor, started where none runs.
    ModelEditor,
    /// Open the settings of the window.
    Settings,
    /// Take in the study the model editor has.
    TakeStudy,
    /// Open the composition in the model editor that the study came from.
    EditModel,
    /// Open the result of the simulation that ended in the model editor.
    OpenSimulated,
    /// Run the study, or stop its run.
    Run,
    Stop,
    /// Build the mesh of the scene, or stop that.
    Mesh,
    StopMesh,
}

/// Where a study is read from.
#[derive(Clone)]
pub(super) enum Where {
    /// A file of this machine.
    File(PathBuf),
    /// An http address.
    Address(String),
    /// A ZIP archive called so.
    Archive { name: String, bytes: Part },
    /// A folder or an archive called so, and the study in it; none: the one there is.
    Shelf {
        name: String,
        shelf: Arc<dyn Shelf>,
        study: Option<String>,
    },
    /// The live inputs of a page: a demo.
    Demo(Box<demos::Asked>),
}

impl Where {
    /// What is opened, as the window names it.
    pub(super) fn name(&self) -> String {
        match self {
            Where::File(path) => study_name(path),
            Where::Address(address) => page_studies::name_at(address),
            Where::Archive { name, .. } | Where::Shelf { name, .. } => name.clone(),
            Where::Demo(asked) => asked.demo.title().to_owned(),
        }
    }

    /// Where it is, as the window says it while it is read.
    fn words(&self) -> String {
        match self {
            Where::File(path) => path.display().to_string(),
            Where::Address(address) => address.clone(),
            Where::Archive { name, .. } | Where::Shelf { name, .. } => name.clone(),
            Where::Demo(asked) => asked.demo.title().to_owned(),
        }
    }

    /// The same as a link names it.
    pub(super) fn link(&self) -> Option<String> {
        match self {
            Where::File(_) | Where::Address(_) => Some(self.words()),
            Where::Archive { .. } | Where::Shelf { .. } | Where::Demo(_) => None,
        }
    }

    /// Whether the study at `place` was read from there.
    fn is(&self, place: &Place) -> bool {
        match (self, place) {
            (Where::File(path), Place::Disk(open)) => path == open,
            (Where::Address(from), Place::Memory { address, .. }) => address.as_ref() == Some(from),
            _ => false,
        }
    }
}

/// What was read.
pub(super) enum Got {
    /// A study, and where it is kept.
    Study(Box<StudyDoc>, Place),
    /// A demo.
    Demo(Box<demos::Read>),
    /// Several, of which one is to be chosen.
    Several(Several),
}

/// What follows once the study is left.
#[derive(Clone)]
pub(super) enum Next {
    /// The study there is read, to be opened.
    Open(Where),
    /// This one, which was read from there, is opened.
    Show(Where, Box<StudyDoc>, Place),
    /// This demo, which was read, is opened.
    ShowDemo(Box<demos::Asked>, Box<demos::Read>),
    /// This draft is opened.
    Restore(Box<Draft>),
    /// This study of the model editor is taken in, and opened then.
    #[cfg(not(target_arch = "wasm32"))]
    TakeIn(Box<Offered>),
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
    pub(super) disk: Arc<dyn Files>,
    /// Whether the window shows the study.
    shown: bool,
    /// How many studies were opened: the number of the last.
    documents: u64,
    checks: Option<Box<dyn Checks>>,
    pick: Option<FilePicker>,
    picked: Reads<Option<PathBuf>>,
    /// The file a study is to name, and its path as it is written there; none: none was chosen.
    named: Reads<(WantedFile, Option<Result<String, String>>)>,
    /// The study on its way.
    opening: Option<Where>,
    /// How many were asked for: the number of the last.
    openings: u64,
    opened: Reads<(u64, Result<Got, String>)>,
    /// The studies of which one is to be chosen.
    pub(super) several: Option<Several>,
    /// Where the study is that was asked for last, as a link names it, while it is not open.
    pub(super) asked: Option<String>,
    /// The demo that was asked for last, while it did not open.
    pub(super) asked_demo: Option<Box<demos::Asked>>,
    /// The archive chosen in a page, and those on their way to its downloads.
    pub(super) archives_picked: Reads<Option<page_studies::PickedArchive>>,
    pub(super) archives: Reads<(ArchiveJob, Result<(), String>)>,
    /// What went wrong with the last one, and why.
    failed: Option<(&'static str, String)>,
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
    /// The view of its scene.
    pub(super) scene: SceneUi,
    /// Whether the window closes over what is not saved.
    given_up: bool,
    /// How far it is with closing over files that are being written.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) writes: Writes,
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
            named: Reads::default(),
            opening: None,
            openings: 0,
            opened: Reads::default(),
            several: None,
            asked: None,
            asked_demo: None,
            archives_picked: Reads::default(),
            archives: Reads::default(),
            failed: None,
            saves: Reads::default(),
            save_again: false,
            leaving: None,
            then: None,
            warned: None,
            replace: None,
            discarded: None,
            scene: SceneUi::default(),
            given_up: false,
            #[cfg(not(target_arch = "wasm32"))]
            writes: Writes::No,
        }
    }
}

impl BuildMode {
    pub(super) fn settled(&self) -> bool {
        self.picked.in_flight() == 0
            && self.named.in_flight() == 0
            && self.opening.is_none()
            && self.archives_picked.in_flight() == 0
            && self.archives.in_flight() == 0
            && self.saves.in_flight() == 0
            && self.scene.settled()
    }

    /// Why the study asked for last did not open.
    pub(super) fn failed(&self) -> Option<&str> {
        self.failed.as_ref().map(|(_, why)| why.as_str())
    }

    /// What went wrong with that one, and why.
    pub(super) fn failure(&self) -> Option<(&'static str, &str)> {
        let failed = self.failed.as_ref();
        failed.map(|(what, why)| (*what, why.as_str()))
    }

    /// Whether a study is being written.
    pub(super) fn saving(&self) -> bool {
        self.saves.in_flight() > 0 || self.archives.in_flight() > 0
    }

    /// Whether a save is under way, or waits for an answer.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn saves_go(&self) -> bool {
        self.saving() || self.replace.is_some()
    }

    /// What was given up for a study that does not come is not given up.
    pub(super) fn give_nothing_up(&mut self) {
        self.discarded = None;
    }

    /// The window stays open: what was given up as it was to close is not given up.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn keep_open(&mut self) {
        self.discarded = None;
        self.writes = Writes::No;
    }

    /// How many checks the page's worker did; none where none is asked.
    pub(super) fn checked_by_worker(&self) -> Option<u64> {
        self.checks.as_ref().and_then(|checks| checks.by_worker())
    }

    /// Whether the user is asked about the study before the window closes.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn asks_to_close(&self) -> bool {
        matches!(self.leaving, Some(Next::Close))
    }

    /// Whether a question waits for its answer.
    pub(super) fn asks(&self) -> bool {
        self.leaving.is_some()
            || self.warned.is_some()
            || self.replace.is_some()
            || self.several.is_some()
    }
}

/// What checks the studies of a window: a thread, and in a page its worker.
fn checks_of(ctx: &egui::Context) -> Box<dyn Checks> {
    #[cfg(target_arch = "wasm32")]
    if let Some(worker) = crate::mesh_worker::mesh_link() {
        return Box::new(crate::builder::checks::WorkerChecks::new(
            ctx.clone(),
            worker,
        ));
    }
    Box::new(ThreadChecks::new(ctx.clone()))
}

/// The system's own dialog.
#[cfg(not(target_arch = "wasm32"))]
fn pick_file(
    title: &str,
    kind: (&str, &[&str]),
    start: Option<PathBuf>,
) -> BoxFuture<'static, Option<PathBuf>> {
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title(title)
        .add_filter(kind.0, kind.1)
        .add_filter("All files", &["*"]);
    if let Some(start) = start {
        dialog = dialog.set_directory(start);
    }
    let asked = dialog.pick_file();
    Box::pin(async move { asked.await.map(|file| file.path().to_owned()) })
}

/// A page's picker comes with its studies.
#[cfg(target_arch = "wasm32")]
fn pick_file(
    _title: &str,
    _kind: (&str, &[&str]),
    _start: Option<PathBuf>,
) -> BoxFuture<'static, Option<PathBuf>> {
    Box::pin(std::future::ready(None))
}

/// Whether `path` is that of a study and not of a store, which is a folder.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn is_study(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "json") && !path.is_dir()
}

/// The commands of Build mode where `builder` is open, and whether that is `shown`; there is one to
/// stop the run while one `goes` (none: the window runs no studies), and one to stop the mesh while
/// one is `meshing`. A `page` has others: which, and whether it can ask for a folder.
pub(super) fn commands(
    builder: Option<&Builder>,
    shown: bool,
    goes: Option<bool>,
    meshing: bool,
    page: Option<bool>,
) -> Vec<Command> {
    let new = |id: &str, title: &str| Command::new(id, "Build", title);
    let mut out = match page {
        None => vec![
            new("build.open", "Open a study"),
            new("build.new", "New study"),
            new("build.take_in", "Take in a study archive"),
            new("build.model_editor", "Model editor"),
        ],
        Some(folders) => {
            let folder = folders.then(|| new("build.open", "Open a study folder"));
            let more = [
                new("build.take_in", "Open a study ZIP"),
                new("build.new", "New study"),
            ];
            folder.into_iter().chain(more).collect()
        }
    };
    if goes == Some(true) {
        out.push(new("build.stop", "Stop the run"));
    }
    if meshing {
        out.push(new("build.stop_mesh", "Stop the mesh"));
    }
    let Some(builder) = builder else {
        return out;
    };
    if !shown {
        out.push(new("build.show", "Show the study"));
        return out;
    }
    if goes == Some(false) {
        out.push(new("build.run", "Run"));
    }
    if !meshing && page.is_none() && builder.has_mesh() {
        out.push(new("build.mesh", "Build the mesh"));
    }
    if !builder.doc.read_only() {
        out.push(new("build.save", "Save").shortcut("Ctrl S"));
        out.push(match page {
            None => new("build.save_as", "Save as"),
            Some(_) => new("build.save_as", "Download as ZIP"),
        });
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
        "build.take_in" => Ask::TakeIn,
        "build.model_editor" => Ask::ModelEditor,
        "build.take_study" => Ask::TakeStudy,
        "build.edit_model" => Ask::EditModel,
        "build.open_simulated" => Ask::OpenSimulated,
        "build.run" => Ask::Run,
        "build.stop" => Ask::Stop,
        "build.mesh" => Ask::Mesh,
        "build.stop_mesh" => Ask::StopMesh,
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

/// Draws the title bar of Build mode; what its buttons ask. `run`: whether Run is on, else why not;
/// `goes`: whether a run goes; `editor`: whether the window opens the model editor.
pub(super) fn title_bar(
    ui: &mut Ui,
    builder: &Builder,
    saving: bool,
    run: &Result<(), String>,
    goes: bool,
    editor: bool,
) -> Vec<Ask> {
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
                    // (in the order they read in, for the keyboard)
                    from_the_left(ui, "title-bar-buttons", |ui| {
                        if !builder.doc.read_only() {
                            edit_buttons(ui, builder, saving, &mut asks);
                        }
                        // (the panel of the run is on another tab of a narrow window)
                        let stops = goes && narrow;
                        match stops {
                            true => stop_button(ui, &mut asks),
                            false => run_button(ui, builder, run, narrow, &mut asks),
                        }
                        // (a narrow window has it among its commands)
                        if editor && !narrow {
                            asks.extend(model_editor_button(ui));
                        }
                        let search = icon_button(
                            ui,
                            icons::MAGNIFYING_GLASS,
                            "Search commands",
                            Some("Ctrl K"),
                        );
                        if search.clicked() {
                            asks.push(Ask::Search);
                        }
                    });
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        name_label(ui, builder);
                    });
                });
            });
        });
    asks
}

/// The button of the title bars that opens the model editor; what it asks.
pub(super) fn model_editor_button(ui: &mut Ui) -> Option<Ask> {
    let button = icon_button(ui, icons::GRAPH, "Model editor", None);
    button.clicked().then_some(Ask::ModelEditor)
}

/// Where the window keeps the place of its Run button, for its tests.
pub(super) fn run_place() -> egui::Id {
    egui::Id::unique("build-run-button")
}

/// Where the window keeps the place of Stop in its bar, for its tests.
pub(super) fn stop_place() -> egui::Id {
    egui::Id::unique("build-stop-button")
}

/// Run, or why it is off.
fn run_button(
    ui: &mut Ui,
    builder: &Builder,
    run: &Result<(), String>,
    narrow: bool,
    asks: &mut Vec<Ask>,
) {
    let button = ui.add_enabled_ui(run.is_ok(), |ui| {
        let button = match narrow {
            // (the study's name needs the room)
            true => primary_button(ui, icons::PLAY),
            false => primary_button(ui, &format!("{}  Run", icons::PLAY)),
        };
        let on = ui.is_enabled();
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, "Run"));
        button
    });
    ui.data_mut(|d| d.insert_temp(run_place(), button.inner.rect));
    let button = match run {
        Ok(()) => button.inner.on_hover_text(match builder.place {
            Place::Memory { .. } => "Run the study in this browser",
            _ => "Save the study and run it",
        }),
        Err(why) => off_because(button.inner, why),
    };
    if button.clicked() {
        asks.push(Ask::Run);
    }
}

/// Stop, in the room of Run: its icon alone, as Run is there, so that nothing in the bar moves as a
/// run starts.
fn stop_button(ui: &mut Ui, asks: &mut Vec<Ask>) {
    let size = ui.data(|d| d.get_temp::<egui::Rect>(run_place()));
    let size = size.map_or(egui::Vec2::ZERO, |run| run.size());
    let label = icons::STOP;
    let button = ui.add(egui::Button::new(label).min_size(size));
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Stop"));
    ui.data_mut(|d| d.insert_temp(stop_place(), button.rect));
    if button.on_hover_text("Stop the run").clicked() {
        asks.push(Ask::Stop);
    }
}

/// Undo, Redo and Save, from the left.
fn edit_buttons(ui: &mut Ui, builder: &Builder, saving: bool, asks: &mut Vec<Ask>) {
    for (name, icon, keys, label, ask) in [
        (
            "Undo",
            icons::ARROW_U_UP_LEFT,
            "Ctrl Z",
            builder.doc.can_undo(),
            Ask::Undo,
        ),
        (
            "Redo",
            icons::ARROW_U_UP_RIGHT,
            "Ctrl Shift Z",
            builder.doc.can_redo(),
            Ask::Redo,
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
    let can_save = builder.unsaved() && !saving;
    // (a surface has one primary action, and that is Run)
    let save = ui.add_enabled_ui(can_save, |ui| secondary_button(ui, "Save", 56.0));
    let save = if saving {
        off_because(save.inner, "The study is being saved")
    } else {
        let what = match builder.place {
            Place::Memory { .. } => "Download the study as a ZIP archive  (Ctrl S)",
            _ => "Save the study  (Ctrl S)",
        };
        off_because(save.inner, "Nothing is changed since the study was saved").on_hover_text(what)
    };
    if save.clicked() {
        asks.push(Ask::Save);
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

/// Draws what belongs to the outline under it: the panel of the mesh and of the run.
pub(super) struct Under<'a> {
    /// Whether nothing was run yet: it is as small as what it says then.
    pub(super) idle: bool,
    /// The height it needs, points; none where nothing is run (in a page).
    pub(super) height: Option<f32>,
    /// Whether what it says scrolls: it does not grow with it by itself then.
    pub(super) scrolls: bool,
    pub(super) show: &'a mut dyn FnMut(&mut Ui, &mut Builder),
    /// The way back to the model editor, where the study came from there: whether it can be gone
    /// now, and whether it is asked for.
    pub(super) way_back: Option<(bool, &'a mut bool)>,
}

/// The button over the outline of a study that came from the model editor, which leads back to its
/// model; whether it is pressed.
fn way_back(ui: &mut Ui, on: bool) -> bool {
    let label = format!("{}  Edit the model", icons::GRAPH);
    let button = ui.add_enabled_ui(on, |ui| {
        let button = ui.add(egui::Button::new(label));
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, "Edit the model"));
        button
    });
    let button = match on {
        true => button
            .inner
            .on_hover_text("Open the model this study came from in the model editor"),
        false => off_because(
            button.inner,
            "The model editor is being asked for the model",
        ),
    };
    button.clicked()
}

/// The outline, and `under` it the panel of the run in the height it needs, or was given.
fn outline(ui: &mut Ui, builder: &mut Builder, under: Under) {
    let above = |ui: &mut Ui, back: Option<(bool, &mut bool)>| {
        let Some((on, asked)) = back else {
            return;
        };
        let height = ui.spacing().interact_size.y + 8.0;
        let panel = Panel::top("outline-way-back").exact_size(height);
        panel.frame(Frame::new()).show(ui, |ui| {
            ui.horizontal(|ui| *asked = way_back(ui, on));
        });
    };
    let Some(needed) = under.height else {
        above(ui, under.way_back);
        return builder.outline(ui);
    };
    let p = theme_in(ui).palette;
    let height = ui.available_height();
    let margin = Margin {
        right: scroll_bar_room(ui) as i8,
        top: 8,
        ..Margin::ZERO
    };
    let most = (height * 0.7).max(1.0);
    // (the line between the outline and the panel is of the panel's height)
    let line = ui.visuals().widgets.noninteractive.bg_stroke.width.round();
    let needs = needed + margin.sum().y + line;
    let least = RUN.min(height * 0.5).max(needs).min(most);
    let panel = match under.idle {
        // (what scrolls is as high as it is let be: that is said here)
        true if under.scrolls => Panel::bottom("run-panel-idle")
            .resizable(false)
            .exact_size(needs.min(most)),
        true => Panel::bottom("run-panel-idle").resizable(false),
        false => Panel::bottom("run-panel")
            .resizable(true)
            .default_size(RUN)
            .size_range(least..=most),
    };
    panel
        .frame(Frame::new().fill(p.panel).inner_margin(margin))
        .show(ui, |ui| (under.show)(ui, builder));
    above(ui, under.way_back);
    builder.outline(ui);
}

/// The height of the panel of the run at first, points.
const RUN: f32 = 250.0;

/// Draws the panels of Build mode around the views; whether the views are in sight.
pub(super) fn panels(ui: &mut Ui, builder: &mut Builder, under: Under) -> bool {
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
                Tab::Outline => outline(ui, builder, under),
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
            .show(ui, |ui| outline(ui, builder, under));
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

    /// What the window drew of the study's scene last; none where it drew none (for tests).
    pub fn scene_seen(&self) -> Option<&crate::builder::scene_view::SceneSeen> {
        self.build.scene.seen().filter(|_| self.building())
    }

    /// Shows the place `at` of the study open in its form, as a click on a message does.
    pub fn show_in_study(&mut self, at: voxstrata_doc::command::At) {
        if let Some(builder) = &mut self.builder {
            builder.go_to(at);
            self.base.ctx.request_repaint();
        }
    }

    /// The same by its pointer in the study's file.
    pub fn show_in_study_at(&mut self, pointer: &str) {
        let part = voxstrata_doc::command::Part::Study;
        self.show_in_study(voxstrata_doc::command::At::new(part, pointer));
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
        self.leave(Next::Open(Where::File(path)));
    }

    /// Opens `demo` with the `inputs` of a link, once the study open is saved or given up; `named`
    /// are those an element's attributes named last.
    pub(super) fn open_demo(&mut self, demo: Demo, inputs: LobuleRun, named: LobuleRun) {
        let live = self.running.page.as_ref().and_then(PagePart::demos);
        let Some(live) = live.cloned() else {
            return;
        };
        let run = BrowserRun {
            lobule: inputs,
            ..BrowserRun::default()
        };
        let asked = demos::Asked {
            demo,
            run,
            named,
            live,
        };
        self.leave(Next::Open(Where::Demo(Box::new(asked))));
    }

    /// The study on its way.
    pub(super) fn study_opening(&self) -> Option<&Where> {
        self.build.opening.as_ref()
    }

    /// The same, as the window says it.
    pub(super) fn study_opening_words(&self) -> Option<String> {
        self.build.opening.as_ref().map(Where::words)
    }

    // --- opening and leaving --------------------------------------------------------------------

    /// Goes on to `next`, at once where the study open loses nothing by it.
    pub(super) fn leave(&mut self, next: Next) {
        // (what is left is not run any more)
        self.drop_wish();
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

    pub(super) fn go(&mut self, next: Next) {
        let ctx = self.base.ctx.clone();
        ctx.request_repaint();
        match next {
            Next::New => {
                let (doc, place) = self.new_study();
                self.show_study(doc, place);
            }
            Next::Restore(draft) => self.restore(*draft),
            #[cfg(not(target_arch = "wasm32"))]
            Next::TakeIn(offered) => self.take_in_entry(offered.entry, offered.service),
            Next::Close => {
                if !self.writes_hold() && !self.run_holds() && !self.service_holds() {
                    self.build.given_up = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Next::Show(_, doc, place) => self.show_study(*doc, place),
            Next::ShowDemo(asked, read) => self.show_demo(&asked, *read),
            Next::Open(from) => {
                self.build.failed = None;
                self.build.asked_demo = None;
                self.build.opening = Some(from.clone());
                self.build.openings += 1;
                let number = self.build.openings;
                let disk = self.build.disk.clone();
                self.build.opened.spawn_waking(&ctx, async move {
                    let opened = match from {
                        Where::File(path) => {
                            let opened = disk.open(path.clone()).await;
                            opened.map(|doc| Got::Study(Box::new(doc), Place::Disk(path)))
                        }
                        Where::Demo(asked) => {
                            let read = demos::read(&asked).await;
                            read.map(|read| Got::Demo(Box::new(read)))
                        }
                        from => page_studies::read(from).await,
                    };
                    (number, opened)
                });
            }
        }
    }

    /// Whether the user gave up what is not saved of the study open, as it is now.
    pub(super) fn given_up(&self) -> bool {
        let open = self.builder.as_ref();
        let present = open.map(|b| (b.document(), b.doc.revision()));
        self.build.discarded.is_some() && self.build.discarded == present
    }

    /// Closes the window now that its run or its service ended, or its files are written. What was
    /// edited since it was given up is asked about.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn close_now(&mut self) {
        match self.given_up() {
            true => self.go(Next::Close),
            false => self.leave(Next::Close),
        }
    }

    pub(super) fn show_study(&mut self, doc: StudyDoc, place: Place) {
        #[cfg(not(target_arch = "wasm32"))]
        let path = match &place {
            Place::Disk(path) => Some(path.clone()),
            _ => None,
        };
        self.build.documents += 1;
        if self.build.documents > 1 {
            self.forget_link_view();
        }
        self.build.failed = None;
        self.build.asked = None;
        self.build.asked_demo = None;
        self.build.replace = None;
        self.build.warned = None;
        self.build.shown = true;
        // (what was to follow was to follow the study before)
        self.build.then = None;
        self.build.save_again = false;
        self.build.discarded = None;
        self.builder = Some(Builder::new(doc, place, self.build.documents));
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.vessels_for(path.as_deref());
            if let Some(path) = path {
                self.remember(&path);
            }
        }
    }

    /// Shows the demo `asked`, which was `read`.
    fn show_demo(&mut self, asked: &demos::Asked, read: demos::Read) {
        let place = Place::Memory {
            name: asked.demo.title().to_owned(),
            files: read.files,
            address: None,
        };
        self.show_study_of(read.doc, place, OfDemo::new(asked, read.base));
    }

    /// Shows the study `doc` of `place`, which is `demo`.
    pub(super) fn show_study_of(&mut self, doc: StudyDoc, place: Place, demo: OfDemo) {
        // (the view of the page's link is that of a run of any of its demos)
        let view = self.link_store.take();
        self.show_study(doc, place);
        self.link_store = view;
        self.builder = self.builder.take().map(|b| b.with_demo(demo));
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
            None => pick_file("Choose a study", ("Study", &["json"]), start),
        };
        let ctx = self.base.ctx.clone();
        self.build.picked.spawn_waking(&ctx, asked);
    }

    /// Asks for `wanted`, a file or a folder the study is to name. How its path is written is found
    /// out beside the dialog: that asks the disk. One is asked for at a time.
    fn pick_named(&mut self, wanted: WantedFile) {
        if self.build.named.in_flight() > 0 {
            return;
        }
        let start = wanted.from.clone();
        let asked = match (wanted.kind(), &self.build.pick) {
            (Some(_), Some(pick)) => pick(start),
            (Some(kind), None) => pick_file(&wanted.title(), kind, start),
            (None, _) => match self.folder_dialog(&wanted.title(), start) {
                Some(asked) => asked,
                None => return,
            },
        };
        let ctx = self.base.ctx.clone();
        self.build.named.spawn_waking(&ctx, async move {
            let path = asked.await;
            let path = path.map(|path| {
                let path = written(wanted.from.as_deref(), &path);
                path.map_err(|why| why.to_string())
            });
            (wanted, path)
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
        if self.saving() {
            self.build.save_again = true;
            return;
        }
        match builder.place.clone() {
            Place::Disk(path) => self.save_study_to(path),
            Place::New => self.ask_study_folder(),
            Place::Memory { .. } => self.save_archive(),
        }
    }

    fn save_study_as(&mut self) {
        let writable = |b: &Builder| !b.doc.read_only();
        if self.builder.as_ref().is_some_and(writable) && !self.saving() {
            match self.in_page() {
                true => self.save_archive(),
                false => self.ask_study_folder(),
            }
        }
    }

    /// Asks for the folder to save the study in. One dialog is open at a time: where there is one
    /// already the study is not saved, and not left.
    pub(super) fn ask_study_folder(&mut self) {
        let Some(document) = self.builder.as_ref().map(Builder::document) else {
            return;
        };
        if self.folders.in_flight() > 0 {
            self.build.then = None;
            self.drop_wish();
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
            (Some(_), None) => {
                self.build.then = None;
                self.drop_wish();
            }
            (None, Some(_)) => {
                let ctx = self.base.ctx.clone();
                let why = "Nothing is saved: the study the folder was chosen for is not open any \
                           more.";
                self.note(&ctx, ToastKind::Error, why.to_owned());
            }
            (None, None) => {}
        }
    }

    pub(super) fn save_study_to(&mut self, path: PathBuf) {
        let Some(builder) = &mut self.builder else {
            return;
        };
        match builder.save_job(path) {
            Ok(job) => self.start_save(job),
            Err(why) => {
                let ctx = self.base.ctx.clone();
                self.not_saved(&ctx, &why);
            }
        }
    }

    /// Says why the study is not saved. What was to follow does not: it is not left, and not run.
    pub(super) fn not_saved(&mut self, ctx: &egui::Context, why: &str) {
        self.build.then = None;
        self.stay_open();
        let what = match self.drop_wish() {
            true => "The study is not saved, and nothing runs.",
            false => "The study is not saved.",
        };
        self.note(ctx, ToastKind::Error, format!("{what} {why}"));
    }

    /// The window does not close by itself any more: there is something to say, or to ask.
    pub(super) fn stay_open(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.build.writes = Writes::No;
        }
    }

    fn start_save(&mut self, mut job: SaveJob) {
        let ctx = self.base.ctx.clone();
        let disk = self.build.disk.clone();
        self.build.saves.spawn_waking(&ctx, async move {
            job.meet();
            let done = disk.save(job.files.clone(), job.read.clone()).await;
            (job, done)
        });
    }

    fn take_save(&mut self, ctx: &egui::Context, mut job: SaveJob, done: Result<(), SaveError>) {
        let of = self.builder.as_mut();
        let of = of.filter(|builder| builder.document() == job.document);
        match done {
            Ok(()) => {
                let saved = job.of();
                if let Some(builder) = of {
                    builder.saved(job);
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Some(Place::Disk(path)) = self.builder.as_ref().map(|b| b.place.clone())
                    {
                        self.remember(&path);
                    }
                    self.after_save();
                }
                self.saved_for_run(saved);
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
                self.stay_open();
                job.share_agreed |= files.iter().any(|(_, what)| *what == There::Shared);
                self.build.replace = Some(Replace { job, files });
            }
            Err(error) => {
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
                self.not_saved(ctx, &why);
            }
        }
    }

    /// Goes on to what was to follow the save.
    pub(super) fn after_save(&mut self) {
        let Some(builder) = &mut self.builder else {
            return;
        };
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

    /// Takes what came of the saves, whether the window is drawn or not.
    pub(super) fn follow_saves(&mut self, ctx: &egui::Context) {
        for (job, done) in self.build.archives.take() {
            self.take_archive(ctx, job, done);
        }
        for (job, done) in self.build.saves.take() {
            self.take_save(ctx, job, done);
        }
        let mut panics = self.build.saves.panics();
        panics.extend(self.build.archives.panics());
        for why in panics {
            self.build.save_again = false;
            self.not_saved(ctx, &format!("Studio failed while it wrote it: {why}."));
        }
        if !self.saving() && std::mem::take(&mut self.build.save_again) {
            self.save_study();
        }
    }

    // --- in every pass --------------------------------------------------------------------------

    /// Takes what came for the study and what the keys ask, before the window is drawn.
    pub(super) fn follow_build(&mut self, ctx: &egui::Context) {
        for path in self.build.picked.take().into_iter().flatten() {
            self.open_study(path);
        }
        self.follow_archives(ctx);
        for (wanted, path) in self.build.named.take() {
            if let (Some(builder), Some(path)) = (&mut self.builder, path) {
                builder.file_chosen(wanted, path);
            }
        }
        if let Some(wanted) = self.builder.as_mut().and_then(Builder::take_wanted) {
            self.pick_named(wanted);
        }
        // (a study that was read waits while something is asked)
        if !self.asks_of_build() {
            self.take_opened(ctx);
        }
        self.follow_saves(ctx);
        // (a dialog of the window has fields of its own, with an undo of theirs, or hides the study)
        #[cfg(not(target_arch = "wasm32"))]
        let beside = self.settings.shown() || self.model_editor.shown();
        #[cfg(target_arch = "wasm32")]
        let beside = false;
        if self.building() && !self.asks_of_build() && !beside {
            for ask in self.build_keys(ctx) {
                self.do_build(ask);
            }
        }
        if self.build.opening.is_some() || self.saving() {
            // (what was read waits while something is asked)
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        self.build.scene.begin_pass();
        let Some(builder) = &mut self.builder else {
            return;
        };
        let checks = self.build.checks.get_or_insert_with(|| checks_of(ctx));
        #[cfg(not(target_arch = "wasm32"))]
        builder.keep_meshes_in(self.settings.runs());
        builder.follow(ctx, checks.as_mut(), &self.build.disk);
        let worker = checks.word();
        let word = builder.take_saved_word();
        let refused = builder.take_refused();
        let wish = builder.take_wish();
        if !builder.settled() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some((good, word)) = word {
            let kind = match good {
                true => ToastKind::Success,
                false => ToastKind::Warning,
            };
            self.note(ctx, kind, word);
        }
        if let Some(word) = worker {
            self.note(ctx, ToastKind::Warning, word);
        }
        for why in refused {
            self.note(ctx, ToastKind::Error, why);
        }
        match wish {
            Some(Wish::Save) => self.save_study_as(),
            Some(Wish::Open {
                demo,
                inputs,
                named,
            }) => self.open_demo(demo, *inputs, *named),
            None => {}
        }
    }

    /// Shows the study that was read, or why it was not. What was edited while it was read is asked
    /// about first.
    fn take_opened(&mut self, ctx: &egui::Context) {
        for (number, opened) in self.build.opened.take() {
            // (another was asked for since)
            if self.build.openings != number {
                continue;
            }
            let Some(from) = self.build.opening.take() else {
                continue;
            };
            let present = self.builder.as_ref();
            let present = present.map(|b| (b.document(), b.doc.revision()));
            let discarded = self.build.discarded.take();
            match opened {
                Ok(got) => {
                    let next = match (got, from) {
                        (Got::Several(several), _) => {
                            self.build.several = Some(several);
                            // (what was given up for the archive is given up for its study)
                            self.build.discarded = discarded;
                            continue;
                        }
                        (Got::Study(doc, place), from) => Next::Show(from, doc, place),
                        (Got::Demo(read), Where::Demo(asked)) => Next::ShowDemo(asked, read),
                        // (a demo is read of a demo alone)
                        (Got::Demo(_), _) => continue,
                    };
                    if discarded.is_some() && discarded == present {
                        self.go(next);
                    } else {
                        self.leave(next);
                    }
                }
                Err(why) => {
                    self.build.asked = from.link();
                    if let Where::Demo(asked) = from {
                        self.build.asked_demo = Some(asked);
                        self.study_failed(ctx, "The demo could not be opened", why);
                        continue;
                    }
                    self.open_study_failed(ctx, why);
                }
            }
        }
        for why in self.build.opened.panics() {
            self.build.opening = None;
            let why = format!("Studio failed while it read the study: {why}.");
            self.open_study_failed(ctx, why);
        }
    }

    fn open_study_failed(&mut self, ctx: &egui::Context, why: String) {
        self.study_failed(ctx, "The study could not be opened", why);
    }

    /// Says `what` went wrong with a study that was to open, and why: the start says it beside the
    /// way to another one, a window with something in it in a message.
    pub(super) fn study_failed(&mut self, ctx: &egui::Context, what: &'static str, why: String) {
        if self.studio.is_some() || self.server.is_some() || self.building() {
            self.note(ctx, ToastKind::Error, format!("{what}. {why}"));
        }
        self.build.failed = Some((what, why));
    }

    /// Whether a question about studies and their runs waits for its answer.
    fn asks_of_build(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.taking_in.asks() || self.model_editor.asks() {
            return true;
        }
        self.build.asks() || self.running.asks() || self.awaits_writes() || self.service_stops()
    }

    /// Keeps the window open over what is being written, and over what is not saved and a run, and
    /// asks about these; and until the service of the model editor is stopped. It is asked for in
    /// every pass, also in those of a window that is not drawn: such a one is shown for it.
    pub(super) fn hold_close(&mut self, ctx: &egui::Context) {
        let closes = ctx.input(|i| i.viewport().close_requested());
        if !closes || self.build.given_up {
            return;
        }
        self.drop_wish();
        // (what is being written is written first; the window waits for that, for a run that is
        // being stopped and for the service, however often it is asked)
        let waits = self.writes_hold() || self.closes_soon() || self.service_stops();
        let loses = self.builder.as_ref().is_some_and(Builder::loses_work);
        if !waits && loses {
            self.sort_points_left();
            self.build.leaving = Some(Next::Close);
        } else if !waits && !self.run_holds() && !self.service_holds() {
            return;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        if ctx.input(|i| i.viewport().minimized) == Some(true) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        ctx.request_repaint();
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
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let keys = [
            (shift, Key::Z, Ask::Redo),
            (Modifiers::COMMAND, Key::Z, Ask::Undo),
            (Modifiers::COMMAND, Key::S, Ask::Save),
            (Modifiers::COMMAND, Key::B, Ask::Outline),
            (Modifiers::COMMAND, Key::I, Ask::Form),
            (Modifiers::COMMAND, Key::J, Ask::Messages),
        ];
        let mut asks = Vec::new();
        for (modifiers, key, ask) in keys {
            while voxstrata_ui::keys::take(ctx, modifiers, key) {
                asks.push(ask);
            }
        }
        asks
    }

    /// Does what is asked of Build mode.
    pub(super) fn do_build(&mut self, ask: Ask) {
        let narrow = self.base.ctx.content_rect().width() < NARROW;
        let page = self.in_page();
        match (ask, &mut self.builder) {
            (Ask::Open, _) if page => self.ask_folder(FolderFor::Shelf),
            (Ask::Open, _) => self.pick_study(),
            (Ask::TakeIn, _) if page => self.pick_archive(),
            (Ask::New, _) => self.leave(Next::New),
            (Ask::Demo(demo), _) => self.open_demo(demo, <_>::default(), <_>::default()),
            (Ask::Save, _) => self.save_study(),
            (Ask::SaveAs, _) => self.save_study_as(),
            (Ask::View, _) => {
                self.sort_points_left();
                self.build.shown = false;
            }
            (Ask::Build, _) => self.build.shown = true,
            #[cfg(not(target_arch = "wasm32"))]
            (Ask::TakeIn, _) => self.pick_study_archive(),
            #[cfg(not(target_arch = "wasm32"))]
            (Ask::ModelEditor, _) => self.open_model_editor(),
            #[cfg(not(target_arch = "wasm32"))]
            (Ask::Settings, _) => self.settings.ask(),
            #[cfg(not(target_arch = "wasm32"))]
            (Ask::TakeStudy, _) => self.take_study(),
            #[cfg(not(target_arch = "wasm32"))]
            (Ask::EditModel, _) => self.edit_model(),
            #[cfg(not(target_arch = "wasm32"))]
            (Ask::OpenSimulated, _) => self.open_simulated(),
            (Ask::Run, _) => self.ask_run(),
            (Ask::Stop, _) => self.stop_run(),
            #[cfg(not(target_arch = "wasm32"))]
            (Ask::Mesh, _) => self.build_mesh(),
            #[cfg(not(target_arch = "wasm32"))]
            (Ask::StopMesh, _) => self.stop_mesh(),
            #[cfg(target_arch = "wasm32")]
            (
                Ask::TakeIn
                | Ask::ModelEditor
                | Ask::Settings
                | Ask::TakeStudy
                | Ask::EditModel
                | Ask::OpenSimulated
                | Ask::Mesh
                | Ask::StopMesh,
                _,
            ) => {}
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
        self.build.saving()
    }

    /// Whether the window is one of a page, and then whether that can ask for a folder.
    pub(super) fn page_folders(&self) -> Option<bool> {
        self.in_page().then_some(self.pick_folder.is_some())
    }

    /// The window of a study with no store open.
    pub(super) fn build_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.bare_palette(&ctx);
        let (saving, run) = (self.saving(), self.running.state());
        let goes = self.running.goes();
        let editor = self.has_model_editor();
        #[cfg(not(target_arch = "wasm32"))]
        let way_back = self.model_editor.way_back();
        #[cfg(target_arch = "wasm32")]
        let way_back: Option<bool> = None;
        let Some(builder) = &mut self.builder else {
            return;
        };
        let mut asks = title_bar(ui, builder, saving, &run, goes, editor);
        let opening = self.opening.as_ref().map(|opening| &opening.address);
        let mut asked = None;
        let running = &mut self.running;
        let (idle, height, scrolls) = (running.idle(), running.height(), running.scrolls());
        let mut show = |ui: &mut Ui, builder: &mut Builder| asked = running.panel(ui, builder);
        let mut back = false;
        let under = Under {
            idle,
            height,
            scrolls,
            show: &mut show,
            way_back: way_back.map(|on| (on, &mut back)),
        };
        let views = panels(ui, builder, under);
        asks.extend(asked);
        asks.extend(back.then_some(Ask::EditModel));
        if views {
            let opening = opening.map(String::as_str);
            let (scene, base) = (&mut self.build.scene, &self.base);
            let editor = self.editor_pane.as_deref_mut();
            let (asked, by_editor) = editor_pane::central(ui, editor, Margin::same(6), |ui| {
                scene.show(ui, base, builder, opening)
            });
            asks.extend(asked.flatten());
            asks.extend(by_editor);
        }
        self.toasts.show(&ctx);
        for ask in asks {
            self.do_build(ask);
        }
    }

    // --- questions ------------------------------------------------------------------------------

    /// Asks what is to be asked, over whatever the window shows.
    pub(super) fn build_dialogs(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.writes_dialog(ctx) {
            return;
        }
        self.ask_replace(ctx);
        self.ask_leave(ctx);
        self.ask_warned(ctx);
        self.ask_which(ctx);
        if !self.build.asks() {
            self.server_token_dialog(ctx);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            // (one question at a time: what is not saved first)
            if !self.build.asks() {
                self.run_dialogs(ctx);
            }
            self.take_in_dialogs(ctx);
            self.service_dialog(ctx);
            self.other_service_dialog(ctx);
        }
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
            Next::Open(from) | Next::Show(from, ..) if from.is(&builder.place) => {
                let from = match from {
                    Where::File(_) => "its file",
                    _ => "its address",
                };
                format!("The study is read again from {from}.")
            }
            Next::Open(from) | Next::Show(from, ..) => {
                format!("{} is opened in its place.", from.name())
            }
            Next::ShowDemo(asked, _) => {
                format!("{} is opened in its place.", asked.demo.title())
            }
            Next::Restore(draft) => format!("The draft of {} is opened in its place.", draft.name),
            #[cfg(not(target_arch = "wasm32"))]
            Next::TakeIn(offered) => {
                let id = offered.entry.name();
                format!("The study {id} of the model editor is taken in and opened in its place.")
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
            Some(_) => {
                self.build.leaving = None;
                self.stay_open();
            }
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
                self.drop_wish();
            }
        }
    }
}

/// A question over the window. The last button is the one that changes nothing; Escape is it.
pub(super) struct Question {
    pub(super) id: &'static str,
    pub(super) title: String,
    pub(super) body: Vec<String>,
    /// The first is the primary one.
    pub(super) buttons: &'static [&'static str],
    /// The button that has the focus at first.
    pub(super) focus: usize,
}

impl Question {
    /// Draws it; the number of the button pressed.
    pub(super) fn ask(self, ctx: &egui::Context) -> Option<usize> {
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
                // (the primary one stands last, at the right)
                from_the_left(ui, self.id, |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (i, label) in self.buttons.iter().enumerate().rev() {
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

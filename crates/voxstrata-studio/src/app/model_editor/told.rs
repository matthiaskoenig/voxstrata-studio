//! What the model editor gives to the window: a result to look at, a study to go on with, and the
//! end of a simulation. It comes from the threads of the host and waits here for the next pass, the
//! newest of each kind. The study and the simulation then have a place in the status bar.

use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui::{Color32, Context, FontId, Response, RichText, Role, Sense, Ui, WidgetInfo, vec2};
use voxstrata_compute::compose::rpc::{Asked, Told};
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::form::unseen;
use voxstrata_ui::widgets::{Command, ToastKind};

use super::{ModelEditorPart, Status, TITLE};
use crate::app::StudioApp;
use crate::app::build::Next;
use crate::app::link::{PageLink, escaped};
use crate::builder::Tab;
use crate::builder::take_in::OriginService;
use crate::dataset::{Dataset, OpenError};

/// The most characters shown of a name that the editor or a file gave.
const SHOWN: usize = 200;

/// The room between two things in the status bar, points.
const GAP: f32 = 16.0;

/// The fewest characters that are left of words that are cut short.
const AT_LEAST: usize = 8;

/// The room at each side of the name in a button, points.
const PADDING: f32 = 6.0;

/// The room between the words of one and its buttons, points.
const NEAR: f32 = 10.0;

/// A study of the model editor, as it gave it last.
#[derive(Clone, Debug)]
pub(in crate::app) struct Entry {
    /// The id of its composition.
    pub(in crate::app) id: String,
    /// The name of its geometry.
    pub(in crate::app) geometry: String,
    /// The path of the composition below the service's root; none where it has none yet.
    pub(in crate::app) composition: Option<String>,
    /// Its files, a ZIP.
    pub(in crate::app) archive: Arc<[u8]>,
}

impl Entry {
    /// Its id as the window shows it.
    pub(in crate::app) fn name(&self) -> String {
        shown(&self.id)
    }
}

/// A study of the model editor, and the service that it came from.
#[derive(Clone, Debug)]
pub(in crate::app) struct Offered {
    pub(in crate::app) entry: Entry,
    pub(in crate::app) service: OriginService,
}

/// A simulation of the model editor that ended.
#[derive(Clone, Debug)]
pub(super) struct Simulated {
    /// The id of the run.
    id: String,
    /// The store of its result, as the service names it.
    store: PathBuf,
}

/// A result to be opened, and where.
struct Wanted {
    store: PathBuf,
    field: String,
    time: f64,
    z_um: f64,
}

/// What came since the last pass.
#[derive(Default)]
pub(super) struct Came {
    result: Option<Wanted>,
    study: Option<Offered>,
    simulated: Option<Simulated>,
}

/// What the editor asked for and the window did not take yet: the newest of each kind, so that it
/// does not grow while the window is not drawn.
#[derive(Clone, Default)]
pub(super) struct Inbox(Arc<Mutex<Came>>);

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, Came> {
        // (whoever panicked with it changed one of the three, or did not)
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What puts in here what comes by the service `from`, and wakes the window. A core whose
    /// service was started again since may still call it: what it tells is of its own service.
    pub(super) fn told(&self, ctx: &Context, from: Option<OriginService>) -> Told {
        let (inbox, ctx) = (self.clone(), ctx.clone());
        Arc::new(move |asked| {
            inbox.put(asked, from.as_ref());
            ctx.request_repaint();
        })
    }

    fn put(&self, asked: Asked, from: Option<&OriginService>) {
        let mut came = self.lock();
        match asked {
            Asked::OpenResult {
                store,
                field,
                time,
                z_um,
            } => {
                came.result = Some(Wanted {
                    store,
                    field,
                    time,
                    z_um,
                });
            }
            Asked::Study {
                id,
                geometry,
                composition,
                archive,
            } => {
                let entry = Entry {
                    id,
                    geometry,
                    composition,
                    archive,
                };
                let of = |service: &OriginService| Offered {
                    entry,
                    service: service.clone(),
                };
                came.study = from.map(of).or(came.study.take());
            }
            Asked::Simulated { id, store } => came.simulated = Some(Simulated { id, store }),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        let came = self.lock();
        came.result.is_none() && came.study.is_none() && came.simulated.is_none()
    }

    fn take(&self) -> Came {
        std::mem::take(&mut *self.lock())
    }
}

/// `text` of the editor or of a file as the window shows it: on one line, not without end, and
/// without what is not seen or turns the direction of the words beside it. (Nothing is escaped, as
/// `one_line` does: a path of Windows is full of the sign that begins an escape.)
pub(super) fn shown(text: &str) -> String {
    let mut seen = text.chars().filter_map(|c| match c {
        c if c.is_whitespace() || c.is_control() => Some(' '),
        c => (!unseen(c)).then_some(c),
    });
    let mut out: String = seen.by_ref().take(SHOWN).collect();
    if seen.next().is_some() {
        out.push('\u{2026}');
    }
    out
}

/// Whether `path` is a whole path of this machine, and no address of another.
fn is_here(path: &Path) -> bool {
    let there = match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        }
        _ => false,
    };
    path.is_absolute() && !there
}

/// What is asked in the status bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app) enum BarAsk {
    /// Show the service.
    Service,
    /// Take the study into the builder.
    TakeStudy,
    /// Do not offer it any more.
    DismissStudy,
    /// Open the result of the simulation.
    OpenSimulated,
    /// Do not offer that any more.
    DismissSimulated,
}

/// One thing of the editor's in the status bar.
struct Item {
    dot: Option<Color32>,
    words: String,
    hover: String,
    /// What a press on the words asks.
    press: Option<BarAsk>,
    /// Its buttons.
    buttons: [Option<Action>; 2],
    /// Whether its words are cut short before it is left out.
    cuts: bool,
}

/// A button of one of them.
#[derive(Clone, Copy)]
struct Action {
    shows: &'static str,
    /// What it is called where it is not seen beside its words.
    name: &'static str,
    /// What it does.
    does: &'static str,
    asks: BarAsk,
    /// Whether it is what the entry is for: the other is weaker.
    is_main: bool,
}

impl Action {
    fn main(name: &'static str, does: &'static str, asks: BarAsk) -> Option<Action> {
        Some(Action {
            shows: name,
            name,
            does,
            asks,
            is_main: true,
        })
    }

    /// (What it does is its name.)
    fn dismiss(name: &'static str, asks: BarAsk) -> Option<Action> {
        Some(Action {
            shows: "Dismiss",
            name,
            does: name,
            asks,
            is_main: false,
        })
    }

    fn width(&self, ui: &Ui) -> f32 {
        let around = if self.is_main { 2.0 * PADDING } else { 0.0 };
        Item::width_of(ui, self.shows) + around
    }

    fn show(&self, ui: &mut Ui) -> Option<BarAsk> {
        let t = theme_in(ui);
        let text = RichText::new(self.shows).monospace().size(t.text.small);
        let button = if self.is_main {
            ui.spacing_mut().button_padding.x = PADDING;
            let button = egui::Button::new(text.color(t.palette.text)).small();
            ui.add(button.wrap_mode(egui::TextWrapMode::Extend))
        } else {
            let text = text.color(t.palette.muted);
            let button = egui::Label::new(text).selectable(false).extend();
            let button = ui.add(button.sense(Sense::click()));
            underline(ui, &button, t.palette.muted);
            button
        };
        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, self.name));
        let pressed = button.on_hover_text(self.does).clicked();
        pressed.then_some(self.asks)
    }
}

impl Item {
    /// The width of `words`, all of which are written as the rest of the status bar is.
    fn width_of(ui: &Ui, words: &str) -> f32 {
        let (words, font) = (words.to_owned(), FontId::monospace(theme_in(ui).text.small));
        let color = ui.visuals().text_color();
        let words = ui.fonts_mut(|f| f.layout_no_wrap(words, font, color));
        words.size().x.ceil()
    }

    /// The width of all but its words, points.
    fn beside(&self, ui: &Ui) -> f32 {
        let buttons = self.buttons.iter().flatten();
        let buttons = buttons.map(|button| button.width(ui) + NEAR);
        buttons.sum::<f32>() + if self.dot.is_some() { 12.0 } else { 0.0 }
    }

    fn width(&self, ui: &Ui) -> f32 {
        Item::width_of(ui, &self.words) + self.beside(ui)
    }

    /// The least room it is shown in.
    fn at_least(&self, ui: &Ui) -> f32 {
        let few: String = self.words.chars().take(AT_LEAST).collect();
        match self.cuts {
            true => Item::width_of(ui, &few) + self.beside(ui),
            false => self.width(ui),
        }
    }

    /// Draws it in the room `width`, its words cut short where they need more; what is asked.
    fn show(&self, ui: &mut Ui, width: f32) -> Option<BarAsk> {
        let t = theme_in(ui);
        let p = t.palette;
        let mut asked = None;
        if let Some(dot) = self.dot {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (r, _) = ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 3.0, dot);
        }
        ui.spacing_mut().item_spacing.x = NEAR;
        let room = (width - self.beside(ui)).max(0.0);
        let words = RichText::new(&self.words).monospace().size(t.text.small);
        let sense = match self.press {
            Some(_) => Sense::click(),
            None => Sense::hover(),
        };
        let label = egui::Label::new(words.color(p.muted))
            .selectable(false)
            .sense(sense);
        let label = ui.scope(|ui| {
            // (the words are measured in whole points: they are not cut for a part of one)
            ui.set_max_width(room + 0.5);
            ui.add(label.truncate())
        });
        let label = label.inner;
        let role = match self.press {
            Some(_) => Role::Button,
            None => Role::Label,
        };
        label.widget_info(|| WidgetInfo::labeled(role, true, &self.words));
        if self.press.is_some() {
            underline(ui, &label, p.muted);
        }
        let label = label.on_hover_text(&self.hover);
        if label.clicked() {
            asked = self.press;
        }
        for button in self.buttons.iter().flatten() {
            asked = button.show(ui).or(asked);
        }
        asked
    }
}

/// Underlines words that are pressed, while the pointer or the keyboard is on them.
fn underline(ui: &Ui, of: &Response, color: Color32) {
    if of.hovered() || of.has_focus() {
        let under = of.rect.bottom() - 1.0;
        let line = egui::Stroke::new(1.0, color);
        ui.painter().hline(of.rect.x_range(), under, line);
    }
}

impl ModelEditorPart {
    /// What there is for the status bar, that first which keeps its place where room is short: a
    /// service that ended, which only its message says else, then what the editor gave, which is in
    /// the palette as well.
    fn items(&self, ui: &Ui) -> Vec<Item> {
        let p = theme_in(ui).palette;
        let mut items = Vec::new();
        if let Some(Offered { entry, .. }) = &self.offered {
            let composition = entry.composition.as_deref().map(shown);
            items.push(Item {
                dot: None,
                words: format!("Study from the model editor: {}", entry.name()),
                hover: format!(
                    "The study {} in the geometry {}, of the composition {}",
                    entry.name(),
                    shown(&entry.geometry),
                    composition.unwrap_or_else(|| "that is not saved".to_owned()),
                ),
                press: None,
                buttons: [
                    Action::main(
                        "Take into the builder",
                        "Choose a folder for the study, and open it there",
                        BarAsk::TakeStudy,
                    ),
                    Action::dismiss("Dismiss the study", BarAsk::DismissStudy),
                ],
                cuts: true,
            });
        }
        if let Some(simulated) = &self.simulated {
            items.push(Item {
                dot: None,
                words: "Simulation ended".to_owned(),
                hover: format!("The run {} of the model editor", shown(&simulated.id)),
                press: None,
                buttons: [
                    Action::main(
                        "Open the result",
                        "Open the result of the simulation in the views",
                        BarAsk::OpenSimulated,
                    ),
                    Action::dismiss("Dismiss the result", BarAsk::DismissSimulated),
                ],
                cuts: false,
            });
        }
        let show = "Show the service of the model editor";
        let (dot, word, hover) = match self.status() {
            Status::Off => return items,
            Status::Starting => (p.warning, "starting", show),
            Status::Running(_) if self.editing.is_asking() => {
                let asks = "Studio asks the service whether it still has the model";
                (p.success, "asking", asks)
            }
            Status::Running(_) => (p.success, "running", show),
            Status::Stopping => (p.warning, "stopping", show),
            Status::Ended(_) => (p.error, "ended", show),
        };
        let first = matches!(self.status(), Status::Ended(_));
        let status = Item {
            dot: Some(dot),
            words: format!("{TITLE}: {word}"),
            hover: hover.to_owned(),
            press: Some(BarAsk::Service),
            buttons: [None; 2],
            cuts: first,
        };
        items.insert(if first { 0 } else { items.len() }, status);
        items
    }

    /// Whether the status bar has something to say of the editor.
    pub(super) fn has_bar(&self) -> bool {
        let quiet = matches!(self.status(), Status::Off);
        !quiet || self.offered.is_some() || self.simulated.is_some()
    }

    /// The room that all of it takes in the status bar, points.
    pub(in crate::app) fn bar_needs(&self, ui: &Ui) -> f32 {
        let items = self.items(ui);
        let widths: f32 = items.iter().map(|item| item.width(ui)).sum();
        widths + GAP * items.len().saturating_sub(1) as f32
    }

    /// Says in the status bar how the service is and what the editor gave, as much as there is room
    /// for; what is pressed there.
    pub(in crate::app) fn bar_ui(&self, ui: &mut Ui) -> Option<BarAsk> {
        let mut room = ui.available_width();
        let mut fitting = Vec::new();
        for (i, item) in self.items(ui).into_iter().enumerate() {
            let width = item.width(ui);
            if i == 0 || item.at_least(ui) <= room {
                let width = width.min(room);
                fitting.push((item, width));
                room -= width + GAP;
            }
        }
        // the service stands before what came of it
        fitting.sort_by_key(|(item, _)| item.press.is_none());
        let mut asked = None;
        ui.horizontal(|ui| {
            for (i, (item, width)) in fitting.iter().enumerate() {
                ui.spacing_mut().item_spacing.x = 0.0;
                if i > 0 {
                    // (each is a group of its own, with its buttons)
                    let line = egui::Stroke::new(1.0, theme_in(ui).palette.line);
                    let (between, _) = ui.allocate_exact_size(vec2(GAP, 12.0), Sense::hover());
                    ui.painter()
                        .vline(between.center().x, between.y_range(), line);
                }
                let of = item.words.split(':').next().unwrap_or_default();
                let shown = ui.push_id(of, |ui| ui.horizontal(|ui| item.show(ui, *width)));
                asked = asked.or(shown.inner.inner);
            }
        });
        asked
    }

    /// The commands of the palette for what the editor gave, and in Build mode (`building`) for the
    /// way back to it.
    pub(in crate::app) fn commands(&self, building: bool) -> Vec<Command> {
        let of = |on: bool, id: &str, title: &str| on.then(|| Command::new(id, "Build", title));
        [
            of(
                self.offered.is_some(),
                "build.take_study",
                "Take the study into the builder",
            ),
            of(
                self.simulated.is_some(),
                "build.open_simulated",
                "Open the result of the simulation",
            ),
            of(
                building && self.editing.is_on(),
                "build.edit_model",
                "Edit the model",
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// The study with this `archive` was taken in: it is not offered any more. (Another one may have
    /// come meanwhile.)
    pub(in crate::app) fn taken_in(&mut self, archive: &Arc<[u8]>) {
        let is_it = |offered: &mut Offered| Arc::ptr_eq(&offered.entry.archive, archive);
        self.offered.take_if(is_it);
    }
}

impl StudioApp {
    /// Takes what the editor gave since the last pass.
    pub(super) fn follow_told(&mut self, ctx: &Context) {
        let Came {
            result,
            study,
            simulated,
        } = self.model_editor.inbox.take();
        if let Some(study) = study {
            self.model_editor.offered = Some(study);
            ctx.request_repaint();
        }
        if let Some(simulated) = simulated {
            self.model_editor.simulated = Some(simulated);
            let said = "The simulation of the model editor ended. Its result is saved.";
            self.note(ctx, ToastKind::Success, said.to_owned());
        }
        if let Some(Wanted {
            store,
            field,
            time,
            z_um,
        }) = result
        {
            // (its dialog would be over the result)
            self.model_editor.shown = false;
            let view = format!("p1.var={}&time={time}&slice=z:{z_um}", escaped(&field));
            self.open_editor_result(ctx, &store, PageLink::read(&view));
            // (the user is in the browser: the window is not brought before that)
            let attention = egui::UserAttentionType::Informational;
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(attention));
        }
    }

    /// Does what was pressed in the status bar.
    pub(in crate::app) fn do_in_bar(&mut self, asked: BarAsk) {
        match asked {
            BarAsk::Service => self.show_model_editor(),
            BarAsk::TakeStudy => self.take_study(),
            BarAsk::DismissStudy => self.model_editor.offered = None,
            BarAsk::OpenSimulated => self.open_simulated(),
            BarAsk::DismissSimulated => self.model_editor.simulated = None,
        }
        self.base.ctx.request_repaint();
    }

    /// Takes in the study the editor gave last, once the one open is saved or given up.
    pub(in crate::app) fn take_study(&mut self) {
        if let Some(offered) = self.model_editor.offered.clone() {
            self.leave(Next::TakeIn(Box::new(offered)));
        }
    }

    /// Opens the result of the simulation that ended last.
    pub(in crate::app) fn open_simulated(&mut self) {
        if let Some(simulated) = self.model_editor.simulated.take() {
            let ctx = self.base.ctx.clone();
            self.open_editor_result(&ctx, &simulated.store, PageLink::read(""));
        }
    }

    // --- results --------------------------------------------------------------------------------

    /// Opens the result at `store`, as the editor's service names it, in `view`. Nobody looked at
    /// that name yet.
    fn open_editor_result(&mut self, ctx: &Context, store: &Path, view: PageLink) {
        let address = store.display().to_string();
        if !is_here(store) {
            let at = shown(&address);
            let why = format!("{at} is no full path of a folder on this machine.");
            return self.editor_result_failed(ctx, &why);
        }
        self.start_open(ctx, address, None);
        if let Some(opening) = &mut self.opening {
            opening.of_editor = Some(Box::new(view));
        }
    }

    /// Shows a result of the editor that was read, in `view`, or says why it was not. A study that is
    /// open stays, saved or not.
    pub(in crate::app) fn show_editor_result(
        &mut self,
        ctx: &Context,
        opened: Result<Dataset, OpenError>,
        view: PageLink,
    ) {
        match opened {
            Ok(dataset) => {
                self.open_dataset(dataset, None, Some(view));
                if let Some(builder) = &mut self.builder {
                    // (a narrow window has the views behind a tab)
                    builder.tab = Tab::Views;
                }
            }
            Err(e) => self.editor_result_failed(ctx, &format!("{e}.")),
        }
    }

    fn editor_result_failed(&mut self, ctx: &Context, why: &str) {
        let what = "The result of the model editor could not be opened.";
        self.note(ctx, ToastKind::Error, format!("{what} {why}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn study(id: &str) -> Asked {
        Asked::Study {
            id: id.to_owned(),
            geometry: "channel".to_owned(),
            composition: None,
            archive: Arc::new([0; 4]),
        }
    }

    #[test]
    fn a_burst_leaves_one_of_each_kind_and_wakes_the_window() {
        let (inbox, ctx) = (Inbox::default(), Context::default());
        let from = OriginService::Started {
            root: None,
            own: None,
        };
        let told = inbox.told(&ctx, Some(from.clone()));
        let archives: Vec<_> = (0..100)
            .map(|i| {
                let asked = study(&i.to_string());
                let Asked::Study { archive, .. } = &asked else {
                    unreachable!()
                };
                let archive = Arc::downgrade(archive);
                told(asked);
                told(Asked::OpenResult {
                    store: "/r".into(),
                    field: "S".into(),
                    time: f64::from(i),
                    z_um: 0.0,
                });
                archive
            })
            .collect();
        assert!(ctx.has_requested_repaint() && !inbox.is_empty());
        // those before the newest are not held anywhere
        let held = archives.iter().filter(|a| a.strong_count() > 0).count();
        assert_eq!(held, 1);
        let came = inbox.take();
        assert_eq!(came.result.unwrap().time, 99.0);
        let offered = came.study.unwrap();
        assert_eq!((offered.entry.name(), offered.service), ("99".into(), from));
        assert!(came.simulated.is_none() && inbox.is_empty());
    }

    #[test]
    fn only_a_whole_path_of_this_machine_is_here() {
        for path in ["", "result.zarr", "../r.zarr", "http://h/r.zarr"] {
            assert!(!is_here(Path::new(path)), "{path}");
        }
        #[cfg(unix)]
        assert!(is_here(Path::new("/data/r.zarr")));
        #[cfg(windows)]
        {
            assert!(is_here(Path::new(r"C:\data\r.zarr")));
            assert!(!is_here(Path::new(r"\\server\share\r.zarr")));
        }
    }

    #[test]
    fn a_name_of_the_editor_is_shown_on_one_line_and_not_without_end() {
        assert_eq!(shown("a\nb\u{7}c"), "a b c");
        // what turns the direction of the words beside it, or is not seen, is left out
        assert_eq!(shown("a\u{202e}b\u{200b}c\u{2066}d\u{feff}"), "abcd");
        assert_eq!(shown(r"C:\data"), r"C:\data");
        assert_eq!(shown(&"x".repeat(5000)).chars().count(), SHOWN + 1);
    }
}

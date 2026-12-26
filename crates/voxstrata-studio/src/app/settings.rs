//! The dialog of the settings. What is typed in it is used at once and written a moment later;
//! what a check finds stands under its field.

use std::path::PathBuf;

use egui::{RichText, Ui, vec2};
use voxstrata_ui::widgets::form::{TextField, line_under};
use voxstrata_ui::widgets::{
    Command, ToastKind, dialog, icon_button, scroll_bar_room, scroll_fades, section,
};
use voxstrata_ui::{icons, text, theme, theme_in, weight};

use super::StudioApp;
use crate::settings::{
    Check, Checking, ComposeSettings, Environment, Grade, Item, Keeper, Known, Settings, Word,
};

/// The title of the dialog, and of its command.
const TITLE: &str = "Settings";

/// The command that opens it.
pub(super) const OPEN: &str = "window.settings";

/// The command of the palette.
pub(super) fn command() -> Command {
    Command::new(OPEN, "Window", TITLE)
}

/// The settings of the window.
#[derive(Default)]
pub(super) struct SettingsPart {
    keeper: Keeper,
    checking: Checking,
    /// Whether the dialog is asked for.
    asked: bool,
    /// What is typed in it, while it is open.
    form: Option<Form>,
}

impl SettingsPart {
    /// Opens the dialog.
    pub(super) fn ask(&mut self) {
        self.asked = true;
    }

    /// Whether the dialog is open.
    pub(super) fn shown(&self) -> bool {
        self.form.is_some()
    }

    /// Writes what was changed, at once.
    pub(super) fn save(&mut self) {
        self.keeper.write(None);
    }

    /// Writes what was changed as the window closes, and waits for that.
    pub(super) fn finish(&mut self) {
        self.keeper.finish();
    }

    /// Neither reads nor writes the settings.
    pub(super) fn detach(&mut self) {
        self.keeper.detach();
    }

    /// Whether the settings are read, or there are none to read.
    pub(super) fn is_read(&self) -> bool {
        self.keeper.is_read()
    }

    /// The simulator that is set.
    pub(super) fn simulator(&self) -> Option<PathBuf> {
        self.keeper.settings().simulator.clone()
    }

    /// How the model editor's service is started, or where it runs.
    pub(super) fn compose(&self) -> &ComposeSettings {
        &self.keeper.settings().compose
    }

    /// The folder of runs.
    pub(super) fn runs(&self) -> Option<&PathBuf> {
        self.keeper.settings().runs.as_ref()
    }

    /// Where programs are looked for.
    pub(super) fn environment(&self) -> Environment {
        self.checking.env.clone()
    }

    pub(super) fn settled(&self) -> bool {
        self.keeper.settled() && self.checking.settled()
    }
}

/// The texts of the dialog, each of its [`Item`].
struct Form {
    texts: [String; Item::ALL.len()],
    /// Whether it was drawn: the keyboard is given to its first field once.
    drawn: bool,
}

/// The name of `item`, and what its field shows while it is empty: what is taken then.
pub(super) fn named(item: Item) -> (&'static str, &'static str) {
    match item {
        Item::Simulator => ("Simulator", "From VOXSTRATA_BIN or PATH"),
        Item::Runs => ("Folder of runs", "Each run gets a folder of its own in it"),
        Item::Command => ("Command", "python\n-m\nvoxstrata_models.compose\nserve"),
        Item::Dir => ("Working folder", "The one Studio was started in"),
        Item::Root => ("Compositions", "Those that come with the editor"),
        Item::Results => ("Results", "build/runs in the working folder"),
        Item::Vessels => ("Vessels", "The folder Rectangle_quad_10, for tree studies"),
        Item::Address => ("Service address", "Of a service that runs already"),
    }
}

impl StudioApp {
    /// The window, which keeps its settings in `folder`. Without one it keeps none.
    pub fn with_settings(mut self, folder: PathBuf) -> StudioApp {
        self.settings.keeper = Keeper::of(folder);
        if self.screenshot.is_some() || self.bench.is_some() {
            self.settings.detach();
        }
        self
    }

    /// The window, which looks for programs in the environment `env` in place of its own.
    pub fn with_environment(mut self, env: Environment) -> StudioApp {
        self.settings.checking.env = env;
        self
    }

    /// The window, which checks its settings with `check`.
    pub fn with_setting_check(mut self, check: Check) -> StudioApp {
        self.settings.checking.check = check;
        self
    }

    /// What the user set.
    pub fn settings(&self) -> &Settings {
        self.settings.keeper.settings()
    }

    /// Uses `settings` from now on, and keeps them.
    pub fn set_settings(&mut self, settings: Settings) {
        let ctx = &self.base.ctx;
        self.settings.keeper.set(settings, ctx.input(|i| i.time));
        ctx.request_repaint();
    }

    /// Takes what was read, written and checked, before the window is drawn.
    pub(super) fn follow_settings(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.settings.keeper.follow(ctx, now);
        self.settings.checking.follow(ctx, now);
        for word in self.settings.keeper.words() {
            match word {
                Word::Error(text) => self.note(ctx, ToastKind::Error, text),
                Word::Note(text) => self.note(ctx, ToastKind::Info, text),
            }
        }
    }

    /// Draws the dialog of the settings while it is open.
    pub(super) fn settings_dialog(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let building = self.running.meshes();
        let part = &mut self.settings;
        // (there is nothing to show before the file is read, which takes a moment)
        if part.asked && part.keeper.is_read() {
            part.asked = false;
            let texts = Item::ALL.map(|item| item.text(part.keeper.settings()));
            for (item, text) in Item::ALL.into_iter().zip(&texts) {
                part.checking.shown(item, text, now);
            }
            let drawn = false;
            part.form = Some(Form { texts, drawn });
            self.running.meshes_kept().look();
            ctx.request_repaint();
        }
        let Some(form) = &mut part.form else {
            return;
        };
        let kept = self.running.meshes_kept();
        let t = theme(ctx);
        let screen = ctx.content_rect().size();
        let mut closes = false;
        let shown = dialog(ctx, egui::Id::unique("settings")).show(ctx, |ui| {
            let width = 580.0f32.min(screen.x - 64.0);
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.set_min_height(t.sizes.control_large);
                ui.label(text(TITLE, weight::SEMIBOLD).size(t.text.title));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    closes = icon_button(ui, icons::X, "Close", Some("Esc")).clicked();
                });
            });
            ui.add_space(4.0);
            about_file(ui, &part.keeper);
            // (its bar stands beside what scrolls, in the margin of the dialog)
            let bar = scroll_bar_room(ui);
            let mut typed = Vec::new();
            // (a dialog is given the half of the window it is first put in)
            let height = (screen.y - 160.0).max(120.0);
            let scrolled = egui::ScrollArea::vertical()
                .max_height(height)
                .min_scrolled_height(height)
                .show(ui, |ui| {
                    ui.set_width(width - bar);
                    for item in Item::ALL {
                        match item {
                            Item::Simulator => heading(ui, "Runs on this machine"),
                            Item::Command => heading(ui, "Model editor"),
                            _ => {}
                        }
                        let known = part.checking.known(item, now);
                        let text = &mut form.texts[item as usize];
                        typed.push((item, row(ui, item, text, known, !form.drawn)));
                        if item == Item::Runs && kept.is_shown() {
                            indented(ui, |ui| kept.show(ui, building));
                        }
                    }
                });
            scroll_fades(ui, &scrolled, ctx.global_style().visuals.window_fill);
            typed
        });
        form.drawn = true;
        let leaves = shown.should_close();
        let mut settings = part.keeper.settings().clone();
        for (item, typed) in shown.inner {
            if typed.changed {
                let text = &form.texts[item as usize];
                item.set(&mut settings, text);
                part.checking.typed(item, text, now);
            }
            if typed.entered {
                part.checking.entered(item, now);
            } else if typed.left {
                part.checking.left(item, now);
            }
            if typed.changed || typed.entered || typed.left {
                ctx.request_repaint();
            }
        }
        part.keeper.set(settings, now);
        if closes || leaves {
            part.form = None;
            part.checking.rest();
            part.keeper.write(Some(ctx));
            ctx.request_repaint();
        }
    }
}

/// Says over the fields what is wrong with the file, or that there is none.
fn about_file(ui: &mut Ui, keeper: &Keeper) {
    let p = theme_in(ui).palette;
    let warning = (icons::WARNING, p.warning);
    if let Some(why) = keeper.failed() {
        let why = format!("The settings are not saved, and last until this window closes: {why}.");
        line_under(ui, (icons::WARNING_CIRCLE, p.error), &why, p.error);
    } else if let Some(why) = keeper.unreadable() {
        let why = format!(
            "Studio uses the defaults, because the settings could not be read: {why}. Their file \
             stays as it is until you change something here, and is then kept beside the new one."
        );
        line_under(ui, warning, &why, p.warning);
    } else if keeper.file().is_none() {
        let why = "This window does not keep its settings: they last until it closes.";
        line_under(ui, warning, why, p.warning);
    }
}

fn heading(ui: &mut Ui, label: &str) {
    ui.add_space(4.0);
    section(ui, label);
    ui.add_space(4.0);
}

/// The width of the names, points.
const NAMES: f32 = 116.0;

/// Draws `content` under the fields.
fn indented(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
        ui.add_space(NAMES);
        ui.vertical(content);
    });
    ui.add_space(4.0);
}

/// What was done in a field.
#[derive(Clone, Copy, Default)]
struct Typed {
    changed: bool,
    /// Enter was pressed, which leaves the keyboard there.
    entered: bool,
    /// The keyboard went elsewhere.
    left: bool,
}

/// Draws `item`: its name, the field of its `text` and under it what is `known` of it. The field
/// gets the keyboard where it is the first of a dialog just `opened`. What was done in it.
fn row(ui: &mut Ui, item: Item, text: &mut String, known: Known, opened: bool) -> Typed {
    let t = theme_in(ui);
    let p = t.palette;
    let (name, hint) = named(item);
    let wrong = |f: &crate::settings::Finding| f.grade == Grade::Error;
    let wrong = matches!(known, Known::Found(found) if found.iter().any(wrong));
    let lines = if item == Item::Command { 4 } else { 1 };
    let mut typed = Typed::default();
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
        let size = vec2(NAMES, t.sizes.control);
        ui.allocate_ui_with_layout(
            size,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_size(size);
                ui.add(egui::Label::new(RichText::new(name).color(p.muted)).selectable(false));
            },
        );
        ui.vertical(|ui| {
            let id = egui::Id::unique(("settings", item));
            let field = TextField {
                id,
                name,
                hint,
                wrong,
                lines,
            };
            let response = field.show(ui, text);
            typed = Typed {
                changed: response.changed(),
                entered: response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)),
                left: response.lost_focus(),
            };
            if opened && item == Item::ALL[0] {
                response.request_focus();
            } else if response.gained_focus() {
                // (the keyboard may go to one out of sight)
                response.scroll_to_me(None);
            }
            let found = match known {
                Known::Found(found) => found,
                Known::Checking => {
                    let icon = (icons::CIRCLE_NOTCH, p.muted);
                    line_under(ui, icon, "Checking\u{2026}", p.muted);
                    &[]
                }
            };
            for finding in found {
                let (icon, color) = match finding.grade {
                    Grade::Good => ((icons::CHECK_CIRCLE, p.success), p.muted),
                    Grade::Note => ((icons::INFO, p.muted), p.muted),
                    Grade::Warning => ((icons::WARNING, p.warning), p.warning),
                    Grade::Error => ((icons::WARNING_CIRCLE, p.error), p.error),
                };
                line_under(ui, icon, &finding.text, color);
            }
        });
    });
    ui.add_space(4.0);
    typed
}

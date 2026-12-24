//! The studies opened last, which the start window offers to go on with. They are kept with the
//! settings; whether one is still there is looked up away from the window's thread.

use std::path::{Path, PathBuf};

use egui::{Label, RichText, Ui};
use voxstrata_ui::widgets::icon_button;
use voxstrata_ui::{icons, text, theme, weight};

use super::StudioApp;
use crate::builder::study_name;
use crate::reads::{InOrder, Reads};
use crate::settings::MOST_RECENT;

/// A study that was opened.
struct Opened {
    /// Its path on the disk: without a link in it, and without `..`.
    path: PathBuf,
    /// The same of those in the list that were there by another path: that one, and this.
    others: Vec<(PathBuf, PathBuf)>,
}

/// The path of the file on the disk that `path` leads to; none where it leads to none.
fn on_disk(path: &Path) -> Option<PathBuf> {
    // (on Windows as it is written there, not as `\\?\C:\...`)
    dunce::canonicalize(path).ok()
}

/// What is under way for the list.
#[derive(Default)]
pub(super) struct RecentPart {
    opened: InOrder<Opened>,
    /// The list that was looked at last, and which of it is there.
    known: Vec<(PathBuf, bool)>,
    looking: Reads<Vec<(PathBuf, bool)>>,
    /// The list that is being looked at.
    asked: Vec<PathBuf>,
}

impl RecentPart {
    pub(super) fn settled(&self) -> bool {
        self.opened.in_flight() == 0 && self.looking.in_flight() == 0
    }
}

/// What the list asks.
enum Asked {
    Open(PathBuf),
    Remove(PathBuf),
}

impl StudioApp {
    /// Notes that the study at `path` was opened, or saved there.
    pub(super) fn remember(&mut self, path: &Path) {
        let ctx = self.base.ctx.clone();
        let list = self.settings().recent.clone();
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        self.recent.opened.spawn(async move {
            // (one that is gone stays as it is written)
            let others = list.into_iter().filter_map(|known| {
                let there = on_disk(&known)?;
                (there != known).then_some((known, there))
            });
            let opened = Opened {
                others: others.collect(),
                path: on_disk(&path).unwrap_or(path),
            };
            ctx.request_repaint();
            opened
        });
    }

    /// Takes what was looked up, before the window is drawn.
    pub(super) fn follow_recent(&mut self, ctx: &egui::Context) {
        // (one that is opened before the file is read is added to what the file has)
        if self.settings.is_read() {
            for Opened { path, others } in self.recent.opened.take() {
                let mut settings = self.settings().clone();
                let mut list = vec![path];
                for known in std::mem::take(&mut settings.recent) {
                    let there = others.iter().find(|(written, _)| *written == known);
                    let known = there.map_or(known, |(_, there)| there.clone());
                    if !list.contains(&known) {
                        list.push(known);
                    }
                }
                settings.recent = list;
                settings.recent.truncate(MOST_RECENT);
                self.set_settings(settings);
            }
        }
        for known in self.recent.looking.take() {
            self.recent.known = known;
        }
        if !self.recent.settled() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    /// Draws the list where there is one.
    pub(super) fn recent_studies(&mut self, ui: &mut Ui) {
        let list = self.settings().recent.clone();
        if list.is_empty() || self.builder.is_some() {
            // (it is looked at again as it is shown again)
            self.recent.asked.clear();
            return;
        }
        if self.recent.asked != list && self.recent.looking.in_flight() == 0 {
            self.recent.asked.clone_from(&list);
            let ctx = ui.ctx().clone();
            let of = list.clone();
            self.recent.looking.spawn(async move {
                let known = of.into_iter().map(|path| {
                    let there = path.is_file();
                    (path, there)
                });
                let known = known.collect();
                ctx.request_repaint();
                known
            });
        }
        let there = |path: &PathBuf| {
            let known = self.recent.known.iter().find(|(of, _)| of == path);
            known.map(|(_, there)| *there)
        };
        let rows: Vec<(PathBuf, Option<bool>)> =
            list.into_iter().map(|p| (p.clone(), there(&p))).collect();
        let newest = rows.iter().position(|(_, there)| *there == Some(true));
        let t = theme(ui.ctx());
        let p = t.palette;
        let mut asked = None;
        ui.add_space(24.0);
        ui.label(text("Recent studies", weight::SEMIBOLD).size(t.text.body));
        ui.add_space(6.0);
        let enabled = self.study_opening().is_none();
        ui.add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            for (i, (path, there)) in rows.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let name = study_name(path);
                    if *there == Some(false) {
                        ui.set_min_height(t.sizes.control);
                        ui.label(RichText::new(&name).color(p.muted).strikethrough());
                        ui.label(RichText::new("gone").color(p.warning));
                        let remove = format!("Remove {name} from the list");
                        if icon_button(ui, icons::X, &remove, None).clicked() {
                            asked = Some(Asked::Remove(path.clone()));
                        }
                    } else {
                        let label = match newest == Some(i) {
                            true => format!("Continue with {name}"),
                            false => name,
                        };
                        // (a button takes the room of its words)
                        let button = egui::Button::new(label.as_str()).truncate();
                        let open = ui.add_enabled_ui(there.is_some(), |ui| {
                            ui.set_max_width(260.0);
                            ui.add(button)
                        });
                        if open.inner.clicked() {
                            asked = Some(Asked::Open(path.clone()));
                        }
                    }
                    let folder = path.parent().unwrap_or(path).display().to_string();
                    ui.add(Label::new(RichText::new(folder).color(p.muted)).truncate());
                });
            }
        });
        match asked {
            None => {}
            Some(Asked::Open(path)) => {
                // (whether it is still there is looked at again where it does not open)
                self.recent.asked.clear();
                self.open_study(path);
            }
            Some(Asked::Remove(path)) => {
                let mut settings = self.settings().clone();
                settings.recent.retain(|p| *p != path);
                self.set_settings(settings);
            }
        }
    }
}

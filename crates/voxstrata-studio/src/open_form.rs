//! The form to open something: the address of a store or of a server typed, or a folder chosen;
//! and why the last one did not open, which stays beside the field until another is asked for.

use egui::{RichText, Ui, vec2};
use voxstrata_ui::widgets::primary_button;
use voxstrata_ui::{icons, text, theme_in, weight};

/// The hint of the field to open another address.
pub const ADDRESS_HINT: &str = "http://host:port/ or the URL of a store";

/// The heading over the reason a store did not open.
pub const FAILED: &str = "The store could not be opened";

/// What the form was told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenAction {
    /// Open the address typed.
    Address(String),
    /// Choose a folder to open.
    Folder,
}

/// The form, kept between frames.
#[derive(Debug, Default)]
pub struct OpenForm {
    /// The address typed.
    address: String,
    /// Why the last one did not open (none: nothing failed).
    reason: Option<String>,
    /// Where the field was drawn last (none: not drawn).
    rect: Option<egui::Rect>,
    /// Where Open folder was drawn last (none: not drawn).
    folder: Option<egui::Rect>,
}

/// `why` as a sentence of its own: it starts with a capital and ends with a full stop.
pub fn sentence(why: &str) -> String {
    let why = why.trim();
    let mut letters = why.chars();
    let first = letters
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    // (an address or a path keeps its own spelling)
    let address = why
        .split_whitespace()
        .next()
        .is_some_and(|w| w.contains('/'));
    let mut out = if address {
        why.to_owned()
    } else {
        first + letters.as_str()
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

impl OpenForm {
    /// Say `why` what was asked for did not open; the address `address` which was, to mend it.
    pub fn failed(&mut self, address: Option<&str>, why: &str) {
        self.reason = Some(sentence(why));
        if let Some(address) = address {
            self.address = address.to_owned();
        }
    }

    /// Another was asked for: the last reason goes.
    pub fn clear(&mut self) {
        self.reason = None;
    }

    /// Why the last one did not open.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// Where the field was drawn last, in points (none: not drawn), for a page's tests.
    pub fn rect(&self) -> Option<egui::Rect> {
        self.rect
    }

    /// Where Open folder was drawn last, in points (none: not drawn), for a page's tests.
    pub fn folder_rect(&self) -> Option<egui::Rect> {
        self.folder
    }

    /// The form is not drawn in this frame.
    pub fn hidden(&mut self) {
        self.rect = None;
        self.folder = None;
    }

    /// The reason, the field and its buttons (`folders`: a folder can be chosen; `enabled`:
    /// nothing is being opened); what was asked for.
    pub fn show(&mut self, ui: &mut Ui, folders: bool, enabled: bool) -> Option<OpenAction> {
        let t = theme_in(ui);
        let p = t.palette;
        let width = ui.available_width().min(560.0);
        if let Some(why) = &self.reason {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(icons::WARNING).color(p.error).size(16.0));
                ui.label(text(FAILED, weight::SEMIBOLD).color(p.error));
            });
            ui.scope(|ui| {
                ui.set_max_width(width);
                ui.add(egui::Label::new(why).wrap());
            });
            ui.add_space(10.0);
        }
        let mut action = None;
        self.folder = None;
        ui.add_enabled_ui(enabled, |ui| {
            let (tall, gap) = (t.sizes.control_large, 8.0);
            let button = 64.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                let r = ui.add(
                    egui::TextEdit::singleline(&mut self.address)
                        .hint_text(ADDRESS_HINT)
                        .align(egui::Align2::LEFT_CENTER)
                        .min_size(vec2(0.0, tall))
                        .desired_width((width - button - gap - 8.0).max(120.0)),
                );
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, enabled, "Address")
                });
                self.rect = Some(r.rect);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let open = primary_button(ui, "Open");
                if (open.clicked() || enter) && !self.address.trim().is_empty() {
                    action = Some(OpenAction::Address(self.address.trim().to_owned()));
                }
            });
            if folders {
                ui.add_space(8.0);
                let folder = egui::Button::new(format!("{}  Open folder", icons::FOLDER_OPEN))
                    .min_size(vec2(0.0, tall));
                let folder = ui.add(folder);
                folder.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Open folder")
                });
                self.folder = Some(folder.rect);
                if folder.clicked() {
                    action = Some(OpenAction::Folder);
                }
            }
        });
        action
    }
}

#[cfg(test)]
mod tests {
    use super::sentence;

    #[test]
    fn a_reason_is_a_sentence() {
        assert_eq!(sentence("there is no store"), "There is no store.");
        assert_eq!(sentence("Said already."), "Said already.");
        assert_eq!(sentence("http://h/a: no"), "http://h/a: no.");
    }
}

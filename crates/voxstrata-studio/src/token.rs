//! The token of a server asking for one: asked once, naming the server, and kept for the tab
//! only (in memory, never on disk). The prompt stays as it is while the server is asked, and
//! where it refused the token: the same field in the same place, what was typed in it.

use egui::RichText;
use voxstrata_ui::widgets::{icon_button, primary_button};
use voxstrata_ui::{icons, text, theme, weight};

/// The title of the prompt.
pub const TITLE: &str = "Token";

/// What the prompt says when the token given was refused.
pub const REFUSED: &str = "The server did not take this token.";

/// The prompt for the token of a server.
#[derive(Default)]
pub struct TokenPrompt {
    /// Whether it shows.
    pub open: bool,
    /// The token typed.
    input: String,
    /// Whether a token was given and refused.
    refused: bool,
    /// Whether the server is asked with the token typed.
    asking: bool,
    /// Whether the field takes the keyboard in the next frame.
    focus: bool,
}

/// What the prompt was told.
pub enum TokenAction {
    /// Nothing yet.
    None,
    /// Connect with this token.
    Connect(String),
    /// Closed without one.
    Cancel,
}

impl TokenPrompt {
    /// Ask for the token: for the first time, or again (`refused`: the last one was refused).
    pub fn ask(&mut self, refused: bool) {
        if !self.open {
            self.input.clear();
        }
        self.open = true;
        self.refused = refused;
        self.asking = false;
        self.focus = true;
    }

    /// The server answered with something other than a refusal of the token: it closes.
    pub fn close(&mut self) {
        *self = TokenPrompt::default();
    }

    /// The prompt for the server at `server`, when open.
    pub fn show(&mut self, ctx: &egui::Context, server: &str) -> TokenAction {
        if !self.open {
            return TokenAction::None;
        }
        let t = theme(ctx);
        let p = t.palette;
        let mut action = TokenAction::None;
        let response = voxstrata_ui::widgets::dialog(ctx, egui::Id::unique("server-token")).show(ctx, |ui| {
            ui.set_width(420.0f32.min(ctx.content_rect().width() - 48.0));
            ui.horizontal(|ui| {
                ui.label(text(TITLE, weight::SEMIBOLD).size(t.text.title));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(ui, icons::X, "Close", Some("Esc")).clicked() {
                        action = TokenAction::Cancel;
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "The server at {server} asks for its token: the one voxstrata serve printed when \
                     it started. It is kept for this window only."
                ))
                .color(p.muted),
            );
            ui.add_space(8.0);
            // (what is typed stays while the server is asked: the field is only read)
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.input)
                    .password(true)
                    .interactive(!self.asking)
                    .hint_text("Token")
                    .desired_width(f32::INFINITY),
            );
            edit.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Token")
            });
            if std::mem::take(&mut self.focus) || (!edit.has_focus() && self.input.is_empty()) {
                edit.request_focus();
            }
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(4.0);
            // (its line is there before it says something: nothing moves as it does)
            let (said, color) = match (self.asking, self.refused) {
                (true, _) => ("Asking the server\u{2026}", p.muted),
                (false, true) => (REFUSED, p.error),
                (false, false) => (" ", p.muted),
            };
            ui.label(RichText::new(said).color(color));
            ui.add_space(6.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let connect = ui
                    .add_enabled_ui(!self.input.trim().is_empty() && !self.asking, |ui| {
                        primary_button(ui, "Connect")
                    })
                    .inner;
                if (connect.clicked() || enter) && !self.asking && !self.input.trim().is_empty() {
                    action = TokenAction::Connect(self.input.trim().to_owned());
                }
            });
        });
        if response.should_close() && matches!(action, TokenAction::None) {
            action = TokenAction::Cancel;
        }
        match action {
            TokenAction::Connect(_) => {
                self.asking = true;
                self.refused = false;
            }
            TokenAction::Cancel => self.close(),
            TokenAction::None => {}
        }
        action
    }
}

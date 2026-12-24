//! A window that closes while files are written: it draws on until they are there, and closes then.
//! (What is not saved, and a run, are asked about: `build.rs` and `running/closing.rs`.)

use std::time::Duration;

use egui::{Context, RichText, vec2};
use voxstrata_ui::widgets::dialog;
use voxstrata_ui::{text, theme, weight};

use super::StudioApp;

/// How soon the window looks again whether they are written. (A thread that panicked wakes nobody.)
const LOOK_AGAIN: Duration = Duration::from_millis(50);

/// How far the window is with closing over files that are being written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Writes {
    /// It does not close, or nothing is written.
    #[default]
    No,
    /// It closes once they are written.
    Awaited,
    /// The user does not wait for them: they get the time there is as Studio ends
    /// ([`crate::ending`]).
    GivenUp,
}

impl StudioApp {
    /// Whether files are being written: a study that is saved, or an archive that is taken in.
    fn writes_go(&self) -> bool {
        self.build.saving() || self.taking_in.writes()
    }

    /// Whether files being written keep the window open that is to close. It closes once they are
    /// there.
    pub(super) fn writes_hold(&mut self) -> bool {
        if self.build.writes == Writes::GivenUp || !self.writes_go() {
            return false;
        }
        self.build.writes = Writes::Awaited;
        true
    }

    /// Whether the window waits for files, to close then.
    pub(super) fn awaits_writes(&self) -> bool {
        self.build.writes == Writes::Awaited
    }

    /// Goes on with closing once the files are written. One that could not be written has said so
    /// by now, and the window stays for that.
    pub(super) fn follow_writes(&mut self, ctx: &Context) {
        if !self.awaits_writes() {
            return;
        }
        if self.writes_go() {
            ctx.request_repaint_after(LOOK_AGAIN);
            return;
        }
        self.build.writes = Writes::No;
        ctx.request_repaint();
        // (what followed the save may have asked something, or be this)
        if !self.build.asks() {
            self.close_now();
        }
    }

    /// Says over the window what it waits for; whether it does.
    pub(super) fn writes_dialog(&mut self, ctx: &Context) -> bool {
        if !self.awaits_writes() {
            return false;
        }
        let (title, now) = if self.taking_in.writes() {
            let now = "\"Close now\" takes back what is written so far.";
            ("Taking in the archive\u{2026}".to_owned(), now)
        } else {
            let name = self.builder.as_ref().map(|builder| builder.name());
            let name = name.unwrap_or_else(|| "the study".to_owned());
            let now = "\"Close now\" may leave it unsaved.";
            (format!("Saving {name}\u{2026}"), now)
        };
        let body = format!("Studio closes as soon as its files are written. {now}");
        if waiting(ctx, "waits-for-files", &title, &body, Some("Close now")) {
            self.build.writes = Writes::GivenUp;
            self.close_now();
            ctx.request_repaint();
        }
        true
    }
}

/// Says over the window what it waits for before it closes: a `title` and a sentence. With a
/// `button` there is a way not to wait; whether it was pressed.
pub(super) fn waiting(
    ctx: &Context,
    id: &'static str,
    title: &str,
    body: &str,
    button: Option<&str>,
) -> bool {
    let t = theme(ctx);
    let mut pressed = false;
    dialog(ctx, egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(400.0f32.min(ctx.content_rect().width() - 64.0));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(egui::Spinner::new().size(16.0));
            let title = text(title, weight::SEMIBOLD).size(t.text.title);
            ui.add(egui::Label::new(title).truncate());
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(body).color(t.palette.muted)).wrap());
        if let Some(button) = button {
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let size = vec2(72.0, t.sizes.control_large);
                pressed = ui.add(egui::Button::new(button).min_size(size)).clicked();
            });
        }
    });
    pressed
}

//! Toasts: short notices stacked at the bottom right that fade out.

use egui::{Align2, Context, CornerRadius, FontId, Frame, Id, Margin, Order, Shadow, Stroke};

use crate::{icons, theme};

/// The kind of a notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    /// Information.
    Info,
    /// Something finished well.
    Success,
    /// Something needs attention.
    Warning,
    /// Something failed.
    Error,
}

#[derive(Debug, Clone)]
struct Toast {
    kind: ToastKind,
    text: String,
    /// Seconds since the context started when it was shown.
    shown: f64,
    seconds: f64,
}

/// The toasts of a window.
#[derive(Debug, Clone, Default)]
pub struct Toasts {
    toasts: Vec<Toast>,
    added: usize,
    /// The warnings and errors added and not yet taken ([`Toasts::take_told`]), the last
    /// [`Toasts::TOLD_KEPT`].
    told: Vec<(ToastKind, String)>,
}

impl Toasts {
    /// The most toasts shown at once: older ones give way to newer ones.
    pub const MAX: usize = 4;

    /// The most warnings and errors kept for [`Toasts::take_told`]: the last ones.
    pub const TOLD_KEPT: usize = 16;

    /// Show `text` for `seconds`; a toast already showing the same text is shown again from
    /// now instead of twice.
    pub fn add(&mut self, ctx: &Context, kind: ToastKind, text: impl Into<String>, seconds: f64) {
        let now = ctx.input(|i| i.time);
        let text = text.into();
        self.added += 1;
        let showing = self.toasts.iter().any(|t| t.kind == kind && t.text == text);
        if !showing && matches!(kind, ToastKind::Warning | ToastKind::Error) {
            self.told.push((kind, text.clone()));
            let excess = self.told.len().saturating_sub(Self::TOLD_KEPT);
            self.told.drain(..excess);
        }
        self.toasts.retain(|t| !(t.kind == kind && t.text == text));
        self.toasts.push(Toast {
            kind,
            text,
            shown: now,
            seconds,
        });
        let excess = self.toasts.len().saturating_sub(Self::MAX);
        self.toasts.drain(..excess);
        ctx.request_repaint();
    }

    /// Takes over what `other` shows and counts, each toast with the time it has left: for a
    /// window whose messages change their owner (a store that opens has its own), so that none is
    /// cut off or told twice.
    pub fn take_from(&mut self, other: &mut Toasts) {
        let other = std::mem::take(other);
        self.added += other.added;
        self.told.extend(other.told);
        let excess = self.told.len().saturating_sub(Self::TOLD_KEPT);
        self.told.drain(..excess);
        self.toasts.extend(other.toasts);
        self.toasts.sort_by(|a, b| a.shown.total_cmp(&b.shown));
        let excess = self.toasts.len().saturating_sub(Self::MAX);
        self.toasts.drain(..excess);
    }

    /// The number of toasts added so far (also those merged or gone).
    pub fn added(&self) -> usize {
        self.added
    }

    /// The warnings and errors added since the last call, each once while it shows (a repeat
    /// of one showing is not told again), for the page that holds the window (an element's
    /// `error` event).
    pub fn take_told(&mut self) -> Vec<(ToastKind, String)> {
        std::mem::take(&mut self.told)
    }

    /// What the toasts showing say, the oldest first.
    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.toasts.iter().map(|toast| toast.text.as_str())
    }

    /// The number of toasts showing.
    pub fn len(&self) -> usize {
        self.toasts.len()
    }

    /// Whether none are showing.
    pub fn is_empty(&self) -> bool {
        self.toasts.is_empty()
    }

    /// Draw them; drop the expired ones.
    pub fn show(&mut self, ctx: &Context) {
        let t = theme(ctx);
        let p = t.palette;
        let now = ctx.input(|i| i.time);
        let fade = f64::from(t.motion.normal);
        self.toasts
            .retain(|toast| now < toast.shown + toast.seconds + fade);
        if self.toasts.is_empty() {
            return;
        }
        egui::Area::new(Id::unique("voxstrata-ui-toasts"))
            .order(Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, [-16.0, -40.0])
            .interactable(false)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for toast in &self.toasts {
                    let age = now - toast.shown;
                    let alpha = (age / fade)
                        .min((toast.shown + toast.seconds + fade - now) / fade)
                        .clamp(0.0, 1.0) as f32;
                    let (icon, color) = match toast.kind {
                        ToastKind::Info => (icons::INFO, p.muted),
                        ToastKind::Success => (icons::CHECK_CIRCLE, p.success),
                        ToastKind::Warning => (icons::WARNING, p.warning),
                        ToastKind::Error => (icons::X_CIRCLE, p.error),
                    };
                    ui.set_opacity(alpha);
                    Frame::new()
                        .fill(p.raised)
                        .stroke(Stroke::new(1.0, p.line))
                        .corner_radius(CornerRadius::same(t.radii.popover))
                        .inner_margin(Margin::symmetric(12, 8))
                        .shadow(Shadow {
                            offset: [0, 6],
                            blur: 20,
                            spread: 0,
                            color: p.shadow,
                        })
                        .show(ui, |ui| {
                            // (with its margins and those of the window)
                            let room = ui.ctx().content_rect().width() - 56.0;
                            ui.set_max_width(room.clamp(0.0, 480.0));
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(icon)
                                        .font(FontId::proportional(16.0))
                                        .color(color),
                                );
                                // (words in a row do not wrap by themselves)
                                let text = egui::RichText::new(&toast.text).color(p.text);
                                ui.add(egui::Label::new(text).wrap());
                            });
                        });
                }
            });
        // repaint every frame only while one fades; otherwise when the next one starts fading
        let next_change = self
            .toasts
            .iter()
            .map(|toast| {
                let age = now - toast.shown;
                if age < fade || age > toast.seconds {
                    0.0
                } else {
                    toast.seconds - age
                }
            })
            .fold(f64::INFINITY, f64::min);
        if next_change <= 0.0 {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(next_change));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_message_stays_in_a_narrow_window() {
        let ctx = Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 600.0));
        let mut toasts = Toasts::default();
        let long = format!("It is not in /{} any more.", "a-folder/".repeat(30));
        toasts.add(&ctx, ToastKind::Error, long, 5.0);
        // (its place is known from the second pass on)
        for _ in 0..3 {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| toasts.show(ui.ctx()));
            output.textures_delta.clear();
        }
        let shown = ctx.memory(|m| m.area_rect(Id::unique("voxstrata-ui-toasts")));
        let shown = shown.expect("it is shown");
        assert!(screen.contains_rect(shown), "{shown:?}");
    }

    #[test]
    fn toasts_merge_repeats_and_keep_at_most_four() {
        let ctx = Context::default();
        let mut toasts = Toasts::default();
        for _ in 0..3 {
            toasts.add(&ctx, ToastKind::Error, "the same", 5.0);
        }
        assert_eq!(toasts.len(), 1, "a repeat shows once");
        for k in 0..10 {
            toasts.add(&ctx, ToastKind::Error, format!("message {k}"), 5.0);
        }
        assert_eq!(toasts.len(), Toasts::MAX);
        assert_eq!(
            toasts.toasts.last().map(|t| t.text.as_str()),
            Some("message 9")
        );
    }

    #[test]
    fn a_warning_or_an_error_is_told_once_while_it_shows() {
        let ctx = Context::default();
        let mut toasts = Toasts::default();
        toasts.add(&ctx, ToastKind::Success, "saved", 5.0);
        for _ in 0..3 {
            toasts.add(&ctx, ToastKind::Error, "the same", 5.0);
        }
        toasts.add(&ctx, ToastKind::Warning, "a warning", 5.0);
        assert_eq!(
            toasts.take_told(),
            [
                (ToastKind::Error, "the same".to_owned()),
                (ToastKind::Warning, "a warning".to_owned())
            ]
        );
        assert!(toasts.take_told().is_empty(), "told once");
        // the told kept for no one who takes them are the last few
        for k in 0..100 {
            toasts.add(&ctx, ToastKind::Error, format!("message {k}"), 5.0);
        }
        let told = toasts.take_told();
        assert_eq!(told.len(), Toasts::TOLD_KEPT);
        assert_eq!(told.last().map(|(_, t)| t.as_str()), Some("message 99"));
    }

    #[test]
    fn an_error_that_happens_again_once_it_is_gone_is_told_again() {
        let ctx = Context::default();
        let mut toasts = Toasts::default();
        let frame = |toasts: &mut Toasts, time: f64| {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| toasts.show(ui.ctx()));
            output.textures_delta.clear();
        };
        frame(&mut toasts, 0.0);
        toasts.add(&ctx, ToastKind::Error, "the read failed", 2.0);
        assert_eq!(toasts.take_told().len(), 1);
        // gone after its seconds and its fade
        frame(&mut toasts, 10.0);
        assert!(toasts.is_empty());
        toasts.add(&ctx, ToastKind::Error, "the read failed", 2.0);
        assert_eq!(
            toasts.take_told(),
            [(ToastKind::Error, "the read failed".to_owned())]
        );
    }
}

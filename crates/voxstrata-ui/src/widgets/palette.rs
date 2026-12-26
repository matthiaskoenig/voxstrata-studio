//! The command palette (Ctrl/Cmd-K): every command of the document, found by typing.

use egui::{
    Align2, Context, CornerRadius, FontId, Frame, Id, Key, Margin, Modifiers, Rect, RichText,
    Sense, Shadow, Stroke, TextEdit, pos2, vec2,
};

use super::galley;
use crate::tokens::with_alpha;
use crate::{icons, theme, weight};

/// A command the palette offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// What the host matches on when it is chosen.
    pub id: String,
    /// What the user reads ("Open store...").
    pub title: String,
    /// Where it belongs ("View", "Data").
    pub group: String,
    /// Its shortcut, if any.
    pub shortcut: Option<String>,
}

impl Command {
    /// A command without a shortcut.
    pub fn new(id: &str, group: &str, title: &str) -> Command {
        Command {
            id: id.to_owned(),
            title: title.to_owned(),
            group: group.to_owned(),
            shortcut: None,
        }
    }
    /// With a shortcut.
    pub fn shortcut(mut self, keys: &str) -> Command {
        self.shortcut = Some(keys.to_owned());
        self
    }
}

/// The palette's state: open or not, the query, the highlighted match.
#[derive(Debug, Clone, Default)]
pub struct CommandPalette {
    /// Whether it shows.
    pub open: bool,
    query: String,
    highlighted: usize,
}

/// The score of `query` against `text`: all its characters in order, case ignored; earlier and
/// consecutive matches and word starts score higher. `None` when it does not match.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    let text: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
    let mut score = 0;
    let mut at = 0;
    let mut last: Option<usize> = None;
    for q in query
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace())
    {
        let i = (at..text.len()).find(|&i| text[i] == q)?;
        score += 10;
        if last == Some(i.wrapping_sub(1)) {
            score += 15;
        }
        if i == 0 || !text[i - 1].is_alphanumeric() {
            score += 20;
        }
        score -= (i - at) as i32;
        last = Some(i);
        at = i + 1;
    }
    Some(score)
}

impl CommandPalette {
    /// What is typed into it.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Open or close it on Ctrl/Cmd-K; draw it when open. Returns the id of the command chosen.
    pub fn show(&mut self, ctx: &Context, commands: &[Command]) -> Option<String> {
        if crate::keys::take(ctx, Modifiers::COMMAND, Key::K) {
            self.open = !self.open;
            self.query.clear();
            self.highlighted = 0;
        }
        if !self.open {
            return None;
        }
        let t = theme(ctx);
        let p = t.palette;
        let mut matches: Vec<(i32, &Command)> = commands
            .iter()
            .filter_map(|c| {
                fuzzy_score(&self.query, &format!("{} {}", c.group, c.title)).map(|s| (s, c))
            })
            .collect();
        matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
        let count = matches.len();
        let (down, up, enter) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter),
            )
        });
        if down && self.highlighted + 1 < count {
            self.highlighted += 1;
        }
        if up && self.highlighted > 0 {
            self.highlighted -= 1;
        }
        self.highlighted = self.highlighted.min(count.saturating_sub(1));
        let mut chosen = enter
            .then(|| matches.get(self.highlighted).map(|(_, c)| c.id.clone()))
            .flatten();

        let screen = ctx.content_rect();
        let width = 520.0f32.min(screen.width() - 32.0);
        let area = egui::Area::new(Id::unique("voxstrata-ui-palette"))
            .order(egui::Order::Foreground)
            .anchor(
                Align2::CENTER_TOP,
                [0.0, (screen.height() * 0.14).max(48.0)],
            );
        let modal = egui::Modal::new(Id::unique("voxstrata-ui-palette-modal"))
            .area(area)
            .backdrop_color(with_alpha(egui::Color32::BLACK, 0.35))
            .frame(
                Frame::new()
                    .fill(p.panel)
                    .stroke(Stroke::new(1.0, p.line))
                    .corner_radius(CornerRadius::same(t.radii.popover))
                    .inner_margin(Margin::same(6))
                    .shadow(Shadow {
                        offset: [0, 12],
                        blur: 32,
                        spread: 0,
                        color: p.shadow,
                    }),
            );
        let response = modal.show(ctx, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                ui.label(
                    RichText::new(icons::MAGNIFYING_GLASS)
                        .size(16.0)
                        .color(p.muted),
                );
                let edit = ui.add(
                    TextEdit::singleline(&mut self.query)
                        .hint_text("Search commands")
                        .frame(egui::Frame::NONE)
                        .font(FontId::proportional(t.text.title))
                        .desired_width(f32::INFINITY),
                );
                edit.request_focus();
                if edit.changed() {
                    self.highlighted = 0;
                }
            });
            ui.add_space(4.0);
            ui.painter().hline(
                ui.min_rect().x_range(),
                ui.cursor().top(),
                Stroke::new(1.0, p.line),
            );
            ui.add_space(4.0);
            if matches.is_empty() {
                ui.add_space(8.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("No command matches").color(p.muted))
                });
                ui.add_space(8.0);
            }
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for (i, (_, c)) in matches.iter().enumerate() {
                        let (rect, r) = ui
                            .allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::Button,
                                true,
                                i == self.highlighted,
                                &c.title,
                            )
                        });
                        if r.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                            self.highlighted = i;
                        }
                        if r.clicked() {
                            chosen = Some(c.id.clone());
                        }
                        let on = i == self.highlighted;
                        if on {
                            ui.painter()
                                .rect_filled(rect, t.radii.control, p.accent_soft);
                            r.scroll_to_me(None);
                        }
                        let cy = rect.center().y;
                        let group = galley(
                            ui,
                            &c.group,
                            FontId::proportional(t.text.small),
                            p.muted,
                            weight::REGULAR,
                        );
                        let title = galley(
                            ui,
                            &c.title,
                            FontId::proportional(t.text.body),
                            p.text,
                            weight::REGULAR,
                        );
                        let painter = ui.painter();
                        painter.galley(
                            pos2(rect.left() + 10.0, cy - group.size().y / 2.0),
                            group,
                            p.muted,
                        );
                        painter.galley(
                            pos2(rect.left() + 86.0, cy - title.size().y / 2.0),
                            title,
                            p.text,
                        );
                        if let Some(keys) = &c.shortcut {
                            let g = galley(
                                ui,
                                keys,
                                FontId::monospace(t.text.caption),
                                p.muted,
                                weight::REGULAR,
                            );
                            let k = Rect::from_min_size(
                                pos2(
                                    rect.right() - 10.0 - g.size().x - 10.0,
                                    cy - g.size().y / 2.0 - 2.0,
                                ),
                                g.size() + vec2(10.0, 4.0),
                            );
                            painter.rect_stroke(
                                k,
                                t.radii.control,
                                Stroke::new(1.0, p.line),
                                egui::StrokeKind::Inside,
                            );
                            painter.galley(k.center() - g.size() / 2.0, g, p.muted);
                        }
                    }
                });
        });
        if chosen.is_some() || response.should_close() {
            // (opened again, by a button too, it starts afresh)
            *self = CommandPalette::default();
        }
        chosen
    }
}

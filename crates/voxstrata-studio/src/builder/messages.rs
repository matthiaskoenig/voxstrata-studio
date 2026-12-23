//! What the check of a study says: how many errors it has, and each message, which leads to its
//! field.

use egui::{Align, Button, Color32, Layout, RichText, Role, Ui, WidgetInfo, vec2};
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::{Level, Message, cut};
use voxstrata_doc::command::{At, Part};
use voxstrata_ui::widgets::{MessageKind, count_messages, message_row, section};
use voxstrata_ui::{icons, theme_in};

use super::outline::{section_name, section_of};
use super::{Builder, ROW_GAP, scrolled, walk};

/// Between the parts of a place.
const INSIDE: &str = " \u{203a} ";

/// `at` in words: its section and what follows in it, an item by its number from 1 as the forms
/// give it. A message on the whole study has no place. (A name of any length is cut.)
pub(crate) fn place_name(doc: &StudyDoc, at: &At) -> String {
    let section = section_of(at);
    if section.part == Part::Study && section.pointer.is_empty() && at.pointer.is_empty() {
        return String::new();
    }
    let mut name = cut(&section_name(doc, &section));
    // (the study's own `scene` is in the section of the scene, whose place is no part of its)
    let inside = at.pointer.strip_prefix(&section.pointer);
    for key in inside.unwrap_or(&at.pointer).split('/').skip(1) {
        match key.parse::<usize>() {
            Ok(i) => name.push_str(&format!(" {}", i + 1)),
            Err(_) => {
                name.push_str(INSIDE);
                name.push_str(&cut(&key.replace("~1", "/").replace("~0", "~")));
            }
        }
    }
    name
}

/// How much of a list beyond its edges is drawn, so that the arrows lead there, points.
const BEYOND: f32 = 48.0;

impl Builder {
    /// How many messages are listed.
    pub(crate) fn listed(&self) -> usize {
        self.shown.messages.len()
    }

    /// What is said over the messages: how many there are, or that they are being worked out.
    fn head(&self, ui: &Ui) -> (&'static str, Color32, String) {
        let p = theme_in(ui).palette;
        if self.checking || self.shown.moved || self.checked.is_none() {
            return (icons::CIRCLE_DASHED, p.muted, "Checking\u{2026}".into());
        }
        let [errors, warnings] = self.shown.counts;
        let mut words = count_messages(errors, warnings);
        let listed = |level| {
            let listed = self.shown.messages.iter();
            listed.filter(|m| m.level == level).count()
        };
        if errors > listed(Level::Error) || warnings > listed(Level::Warning) {
            words.push_str(" (not all are listed)");
        }
        match (errors, warnings) {
            (0, 0) => (icons::CHECK_CIRCLE, p.success, "No errors".into()),
            (0, _) => (icons::WARNING, p.warning, words),
            _ => (icons::WARNING_CIRCLE, p.error, words),
        }
    }

    /// Draws the messages, errors first. One that is pressed leads to its field.
    pub(crate) fn messages(&mut self, ui: &mut Ui) {
        let mut chosen = None;
        let mut order: Vec<&Message> = self.shown.messages.iter().collect();
        order.sort_by_key(|message| message.level);
        let (width, mut heights) = std::mem::take(&mut self.shown.heights);
        let room = ui.available_width();
        if width != room {
            heights.clear();
        }
        let known = heights.len() == order.len();
        scrolled(ui, "messages", |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut drawn = Vec::new();
            for (i, message) in order.iter().enumerate() {
                // one that is out of sight only takes its room, once that is known
                if known {
                    let size = vec2(ui.available_width(), heights[i]);
                    let rect = egui::Rect::from_min_size(ui.cursor().min, size);
                    if !ui.is_rect_visible(rect.expand(BEYOND)) {
                        ui.add_space(heights[i] + ROW_GAP);
                        continue;
                    }
                }
                let kind = match message.level {
                    Level::Error => MessageKind::Error,
                    Level::Warning => MessageKind::Warning,
                    Level::Note => MessageKind::Note,
                };
                let place = place_name(&self.doc, &message.at);
                let row = ui.push_id(i, |ui| message_row(ui, kind, &place, &message.text));
                let row = row.inner;
                ui.add_space(ROW_GAP);
                if row.clicked() {
                    chosen = Some(message.at.clone());
                }
                if !known {
                    heights.push(row.rect.height());
                }
                drawn.push(row);
            }
            walk(ui, &drawn);
        });
        self.shown.heights = (room, heights);
        if let Some(at) = chosen {
            self.go_to(at);
        }
    }

    /// Draws the heading of the messages with their count, in the middle of `height`; whether the
    /// count was pressed, which opens their list and closes it (`opens`: there is one to).
    pub(crate) fn messages_bar(&self, ui: &mut Ui, height: f32, opens: bool) -> bool {
        let size = vec2(ui.available_width(), height);
        let layout = Layout::left_to_right(Align::Center);
        let bar = ui.allocate_ui_with_layout(size, layout, |ui| {
            ui.set_min_height(height);
            section(ui, "Messages");
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            let (icon, color, words) = self.head(ui);
            let icon = RichText::new(icon).color(color).size(14.0);
            let open = self.messages_shown;
            if !opens || (self.listed() == 0 && !open) {
                ui.label(icon);
                ui.label(words);
                return false;
            }
            let (caret, tip) = match open {
                true => (icons::CARET_DOWN, "Hide the messages  (Ctrl J)"),
                false => (icons::CARET_UP, "Show the messages  (Ctrl J)"),
            };
            let caret = RichText::new(caret).size(12.0);
            let button = Button::new((icon, words.as_str(), caret)).frame_when_inactive(false);
            // (its icon stands where that of a count that opens nothing does)
            ui.add_space(-ui.spacing().button_padding.x);
            let button = ui.add(button).on_hover_text(tip);
            button.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), &words));
            button.clicked()
        });
        bar.inner
    }
}

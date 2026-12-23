//! What the check of a study says: how many errors it has, and each message, which leads to its
//! field.

use egui::{RichText, Ui};
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::Level;
use voxstrata_doc::command::{At, Part};
use voxstrata_ui::widgets::{MessageKind, count_messages, message_row, section};
use voxstrata_ui::{icons, theme_in};

use super::outline::{section_name, section_of};
use super::{Builder, scrolled, walk};

/// Between the parts of a place.
const INSIDE: &str = " \u{203a} ";

/// `at` in words: its section and what follows in it, an item by its number from 1 as the forms
/// give it. A message on the whole study has no place.
fn place_name(doc: &StudyDoc, at: &At) -> String {
    let section = section_of(at);
    if section.part == Part::Study && section.pointer.is_empty() && at.pointer.is_empty() {
        return String::new();
    }
    let mut name = section_name(doc, &section);
    // (the study's own `scene` is in the section of the scene, whose place is no part of its)
    let inside = at.pointer.strip_prefix(&section.pointer);
    for key in inside.unwrap_or(&at.pointer).split('/').skip(1) {
        match key.parse::<usize>() {
            Ok(i) => name.push_str(&format!(" {}", i + 1)),
            Err(_) => {
                name.push_str(INSIDE);
                name.push_str(&key.replace("~1", "/").replace("~0", "~"));
            }
        }
    }
    name
}

impl Builder {
    /// Whether there are messages to list.
    pub(crate) fn has_messages(&self) -> bool {
        self.listed() > 0
    }

    /// How many messages are listed.
    pub(crate) fn listed(&self) -> usize {
        self.checked.as_ref().map_or(0, |(_, c)| c.messages.len())
    }

    /// The line over the messages: how many there are, or that they are being worked out.
    pub(crate) fn messages_head(&self, ui: &mut Ui) {
        let p = theme_in(ui).palette;
        let (icon, color, words) = match &self.checked {
            Some((_, checked)) if !self.checking => {
                let listed = |level| checked.messages.iter().filter(|m| m.level == level).count();
                let (errors, warnings) = (checked.errors(), listed(Level::Warning));
                let mut words = count_messages(errors, warnings);
                if errors > listed(Level::Error) {
                    words.push_str(" (not all are listed)");
                }
                match (errors, warnings) {
                    (0, 0) => (icons::CHECK_CIRCLE, p.success, "No errors".into()),
                    (0, _) => (icons::WARNING, p.warning, words),
                    _ => (icons::WARNING_CIRCLE, p.error, words),
                }
            }
            _ => (icons::CIRCLE_DASHED, p.muted, "Checking\u{2026}".into()),
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(icon).color(color).size(14.0));
            ui.label(words);
        });
    }

    /// Draws the messages, errors first. One that is pressed leads to its field.
    pub(crate) fn messages(&mut self, ui: &mut Ui) {
        let Some((_, checked)) = &self.checked else {
            return;
        };
        let mut chosen = None;
        let mut drawn = Vec::with_capacity(checked.messages.len());
        scrolled(ui, "messages", |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (level, kind) in [
                (Level::Error, MessageKind::Error),
                (Level::Warning, MessageKind::Warning),
                (Level::Note, MessageKind::Note),
            ] {
                for message in checked.messages.iter().filter(|m| m.level == level) {
                    let place = place_name(&self.doc, &message.at);
                    let row = message_row(ui, kind, &place, &message.text);
                    if row.clicked() {
                        chosen = Some(message.at.clone());
                    }
                    drawn.push(row);
                }
            }
            walk(ui, &drawn);
        });
        if let Some(at) = chosen {
            self.go_to(at);
        }
    }

    /// Draws the messages under their heading.
    pub(crate) fn messages_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            section(ui, "Messages");
            ui.add_space(8.0);
            self.messages_head(ui);
        });
        if self.has_messages() {
            ui.add_space(4.0);
            self.messages(ui);
        }
    }
}

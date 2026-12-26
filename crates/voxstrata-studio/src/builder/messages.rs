//! What the check of a study says: how many errors it has, and each message, which leads to its
//! field.

use egui::{Align, Button, Color32, Layout, RichText, Role, Ui, WidgetInfo, vec2};
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::{Level, Message, cut};
use voxstrata_doc::command::{At, Part};
use voxstrata_ui::widgets::{MessageKind, count_messages, message_row, section};
use voxstrata_ui::{icons, theme_in};

use super::Builder;
use super::editors::word;
use super::list::{Heights, Row, list};
use super::outline::{section_name, section_name_elsewhere, section_of};

/// Between the parts of a place.
const INSIDE: &str = " \u{203a} ";

/// `at` in words: its section and what follows in it, an item by its number from 1 as the forms
/// give it. A message on the whole study has no place. (A name of any length is cut.)
pub(crate) fn place_name(doc: &StudyDoc, at: &At) -> String {
    name_in(Some(doc), at)
}

/// [`place_name`] of a study that is not here: a field is told by its number.
pub(crate) fn place_elsewhere(at: &At) -> String {
    name_in(None, at)
}

fn name_in(doc: Option<&StudyDoc>, at: &At) -> String {
    let section = section_of(at);
    if section.part == Part::Study && section.pointer.is_empty() && at.pointer.is_empty() {
        return String::new();
    }
    let mut name = cut(&match doc {
        Some(doc) => section_name(doc, &section),
        None => section_name_elsewhere(&section),
    });
    // (the study's own `scene` is in the section of the scene, whose place is no part of its)
    let inside = at.pointer.strip_prefix(&section.pointer);
    let inside = inside.unwrap_or(&at.pointer);
    let mut place = at.pointer[..at.pointer.len() - inside.len()].to_owned();
    for key in inside.split('/').skip(1) {
        place.push('/');
        place.push_str(key);
        match key.parse::<usize>() {
            Ok(i) => name.push_str(&format!(" {}", i + 1)),
            Err(_) => {
                name.push_str(INSIDE);
                name.push_str(&cut(&word(&At::new(at.part, &*place))));
            }
        }
    }
    name
}

/// The places that are named one by one where several are.
const NAMED: usize = 4;

/// `places` in the words of the messages, or as a pointer where one has none, and how many more
/// there are.
pub(crate) fn named(doc: &StudyDoc, places: &[At]) -> String {
    let names = places.iter().take(NAMED).map(|at| {
        let name = place_name(doc, at);
        if name.is_empty() {
            at.to_string()
        } else {
            name
        }
    });
    let mut words = names.collect::<Vec<_>>().join(", ");
    if places.len() > NAMED {
        words.push_str(&format!(" and {} more", places.len() - NAMED));
    }
    words
}

impl Builder {
    /// The errors of the study as it is now in a sentence, with the first of them; none where it has
    /// none, or its check is not done.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn first_error(&self) -> Option<String> {
        let checked = self.current()?;
        let count = checked.errors();
        if count == 0 {
            return None;
        }
        let Some(first) = checked.messages.iter().find(|m| m.level == Level::Error) else {
            return Some("The study has errors that are not listed.".to_owned());
        };
        let place = place_name(&self.doc, &first.at);
        let said = match place.is_empty() {
            true => first.text.clone(),
            false => format!("{place}: {}", first.text),
        };
        Some(match count {
            1 => format!("The study has an error. {said}"),
            n => format!("The study has {n} errors. The first: {said}"),
        })
    }

    /// The errors of the scene alone as it is now, in the same way.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn first_scene_error(&self) -> Option<String> {
        let checked = self.current()?;
        let counts = checked.counts().iter();
        let of_scene = counts.filter(|(at, _)| at.part == Part::Scene);
        let count: usize = of_scene.map(|(_, [errors, _])| errors).sum();
        if count == 0 && checked.scene.is_some() {
            return None;
        }
        let mut errors = checked.messages.iter().filter(|m| m.level == Level::Error);
        let first = errors.clone().find(|m| m.at.part == Part::Scene);
        // (a check that failed has an error and no place)
        let Some(first) = first.or_else(|| errors.next()) else {
            return Some("The scene has errors that are not listed.".to_owned());
        };
        let place = place_name(&self.doc, &first.at);
        let said = match place.is_empty() {
            true => first.text.clone(),
            false => format!("{place}: {}", first.text),
        };
        Some(match count {
            0 | 1 => format!("The scene has an error. {said}"),
            n => format!("The scene has {n} errors. The first: {said}"),
        })
    }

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
        let (width, mut starts) = std::mem::take(&mut self.shown.starts);
        let room = ui.available_width();
        if width != room {
            starts.clear();
        }
        let heights = Heights::Measured(&mut starts);
        // (one place may have more than one message)
        let key = |i: usize| (i, &order[i].at);
        list(ui, "messages", order.len(), heights, None, key, |ui, i| {
            let message = order[i];
            let kind = match message.level {
                Level::Error => MessageKind::Error,
                Level::Warning => MessageKind::Warning,
                Level::Note => MessageKind::Note,
            };
            let place = place_name(&self.doc, &message.at);
            let row = message_row(ui, kind, &place, &message.text);
            if row.clicked() {
                chosen = Some(message.at.clone());
            }
            Row { row, beside: None }
        });
        self.shown.starts = (room, starts);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_boundary_has_a_fixed_concentration() {
        let doc = StudyDoc::blank();
        let name = |part, pointer: &str| place_name(&doc, &At::new(part, pointer));
        let boundary = name(Part::Study, "/fields/0/boundaries/0/dirichlet");
        assert!(boundary.ends_with("boundaries 1 \u{203a} fixed concentration"));
        for (part, pointer) in [
            (Part::Study, "/cells/totals/dirichlet"),
            (Part::Study, "/fields/0/dirichlet"),
            (Part::Scene, "/fields/0/boundaries/0/dirichlet"),
        ] {
            let name = name(part, pointer);
            assert!(name.ends_with("dirichlet"), "{name}");
        }
    }
}

//! Numbers edited as text: what is typed stays as it is typed, and is an edit once it is a number.

use egui::text::{LayoutJob, TextWrapping};
use egui::{Id, Response, RichText, Role, TextEdit, Ui, Vec2, WidgetInfo};
use serde_json::{Number, Value};

use super::schema::plain;
use crate::widgets::galley;
use crate::{theme_in, weight};

/// What is typed in a field, where that is not simply its value.
#[derive(Clone, Debug, Default)]
pub(super) struct Draft {
    text: String,
    /// The value the text was typed over, or has become.
    over: Option<Value>,
}

/// The number `text` is; a whole one where `whole`.
pub(super) fn number(text: &str, whole: bool) -> Option<Number> {
    let text = text.trim();
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    // (Rust reads "inf" and "nan" too, which JSON has not)
    if !digits.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    if let Ok(n) = text.parse::<u64>() {
        return Some(n.into());
    }
    if let Ok(n) = text.parse::<i64>() {
        return Some(n.into());
    }
    if whole {
        return None;
    }
    text.parse().ok().and_then(Number::from_f64)
}

/// Whether `value` is the number `number`, however either is written.
fn is(value: Option<&Value>, number: Option<&Number>) -> bool {
    match (value, number) {
        (Some(Value::Number(a)), Some(b)) => {
            a == b || ((a.is_f64() || b.is_f64()) && a.as_f64() == b.as_f64())
        }
        _ => false,
    }
}

/// A field for a number.
pub(super) struct NumberBox<'a> {
    pub(super) id: Id,
    /// What it is called, for assistive technology.
    pub(super) name: &'a str,
    /// The value there is.
    pub(super) value: Option<&'a Value>,
    /// What is shown where there is none.
    pub(super) hint: String,
    pub(super) unit: Option<&'a str>,
    pub(super) whole: bool,
    /// Whether a message says that the value is wrong.
    pub(super) wrong: bool,
    pub(super) read_only: bool,
    pub(super) width: f32,
}

/// What a [`NumberBox`] holds after it is drawn.
pub(super) struct NumberOut {
    pub(super) response: Response,
    /// The number typed or there, none where the text is not one.
    pub(super) number: Option<Number>,
    /// Whether [`NumberOut::number`] is another than the value, typed just now.
    pub(super) edited: bool,
    /// Whether the field holds a text that is not a number.
    pub(super) half: bool,
    /// Whether it holds no text.
    pub(super) empty: bool,
}

impl NumberBox<'_> {
    /// Draws the field; `draft` is kept for it from frame to frame.
    pub(super) fn show(self, ui: &mut Ui, draft: &mut Option<Draft>) -> NumberOut {
        let shown = self.value.map(plain).unwrap_or_default();
        let had_focus = ui.memory(|m| m.has_focus(self.id));
        let left_by_escape = !had_focus
            && ui.memory(|m| m.had_focus_last_frame(self.id))
            && ui.input(|i| i.key_pressed(egui::Key::Escape));
        if let Some(d) = draft {
            let typed = number(&d.text, self.whole);
            if is(self.value, typed.as_ref()) {
                d.over = self.value.cloned();
            }
            let changed_elsewhere = d.over.as_ref() != self.value;
            // once left, a field shows its value again, but for a half-made number
            let done =
                !had_focus && self.value.is_some() && (typed.is_some() || d.text.trim().is_empty());
            let half = typed.is_none() && !d.text.is_empty();
            if changed_elsewhere || done || (left_by_escape && half) {
                *draft = None;
            }
        }
        let mut text = draft.as_ref().map_or(shown, |d| d.text.clone());
        let half = |text: &str| !text.trim().is_empty() && number(text, self.whole).is_none();
        let response = text_box(
            ui,
            &mut text,
            TextBox {
                id: self.id,
                name: self.name,
                hint: self.hint,
                unit: self.unit,
                wrong: self.wrong || draft.as_ref().is_some_and(|d| half(&d.text)),
                read_only: self.read_only,
                width: self.width,
                mono: true,
                elide: true,
            },
        );
        let mut typed_now = false;
        if response.changed() && !self.read_only {
            typed_now = true;
            *draft = Some(Draft {
                text: text.clone(),
                over: self.value.cloned(),
            });
        }
        let typed = number(&text, self.whole);
        let half = half(&text);
        if half {
            response.ctx.accesskit_node_builder(response.id, |node| {
                node.set_invalid(egui::accesskit::Invalid::True);
            });
        }
        NumberOut {
            edited: typed_now && typed.is_some() && !is(self.value, typed.as_ref()),
            half,
            empty: text.trim().is_empty(),
            number: typed,
            response,
        }
    }
}

/// How a field of text is drawn.
pub(super) struct TextBox<'a> {
    pub(super) id: Id,
    pub(super) name: &'a str,
    pub(super) hint: String,
    pub(super) unit: Option<&'a str>,
    pub(super) wrong: bool,
    pub(super) read_only: bool,
    pub(super) width: f32,
    pub(super) mono: bool,
    /// Whether a text that does not fit ends in an ellipsis.
    pub(super) elide: bool,
}

/// Gives the fields of text in `ui` the edges of the form's: one that is `wrong` is told by its
/// colour, and one with the focus from it by its width, as its edge is of a like colour.
pub(super) fn edges(ui: &mut Ui, wrong: bool) {
    let error = theme_in(ui).palette.error;
    let v = ui.visuals_mut();
    v.selection.stroke.width = 1.5;
    if wrong {
        v.selection.stroke.color = error;
        v.widgets.inactive.bg_stroke.color = error;
        v.widgets.hovered.bg_stroke.color = error;
    }
}

/// One line of text in the look of the form's controls, its unit after it.
pub(super) fn text_box(ui: &mut Ui, text: &mut String, look: TextBox<'_>) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    ui.scope(|ui| {
        if look.read_only {
            // without an edge: it stands as the text it is, not as a field to type in
            ui.visuals_mut().widgets.inactive.bg_stroke.color = egui::Color32::TRANSPARENT;
        }
        edges(ui, look.wrong);
        // a number, a path, and a text that is only read, ends in an ellipsis where it does not
        // fit, but with the focus, when the keys move through it
        let elide =
            (look.read_only || look.mono || look.elide) && !ui.memory(|m| m.has_focus(look.id));
        let style = if look.mono {
            egui::TextStyle::Monospace
        } else {
            egui::TextStyle::Body
        };
        let font = style.resolve(ui.style());
        let mut within = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
            let mut job = LayoutJob::simple_singleline(text.as_str().into(), font.clone(), p.text);
            job.wrap = TextWrapping::truncate_at_width(width);
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };
        let mut fixed = text.as_str();
        let mut edit = if look.read_only {
            TextEdit::singleline(&mut fixed)
        } else {
            TextEdit::singleline(text)
        }
        .id(look.id)
        // Enter keeps the field: the next Tab goes on from here
        .return_key(None)
        .hint_text(RichText::new(look.hint.as_str()).color(p.muted))
        .margin(egui::Margin::symmetric(6, 3))
        .desired_width(look.width)
        .min_size(Vec2::new(look.width, t.sizes.control))
        .align(egui::Align2::LEFT_CENTER);
        if look.mono {
            edit = edit.font(egui::TextStyle::Monospace);
        }
        if let Some(unit) = look
            .unit
            .filter(|unit| !unit.is_empty() && has_room(ui, unit, look.width))
        {
            edit = edit.suffix(
                RichText::new(super::unit_text(unit))
                    .size(t.text.small)
                    .color(p.muted),
            );
        }
        if elide {
            edit = edit.layouter(&mut within);
        }
        let out = edit.show(ui);
        let response = out.response.response;
        if look.read_only {
            super::focus_ring(ui, &response);
        }
        name(&response, look.name);
        if out.galley.elided {
            return response.on_hover_ui(|ui| super::tip(ui, None, Some(text)));
        }
        response
    })
    .inner
}

/// The room a number keeps in a field beside its unit, points: about five digits.
const DIGITS: f32 = 40.0;

/// Whether a field of `width` has room for `unit` beside its number.
pub(super) fn has_room(ui: &Ui, unit: &str, width: f32) -> bool {
    let t = theme_in(ui);
    let font = egui::FontId::proportional(t.text.small);
    let unit = galley(
        ui,
        &super::unit_text(unit),
        font,
        t.palette.muted,
        weight::REGULAR,
    );
    width - unit.size().x - 18.0 >= DIGITS
}

/// Names a control for assistive technology.
pub(super) fn name(response: &Response, name: &str) {
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_label(name));
}

/// Says that `response` is the control `role` named `label`.
pub(super) fn info(ui: &Ui, response: &Response, role: Role, label: &str) {
    response.widget_info(|| WidgetInfo::labeled(role, ui.is_enabled(), label));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_a_number_as_json_writes_one() {
        let read = |text: &str| number(text, false).map(|n| n.to_string());
        assert_eq!(read("12").as_deref(), Some("12"));
        assert_eq!(read(" -3 ").as_deref(), Some("-3"));
        assert_eq!(read("1e-9").as_deref(), Some("1e-9"));
        assert_eq!(read(".5").as_deref(), Some("0.5"));
        assert_eq!(
            read("18446744073709551615").as_deref(),
            Some("18446744073709551615")
        );
        for text in ["", "1e", "-", "nan", "inf", "-inf", "1e999", "0,5", "1 2"] {
            assert_eq!(read(text), None, "{text}");
        }
        assert_eq!(number("1.5", true), None);
        assert_eq!(number("7", true), Some(7.into()));
    }

    #[test]
    fn a_number_is_the_same_however_it_is_written() {
        let value = serde_json::json!(600.0);
        assert!(is(Some(&value), number("600", false).as_ref()));
        assert!(!is(Some(&value), number("601", false).as_ref()));
        let seed = serde_json::json!(9_007_199_254_740_993_u64);
        assert!(!is(Some(&seed), number("9007199254740992", true).as_ref()));
        assert!(!is(None, number("0", false).as_ref()));
    }
}

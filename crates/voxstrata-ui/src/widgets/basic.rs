//! Small components: section labels, list rows, buttons, pills, switches, field rows.

use egui::{
    Align2, Color32, CornerRadius, FontId, Rect, Response, RichText, Role, Sense, Stroke,
    StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use super::{galley, galley_within};
use crate::style::text;
use crate::tokens::with_alpha;
use crate::{theme, theme_in, weight};

/// An upper-case section label in a panel ("SOURCES"); a screen reader reads it as written
/// ("Sources"), not letter by letter.
pub fn section(ui: &mut Ui, label: &str) -> Response {
    let t = theme_in(ui);
    ui.add_space(6.0);
    let response = ui.label(
        RichText::new(label.to_uppercase())
            .text_style(text::caption())
            .color(t.palette.muted)
            .extra_letter_spacing(0.8)
            .variation(b"wght", weight::SEMIBOLD),
    );
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, label));
    response
}

/// How a list row is marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowState {
    /// Plain.
    #[default]
    Normal,
    /// Selected in its list (a raised background).
    Selected,
    /// The item being edited elsewhere, e.g. the inspector's layer (accent wash and bar).
    Active,
    /// Present but off (hidden layer): muted text.
    Off,
}

/// A row of a list or tree: optional icon or colour dot, label, trailing tag.
#[derive(Debug, Clone)]
pub struct ListRow<'a> {
    label: &'a str,
    kind: Option<&'a str>,
    icon: Option<&'a str>,
    dot: Option<Color32>,
    tag: Option<&'a str>,
    tag_mono: bool,
    indent: u8,
    state: RowState,
}

impl<'a> ListRow<'a> {
    /// A row labelled `label`.
    pub fn new(label: &'a str) -> ListRow<'a> {
        ListRow {
            label,
            kind: None,
            icon: None,
            dot: None,
            tag: None,
            tag_mono: false,
            indent: 0,
            state: RowState::Normal,
        }
    }
    /// What the label names, after it (`label · kind`): always shown whole, the label shortened
    /// where the row is too narrow for both.
    pub fn kind(mut self, kind: &'a str) -> Self {
        self.kind = Some(kind);
        self
    }
    /// A leading icon.
    pub fn icon(mut self, icon: &'a str) -> Self {
        self.icon = Some(icon);
        self
    }
    /// A leading colour dot (a field's colour).
    pub fn dot(mut self, color: Color32) -> Self {
        self.dot = Some(color);
        self
    }
    /// Trailing text in the muted colour (a unit).
    pub fn tag(mut self, tag: &'a str) -> Self {
        self.tag = Some(tag);
        self
    }
    /// Trailing text in mono (a contract or format: `result/5`).
    pub fn mono_tag(mut self, tag: &'a str) -> Self {
        self.tag = Some(tag);
        self.tag_mono = true;
        self
    }
    /// Nesting depth.
    pub fn indent(mut self, levels: u8) -> Self {
        self.indent = levels;
        self
    }
    /// How the row is marked.
    pub fn state(mut self, state: RowState) -> Self {
        self.state = state;
        self
    }

    /// Draw the row across the available width.
    pub fn show(self, ui: &mut Ui) -> Response {
        let t = theme_in(ui);
        let p = t.palette;
        let height = t.sizes.control;
        let (rect, mut response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        let whole = match self.kind {
            Some(kind) => format!("{} \u{00b7} {kind}", self.label),
            None => self.label.to_owned(),
        };
        response.widget_info(|| {
            WidgetInfo::selected(
                Role::ListItem,
                ui.is_enabled(),
                matches!(self.state, RowState::Selected | RowState::Active),
                &whole,
            )
        });
        // a screen reader hears the tag (units, a kind) after the label
        if let Some(tag) = self.tag.filter(|t| !t.is_empty()) {
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_description(tag));
        }
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let painter = ui.painter();
        let radius = CornerRadius::same(t.radii.control);
        let hover = ui
            .ctx()
            .animate_bool_with_time(response.id, response.hovered(), t.motion.fast);
        match self.state {
            RowState::Selected => {
                painter.rect_filled(rect, radius, p.raised);
            }
            RowState::Active => {
                painter.rect_filled(rect, radius, p.accent_soft);
                let bar = Rect::from_min_size(rect.min, vec2(2.0, rect.height()));
                painter.rect_filled(
                    bar,
                    CornerRadius {
                        nw: t.radii.control,
                        sw: t.radii.control,
                        ne: 0,
                        se: 0,
                    },
                    p.accent,
                );
            }
            _ if hover > 0.0 => {
                painter.rect_filled(rect, radius, with_alpha(p.raised, hover));
            }
            _ => {}
        }
        let mut x = rect.left() + 6.0 + f32::from(self.indent) * 14.0;
        let cy = rect.center().y;
        let text_color = if self.state == RowState::Off {
            p.muted
        } else {
            p.text
        };
        if let Some(icon) = self.icon {
            painter.text(
                pos2(x + 6.0, cy),
                Align2::CENTER_CENTER,
                icon,
                FontId::proportional(13.0),
                p.muted,
            );
            x += 19.0;
        }
        if let Some(dot) = self.dot {
            painter.circle_filled(pos2(x + 4.0, cy), 4.0, dot);
            x += 15.0;
        }
        let mut right = rect.right() - 6.0;
        if let Some(tag) = self.tag {
            let font = if self.tag_mono {
                FontId::monospace(t.text.caption)
            } else {
                FontId::proportional(t.text.small)
            };
            let g = galley(ui, tag, font, p.muted, weight::REGULAR);
            right -= g.size().x;
            painter.galley(pos2(right, cy - g.size().y / 2.0), g, p.muted);
            right -= 8.0;
        }
        // the kind whole after the label: the label gives way to it
        let kind = self.kind.map(|kind| {
            galley(
                ui,
                &format!(" \u{00b7} {kind}"),
                FontId::proportional(t.text.body),
                text_color,
                weight::REGULAR,
            )
        });
        let kind_width = kind.as_ref().map_or(0.0, |k| k.size().x);
        // a label longer than the row ends in an ellipsis, and the row's tooltip gives it whole
        let g = galley_within(
            ui,
            self.label,
            FontId::proportional(t.text.body),
            text_color,
            weight::REGULAR,
            (right - x - kind_width).max(0.0),
        );
        let elided = g.elided;
        let end = x + g.size().x;
        ui.painter()
            .galley(pos2(x, cy - g.size().y / 2.0), g, text_color);
        if let Some(k) = kind {
            ui.painter()
                .galley(pos2(end, cy - k.size().y / 2.0), k, text_color);
        }
        if elided {
            response = response.on_hover_text(whole);
        }
        response
    }
}

/// A square icon button with a tooltip naming its action and shortcut.
pub fn icon_button(ui: &mut Ui, icon: &str, tooltip: &str, shortcut: Option<&str>) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    let size = Vec2::splat(t.sizes.control);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), tooltip));
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), t.motion.fast);
    if hover > 0.0 {
        let fill = if response.is_pointer_button_down_on() {
            p.control_hover
        } else {
            p.control
        };
        ui.painter()
            .rect_filled(rect, t.radii.control, with_alpha(fill, hover));
    }
    let color = if response.hovered() { p.text } else { p.muted };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(t.sizes.icon),
        color,
    );
    let tip = match shortcut {
        Some(s) => format!("{tooltip}  ({s})"),
        None => tooltip.to_owned(),
    };
    response.on_hover_text(tip)
}

/// The one primary action of a surface (accent fill).
pub fn primary_button(ui: &mut Ui, label: &str) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    let g = galley(
        ui,
        label,
        FontId::proportional(t.text.body),
        p.on_accent,
        weight::SEMIBOLD,
    );
    let size = vec2(g.size().x + 24.0, t.sizes.control_large);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), label));
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), t.motion.fast);
    let mut fill = p.accent.lerp_to_gamma(Color32::WHITE, 0.08 * hover);
    if response.is_pointer_button_down_on() {
        fill = p.accent.lerp_to_gamma(Color32::BLACK, 0.12);
    }
    ui.painter().rect_filled(rect, t.radii.control, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            t.radii.control + 2,
            Stroke::new(1.5, p.accent),
            StrokeKind::Outside,
        );
    }
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, p.on_accent);
    response
}

/// A small rounded label: status ("live"), a count, a level; `dot` leads it with a status dot.
pub fn pill(ui: &mut Ui, label: &str, color: Color32, dot: bool) -> Response {
    let t = theme_in(ui);
    let g = galley(
        ui,
        label,
        FontId::proportional(t.text.small),
        color,
        weight::MEDIUM,
    );
    let lead = if dot { 10.0 } else { 0.0 };
    let size = g.size() + vec2(16.0 + lead, 4.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(255), with_alpha(color, 0.14));
    if dot {
        ui.painter()
            .circle_filled(pos2(rect.left() + 11.0, rect.center().y), 3.0, color);
    }
    ui.painter().galley(
        pos2(rect.left() + 8.0 + lead, rect.center().y - g.size().y / 2.0),
        g,
        color,
    );
    response
}

/// A chip: a toggle shown as a rounded label (field chips, clip planes, filters).
pub fn chip(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    let color = if selected { p.text } else { p.muted };
    let g = galley(
        ui,
        label,
        FontId::proportional(t.text.small + 0.5),
        color,
        weight::REGULAR,
    );
    let size = vec2(g.size().x + 18.0, 22.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), selected, label));
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), t.motion.fast);
    let (fill, stroke) = if selected {
        (p.accent_soft, p.accent)
    } else {
        (
            with_alpha(p.raised, hover),
            p.line.lerp_to_gamma(p.muted, 0.5 * hover),
        )
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(255),
        fill,
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, color);
    response
}

/// An on/off switch named `name`.
pub fn switch(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    let (rect, mut response) = ui.allocate_exact_size(vec2(30.0, 16.0), Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| WidgetInfo::selected(Role::Switch, ui.is_enabled(), *on, name));
    let k = ui
        .ctx()
        .animate_bool_with_time(response.id, *on, t.motion.fast);
    let fill = p.raised.lerp_to_gamma(p.accent, k);
    ui.painter().rect(
        rect,
        CornerRadius::same(255),
        fill,
        Stroke::new(1.0, with_alpha(p.line, 1.0 - k)),
        StrokeKind::Inside,
    );
    let x = egui::lerp(rect.left() + 8.0..=rect.right() - 8.0, k);
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), 6.0, Color32::WHITE);
    response
}

/// A keyboard shortcut ("Ctrl K").
pub fn kbd(ui: &mut Ui, keys: &str) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    let g = galley(
        ui,
        keys,
        FontId::monospace(t.text.caption),
        p.muted,
        weight::REGULAR,
    );
    let (rect, response) = ui.allocate_exact_size(g.size() + vec2(10.0, 4.0), Sense::hover());
    ui.painter().rect_stroke(
        rect,
        t.radii.control,
        Stroke::new(1.0, p.line),
        StrokeKind::Inside,
    );
    ui.painter()
        .galley(rect.center() - g.size() / 2.0, g, p.muted);
    // read out as the keys it shows
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, keys));
    response
}

/// A number in mono with tabular figures and its unit in the muted colour.
pub fn value_text(ui: &mut Ui, value: &str, unit: &str) -> Response {
    let t = theme_in(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(RichText::new(value).monospace().color(t.palette.text));
        if !unit.is_empty() {
            ui.label(
                RichText::new(unit)
                    .color(t.palette.muted)
                    .size(t.text.small),
            );
        }
    })
    .response
}

/// An inspector row: a muted label of fixed width, then the content.
pub fn field<R>(ui: &mut Ui, label: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    let t = theme_in(ui);
    ui.horizontal(|ui| {
        ui.set_min_height(t.sizes.control);
        let (rect, _) =
            ui.allocate_exact_size(vec2(t.sizes.label_width, t.sizes.control), Sense::hover());
        let g = galley(
            ui,
            label,
            FontId::proportional(t.text.body),
            t.palette.muted,
            weight::REGULAR,
        );
        ui.painter().galley(
            pos2(rect.left(), rect.center().y - g.size().y / 2.0),
            g,
            t.palette.muted,
        );
        content(ui)
    })
    .inner
}

/// A dialog over the window (`id`: its own): the popup's look with room inside (16 px), the
/// same for every dialog of the studio.
pub fn dialog(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    let t = theme(ctx);
    egui::Modal::new(id).frame(
        egui::Frame::popup(&ctx.global_style())
            .inner_margin(egui::Margin::same(16))
            .corner_radius(CornerRadius::same(t.radii.popover)),
    )
}

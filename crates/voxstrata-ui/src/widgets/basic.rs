//! Small components: section labels, list rows, buttons, pills, switches, field rows.

use egui::{
    Align2, Color32, CornerRadius, FontId, Rect, Response, RichText, Role, Sense, Stroke,
    StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use super::{galley, galley_within};
use crate::style::text;
use crate::tokens::with_alpha;
use crate::{icons, theme, theme_in, weight};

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
    record_heading(ui.ctx(), response.rect);
    response
}

/// The headings of the sections drawn in a pass, where they are (see [`headings`]).
#[derive(Clone, Default)]
struct Headings {
    pass: u64,
    rects: Vec<Rect>,
}

/// The id the headings of a pass are kept under.
fn headings_id() -> egui::Id {
    egui::Id::unique("voxstrata-ui-section-headings")
}

/// Keep where the heading of a section was drawn in this pass.
fn record_heading(ctx: &egui::Context, rect: Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let headings = d.get_temp_mut_or_default::<Headings>(headings_id());
        if headings.pass != pass {
            *headings = Headings {
                pass,
                rects: Vec::new(),
            };
        }
        headings.rects.push(rect);
    });
}

/// Keep `rect`, drawn in this pass, with what follows it as the heading of a section is kept
/// ([`headings`]): a note of several lines, which a scroll area's edge would else end after its
/// first.
pub fn keep_whole(ctx: &egui::Context, rect: Rect) {
    record_heading(ctx, rect);
}

/// Where the headings of the sections ([`section`]) drawn so far in this pass are (and what
/// else is kept whole, [`keep_whole`]), in the order they were drawn: a scroll area may keep a
/// heading with what follows it.
pub fn headings(ctx: &egui::Context) -> Vec<Rect> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| {
        d.get_temp::<Headings>(headings_id())
            .filter(|h| h.pass == pass)
            .map(|h| h.rects)
            .unwrap_or_default()
    })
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
    /// How many errors and warnings it has.
    messages: [usize; 2],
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
            messages: [0, 0],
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

    /// How many errors and warnings what the row stands for has, at its end.
    pub fn messages(mut self, errors: usize, warnings: usize) -> Self {
        self.messages = [errors, warnings];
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
        // a screen reader hears the messages and the tag (units, a kind) after the label
        let counted = count_messages(self.messages[0], self.messages[1]);
        let said: Vec<&str> = [counted.as_str(), self.tag.unwrap_or_default()]
            .into_iter()
            .filter(|said| !said.is_empty())
            .collect();
        if !said.is_empty() {
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_description(said.join(", ")));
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
        focus_ring(ui, &response, t.radii.control);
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
        for (kind, count) in [
            (MessageKind::Warning, self.messages[1]),
            (MessageKind::Error, self.messages[0]),
        ] {
            if count > 0 {
                let (icon, color, _) = kind.look(&p);
                let g = galley(
                    ui,
                    &format!("{icon} {count}"),
                    FontId::proportional(t.text.body),
                    color,
                    weight::MEDIUM,
                );
                right -= g.size().x;
                ui.painter()
                    .galley(pos2(right, cy - g.size().y / 2.0), g, color);
                right -= 8.0;
            }
        }
        if let Some(tag) = self.tag {
            let font = if self.tag_mono {
                FontId::monospace(t.text.caption)
            } else {
                FontId::proportional(t.text.small)
            };
            let g = galley(ui, tag, font, p.muted, weight::REGULAR);
            right -= g.size().x;
            ui.painter()
                .galley(pos2(right, cy - g.size().y / 2.0), g, p.muted);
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

/// How grave a [`message_row`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    /// Something is wrong.
    Error,
    /// Something may be wrong.
    Warning,
    /// Something to know.
    Note,
}

impl MessageKind {
    /// Its icon, its colour and its name.
    fn look(self, p: &crate::tokens::Palette) -> (&'static str, Color32, &'static str) {
        match self {
            MessageKind::Error => (icons::WARNING_CIRCLE, p.error, "Error"),
            MessageKind::Warning => (icons::WARNING, p.warning, "Warning"),
            MessageKind::Note => (icons::INFO, p.muted, "Note"),
        }
    }
}

/// `errors` and `warnings` in words; none where there are none.
pub fn count_messages(errors: usize, warnings: usize) -> String {
    let count = |n: usize, what: &str| match n {
        0 => None,
        1 => Some(format!("1 {what}")),
        n => Some(format!("{n} {what}s")),
    };
    let counts = [count(errors, "error"), count(warnings, "warning")];
    counts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

/// Narrower than this, the text of a message stands under its place, points.
const MESSAGE_STACKED: f32 = 480.0;

/// How far the icon of a message stands in from the left of its row, points.
pub const MESSAGE_INDENT: f32 = 6.0;

/// A message about `place`, across the available width and on as many lines as it takes; it is
/// pressed to go there.
pub fn message_row(ui: &mut Ui, kind: MessageKind, place: &str, text: &str) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    let (icon, color, name) = kind.look(&p);
    let font = FontId::proportional(t.text.body);
    let width = ui.available_width();
    let (pad, lead) = (vec2(MESSAGE_INDENT, 4.0), 20.0);
    let room = width - 2.0 * pad.x - lead;
    // the places stand in a column of their own where there is room
    let column = (width >= MESSAGE_STACKED).then(|| (width * 0.26).clamp(120.0, 200.0));
    let place_width = column.unwrap_or(room);
    let place_text = galley_within(
        ui,
        place,
        font.clone(),
        p.muted,
        weight::REGULAR,
        place_width,
    );
    let text_left = column.map_or(0.0, |column| column + 12.0);
    let mut job = super::weighted(ui, text, font.clone(), p.text, weight::REGULAR);
    job.break_on_newline = true;
    job.wrap.max_width = room - text_left;
    let text_galley = ui.ctx().fonts_mut(|f| f.layout_job(job));
    let line = place_text.size().y;
    let text_top = if column.is_some() { 0.0 } else { line + 2.0 };
    let height = (text_top + text_galley.size().y + 2.0 * pad.y).max(t.sizes.control);
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let said = if place.is_empty() {
        format!("{name}: {text}")
    } else {
        format!("{name}, {place}: {text}")
    };
    response.widget_info(|| WidgetInfo::labeled(Role::Button, ui.is_enabled(), &said));
    let elided = place_text.elided;
    if ui.is_rect_visible(rect) {
        let hover = ui
            .ctx()
            .animate_bool_with_time(response.id, response.hovered(), t.motion.fast);
        if hover > 0.0 {
            ui.painter()
                .rect_filled(rect, t.radii.control, with_alpha(p.raised, hover));
        }
        focus_ring(ui, &response, t.radii.control);
        // the first line stands as that of a row of one line does
        let one_line = line + 2.0 * pad.y;
        let top = rect.top() + pad.y + ((t.sizes.control - one_line) / 2.0).max(0.0);
        let left = rect.left() + pad.x;
        ui.painter().text(
            pos2(left + 6.0, top + line / 2.0),
            Align2::CENTER_CENTER,
            icon,
            FontId::proportional(t.text.body + 2.0),
            color,
        );
        let at = pos2(left + lead, top);
        ui.painter().galley(at, place_text, p.muted);
        let at = at + vec2(text_left, text_top);
        ui.painter().galley(at, text_galley, p.text);
    }
    if elided {
        return response.on_hover_text(place);
    }
    response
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
    focus_ring(ui, &response, t.radii.control);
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

/// A square icon button of a choice, on (`on`) where its choice is the one made: filled in
/// the accent's soft tint, said as pressed. `mixed`: why neither of the choices is on (the
/// panels differ), said as its description and in its tooltip.
pub fn choice_icon_button(
    ui: &mut Ui,
    icon: &str,
    tooltip: &str,
    on: bool,
    mixed: Option<&str>,
) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    let size = Vec2::splat(t.sizes.control);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::Button, ui.is_enabled(), on, tooltip));
    if let Some(why) = mixed {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(why));
    }
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), t.motion.fast);
    if on {
        ui.painter()
            .rect_filled(rect, t.radii.control, p.accent_soft);
    } else if hover > 0.0 {
        ui.painter()
            .rect_filled(rect, t.radii.control, with_alpha(p.control, hover));
    }
    if mixed.is_some() {
        // neither on: a dash under the icon says the choice is mixed
        let y = rect.bottom() - 4.0;
        ui.painter().line_segment(
            [
                egui::pos2(rect.center().x - 4.0, y),
                egui::pos2(rect.center().x + 4.0, y),
            ],
            egui::Stroke::new(1.5, p.muted),
        );
    }
    let color = if on {
        p.accent
    } else if response.hovered() {
        p.text
    } else {
        p.muted
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        icon,
        FontId::proportional(t.sizes.icon),
        color,
    );
    let tip = match mixed {
        Some(why) => format!("{tooltip} ({why})"),
        None => tooltip.to_owned(),
    };
    response.on_hover_text(tip)
}

/// The ring of a control that has the keyboard's focus, on its edge.
pub(super) fn focus_ring(ui: &Ui, response: &Response, radius: u8) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            radius,
            Stroke::new(1.0, theme_in(ui).palette.accent),
            StrokeKind::Inside,
        );
    }
}

/// Draws a button of a title bar or a dialog that is off: a plain control with a muted label,
/// unfaded, since a faded one is hard to read on a light panel (and a faded accent on any).
fn draw_off(ui: &Ui, rect: Rect, label: &str) {
    let t = theme_in(ui);
    let p = t.palette;
    let mut painter = ui.painter().clone();
    painter.set_opacity(1.0);
    painter.rect(
        rect,
        t.radii.control,
        p.control,
        Stroke::new(1.0, p.line),
        StrokeKind::Inside,
    );
    let font = FontId::proportional(t.text.body);
    let g = galley(ui, label, font, p.muted, weight::REGULAR);
    painter.galley(rect.center() - g.size() / 2.0, g, p.muted);
}

/// A plain button at least `width` wide beside a [`primary_button`]: as high, and off as that is.
pub fn secondary_button(ui: &mut Ui, label: &str, width: f32) -> Response {
    let size = vec2(width, theme_in(ui).sizes.control_large);
    if ui.is_enabled() {
        return ui.add(egui::Button::new(label).min_size(size));
    }
    let room = ui.spacing().button_padding.x * 2.0;
    let font = FontId::proportional(theme_in(ui).text.body);
    let color = theme_in(ui).palette.muted;
    let text = galley(ui, label, font, color, weight::REGULAR).size().x;
    let (rect, response) = ui.allocate_exact_size(size.max(vec2(text + room, 0.0)), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, false, label));
    draw_off(ui, rect, label);
    response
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
    if !ui.is_enabled() {
        draw_off(ui, rect, label);
        return response;
    }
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
    response.widget_info(|| WidgetInfo::labeled(Role::Label, ui.is_enabled(), label));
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
    // While off, the track is told from its ground by its edge: a hairline where the panel is
    // dark, and the colour of quiet text where it is light, on which a hairline is lost.
    let around = if t.is_dark() { p.line } else { p.muted };
    ui.painter().rect(
        rect,
        CornerRadius::same(255),
        fill,
        Stroke::new(1.0, with_alpha(around, 1.0 - k)),
        StrokeKind::Inside,
    );
    let x = egui::lerp(rect.left() + 8.0..=rect.right() - 8.0, k);
    // white, edged while off where the panel is light (else it is lost on its light track)
    let edge = if t.is_dark() {
        Stroke::NONE
    } else {
        Stroke::new(1.0, with_alpha(p.muted, 1.0 - k))
    };
    ui.painter()
        .circle(pos2(x, rect.center().y), 6.0, Color32::WHITE, edge);
    if response.has_focus() {
        // around it: its own edge is of the accent where it is on
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(255),
            Stroke::new(1.0, p.accent),
            StrokeKind::Outside,
        );
    }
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

/// A row of controls that ends at the right edge of `ui` (which is laid from the right), laid in
/// itself from the left: the keyboard goes through controls in the order they are made in, and
/// that is then the order they read in. Its size is that of the frame before; one that changes is
/// drawn anew before it is shown.
pub fn from_the_left<R>(ui: &mut Ui, salt: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.scope_id().with(("from-the-left", salt));
    let known: Option<egui::Vec2> = ui.data(|d| d.get_temp(id));
    let room = ui.available_width();
    // (not known yet: from the left edge, in a pass that is not shown)
    let size = match known {
        Some(known) => vec2(known.x.min(room), known.y),
        None => vec2(room, ui.spacing().interact_size.y),
    };
    let from_left = egui::Layout::left_to_right(egui::Align::Center);
    let row = ui.allocate_ui_with_layout(size, from_left, |ui| {
        let inner = content(ui);
        (inner, ui.min_rect().size())
    });
    let (inner, taken) = row.inner;
    if known.is_none_or(|known| (known - taken).abs().max_elem() > 0.25) {
        ui.data_mut(|d| d.insert_temp(id, taken));
        ui.ctx()
            .request_discard("a row at the right takes its size");
    }
    inner
}

/// A control `response` which is off: `why` its hover text and its description for assistive
/// technology (a disabled control's hover text alone is said by none).
pub fn off_because(response: Response, why: &str) -> Response {
    response
        .ctx
        .accesskit_node_builder(response.id, |node| node.set_description(why));
    response.on_disabled_hover_text(why)
}

/// The room of the line under a list which goes on ([`more_below`]), points.
pub const MORE_BELOW: f32 = 20.0;

/// Where a scrolled list of `rows` (their tops and bottoms in the content) ends whose room ends at
/// `bottom` of it, and how many rows follow: after the last row whole in view with the line which
/// says so ([`more_below`]) under it. None where the last row is in view, or none is whole.
pub fn list_end(rows: &[[f32; 2]], bottom: f32) -> Option<(f32, usize)> {
    if rows.last()?[1] <= bottom + 0.5 {
        return None;
    }
    let whole = rows.iter().filter(|r| r[1] + MORE_BELOW <= bottom).count();
    let end = rows.get(whole.checked_sub(1)?)?[1];
    Some((end, rows.len() - whole))
}

/// The line under a list whose view is `list`: that `hidden` more rows follow, as it is scrolled.
pub fn more_below(ui: &mut Ui, list: Rect, hidden: usize) {
    let t = theme_in(ui);
    let text = RichText::new(format!("{hidden} more below"))
        .size(t.text.small)
        .color(t.palette.muted);
    let at = Rect::from_min_size(list.left_bottom(), vec2(list.width(), MORE_BELOW));
    ui.new_child(
        egui::UiBuilder::new()
            .max_rect(at)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    )
    .add(egui::Label::new(text).selectable(false));
}

/// The height of the fade at the edge of a scroll area where its content goes on, points.
pub const SCROLL_FADE: f32 = 20.0;

/// The room the bar of a scroll area takes at its right edge, over its content, points. What is
/// in the area keeps clear of it.
pub fn scroll_bar_room(ui: &Ui) -> f32 {
    let s = &ui.spacing().scroll;
    s.bar_inner_margin + s.bar_width + s.bar_outer_margin
}

/// Fade the edges of the scroll area of `output` into `fill` (the surface under it) where its
/// content goes on past them: a row cut by the edge fades out rather than ending hard.
pub fn scroll_fades<R>(ui: &Ui, output: &egui::scroll_area::ScrollAreaOutput<R>, fill: Color32) {
    scroll_fades_at(ui, output, fill, [true, true]);
}

/// [`scroll_fades`] at the edges `at` (top, bottom) alone: an edge which falls between two rows
/// cuts none, and needs none.
pub fn scroll_fades_at<R>(
    ui: &Ui,
    output: &egui::scroll_area::ScrollAreaOutput<R>,
    fill: Color32,
    [top_edge, bottom_edge]: [bool; 2],
) {
    // the content's width, the scroll bar's room on its right left clear
    let bar = scroll_bar_room(ui);
    let rect = output
        .inner_rect
        .with_max_x(output.inner_rect.right() - bar);
    let offset = output.state.clamped_offset().y;
    let more_below = bottom_edge && offset + rect.height() < output.content_size.y - 0.5;
    let more_above = top_edge && offset > 0.5;
    let painter = ui.painter_at(rect);
    let fade = |top: f32, bottom: f32, opaque_at_bottom: bool| {
        let clear = with_alpha(fill, 0.0);
        let (a, b) = if opaque_at_bottom {
            (clear, fill)
        } else {
            (fill, clear)
        };
        let mut mesh = egui::Mesh::default();
        let r = Rect::from_x_y_ranges(rect.x_range(), top..=bottom);
        mesh.colored_vertex(r.left_top(), a);
        mesh.colored_vertex(r.right_top(), a);
        mesh.colored_vertex(r.left_bottom(), b);
        mesh.colored_vertex(r.right_bottom(), b);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        painter.add(mesh);
    };
    let h = SCROLL_FADE.min(rect.height() / 3.0);
    if more_below {
        fade(rect.bottom() - h, rect.bottom(), true);
    }
    if more_above {
        fade(rect.top(), rect.top() + h, false);
    }
}

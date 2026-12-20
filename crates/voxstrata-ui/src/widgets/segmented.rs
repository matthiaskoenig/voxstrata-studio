//! The segmented control: one of a few options, all visible.

use egui::{
    CornerRadius, FontId, Rect, Response, Role, Sense, Shadow, Stroke, StrokeKind, Ui, WidgetInfo,
    vec2,
};

use super::galley;
use crate::tokens::with_alpha;
use crate::{theme, weight};

/// A segmented control over `options`; `selected` is the index of the chosen one. Fills the
/// available width, or `width` when given. Each option is a tab of a tab list (for assistive
/// technology and agents); the arrow keys move the selection from the focused one.
pub fn segmented(
    ui: &mut Ui,
    selected: &mut usize,
    options: &[&str],
    width: Option<f32>,
) -> Response {
    segmented_with(ui, selected, options, width, &[])
}

/// [`segmented`] with options that cannot be chosen: `off` gives why, by option (none: it can).
/// Such an option is drawn faint, says why on hover and is skipped by the arrow keys.
pub fn segmented_with(
    ui: &mut Ui,
    selected: &mut usize,
    options: &[&str],
    width: Option<f32>,
    off: &[Option<&str>],
) -> Response {
    let why = |i: usize| off.get(i).copied().flatten();
    let t = theme(ui.ctx());
    let p = t.palette;
    let width = width.unwrap_or_else(|| ui.available_width());
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, t.sizes.control), Sense::hover());
    let n = options.len().max(1);
    let seg = (rect.width() - 4.0) / n as f32;
    let cell = |i: usize| {
        Rect::from_min_size(
            rect.min + vec2(2.0 + seg * i as f32, 2.0),
            vec2(seg, rect.height() - 4.0),
        )
    };
    let enabled = ui.is_enabled();
    let mut focused = false;
    let mut moved_focus = None;
    for (i, option) in options.iter().enumerate() {
        let id = response.id.with(i);
        let mut tab = ui.interact(cell(i), id, Sense::click());
        let on = i == *selected;
        let can = why(i).is_none();
        tab.widget_info(|| WidgetInfo::selected(Role::Tab, enabled && can, on, *option));
        if let Some(why) = why(i) {
            tab = tab.on_hover_text(why);
        }
        if tab.clicked() && !on && can {
            *selected = i;
            response.mark_changed();
        }
        if tab.gained_focus() {
            // egui keeps the arrows for the tab from its second frame with the focus
            ui.ctx().request_repaint();
        }
        if tab.has_focus() {
            focused = true;
            // left and right move the selection, not the focus
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                )
            });
            let (left, right) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowLeft),
                    i.key_pressed(egui::Key::ArrowRight),
                )
            });
            let to = if left {
                (0..i).rev().find(|&j| why(j).is_none())
            } else if right {
                (i + 1..n).find(|&j| why(j).is_none())
            } else {
                None
            };
            if let Some(to) = to {
                *selected = to;
                moved_focus = Some(response.id.with(to));
                response.mark_changed();
            }
        }
        if tab.hovered() {
            response = response.union(tab.clone());
        }
    }
    if let Some(id) = moved_focus {
        ui.memory_mut(|m| m.request_focus(id));
    }
    let label = options.get(*selected).copied().unwrap_or_default();
    response.widget_info(|| WidgetInfo::selected(Role::TabList, ui.is_enabled(), true, label));

    let painter = ui.painter();
    let radius = t.radii.control;
    let track = if t.is_dark() { p.control } else { p.raised };
    painter.rect(
        rect,
        radius,
        track,
        Stroke::new(1.0, p.line),
        StrokeKind::Inside,
    );
    // the thumb slides to the selection
    let x = ui
        .ctx()
        .animate_value_with_time(response.id, *selected as f32, t.motion.normal);
    let thumb = Rect::from_min_size(
        rect.min + vec2(2.0 + seg * x, 2.0),
        vec2(seg, rect.height() - 4.0),
    );
    let inner = CornerRadius::same(radius.saturating_sub(1));
    painter.add(
        Shadow {
            offset: [0, 1],
            blur: 3,
            spread: 0,
            color: with_alpha(p.shadow, 0.5),
        }
        .as_shape(thumb, inner),
    );
    painter.rect_filled(thumb, inner, if t.is_dark() { p.panel } else { p.control });
    let hover = response.hover_pos();
    for (i, option) in options.iter().enumerate() {
        let c = cell(i);
        let on = i == *selected;
        let hovered = hover.is_some_and(|h| c.contains(h));
        let color = if why(i).is_some() {
            with_alpha(p.muted, 0.45)
        } else if on || hovered {
            p.text
        } else {
            p.muted
        };
        let w = if on { weight::MEDIUM } else { weight::REGULAR };
        let g = galley(ui, option, FontId::proportional(t.text.body), color, w);
        painter.galley(c.center() - g.size() / 2.0, g, color);
    }
    if focused {
        painter.rect_stroke(
            rect.expand(1.0),
            radius + 1,
            Stroke::new(1.0, p.accent),
            StrokeKind::Outside,
        );
    }
    response
}

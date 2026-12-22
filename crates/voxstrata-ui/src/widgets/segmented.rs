//! The segmented control: one of a few options, all visible.

use egui::{
    CornerRadius, FontId, Rect, Response, Role, Sense, Shadow, Stroke, StrokeKind, Ui, WidgetInfo,
    vec2,
};

use super::galley;
use crate::tokens::with_alpha;
use crate::{theme_in, weight};

/// The least room on either side of a segment's label, points.
const SEGMENT_PAD: f32 = 8.0;

/// The least room on either side of a segment's label where the control is cramped (the
/// labels whole and apart), points.
const SEGMENT_MIN_PAD: f32 = 5.0;

/// The least width a segmented control over `options` takes with each label whole and
/// [`SEGMENT_MIN_PAD`] on either side of it, points.
pub fn segmented_width(ui: &Ui, options: &[&str]) -> f32 {
    let t = theme_in(ui);
    4.0 + options
        .iter()
        .map(|o| {
            galley(
                ui,
                o,
                FontId::proportional(t.text.body),
                t.palette.text,
                weight::MEDIUM,
            )
            .size()
            .x + 2.0 * SEGMENT_MIN_PAD
        })
        .sum::<f32>()
}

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
    segmented_mixed(ui, selected, options, width, off, None)
}

/// [`segmented_with`] which may stand for several choices which differ (`mixed`: why): then
/// no option is shown chosen, the control says why (on hover and as its description), and a
/// click on any option (the one `selected` too) chooses it, marking the response changed.
pub fn segmented_mixed(
    ui: &mut Ui,
    selected: &mut usize,
    options: &[&str],
    width: Option<f32>,
    off: &[Option<&str>],
    mixed: Option<&str>,
) -> Response {
    let why = |i: usize| off.get(i).copied().flatten();
    // the option shown chosen: none where the choices differ
    let chosen =
        |selected: usize| (mixed.is_none() && selected < options.len()).then_some(selected);
    let t = theme_in(ui);
    let p = t.palette;
    let width = width.unwrap_or_else(|| ui.available_width());
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, t.sizes.control), Sense::hover());
    let n = options.len().max(1);
    // the segments share the width evenly where each label has room in its share; else each
    // is its label's width and an even share of the rest (the labels kept apart)
    let room = rect.width() - 4.0;
    let texts: Vec<f32> = options
        .iter()
        .map(|o| {
            galley(
                ui,
                o,
                FontId::proportional(t.text.body),
                p.text,
                weight::MEDIUM,
            )
            .size()
            .x
        })
        .collect();
    let even = room / n as f32;
    let widths: Vec<f32> = if texts.iter().all(|w| w + 2.0 * SEGMENT_PAD <= even) {
        vec![even; n]
    } else {
        let rest = (room - texts.iter().sum::<f32>()) / n as f32;
        texts.iter().map(|w| w + rest).collect()
    };
    let starts: Vec<f32> = widths
        .iter()
        .scan(0.0, |x, w| {
            let at = *x;
            *x += w;
            Some(at)
        })
        .collect();
    let cell = |i: usize| {
        Rect::from_min_size(
            rect.min + vec2(2.0 + starts.get(i).copied().unwrap_or(0.0), 2.0),
            vec2(widths.get(i).copied().unwrap_or(even), rect.height() - 4.0),
        )
    };
    let enabled = ui.is_enabled();
    let mut focused = false;
    let mut moved_focus = None;
    for (i, option) in options.iter().enumerate() {
        let id = response.id.with(i);
        let mut tab = ui.interact(cell(i), id, Sense::click());
        let on = chosen(*selected) == Some(i);
        let can = why(i).is_none();
        tab.widget_info(|| WidgetInfo::selected(Role::Tab, enabled && can, on, *option));
        if let Some(why) = why(i) {
            tab = tab.on_hover_text(why);
        } else if let Some(mixed) = mixed {
            tab = tab.on_hover_text(mixed);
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
    let label = chosen(*selected)
        .and_then(|i| options.get(i))
        .copied()
        .unwrap_or_default();
    response.widget_info(|| WidgetInfo::selected(Role::TabList, ui.is_enabled(), true, label));
    if let Some(mixed) = mixed {
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_description(mixed));
    }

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
    // the thumb slides to the selection (none where the choices differ)
    if let Some(chosen) = chosen(*selected) {
        let x = ui
            .ctx()
            .animate_value_with_time(response.id, chosen as f32, t.motion.normal);
        // between the cells it slides from and to
        let (from, to) = (
            cell(x.floor() as usize),
            cell((x.ceil() as usize).min(n - 1)),
        );
        let k = x - x.floor();
        let thumb = Rect::from_min_max(from.min.lerp(to.min, k), from.max.lerp(to.max, k));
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
    }
    let hover = response.hover_pos();
    for (i, option) in options.iter().enumerate() {
        let c = cell(i);
        let on = chosen(*selected) == Some(i);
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

//! Translucent overlays floating over rendered views: titles, view tools, probe readouts, colour
//! bars, scale bars.

use egui::{
    CornerRadius, FontId, Frame, Id, Margin, Rect, Response, Role, Sense, Shadow, Stroke, Ui,
    UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};

use super::galley;
use crate::tokens::with_alpha;
use crate::{theme, theme_in, weight};
use egui::class::HasClasses;

/// Where an overlay sits in its view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    /// Top left.
    TopLeft,
    /// Top right.
    TopRight,
    /// Bottom left.
    BottomLeft,
    /// Bottom right.
    BottomRight,
}

/// How far an overlay sits in from the edges of its view, points.
pub const OVERLAY_INSET: f32 = 8.0;

/// The top left corner of an overlay of `size` in `corner` of `view`.
fn placed(view: Rect, corner: Corner, size: Vec2) -> egui::Pos2 {
    let inset = OVERLAY_INSET;
    match corner {
        Corner::TopLeft => view.min + Vec2::splat(inset),
        Corner::TopRight => pos2(view.right() - inset - size.x, view.top() + inset),
        Corner::BottomLeft => pos2(view.left() + inset, view.bottom() - inset - size.y),
        Corner::BottomRight => view.max - Vec2::splat(inset) - size,
    }
}

/// Where the overlay `id` in `corner` of `view` lies as it was drawn last; none before it was
/// drawn.
pub fn overlay_rect(ctx: &egui::Context, view: Rect, corner: Corner, id: Id) -> Option<Rect> {
    let size: Vec2 = ctx.data(|d| d.get_temp(id))?;
    Some(Rect::from_min_size(placed(view, corner, size), size))
}

/// Draw what `ui` holds for a dark view, in every theme.
fn on_dark(ui: &mut Ui) {
    // overlays sit on dark views in every theme: their text is light, their fields
    // and buttons dark (egui's widgets by these visuals, the kit's by `theme_in`)
    let o = theme(ui.ctx()).on_overlay().palette;
    let v = &mut ui.style_mut().visuals;
    v.dark_mode = true;
    v.override_text_color = Some(o.text);
    v.weak_text_color = Some(o.muted);
    v.extreme_bg_color = o.control;
    v.text_edit_bg_color = Some(o.control);
    v.faint_bg_color = o.raised;
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.fg_stroke.color = o.text;
    }
    for (w, fill, line) in [
        (&mut v.widgets.inactive, o.control, o.line),
        (&mut v.widgets.hovered, o.control_hover, o.muted),
        (&mut v.widgets.active, o.control_hover, o.muted),
        (&mut v.widgets.open, o.control, o.line),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke.color = line;
    }
    v.widgets.noninteractive.bg_stroke.color = o.line;
    let mut styles = ui.style().text_styles.clone();
    for font in styles.values_mut() {
        *font = crate::font_in(ui, font.clone());
    }
    ui.style_mut().text_styles = styles;
}

/// What `content` draws over a view in the space `builder` gives, without an overlay's ground:
/// views are dark in every theme, and its words and buttons are made for that.
pub fn over_view<R>(ui: &mut Ui, builder: UiBuilder, content: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope_builder(builder.with_class(crate::ON_OVERLAY), |ui| {
        on_dark(ui);
        content(ui)
    })
    .inner
}

/// An overlay in `corner` of `view` (the view's rect), [`OVERLAY_INSET`] in from its edges. Its
/// content is laid out left to right.
pub fn overlay<R>(
    ui: &mut Ui,
    view: Rect,
    corner: Corner,
    id: Id,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    laid_out(ui, view, corner, id, Ground::Clear, content)
}

/// [`overlay`] on a ground through which nothing of the view is seen: for a list that lies over a
/// picture with bright or busy parts.
pub fn overlay_opaque<R>(
    ui: &mut Ui,
    view: Rect,
    corner: Corner,
    id: Id,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    laid_out(ui, view, corner, id, Ground::Opaque, content)
}

/// The room of the overlay `id` in `corner` of `view`, which is not drawn: `content` is laid
/// out as [`overlay`] lays it out and its size kept ([`overlay_rect`]), nothing of it is seen
/// or takes the pointer. What keeps its room for the overlay while it is hidden asks here, so
/// that the room is the same whether the overlay was ever drawn or not.
pub fn overlay_room<R>(
    ui: &mut Ui,
    view: Rect,
    corner: Corner,
    id: Id,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    laid_out(ui, view, corner, id, Ground::Unseen, content)
}

/// What an overlay stands on.
#[derive(Clone, Copy, PartialEq)]
enum Ground {
    /// The view is seen through it a little.
    Clear,
    Opaque,
    /// Nothing is drawn: the overlay is laid out alone.
    Unseen,
}

/// [`overlay`] on `ground`.
fn laid_out<R>(
    ui: &mut Ui,
    view: Rect,
    corner: Corner,
    id: Id,
    ground: Ground,
    content: impl FnOnce(&mut Ui) -> R,
) -> R {
    let t = theme(ui.ctx());
    let p = t.palette;
    // the size from the last frame places the overlay; a change asks for one more frame
    let size: Vec2 = ui.ctx().data(|d| d.get_temp(id)).unwrap_or(Vec2::ZERO);
    let min = placed(view, corner, size);
    let max_rect = Rect::from_min_max(min, view.max - Vec2::splat(OVERLAY_INSET));
    let content_builder = UiBuilder::new()
        .max_rect(max_rect)
        .id_salt(id)
        .with_class(crate::ON_OVERLAY);
    let inner = ui.scope_builder(content_builder, |ui| {
        ui.set_clip_rect(view.intersect(ui.clip_rect()));
        if ground == Ground::Unseen {
            ui.set_invisible();
        }
        Frame::new()
            .fill(match ground {
                Ground::Opaque => p.overlay.to_opaque(),
                Ground::Clear | Ground::Unseen => p.overlay,
            })
            .stroke(Stroke::new(1.0, p.overlay_line))
            .corner_radius(CornerRadius::same(t.radii.control))
            .inner_margin(Margin::symmetric(8, 4))
            .shadow(Shadow {
                offset: [0, 4],
                blur: 14,
                spread: 0,
                // (it lies on a view, which is dark in every theme: the shadow of a dark ground,
                // so that the same words stand on the same ground in both themes)
                color: t.on_overlay().palette.shadow,
            })
            .show(ui, |ui| {
                on_dark(ui);
                // an overlay's text is not selected: over a view, the pointer under it is the
                // view's (its probe reads on, a click there is the view's)
                ui.style_mut().interaction.selectable_labels = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    content(ui)
                })
                .inner
            })
    });
    let measured = inner.inner.response.rect.size();
    if (measured - size).length() > 0.5 {
        ui.ctx().data_mut(|d| d.insert_temp(id, measured));
        ui.ctx().request_repaint();
    }
    inner.inner.inner
}

/// The tool row of a view (inside an overlay): one of `modes` is on.
pub fn view_toolbar(ui: &mut Ui, selected: &mut usize, modes: &[&str]) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    let mut changed = false;
    let mut row = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (i, mode) in modes.iter().enumerate() {
                let g = galley(
                    ui,
                    mode,
                    FontId::proportional(t.text.small),
                    p.overlay_text,
                    weight::MEDIUM,
                );
                let (rect, r) = ui.allocate_exact_size(g.size() + vec2(14.0, 6.0), Sense::click());
                r.widget_info(|| {
                    WidgetInfo::selected(Role::Tab, ui.is_enabled(), i == *selected, mode)
                });
                if r.clicked() && i != *selected {
                    *selected = i;
                    changed = true;
                }
                let fill = if i == *selected {
                    with_alpha(egui::Color32::WHITE, 0.14)
                } else if r.hovered() {
                    with_alpha(egui::Color32::WHITE, 0.07)
                } else {
                    egui::Color32::TRANSPARENT
                };
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(t.radii.control - 2), fill);
                let color = if i == *selected {
                    p.overlay_text
                } else {
                    p.overlay_muted
                };
                ui.painter()
                    .galley(rect.center() - g.size() / 2.0, g, color);
            }
        })
        .response;
    if changed {
        row.mark_changed();
    }
    row
}

/// A scale bar of `pixels` length labelled `label` (inside an overlay or bare on a view).
pub fn scale_bar(ui: &mut Ui, pixels: f32, label: &str) -> Response {
    bar(ui, pixels, label, false)
}

/// A scale bar of `pixels` length labelled `label` on an overlay's backing of its own: bare on
/// a view whose picture may be light where it lies (a slide's), where a bare one is lost.
pub fn scale_bar_backed(ui: &mut Ui, pixels: f32, label: &str) -> Response {
    bar(ui, pixels, label, true)
}

/// A scale bar ([`scale_bar`]), `backed` on an overlay's backing ([`scale_bar_backed`]).
fn bar(ui: &mut Ui, pixels: f32, label: &str, backed: bool) -> Response {
    over_view(ui, UiBuilder::new(), |ui| {
        bar_over(ui, pixels, label, backed)
    })
}

/// What [`bar`] draws, over a view.
fn bar_over(ui: &mut Ui, pixels: f32, label: &str, backed: bool) -> Response {
    let t = theme_in(ui);
    let p = t.palette;
    let g = galley(
        ui,
        label,
        FontId::monospace(t.text.small),
        p.overlay_text,
        weight::REGULAR,
    );
    let (rect, response) = ui.allocate_exact_size(
        vec2(pixels.max(g.size().x), g.size().y + 6.0),
        Sense::hover(),
    );
    if backed {
        // as the overlays are: their fill and hairline, a margin around the label and the line
        // (the label's line has room above its glyphs: less margin above than below the bar)
        let half = pixels.max(g.size().x) / 2.0 + 6.0;
        let back = Rect::from_min_max(
            pos2(rect.center().x - half, rect.top() - 2.0),
            pos2(rect.center().x + half, rect.bottom() + 5.0),
        );
        ui.painter().rect(
            back,
            CornerRadius::same(t.radii.control),
            p.overlay,
            Stroke::new(1.0, p.overlay_line),
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().galley(
        pos2(rect.center().x - g.size().x / 2.0, rect.top()),
        g,
        p.overlay_text,
    );
    let y = rect.bottom() - 1.0;
    let x0 = rect.center().x - pixels / 2.0;
    ui.painter().line_segment(
        [pos2(x0, y), pos2(x0 + pixels, y)],
        Stroke::new(2.0, p.overlay_text),
    );
    response
}

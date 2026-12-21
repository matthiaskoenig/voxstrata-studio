//! Colour maps as bars: the picker preview in the inspector and the colour bar over a view.

use egui::{
    Color32, CornerRadius, FontId, Mesh, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::galley;
use crate::tokens::with_alpha;
use crate::{theme_in, weight};

/// Paint the colour map `sample` (t in 0..1 to a colour) across `rect` with rounded ends.
fn paint_ramp(ui: &Ui, rect: Rect, radius: u8, sample: &dyn Fn(f32) -> Color32) {
    // columns of a triangle strip: fine near the rounded ends, every few pixels between
    let r = f32::from(radius)
        .min(rect.height() / 2.0)
        .min(rect.width() / 2.0);
    let mut xs: Vec<f32> = Vec::new();
    let ends = 5;
    for i in 0..=ends {
        xs.push(r * i as f32 / ends as f32);
    }
    let inner = ((rect.width() - 2.0 * r) / 6.0).ceil().max(1.0) as usize;
    for i in 1..inner {
        xs.push(r + (rect.width() - 2.0 * r) * i as f32 / inner as f32);
    }
    for i in (0..=ends).rev() {
        xs.push(rect.width() - r * i as f32 / ends as f32);
    }
    let mut mesh = Mesh::default();
    for (i, &dx) in xs.iter().enumerate() {
        // how far the corner arc cuts in at this column
        let edge = dx.min(rect.width() - dx);
        let inset = if edge < r {
            r - (r * r - (r - edge) * (r - edge)).max(0.0).sqrt()
        } else {
            0.0
        };
        let c = sample((dx / rect.width()).clamp(0.0, 1.0));
        let x = rect.left() + dx;
        mesh.colored_vertex(pos2(x, rect.top() + inset), c);
        mesh.colored_vertex(pos2(x, rect.bottom() - inset), c);
        if i > 0 {
            let k = 2 * i as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k + 1, k);
        }
    }
    ui.painter().add(mesh);
}

/// A colour map bar filling the available width at `height`, clickable (opens a picker).
pub fn colormap_bar(ui: &mut Ui, height: f32, sample: &dyn Fn(f32) -> Color32) -> Response {
    let t = theme_in(ui);
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    paint_ramp(ui, rect, t.radii.control, sample);
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id, response.hovered(), t.motion.fast);
    let stroke = with_alpha(Color32::WHITE, 0.12 + 0.2 * hover);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(t.radii.control - 1),
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    response
}

/// The colour bar drawn over a view: the ramp, its range and the quantity with unit.
pub struct Colorbar<'a> {
    /// The colour map.
    pub sample: &'a dyn Fn(f32) -> Color32,
    /// The values at the ends.
    pub range: [f32; 2],
    /// The quantity and unit ("ged [mM]"); empty for a bare bar.
    pub label: &'a str,
    /// Width of the bar.
    pub width: f32,
}

impl Colorbar<'_> {
    /// The galleys of its range and its label (none: a bare bar).
    fn labels(&self, ui: &Ui) -> Option<[std::sync::Arc<egui::Galley>; 3]> {
        if self.label.is_empty() {
            return None;
        }
        let t = theme_in(ui);
        let p = t.palette;
        let font = FontId::monospace(t.text.caption);
        let lo = galley(
            ui,
            &format_value(self.range[0]),
            font.clone(),
            p.overlay_text,
            weight::REGULAR,
        );
        let hi = galley(
            ui,
            &format_value(self.range[1]),
            font,
            p.overlay_text,
            weight::REGULAR,
        );
        let mid = galley(
            ui,
            self.label,
            FontId::proportional(t.text.caption),
            p.overlay_muted,
            weight::REGULAR,
        );
        Some([lo, mid, hi])
    }

    /// How wide it is drawn: as wide as asked, or as its range and its label need side by
    /// side, the label centred clear of the ends, where they need more.
    pub fn drawn_width(&self, ui: &Ui) -> f32 {
        self.labels(ui).map_or(self.width, |[lo, mid, hi]| {
            let side = lo.size().x.max(hi.size().x) + LABEL_GAP;
            self.width.max(mid.size().x + 2.0 * side)
        })
    }

    /// Draw it (inside an overlay), [`Colorbar::drawn_width`] wide.
    pub fn show(&self, ui: &mut Ui) -> Response {
        let t = theme_in(ui);
        let p = t.palette;
        let width = self.drawn_width(ui);
        let labels = self.labels(ui);
        let height = if labels.is_some() {
            8.0 + 4.0 + 12.0
        } else {
            8.0
        };
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), 8.0));
        paint_ramp(ui, bar, 3, self.sample);
        ui.painter().rect_stroke(
            bar,
            CornerRadius::same(2),
            Stroke::new(1.0, with_alpha(Color32::WHITE, 0.1)),
            StrokeKind::Inside,
        );
        if let Some([lo, mid, hi]) = labels {
            let y = bar.bottom() + 3.0;
            let painter = ui.painter();
            painter.galley(pos2(rect.left(), y), lo, p.overlay_text);
            painter.galley(pos2(rect.right() - hi.size().x, y), hi, p.overlay_text);
            painter.galley(
                pos2(rect.center().x - mid.size().x / 2.0, y),
                mid,
                p.overlay_muted,
            );
        }
        response
    }
}

/// The least space between a colour bar's label and the values at its ends.
const LABEL_GAP: f32 = 8.0;

/// A value for a scale: few digits, no trailing zeros.
pub fn format_value(v: f32) -> String {
    let a = v.abs();
    if a == 0.0 {
        "0".to_owned()
    } else if !(1e-3..1e5).contains(&a) {
        format!("{v:.1e}")
    } else {
        let decimals = (2 - a.log10().floor() as i32).clamp(0, 3) as usize;
        let s = format!("{v:.decimals$}");
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s
        }
    }
}

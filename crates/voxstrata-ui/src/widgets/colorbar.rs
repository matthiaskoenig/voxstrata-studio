//! Colour maps as bars: the picker preview in the inspector and the colour bar over a view.

use egui::{
    Color32, CornerRadius, FontId, Mesh, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};

use super::galley;
use crate::tokens::with_alpha;
use crate::{font_in, theme_in, weight};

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

/// The colour bar of a view's values: the ramp, the values at its ends (and in a log scale the
/// decades between them, as many as keep apart), the quantity with unit (`log` said where the
/// scale is), and the iso levels marked across the ramp. Drawn over a view (an overlay) or in a
/// side panel, in the colours of what it sits on.
pub struct Colorbar<'a> {
    /// The colour map.
    pub sample: &'a dyn Fn(f32) -> Color32,
    /// The values at the ends.
    pub range: [f32; 2],
    /// The quantity and unit ("ged [mM]"); empty for a bare bar.
    pub label: &'a str,
    /// Width of the bar.
    pub width: f32,
    /// A log scale: the colours run evenly per decade, the decades are ticked.
    pub log: bool,
    /// The values marked across the ramp (the iso levels; none outside the range).
    pub marks: &'a [f32],
}

/// A value labelled under a colour bar: the value, its text and where its label lies, from the
/// bar's top left corner.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorbarTick {
    /// The value.
    pub value: f32,
    /// Its text.
    pub text: String,
    /// Where its label lies, from the bar's top left corner.
    pub rect: Rect,
}

/// How a colour bar is laid out: its width, the values labelled, its note and where its marks
/// fall (from its left end).
#[derive(Clone, Debug, PartialEq)]
pub struct ColorbarLayout {
    /// Its width.
    pub width: f32,
    /// Its height, the labels included.
    pub height: f32,
    /// The values labelled, the ends first.
    pub ticks: Vec<ColorbarTick>,
    /// The quantity and unit, and `log` where the scale is.
    pub note: String,
    /// Where the note lies, from the bar's top left corner.
    pub note_rect: Rect,
    /// Where each mark within the range falls, from the bar's left end.
    pub marks: Vec<f32>,
}

/// The height of the ramp of a colour bar, points.
const RAMP: f32 = 8.0;

impl Colorbar<'_> {
    /// Where value `v` falls along a bar `width` wide, from its left end (none: outside the
    /// range, or not on a log scale's).
    fn x_of(&self, v: f32, width: f32) -> Option<f32> {
        let [lo, hi] = self.range;
        let t = if self.log {
            if lo <= 0.0 || hi <= lo || v <= 0.0 {
                return None;
            }
            (v / lo).ln() / (hi / lo).ln()
        } else if hi > lo {
            (v - lo) / (hi - lo)
        } else {
            return None;
        };
        (-1e-4..=1.0 + 1e-4)
            .contains(&t)
            .then(|| width * t.clamp(0.0, 1.0))
    }

    /// The note under the bar: the quantity and unit, and `log` where the scale is.
    pub fn note(&self) -> String {
        match (self.log, self.label.is_empty()) {
            (true, true) => "log".to_owned(),
            (true, false) => format!("{} \u{00b7} log", self.label),
            (false, _) => self.label.to_owned(),
        }
    }

    /// How it is laid out in `ui`: the ends labelled at its ends, a log scale's decades between
    /// them where their labels keep [`LABEL_GAP`] apart, on a row of their own above the note
    /// (a linear scale's note between its ends where it fits there, its units alone where they
    /// alone do, else on a row of its own too).
    pub fn layout(&self, ui: &Ui) -> ColorbarLayout {
        let t = theme_in(ui);
        let p = t.palette;
        let font = FontId::monospace(t.text.caption);
        let size = |text: &str, font: FontId| {
            let font = font_in(ui, font);
            ui.fonts_mut(|f| f.layout_no_wrap(text.to_owned(), font, p.text))
                .size()
        };
        let bare = self.label.is_empty() && !self.log;
        let marks = |width: f32| {
            self.marks
                .iter()
                .filter_map(|&m| self.x_of(m, width))
                .collect::<Vec<_>>()
        };
        if bare {
            return ColorbarLayout {
                width: self.width,
                height: RAMP,
                ticks: Vec::new(),
                note: String::new(),
                note_rect: Rect::NOTHING,
                marks: marks(self.width),
            };
        }
        let [lo, hi] = self.range;
        let (lo_text, hi_text) = (format_value(lo), format_value(hi));
        let (lo_size, hi_size) = (size(&lo_text, font.clone()), size(&hi_text, font.clone()));
        let side = lo_size.x.max(hi_size.x) + LABEL_GAP;
        let note_font = FontId::proportional(t.text.caption);
        // the note between the ends where the bar is wide enough for it; a bar too narrow for
        // it notes its units alone there (`[mM]`, the panel's title names the quantity) where
        // they fit, else the whole note on a row of its own under the ends (as a log scale's
        // always is, its decades taking the row)
        let mut note = self.note();
        let mut note_size = size(&note, note_font.clone());
        if !self.log
            && self.width < note_size.x + 2.0 * side
            && let Some(units) = units_of(self.label)
        {
            let units_size = size(units, note_font.clone());
            if self.width >= units_size.x + 2.0 * side {
                note = units.to_owned();
                note_size = units_size;
            }
        }
        let y = RAMP + 3.0;
        let row = lo_size.y.max(hi_size.y);
        let stacked = self.log || self.width < note_size.x + 2.0 * side;
        let width = if stacked {
            // the ends and, under them, the note
            self.width
                .max(note_size.x)
                .max(lo_size.x + hi_size.x + LABEL_GAP)
        } else {
            self.width.max(note_size.x + 2.0 * side)
        };
        let mut ticks = vec![
            ColorbarTick {
                value: lo,
                text: lo_text,
                rect: Rect::from_min_size(pos2(0.0, y), lo_size),
            },
            ColorbarTick {
                value: hi,
                text: hi_text,
                rect: Rect::from_min_size(pos2(width - hi_size.x, y), hi_size),
            },
        ];
        let note_rect = if stacked {
            for decade in decades(lo, hi).into_iter().filter(|_| self.log) {
                let Some(x) = self.x_of(decade, width) else {
                    continue;
                };
                let text = format_value(decade);
                let s = size(&text, font.clone());
                let rect = Rect::from_min_size(pos2((x - s.x / 2.0).clamp(0.0, width - s.x), y), s);
                let apart = ticks.iter().all(|k| {
                    rect.left() >= k.rect.right() + LABEL_GAP
                        || rect.right() + LABEL_GAP <= k.rect.left()
                });
                if apart {
                    ticks.push(ColorbarTick {
                        value: decade,
                        text,
                        rect,
                    });
                }
            }
            Rect::from_min_size(pos2((width - note_size.x) / 2.0, y + row + 2.0), note_size)
        } else {
            Rect::from_min_size(pos2((width - note_size.x) / 2.0, y), note_size)
        };
        ColorbarLayout {
            width,
            height: note_rect.bottom().max(y + row),
            ticks,
            note,
            note_rect,
            marks: marks(width),
        }
    }

    /// How wide it is drawn: as wide as asked, or as its labels and its note need where they
    /// need more.
    pub fn drawn_width(&self, ui: &Ui) -> f32 {
        self.layout(ui).width
    }

    /// Draw it, [`Colorbar::drawn_width`] wide.
    pub fn show(&self, ui: &mut Ui) -> Response {
        let t = theme_in(ui);
        let p = t.palette;
        let layout = self.layout(ui);
        let (rect, response) =
            ui.allocate_exact_size(vec2(layout.width, layout.height), Sense::hover());
        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), RAMP));
        paint_ramp(ui, bar, 3, self.sample);
        // its edge: light on a dark view, the line of a light panel
        let edge = if t.is_dark() {
            with_alpha(Color32::WHITE, 0.1)
        } else {
            p.line
        };
        ui.painter().rect_stroke(
            bar,
            CornerRadius::same(2),
            Stroke::new(1.0, edge),
            StrokeKind::Inside,
        );
        let painter = ui.painter();
        let font = FontId::monospace(t.text.caption);
        for (k, tick) in layout.ticks.iter().enumerate() {
            // a decade's tick under the ramp (the ends are the ramp's own)
            if k >= 2
                && let Some(x) = self.x_of(tick.value, layout.width)
            {
                painter.vline(
                    rect.left() + x,
                    bar.bottom()..=bar.bottom() + 2.0,
                    Stroke::new(1.0, p.muted),
                );
            }
            let g = galley(ui, &tick.text, font.clone(), p.text, weight::REGULAR);
            painter.galley(rect.min + tick.rect.min.to_vec2(), g, p.text);
        }
        if !layout.note.is_empty() {
            let g = galley(
                ui,
                &layout.note,
                FontId::proportional(t.text.caption),
                p.muted,
                weight::REGULAR,
            );
            painter.galley(rect.min + layout.note_rect.min.to_vec2(), g, p.muted);
        }
        // the marks: a light line with a dark edge, readable on any colour of the ramp
        for &x in &layout.marks {
            let x = (rect.left() + x).clamp(bar.left() + 1.0, bar.right() - 1.0);
            let span = bar.top() - 2.0..=bar.bottom() + 2.0;
            painter.vline(
                x,
                span.clone(),
                Stroke::new(3.0, Color32::from_black_alpha(200)),
            );
            painter.vline(x, span, Stroke::new(1.0, Color32::WHITE));
        }
        response
    }
}

/// The units a label ends in, bracketed (`[mM]` of `glucose [mM]`); none where it has none.
fn units_of(label: &str) -> Option<&str> {
    let start = label.rfind(" [")?;
    label.ends_with(']').then(|| &label[start + 1..])
}

/// The decades strictly between `lo` and `hi` (both above 0), ascending.
fn decades(lo: f32, hi: f32) -> Vec<f32> {
    if lo <= 0.0 || hi <= lo || !lo.is_finite() || !hi.is_finite() {
        return Vec::new();
    }
    let first = lo.log10().floor() as i32 + 1;
    let last = hi.log10().ceil() as i32 - 1;
    (first..=last)
        .map(|k| 10f32.powi(k))
        .filter(|&d| d > lo * (1.0 + 1e-5) && d < hi * (1.0 - 1e-5))
        .collect()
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

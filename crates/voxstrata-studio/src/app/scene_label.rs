//! The names over the scene: that of the part under the pointer, and that of the part selected,
//! which stands beside what it names with a line to it.

use egui::{Pos2, Rect, Sense, Stroke, Ui, Vec2, vec2};
use voxstrata_ui::tokens::MARK_HALO;
use voxstrata_ui::widgets::form::one_line;
use voxstrata_ui::{font_in, theme_in};

/// The room between a name and what it does not cover, points.
const GAP: f32 = 5.0;

/// The room between a name and its point on a face it names, which has the colour of the line to it:
/// enough for that line to be seen as one, points.
const LEAD: f32 = 18.0;

/// How far a name stands from what it names at most, and the steps in which a place is looked
/// for, points.
const FAR: f32 = 220.0;
const STEP: f32 = 7.0;

/// The directions a place is looked for in.
const DIRECTIONS: usize = 24;

/// The most lines a place is tried against: of more, every so many-th is.
const MAX_LINES: usize = 4000;

/// What is drawn around a name, on the screen.
#[derive(Default)]
pub(super) struct Around {
    /// The lines.
    pub(super) lines: Vec<[Pos2; 2]>,
    /// The side named (each convex).
    pub(super) named: Vec<[Pos2; 4]>,
    /// The other sides in front.
    pub(super) sides: Vec<[Pos2; 4]>,
    /// What else stands there: the overlays, the handles, the letters of the axes.
    pub(super) taken: Vec<Rect>,
    /// Whether the point named lies on a face in the colour of what is selected.
    pub(super) on_faces: bool,
}

/// Whether the line from `a` to `b` is within `rect` somewhere.
fn crosses(rect: Rect, [a, b]: [Pos2; 2]) -> bool {
    let (mut from, mut to) = (0.0f32, 1.0f32);
    for k in 0..2 {
        let along = b[k] - a[k];
        let ends = [rect.min[k] - a[k], rect.max[k] - a[k]];
        if along.abs() < 1e-6 {
            if ends[0] > 0.0 || ends[1] < 0.0 {
                return false;
            }
        } else {
            let (p, q) = (ends[0] / along, ends[1] / along);
            (from, to) = (from.max(p.min(q)), to.min(p.max(q)));
        }
    }
    from <= to
}

/// Whether `side` covers something of `rect`.
fn covers(rect: Rect, side: &[Pos2; 4]) -> bool {
    let edges = (0..4).map(|i| [side[i], side[(i + 1) % 4]]);
    let turn = |[a, b]: [Pos2; 2]| {
        let (u, v) = (b - a, rect.center() - a);
        u.x * v.y - u.y * v.x
    };
    edges.clone().any(|edge| crosses(rect, edge))
        || edges.clone().all(|edge| turn(edge) > 0.0)
        || edges.clone().all(|edge| turn(edge) < 0.0)
}

/// Where a name of `size` stands beside `anchor`: the nearest place in `room`, `away` from it
/// first, that covers no line and nothing else of `around`; at best none of its sides either, else
/// not the one named. None where there is no such place.
fn place(size: Vec2, anchor: Pos2, away: Vec2, room: Rect, around: &Around) -> Option<Rect> {
    let reach = Rect::from_center_size(anchor, 2.0 * (Vec2::splat(FAR) + size));
    let near = |line: &&[Pos2; 2]| crosses(reach, **line);
    let lines: Vec<[Pos2; 2]> = around.lines.iter().filter(near).copied().collect();
    let every = lines.len() / MAX_LINES + 1;
    let first = away.angle();
    // (the nearest direction to the one asked for first, on its two sides in turn)
    let turns = (0..DIRECTIONS).map(|i| {
        let steps = i.div_ceil(2) as f32;
        let turn = if i % 2 == 0 { steps } else { -steps };
        Vec2::angled(first + turn * std::f32::consts::TAU / DIRECTIONS as f32)
    });
    let turns: Vec<Vec2> = turns.collect();
    let places = (1..=(FAR / STEP) as usize).flat_map(|step| {
        turns.iter().map(move |to| {
            let off = *to * (step as f32 * STEP) + *to * size * 0.5;
            Rect::from_center_size(anchor + off, size)
        })
    });
    let lead = if around.on_faces { LEAD } else { GAP };
    let is_free = |place: &Rect, beside_all: bool| {
        let wide = place.expand(GAP);
        room.contains_rect(*place)
            && !place.expand(lead).contains(anchor)
            && !around.taken.iter().any(|taken| wide.intersects(*taken))
            && !around.named.iter().any(|side| covers(wide, side))
            && !(beside_all && around.sides.iter().any(|side| covers(wide, side)))
            && !lines.iter().step_by(every).any(|line| crosses(wide, *line))
    };
    let mut places = places.collect::<Vec<_>>().into_iter();
    let mut again = places.clone();
    places
        .find(|place| is_free(place, true))
        .or_else(|| again.find(|place| is_free(place, false)))
}

/// Draws the `name` of the part selected beside `anchor`, a point of it, `away` from there at best,
/// with a line to it; where it stands. Where all is taken it stands on it.
pub(super) fn beside(
    ui: &mut Ui,
    rect: Rect,
    (anchor, away): (Pos2, Vec2),
    name: &str,
    around: &Around,
) -> Rect {
    let accent = theme_in(ui).palette.accent;
    let galley = galley(ui, rect, name);
    let size = galley.size() + PADDING * 2.0;
    let room = rect.shrink(4.0);
    let place = match place(size, anchor, away, room, around) {
        Some(place) => {
            // (from within the name, which is drawn over its start: not from its round corner)
            let from = place.shrink(8.0).clamp(anchor);
            let line = [from, anchor];
            let painter = ui.painter();
            painter.line_segment(line, Stroke::new(3.0, MARK_HALO));
            painter.line_segment(line, Stroke::new(1.0, accent));
            if around.on_faces {
                painter.circle_filled(anchor, 4.0, MARK_HALO);
            }
            painter.circle_filled(anchor, 2.5, accent);
            place
        }
        None => within(room, anchor - vec2(size.x * 0.5, size.y + 8.0), size),
    };
    paint(ui, place, galley, name, true);
    place
}

/// Draws the `name` of what is under the pointer over `at`.
pub(super) fn over(ui: &mut Ui, rect: Rect, at: Pos2, name: &str) {
    let galley = galley(ui, rect, name);
    let size = galley.size() + PADDING * 2.0;
    let place = within(
        rect.shrink(4.0),
        at - vec2(size.x * 0.5, size.y + 8.0),
        size,
    );
    paint(ui, place, galley, name, false);
}

/// The room around a name in its box.
const PADDING: Vec2 = vec2(6.0, 3.0);

fn within(room: Rect, min: Pos2, size: Vec2) -> Rect {
    Rect::from_min_size(min.min(room.max - size).max(room.min), size)
}

fn galley(ui: &Ui, rect: Rect, name: &str) -> std::sync::Arc<egui::Galley> {
    let t = theme_in(ui);
    let font = font_in(ui, egui::FontId::proportional(t.text.body));
    // (a tag may be of any length)
    let name = one_line(name).into_owned();
    let mut job = egui::text::LayoutJob::simple_singleline(name, font, t.palette.overlay_text);
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 40.0).max(20.0));
    ui.painter().layout_job(job)
}

fn paint(
    ui: &mut Ui,
    place: Rect,
    galley: std::sync::Arc<egui::Galley>,
    name: &str,
    selected: bool,
) {
    let p = theme_in(ui).palette;
    ui.painter().rect_filled(place, 4.0, p.overlay.to_opaque());
    if selected {
        let line = Stroke::new(1.0, p.accent);
        let kind = egui::StrokeKind::Inside;
        ui.painter().rect_stroke(place, 4.0, line, kind);
    }
    ui.painter()
        .galley(place.min + PADDING, galley, p.overlay_text);
    let id = ui.scope_id().with(("scene-tag", selected));
    let label = ui.interact(place, id, Sense::empty());
    let name = one_line(name);
    label.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &*name));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    const ROOM: Rect = Rect {
        min: Pos2::ZERO,
        max: pos2(400.0, 300.0),
    };

    #[test]
    fn a_name_stands_beside_what_is_drawn() {
        let square = [
            pos2(150.0, 100.0),
            pos2(250.0, 100.0),
            pos2(250.0, 200.0),
            pos2(150.0, 200.0),
        ];
        let lines = (0..4).map(|i| [square[i], square[(i + 1) % 4]]).collect();
        let mut around = Around {
            lines,
            named: vec![square],
            ..Around::default()
        };
        let size = vec2(60.0, 20.0);
        let middle = pos2(200.0, 150.0);
        let to = |away: Vec2, around: &Around| place(size, middle, away, ROOM, around);
        let above = to(vec2(0.0, -1.0), &around).unwrap();
        assert!(above.bottom() < 100.0 && above.bottom() > 80.0, "{above:?}");
        assert!((above.center().x - 200.0).abs() < 1.0);
        let left = to(vec2(-1.0, 0.0), &around).unwrap();
        assert!(left.right() < 150.0 && left.right() > 130.0, "{left:?}");
        // on a face of its own colour there is room to see the line to it
        let faces = Around {
            on_faces: true,
            ..Around::default()
        };
        let there = to(vec2(0.0, -1.0), &faces).unwrap();
        assert!(there.distance_to_pos(middle) >= LEAD, "{there:?}");
        // where something else stands it goes around it
        around.taken.push(above);
        let other = to(vec2(0.0, -1.0), &around).unwrap();
        assert!(!other.intersects(above) && !covers(other, &square));
        // and where there is no room, nowhere
        around.taken.push(ROOM);
        assert_eq!(to(vec2(0.0, -1.0), &around), None);
    }

    #[test]
    fn a_line_crosses_a_box_it_has_no_end_in() {
        let rect = Rect::from_min_max(pos2(10.0, 10.0), pos2(20.0, 20.0));
        assert!(crosses(rect, [pos2(0.0, 15.0), pos2(30.0, 15.0)]));
        assert!(crosses(rect, [pos2(12.0, 12.0), pos2(13.0, 13.0)]));
        assert!(!crosses(rect, [pos2(0.0, 15.0), pos2(9.0, 15.0)]));
        assert!(!crosses(rect, [pos2(0.0, 15.0), pos2(15.0, 0.0)]));
        assert!(!crosses(rect, [pos2(5.0, 0.0), pos2(5.0, 30.0)]));
    }
}

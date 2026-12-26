//! A list that scrolls, of which only what is in sight is laid out, and which the keyboard uses as
//! if all of it was.
//!
//! What egui does with the focus rests on what is laid out: Tab gives it to the widget laid out
//! next, and a widget that is not laid out loses it. So the ends of the list are laid out as well,
//! where the focus comes in, and so are the row that has it and those beside it. A row's id is made
//! of what it is and of no count: it is the same row whatever is laid out before it.

use std::collections::BTreeSet;

use egui::{Id, Key, Modifiers, Rangef, Rect, Response, Ui};
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::{SCROLL_FADE, scroll_bar_room, scroll_fades};

/// Between two rows, points.
const GAP: f32 = 2.0;

/// How many rows are laid out on each side of the one that has the focus. (Shift and Tab give it to
/// the row before in the next pass, in which they may be pressed again.)
const BESIDE: usize = 2;

/// How high the rows are.
pub(super) enum Heights<'a> {
    /// All as high as this.
    Even(f32),
    /// Each as it turns out when it is laid out: where each row starts and, last, where the list
    /// ends. All are laid out once to fill it, where it is not of as many.
    Measured(&'a mut Vec<f32>),
}

impl Heights<'_> {
    /// Whether they are known of `count` rows.
    fn known(&self, count: usize) -> bool {
        match self {
            Heights::Even(_) => true,
            Heights::Measured(starts) => starts.len() == count + 1,
        }
    }

    /// Where the row `i` is, from the top of the list.
    fn span(&self, i: usize) -> Rangef {
        match self {
            Heights::Even(height) => {
                let start = i as f32 * (height + GAP);
                Rangef::new(start, start + height)
            }
            Heights::Measured(starts) => Rangef::new(starts[i], starts[i + 1] - GAP),
        }
    }

    /// The row at `y`, or the one nearest to it, of `count` (at least one).
    fn at(&self, y: f32, count: usize) -> usize {
        let i = match self {
            Heights::Even(height) => (y / (height + GAP)).max(0.0) as usize,
            Heights::Measured(starts) => starts.partition_point(|s| *s <= y).saturating_sub(1),
        };
        i.min(count - 1)
    }
}

/// A row that was laid out.
pub(super) struct Row {
    /// The row itself, which the keys lead to.
    pub(super) row: Response,
    /// What stands beside it: it is no row of its own.
    pub(super) beside: Option<Response>,
}

impl Row {
    /// Whether the row has the focus, or what is beside it. (Also while the window has not.)
    fn focused(&self, ui: &Ui) -> bool {
        let focused = ui.memory(|m| m.focused());
        let beside = self.beside.as_ref();
        focused.is_some_and(|id| id == self.row.id || beside.is_some_and(|b| b.id == id))
    }

    fn gained(&self) -> bool {
        self.row.gained_focus() || self.beside.as_ref().is_some_and(Response::gained_focus)
    }
}

/// What a list keeps from one pass to the next.
#[derive(Clone, Copy, Default)]
struct Kept {
    /// The row that has the focus, by its number and its id.
    focused: Option<(usize, Id)>,
    /// The row that gets it once it is laid out.
    next: Option<usize>,
}

/// Draws a list of `count` rows, which is `id` among what is beside it.
///
/// `key` is what a row is, by its number: no two are the same. The row `show` is scrolled into
/// sight. The arrows, Home, End and the page keys lead from the row that has the focus to another.
pub(super) fn list<K: egui::AsIdSalt>(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    count: usize,
    mut heights: Heights<'_>,
    show: Option<usize>,
    key: impl Fn(usize) -> K,
    mut draw: impl FnMut(&mut Ui, usize) -> Row,
) {
    let area = egui::ScrollArea::vertical()
        .id_salt(&id)
        .auto_shrink([false, false]);
    let id = ui.scope_id().with(id);
    let row_id = |i: usize| id.with(key(i));
    let mut kept: Kept = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    // (rows may have come or gone before it)
    kept.focused = kept.focused.and_then(|(i, was)| {
        let same = |i: &usize| row_id(*i) == was;
        let i = Some(i).filter(|i| *i < count && same(i));
        Some((i.or_else(|| (0..count).find(same))?, was))
    });
    let shown = area.show_viewport(ui, |ui, view| {
        if count == 0 {
            return;
        }
        let mut room = ui.max_rect();
        room.max.x -= scroll_bar_room(ui);
        let known = heights.known(count);
        let mut due = BTreeSet::new();
        if known {
            ui.set_height(heights.span(count - 1).max);
            let mut around = |from: usize, to: usize, more: usize| {
                due.extend(from.saturating_sub(more)..(to + more + 1).min(count));
            };
            around(0, 0, 1);
            around(count - 1, count - 1, 1);
            around(
                heights.at(view.min.y, count),
                heights.at(view.max.y, count),
                1,
            );
            for i in [kept.focused.map(|(i, _)| i), kept.next, show] {
                if let Some(i) = i.filter(|i| *i < count) {
                    around(i, i, BESIDE);
                }
            }
        } else {
            due.extend(0..count);
        }
        let mut measured = vec![0.0];
        let mut rows: Vec<(usize, Row)> = Vec::new();
        for i in due {
            let span = match known {
                true => heights.span(i),
                false => Rangef::new(measured[i], f32::INFINITY),
            };
            let y = Rangef::new(room.top() + span.min, room.top() + span.max);
            let place = egui::UiBuilder::new()
                .scope_id(row_id(i))
                .max_rect(Rect::from_x_y_ranges(room.x_range(), y));
            let row = ui.scope_builder(place, |ui| draw(ui, i)).inner;
            if !known {
                measured.push(measured[i] + row.row.rect.height() + GAP);
            }
            rows.push((i, row));
        }
        if !known && let Heights::Measured(starts) = &mut heights {
            **starts = measured;
        }
        follow(ui, view.height(), count, &heights, &rows, &mut kept);
        let focused = rows.iter().find(|(_, row)| row.focused(ui));
        kept.focused = focused.map(|(i, _)| (*i, row_id(*i)));
        if let Some((_, row)) = rows.iter().find(|(i, _)| Some(*i) == show) {
            scroll_to(ui, &row.row);
        }
    });
    ui.data_mut(|d| d.insert_temp(id, kept));
    scroll_fades(ui, &shown, theme_in(ui).palette.panel);
}

/// Scrolls `row` into sight, clear of the edge that fades.
fn scroll_to(ui: &Ui, row: &Response) {
    ui.scroll_to_rect(row.rect.expand2(egui::vec2(0.0, SCROLL_FADE)), None);
}

/// Gives the focus on as the keys say, from the row of `rows` that has it, and scrolls to the one
/// that gets it. `page` is the height in sight.
fn follow(
    ui: &Ui,
    page: f32,
    count: usize,
    heights: &Heights<'_>,
    rows: &[(usize, Row)],
    kept: &mut Kept,
) {
    let drawn = |i: usize| rows.iter().find(|(of, _)| *of == i).map(|(_, row)| row);
    let give = |row: &Row| {
        row.row.request_focus();
        scroll_to(ui, &row.row);
    };
    let mut at = rows.iter().find(|(_, row)| row.focused(ui));
    if let Some(next) = kept.next.take() {
        at = rows.iter().find(|(i, _)| *i == next).or(at);
        if let Some((_, row)) = at {
            give(row);
        }
    }
    let Some((at, row)) = at else {
        return;
    };
    if row.gained() {
        scroll_to(ui, &row.row);
    }
    let last = count - 1;
    let mut to = *at;
    let mut asked = false;
    for key in [
        Key::ArrowUp,
        Key::ArrowDown,
        Key::PageUp,
        Key::PageDown,
        Key::Home,
        Key::End,
    ] {
        for _ in 0..ui.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, key)) {
            asked = true;
            let Rangef { min, max } = heights.span(to);
            to = match key {
                Key::ArrowUp => to.saturating_sub(1),
                Key::ArrowDown => to + 1,
                Key::PageUp => heights.at(max - page, count).min(to.saturating_sub(1)),
                Key::PageDown => heights.at(min + page, count).max(to + 1),
                Key::Home => 0,
                _ => last,
            }
            .min(last);
        }
    }
    if !asked {
        return;
    }
    // (egui's own move, which goes to what is nearest, is not made on top of this one)
    ui.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    match drawn(to) {
        Some(row) => give(row),
        None => {
            kept.next = Some(to);
            ui.ctx().request_repaint();
        }
    }
}

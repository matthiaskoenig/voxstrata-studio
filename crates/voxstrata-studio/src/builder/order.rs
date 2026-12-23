//! The order of the points of a map's table. A table is sorted by its first values, but not while
//! one is being typed: what was typed is noted ([`Typed`]) and the table is sorted once the point
//! is left, or before anything that would let the study go as it is: a save, another section or
//! mode, or an edit elsewhere. Undo sorts nothing.

use std::cmp::Ordering;

use egui::Context;
use serde_json::Value;
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_ui::widgets::form::FormEdit;

use super::Builder;
use super::editors::is_points;
use super::inspect::command;

/// A point whose first value was typed, in a table that is not sorted for it yet.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Typed {
    /// The table.
    list: At,
    /// The number of the point.
    index: usize,
    /// Whether the point is new: both of its numbers are typed before it is moved.
    new: bool,
    /// The first value before it was typed.
    before: Option<Value>,
}

impl Typed {
    /// The point that `at` is the first value of.
    fn at(at: &At) -> Option<Typed> {
        let (list, index) = at.pointer.strip_suffix("/0")?.rsplit_once('/')?;
        Some(Typed {
            list: At::new(at.part, list),
            index: index.parse().ok()?,
            new: false,
            before: None,
        })
        .filter(|typed| is_points(typed.list.part, &typed.list.pointer))
    }

    /// The point that `edit`, a form's of `part`, gives a first value.
    fn by(part: Part, edit: &FormEdit) -> Option<Typed> {
        match edit {
            FormEdit::Set(at, _) => Typed::at(&At::new(part, &**at)),
            FormEdit::Insert(list, index, _) if is_points(part, list) => Some(Typed {
                list: At::new(part, &**list),
                index: *index,
                new: true,
                before: None,
            }),
            _ => None,
        }
    }

    fn point(&self) -> At {
        self.list.child(self.index)
    }

    /// Whether the focus at `focused` is where the value is still typed.
    fn is_typed_at(&self, focused: &At) -> bool {
        let point = self.point();
        let place = if self.new { point } else { point.child(0) };
        focused.is_in(&place)
    }
}

/// Points that were sorted.
pub(super) struct Sorted {
    list: At,
    /// Which each was before.
    order: Vec<usize>,
}

impl Sorted {
    /// Where the place `at` in one of the points is now; none for one that is in none of them.
    fn now(&self, at: &At) -> Option<At> {
        let inside = at.is_in(&self.list).then(|| &at.pointer[..])?;
        let inside = inside[self.list.pointer.len()..].strip_prefix('/')?;
        let (index, rest) = match inside.split_once('/') {
            Some((index, rest)) => (index, Some(rest)),
            None => (inside, None),
        };
        let index: usize = index.parse().ok()?;
        let point = self
            .list
            .child(self.order.iter().position(|was| *was == index)?);
        Some(match rest {
            Some(rest) => At::new(point.part, format!("{}/{rest}", point.pointer)),
            None => point,
        })
    }
}

/// The order of the points by their first value: the number of each. None where they are in order,
/// or where one has no first value yet.
fn order(points: &[Value]) -> Option<Vec<usize>> {
    let firsts: Option<Vec<f64>> = points.iter().map(|point| point[0].as_f64()).collect();
    let firsts = firsts?;
    if firsts.is_sorted() {
        return None;
    }
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by(|a, b| {
        let [a, b] = [firsts[*a], firsts[*b]];
        a.partial_cmp(&b).unwrap_or(Ordering::Equal)
    });
    Some(order)
}

fn place(edit: &Edit) -> &At {
    match edit {
        Edit::Set { at, .. } | Edit::Insert { at, .. } | Edit::Remove { at } => at,
    }
}

impl Builder {
    /// Does `command`, the `edits` of a form of `part`, and notes a first value typed by it.
    pub(super) fn edit_by_form(&mut self, command: Command, part: Part, edits: &[FormEdit]) {
        let typed = edits.iter().find_map(|edit| Typed::by(part, edit));
        self.edit_noting(command, typed);
    }

    /// Does `command`. A table with a point typed before is sorted: before an edit elsewhere, and
    /// after one in it, whose places are those of the table as it is.
    pub(super) fn edit_noting(&mut self, command: Command, typed: Option<Typed>) {
        let inside = |outer: &At| command.edits.iter().all(|edit| place(edit).is_in(outer));
        if self.typed.as_ref().is_some_and(|was| !inside(&was.list)) {
            self.sort_points();
        }
        // (one that goes on being typed)
        let goes_on = self.typed.as_ref().is_some_and(|was| {
            let point = was.point();
            let whole = |edit: &Edit| *place(edit) == point;
            inside(&point) && !command.edits.iter().any(whole)
        });
        let typed = typed.map(|mut typed| {
            match &self.typed {
                Some(was) if goes_on => typed.clone_from(was),
                _ if !typed.new => {
                    typed.before = self.doc.get(&typed.point().child(0)).cloned();
                }
                _ => {}
            }
            typed
        });
        if !self.apply(command) {
            return;
        }
        if typed.is_some() {
            self.typed = typed;
        } else if !goes_on {
            self.sort_points();
        }
    }

    /// Sorts the table that a first value was typed in, as a step of its own. The focus goes with
    /// its point.
    pub(super) fn sort_points(&mut self) -> Option<Sorted> {
        let list = self.typed.take()?.list;
        let points = self.doc.get(&list)?.as_array()?;
        let order = order(points)?;
        let points = order.iter().map(|i| points[*i].clone()).collect();
        let set = FormEdit::Set(list.pointer.clone(), Value::Array(points));
        let command = command(&self.doc, list.part, vec![set])?;
        if !self.apply(command) {
            return None;
        }
        let sorted = Sorted { list, order };
        let focused = self.focused.take().and_then(|at| sorted.now(&at));
        // (the button of a point is reached again from its numbers)
        if let Some(at) = focused {
            self.reveal = Some(at);
        }
        Some(sorted)
    }

    /// [`Builder::sort_points`] where the form is left: nothing in it takes the focus.
    pub(crate) fn sort_points_left(&mut self) {
        self.focused = None;
        self.sort_points();
    }

    /// Where `at`, a place in the study as it is now, is once the points are sorted.
    pub(super) fn sorted_place(&mut self, at: At) -> At {
        let sorted = self.sort_points();
        sorted.and_then(|sorted| sorted.now(&at)).unwrap_or(at)
    }

    /// Sorts the points once the one that was typed is left: asked in every pass, before the
    /// window is drawn, also where the form is not in sight.
    pub(super) fn sort_points_once_left(&mut self, ctx: &Context) {
        let focused = self.focused.clone();
        let Some(typed) = &self.typed else {
            return;
        };
        if focused.as_ref().is_some_and(|at| typed.is_typed_at(at)) {
            self.focus_lost = false;
            return;
        }
        // what is pressed is let go where it is: neither may move under the pointer
        let (down, clicked) = ctx.input(|i| {
            let asks = |e: &egui::Event| matches!(e, egui::Event::AccessKitActionRequest(_));
            let clicked = i.pointer.any_released() || i.events.iter().any(asks);
            (i.pointer.any_down(), clicked)
        });
        if down {
            return;
        }
        // nothing has the focus in the pass in which Tab takes it to the next field
        let on_its_way = focused.is_none() && !std::mem::replace(&mut self.focus_lost, true);
        if clicked || on_its_way {
            ctx.request_repaint();
            return;
        }
        self.focus_lost = false;
        self.sort_points();
        ctx.request_repaint();
    }

    /// Takes a step back or, `again`, forwards, and shows where. A value that is still typed stays
    /// noted, but not where it is again what it was.
    pub(super) fn step(&mut self, again: bool) {
        let mut typed = self.typed.take();
        let patch = if again {
            self.doc.redo()
        } else {
            self.doc.undo()
        };
        let touched = patch.as_ref().map_or(&[][..], |patch| &patch.touched);
        if again && self.doc.can_redo().is_none() && typed.is_none() {
            // (a step that sorts would come next)
            typed = touched.first().and_then(Typed::at);
        }
        let typed = typed.filter(|typed| {
            let point = self.doc.get(&typed.point());
            let first = point.map(|point| &point[0]);
            touched.iter().all(|at| at.is_in(&typed.list))
                && first.is_some_and(|first| Some(first) != typed.before.as_ref())
        });
        self.show_change(patch);
        self.typed = typed;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn points_are_ordered_only_where_they_are_not_and_equal_ones_stay() {
        let points = |firsts: &[f64]| -> Vec<Value> {
            firsts.iter().map(|first| json!([first, 1])).collect()
        };
        assert_eq!(order(&points(&[0.0, 1.0, 1.0])), None);
        assert_eq!(order(&points(&[1.0, 0.0, 1.0])), Some(vec![1, 0, 2]));
        assert_eq!(order(&[json!([1, 0]), json!([]), json!([0, 0])]), None);
    }

    #[test]
    fn a_place_goes_with_its_point() {
        let list = At::new(Part::Study, "/fields/0/decay/points");
        let sorted = Sorted {
            list: list.clone(),
            order: vec![1, 2, 0],
        };
        assert_eq!(
            sorted.now(&list.child(0).child(1)),
            Some(list.child(2).child(1))
        );
        assert_eq!(sorted.now(&list.child(2)), Some(list.child(1)));
        assert_eq!(sorted.now(&list), None);
        assert_eq!(sorted.now(&At::new(Part::Study, "/time/end")), None);
        assert_eq!(sorted.now(&At::new(Part::Scene, "/fields/0")), None);
    }

    #[test]
    fn only_the_first_value_of_a_table_is_noted() {
        let typed = |pointer: &str| {
            let edit = FormEdit::Set(pointer.into(), json!(1));
            Typed::by(Part::Study, &edit).map(|typed| typed.index)
        };
        assert_eq!(typed("/fields/0/decay/points/12/0"), Some(12));
        assert_eq!(typed("/fields/0/decay/points/12/1"), None);
        assert_eq!(typed("/time/outputs/0"), None);
        let new = FormEdit::Insert("/perfusion/k_along/points".into(), 3, json!([1, 2]));
        assert!(Typed::by(Part::Study, &new).is_some_and(|typed| typed.new));
        assert_eq!(Typed::by(Part::Scene, &new), None);
    }
}

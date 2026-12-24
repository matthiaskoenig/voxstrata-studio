//! The order of the points of a map's table, by their first values, and of the outputs of a study,
//! which are points of one value. They are sorted, but not while
//! one is being typed: what was typed is noted ([`Typed`]) and the table is sorted once the point
//! is left, or before anything that would let the study go as it is: a save, another section or
//! mode, or another edit. The order is of the typing that asked for it: all that was typed in the
//! point and the order are one step of undo then. While it is typed, undo goes through its pieces.

use std::cmp::Ordering;

use egui::Context;
use serde_json::Value;
use voxstrata_doc::command::{At, Command, Edit, Mark};

use super::Builder;
use super::editors::{is_outputs, is_points};
use super::inspect::command;

/// A point whose first value was typed, in a table that is not sorted for it yet.
#[derive(Clone, Debug)]
pub(super) struct Typed {
    /// The table, or the outputs.
    list: At,
    /// The number of the point.
    index: usize,
    /// Whether the point is new: both of its numbers are typed before it is moved.
    new: bool,
    /// The moment before it was typed.
    mark: Mark,
}

/// The table, the number of the point, and whether it is new, where `edit` gives one a first value.
fn typed_by(edit: &Edit) -> Option<(At, usize, bool)> {
    let (list, index, new) = match edit {
        Edit::Set { at, .. } => {
            let item = |pointer: &str| {
                let (list, index) = pointer.rsplit_once('/')?;
                Some((At::new(at.part, list), index.parse().ok()?, false))
            };
            let output = item(&at.pointer).filter(|(list, ..)| is_outputs(list));
            match output {
                Some(output) => output,
                None => item(at.pointer.strip_suffix("/0")?)?,
            }
        }
        // (the outputs of a study that has none yet)
        Edit::Insert { value, at, .. } if is_outputs(at) && value.is_array() => return None,
        Edit::Insert { at, index, .. } => (at.clone(), *index, true),
        Edit::Remove { .. } => return None,
    };
    (is_points(&list) || is_outputs(&list)).then_some((list, index, new))
}

impl Typed {
    fn point(&self) -> At {
        self.list.child(self.index)
    }

    /// Whether the focus at `focused` is where the value is still typed.
    fn is_typed_at(&self, focused: &At) -> bool {
        let point = self.point();
        let whole = self.new || is_outputs(&self.list);
        let place = if whole { point } else { point.child(0) };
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
    let first = |point: &Value| point.as_f64().or_else(|| point[0].as_f64());
    let firsts: Option<Vec<f64>> = points.iter().map(first).collect();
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
    /// Does the `edits` of a form as one command, and notes a first value typed by them.
    pub(super) fn edit_by_form(&mut self, mut edits: Vec<Edit>) {
        let goes_on = self.goes_on(&edits);
        if !goes_on {
            self.sort_points_for(&mut edits);
        }
        let Some(command) = command(&self.doc, edits) else {
            return;
        };
        let typed = command.edits.iter().find_map(typed_by);
        let typed = typed.filter(|_| !goes_on).map(|(list, index, new)| Typed {
            list,
            index,
            new,
            mark: self.doc.mark(),
        });
        if self.apply(command) && typed.is_some() {
            self.typed = typed;
        }
    }

    /// Does `command`, or keeps why it is refused to be told.
    pub(crate) fn edit(&mut self, mut command: Command) {
        if !self.goes_on(&command.edits) {
            self.sort_points_for(&mut command.edits);
        }
        self.apply(command);
    }

    /// Whether `edits` are in the point that is typed, and go on with it.
    fn goes_on(&self, edits: &[Edit]) -> bool {
        self.typed.as_ref().is_some_and(|typed| {
            let point = typed.point();
            let inside = |edit: &Edit| match edit {
                // (an output is its own value)
                Edit::Set { at, .. } if *at == point => is_outputs(&typed.list),
                edit => place(edit).is_in(&point) && *place(edit) != point,
            };
            edits.iter().all(inside)
        })
    }

    /// Sorts the points before `edits` are done, which are of the table as it is: an edit of one of
    /// its points goes with the point.
    fn sort_points_for(&mut self, edits: &mut [Edit]) {
        let Some(sorted) = self.sort_points() else {
            return;
        };
        for edit in edits {
            match edit {
                Edit::Set { at, .. } | Edit::Insert { at, .. } | Edit::Remove { at } => {
                    if let Some(now) = sorted.now(at) {
                        *at = now;
                    }
                }
            }
        }
    }

    /// Sorts the table that a first value was typed in. What was typed and the order are one step
    /// from then on, also where the last of it needed none. The focus goes with its point.
    pub(super) fn sort_points(&mut self) -> Option<Sorted> {
        let typed = self.typed.take()?;
        let points = self.doc.get(&typed.list).and_then(Value::as_array);
        let set = points.and_then(|points| {
            let order = order(points)?;
            let value = order.iter().map(|i| points[*i].clone()).collect();
            let at = typed.list.clone();
            Some((order, vec![Edit::Set { at, value }]))
        });
        let order = set.and_then(|(order, edits)| {
            let command = command(&self.doc, edits)?;
            self.apply(command).then_some(order)
        });
        self.doc.join_since(typed.mark);
        let list = typed.list.clone();
        // (pieces that are undone may be done again)
        self.undone = self.doc.can_redo().is_some().then_some(typed);
        let order = order?;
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

    /// Takes a step back or, `again`, forwards, and shows where. A value of which a piece is still
    /// there stays noted, and is noted again when one is done again.
    pub(super) fn step(&mut self, again: bool) {
        let typed = self.typed.take().or(self.undone.take());
        let patch = if again {
            self.doc.redo()
        } else {
            self.doc.undo()
        };
        self.show_change(patch);
        match typed {
            Some(typed) if self.doc.made_since(typed.mark) => self.typed = Some(typed),
            typed => self.undone = typed,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use voxstrata_doc::command::Part;

    use super::*;

    #[test]
    fn points_are_ordered_only_where_they_are_not_and_equal_ones_stay() {
        let points = |firsts: &[f64]| -> Vec<Value> {
            firsts.iter().map(|first| json!([first, 1])).collect()
        };
        assert_eq!(order(&points(&[0.0, 1.0, 1.0])), None);
        assert_eq!(order(&points(&[1.0, 0.0, 1.0])), Some(vec![1, 0, 2]));
        assert_eq!(order(&[json!([1, 0]), json!([]), json!([0, 0])]), None);
        assert_eq!(order(&[json!(5), json!(0.5)]), Some(vec![1, 0]));
        assert_eq!(order(&[json!(5), json!(null)]), None);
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
            let at = At::new(Part::Study, pointer);
            let value = json!(1);
            typed_by(&Edit::Set { at, value }).map(|(_, index, _)| index)
        };
        assert_eq!(typed("/fields/0/decay/points/12/0"), Some(12));
        assert_eq!(typed("/fields/0/decay/points/12/1"), None);
        assert_eq!(typed("/time/outputs/0"), Some(0));
        assert_eq!(typed("/time/outputs/12"), Some(12));
        assert_eq!(typed("/time/end"), None);
        let new = |part| {
            typed_by(&Edit::Insert {
                at: At::new(part, "/perfusion/k_along/points"),
                index: 3,
                value: json!([1, 2]),
            })
        };
        assert!(new(Part::Study).is_some_and(|(_, index, new)| index == 3 && new));
        assert_eq!(new(Part::Scene), None);
    }
}

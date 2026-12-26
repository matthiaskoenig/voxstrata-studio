//! Commands on the two values of a study: edits at JSON pointers, their inverse, and the steps
//! of undo.

use std::time::Duration;

use serde_json::{Value, json};
use voxstrata_doc::command::{At, Command, Edit, EditError, HISTORY_LIMIT, History, Part};
use web_time::Instant;

fn history() -> History {
    History::new(
        json!({
            "version": "study/1",
            "scene": "scene.json",
            "fields": [{"id": "a", "diffusion": 1.0, "decay": 0.5}, {"id": "b", "diffusion": 2.0}],
            "time": {"end": 10.0, "dt": 1.0},
        }),
        json!({"version": "scene/1", "a/b": {"m~n": 1}}),
    )
}

fn study(pointer: &str) -> At {
    At::new(Part::Study, pointer)
}

fn set(pointer: &str, value: impl Into<Value>) -> Edit {
    Edit::Set {
        at: study(pointer),
        value: value.into(),
    }
}

fn insert(pointer: &str, index: usize, value: impl Into<Value>) -> Edit {
    Edit::Insert {
        at: study(pointer),
        index,
        value: value.into(),
    }
}

fn remove(pointer: &str) -> Edit {
    Edit::Remove { at: study(pointer) }
}

fn command(label: &str, edits: Vec<Edit>) -> Command {
    Command {
        label: label.into(),
        edits,
        merge: None,
    }
}

fn typed(value: f64) -> Command {
    Command {
        label: "End time".into(),
        edits: vec![set("/time/end", value)],
        merge: Some("/time/end".into()),
    }
}

/// Both values as text: the order of the keys counts, which `==` of two values does not see.
fn text(h: &History) -> String {
    format!("{}\n{}", h.value(Part::Study), h.value(Part::Scene))
}

#[test]
fn undo_restores_a_removed_key_in_its_place() {
    let mut h = history();
    let before = text(&h);
    let patch = h
        .apply(
            command("Remove diffusion", vec![remove("/fields/0/diffusion")]),
            Instant::now(),
        )
        .unwrap();
    assert_eq!(patch.label, "Remove diffusion");
    assert_eq!(patch.touched, [study("/fields/0/diffusion")]);
    assert_eq!(patch.inverse, [insert("/fields/0/diffusion", 1, 1.0)]);
    let after = text(&h);
    assert_ne!(after, before);
    let undone = h.undo().unwrap();
    assert_eq!(text(&h), before);
    assert_eq!(undone.inverse, [remove("/fields/0/diffusion")]);
    h.redo().unwrap();
    assert_eq!(text(&h), after);
}

#[test]
fn every_edit_is_undone_and_done_again() {
    let mut h = history();
    let mut texts = vec![text(&h)];
    for edits in [
        vec![insert("/fields", 1, json!({"id": "c"}))],
        vec![insert("/fields", 3, json!({"id": "last"}))],
        vec![remove("/fields/0")],
        vec![insert("/time/adaptive", 0, true)],
        vec![set("/time", json!({"end": 1.0}))],
        // one edit builds on the one before it
        vec![
            insert("/cells", 2, json!({})),
            insert("/cells/model", 0, "cell.xml"),
            set("/cells/model", "other.xml"),
        ],
        vec![Edit::Set {
            at: At::new(Part::Scene, "/a~1b/m~0n"),
            value: json!(2),
        }],
        vec![set("", json!({"version": "study/1"}))],
    ] {
        h.apply(command("step", edits), Instant::now()).unwrap();
        texts.push(text(&h));
    }
    for want in texts.iter().rev().skip(1) {
        h.undo().unwrap();
        assert_eq!(&text(&h), want);
    }
    assert!(h.undo().is_none());
    for want in &texts[1..] {
        h.redo().unwrap();
        assert_eq!(&text(&h), want);
    }
    assert!(h.redo().is_none());
}

#[test]
fn a_change_of_a_list_touches_the_list() {
    let mut h = history();
    let patch = h
        .apply(
            command("Remove a", vec![remove("/fields/0"), set("/time/dt", 2.0)]),
            Instant::now(),
        )
        .unwrap();
    // the items after it moved
    assert_eq!(patch.touched, [study("/fields"), study("/time/dt")]);
    let patch = h.undo().unwrap();
    assert_eq!(patch.touched, [study("/time/dt"), study("/fields")]);
}

#[test]
fn typing_a_number_is_one_step_of_undo() {
    let mut h = history();
    let before = text(&h);
    let start = Instant::now();
    // each within a second of the one before, together longer than a second
    for (i, value) in [2.0, 24.0, 240.0].into_iter().enumerate() {
        h.apply(typed(value), start + Duration::from_millis(900 * i as u64))
            .unwrap();
    }
    assert_eq!(h.can_undo(), Some("End time"));
    h.undo().unwrap();
    assert_eq!(text(&h), before);
    assert_eq!(h.can_undo(), None);
    h.redo().unwrap();
    assert_eq!(h.get(&study("/time/end")), Some(&json!(240.0)));
}

#[test]
fn a_pause_another_key_or_an_undo_starts_a_new_step() {
    let start = Instant::now();
    let steps = |h: &mut History| {
        let mut n = 0;
        while h.undo().is_some() {
            n += 1;
        }
        n
    };

    let mut h = history();
    h.apply(typed(2.0), start).unwrap();
    h.apply(typed(3.0), start + Duration::from_millis(1001))
        .unwrap();
    assert_eq!(steps(&mut h), 2);

    let mut h = history();
    h.apply(typed(2.0), start).unwrap();
    h.apply(
        Command {
            merge: Some("/time/dt".into()),
            ..command("Step", vec![set("/time/dt", 2.0)])
        },
        start,
    )
    .unwrap();
    h.apply(command("No key", vec![set("/time/dt", 3.0)]), start)
        .unwrap();
    h.apply(command("No key", vec![set("/time/dt", 4.0)]), start)
        .unwrap();
    assert_eq!(steps(&mut h), 4);

    let mut h = history();
    h.apply(typed(2.0), start).unwrap();
    h.apply(command("Step", vec![set("/time/dt", 2.0)]), start)
        .unwrap();
    h.undo().unwrap();
    h.apply(typed(3.0), start).unwrap();
    assert_eq!(steps(&mut h), 2);
}

#[test]
fn the_steps_since_a_mark_become_one() {
    let mut h = history();
    let now = Instant::now();
    let do_it = |h: &mut History, label: &str, edits| h.apply(command(label, edits), now).unwrap();
    do_it(&mut h, "Before", vec![set("/time/dt", 2.0)]);
    let before = text(&h);
    let mark = h.mark();
    assert!(!h.made_since(mark));
    h.join_since(mark);
    assert_eq!(h.can_undo(), Some("Before"), "nothing to join");
    // edits that name other items as the list changes under them
    do_it(
        &mut h,
        "First",
        vec![insert("/fields", 2, json!({"id": "c"}))],
    );
    do_it(&mut h, "Second", vec![set("/fields/2/id", "d")]);
    do_it(
        &mut h,
        "Third",
        vec![remove("/fields/0"), set("/fields/1/id", "e")],
    );
    do_it(
        &mut h,
        "Fourth",
        vec![set("/fields", json!([{"id": "e"}, {"id": "b"}]))],
    );
    let after = text(&h);
    assert!(h.made_since(mark));
    h.join_since(mark);
    assert_eq!(text(&h), after, "no value changes");
    assert_eq!(h.can_undo(), Some("First"));
    for _ in 0..2 {
        h.undo().unwrap();
        assert_eq!(text(&h), before);
        assert_eq!(h.can_undo(), Some("Before"));
        assert!(!h.made_since(mark));
        h.redo().unwrap();
        assert_eq!(text(&h), after);
        assert!(h.made_since(mark));
    }
}

#[test]
fn a_joined_step_keeps_one_copy_of_what_changed() {
    let mut h = history();
    let mark = h.mark();
    let now = Instant::now();
    let list = |n: i64| -> Value { (0..100).map(|i| json!([i * n, 1])).collect() };
    for n in 1..6 {
        let edit = set("/fields", list(n));
        h.apply(command("Whole", vec![edit]), now).unwrap();
        let edit = set("/fields/3/0", 7 * n);
        h.apply(command("One", vec![edit]), now).unwrap();
    }
    h.join_since(mark);
    let undone = h.undo().unwrap();
    assert_eq!(undone.touched, [study("/fields")]);
    assert_eq!(undone.inverse.len(), 1);
}

#[test]
fn a_mark_starts_a_new_step_and_outlives_the_oldest() {
    // what is typed after it is not added to the step before it
    let mut h = history();
    let now = Instant::now();
    h.apply(typed(2.0), now).unwrap();
    let mark = h.mark();
    h.apply(typed(3.0), now).unwrap();
    h.join_since(mark);
    // nor what is typed after they are joined to the one they are
    h.apply(typed(4.0), now).unwrap();
    for left in [3.0, 2.0, 10.0] {
        h.undo().unwrap();
        assert_eq!(h.get(&study("/time/end")), Some(&json!(left)));
    }
    // steps that are undone are not joined, and are done again as they were
    h.redo().unwrap();
    h.redo().unwrap();
    h.undo().unwrap();
    h.join_since(mark);
    assert_eq!(h.can_undo(), Some("End time"));
    h.redo().unwrap();
    assert_eq!(h.get(&study("/time/end")), Some(&json!(3.0)));
    // the steps there still are, where some since the mark are let go
    let mut h = history();
    let mark = h.mark();
    for i in 0..HISTORY_LIMIT + 3 {
        let edit = set("/time/end", i as f64);
        h.apply(command("Step", vec![edit]), now).unwrap();
    }
    h.join_since(mark);
    h.undo().unwrap();
    assert_eq!(h.get(&study("/time/end")), Some(&json!(2.0)));
    assert_eq!(h.can_undo(), None);
}

#[test]
fn a_command_that_fails_halfway_changes_nothing() {
    let mut h = history();
    h.apply(command("First", vec![set("/time/dt", 2.0)]), Instant::now())
        .unwrap();
    h.undo().unwrap();
    let before = text(&h);
    for (edit, want) in [
        (
            set("/time/nothing", 1),
            EditError::Missing(study("/time/nothing")),
        ),
        (set("/fields/2", 1), EditError::Missing(study("/fields/2"))),
        (set("time", 1), EditError::Missing(study("time"))),
        (
            remove("/time/nothing"),
            EditError::Missing(study("/time/nothing")),
        ),
        (
            remove("/fields/01"),
            EditError::Missing(study("/fields/01")),
        ),
        (remove(""), EditError::Whole(Part::Study)),
        (
            insert("/time/dt", 0, 1),
            EditError::Taken(study("/time/dt")),
        ),
        (
            insert("/no/where", 0, 1),
            EditError::Missing(study("/no/where")),
        ),
        (
            insert("/time/dt/x", 0, 1),
            EditError::Missing(study("/time/dt/x")),
        ),
        (
            insert("/fields", 3, 1),
            EditError::Place {
                at: study("/fields"),
                index: 3,
                len: 2,
            },
        ),
        (
            insert("/time/new", 3, 1),
            EditError::Place {
                at: study("/time/new"),
                index: 3,
                len: 2,
            },
        ),
    ] {
        let edits = vec![set("/time/end", 99.0), remove("/fields/0/id"), edit];
        let got = h.apply(command("Fails", edits), Instant::now());
        assert_eq!(got, Err(want));
        assert_eq!(text(&h), before);
        assert_eq!((h.can_undo(), h.can_redo()), (None, Some("First")));
    }
}

#[test]
fn a_new_command_drops_what_was_undone() {
    let mut h = history();
    let now = Instant::now();
    h.apply(command("First", vec![set("/time/dt", 2.0)]), now)
        .unwrap();
    h.apply(command("Second", vec![set("/time/dt", 3.0)]), now)
        .unwrap();
    h.undo().unwrap();
    assert_eq!(
        (h.can_undo(), h.can_redo()),
        (Some("First"), Some("Second"))
    );
    h.apply(command("Third", vec![set("/time/end", 3.0)]), now)
        .unwrap();
    assert_eq!((h.can_undo(), h.can_redo()), (Some("Third"), None));
    assert!(h.redo().is_none());
    assert_eq!(h.get(&study("/time/dt")), Some(&json!(2.0)));
}

#[test]
fn the_oldest_steps_are_let_go() {
    let mut h = history();
    for i in 0..HISTORY_LIMIT + 3 {
        h.apply(
            command("Step", vec![set("/time/end", i as f64)]),
            Instant::now(),
        )
        .unwrap();
    }
    let mut steps = 0;
    while h.undo().is_some() {
        steps += 1;
    }
    assert_eq!(steps, HISTORY_LIMIT);
    assert_eq!(h.get(&study("/time/end")), Some(&json!(2.0)));
}

#[test]
fn a_long_drag_is_undone_by_one_edit() {
    let mut h = history();
    let before = text(&h);
    let start = Instant::now();
    for i in 0..5000 {
        let now = start + Duration::from_millis(16 * i);
        h.apply(typed(100.0 + i as f64), now).unwrap();
    }
    let after = text(&h);
    let undone = h.undo().unwrap();
    assert_eq!(text(&h), before);
    // both ways: what does it again, and what undid it
    assert_eq!(undone.inverse, [set("/time/end", 5099.0)]);
    let again = h.redo().unwrap();
    assert_eq!(text(&h), after);
    assert_eq!(again.inverse, [set("/time/end", 10.0)]);
}

#[test]
fn a_merged_step_of_edits_that_build_on_each_other_is_undone() {
    let merged = |edits: Vec<Vec<Edit>>| {
        let mut h = history();
        let before = text(&h);
        let now = Instant::now();
        for edits in edits {
            let command = Command {
                merge: Some("drag".into()),
                ..command("Drag", edits)
            };
            h.apply(command, now).unwrap();
        }
        let after = text(&h);
        h.undo().unwrap();
        assert_eq!(text(&h), before);
        assert_eq!(h.can_undo(), None);
        h.redo().unwrap();
        assert_eq!(text(&h), after);
    };
    // the same pointer is another item once one before it is removed
    merged(vec![
        vec![insert("/fields", 2, json!({"id": "c"}))],
        vec![set("/fields/1", "x")],
        vec![remove("/fields/0")],
        vec![set("/fields/1", "y")],
    ]);
    // a value set inside one that is replaced before and after
    merged(vec![
        vec![set("/time", json!({"end": 5.0}))],
        vec![set("/time/end", 6.0)],
        vec![set("/time", 7.0)],
        vec![set("/time", json!({"end": 8.0}))],
        vec![set("/time/end", 9.0)],
    ]);
    // a key that is added and then typed into
    merged(vec![
        vec![insert("/time/adaptive", 1, false)],
        vec![set("/time/adaptive", true)],
        vec![set("/time/adaptive", 1)],
    ]);
}

#[test]
fn a_command_that_changes_nothing_is_no_step() {
    let mut h = history();
    let now = Instant::now();
    h.apply(command("First", vec![set("/time/dt", 2.0)]), now)
        .unwrap();
    h.undo().unwrap();
    let before = text(&h);
    for edits in [
        vec![],
        vec![set("/time/end", 10.0)],
        vec![set("/time/end", 11.0), set("/time/end", 10.0)],
    ] {
        let patch = h.apply(command("Nothing", edits), now).unwrap();
        assert_eq!(patch.label, "Nothing");
        assert_eq!((patch.inverse, patch.touched), (vec![], vec![]));
        assert_eq!(text(&h), before);
        assert_eq!((h.can_undo(), h.can_redo()), (None, Some("First")));
    }
    // another order of the keys is a change of the file
    let reordered = json!({"dt": 1.0, "end": 10.0});
    h.apply(command("Order", vec![set("/time", reordered)]), now)
        .unwrap();
    assert_eq!((h.can_undo(), h.can_redo()), (Some("Order"), None));
}

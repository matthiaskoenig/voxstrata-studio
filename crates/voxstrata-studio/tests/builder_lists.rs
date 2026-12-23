//! The outline and the messages of Build mode used by the keyboard where they are longer than
//! their panel: what is out of sight is reached as if all of it was laid out.

#[path = "common/build.rs"]
mod build;
mod common;

use build::*;
use egui::accesskit::Role;
use egui::{Key, Modifiers, Rect, vec2};
use egui_kittest::SnapshotResults;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;
use voxstrata_doc::command::{At, Part};

const SIZE: [f32; 2] = [900.0, 600.0];

/// A list of the window, by the role of its rows.
#[derive(Clone, Copy, Debug, PartialEq)]
enum List {
    Outline,
    Messages,
}

impl List {
    fn role(self) -> Role {
        match self {
            List::Outline => Role::ListItem,
            List::Messages => Role::Button,
        }
    }

    /// Where the list is in sight: between the title bar and the messages, or under their line.
    fn sight(self) -> std::ops::Range<f32> {
        match self {
            List::Outline => 40.0..SIZE[1] - 36.0,
            List::Messages => SIZE[1] - 150.0..SIZE[1],
        }
    }

    /// The row that has the focus, and where it is.
    fn focused(self, h: &Window) -> Option<(String, Rect)> {
        let mut rows = h.query_all_by_role(self.role()).filter(|n| n.is_focused());
        let row = rows.next()?;
        Some((row.accesskit_node().label()?, row.rect()))
    }

    fn focused_name(self, h: &Window) -> String {
        self.focused(h).map(|(name, _)| name).unwrap_or_default()
    }

    /// The row that has the focus once the list came to rest: it is in sight.
    fn focused_in_sight(self, h: &mut Window) -> String {
        settle(h);
        let (name, rect) = self.focused(h).expect("a row has the focus");
        let sight = self.sight();
        assert!(
            sight.start <= rect.top() && rect.bottom() <= sight.end,
            "{name} is out of sight: {rect:?}"
        );
        name
    }

    /// Turns the wheel over the list, down where `by` is negative.
    fn wheel(self, h: &mut Window, by: f32) {
        let sight = self.sight();
        let over = egui::pos2(60.0, (sight.start + sight.end) / 2.0);
        h.event(egui::Event::PointerMoved(over));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, by),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        });
        for _ in 0..40 {
            h.step();
        }
    }
}

/// The channel with 202 fields, `f0` and on.
fn many_fields() -> (tempfile::TempDir, Window) {
    let (root, path) = changed_channel(|study| {
        let fields = (0..202).map(|i| json!({"id": format!("f{i}"), "diffusion": 1}));
        study["fields"] = fields.collect();
    });
    let h = opened_sized(&path, SIZE);
    (root, h)
}

/// The channel with 150 messages in their list, which is open, and what they are on, in order.
fn many_messages() -> (tempfile::TempDir, Window, Vec<String>) {
    let (root, path) = changed_channel(|study| {
        study["time"]["outputs"] = json!(vec!["x"; 150]);
    });
    let mut h = opened_sized(&path, SIZE);
    open_messages(&mut h);
    let checked = h.state().builder().unwrap().checked.as_ref();
    let mut messages = checked.expect("an answer").1.messages.clone();
    messages.sort_by_key(|message| message.level);
    assert!(messages.len() >= 150, "{}", messages.len());
    let place = |at: &At| match at.pointer.strip_prefix("/time/outputs/") {
        Some(i) => format!("outputs {}:", i.parse::<usize>().unwrap() + 1),
        None => String::new(),
    };
    let places = messages.iter().map(|m| place(&m.at)).collect();
    (root, h, places)
}

fn focus(h: &mut Window, list: List, part: &str) {
    let row = h
        .query_all_by_role(list.role())
        .find(|n| {
            let label = n.accesskit_node().label();
            label.is_some_and(|l| l.contains(part))
        })
        .expect(part);
    row.focus();
    h.step();
}

fn press(h: &mut Window, key: Key, times: usize) {
    for _ in 0..times {
        h.key_press(key);
        h.step();
    }
}

#[test]
fn a_long_outline_is_walked_by_the_arrows() {
    let (_root, mut h) = many_fields();
    let list = List::Outline;
    focus(&mut h, list, "Scene");
    // (Fields, then f0)
    for i in 0..60 {
        press(&mut h, Key::ArrowDown, 1);
        let want = i32::checked_sub(i, 1).filter(|i| *i >= 0);
        let want = want.map_or("Fields".to_owned(), |i| format!("f{i}"));
        assert_eq!(list.focused_name(&h), want, "after {} presses", i + 1);
    }
    assert_eq!(list.focused_in_sight(&mut h), "f58");
    press(&mut h, Key::ArrowUp, 60);
    assert_eq!(list.focused_in_sight(&mut h), "Scene");
    // the ends keep it
    press(&mut h, Key::ArrowUp, 3);
    assert_eq!(list.focused_in_sight(&mut h), "channel");
}

#[test]
fn a_long_outline_is_crossed_by_home_end_and_the_page_keys() {
    let (_root, mut h) = many_fields();
    let list = List::Outline;
    focus(&mut h, list, "Scene");
    press(&mut h, Key::End, 1);
    assert_eq!(list.focused_in_sight(&mut h), "Result");
    press(&mut h, Key::ArrowDown, 1);
    assert_eq!(list.focused_in_sight(&mut h), "Result");
    press(&mut h, Key::Home, 1);
    assert_eq!(list.focused_in_sight(&mut h), "channel");
    // a page is what the panel shows
    let mut pages = Vec::new();
    for _ in 0..3 {
        press(&mut h, Key::PageDown, 1);
        let name = list.focused_in_sight(&mut h);
        pages.push(name[1..].parse::<usize>().expect("a field"));
    }
    let page = pages[1] - pages[0];
    assert!((10..20).contains(&page), "{pages:?}");
    assert_eq!(pages[2] - pages[1], page);
    press(&mut h, Key::PageUp, 2);
    assert_eq!(list.focused_in_sight(&mut h), format!("f{}", pages[0]));
    press(&mut h, Key::PageUp, 2);
    assert_eq!(list.focused_in_sight(&mut h), "channel");
}

#[test]
fn many_messages_are_walked_by_the_arrows() {
    let (_root, mut h, places) = many_messages();
    let list = List::Messages;
    focus(&mut h, list, &places[0]);
    for (i, place) in places.iter().enumerate().skip(1).take(40) {
        press(&mut h, Key::ArrowDown, 1);
        let name = list.focused_name(&h);
        assert!(name.contains(place), "{name:?} after {i} presses");
    }
    let name = list.focused_in_sight(&mut h);
    assert!(name.contains(&places[40]), "{name}");
    press(&mut h, Key::ArrowUp, 40);
    let name = list.focused_in_sight(&mut h);
    assert!(name.contains(&places[0]), "{name}");
    press(&mut h, Key::End, 1);
    let end = list.focused_in_sight(&mut h);
    assert!(end.contains(places.last().unwrap()), "{end}");
    press(&mut h, Key::ArrowDown, 1);
    assert_eq!(list.focused_in_sight(&mut h), end, "it is the last");
    press(&mut h, Key::PageUp, 1);
    assert_ne!(list.focused_in_sight(&mut h), end);
    press(&mut h, Key::PageDown, 1);
    assert_eq!(list.focused_in_sight(&mut h), end);
    press(&mut h, Key::Home, 1);
    let name = list.focused_in_sight(&mut h);
    assert!(name.contains(&places[0]), "{name}");
}

#[test]
fn tab_reaches_every_row_of_a_long_outline_and_what_follows() {
    let (_root, mut h) = many_fields();
    let list = List::Outline;
    let mut all = vec!["channel".to_owned(), "Scene".into(), "Fields".into()];
    all.extend((0..202).map(|i| format!("f{i}")));
    let last = [
        "Time",
        "Cells",
        "Sinusoids",
        "Perfusion",
        "Pharmacokinetics",
    ];
    focus(&mut h, list, "channel");
    let walk = |h: &mut Window, modifiers: Modifiers| {
        let mut seen = vec![list.focused_name(h)];
        // (what adds a section stands between two rows)
        for _ in 0..240 {
            h.key_press_modifiers(modifiers, Key::Tab);
            h.step();
            let name = list.focused_name(h);
            if !name.is_empty() {
                seen.push(name.clone());
            }
            if name == "Result" && modifiers.is_none() || name == "channel" {
                break;
            }
        }
        seen
    };
    let seen = walk(&mut h, Modifiers::NONE);
    assert_eq!(seen[..all.len().min(seen.len())], all);
    for name in last {
        let row = h.query_by_role_and_label(Role::ListItem, name);
        if row.is_some() {
            assert!(seen.iter().any(|s| s == name), "{name} is passed over");
        }
    }
    assert_eq!(list.focused_in_sight(&mut h), "Result");
    let mut back = walk(&mut h, Modifiers::SHIFT);
    back.reverse();
    assert_eq!(back, seen);
    assert_eq!(list.focused_in_sight(&mut h), "channel");
}

#[test]
fn tab_reaches_every_message() {
    let (_root, mut h, places) = many_messages();
    let list = List::Messages;
    focus(&mut h, list, &places[0]);
    for place in &places[1..] {
        h.key_press(Key::Tab);
        h.step();
        let name = list.focused_name(&h);
        assert!(name.contains(place), "{name:?} is not at {place}");
    }
    list.focused_in_sight(&mut h);
}

#[test]
fn a_row_scrolled_out_of_sight_keeps_the_focus() {
    let (_root, h) = many_fields();
    let (_other, messages, places) = many_messages();
    let start = ["f5".to_owned(), places[2].clone()];
    let next = ["f6".to_owned(), places[3].clone()];
    let lists = [(List::Outline, h), (List::Messages, messages)];
    for (((list, mut h), start), next) in lists.into_iter().zip(start).zip(next) {
        focus(&mut h, list, &start);
        list.wheel(&mut h, -2500.0);
        let (name, rect) = list.focused(&h).expect("it keeps the focus");
        assert!(name.contains(&start), "{name}");
        assert!(rect.bottom() < list.sight().start, "{list:?}: {rect:?}");
        // also while another window is in front
        h.input_mut().focused = false;
        wait(&mut h);
        h.input_mut().focused = true;
        h.step();
        press(&mut h, Key::ArrowDown, 1);
        let name = list.focused_in_sight(&mut h);
        assert!(name.contains(&next), "{name}");
    }
}

#[test]
fn a_row_that_gets_the_focus_is_scrolled_into_sight() {
    let (_root, mut h) = many_fields();
    let list = List::Outline;
    focus(&mut h, list, "f5");
    list.wheel(&mut h, -2500.0);
    h.key_press(Key::Tab);
    h.step();
    assert_eq!(list.focused_in_sight(&mut h), "f6");
    list.wheel(&mut h, -2500.0);
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    h.step();
    h.step();
    assert_eq!(list.focused_in_sight(&mut h), "f5");
}

#[test]
fn a_row_keeps_the_focus_as_rows_come_before_it() {
    let (_root, mut h) = many_fields();
    let list = List::Outline;
    focus(&mut h, list, "Scene");
    press(&mut h, Key::End, 1);
    list.wheel(&mut h, 1e6);
    let more = (0..230).map(|i| json!({"id": format!("g{i}"), "diffusion": 1}));
    h.state_mut().edit_study(set("/fields", more.collect()));
    settle(&mut h);
    assert_eq!(list.focused_name(&h), "Result");
    press(&mut h, Key::ArrowUp, 1);
    list.focused_in_sight(&mut h);
}

#[test]
fn a_message_scrolls_the_outline_to_its_field_and_marks_it() {
    let (_root, path) = changed_channel(|study| {
        let fields = (0..202).map(|i| json!({"id": format!("f{i}"), "diffusion": 1}));
        study["fields"] = fields.collect();
        study["fields"][180]["diffusion"] = json!(-1);
    });
    let mut h = opened_sized(&path, SIZE);
    assert!(h.query_by_role_and_label(Role::ListItem, "f180").is_none());
    open_messages(&mut h);
    let message = h
        .query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.contains("Field f180 \u{203a} diffusion"));
    click(&mut h, &message.expect("the message"));
    settle(&mut h);
    let field = At::new(Part::Study, "/fields/180");
    assert_eq!(h.state().builder().unwrap().selected, field);
    let row = h.get_by_role_and_label(Role::ListItem, "f180");
    let rect = row.rect();
    assert!(rect.top() >= 40.0 && rect.bottom() <= 450.0, "{rect:?}");
    let node = row.accesskit_node();
    assert!(
        node.is_selected() == Some(true) || node.toggled() == Some(egui::accesskit::Toggled::True)
    );
    let mut results = SnapshotResults::new();
    snapshot(&mut h, &mut results, "builder_far_field_dark");
    // the row the keys lead to is clear of the edge
    focus(&mut h, List::Outline, "f180");
    press(&mut h, Key::ArrowDown, 20);
    h.state_mut().set_light();
    snapshot(&mut h, &mut results, "builder_far_field_light");
    compare(results);
    // it is led there once: the wheel is free after that
    h.event(egui::Event::PointerMoved(egui::pos2(60.0, 200.0)));
    List::Outline.wheel(&mut h, 1e6);
    settle(&mut h);
    assert!(h.query_by_role_and_label(Role::ListItem, "f180").is_none());
}

#[test]
fn on_a_phone_the_keys_of_the_parts_choose_their_tabs() {
    let (_root, path) = changed_channel(|study| study["time"]["dt"] = json!(0));
    let mut h = opened_sized(&path, [390.0, 760.0]);
    let message = |h: &Window| says(h, "Error, Time \u{203a} dt");
    assert!(!message(&h));
    // (and it stays there when it is pressed again)
    for _ in 0..2 {
        open_messages(&mut h);
        assert!(message(&h));
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    settle(&mut h);
    assert!(!message(&h));
    h.get_by_role_and_label(Role::ListItem, "Cells");
    h.key_press_modifiers(Modifiers::COMMAND, Key::I);
    settle(&mut h);
    assert!(h.query_by_role_and_label(Role::ListItem, "Cells").is_none());
    assert!(!message(&h));
}

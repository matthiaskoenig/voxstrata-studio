//! The viewer's gestures on Studio's views: the mouse, the keys and touch (handed to egui as its
//! integrations hand them: each touch as such, the first one also as the pointer), a key with
//! Alt, Ctrl or Cmd left to the browser or the system, the probe following a view under a
//! resting pointer, scrubbing, playback held while the window is hidden and a run followed all
//! the same (in eframe's `logic` alone), and the pictures at device-pixel ratios 1 and 2.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::settle;
use egui::accesskit::Role;
use egui::{
    Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, TouchDeviceId,
    TouchId, TouchPhase, Vec2, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use voxstrata_io::testing::Result5Builder;
use voxstrata_studio::StudioApp;

/// The output times of the store.
const TIMES: [f64; 6] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];

/// The middle of the store's box, um: where its views are fitted to.
const FITTED: [f64; 3] = [74.0, 84.0, 62.0];

/// A store of 32 x 32 x 16 voxels (from 10, 20, 30 um, as the builder places them) of 4 um whose glucose grows along every axis and in time.
fn builder() -> Result5Builder {
    Result5Builder::new([32, 32, 16], 4.0, &TIMES).field("glucose", "mM", |t, z, y, x| {
        (t * 8 + x + y + z) as f32 / 10.0
    })
}

fn store_of(b: &Result5Builder) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.zarr");
    b.write(&path);
    (dir, path)
}

/// The window on the store at `path`, as its link opens it, at `ppp` device pixels a point.
fn window(path: &Path, ppp: f32) -> Harness<'static, StudioApp> {
    let link = format!("?store={}", path.display());
    Harness::builder()
        .with_size([1280.0, 800.0])
        .with_pixels_per_point(ppp)
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe(move |cc| StudioApp::open_link(cc, &link).expect("the window"))
}

/// The canvas of the first panel.
fn canvas(h: &Harness<'static, StudioApp>) -> egui::Rect {
    h.get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .rect()
}

/// The first panel shown in 3D.
fn to_3d(h: &mut Harness<'static, StudioApp>) {
    h.get_by_role_and_label(Role::Tab, "3D").click();
    settle(h);
}

/// A frame of `events`, all at once.
fn frame(h: &mut Harness<'static, StudioApp>, events: impl IntoIterator<Item = Event>) {
    h.input_mut().events.extend(events);
    h.step();
}

/// Frames without input, `n` of them.
fn idle(h: &mut Harness<'static, StudioApp>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

fn button(pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers,
    }
}

/// A drag of the mouse's `b` from `from` by `by`, over four frames, with `modifiers` held.
fn drag(
    h: &mut Harness<'static, StudioApp>,
    from: Pos2,
    by: Vec2,
    b: PointerButton,
    modifiers: Modifiers,
) {
    frame(
        h,
        [
            Event::ModifiersChanged(modifiers),
            Event::PointerMoved(from),
            button(from, b, true, modifiers),
        ],
    );
    for i in 1..=4 {
        frame(h, [Event::PointerMoved(from + by * (i as f32 / 4.0))]);
    }
    frame(
        h,
        [
            button(from + by, b, false, modifiers),
            Event::ModifiersChanged(Modifiers::NONE),
        ],
    );
}

/// `count` clicks of the mouse at `at`, in one frame (two: a double click).
fn click(h: &mut Harness<'static, StudioApp>, at: Pos2, count: usize) {
    let mut events = vec![Event::PointerMoved(at)];
    for _ in 0..count {
        events.push(button(at, PointerButton::Primary, true, Modifiers::NONE));
        events.push(button(at, PointerButton::Primary, false, Modifiers::NONE));
    }
    frame(h, events);
}

/// The wheel turned by `dy` points over `at`, and the frames its smooth scroll takes.
fn wheel(h: &mut Harness<'static, StudioApp>, at: Pos2, dy: f32) {
    frame(
        h,
        [
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0.0, dy),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            },
        ],
    );
    idle(h, 8);
}

/// The events of touch `id` at `pos` in `phase`, as egui's integrations send them: the touch,
/// and for the first finger (`primary`) the pointer too (released and gone at its end).
fn touch(id: u64, phase: TouchPhase, pos: Pos2, primary: bool) -> Vec<Event> {
    let mut events = vec![Event::Touch {
        device_id: TouchDeviceId(0),
        id: TouchId(id),
        phase,
        pos,
        force: None,
    }];
    if primary {
        match phase {
            TouchPhase::Start => {
                events.push(Event::PointerMoved(pos));
                events.push(button(pos, PointerButton::Primary, true, Modifiers::NONE));
            }
            TouchPhase::Move => events.push(Event::PointerMoved(pos)),
            TouchPhase::End | TouchPhase::Cancel => {
                events.push(button(pos, PointerButton::Primary, false, Modifiers::NONE));
                events.push(Event::PointerGone);
            }
        }
    }
    events
}

/// A tap of one finger at `at`.
fn tap(h: &mut Harness<'static, StudioApp>, at: Pos2) {
    frame(h, touch(1, TouchPhase::Start, at, true));
    frame(h, touch(1, TouchPhase::End, at, true));
}

/// Step until `done` (or fail after `seconds`).
fn until(
    h: &mut Harness<'static, StudioApp>,
    seconds: u64,
    what: &str,
    done: impl Fn(&Harness<'static, StudioApp>) -> bool,
) {
    let start = Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < Duration::from_secs(seconds),
            "waited {seconds} s for {what}: {}",
            h.state().unsettled()
        );
        common::step(h);
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The 2D framing (none: fitted).
fn view2d(h: &Harness<'static, StudioApp>) -> Option<voxstrata_doc::View2d> {
    h.state().document().shared.view2d
}

/// The 3D camera (none: fitted).
fn camera(h: &Harness<'static, StudioApp>) -> Option<voxstrata_doc::CameraState> {
    h.state().document().shared.camera
}

/// Whether the node `label` of `role` has the keyboard's focus.
fn focused(h: &Harness<'static, StudioApp>, role: Role, label: &str) -> bool {
    h.get_by_role_and_label(role, label)
        .accesskit_node()
        .is_focused()
}

#[test]
fn mouse_drag_wheel_and_double_click() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    let centre = canvas(&h).center();
    // 2D: a drag pans, the picture following the pointer
    drag(
        &mut h,
        centre,
        vec2(40.0, 0.0),
        PointerButton::Primary,
        Modifiers::NONE,
    );
    let panned = view2d(&h).expect("a drag pans");
    assert!(
        (panned.centre_um[0] - (FITTED[0] - 40.0 * panned.um_per_point)).abs() < 1e-6,
        "{panned:?}"
    );
    // so does a right drag
    drag(
        &mut h,
        centre,
        vec2(-40.0, 0.0),
        PointerButton::Secondary,
        Modifiers::NONE,
    );
    let back = view2d(&h).expect("panned");
    assert!((back.centre_um[0] - FITTED[0]).abs() < 1e-6, "{back:?}");
    // the wheel zooms in about the pointer
    wheel(&mut h, centre, 120.0);
    let zoomed = view2d(&h).expect("zoomed");
    assert!(zoomed.um_per_point < back.um_per_point, "{zoomed:?}");
    // a double click fits
    click(&mut h, centre, 2);
    idle(&mut h, 2);
    assert_eq!(view2d(&h), None, "a double click fits");

    // 3D: a drag turns, about the target
    to_3d(&mut h);
    assert_eq!(camera(&h), None, "fitted");
    drag(
        &mut h,
        centre,
        vec2(60.0, 0.0),
        PointerButton::Primary,
        Modifiers::NONE,
    );
    settle(&mut h);
    let turned = camera(&h).expect("a drag turns");
    assert_eq!(turned.target, FITTED, "a turn keeps the target");
    // Shift and a drag pans: the target moves, the angles stay
    drag(
        &mut h,
        centre,
        vec2(60.0, 0.0),
        PointerButton::Primary,
        Modifiers::SHIFT,
    );
    settle(&mut h);
    let shifted = camera(&h).expect("panned");
    assert_ne!(shifted.target, turned.target, "Shift and a drag pans");
    assert!(
        (shifted.yaw - turned.yaw).abs() < 1e-6 && (shifted.pitch - turned.pitch).abs() < 1e-6,
        "Shift and a drag turns nothing: {turned:?} to {shifted:?}"
    );
    // so does a right drag
    drag(
        &mut h,
        centre,
        vec2(0.0, 40.0),
        PointerButton::Secondary,
        Modifiers::NONE,
    );
    settle(&mut h);
    let right = camera(&h).expect("panned");
    assert_ne!(right.target, shifted.target, "a right drag pans");
    assert!((right.yaw - shifted.yaw).abs() < 1e-6);
    // the wheel zooms
    wheel(&mut h, centre, 120.0);
    let nearer = camera(&h).expect("zoomed");
    assert!(nearer.distance < right.distance, "{nearer:?}");
    // a double click resets
    click(&mut h, centre, 2);
    settle(&mut h);
    assert_eq!(camera(&h), None, "a double click resets");
    assert!(h.state().pinned().is_empty(), "a double click pins nothing");
}

#[test]
fn keys_pan_zoom_fit_and_reset() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    let centre = canvas(&h).center();
    // the pointer resting on a view: its keys are the view's
    frame(&mut h, [Event::PointerMoved(centre)]);
    h.key_press(Key::ArrowRight);
    h.step();
    let panned = view2d(&h).expect("an arrow pans the view under the pointer");
    assert!(panned.centre_um[0] > FITTED[0], "{panned:?}");
    h.key_press(Key::Plus);
    h.step();
    let zoomed = view2d(&h).expect("zoomed");
    assert!(zoomed.um_per_point < panned.um_per_point);
    h.key_press(Key::Num0);
    h.step();
    assert_eq!(view2d(&h), None, "0 fits");
    // the pointer away and no view focused: no view's
    frame(&mut h, [Event::PointerGone]);
    h.key_press(Key::ArrowRight);
    h.step();
    assert_eq!(view2d(&h), None, "an arrow with no view under the pointer");

    // a slider with the focus keeps its keys, the pointer resting on the view or not
    h.get_by_role_and_label(Role::Slider, "Slice position")
        .focus();
    idle(&mut h, 2);
    frame(&mut h, [Event::PointerMoved(centre)]);
    let at = h.state().slice_position();
    h.key_press(Key::ArrowLeft);
    h.step();
    assert_ne!(h.state().slice_position(), at, "the slider takes the arrow");
    assert_eq!(view2d(&h), None, "and the view not");
    // so does the time slider: Home is its first time, not the view's fit
    h.get_by_role_and_label(Role::Slider, "Time").focus();
    idle(&mut h, 2);
    h.key_press(Key::End);
    h.step();
    assert_eq!(h.state().time(), TIMES.len() - 1);
    frame(&mut h, [Event::PointerGone]);
    // (the view moved by its own focus first)
    h.get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .focus();
    idle(&mut h, 2);
    h.key_press(Key::ArrowDown);
    h.step();
    assert!(view2d(&h).is_some(), "the focused view's arrow");
    h.get_by_role_and_label(Role::Slider, "Time").focus();
    idle(&mut h, 2);
    frame(&mut h, [Event::PointerMoved(centre)]);
    h.key_press(Key::Home);
    h.step();
    assert_eq!(h.state().time(), 0, "Home on the time slider");
    assert!(view2d(&h).is_some(), "Home on the time slider fits nothing");
    // a number field keeps its arrows
    h.get_by_label("Range from").focus();
    idle(&mut h, 2);
    let framed = view2d(&h);
    h.key_press(Key::ArrowUp);
    h.key_press(Key::ArrowRight);
    h.step();
    assert_eq!(view2d(&h), framed, "the arrows of a number field");
    // a focused view's Home fits it, and the time stays
    h.get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .focus();
    idle(&mut h, 2);
    h.state_mut().set_time(2);
    h.step();
    h.key_press(Key::Home);
    h.step();
    assert_eq!(view2d(&h), None, "Home on the view fits it");
    assert_eq!(h.state().time(), 2, "and the time stays");

    // 3D: the arrows turn, with Shift they pan, + and - zoom, Home or 0 resets
    to_3d(&mut h);
    h.get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .focus();
    idle(&mut h, 2);
    h.key_press(Key::ArrowRight);
    h.step();
    let turned = camera(&h).expect("an arrow turns");
    assert_eq!(turned.target, FITTED);
    assert!(
        focused(&h, Role::Canvas, "Panel 1: glucose"),
        "the arrow keeps the focus"
    );
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
    h.step();
    let shifted = camera(&h).expect("panned");
    assert_ne!(shifted.target, turned.target, "Shift and an arrow pans");
    assert!((shifted.yaw - turned.yaw).abs() < 1e-6);
    h.key_press(Key::Plus);
    h.step();
    let nearer = camera(&h).expect("zoomed");
    assert!(nearer.distance < shifted.distance);
    h.key_press(Key::Minus);
    h.step();
    let farther = camera(&h).expect("zoomed");
    assert!((farther.distance - shifted.distance).abs() < 1e-3);
    h.key_press(Key::Home);
    h.step();
    assert_eq!(camera(&h), None, "Home resets the 3D view");
    h.key_press(Key::ArrowLeft);
    h.step();
    assert!(camera(&h).is_some());
    h.key_press(Key::Num0);
    h.step();
    assert_eq!(camera(&h), None, "0 resets the 3D view");
    // with the pointer away and nothing focused, Home is no view's
    h.key_press(Key::ArrowLeft);
    h.step();
    let moved = camera(&h).expect("turned");
    frame(&mut h, [Event::PointerGone]);
    h.get_by_role_and_label(Role::Slider, "Time").focus();
    idle(&mut h, 2);
    h.key_press(Key::Escape);
    h.step();
    h.key_press(Key::Home);
    h.step();
    assert_eq!(
        camera(&h),
        Some(moved),
        "Home with no view under the pointer"
    );
}

#[test]
fn keys_with_alt_ctrl_or_cmd_are_left_to_the_browser() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    let centre = canvas(&h).center();
    // (Alt and an arrow: back or forward; Ctrl or Cmd and 0: the browser's zoom)
    let held = [Modifiers::ALT, Modifiers::CTRL, Modifiers::COMMAND];
    let keys = [
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::Home,
        Key::Num0,
        Key::Plus,
        Key::Minus,
    ];
    // the pointer resting on the view
    frame(&mut h, [Event::PointerMoved(centre)]);
    for modifiers in held {
        for key in keys {
            h.key_press_modifiers(modifiers, key);
            h.step();
            assert_eq!(
                view2d(&h),
                None,
                "{modifiers:?} and {key:?} are not the view's"
            );
        }
    }
    // the focused 3D view
    to_3d(&mut h);
    h.get_by_role_and_label(Role::Canvas, "Panel 1: glucose")
        .focus();
    idle(&mut h, 2);
    for modifiers in held {
        for key in keys {
            h.key_press_modifiers(modifiers, key);
            h.step();
            assert_eq!(
                camera(&h),
                None,
                "{modifiers:?} and {key:?} are not the view's"
            );
        }
    }
    // a key of the view with Alt left to the browser: no event of it taken
    frame(
        &mut h,
        [Event::Key {
            key: Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::ALT,
        }],
    );
    assert!(
        h.ctx.input(|i| i.events.iter().any(|e| matches!(
            e,
            Event::Key {
                key: Key::ArrowLeft,
                ..
            }
        ))),
        "Alt and an arrow kept for the browser"
    );
    // Shift and an arrow is still the view's: a pan
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
    h.step();
    assert!(camera(&h).is_some(), "Shift and an arrow pans");
}

#[test]
fn the_time_slider_takes_home_and_end() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    h.get_by_role_and_label(Role::Slider, "Time").focus();
    idle(&mut h, 2);
    h.key_press(Key::End);
    h.step();
    assert_eq!(h.state().time(), TIMES.len() - 1, "End: the last time");
    h.key_press(Key::Home);
    h.step();
    assert_eq!(h.state().time(), 0, "Home: the first");
    h.key_press(Key::ArrowRight);
    h.step();
    h.key_press(Key::ArrowRight);
    h.step();
    assert_eq!(h.state().time(), 2, "the arrows step");
    assert!(
        focused(&h, Role::Slider, "Time"),
        "the arrows keep the focus on the slider"
    );
    h.key_press(Key::ArrowLeft);
    h.step();
    assert_eq!(h.state().time(), 1);
    assert!(focused(&h, Role::Slider, "Time"));
    assert_eq!(view2d(&h), None, "the view's keys are not the slider's");
    // with Alt, Ctrl or Cmd they are the browser's or the system's
    for modifiers in [Modifiers::ALT, Modifiers::CTRL, Modifiers::COMMAND] {
        for key in [Key::ArrowRight, Key::ArrowLeft, Key::End, Key::Home] {
            h.key_press_modifiers(modifiers, key);
            h.step();
            assert_eq!(h.state().time(), 1, "{modifiers:?} and {key:?}");
        }
    }
}

#[test]
fn one_finger_turns_two_pinch_and_pan() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    let centre = canvas(&h).center();
    // 2D: one finger pans
    frame(&mut h, touch(1, TouchPhase::Start, centre, true));
    for i in 1..=4 {
        let at = centre + vec2(10.0 * i as f32, 0.0);
        frame(&mut h, touch(1, TouchPhase::Move, at, true));
    }
    frame(
        &mut h,
        touch(1, TouchPhase::End, centre + vec2(40.0, 0.0), true),
    );
    let panned = view2d(&h).expect("one finger pans the slice");
    assert!(panned.centre_um[0] < FITTED[0], "{panned:?}");
    settle(&mut h);

    to_3d(&mut h);
    // one finger turns
    frame(&mut h, touch(1, TouchPhase::Start, centre, true));
    for i in 1..=4 {
        let at = centre + vec2(15.0 * i as f32, 0.0);
        frame(&mut h, touch(1, TouchPhase::Move, at, true));
    }
    frame(
        &mut h,
        touch(1, TouchPhase::End, centre + vec2(60.0, 0.0), true),
    );
    settle(&mut h);
    let turned = camera(&h).expect("one finger turns");
    assert_eq!(turned.target, FITTED);
    assert!(h.state().pinned().is_empty(), "a turn pins nothing");
    // two fingers apart: a pinch zooms in, and turns nothing
    let (a, b) = (centre - vec2(40.0, 0.0), centre + vec2(40.0, 0.0));
    frame(&mut h, touch(1, TouchPhase::Start, a, true));
    frame(&mut h, touch(2, TouchPhase::Start, b, false));
    for i in 1..=4 {
        let d = vec2(10.0 * i as f32, 0.0);
        let mut events = touch(1, TouchPhase::Move, a - d, true);
        events.extend(touch(2, TouchPhase::Move, b + d, false));
        frame(&mut h, events);
    }
    let pinched = camera(&h).expect("pinched");
    assert!(pinched.distance < turned.distance, "{pinched:?}");
    assert!(
        (pinched.yaw - turned.yaw).abs() < 1e-6 && (pinched.pitch - turned.pitch).abs() < 1e-6,
        "a pinch turns nothing: {turned:?} to {pinched:?}"
    );
    // two fingers moved together pan
    let (a, b) = (a - vec2(40.0, 0.0), b + vec2(40.0, 0.0));
    for i in 1..=4 {
        let d = vec2(0.0, 10.0 * i as f32);
        let mut events = touch(1, TouchPhase::Move, a + d, true);
        events.extend(touch(2, TouchPhase::Move, b + d, false));
        frame(&mut h, events);
    }
    let pan = camera(&h).expect("panned");
    assert_ne!(pan.target, pinched.target, "two fingers pan");
    assert!(
        (pan.yaw - turned.yaw).abs() < 1e-6 && (pan.pitch - turned.pitch).abs() < 1e-6,
        "a pan of two fingers turns nothing: {turned:?} to {pan:?}"
    );
    let d = vec2(0.0, 40.0);
    let mut events = touch(2, TouchPhase::End, b + d, false);
    events.extend(touch(1, TouchPhase::End, a + d, true));
    frame(&mut h, events);
    settle(&mut h);
    assert!(h.state().pinned().is_empty(), "a pinch pins nothing");
    // a double tap resets
    let mut events = touch(1, TouchPhase::Start, centre, true);
    events.extend(touch(1, TouchPhase::End, centre, true));
    events.extend(touch(1, TouchPhase::Start, centre, true));
    events.extend(touch(1, TouchPhase::End, centre, true));
    frame(&mut h, events);
    settle(&mut h);
    assert_eq!(camera(&h), None, "a double tap resets");
    assert!(h.state().pinned().is_empty(), "a double tap pins nothing");
}

#[test]
fn a_tap_highlights_a_marker_and_a_second_removes_it() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    let rect = canvas(&h);
    // a tap pins, and the address holds the point
    let at = rect.center() + vec2(-60.0, -30.0);
    tap(&mut h, at);
    until(&mut h, 60, "the point of a tap", |h| {
        h.state().pinned().len() == 1
    });
    until(&mut h, 20, "the address", |h| {
        h.state().address().contains("pins=")
    });
    settle(&mut h);
    let marker = |h: &Harness<'static, StudioApp>| {
        h.state()
            .panel_chrome(0)
            .and_then(|c| c.markers.first().copied())
            .map(|m| m.at)
    };
    let on = marker(&h).expect("its marker");
    assert!(
        on.distance(at) < 2.0,
        "the marker {on:?} where tapped {at:?}"
    );
    // a tap on its marker (a fingertip off its middle) highlights it and keeps it
    tap(&mut h, on + vec2(12.0, 0.0));
    idle(&mut h, 4);
    assert_eq!(h.state().highlighted(), Some(1), "highlighted");
    assert_eq!(h.state().pinned().len(), 1, "a first tap removes nothing");
    // a second tap removes it, and the address lets it go
    tap(&mut h, on);
    idle(&mut h, 2);
    assert!(h.state().pinned().is_empty(), "a second tap removes it");
    assert_eq!(h.state().highlighted(), None);
    until(&mut h, 20, "the address", |h| {
        !h.state().address().contains("pins=")
    });
    // a tap elsewhere ends a highlight
    tap(&mut h, at);
    until(&mut h, 60, "the point of a tap", |h| {
        h.state().pinned().len() == 1
    });
    settle(&mut h);
    let on = marker(&h).expect("its marker");
    tap(&mut h, on);
    idle(&mut h, 4);
    assert_eq!(h.state().highlighted(), Some(1));
    tap(&mut h, rect.center() + vec2(60.0, 40.0));
    idle(&mut h, 2);
    assert_eq!(h.state().highlighted(), None, "a tap elsewhere ends it");
    until(&mut h, 60, "the second point", |h| {
        h.state().pinned().len() == 2
    });
    // the mouse removes a point at its first click
    settle(&mut h);
    let on = marker(&h).expect("its marker");
    click(&mut h, on, 1);
    idle(&mut h, 2);
    assert_eq!(
        h.state().pinned().len(),
        1,
        "a click on a marker removes it"
    );
}

#[test]
fn the_probe_follows_the_view_under_a_resting_pointer() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    let centre = canvas(&h).center();
    frame(&mut h, [Event::PointerMoved(centre)]);
    until(&mut h, 60, "the probe", |h| {
        h.state().probe_point().is_some()
    });
    settle(&mut h);
    let (panel, before) = h.state().probe_point().expect("read");
    assert_eq!(panel, 0);
    // the view pans under the resting pointer: the probe reads what lies under it now
    h.key_press(Key::ArrowRight);
    h.step();
    until(&mut h, 60, "the probe to follow", |h| {
        h.state()
            .probe_point()
            .is_some_and(|(_, p)| (p[0] - before[0]).abs() > 1.0)
    });
    let (_, after) = h.state().probe_point().expect("read");
    let framing = view2d(&h).expect("panned");
    assert!(
        (after[0] - framing.centre_um[0]).abs() < 4.0,
        "the probe at {after:?}, the view's middle at {framing:?}"
    );
    // so in 3D, the view turning under it
    to_3d(&mut h);
    frame(&mut h, [Event::PointerMoved(centre)]);
    until(&mut h, 60, "the probe in 3D", |h| {
        h.state().probe_point().is_some()
    });
    settle(&mut h);
    let (_, before) = h.state().probe_point().expect("read");
    for _ in 0..3 {
        h.key_press(Key::ArrowRight);
        h.step();
    }
    until(&mut h, 60, "the probe to follow the turn", |h| {
        h.state().probe_point().is_some_and(|(_, p)| p != before)
    });
    // a tap reads where it tapped, the pointer gone with the finger
    frame(&mut h, [Event::PointerGone]);
    settle(&mut h);
    assert_eq!(h.state().probe_point(), None, "the pointer away");
    tap(&mut h, centre);
    until(&mut h, 60, "the probe of a tap", |h| {
        h.state().probe_point().is_some()
    });
}

/// The first panel's picture: as its renderer draws it again, or where a render worker draws
/// it, as the window shows it.
fn panel_picture(h: &mut Harness<'static, StudioApp>) -> image::RgbaImage {
    if let Some(picture) = h.state_mut().capture_panel(0) {
        return picture;
    }
    let rect = h
        .get_all_by_role(Role::Canvas)
        .next()
        .expect("a panel")
        .rect();
    let ppp = h.ctx.pixels_per_point();
    let window = h.render().expect("the window's picture");
    image::imageops::crop_imm(
        &window,
        (rect.left() * ppp) as u32,
        (rect.top() * ppp) as u32,
        (rect.width() * ppp) as u32,
        (rect.height() * ppp) as u32,
    )
    .to_image()
}

/// The time rail of `h` scrubbed: dragged from the first time to the last and back to time 3,
/// a frame at each time and none waiting for it; the picture drawn after it is the one of a
/// window `open` opens and shows time 3 in.
fn assert_scrubbed(open: impl Fn() -> Harness<'static, StudioApp>, what: &str) {
    let mut reference = open();
    settle(&mut reference);
    reference.state_mut().set_time(3);
    frame(&mut reference, [Event::PointerGone]);
    settle(&mut reference);
    let wanted = panel_picture(&mut reference);
    drop(reference);

    let mut h = open();
    settle(&mut h);
    let rail = h.get_by_role_and_label(Role::Slider, "Time").rect();
    let x_of = |t: usize| rail.left() + rail.width() * t as f32 / (TIMES.len() - 1) as f32;
    let at = |t: usize| Pos2::new(x_of(t), rail.top() + 10.0);
    frame(
        &mut h,
        [
            Event::PointerMoved(at(0)),
            button(at(0), PointerButton::Primary, true, Modifiers::NONE),
        ],
    );
    for t in [1, 2, 3, 4, 5, 4, 3] {
        frame(&mut h, [Event::PointerMoved(at(t))]);
        assert_eq!(h.state().time(), t, "{what}: scrubbed to {t}");
    }
    frame(
        &mut h,
        [
            button(at(3), PointerButton::Primary, false, Modifiers::NONE),
            Event::PointerGone,
        ],
    );
    settle(&mut h);
    assert_eq!(h.state().time(), 3, "{what}: the time let go of");
    let drawn = panel_picture(&mut h);
    assert_eq!(drawn.dimensions(), wanted.dimensions());
    assert!(
        drawn == wanted,
        "{what}: the picture after the scrub is not of the time let go of"
    );
}

#[test]
fn scrubbing_draws_the_last_requested_time() {
    // of voxels, whose bricks of each time come in
    let (_dir, path) = store_of(&builder());
    assert_scrubbed(|| window(&path, 1.0), "voxels");
    // of a mesh, whose values of each time are read and made off the frame
    let dir = tempfile::tempdir().unwrap();
    let mesh = dir.path().join("cubes.zarr");
    voxstrata_io::testing::Result4Builder::cubes([6, 6, 6], 10.0, &TIMES)
        .field("ramp", |t, p| p[0] / 60.0 + f64::from(t))
        .write(&mesh);
    assert_scrubbed(
        || {
            let mesh = mesh.clone();
            Harness::builder()
                .with_size([1280.0, 800.0])
                .with_max_steps(64)
                .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
                .build_eframe(move |cc| {
                    let dataset =
                        voxstrata_studio::Dataset::open(&mesh, Some("ramp")).expect("the store");
                    StudioApp::new(cc, dataset).expect("the window")
                })
        },
        "a mesh",
    );
    // drawn by a render worker, whose pictures come back a frame or more later
    assert_scrubbed(
        || {
            let path = path.clone();
            Harness::builder()
                .with_size([1280.0, 800.0])
                .with_max_steps(64)
                .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
                .build_eframe(move |cc| {
                    let dataset =
                        voxstrata_studio::Dataset::open(&path, Some("glucose")).expect("the store");
                    StudioApp::with_link(
                        cc,
                        dataset,
                        std::rc::Rc::new(voxstrata_studio::host::InProcess::new()),
                    )
                    .expect("the window")
                })
        },
        "drawn by a worker",
    );
}

#[test]
fn playback_holds_while_the_window_is_hidden() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    h.state_mut().set_playing(true);
    until(&mut h, 30, "playback", |h| h.state().time() >= 1);
    let hide = |h: &mut Harness<'static, StudioApp>, minimized: bool, occluded: bool| {
        let info = h
            .input_mut()
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default();
        info.minimized = Some(minimized);
        info.occluded = Some(occluded);
    };
    for (minimized, occluded) in [(true, false), (false, true)] {
        hide(&mut h, minimized, occluded);
        h.step();
        let held = h.state().time();
        // (a step is a quarter of a second: 4 s, 8 times at 2/s)
        for _ in 0..16 {
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(h.state().time(), held, "playback holds while hidden");
        assert!(h.state().playing(), "and plays on once shown");
        // shown again: on from where it held
        hide(&mut h, false, false);
        until(&mut h, 30, "playback again", |h| h.state().time() != held);
        assert_eq!(
            h.state().time(),
            (held + 1) % TIMES.len(),
            "on from where it held"
        );
    }

    // a run still being written is followed while the window is hidden
    let growing = || {
        Result5Builder::new([8, 8, 4], 4.0, &[0.0, 1.0, 2.0]).field(
            "glucose",
            "mM",
            |t, z, y, x| (t + x + y + z) as f32,
        )
    };
    let (_dir, path) = store_of(&growing().written(2));
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe({
            let path = path.clone();
            move |cc| {
                let dataset =
                    voxstrata_studio::Dataset::open(&path, Some("glucose")).expect("the store");
                StudioApp::new(cc, dataset)
                    .expect("the window")
                    .with_refresh_every(voxstrata_studio::refresh::EVERY)
            }
        });
    settle(&mut h);
    assert_eq!(h.state().time(), 1);
    hide(&mut h, true, false);
    growing().write(&path);
    until(&mut h, 20, "the next time, hidden", |h| {
        h.state().time() == 2
    });
}

/// One of eframe's passes while the window is minimised or occluded, or the page hidden: no ui
/// pass runs, only the app's `logic` (eframe's `update_logic_only`, the web runner's hidden
/// branch), its raw input given to `raw_input_hook` first; `at` s after the window began.
fn hidden_pass(h: &mut Harness<'static, StudioApp>, at: f64) {
    use eframe::App as _;
    let ctx = h.ctx.clone();
    let mut raw = egui::RawInput {
        time: Some(at),
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .minimized = Some(true);
    let mut frame = eframe::Frame::_new_kittest();
    let app = h.state_mut();
    app.raw_input_hook(&ctx, &mut raw);
    let _ = ctx.run_logic(&raw, |ctx| app.logic(ctx, &mut frame));
}

#[test]
fn a_hidden_window_follows_its_run_in_logic_alone_and_playback_waits() {
    // a run still being written, followed while eframe runs no ui pass at all
    let growing = || {
        Result5Builder::new([8, 8, 4], 4.0, &[0.0, 1.0, 2.0, 3.0]).field(
            "glucose",
            "mM",
            |t, z, y, x| (t + x + y + z) as f32,
        )
    };
    let (_dir, path) = store_of(&growing().written(2));
    let mut h = Harness::builder()
        .with_size([1280.0, 800.0])
        .with_max_steps(64)
        .wgpu_setup(voxstrata_studio::test_adapter::wgpu_setup())
        .build_eframe({
            let path = path.clone();
            move |cc| {
                let dataset =
                    voxstrata_studio::Dataset::open(&path, Some("glucose")).expect("the store");
                StudioApp::new(cc, dataset)
                    .expect("the window")
                    .with_refresh_every(voxstrata_studio::refresh::EVERY)
            }
        });
    settle(&mut h);
    assert_eq!(h.state().time(), 1);
    let passes = h.ctx.cumulative_pass_nr();
    let mut at = h.ctx.input(|i| i.time);
    growing().written(3).write(&path);
    let start = Instant::now();
    while h.state().time() != 2 {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the next time, hidden: at {}",
            h.state().time()
        );
        at += 0.25;
        hidden_pass(&mut h, at);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(h.ctx.cumulative_pass_nr(), passes, "no ui pass ran");
    // the rest written while hidden: shown again, the view is at the newest
    growing().write(&path);
    let start = Instant::now();
    while h.state().time() != 3 {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "the last time, hidden: at {}",
            h.state().time()
        );
        at += 0.25;
        hidden_pass(&mut h, at);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.step();
    assert_eq!(h.state().time(), 3, "shown, at the newest time");

    // playback, in the ui pass, waits while only logic runs, and plays on from there
    h.state_mut().set_playing(true);
    until(&mut h, 30, "playback", |h| h.state().time() == 0);
    let held = h.state().time();
    for _ in 0..16 {
        at += 0.25;
        hidden_pass(&mut h, at);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(h.state().time(), held, "playback holds while hidden");
    until(&mut h, 30, "playback again", |h| h.state().time() != held);
    assert_eq!(h.state().time(), held + 1, "on from where it held");
}

/// What a window shows of its first panel: the point pinned, the point probed, where the marker
/// is drawn, and the picture.
struct Shown {
    pin: [f64; 3],
    probe: [f64; 3],
    marker: Pos2,
    picture: image::RgbaImage,
}

/// What the first panel of `h` shows with the pointer resting at `probe`.
fn shown(h: &mut Harness<'static, StudioApp>, probe: Pos2) -> Shown {
    frame(h, [Event::PointerMoved(probe)]);
    until(h, 60, "the probe", |h| h.state().probe_point().is_some());
    settle(h);
    Shown {
        pin: h.state().pinned()[0],
        probe: h.state().probe_point().expect("read").1,
        marker: h.state().panel_chrome(0).expect("chrome").markers[0].at,
        picture: h.state_mut().capture_panel(0).expect("the picture"),
    }
}

/// Assert `two`, drawn at twice the pixels of `one`, shows what `one` does: the same points,
/// the marker at the same place, each two by two of its pixels the one pixel's.
fn assert_same(one: &Shown, two: &Shown, what: &str) {
    let near = |a: [f64; 3], b: [f64; 3]| (0..3).all(|i| (a[i] - b[i]).abs() <= 2.0);
    assert!(
        near(one.pin, two.pin),
        "{what}: pinned at {:?} and {:?}",
        one.pin,
        two.pin
    );
    assert!(
        near(one.probe, two.probe),
        "{what}: probed at {:?} and {:?}",
        one.probe,
        two.probe
    );
    assert!(
        one.marker.distance(two.marker) < 1.0,
        "{what}: the marker at {:?} and {:?}",
        one.marker,
        two.marker
    );
    let (a, b) = (&one.picture, &two.picture);
    assert_eq!(
        (b.width(), b.height()),
        (a.width() * 2, a.height() * 2),
        "{what}: twice the pixels"
    );
    let mut off = 0usize;
    let mut total = 0f64;
    for (x, y, p) in a.enumerate_pixels() {
        for c in 0..3 {
            let mean = (0..4)
                .map(|k| f64::from(b.get_pixel(2 * x + k % 2, 2 * y + k / 2)[c]))
                .sum::<f64>()
                / 4.0;
            let d = (mean - f64::from(p[c])).abs();
            total += d;
            if d > 24.0 {
                off += 1;
            }
        }
    }
    let n = f64::from(a.width() * a.height() * 3);
    assert!(
        total / n < 3.0 && (off as f64) < 0.01 * n,
        "{what}: the pictures differ, by {:.2} on average, {off} of {n} channels by more than 24",
        total / n
    );
}

#[test]
fn pictures_are_the_same_at_pixel_ratio_1_and_2() {
    let (_dir, voxels) = store_of(&builder());
    // a mesh of the voxels' box, its values as theirs
    let dir = tempfile::tempdir().unwrap();
    let mesh = dir.path().join("mesh.zarr");
    voxstrata_io::testing::Result4Builder::cubes([8, 8, 4], 16.0, &TIMES)
        .field("glucose", |t, p| {
            0.8 * f64::from(t) + (p[0] + p[1] + p[2]) / 40.0
        })
        .write(&mesh);
    for (path, kind) in [(voxels, "voxels"), (mesh, "a mesh")] {
        same_at_both_ratios(&path, kind);
    }
}

fn same_at_both_ratios(path: &Path, kind: &str) {
    let mut seen = Vec::new();
    for ppp in [1.0, 2.0] {
        let mut h = window(path, ppp);
        settle(&mut h);
        let rect = canvas(&h);
        // a point pinned by a click, the probe under the pointer: at the same place on the
        // screen (in points) at either ratio
        click(&mut h, rect.center() + vec2(-50.0, 30.0), 1);
        until(&mut h, 60, "the point of a click", |h| {
            h.state().pinned().len() == 1
        });
        let probe = rect.center() + vec2(40.0, -20.0);
        let slice = shown(&mut h, probe);
        to_3d(&mut h);
        let three_d = shown(&mut h, probe);
        seen.push((rect, slice, three_d));
    }
    assert_eq!(
        seen[0].0, seen[1].0,
        "{kind}: the panel takes the same points"
    );
    assert_same(&seen[0].1, &seen[1].1, &format!("the slice of {kind}"));
    assert_same(&seen[0].2, &seen[1].2, &format!("the 3D view of {kind}"));
}

#[test]
fn the_legend_of_the_points_highlights_them_and_clears_them() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    h.state_mut()
        .pin_points(&[vec![50.0, 60.0, 62.0], vec![90.0, 100.0, 62.0]]);
    until(&mut h, 60, "two points", |h| h.state().pinned().len() == 2);
    settle(&mut h);
    assert_eq!(h.state().highlighted(), None);
    // each listed with where it is; the pointer on an entry highlights its point, everywhere
    // the point shows, and leaving it ends that
    let entry = h
        .get_by_label("90.0, 100.0, 62.0\u{a0}\u{b5}m")
        .rect()
        .center();
    frame(&mut h, [Event::PointerMoved(entry)]);
    idle(&mut h, 2);
    assert_eq!(h.state().highlighted(), Some(2));
    let away = canvas(&h).center();
    frame(&mut h, [Event::PointerMoved(away)]);
    idle(&mut h, 2);
    assert_eq!(h.state().highlighted(), None);
    // the button of an entry removes its point, the one of the pane them all
    h.state_mut().pin_points(&[vec![70.0, 80.0, 62.0]]);
    until(&mut h, 60, "three points", |h| {
        h.state().pinned().len() == 3
    });
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Remove point 1")
        .click();
    idle(&mut h, 2);
    assert_eq!(h.state().pinned().len(), 2);
    h.get_by_role_and_label(Role::Button, "Clear the pinned points")
        .click();
    idle(&mut h, 2);
    assert!(h.state().pinned().is_empty());
}

#[test]
fn the_time_course_keeps_its_place_and_lanes_while_it_loads() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    h.state_mut().pin_points(&[vec![50.0, 60.0, 62.0]]);
    // every frame from the first with a lane to the last: the lane where it was
    let mut places = Vec::new();
    let start = std::time::Instant::now();
    loop {
        h.step();
        let plots = h.state().course_plots();
        if !plots.is_empty() {
            places.push(plots);
        }
        if places.len() > 3 && h.state().settled() {
            break;
        }
        assert!(start.elapsed().as_secs() < 60, "the course loads");
    }
    assert_eq!(places[0].len(), 1, "a lane for the variable");
    for p in &places {
        assert_eq!(p, &places[0], "the lane moved while its values were read");
    }
}

#[test]
fn the_time_shown_is_said_with_its_unit() {
    let (_dir, path) = store_of(&builder());
    let mut h = window(&path, 1.0);
    settle(&mut h);
    h.state_mut().set_time(2);
    settle(&mut h);
    assert!(
        h.query_by_label("2.0 s / 5 s").is_some(),
        "the time bar says the time and the last one, in seconds"
    );
    // a run of hours in hours
    let hours: Vec<f64> = (0..6).map(|i| 3600.0 * f64::from(i)).collect();
    let long =
        Result5Builder::new([32, 32, 16], 4.0, &hours)
            .field("glucose", "mM", |t, z, y, x| (t * 8 + x + y + z) as f32);
    let (_dir, path) = store_of(&long);
    let mut h = window(&path, 1.0);
    settle(&mut h);
    h.state_mut().set_time(2);
    settle(&mut h);
    assert!(h.query_by_label("2.0 h / 5 h").is_some());
}

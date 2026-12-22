//! What the views take of the keys and of touch, alike in 2D and 3D.
//!
//! A view's keys are its own while it has the keyboard's focus, or while the pointer rests on it
//! and nothing else has the focus: a text field, a number field or a slider with the focus keeps
//! its keys, so each key means one thing at a time. The arrows move the view (pan in 2D, turn in
//! 3D, with Shift pan), + and - zoom, Home or 0 fits (2D) or resets (3D) it.
//!
//! The pointer is a finger where the integration sent a touch with it ([`pointer_is_touch`]):
//! a tap is then of a fingertip, which a marker takes from further off, and which highlights a
//! marker before a second tap removes it.

use egui::{Context, Event, Id, Key, Modifiers, Response, Ui, Vec2};

/// The points a drag would move to turn or pan as an arrow does in 3D.
pub const KEY_POINTS: f32 = 20.0;

/// The factor + and - zoom by.
pub const ZOOM_STEP: f32 = 1.25;

/// How near a fingertip's tap a marker takes it, points (a mouse's: the marker's own badge).
pub const TOUCH_REACH: f32 = 20.0;

/// The keys a view took this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewKeys {
    /// The arrows pressed: x to the right, y down, a step each.
    pub arrows: Vec2,
    /// The arrows were pressed with Shift.
    pub shift: bool,
    /// The zoom steps: + in, - out.
    pub zoom: i32,
    /// Home or 0: fit (2D) or reset (3D).
    pub fit: bool,
}

/// The keys of the view whose canvas is `response`: a click or a drag focuses it; while it has
/// the focus the arrows are its own (egui moves no focus with them); it takes its keys while it
/// has the focus, or while the pointer rests on it and no other widget has the focus.
pub fn view_keys(ui: &Ui, response: &Response) -> ViewKeys {
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    if response.gained_focus() {
        // egui keeps the arrows for the canvas from its second frame with the focus: draw that
        // frame now, before the next key
        ui.ctx().request_repaint();
    }
    let focused = response.has_focus();
    if focused {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
    let resting = response.hovered() && ui.memory(|m| m.focused().is_none());
    if !focused && !resting {
        return ViewKeys::default();
    }
    ui.input_mut(|i| {
        let mut keys = ViewKeys::default();
        let arrows = [
            (Key::ArrowRight, Vec2::new(1.0, 0.0)),
            (Key::ArrowLeft, Vec2::new(-1.0, 0.0)),
            (Key::ArrowDown, Vec2::new(0.0, 1.0)),
            (Key::ArrowUp, Vec2::new(0.0, -1.0)),
        ];
        // (Shift first: a key without it matches one with it too)
        for (key, by) in arrows {
            let n = i.count_and_consume_key(Modifiers::SHIFT, key);
            if n > 0 {
                keys.arrows += by * n as f32;
                keys.shift = true;
            }
        }
        for (key, by) in arrows {
            keys.arrows += by * i.count_and_consume_key(Modifiers::NONE, key) as f32;
        }
        // + is Shift and = on many keyboards, a key of its own on others
        for (modifiers, key) in [
            (Modifiers::SHIFT, Key::Equals),
            (Modifiers::NONE, Key::Plus),
            (Modifiers::NONE, Key::Equals),
        ] {
            keys.zoom += i.count_and_consume_key(modifiers, key) as i32;
        }
        keys.zoom -= i.count_and_consume_key(Modifiers::NONE, Key::Minus) as i32;
        keys.fit =
            i.consume_key(Modifiers::NONE, Key::Home) | i.consume_key(Modifiers::NONE, Key::Num0);
        keys
    })
}

/// Whether the pointer is a finger: the last frame with pointer input also had a touch, as
/// egui's integrations send a touch with the pointer it moves (the mouse sends none).
pub fn pointer_is_touch(ctx: &Context) -> bool {
    let id = Id::unique("voxstrata-pointer-is-touch");
    let pass = ctx.cumulative_pass_nr();
    if let Some((seen, touch)) = ctx.data(|d| d.get_temp::<(u64, bool)>(id))
        && seen == pass
    {
        return touch;
    }
    let before = ctx
        .data(|d| d.get_temp::<(u64, bool)>(id))
        .is_some_and(|(_, t)| t);
    let touch = ctx.input(|i| {
        let touched = i.events.iter().any(|e| matches!(e, Event::Touch { .. }));
        let pointed = i.events.iter().any(|e| {
            matches!(
                e,
                Event::PointerMoved(_) | Event::PointerButton { .. } | Event::MouseMoved(_)
            )
        });
        if touched {
            true
        } else if pointed {
            false
        } else {
            before
        }
    });
    ctx.data_mut(|d| d.insert_temp(id, (pass, touch)));
    touch
}

/// The two-finger gesture on the view `response`, begun on it: the pinch's zoom and the
/// fingers' move (points).
pub fn two_fingers(ui: &Ui, response: &Response) -> Option<(f32, Vec2)> {
    let gesture = ui.input(egui::InputState::multi_touch)?;
    response
        .is_pointer_button_down_on()
        .then_some((gesture.zoom_delta, gesture.translation_delta))
}

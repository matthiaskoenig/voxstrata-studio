//! What the views take of the keys and of touch, alike in 2D and 3D.
//!
//! A view's keys are its own while it has the keyboard's focus, or while the pointer rests on it
//! and nothing else has the focus: a text field, a number field or a slider with the focus keeps
//! its keys, so each key means one thing at a time. The arrows move the view (pan in 2D, turn in
//! 3D, with Shift pan), + and - zoom, Home or 0 fits (2D) or resets (3D) it. A key with Alt, Ctrl or
//! Cmd is left to the browser or the system.
//!
//! The pointer is a finger where the integration sent a touch with it ([`pointer_is_touch`]):
//! a tap is then of a fingertip, which a marker takes from further off, and which highlights a
//! marker before a second tap removes it.

use egui::{Context, Event, Id, Key, Response, Ui, Vec2};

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
        for (key, by) in arrows {
            let shifted = take(i, key, Some(true));
            if shifted > 0 {
                keys.shift = true;
            }
            keys.arrows += by * (shifted + take(i, key, Some(false))) as f32;
        }
        // + is Shift and = on many keyboards, a key of its own on others
        for key in [Key::Plus, Key::Equals] {
            keys.zoom += take(i, key, None) as i32;
        }
        keys.zoom -= take(i, Key::Minus, None) as i32;
        keys.fit = take(i, Key::Home, None) + take(i, Key::Num0, None) > 0;
        keys
    })
}

/// Takes the presses of `key` (repeats too) with Shift as `shift` asks (`None`: either way) and
/// neither Alt, Ctrl nor Cmd: those are the browser's or the system's (Alt and an arrow is back or
/// forward, Ctrl or Cmd and 0 the browser's zoom), which egui's own matching would not tell apart
/// (it ignores Alt).
fn take(i: &mut egui::InputState, key: Key, shift: Option<bool>) -> usize {
    let mut count = 0;
    i.events.retain(|event| {
        let taken = matches!(
            event,
            Event::Key { key: k, pressed: true, modifiers: m, .. }
                if *k == key
                    && !(m.alt || m.ctrl || m.command || m.mac_cmd)
                    && shift.is_none_or(|s| m.shift == s)
        );
        count += usize::from(taken);
        !taken
    });
    count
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
/// Whether a browser leaves the press of `key` (as it names keys) to the window: a shortcut of the
/// window with Ctrl or Cmd (`command`) which eframe does not keep from it. With Shift that is redo
/// alone, and with Alt none: the others are the browser's (Ctrl+Shift+I opens its developer tools).
pub fn is_the_windows(key: &str, command: bool, shift: bool, alt: bool) -> bool {
    // (with Shift, or caps lock, it is a capital)
    let key = key.to_ascii_lowercase();
    let keys: &[&str] = match shift {
        true => &["z"],
        false => &["b", "i", "j", "k", "s", "z"],
    };
    command && !alt && keys.contains(&key.as_str())
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_windows_keys_are_its_exact_chords() {
        for key in ["b", "i", "j", "k", "s", "z", "J"] {
            assert!(super::is_the_windows(key, true, false, false), "{key}");
            assert!(!super::is_the_windows(key, false, false, false), "{key}");
            assert!(!super::is_the_windows(key, true, false, true), "{key}");
            assert!(!super::is_the_windows(key, true, true, true), "{key}");
            let redo = key == "z";
            let capital = key.to_uppercase();
            assert_eq!(super::is_the_windows(&capital, true, true, false), redo);
        }
        assert!(!super::is_the_windows("t", true, false, false));
    }
}

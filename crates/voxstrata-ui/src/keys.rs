//! Shortcuts, taken by their exact keys: egui's own `consume_shortcut` takes Ctrl+Shift+B for
//! Ctrl+B too, which is another program's (a browser's bookmarks, its developer tools).

use egui::{Context, Event, Key, Modifiers};

/// Takes a press of `key` with `modifiers` and no others, before anything else sees it; whether
/// there was one.
pub fn take(ctx: &Context, modifiers: Modifiers, key: Key) -> bool {
    ctx.input_mut(|input| {
        let pressed = input.events.iter().position(|event| {
            matches!(event, Event::Key { key: of, modifiers: with, pressed: true, .. }
                if *of == key && with.matches_exact(modifiers))
        });
        pressed.map(|at| input.events.remove(at)).is_some()
    })
}

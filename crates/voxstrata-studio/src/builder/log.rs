//! What a program that works for a study says, line by line.

use std::collections::VecDeque;

use egui::{FontId, Rect, RichText, Role, Sense, TextStyle, Ui, WidgetInfo, vec2};
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::{scroll_bar_room, scroll_fades_at};

/// The most lines of a log that are kept, the newest: as many as a runner keeps itself.
pub const LOG_LINES: usize = 10_000;

/// The lines of a log that there is room for whatever is over them, unless the window is low.
pub(crate) const LOG_SHOWN: usize = 4;

/// Adds `line` to the `log`.
pub(crate) fn keep_line(log: &mut VecDeque<String>, mut line: String) {
    // (the simulator says its own name in most lines, where there is little room for them; the log
    // in the folder of what it made has them as they are)
    if let Some(said) = line.strip_prefix("voxstrata: ") {
        line = said.to_owned();
    }
    if log.len() == LOG_LINES {
        log.pop_front();
    }
    log.push_back(line);
}

/// How high a log is drawn.
#[derive(Clone, Copy, Debug)]
pub(crate) enum LogHeight {
    /// As many lines as fit in the height that is left.
    Left,
    /// At most so many, and no more than fit.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    AtMost(usize),
    /// At most so many, whatever is left: what is around it scrolls.
    Scrolled(usize),
}

/// Draws the `log` called `name`: lines of one height, of which those in sight are laid out. Their
/// text can be selected. It shows its end as that comes, unless it was scrolled away from there. It
/// is as high as `most` says. `widest` is how long the longest line drawn so far is, points: where
/// all fit, there is no room left for a bar under them. Returns where [`LOG_SHOWN`] of the lines
/// end.
pub(crate) fn log_ui(
    ui: &mut Ui,
    log: &VecDeque<String>,
    widest: &mut f32,
    id: (&'static str, u64),
    name: &str,
    most: LogHeight,
) -> f32 {
    let t = theme_in(ui);
    let p = t.palette;
    let font = FontId::new(
        t.text.small,
        TextStyle::Monospace.resolve(ui.style()).family,
    );
    let height = ui.fonts_mut(|f| f.row_height(&font)).ceil();
    ui.spacing_mut().item_spacing.y = 0.0;
    let count = log.len();
    // (the bars stand over the content: the last line and the ends keep clear of them)
    let beside = scroll_bar_room(ui);
    let width = ui.available_width();
    let bar_under = |widest: f32| if widest + beside > width { beside } else { 0.0 };
    let bar = bar_under(*widest);
    let top = ui.cursor().top();
    // as many lines as fit whole
    let lines = match most {
        LogHeight::AtMost(most) | LogHeight::Scrolled(most) => count.min(most) as f32,
        LogHeight::Left => ((ui.available_height() - bar) / height).floor().max(1.0),
    };
    let area = egui::ScrollArea::both()
        .id_salt(id)
        .max_height(lines * height + bar)
        .min_scrolled_height(match most {
            LogHeight::Scrolled(_) => lines * height + bar,
            LogHeight::Left | LogHeight::AtMost(_) => 0.0,
        })
        .auto_shrink([false, false])
        .stick_to_bottom(true);
    let shown = area.show_viewport(ui, |ui, view| {
        let left_top = ui.max_rect().left_top();
        let end = count as f32 * height + bar;
        ui.set_min_size(vec2(*widest + beside, end));
        let first = (view.min.y / height).floor().max(0.0) as usize;
        let last = ((view.max.y / height).ceil().max(0.0) as usize).min(count);
        for (i, line) in log.iter().enumerate().take(last).skip(first) {
            let line = RichText::new(line).font(font.clone()).color(p.muted);
            let at = left_top + vec2(0.0, i as f32 * height);
            let room = Rect::from_min_size(at, vec2(f32::INFINITY, height));
            let place = egui::UiBuilder::new()
                .scope_id(egui::Id::unique((id, i)))
                .max_rect(room);
            let mut line_ui = ui.new_child(place);
            let label = egui::Label::new(line).extend().selectable(true);
            *widest = widest.max(line_ui.add(label).rect.width());
        }
    });
    if bar_under(*widest) != bar {
        ui.ctx().request_repaint();
    }
    let said = ui.interact(shown.inner_rect, shown.id.with("said"), Sense::hover());
    said.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    // (at its end the top falls between two lines, and cuts none)
    let end = shown.content_size.y - shown.inner_rect.height();
    let cuts = shown.state.clamped_offset().y < end - 0.5;
    scroll_fades_at(ui, &shown, p.panel, [cuts, true]);
    top + count.min(LOG_SHOWN) as f32 * height + bar
}

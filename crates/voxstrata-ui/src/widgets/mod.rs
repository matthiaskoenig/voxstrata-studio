//! The components. Each draws itself from the installed [`crate::Theme`], has hover and press
//! states, and reports its role and value to AccessKit.

mod basic;
mod colorbar;
pub mod form;
mod overlay;
mod palette;
mod segmented;
mod slider;
mod timeline;
mod toasts;

pub use basic::{
    ListRow, MESSAGE_INDENT, MORE_BELOW, MessageKind, RowState, SCROLL_FADE, chip,
    choice_icon_button, count_messages, dialog, field, from_the_left, headings, icon_button, kbd,
    keep_whole, list_end, message_row, more_below, off_because, pill, primary_button,
    scroll_bar_room, scroll_fades, scroll_fades_at, secondary_button, section, switch, value_text,
};
pub use colorbar::{Colorbar, ColorbarLayout, ColorbarTick, colormap_bar, format_value};
pub use overlay::{
    Corner, OVERLAY_INSET, over_view, overlay, overlay_opaque, overlay_rect, overlay_room,
    scale_bar, scale_bar_backed, view_toolbar,
};
pub use palette::{Command, CommandPalette, fuzzy_score};
pub use segmented::{segmented, segmented_mixed, segmented_width, segmented_with};
pub use slider::ValueSlider;
pub use timeline::{TimeLabel, Timeline, TimelineAction, readable_unit, time_labels};
pub use toasts::{ToastKind, Toasts};

use egui::{Color32, FontId, Galley, Ui, text::LayoutJob};
use std::sync::Arc;

use crate::weight_in;

/// The one line of `text` in `font` at `weight`, as `ui` draws them.
fn weighted(ui: &Ui, text: &str, font: FontId, color: Color32, weight: f32) -> LayoutJob {
    let weight = weight_in(ui, &font.family, weight);
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    for section in &mut job.sections {
        section.format.coords.push(b"wght", weight);
    }
    job
}

/// Lay out `text` in `font` at `weight` (the brand fonts are variable).
pub(crate) fn galley(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    weight: f32,
) -> Arc<Galley> {
    let job = weighted(ui, text, font, color, weight);
    ui.ctx().fonts_mut(|f| f.layout_job(job))
}

/// `job` laid out on the rows it takes at its width, broken so that they are of like length: no
/// word stands alone on the last one. A text that does not fit its rows is left as it is.
pub fn balanced(ui: &Ui, job: LayoutJob) -> Arc<Galley> {
    let at = |width: f32| {
        let mut job = job.clone();
        job.wrap.max_width = width;
        ui.ctx().fonts_mut(|f| f.layout_job(job))
    };
    let whole = at(job.wrap.max_width);
    let rows = whole.rows.len();
    if rows < 2 || whole.elided {
        return whole;
    }
    // the least width, to a point, at which it takes no more rows
    let (mut low, mut high) = (0.0, whole.size().x.ceil());
    let mut best = whole;
    while high - low > 1.0 {
        let middle = f32::midpoint(low, high).round();
        let tried = at(middle);
        if tried.rows.len() <= rows && !tried.elided {
            (best, high) = (tried, middle);
        } else {
            low = middle;
        }
    }
    best
}

/// [`galley`] on one line of at most `width` points: a longer text ends in an ellipsis.
pub(crate) fn galley_within(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    weight: f32,
    width: f32,
) -> Arc<Galley> {
    let mut job = weighted(ui, text, font, color, weight);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.ctx().fonts_mut(|f| f.layout_job(job))
}

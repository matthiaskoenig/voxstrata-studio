//! The slide bar above the panels while a slide lies under the store: the slide's name and what
//! it is (a stain registered onto the store's slide, with the error of its warp), its switch,
//! its brightness, contrast and opacity, and the opacity of the data over it.

use egui::{RichText, Ui, vec2};
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::{ValueSlider, switch};

use crate::slide::Shown;

/// The widths of each of the bar's sliders with its value, points: at most, and at least
/// (where the bar is narrow).
const SLIDER: [f32; 2] = [150.0, 96.0];

/// The longest the slide's name is shown, points (longer: cut, whole in its tooltip).
const NAME: f32 = 220.0;

/// The names of the bar's sliders: what reads them, and what is shown before each.
const LOOKS: [(&str, &str); 4] = [
    ("Slide brightness", "Brightness"),
    ("Slide contrast", "Contrast"),
    ("Slide opacity", "Opacity"),
    ("Data opacity over the slide", "Data opacity"),
];

/// What the bar changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// The slide was shown or hidden.
    pub visible: bool,
    /// Its brightness, contrast or opacity, or the data's opacity over it.
    pub look: bool,
}

/// One of the bar's sliders, named `name`: `value` in `range`.
fn slider(
    ui: &mut Ui,
    width: f32,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
) -> egui::Response {
    let t = theme_in(ui);
    // its place on the row exactly, whatever the slider takes inside it (else the row grows
    // and what follows sits lower)
    let (rect, _) = ui.allocate_exact_size(vec2(width, t.sizes.control), egui::Sense::hover());
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(layout));
    ValueSlider::new(name, value, range)
        .decimals(2)
        .fine_step(0.01)
        .box_width(44.0)
        .show(&mut inside)
}

/// The width of what is shown before each slider, points.
fn labels_width(ui: &Ui) -> f32 {
    LOOKS
        .iter()
        .map(|(_, shown)| {
            egui::WidgetText::from(*shown)
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Body,
                )
                .size()
                .x
        })
        .sum()
}

/// The room between the sliders and their names, points: a wider gap before the data's
/// slider, which is not the slide's.
fn gaps_width(ui: &Ui) -> f32 {
    2.0 * 8.0 + 16.0 + (2 * LOOKS.len() - 1) as f32 * ui.spacing().item_spacing.x
}

/// The bar's sliders on what is left of the row `ui`, sharing it, each within its widths.
fn looks(ui: &mut Ui, slide: &mut Shown, changed: &mut Changed) {
    let t = theme_in(ui);
    let width = ((ui.available_width() - labels_width(ui) - gaps_width(ui)) / LOOKS.len() as f32)
        .clamp(SLIDER[1], SLIDER[0]);
    ui.add_enabled_ui(slide.visible, |ui| {
        let values = [
            (&mut slide.brightness, -1.0..=1.0),
            (&mut slide.contrast, 0.0..=3.0),
            (&mut slide.opacity, 0.0..=1.0),
            (&mut slide.data_opacity, 0.0..=1.0),
        ];
        for (k, ((name, shown), (value, range))) in LOOKS.iter().zip(values).enumerate() {
            if k > 0 {
                ui.add_space(if k + 1 == LOOKS.len() { 16.0 } else { 8.0 });
            }
            ui.label(RichText::new(*shown).color(t.palette.muted));
            changed.look |= slider(ui, width, name, value, range).changed();
        }
    });
}

/// A row of the controls' height, everything on it centred on its middle.
fn row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let t = theme_in(ui);
    let row = vec2(ui.available_width(), t.sizes.control);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(row, layout, |ui| {
        ui.set_height(t.sizes.control);
        ui.spacing_mut().item_spacing.x = 8.0;
        add(ui);
    });
}

/// Show the slide bar of `slide`: one row where it is wide enough for the sliders at their
/// narrowest, else the sliders on a second row.
pub fn show(ui: &mut Ui, slide: &mut Shown) -> Changed {
    let t = theme_in(ui);
    let mut changed = Changed::default();
    let mut inline = true;
    row(ui, |ui| {
        ui.label(RichText::new("Slide").color(t.palette.muted));
        let shown = switch(ui, &mut slide.visible, "Show the slide")
            .on_hover_text("Show the slide under the data");
        changed.visible = shown.changed();
        ui.scope(|ui| {
            ui.set_max_width(NAME);
            let name = RichText::new(&slide.slide.name).color(t.palette.text);
            ui.add(egui::Label::new(name).truncate())
                .on_hover_text(&slide.slide.name);
        });
        let narrowest = 16.0 + labels_width(ui) + gaps_width(ui) + LOOKS.len() as f32 * SLIDER[1];
        inline = ui.available_width() >= narrowest;
        if inline {
            ui.add_space(16.0);
            looks(ui, slide, &mut changed);
        }
        if let Some(note) = &slide.note {
            // what it is, as long as there is room for it
            ui.add_space(16.0);
            ui.add(egui::Label::new(RichText::new(note).color(t.palette.muted)).truncate());
        }
    });
    if !inline {
        ui.add_space(4.0);
        row(ui, |ui| looks(ui, slide, &mut changed));
    }
    changed
}

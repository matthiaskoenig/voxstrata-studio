//! Images of states (an image whose store names its categories, the exclusive HCC model's
//! `cells.state`): drawn in the categorical map, value `k` in the colour of category `k`, and
//! told by a key of their names in place of a colour bar.

use egui::{Color32, RichText, Ui, vec2};
use voxstrata_render::Colormap;
use voxstrata_ui::theme_in;

/// The side of a category's swatch, px.
const SWATCH: f32 = 10.0;

/// The colour of category `k`.
pub fn colour(k: usize) -> Color32 {
    let [r, g, b] = Colormap::category(k).map(|c| (c * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

/// The name of the category of `value` among `names` (none: not a category's value).
pub fn name_of(value: f32, names: &[String]) -> Option<&str> {
    let k = value.round();
    (value.is_finite() && (value - k).abs() < 1e-3 && k >= 0.0)
        .then(|| names.get(k as usize).map(String::as_str))
        .flatten()
}

/// The key of the categories `names`, `label` above them: a swatch and a name a row, each row
/// read out as its name.
pub fn key_ui(ui: &mut Ui, label: &str, names: &[String]) {
    let t = theme_in(ui);
    ui.vertical(|ui| {
        if !label.is_empty() {
            ui.label(
                RichText::new(label)
                    .size(t.text.small)
                    .color(t.palette.text),
            );
        }
        ui.spacing_mut().item_spacing.y = 2.0;
        for (k, name) in names.iter().enumerate() {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(SWATCH, SWATCH), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, colour(k));
                ui.painter().rect_stroke(
                    rect,
                    2.0,
                    egui::Stroke::new(1.0, t.palette.line),
                    egui::StrokeKind::Inside,
                );
                let response =
                    ui.label(RichText::new(name).size(t.text.small).color(t.palette.text));
                let name = name.clone();
                response
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, &name));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_whole_value_names_its_category() {
        let names: Vec<String> = ["Liver", "Sensitive"].map(str::to_owned).to_vec();
        assert_eq!(name_of(1.0, &names), Some("Sensitive"));
        assert_eq!(name_of(0.0, &names), Some("Liver"));
        assert_eq!(name_of(0.5, &names), None);
        assert_eq!(name_of(2.0, &names), None);
        assert_eq!(name_of(f32::NAN, &names), None);
    }

    #[test]
    fn each_category_has_its_own_colour() {
        let colours: Vec<Color32> = (0..voxstrata_render::CATEGORIES).map(colour).collect();
        for (i, a) in colours.iter().enumerate() {
            for b in &colours[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }
}

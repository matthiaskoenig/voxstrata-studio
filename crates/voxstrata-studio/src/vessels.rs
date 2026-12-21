//! The vessel trees' controls of the 3D view: a box with its swatch per tree, the vessels'
//! opacity, whole trees (not cut by the grid's box); and a panel's own: tubes, lines or off, by
//! lumen or by tree. A store without trees shows none of them.

use egui::{Color32, RichText, Ui, vec2};
use voxstrata_doc::present::tree_colour;
use voxstrata_doc::{PanelSettings, Shared, VesselColour, VesselStyle};
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::{ValueSlider, field, section, segmented, segmented_with, switch};

/// The shared controls of the trees `trees` (their letters, in the store's order).
pub fn show(ui: &mut Ui, shared: &mut Shared, trees: &[String]) {
    let t = theme_in(ui);
    section(ui, "Vessel trees");
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 4.0);
        for (i, tree) in trees.iter().enumerate() {
            let mut on = shared.trees.as_ref().is_none_or(|s| s.contains(tree));
            let [r, g, b] = tree_colour(tree, i);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let check = ui.checkbox(&mut on, "");
                let label = format!("Show the tree {tree}");
                check.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &label)
                });
                let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(rect, 2.0, Color32::from_rgb(r, g, b));
                ui.label(RichText::new(tree).size(t.text.body));
                if check.changed() {
                    let mut shown: Vec<String> = trees
                        .iter()
                        .filter(|x| shared.trees.as_ref().is_none_or(|s| s.contains(x)))
                        .cloned()
                        .collect();
                    if on {
                        shown.push(tree.clone());
                    } else {
                        shown.retain(|x| x != tree);
                    }
                    // in the store's order; every tree shown is none named
                    let shown: Vec<String> = trees
                        .iter()
                        .filter(|x| shown.contains(x))
                        .cloned()
                        .collect();
                    shared.trees = (shown.len() < trees.len()).then_some(shown);
                }
            });
        }
    });
    field(ui, "Opacity", |ui| {
        ValueSlider::new("Vessel opacity", &mut shared.vessel_opacity, 0.0..=1.0)
            .decimals(2)
            .show(ui)
    });
    field(ui, "Whole", |ui| {
        switch(ui, &mut shared.whole_trees, "Whole trees")
    })
    .on_hover_text("The whole trees, not cut by the grid's box");
}

/// Why a store's trees are not coloured by their lumen: it keeps no concentrations in it.
pub const NO_LUMEN: &str =
    "This store keeps no concentrations in the vessels: they are coloured by tree";

/// How the panel of `settings` draws the trees; `lumen`: whether the store keeps the
/// concentrations in their lumen (else they are coloured by tree).
pub fn panel(ui: &mut Ui, settings: &mut PanelSettings, lumen: bool) {
    field(ui, "Draw", |ui| {
        let mut style = match settings.vessel_style {
            VesselStyle::Tubes => 0,
            VesselStyle::Lines => 1,
            VesselStyle::Off => 2,
        };
        let r = segmented(ui, &mut style, &["Tubes", "Lines", "Off"], None);
        if r.changed() {
            settings.vessel_style =
                [VesselStyle::Tubes, VesselStyle::Lines, VesselStyle::Off][style];
        }
        r
    });
    field(ui, "Colour", |ui| {
        let mut colour = usize::from(!lumen || settings.vessel_colour == VesselColour::Tree);
        let off = [(!lumen).then_some(NO_LUMEN), None];
        let r = ui
            .add_enabled_ui(settings.vessel_style != VesselStyle::Off, |ui| {
                segmented_with(ui, &mut colour, &["By lumen", "By tree"], None, &off)
            })
            .inner;
        if r.changed() {
            settings.vessel_colour = [VesselColour::Lumen, VesselColour::Tree][colour];
        }
        r
    });
}

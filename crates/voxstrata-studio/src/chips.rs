//! The chips of the variables shown, a panel each, grouped by kind (fields, cell values,
//! the perfusion, observations, properties): a chip's list switches its panel's variable in place, its button
//! (or Delete on the focused chip) removes it, the last has none; **Add** adds a panel of
//! another variable and focuses its chip.

use egui::{Key, Modifiers, Popup, RichText, Ui};
use voxstrata_data::{ImageInfo, ImageKind};
use voxstrata_doc::present::FlowImages;
use voxstrata_doc::{Document, Panel, PanelSettings};
use voxstrata_ui::{icons, theme_in};

/// What the chips did this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChipAction {
    /// Nothing.
    None,
    /// Panel `n` was added.
    Added(usize),
    /// Panel `n` was removed.
    Removed(usize),
    /// Panel `n` shows another variable.
    Switched(usize),
}

/// The groups of the chips, in order, by their names.
const GROUPS: [&str; 6] = [
    "Fields",
    "Cell values",
    "Perfusion",
    "Observations",
    "Properties",
    "Images",
];

/// The group of a kind of variable.
fn group_of_kind(kind: ImageKind) -> usize {
    match kind {
        ImageKind::Field => 0,
        ImageKind::CellState => 1,
        ImageKind::Observation => 3,
        ImageKind::Property => 4,
        ImageKind::Tags | ImageKind::Domain => 5,
    }
}

/// The group of the variable `variable` of `images`: the perfusion's by its name (its pressure
/// and velocity are properties of a store), another by its kind.
fn group_of(images: &[ImageInfo], variable: &str) -> usize {
    if FlowImages::is_perfusion(variable) {
        return 2;
    }
    images
        .iter()
        .find(|i| i.name == variable)
        .map_or(0, |i| group_of_kind(i.kind))
}

/// Where a panel of `variable` goes among `doc`'s: after the last of its group.
fn place_of(doc: &Document, images: &[ImageInfo], variable: &str) -> usize {
    let group = group_of(images, variable);
    doc.panels
        .iter()
        .rposition(|p| group_of(images, &p.variable) <= group)
        .map_or(0, |i| i + 1)
}

/// The id of the chip of panel `index`.
fn chip_id(ui: &Ui, index: usize) -> egui::Id {
    ui.make_persistent_id(("variable-chip", index))
}

/// Show the chips of `doc`'s panels, of the variables `images` of the store.
pub fn show(ui: &mut Ui, doc: &mut Document, images: &[ImageInfo]) -> ChipAction {
    let t = theme_in(ui);
    let mut action = ChipAction::None;
    let focus_key = ui.make_persistent_id("chip-focus");
    let focus: Option<usize> = ui.ctx().data_mut(|d| d.remove_temp(focus_key));
    let only = doc.panels.len() == 1;
    let mut switch: Option<(usize, String)> = None;
    let mut remove: Option<usize> = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for (g, name) in GROUPS.iter().enumerate() {
            let members: Vec<usize> = (0..doc.panels.len())
                .filter(|&i| group_of(images, &doc.panels[i].variable) == g)
                .collect();
            if members.is_empty() {
                continue;
            }
            ui.label(RichText::new(*name).weak().size(t.text.small));
            for i in members {
                let variable = doc.panels[i].variable.clone();
                let text = format!("{variable}  {}", icons::CARET_DOWN);
                // a chip and its button go to the next row together: neither wraps by itself
                let width = |text: &str| {
                    let font = egui::FontId::proportional(t.text.body);
                    let g = ui.fonts_mut(|f| f.layout_no_wrap(text.into(), font, t.palette.text));
                    g.size().x
                };
                let mut wide = width(&text) + 2.0 * ui.spacing().button_padding.x;
                if !only {
                    wide += ui.spacing().item_spacing.x + width(icons::X);
                }
                if wide > ui.available_size_before_wrap().x {
                    ui.end_row();
                }
                let chip = ui
                    .push_id(chip_id(ui, i), |ui| {
                        ui.add(
                            egui::Button::new(RichText::new(&text).size(t.text.body))
                                .corner_radius(12)
                                .wrap_mode(egui::TextWrapMode::Extend),
                        )
                    })
                    .inner;
                let label = format!("Variable {variable}");
                chip.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                if focus == Some(i) {
                    chip.request_focus();
                }
                if chip.has_focus()
                    && !only
                    && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Delete))
                {
                    remove = Some(i);
                }
                Popup::menu(&chip).show(|ui| {
                    for image in images {
                        let shown = image.name == variable;
                        let item = ui.selectable_label(shown, &image.name);
                        let label = format!("Show {} in panel {}", image.name, i + 1);
                        item.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, true, shown, &label)
                        });
                        if item.clicked() && !shown {
                            switch = Some((i, image.name.clone()));
                        }
                    }
                });
                if !only {
                    let x = ui
                        .push_id(("remove", i), |ui| {
                            ui.add(egui::Button::new(icons::X).frame(false).small())
                        })
                        .inner
                        .on_hover_text(format!("Remove {variable}"));
                    let label = format!("Remove {variable}");
                    x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                    if x.clicked() {
                        remove = Some(i);
                    }
                }
                ui.add_space(4.0);
            }
        }
        let shown: Vec<&str> = doc.panels.iter().map(|p| p.variable.as_str()).collect();
        let others: Vec<&ImageInfo> = images
            .iter()
            .filter(|i| !shown.contains(&i.name.as_str()))
            .collect();
        let add = ui.add_enabled(
            !others.is_empty(),
            egui::Button::new(format!("{} Add", icons::PLUS))
                .corner_radius(12)
                .wrap_mode(egui::TextWrapMode::Extend),
        );
        add.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Add a variable"));
        Popup::menu(&add).show(|ui| {
            for image in &others {
                let mut item = ui.selectable_label(false, &image.name);
                // what it is, where the store says
                if !image.description.is_empty() {
                    item = item.on_hover_text(&image.description);
                }
                let label = format!("Add {}", image.name);
                item.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, false, &label)
                });
                if item.clicked() {
                    let at = place_of(doc, images, &image.name);
                    // drawn as the first panel is, its colours the variable's own: a variable
                    // added again starts from the defaults
                    let settings = doc
                        .panels
                        .first()
                        .map(|p| PanelSettings {
                            colormap: Default::default(),
                            range: Default::default(),
                            log: None,
                            iso: Default::default(),
                            ..p.settings.clone()
                        })
                        .unwrap_or_default();
                    doc.panels.insert(
                        at,
                        Panel {
                            variable: image.name.clone(),
                            settings,
                        },
                    );
                    action = ChipAction::Added(at);
                }
            }
        });
    });
    if let Some((i, name)) = switch {
        doc.panels[i].variable = name;
        // the colour range and the iso levels are of the variable
        doc.panels[i].settings.range = Default::default();
        doc.panels[i].settings.iso = Default::default();
        action = ChipAction::Switched(i);
    }
    if let Some(i) = remove {
        let had_focus = ui.memory(|m| m.has_focus(chip_id(ui, i)));
        doc.panels.remove(i);
        action = ChipAction::Removed(i);
        let _ = had_focus;
        // the focus goes to the chip before (the first's to the next)
        ui.ctx()
            .data_mut(|d| d.insert_temp(focus_key, i.saturating_sub(1)));
    }
    if let ChipAction::Added(i) = action {
        ui.ctx().data_mut(|d| d.insert_temp(focus_key, i));
    }
    if !matches!(action, ChipAction::None) {
        ui.ctx().request_repaint();
    }
    action
}

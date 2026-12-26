//! The data panel: the store's variables by their groups, the geometry and the slide added over
//! it, and the field their addresses are typed in.

use egui::{Key, RichText, Ui, vec2};
use voxstrata_ui::widgets::{ListRow, RowState, section, segmented};
use voxstrata_ui::{icons, theme_in};

use super::{Studio, color, empty_state};

impl Studio {
    pub(super) fn data_panel(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        segmented(ui, &mut self.left_tab, &["Data", "Pipeline", "Model"], None);
        ui.add_space(8.0);
        match self.left_tab {
            0 => {
                section(ui, "Sources");
                // a geometry's icon, alone or added over a result
                ListRow::new(&self.dataset.name)
                    .icon(if self.dataset.geometry.is_some() {
                        icons::POLYGON
                    } else {
                        icons::DATABASE
                    })
                    .mono_tag(&self.dataset.contract)
                    .show(ui);
                if self.has_record() {
                    let about = ListRow::new(crate::about::TITLE)
                        .indent(1)
                        .icon(icons::INFO)
                        .show(ui);
                    about.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, crate::about::TITLE)
                    });
                    if about.clicked() {
                        self.about_open = true;
                    }
                }
                // the rasters of a geometry added over the store are listed under it
                let added = self
                    .geometry
                    .clone()
                    .filter(|_| self.dataset.geometry.is_none());
                let (own, of_added): (Vec<_>, Vec<_>) =
                    self.dataset.fields.clone().into_iter().partition(|f| {
                        added
                            .as_ref()
                            .is_none_or(|g| !g.rasters.iter().any(|r| r.name == f.name))
                    });
                self.field_rows(ui, &own);
                if let Some(g) = &added {
                    ListRow::new(&g.shown.name)
                        .icon(icons::POLYGON)
                        .mono_tag(contracts::GEOMETRY_VERSION)
                        .show(ui);
                    self.field_rows(ui, &of_added);
                }
                self.add_geometry_ui(ui);
                self.add_slide_ui(ui);
                ui.add_space(8.0);
                section(ui, "Layers");
                let has_values = self
                    .doc
                    .panels
                    .get(self.selected)
                    .is_some_and(|p| !p.variable.is_empty());
                // each layer's row names it and, kept whole where the name is shortened,
                // its kind
                let variable = self
                    .doc
                    .panels
                    .get(self.selected)
                    .map_or(String::new(), |p| p.variable.clone());
                let noun = self.drawn_noun(self.selected);
                if has_values {
                    let row = ListRow::new(&variable)
                        .kind(noun)
                        .icon(if self.doc.shared.data_shown {
                            icons::EYE
                        } else {
                            icons::EYE_SLASH
                        })
                        .state(if self.doc.shared.data_shown {
                            RowState::Active
                        } else {
                            RowState::Off
                        })
                        .show(ui)
                        .on_hover_text("Click to show or hide");
                    if row.clicked() {
                        self.doc.shared.data_shown = !self.doc.shared.data_shown;
                    }
                }
                let row = ListRow::new("bounds")
                    .kind("box")
                    .icon(if self.doc.shared.bounds_shown {
                        icons::EYE
                    } else {
                        icons::EYE_SLASH
                    })
                    .state(if self.doc.shared.bounds_shown {
                        RowState::Normal
                    } else {
                        RowState::Off
                    })
                    .show(ui)
                    .on_hover_text("Click to show or hide");
                if row.clicked() {
                    self.doc.shared.bounds_shown = !self.doc.shared.bounds_shown;
                }
                if let Some(g) = &self.geometry {
                    let row = ListRow::new(&g.shown.name)
                        .kind("geometry")
                        .icon(if self.doc.shared.geometry_shown {
                            icons::EYE
                        } else {
                            icons::EYE_SLASH
                        })
                        .state(if self.doc.shared.geometry_shown {
                            RowState::Normal
                        } else {
                            RowState::Off
                        })
                        .show(ui)
                        .on_hover_text("Click to show or hide");
                    if row.clicked() {
                        self.doc.shared.geometry_shown = !self.doc.shared.geometry_shown;
                    }
                    if g.has_areas() {
                        let on = self.doc.shared.geometry_shown && self.areas_filled(self.selected);
                        let row = ui
                            .add_enabled_ui(self.doc.shared.geometry_shown, |ui| {
                                ListRow::new(&g.shown.name)
                                    .kind("areas")
                                    .indent(1)
                                    .icon(if on { icons::EYE } else { icons::EYE_SLASH })
                                    .state(if on { RowState::Normal } else { RowState::Off })
                                    .show(ui)
                                    .on_hover_text("Click to fill the areas or not")
                                    .on_disabled_hover_text("The geometry is hidden")
                            })
                            .inner;
                        if row.clicked() {
                            self.doc.shared.areas_filled = Some(!self.areas_filled(self.selected));
                        }
                    }
                }
                ui.add_space(8.0);
                section(ui, "Remote");
                ui.label(
                    RichText::new("No hosts. SSH and Slurm hosts come with remote compute.")
                        .color(p.muted)
                        .size(t.text.small),
                );
            }
            1 => empty_state(
                ui,
                icons::FLOW_ARROW,
                "Pipelines",
                "Derived fields and filters come with the pipeline milestone.",
            ),
            _ => empty_state(
                ui,
                icons::CUBE_TRANSPARENT,
                "Model",
                "The model builder follows FEM parity.",
            ),
        }
    }

    /// The rows of the variables `fields` in the sources: a click shows one in the selected
    /// panel.
    /// Returns where each row is.
    pub(super) fn field_rows(
        &mut self,
        ui: &mut Ui,
        fields: &[voxstrata_data::ImageInfo],
    ) -> Vec<egui::Rect> {
        let p = theme_in(ui).palette;
        let mid = color(self.colormap(self.selected).sample(0.6));
        let mut rows = Vec::with_capacity(fields.len());
        for f in fields {
            let shown = self.doc.panels.iter().any(|p| p.variable == f.name);
            let units = if f.units == "1" { "" } else { f.units.as_str() };
            let mut row = ListRow::new(&f.name).indent(1).tag(units).state(if shown {
                RowState::Selected
            } else {
                RowState::Normal
            });
            row = row.dot(if shown { mid } else { p.muted });
            let row = row.show(ui);
            if row.clicked() {
                self.switch_field(&f.name);
            }
            rows.push(row.rect);
        }
        rows
    }

    /// The sources' Add: a geometry store over the store shown, by its directory or URL (a row
    /// which opens the field to type it in).
    fn add_geometry_ui(&mut self, ui: &mut Ui) {
        // a geometry alone has no store to lie over
        if self.dataset.geometry.is_some() {
            ui.add_enabled_ui(false, |ui| {
                ListRow::new("Add a geometry")
                    .icon(icons::PLUS)
                    .state(RowState::Off)
                    .show(ui)
                    .on_disabled_hover_text(
                        "A geometry is added over a result: open the result to add this one \
                         over it",
                    )
            });
            return;
        }
        if !self.geometry_field_open {
            let row = ListRow::new("Add a geometry")
                .icon(icons::PLUS)
                .state(RowState::Off)
                .show(ui)
                .on_hover_text(
                    "Draw a geometry store (geometry/1, as voxstrata import writes it) over this \
                     store, in its um frame",
                );
            if row.clicked() {
                self.geometry_field_open = true;
            }
            return;
        }
        let added = address_field(
            ui,
            &mut self.geometry_address,
            if cfg!(target_arch = "wasm32") {
                "http://…/geometry.zarr"
            } else {
                "geometry.zarr or http://…"
            },
            "Add a geometry store",
            self.geometry_adding == 0,
        );
        match added {
            Some(Some(address)) => {
                self.add_geometry(&address);
                self.geometry_field_open = false;
            }
            Some(None) => self.geometry_field_open = false,
            None => {}
        }
    }

    /// The sources' Add of a slide: an OME-Zarr slide under the store shown, in its slide frame,
    /// by its directory or URL (a row which opens the field to type it in). A slide not of the
    /// store's frame is refused once opened, saying why.
    fn add_slide_ui(&mut self, ui: &mut Ui) {
        if !self.slide_field_open {
            let row = ListRow::new("Add a slide")
                .icon(icons::PLUS)
                .state(RowState::Off)
                .show(ui)
                .on_hover_text(
                    "Draw an OME-Zarr slide under this store, in its slide frame, aligned to it",
                );
            if row.clicked() {
                self.slide_field_open = true;
            }
            return;
        }
        let added = address_field(
            ui,
            &mut self.slide_address,
            if cfg!(target_arch = "wasm32") {
                "http://…/slide.ome.zarr"
            } else {
                "slide.ome.zarr or http://…"
            },
            "Add a slide",
            self.slide_adding == 0,
        );
        match added {
            Some(Some(address)) => {
                self.add_slide(&address);
                self.slide_field_open = false;
            }
            Some(None) => self.slide_field_open = false,
            None => {}
        }
    }
}

/// The field to type the address of a store to add in, `label` its name, and its Add button
/// (`enabled`: not while one is being added): the address added (on Add or Enter), none where
/// Escape closed it, nothing yet otherwise.
fn address_field(
    ui: &mut Ui,
    address: &mut String,
    hint: &str,
    label: &str,
    enabled: bool,
) -> Option<Option<String>> {
    let t = theme_in(ui);
    ui.add_space(2.0);
    let done = ui
        .horizontal(|ui| {
            let button_width = 48.0;
            let edit = ui.add(
                egui::TextEdit::singleline(address)
                    .hint_text(hint)
                    .font(egui::TextStyle::Small)
                    .desired_width(
                        ui.available_width() - button_width - ui.spacing().item_spacing.x,
                    ),
            );
            edit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
            // Enter adds as the button does: not while one is being added
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && enabled;
            let escape = edit.has_focus() && ui.input(|i| i.key_pressed(Key::Escape));
            let add = ui.add_enabled(
                enabled,
                egui::Button::new(RichText::new("Add").size(t.text.small))
                    .min_size(vec2(button_width, 0.0)),
            );
            if (add.clicked() || enter) && !address.trim().is_empty() {
                Some(Some(std::mem::take(address)))
            } else if escape {
                address.clear();
                Some(None)
            } else {
                None
            }
        })
        .inner;
    ui.add_space(2.0);
    done
}

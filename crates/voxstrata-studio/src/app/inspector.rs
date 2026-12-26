//! The inspector: the settings of the panel selected and of the view.

use egui::{RichText, Ui};
use voxstrata_doc::{Mode3d, Projection, ViewKind as PanelView};
use voxstrata_render::Colormap;
use voxstrata_ui::widgets::{
    ValueSlider, field, format_value, icon_button, section, segmented, switch,
};
use voxstrata_ui::{icons, text, theme_in, weight};

use super::Studio;

impl Studio {
    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        let t = theme_in(ui);
        let p = t.palette;
        self.side_legends(ui);
        let i = self.selected.min(self.doc.panels.len().saturating_sub(1));
        let variable = self
            .doc
            .panels
            .get(i)
            .map_or_else(String::new, |p| p.variable.clone());
        // a panel of a geometry alone is named by it
        let title = match &self.geometry {
            Some(g) if variable.is_empty() => g.shown.name.clone(),
            _ => variable.clone(),
        };
        // its name whole (wrapped), what the panel draws, and the (i) of its description after
        // the name's last line
        let info = self
            .dataset
            .fields
            .iter()
            .find(|f| f.name == variable)
            .cloned();
        let what = if self.doc.panels.len() > 1 {
            format!("panel {}", i + 1)
        } else {
            // what the panel draws, as its layer names it
            self.drawn_noun(i).to_owned()
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add(
                egui::Label::new(text(title.as_str(), weight::SEMIBOLD).size(t.text.title)).wrap(),
            );
            ui.label(RichText::new(what).color(p.muted).size(t.text.title));
            if let Some(info) = &info {
                crate::legend::info_button(ui, info);
            }
        });
        // what the variable is: its kind, its units, whether it changes over time
        if let Some(info) = &info {
            ui.add(
                egui::Label::new(
                    RichText::new(crate::legend::image_line(info))
                        .color(p.muted)
                        .size(t.text.small),
                )
                .wrap(),
            );
        }
        ui.add_space(6.0);
        // the volume's look, where a panel draws it
        let volume_mode = self.mode() == Mode3d::Volume
            && self
                .doc
                .panels
                .iter()
                .any(|p| p.settings.view == PanelView::ThreeD);
        if volume_mode {
            let projections = [Projection::Composite, Projection::Maximum];
            let mut mode = usize::from(self.doc.shared.volume.projection == projections[1]);
            if segmented(ui, &mut mode, &["Volume", "MIP"], None).changed() {
                self.doc.shared.volume.projection = projections[mode];
                self.set_mode(Mode3d::Volume);
            }
            ui.add_space(8.0);
        }
        // the colours of the values shown (none for a geometry alone); an image of states'
        // are its categories'
        let categories = self.presenter.categories(&variable).map(<[String]>::to_vec);
        if let Some(names) = &categories {
            section(ui, "Colour");
            crate::categories::key_ui(ui, "", names);
        } else if !variable.is_empty() {
            section(ui, "Colour");
            let mut colormap = self.colormap(i);
            field(ui, "Map", |ui| {
                egui::ComboBox::from_id_salt("colormap")
                    .selected_text(colormap.label())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        // (the categorical map is for states alone: a measure's values are
                        // not categories)
                        for map in Colormap::ALL
                            .into_iter()
                            .filter(|m| *m != Colormap::Categorical)
                        {
                            ui.selectable_value(&mut colormap, map, map.label());
                        }
                    })
                    .response
                    .widget_info(|| {
                        let mut info =
                            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Colour map");
                        info.current_text_value = Some(colormap.label().to_owned());
                        info
                    });
            });
            if let Some(panel) = self.doc.panels.get_mut(i) {
                panel.settings.colormap = colormap.into();
            }
            let sample = self.sample(i);
            field(ui, "", |ui| {
                voxstrata_ui::widgets::colormap_bar(ui, 10.0, &sample)
            });
            let (mut units, full) = self
                .presenter
                .values_of(&self.doc, i)
                .unwrap_or_else(|| (String::new(), [0.0, 1.0]));
            if units == "1" {
                units.clear();
            }
            // what the range spans, then its ends (a value entered fixes it)
            let caps = self.presenter.caps(&self.doc, i);
            let steady = self.steady(i);
            let n = (self.doc.panels.len() > 1).then_some(i + 1);
            if let Some(panel) = self.doc.panels.get_mut(i) {
                crate::settings_popover::range_ui(ui, &mut panel.settings, &caps, steady, n);
            }
            let span = ((full[1] - full[0]).abs() as f32).max(1e-6);
            field(ui, "", |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let w = ((ui.available_width() - 40.0) / 2.0).max(40.0);
                let old = self.scale(i).ends();
                let mut ends = old;
                for (k, end) in ends.iter_mut().enumerate() {
                    ui.add_sized(
                        [w, t.sizes.control],
                        egui::DragValue::new(end)
                            .speed(span / 400.0)
                            .custom_formatter(|v, _| format_value(v as f32)),
                    )
                    .widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::SpinButton,
                            true,
                            if k == 0 { "Range from" } else { "Range to" },
                        )
                    });
                }
                if ends != old
                    && let Some(panel) = self.doc.panels.get_mut(i)
                {
                    // a value entered fixes the range
                    panel.settings.range = voxstrata_doc::RangeMode::Fixed {
                        lo: f64::from(ends[0]),
                        hi: f64::from(ends[1]),
                    };
                }
                if icon_button(
                    ui,
                    icons::ARROW_COUNTER_CLOCKWISE,
                    "Full range of the data",
                    None,
                )
                .clicked()
                    && let Some(panel) = self.doc.panels.get_mut(i)
                {
                    panel.settings.range = voxstrata_doc::RangeMode::AllTimes;
                }
            });
            if !units.is_empty() {
                field(ui, "", |ui| {
                    ui.label(RichText::new(&units).color(p.muted).size(t.text.small))
                });
            }
            if let Some(panel) = self.doc.panels.get_mut(i) {
                crate::settings_popover::log_ui(ui, &mut panel.settings, &caps, n);
            }
            ui.add_space(8.0);
        }
        if volume_mode {
            let mut look = self.volume_look();
            section(ui, "Opacity");
            field(ui, "From", |ui| {
                ValueSlider::new("Opacity from", &mut look.opacity[0], 0.0..=0.99)
                    .decimals(2)
                    .show(ui)
            });
            look.opacity[1] = look.opacity[1].max(look.opacity[0] + 0.01);
            field(ui, "Full at", |ui| {
                ValueSlider::new("Opacity full at", &mut look.opacity[1], 0.01..=1.0)
                    .decimals(2)
                    .show(ui)
            });
            look.opacity[0] = look.opacity[0].min(look.opacity[1] - 0.01);
            field(ui, "Density", |ui| {
                ValueSlider::new("Density", &mut look.density, 0.001..=1.0)
                    .logarithmic(true)
                    .decimals(3)
                    .show(ui)
            });
            ui.add_space(8.0);
            section(ui, "Quality");
            field(ui, "Step", |ui| {
                ValueSlider::new("Step", &mut look.step, 0.25..=2.0)
                    .unit("vx")
                    .decimals(2)
                    .show(ui)
            });
            self.set_volume_look(look);
            field(ui, "Moving", |ui| {
                let full = &mut self.doc.shared.volume.full_moving;
                let mut at = usize::from(*full);
                let r = segmented(ui, &mut at, &["Adaptive", "Full"], None);
                *full = at == 1;
                r
            })
            .on_hover_text(
                "The volume's resolution while the camera moves: as fine as the frame budget allows, \
                 or full",
            );
            ui.add_space(8.0);
        }
        // where a panel draws iso-surfaces (a mesh of triangles draws none)
        if self.mode() == Mode3d::Iso
            && self.doc.panels.iter().enumerate().any(|(i, p)| {
                p.settings.view == PanelView::ThreeD && {
                    let caps = self.presenter.caps(&self.doc, i);
                    caps.three_d && caps.iso
                }
            })
        {
            section(ui, "Iso-surfaces");
            // over a slide shown, the opacity over the slide (the slide bar's too)
            let opacity = match &mut self.slide {
                Some(slide) if slide.visible => &mut slide.data_opacity,
                _ => &mut self.doc.shared.tissue_opacity,
            };
            field(ui, "Tissue", |ui| {
                ValueSlider::new("Tissue opacity", opacity, 0.0..=1.0)
                    .decimals(2)
                    .show(ui)
            })
            .on_hover_text("The opacity of the boundary over the iso-surfaces");
            ui.add_space(8.0);
        }
        if let Some((trees, lumen)) = self.presenter.vessels().map(|v| (v.trees.clone(), v.lumen))
            && self
                .doc
                .panels
                .get(i)
                .is_some_and(|p| p.settings.view == PanelView::ThreeD)
            && self.store_3d()
        {
            crate::vessels::show(ui, &mut self.doc.shared, &trees);
            crate::vessels::panel(ui, &mut self.doc.panels[i].settings, lumen);
            ui.add_space(8.0);
        }
        if i < self.doc.panels.len() && !variable.is_empty() {
            let caps = self.presenter.caps(&self.doc, i);
            let tags = self.presenter.outline_tags();
            let settings = &mut self.doc.panels[i].settings;
            crate::legend::tags_ui(
                ui,
                settings,
                &tags,
                caps.reason(voxstrata_doc::present::Setting::Tags),
                i + 1,
            );
        }
        if i < self.doc.panels.len() {
            let caps = self.presenter.caps(&self.doc, i);
            let n = (self.doc.panels.len() > 1).then_some(i + 1);
            let offer = self.presenter.flow_offer();
            if crate::flow_ui::show(ui, &mut self.doc.panels[i].settings, &offer, &caps, n) {
                ui.add_space(8.0);
            }
        }
        section(ui, "Display");
        field(ui, "Bounds", |ui| {
            switch(ui, &mut self.doc.shared.bounds_shown, "Show bounds")
        });
        let (label, hint) = if self.dataset.mesh().is_some() {
            ("Mesh", "Show mesh")
        } else if self.rasters.contains_key(&variable) {
            ("Raster", "Show raster")
        } else {
            ("Volume", "Show volume")
        };
        if !variable.is_empty() {
            field(ui, label, |ui| {
                switch(ui, &mut self.doc.shared.data_shown, hint)
            });
            let caps = self.presenter.caps(&self.doc, i);
            let n = (self.doc.panels.len() > 1).then_some(i + 1);
            if let Some(panel) = self.doc.panels.get_mut(i) {
                crate::settings_popover::edges_ui(ui, &mut panel.settings, &caps, n);
            }
        }
        if let Some(g) = &self.geometry {
            let has_areas = g.has_areas();
            field(ui, "Geometry", |ui| {
                switch(ui, &mut self.doc.shared.geometry_shown, "Show geometry")
            });
            if has_areas {
                let mut filled = self.areas_filled(self.selected);
                let changed = field(ui, "Areas", |ui| {
                    ui.add_enabled_ui(self.doc.shared.geometry_shown, |ui| {
                        switch(ui, &mut filled, "Fill the areas")
                    })
                    .inner
                });
                if changed.changed() {
                    self.doc.shared.areas_filled = Some(filled);
                }
            }
        }
    }
}

//! A panel's Lines and Vectors: the pressure lines, the flow arrows with their opacity, the flow
//! lines, and the Vectors overlay which takes the bar's flow's place; each offered where the
//! store has it, disabled with its reason where the panel cannot draw it.

use egui::{RichText, Ui};
use voxstrata_doc::PanelSettings;
use voxstrata_doc::present::{FlowOffer, PanelCaps, Setting};
use voxstrata_render::Colormap;
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::Colorbar;
use voxstrata_ui::widgets::{ValueSlider, field, off_because, section, switch};

/// The section of the panel of `settings` (`n` its number where there are several, for the
/// controls' names), what the store's flow `offer`s, what the panel can draw `caps`. Nothing
/// for a store without flow; whether it showed the section.
pub fn show(
    ui: &mut Ui,
    settings: &mut PanelSettings,
    offer: &FlowOffer,
    caps: &PanelCaps,
    n: Option<usize>,
) -> bool {
    let has_velocity = offer.velocity;
    if !offer.any() {
        return false;
    }
    let named = |name: &str| match n {
        Some(n) => format!("{name} of panel {n}"),
        None => name.to_owned(),
    };
    section(ui, "Lines");
    let vectors = offer.label(&settings.vectors).map(str::to_owned);
    let flow_off = vectors
        .as_ref()
        .map(|label| format!("The vectors chosen ({label}) are drawn in its place"))
        .or_else(|| caps.reason(Setting::Flow).map(str::to_owned));
    if offer.pressure {
        let why = caps.reason(Setting::Pressure);
        field(ui, "Pressure", |ui| {
            let r = ui
                .add_enabled_ui(why.is_none(), |ui| {
                    switch(ui, &mut settings.pressure_lines, &named("Pressure lines"))
                })
                .inner;
            match why {
                Some(why) => off_because(r, why),
                None => r,
            }
        });
    }
    if has_velocity {
        let arrows_off = flow_off
            .clone()
            .or_else(|| caps.reason(Setting::Arrows).map(str::to_owned));
        field(ui, "Arrows", |ui| {
            let r = ui
                .add_enabled_ui(arrows_off.is_none(), |ui| {
                    switch(ui, &mut settings.arrows, &named("Flow arrows"))
                })
                .inner;
            match &arrows_off {
                Some(why) => off_because(r, why),
                None => r,
            }
        });
        field(ui, "Opacity", |ui| {
            ui.add_enabled_ui(arrows_off.is_none() && settings.arrows, |ui| {
                ValueSlider::new(
                    &named("Arrows opacity"),
                    &mut settings.arrows_opacity,
                    0.0..=1.0,
                )
                .decimals(2)
                .show(ui)
            })
            .inner
        });
        field(ui, "Flow lines", |ui| {
            let r = ui
                .add_enabled_ui(flow_off.is_none(), |ui| {
                    switch(ui, &mut settings.flow_lines, &named("Flow lines"))
                })
                .inner;
            match &flow_off {
                Some(why) => off_because(r, why),
                None => r,
            }
        });
    }
    let overlays = &offer.overlays;
    if overlays.len() > 1 {
        let current = overlays
            .iter()
            .find(|(o, _)| *o == settings.vectors)
            .map_or("Off".to_owned(), |(_, l)| l.clone());
        field(ui, "Vectors", |ui| {
            egui::ComboBox::from_id_salt(("vectors", n))
                .selected_text(current.as_str())
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (overlay, label) in overlays {
                        ui.selectable_value(&mut settings.vectors, overlay.clone(), label);
                    }
                })
                .response
                .widget_info(|| {
                    let mut info =
                        egui::WidgetInfo::labeled(egui::Role::ComboBox, true, named("Vectors"));
                    info.current_text_value = Some(current.clone());
                    info
                })
        });
    }
    true
}

/// The legend of a panel's flow: the pressure lines' step and the arrows' scale as captions,
/// the speeds' colour bar (magma from its red) with what it says on hover, at least `width` wide
/// (the field's bar's, below it); the captions break only where their text does.
pub fn legend(ui: &mut Ui, legend: &voxstrata_doc::present::FlowLegend, width: f32) {
    let t = theme_in(ui);
    for caption in [&legend.pressure, &legend.arrows].into_iter().flatten() {
        ui.add(
            egui::Label::new(
                RichText::new(caption)
                    .size(t.text.caption)
                    .color(t.palette.muted),
            )
            .extend(),
        );
    }
    if let Some(speed) = &legend.speed {
        let from = voxstrata_doc::present::SPEED_FROM;
        let sample =
            move |x: f32| crate::app::color(Colormap::Magma.sample(from + (1.0 - from) * x));
        let label = format!(
            "{} [{}]",
            speed.title,
            voxstrata_doc::format::display_units(&speed.units)
        );
        Colorbar {
            sample: &sample,
            range: speed.scale.ends(),
            label: &label,
            width,
            log: false,
            marks: &[],
        }
        .show(ui)
        .on_hover_text(speed.notes.join("\n"));
        ui.add_space(6.0);
    }
}

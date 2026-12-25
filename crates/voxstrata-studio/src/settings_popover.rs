//! A panel's own settings, in a popover from its settings button (where more than one panel
//! is shown) and in the inspector: its colour map, range and scale, its view, its edges, the
//! tags it outlines and its lines;
//! **Apply to all panels** gives every panel the same. A setting the panel cannot draw is off,
//! with why as its hover text. The popover closes on Escape and on a click outside it.

use egui::{Key, Popup, PopupCloseBehavior, Response, RichText, Ui};
use voxstrata_doc::present::{FlowOffer, PanelCaps, Setting};
use voxstrata_doc::{Colormap, Document, PanelSettings, RangeMode, ViewKind};
use voxstrata_ui::widgets::{field, off_because, segmented, segmented_width, switch};
use voxstrata_ui::{text, theme_in, weight};

/// The colour maps offered, with their names.
const MAPS: [(Colormap, &str); 5] = [
    (Colormap::Viridis, "viridis"),
    (Colormap::Cividis, "cividis"),
    (Colormap::Magma, "magma"),
    (Colormap::Diverging, "diverging"),
    (Colormap::Grey, "grey"),
];

/// What a panel is offered beside what it can draw: the flow's controls, the store's tags to
/// outline (by name, with their colour's index), and whether its variable is the same at every
/// time (its range then is auto or fixed).
pub struct Offered<'a> {
    /// What the panel can draw, and why not where it cannot.
    pub caps: &'a PanelCaps,
    /// What the store's flow offers.
    pub flow: &'a FlowOffer,
    /// The store's tags the panel may outline.
    pub tags: &'a [(String, usize)],
    /// Whether the panel's variable is the same at every time.
    pub steady: bool,
}

/// The settings of panel `panel` of `doc` (with what it is `offered`); whether a setting
/// changed.
pub fn settings(ui: &mut Ui, panel: usize, doc: &mut Document, offered: &Offered<'_>) -> bool {
    let Some(settings) = doc.panels.get(panel).map(|p| p.settings.clone()) else {
        return false;
    };
    let caps = offered.caps;
    let mut s = settings.clone();
    let n = panel + 1;
    field(ui, "Map", |ui| {
        let name = MAPS
            .iter()
            .find(|(m, _)| *m == s.colormap)
            .map_or("viridis", |(_, n)| *n);
        egui::ComboBox::from_id_salt(("panel-colormap", panel))
            .selected_text(name)
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (map, label) in MAPS {
                    ui.selectable_value(&mut s.colormap, map, label);
                }
            })
            .response
            .widget_info(|| {
                let mut info = egui::WidgetInfo::labeled(
                    egui::Role::ComboBox,
                    true,
                    format!("Colour map of panel {n}"),
                );
                info.current_text_value = Some(name.to_owned());
                info
            });
    });
    range_ui(ui, &mut s, caps, offered.steady, Some(n));
    if let RangeMode::Fixed { lo, hi } = &mut s.range {
        field(ui, "", |ui| {
            let span = (*hi - *lo).abs().max(1e-9);
            ui.add(egui::DragValue::new(lo).speed(span / 400.0));
            ui.add(egui::DragValue::new(hi).speed(span / 400.0))
        });
    }
    log_ui(ui, &mut s, caps, Some(n));
    let three_d_reason = caps.reason(Setting::ThreeD);
    field(ui, "View", |ui| {
        let mut view = usize::from(s.view == ViewKind::ThreeD);
        let r = ui
            .add_enabled_ui(three_d_reason.is_none(), |ui| {
                segmented(ui, &mut view, &["2D", "3D"], Some(84.0))
            })
            .inner;
        if r.changed() {
            s.view = [ViewKind::TwoD, ViewKind::ThreeD][view];
        }
        r.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::TabList,
                three_d_reason.is_none(),
                named("View", Some(n)),
            )
        });
        match three_d_reason {
            Some(why) => off_because(r, why),
            None => r,
        }
    });
    edges_ui(ui, &mut s, caps, Some(n));
    if caps.vessels && s.view == ViewKind::ThreeD {
        crate::vessels::panel(ui, &mut s, caps.lumen);
    }
    crate::legend::tags_ui(ui, &mut s, offered.tags, caps.reason(Setting::Tags), n);
    crate::flow_ui::show(ui, &mut s, offered.flow, caps, Some(n));
    let changed = s != settings;
    if changed {
        doc.panels[panel].settings = s;
    }
    changed
}

/// The name of a control `name`, of panel `n` where there are several.
fn named(name: &str, n: Option<usize>) -> String {
    match n {
        Some(n) => format!("{name} of panel {n}"),
        None => name.to_owned(),
    }
}

/// What the colour range of the panel of `s` (which can draw `caps`) spans: the values over all
/// times, those of this time, or the ends entered; a variable the same at every time
/// (`steady`) offers Auto and Fixed alone. `n` the panel's number where there are several.
pub fn range_ui(
    ui: &mut Ui,
    s: &mut PanelSettings,
    caps: &PanelCaps,
    steady: bool,
    n: Option<usize>,
) {
    let fixed = match s.range {
        RangeMode::Fixed { lo, hi } => RangeMode::Fixed { lo, hi },
        _ => RangeMode::Fixed {
            lo: caps.range[0],
            hi: caps.range[1],
        },
    };
    let (labels, modes): (&[&str], Vec<RangeMode>) = if steady {
        (&["Auto", "Fixed"], vec![RangeMode::AllTimes, fixed])
    } else {
        (
            &["All times", "This time", "Fixed"],
            vec![RangeMode::AllTimes, RangeMode::ThisTime, fixed],
        )
    };
    let mut kind = match s.range {
        RangeMode::Fixed { .. } => modes.len() - 1,
        RangeMode::ThisTime if !steady => 1,
        _ => 0,
    };
    let mut choice = |ui: &mut Ui| {
        let r = segmented(ui, &mut kind, labels, None);
        if r.changed() {
            s.range = modes[kind];
        }
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TabList, true, named("Colour range", n))
        });
    };
    // beside its name where its labels have room there, else under it
    let t = theme_in(ui);
    let beside = ui.available_width() - t.sizes.label_width - ui.spacing().item_spacing.x;
    if segmented_width(ui, labels) <= beside {
        field(ui, "Range", choice);
    } else {
        ui.label(RichText::new("Range").color(t.palette.muted));
        choice(ui);
    }
}

/// The log scale of the panel of `s` (which can draw `caps`): off, with why, where its range
/// has no value above 0.
pub fn log_ui(ui: &mut Ui, s: &mut PanelSettings, caps: &PanelCaps, n: Option<usize>) {
    let why = caps.reason(Setting::Log);
    field(ui, "Log", |ui| {
        // none until switched: the image's own
        let mut log = s.log.unwrap_or(caps.log);
        let r = ui
            .add_enabled_ui(why.is_none(), |ui| {
                switch(ui, &mut log, &named("Log scale", n))
            })
            .inner;
        if r.changed() {
            s.log = Some(log);
        }
        match why {
            Some(why) => off_because(r, why),
            None => r,
        }
    });
}

/// The edges of the panel of `s` (which can draw `caps`), the cells' of a mesh and the voxels'
/// else: off, with why, in a view which draws none.
pub fn edges_ui(ui: &mut Ui, s: &mut PanelSettings, caps: &PanelCaps, n: Option<usize>) {
    let why = caps.reason(Setting::Edges);
    field(ui, "Edges", |ui| {
        // none until switched: the store's default
        let mut edges = s.edges_on(caps.mesh);
        let what = if caps.mesh {
            "Cell edges"
        } else {
            "Voxel edges"
        };
        let r = ui
            .add_enabled_ui(why.is_none(), |ui| switch(ui, &mut edges, &named(what, n)))
            .inner;
        if r.changed() {
            s.edges = Some(edges);
        }
        match why {
            Some(why) => off_because(r, why),
            None => r,
        }
    });
}

/// Give every panel of `doc` the settings of panel `panel`.
pub fn apply_to_all(doc: &mut Document, panel: usize) {
    let Some(settings) = doc.panels.get(panel).map(|p| p.settings.clone()) else {
        return;
    };
    for p in &mut doc.panels {
        p.settings = settings.clone();
    }
}

/// The popover of panel `panel`'s settings under its settings button `button`.
pub fn show(
    ui: &mut Ui,
    button: &Response,
    panel: usize,
    doc: &mut Document,
    offered: &Offered<'_>,
) {
    let popup = Popup::from_toggle_button_response(button)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .width(280.0);
    let id = popup.get_id();
    let open = popup.is_open();
    popup.show(|ui| {
        let t = theme_in(ui);
        ui.label(text(
            format!(
                "{} \u{00b7} panel {}",
                doc.panels[panel].variable,
                panel + 1
            ),
            weight::SEMIBOLD,
        ));
        ui.add_space(6.0);
        settings(ui, panel, doc, offered);
        ui.add_space(6.0);
        if doc.panels.len() > 1 && ui.button("Apply to all panels").clicked() {
            apply_to_all(doc, panel);
        }
        if let Some(why) = offered.caps.reason(Setting::ThreeD) {
            ui.label(RichText::new(why).color(t.palette.muted).size(t.text.small));
        }
    });
    if open && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        Popup::close_id(ui.ctx(), id);
    }
}

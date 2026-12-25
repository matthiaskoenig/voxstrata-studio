//! The HCC demo's form (the page of `?scene=hcc`, `docs/url.md`): its inputs in sections
//! (the model, the drug, the time, the tissue) and the limits of its memory, each control
//! within the bounds of [`HccSettings`]. What the settings run is [`crate::hcc_plan`].

use egui::Ui;
use voxstrata_doc::hcc::{
    AXIS_UM, DAYS, DOSE_NM, ENGINE_MIB, EVENT_MINUTES, GRIDS, HccFlow, HccInit, HccModel, KEEP_MIB,
    PRESSURE_PA, ROTATION_DEG,
};
use voxstrata_ui::widgets::{ValueSlider, section, segmented};

use crate::hcc_plan::HccSettings;
use crate::run_panel::{input, number, whole};

/// The axes of the tumour, x y z.
const AXES: [&str; 3] = ["x", "y", "z"];

/// The model's segments, in the order of the control.
const MODELS: [(HccModel, &str); 2] = [
    (HccModel::Exclusive, "Exclusive"),
    (HccModel::Continuous, "Continuous"),
];

/// A segmented row of `options` for `value` (each option a tab, read out by its label).
fn choose<T: Copy + PartialEq>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    let mut index = options.iter().position(|(v, _)| v == value).unwrap_or(0);
    let labels: Vec<&str> = options.iter().map(|(_, l)| *l).collect();
    if segmented(ui, &mut index, &labels, None).changed() {
        *value = options[index].0;
    }
}

/// A row of `label` and a list of `choices` of `value`, each said by `text`.
fn pick(ui: &mut Ui, label: &str, value: &mut u32, choices: &[u32], text: impl Fn(u32) -> String) {
    let id = ui.scope_id().with(label);
    let response = crate::run_panel::row(ui, label, |ui| {
        egui::ComboBox::from_id_salt(id)
            .width(72.0)
            .selected_text(text(*value))
            .show_ui(ui, |ui| {
                for c in choices {
                    ui.selectable_value(value, *c, text(*c));
                }
            })
            .response
    });
    // read out as a list, its choice its value
    let shown = text(*value);
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label);
        info.current_text_value = Some(shown.clone());
        info
    });
}

/// The form of the HCC demo's inputs, enabled where `idle`: the model, the tissue, the drug,
/// the time and the exclusive model's events; where the dose's slider is.
pub fn inputs_ui(ui: &mut Ui, s: &mut HccSettings, idle: bool) -> egui::Rect {
    let mut dose_at = egui::Rect::NOTHING;
    ui.add_enabled_ui(idle, |ui| {
        model_ui(ui, s);
        dose_at = drug_ui(ui, s);
        time_ui(ui, s);
        tissue_ui(ui, s);
    });
    *s = s.bounded();
    dose_at
}

/// A note of the form with its control: whole in view or not in it, where the inputs scroll
/// (their edge ends it after no first line).
fn note(ui: &mut Ui, text: &str) {
    let t = voxstrata_ui::theme_in(ui);
    let said = ui.add(
        egui::Label::new(
            egui::RichText::new(text)
                .color(t.palette.muted)
                .size(t.text.small),
        )
        .wrap(),
    );
    voxstrata_ui::widgets::keep_whole(ui.ctx(), said.rect);
}

/// The model, and what it is.
fn model_ui(ui: &mut Ui, s: &mut HccSettings) {
    section(ui, "Model");
    choose(ui, &mut s.model, &MODELS);
    ui.add_space(4.0);
    note(
        ui,
        if s.exclusive() {
            "One cell or state per voxel, with its lineage and events."
        } else {
            "The share of each population in each voxel."
        },
    );
}

/// The drug: its dose (the slider, where it is returned), how it comes and the inlet's
/// pressure.
fn drug_ui(ui: &mut Ui, s: &mut HccSettings) -> egui::Rect {
    let t = voxstrata_ui::theme_in(ui);
    section(ui, "Drug");
    ui.label(
        egui::RichText::new("Lenvatinib at the inlet face")
            .color(t.palette.text)
            .size(t.text.small),
    );
    let before = s.dose_nm as f32;
    let mut dose = before;
    let at = ValueSlider::new("Dose (nM)", &mut dose, DOSE_NM.0 as f32..=DOSE_NM.1 as f32)
        .unit("nM")
        .decimals(1)
        .fine_step(0.1)
        .box_width(72.0)
        .show(ui)
        .rect;
    if dose != before {
        s.dose_nm = (f64::from(dose) * 10.0).round() / 10.0;
    }
    ui.add_space(4.0);
    choose(
        ui,
        &mut s.flow,
        &[
            (HccFlow::Convection, "Convection"),
            (HccFlow::Diffusion, "Diffusion"),
        ],
    );
    ui.add_enabled_ui(s.flow == HccFlow::Convection, |ui| {
        number(
            ui,
            "Inlet pressure (Pa)",
            &mut s.pressure_pa,
            PRESSURE_PA.0..=PRESSURE_PA.1,
            0,
        );
    });
    at
}

/// The duration, and the exclusive model's events and start.
fn time_ui(ui: &mut Ui, s: &mut HccSettings) {
    section(ui, "Time");
    whole(ui, "Duration (days)", &mut s.days, DAYS.0..=DAYS.1);
    ui.add_enabled_ui(s.exclusive(), |ui| {
        pick(
            ui,
            "Event interval",
            &mut s.event_min,
            &EVENT_MINUTES,
            |m| format!("{m}\u{a0}min"),
        );
        input(ui, "Seed", |ui| {
            ui.add(egui::DragValue::new(&mut s.seed).speed(1.0))
        });
        note(
            ui,
            "The tumour at the start: the study's share of its cells, or all.",
        );
        choose(
            ui,
            &mut s.init,
            &[(HccInit::Burden, "Burden"), (HccInit::Dense, "Dense")],
        );
    });
}

/// The grid and the tumour's ellipsoid.
fn tissue_ui(ui: &mut Ui, s: &mut HccSettings) {
    section(ui, "Tissue");
    pick(ui, "Grid (voxels a side)", &mut s.grid, &GRIDS, |g| {
        format!("{g}³")
    });
    note(
        ui,
        &format!(
            "Voxels of {}\u{a0}µm in a box of 3\u{a0}mm.",
            voxstrata_doc::hcc::tenth(s.voxel_um())
        ),
    );
    for (k, axis) in AXES.iter().enumerate() {
        number(
            ui,
            &format!("Tumour axis {axis} (µm)"),
            &mut s.axes_um[k],
            AXIS_UM.0..=AXIS_UM.1,
            0,
        );
    }
    for (k, axis) in AXES.iter().enumerate() {
        number(
            ui,
            &format!("Rotation about {axis} (°)"),
            &mut s.rotation_deg[k],
            ROTATION_DEG.0..=ROTATION_DEG.1,
            0,
        );
    }
}

/// The limits of the engine's memory and of the result, enabled where `idle`; the result's at
/// most `keep_bytes` (the page's).
pub fn limits_ui(ui: &mut Ui, s: &mut HccSettings, idle: bool, keep_bytes: u64) {
    ui.add_enabled_ui(idle, |ui| {
        // each at most what the page holds (the web's host budget)
        let page = (keep_bytes >> 20) as u32;
        let within = |list: &[u32]| -> Vec<u32> {
            list.iter()
                .copied()
                .filter(|k| *k <= page.max(list[0]))
                .collect()
        };
        pick(
            ui,
            "Engine memory",
            &mut s.engine_mib,
            &within(&ENGINE_MIB),
            mib,
        );
        pick(
            ui,
            "Result memory",
            &mut s.keep_mib,
            &within(&KEEP_MIB),
            mib,
        );
    });
    *s = s.bounded();
}

/// `m` MiB as the form says it: "512 MiB", "2 GiB".
pub fn mib(m: u32) -> String {
    if m >= 1024 && m.is_multiple_of(1024) {
        format!("{}\u{a0}GiB", m / 1024)
    } else {
        format!("{m}\u{a0}MiB")
    }
}

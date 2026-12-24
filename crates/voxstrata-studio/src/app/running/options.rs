//! What may be chosen of a run on this machine: the engine, the edge of its voxels and the device,
//! each only where this machine takes it for the study.

use std::path::PathBuf;

use egui::{RichText, Ui, vec2};
use voxstrata_compute::run::local::{compiler_needed, refusal};
use voxstrata_compute::run::{Device, LocalOptions};
use voxstrata_doc::builder::check::{Checked, Engine};
use voxstrata_ui::widgets::form::{Choice, ChoiceBox, TextField, line_under};
use voxstrata_ui::{icons, theme_in};

use crate::builder::checks::CheckId;

/// What the user chose of a run on this machine. What is not for the study is not used.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Options {
    pub(super) engine: Option<Engine>,
    pub(super) device: Device,
    /// The edge of the voxels as it is typed, um.
    pub(super) edge: String,
}

/// What may be chosen for a study, as this machine takes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Offer {
    /// The study's own engine.
    own: Option<Engine>,
    /// The engine it can be run with in place of its own.
    other: Option<Engine>,
    /// The devices beside the automatic choice.
    devices: Vec<Device>,
}

/// What is known of the study of one check with some options.
pub(super) struct Judged {
    pub(super) of: (CheckId, Options),
    pub(super) offer: Offer,
    /// The options it is run with. (The simulator and the folder are not in them yet.)
    pub(super) options: LocalOptions,
    /// Why this machine does not run it.
    pub(super) refused: Option<String>,
    /// Whether that is about the options and not about the study.
    pub(super) of_options: bool,
    /// The engine whose compiler it needs.
    pub(super) compiler: Option<Engine>,
}

/// The name of `engine` as it is offered.
fn engine_name(engine: Engine) -> &'static str {
    match engine {
        Engine::Voxel => "Voxels",
        Engine::Fem => "Finite elements",
    }
}

fn device_name(device: Device) -> &'static str {
    match device {
        Device::Auto => "Automatic",
        Device::Cpu => "CPU",
        Device::Cuda => "GPU (CUDA)",
    }
}

/// The edge that is typed as `text`, um; none where it is none.
fn edge_of(text: &str) -> Option<f64> {
    let edge = text.trim().parse().ok();
    edge.filter(|edge: &f64| edge.is_finite() && *edge > 0.0)
}

/// Asks this machine about the study: what may be chosen for it, and whether it runs as it is
/// chosen.
pub(super) fn judge(
    of: (CheckId, Options),
    checked: &Checked,
    study: &serde_json::Value,
    scene: &serde_json::Value,
) -> Judged {
    // (neither has a say in what is asked here)
    let plain = LocalOptions {
        simulator: PathBuf::new(),
        runs: PathBuf::new(),
        engine: None,
        voxel_um: None,
        threads: None,
        device: Device::Auto,
    };
    let refused = |options: &LocalOptions| refusal(checked, study, scene, options);
    let of_study = refused(&plain);
    // an option is offered where it brings no refusal that the study does not have without it
    let takes = |options: &LocalOptions| refused(options).iter().all(|m| of_study.contains(m));
    let other = |own| match own {
        Engine::Voxel => LocalOptions {
            engine: Some(Engine::Fem),
            ..plain.clone()
        },
        // (with an edge, which it needs: which one is said in its own field)
        Engine::Fem => LocalOptions {
            engine: Some(Engine::Voxel),
            voxel_um: Some(10.0),
            ..plain.clone()
        },
    };
    // (what does not read as a study is not looked at for another engine)
    let own = checked.engine;
    let reads = checked.study.is_some() && checked.scene.is_some();
    let with_other = own.filter(|_| reads).map(other).filter(takes);
    let other = with_other.as_ref().and_then(|options| options.engine);
    let chosen = with_other.filter(|options| options.engine == of.1.engine);
    let base = chosen.unwrap_or_else(|| plain.clone());
    let devices = [Device::Cpu, Device::Cuda].into_iter().filter(|device| {
        let options = LocalOptions {
            device: *device,
            ..base.clone()
        };
        base.engine.or(own) == Some(Engine::Voxel) && takes(&options)
    });
    let devices: Vec<Device> = devices.collect();
    let mut options = base;
    if options.voxel_um.is_some() {
        options.voxel_um = edge_of(&of.1.edge);
    }
    options.device = match devices.contains(&of.1.device) {
        true => of.1.device,
        false => Device::Auto,
    };
    let first = of_study.into_iter().next();
    let of_options = first.is_none();
    let first = first.or_else(|| refused(&options).into_iter().next());
    let offer = Offer {
        own,
        other,
        devices,
    };
    Judged {
        of,
        offer,
        compiler: compiler_needed(study, scene, &options),
        options,
        of_options: of_options && first.is_some(),
        refused: first.map(|message| message.text),
    }
}

/// A row of the panel: its name and its `content` in the width that is left.
pub(super) fn row(ui: &mut Ui, name: &str, content: impl FnOnce(&mut Ui)) {
    let t = theme_in(ui);
    ui.horizontal(|ui| {
        ui.set_min_height(t.sizes.control);
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = vec2(NAMES, t.sizes.control);
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(size, left, |ui| {
            ui.set_min_size(size);
            let name = RichText::new(name).color(t.palette.muted);
            ui.add(egui::Label::new(name).selectable(false));
        });
        content(ui);
    });
}

/// The width of the names of the options, points.
const NAMES: f32 = 76.0;

/// Draws the options that the study takes, and what is wrong with them.
pub(super) fn show_options(ui: &mut Ui, options: &mut Options, judged: &Judged) {
    let p = theme_in(ui).palette;
    let offer = &judged.offer;
    let pick = |ui: &mut Ui, name: &str, chosen: usize, all: &[&str]| {
        let mut picked = None;
        row(ui, name, |ui| {
            let choice = ChoiceBox {
                salt: ui.make_persistent_id(("run-option", name)),
                name,
                shown: RichText::new(all[chosen]),
                wrong: false,
                width: ui.available_width(),
                chosen: Some(chosen),
            };
            let option = |i: usize| Choice {
                name: all[i].into(),
                ..Choice::default()
            };
            picked = choice.show(ui, all.len(), option).1;
        });
        picked
    };
    if let (Some(own), Some(other)) = (offer.own, offer.other) {
        let chosen = usize::from(judged.options.engine == Some(other));
        let names = [own, other].map(engine_name);
        if let Some(picked) = pick(ui, "Engine", chosen, &names) {
            options.engine = (picked == 1).then_some(other);
        }
        if chosen == 1 && other == Engine::Voxel {
            row(ui, "Voxel edge", |ui| {
                let room = ui.available_width() - 24.0;
                ui.allocate_ui(vec2(room, ui.available_height()), |ui| {
                    let field = TextField {
                        id: egui::Id::unique("run-voxel-edge"),
                        name: "Voxel edge",
                        hint: "",
                        wrong: judged.options.voxel_um.is_none(),
                        lines: 1,
                    };
                    field.show(ui, &mut options.edge);
                });
                ui.add_space(6.0);
                ui.label(RichText::new("\u{b5}m").color(p.muted));
            });
        }
    }
    if !offer.devices.is_empty() {
        let mut devices = vec![Device::Auto];
        devices.extend(&offer.devices);
        let chosen = devices.iter().position(|d| *d == judged.options.device);
        let names: Vec<&str> = devices.iter().map(|d| device_name(*d)).collect();
        if let Some(picked) = pick(ui, "Device", chosen.unwrap_or(0), &names) {
            options.device = devices[picked];
        }
    }
    if judged.of_options
        && let Some(why) = &judged.refused
    {
        line_under(ui, (icons::WARNING_CIRCLE, p.error), why, p.text);
    }
}

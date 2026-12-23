//! The gallery: every component in one page, for review, snapshots and the style guide.

use egui::{Color32, Frame, Margin, RichText, Stroke, Ui, vec2};
use serde_json::{Value, json};

use crate::widgets::form::{Form, FormEdit, FormNote, NoEditors};
use crate::widgets::{
    Colorbar, Command, CommandPalette, Corner, ListRow, RowState, Timeline, ToastKind, Toasts,
    ValueSlider, chip, colormap_bar, field, icon_button, kbd, overlay, pill, primary_button,
    scale_bar, section, segmented, switch, value_text, view_toolbar,
};
use crate::{ThemeKind, icons, theme, weight};

/// Viridis through five stops (for demonstrations; the renderer has the real maps).
pub fn viridis(t: f32) -> Color32 {
    const STOPS: [[u8; 3]; 5] = [
        [68, 1, 84],
        [59, 82, 139],
        [33, 145, 140],
        [94, 201, 98],
        [253, 231, 37],
    ];
    let x = t.clamp(0.0, 1.0) * 4.0;
    let i = (x.floor() as usize).min(3);
    let f = x - i as f32;
    let [a, b] = [STOPS[i], STOPS[i + 1]];
    let mix = |k: usize| (f32::from(a[k]) + (f32::from(b[k]) - f32::from(a[k])) * f).round() as u8;
    Color32::from_rgb(mix(0), mix(1), mix(2))
}

/// Magma through five stops.
pub fn magma(t: f32) -> Color32 {
    const STOPS: [[u8; 3]; 5] = [
        [0, 0, 4],
        [81, 18, 124],
        [183, 55, 121],
        [252, 137, 97],
        [252, 253, 191],
    ];
    let x = t.clamp(0.0, 1.0) * 4.0;
    let i = (x.floor() as usize).min(3);
    let f = x - i as f32;
    let [a, b] = [STOPS[i], STOPS[i + 1]];
    let mix = |k: usize| (f32::from(a[k]) + (f32::from(b[k]) - f32::from(a[k])) * f).round() as u8;
    Color32::from_rgb(mix(0), mix(1), mix(2))
}

/// What the gallery's components edit.
#[derive(Debug, Clone)]
pub struct GalleryState {
    /// The theme shown.
    pub theme: ThemeKind,
    mode: usize,
    scale: usize,
    density: f32,
    step: f32,
    shading: bool,
    chips: [bool; 3],
    times: Vec<f64>,
    current: usize,
    playing: bool,
    speed: f32,
    view_mode: usize,
    selected_row: usize,
    /// The command palette.
    pub palette: CommandPalette,
    /// The toasts.
    pub toasts: Toasts,
    last_command: Option<String>,
}

impl Default for GalleryState {
    fn default() -> Self {
        GalleryState {
            theme: ThemeKind::GraphiteDark,
            mode: 0,
            scale: 0,
            density: 0.62,
            step: 0.5,
            shading: true,
            chips: [true, false, false],
            times: (0..=30).map(|i| f64::from(i) * 10.0).collect(),
            current: 12,
            playing: false,
            speed: 1.0,
            view_mode: 0,
            selected_row: 1,
            palette: CommandPalette::default(),
            toasts: Toasts::default(),
            last_command: None,
        }
    }
}

impl GalleryState {
    /// Whether chip `i` of the inspector is on.
    pub fn chip_on(&self, i: usize) -> bool {
        self.chips[i]
    }
    /// The id of the last command chosen in the palette.
    pub fn last_command(&self) -> Option<&str> {
        self.last_command.as_deref()
    }
}

/// The commands the gallery's palette offers.
pub fn sample_commands() -> Vec<Command> {
    vec![
        Command::new("open", "Data", "Open store...").shortcut("Ctrl O"),
        Command::new("open-remote", "Data", "Open remote host..."),
        Command::new("add-slice", "View", "Add slice view"),
        Command::new("reset-camera", "View", "Reset camera").shortcut("R"),
        Command::new("screenshot", "View", "Save screenshot...").shortcut("Ctrl Shift S"),
        Command::new("play", "Time", "Play or pause").shortcut("Space"),
        Command::new("run", "Study", "Run study locally").shortcut("Ctrl R"),
        Command::new("submit", "Study", "Submit to Slurm..."),
        Command::new("theme", "App", "Switch theme"),
    ]
}

fn card(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    let t = theme(ui.ctx());
    Frame::new()
        .fill(t.palette.panel)
        .stroke(Stroke::new(1.0, t.palette.line))
        .corner_radius(t.radii.control)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(crate::text(title, weight::SEMIBOLD).size(t.text.title));
            ui.add_space(6.0);
            content(ui);
        });
}

/// Draw the gallery; returns whether the theme changed (the host re-installs it).
pub fn gallery(ui: &mut Ui, s: &mut GalleryState) -> bool {
    let t = theme(ui.ctx());
    let p = t.palette;
    let mut theme_changed = false;
    if let Some(id) = s.palette.show(ui.ctx(), &sample_commands()) {
        s.toasts
            .add(ui.ctx(), ToastKind::Info, format!("Command: {id}"), 3.0);
        s.last_command = Some(id);
    }
    ui.horizontal(|ui| {
        ui.label(crate::text("voxstrata-ui", weight::SEMIBOLD).size(t.text.heading));
        ui.label(RichText::new("Graphite design system").color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut i = ThemeKind::ALL
                .iter()
                .position(|k| *k == s.theme)
                .unwrap_or(0);
            let labels: Vec<&str> = ThemeKind::ALL.iter().map(|k| k.label()).collect();
            if segmented(ui, &mut i, &labels, Some(330.0)).changed() {
                s.theme = ThemeKind::ALL[i];
                theme_changed = true;
            }
        });
    });
    ui.add_space(8.0);
    ui.columns(3, |cols| {
        let [a, b, c] = cols else { unreachable!() };
        card(a, "Buttons", |ui| {
            ui.horizontal(|ui| {
                primary_button(ui, &format!("{}  Run study", icons::PLAY));
                let _ = ui.button("Secondary");
                icon_button(ui, icons::GEAR, "Settings", Some("Ctrl ,"));
                icon_button(ui, icons::CAMERA, "Screenshot", None);
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                pill(ui, "live \u{00b7} t 181/181", p.success, true);
                pill(ui, "L1 \u{00b7} refining", p.warning, false);
                kbd(ui, "Ctrl K");
            });
        });
        a.add_space(8.0);
        card(a, "Lists", |ui| {
            section(ui, "Sources");
            let rows = [
                ListRow::new("hepatobiliary")
                    .icon(icons::DATABASE)
                    .mono_tag("result/5"),
                ListRow::new("ged")
                    .indent(1)
                    .dot(Color32::from_rgb(33, 145, 140))
                    .tag("mM"),
                ListRow::new("cells.ged")
                    .indent(1)
                    .dot(Color32::from_rgb(253, 231, 37))
                    .tag("mM"),
                ListRow::new("vessels")
                    .icon(icons::TREE_STRUCTURE)
                    .mono_tag("geometry/1"),
            ];
            for (i, row) in rows.into_iter().enumerate() {
                let state = if i == s.selected_row {
                    RowState::Selected
                } else {
                    RowState::Normal
                };
                if row.state(state).show(ui).clicked() {
                    s.selected_row = i;
                }
            }
            section(ui, "Layers");
            ListRow::new("ged \u{00b7} volume")
                .icon(icons::EYE)
                .state(RowState::Active)
                .show(ui);
            ListRow::new("pressure \u{00b7} lines")
                .icon(icons::EYE_SLASH)
                .state(RowState::Off)
                .show(ui);
        });
        card(b, "Inspector", |ui| {
            segmented(ui, &mut s.mode, &["Volume", "MIP", "Iso"], None);
            ui.add_space(4.0);
            field(ui, "Colormap", |ui| colormap_bar(ui, 14.0, &viridis));
            field(ui, "Range", |ui| {
                value_text(ui, "0.00 \u{2013} 1.20", "mM");
            });
            field(ui, "Scale", |ui| {
                segmented(ui, &mut s.scale, &["lin", "log"], Some(90.0))
            });
            field(ui, "Density", |ui| {
                ValueSlider::new("Density", &mut s.density, 0.0..=1.0).show(ui)
            });
            field(ui, "Step", |ui| {
                ValueSlider::new("Step", &mut s.step, 0.25..=2.0)
                    .unit("vx")
                    .decimals(2)
                    .show(ui)
            });
            field(ui, "Shading", |ui| switch(ui, &mut s.shading, "Shading"));
            field(ui, "Clip", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (i, label) in ["x > 240 \u{00b5}m", "z < 96 \u{00b5}m", "+ plane"]
                        .iter()
                        .enumerate()
                    {
                        if chip(ui, label, s.chips[i]).clicked() {
                            s.chips[i] = !s.chips[i];
                        }
                    }
                })
            });
        });
        card(c, "View overlays", |ui| {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 220.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(rect, t.radii.control, p.view);
            // a stand-in for rendered data
            for (k, (dx, dy, r)) in [(0.35, 0.45, 60.0), (0.62, 0.55, 46.0), (0.5, 0.35, 30.0)]
                .iter()
                .enumerate()
            {
                let c = rect.min + vec2(rect.width() * dx, rect.height() * dy);
                for i in (0..12).rev() {
                    let f = i as f32 / 12.0;
                    painter.circle_filled(
                        c,
                        r * (0.3 + 0.7 * f),
                        crate::tokens::with_alpha(viridis(1.0 - f * 0.9 - k as f32 * 0.05), 0.18),
                    );
                }
            }
            overlay(ui, rect, Corner::TopLeft, ui.scope_id().with("tl"), |ui| {
                ui.label(crate::text("ged", weight::SEMIBOLD));
                ui.label(RichText::new("volume \u{00b7} 3D").weak());
            });
            overlay(ui, rect, Corner::TopRight, ui.scope_id().with("tr"), |ui| {
                view_toolbar(ui, &mut s.view_mode, &["3D", "Slice", "Iso"]);
            });
            overlay(
                ui,
                rect,
                Corner::BottomLeft,
                ui.scope_id().with("bl"),
                |ui| {
                    ui.label(RichText::new("0.734").monospace().strong());
                    ui.label(RichText::new("mM").weak());
                },
            );
            overlay(
                ui,
                rect,
                Corner::BottomRight,
                ui.scope_id().with("br"),
                |ui| {
                    Colorbar {
                        sample: &viridis,
                        range: [0.0, 1.2],
                        label: "ged [mM]",
                        width: 150.0,
                        log: false,
                        marks: &[],
                    }
                    .show(ui);
                },
            );
            let mut sb = ui.new_child(egui::UiBuilder::new().max_rect(
                egui::Rect::from_center_size(
                    rect.center_bottom() - vec2(0.0, 52.0),
                    vec2(80.0, 20.0),
                ),
            ));
            scale_bar(&mut sb, 60.0, "200 \u{00b5}m");
        });
        c.add_space(8.0);
        card(c, "Notices", |ui| {
            ui.horizontal(|ui| {
                for (kind, label) in [
                    (ToastKind::Info, "Info"),
                    (ToastKind::Success, "Success"),
                    (ToastKind::Warning, "Warning"),
                    (ToastKind::Error, "Error"),
                ] {
                    if ui.button(label).clicked() {
                        s.toasts.add(
                            ui.ctx(),
                            kind,
                            format!("{label}: the store opened in 0.2 s"),
                            4.0,
                        );
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .button(format!("{}  Command palette", icons::COMMAND))
                    .clicked()
                {
                    s.palette.open = true;
                }
                kbd(ui, "Ctrl K");
            });
            if let Some(id) = &s.last_command {
                ui.label(RichText::new(format!("last command: {id}")).weak());
            }
        });
    });
    ui.add_space(8.0);
    card(ui, "Timeline", |ui| {
        let resident = [0..12, 13..18];
        let coarse = [12..13, 18..23];
        Timeline {
            times: &s.times,
            current: &mut s.current,
            playing: &mut s.playing,
            held: &mut false,
            speed: &mut s.speed,
            resident: &resident,
            coarse: &coarse,
            unit: "s",
        }
        .show(ui);
    });
    s.toasts.show(ui.ctx());
    theme_changed
}

/// What the gallery's form edits: a value with each construct a form draws.
#[derive(Debug, Clone)]
pub struct FormGallery {
    schema: Value,
    value: Value,
    notes: Vec<FormNote>,
    /// A place for the form to show in the next frame.
    pub reveal: Option<String>,
}

impl Default for FormGallery {
    fn default() -> Self {
        let note = |pointer: &str, error, text: &str| FormNote {
            pointer: pointer.into(),
            error,
            text: text.into(),
        };
        FormGallery {
            schema: form_schema(),
            value: json!({
                "version": "sample/1",
                "id": "ged",
                "diffusion": 200.0,
                "decay": -0.5,
                "phase": "blood",
                "centre_um": [120, 80.5, -40],
                "conditions": [
                    {"tag": "portal", "fixed": 1.2},
                    {"tag": "central_vein_of_the_first_lobule", "flux": 0},
                    {},
                ],
                "size": {"wall_um": 5},
                "totals": {"A": 77710000.0},
                "source": {"map": "zonation", "points": [[0, 0.1], [1, 0.4]]},
                "extra": {"any": [1, 2]},
            }),
            notes: vec![
                note("/decay", true, "It is -0.5, and the least is 0."),
                note(
                    "/conditions/1/flux",
                    false,
                    "A flux of 0 is the same as no condition at all: the tag can be left out.",
                ),
                note(
                    "/conditions/2/tag",
                    true,
                    "'tag' is missing: give it a value.",
                ),
                note("/time", true, "'time' is missing: give it a value."),
            ],
            reveal: None,
        }
    }
}

impl FormGallery {
    /// The value as it is edited.
    pub fn value(&self) -> &Value {
        &self.value
    }

    /// Does an edit of the form.
    fn apply(&mut self, edit: FormEdit) {
        let split = |pointer: &str| {
            let (parent, key) = pointer.rsplit_once('/').unwrap_or_default();
            (parent.to_owned(), key.replace("~1", "/").replace("~0", "~"))
        };
        match edit {
            FormEdit::Set(at, value) => {
                if let Some(old) = self.value.pointer_mut(&at) {
                    *old = value;
                }
            }
            FormEdit::Insert(at, index, value) => {
                if let Some(Value::Array(items)) = self.value.pointer_mut(&at) {
                    items.insert(index, value);
                    return;
                }
                let (parent, key) = split(&at);
                if let Some(Value::Object(object)) = self.value.pointer_mut(&parent) {
                    object.insert(key, value);
                }
            }
            FormEdit::Remove(at) => {
                let (parent, key) = split(&at);
                match (self.value.pointer_mut(&parent), key.parse::<usize>()) {
                    (Some(Value::Array(items)), Ok(i)) => {
                        items.remove(i);
                    }
                    (Some(Value::Object(object)), _) => {
                        object.remove(&key);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The schema of the gallery's form.
fn form_schema() -> Value {
    let positive = json!({"type": "number", "exclusiveMinimum": 0});
    json!({
        "type": "object",
        "required": ["version", "id", "diffusion", "time"],
        "properties": {
            "version": {"const": "sample/1", "description": "The version of the format."},
            "id": {"type": "string", "description": "The name of the field, once in a study."},
            "diffusion": {"type": "number", "description": "How fast the field spreads."},
            "time": {"$ref": "#/$defs/Time"},
            "decay": {"type": "number", "default": 0.0},
            "initial": {"type": "number", "default": 0.0},
            "phase": {
                "description": "The phase of the tissue the field lives in.",
                "oneOf": [
                    {"const": "blood", "description": "The blood of the sinusoids."},
                    {"const": "bile", "description": "The bile of the canaliculi."},
                ],
            },
            "solver": {"enum": ["batched", "engine"], "default": "batched"},
            "advection": {"type": "boolean"},
            "balance": {"type": "boolean", "default": true},
            "centre_um": {
                "type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3,
            },
            "conditions": {"type": "array", "items": {"$ref": "#/$defs/Condition"}},
            "size": {"$ref": "#/$defs/Size"},
            "raster": {"anyOf": [{"$ref": "#/$defs/Size"}, {"type": "null"}]},
            "totals": {
                "type": "object",
                "additionalProperties": positive,
                "propertyNames": {"enum": ["A", "P", "V"]},
            },
            "source": {"anyOf": [{"type": "number"}, {"$ref": "#/$defs/Table"}]},
            "terminal_conductance_total_um3_per_s_pa": {"type": "number"},
            "extra": {"type": "object"},
        },
        "$defs": {
            "Time": {"type": "object", "properties": {"end": positive}, "required": ["end"]},
            "Size": {
                "type": "object",
                "properties": {
                    "wall_um": {"type": "number", "default": 5.0},
                    "interior_um": {"type": "number", "default": 20.0},
                },
            },
            "Condition": {
                "type": "object",
                "properties": {
                    "tag": {"type": "string"},
                    "fixed": {"type": "number"},
                    "flux": {"type": "number"},
                },
                "required": ["tag"],
                "oneOf": [{"required": ["fixed"]}, {"required": ["flux"]}],
            },
            "Table": {
                "type": "object",
                "properties": {
                    "map": {"type": "string"},
                    "points": {"type": "array", "items": {
                        "type": "array",
                        "prefixItems": [{"type": "number"}, {"type": "number"}],
                        "minItems": 2, "maxItems": 2,
                    }},
                },
                "required": ["map", "points"],
            },
        },
    })
}

/// The unit of a number of the gallery's form.
fn form_unit(pointer: &str) -> Option<&'static str> {
    let units = [
        ("diffusion", "um^2/s"),
        ("decay", "1/s"),
        ("initial", "mM"),
        ("_um", "um"),
        ("fixed", "mM"),
        ("flux", "mM*um/s"),
        ("end", "s"),
        ("/A", "um^3/(s*Pa)"),
        ("_pa", "um^3/(s*Pa)"),
    ];
    // (the numbers of a place in space have the unit of its key)
    let key = pointer.trim_end_matches(|c: char| c.is_ascii_digit() || c == '/');
    let found = units.iter().find(|(end, _)| key.ends_with(end));
    found.map(|(_, unit)| *unit)
}

/// Draw the form of the gallery in the width there is; `read_only` to look at alone.
pub fn form_gallery(ui: &mut Ui, s: &mut FormGallery, read_only: bool) {
    let reveal = if read_only { None } else { s.reveal.take() };
    let out = ui
        .push_id(read_only, |ui| {
            Form {
                root: &s.schema,
                schema: &s.schema,
                value: Some(&s.value),
                index: 0,
                pointer: "",
                notes: &s.notes,
                units: &form_unit,
                editors: &mut NoEditors,
                read_only,
                reveal: reveal.as_deref(),
            }
            .show(ui)
        })
        .inner;
    for edit in out.edits {
        s.apply(edit);
    }
}

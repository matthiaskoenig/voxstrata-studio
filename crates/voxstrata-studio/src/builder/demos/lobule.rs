//! The lobule demos: the scene of a lobule in the plane, the inputs of the demo as values of the
//! study and of its scene, and the form of them.

use egui::accesskit::Action;
use egui::{Key, Modifiers, RichText, Ui};
use serde_json::{Value, json};
use voxstrata_doc::builder::StudyDoc;
use voxstrata_doc::builder::check::Level;
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_doc::lobule::{self as bounds, LobuleRun};
use voxstrata_ui::widgets::form::line_under;
use voxstrata_ui::widgets::{section, segmented};
use voxstrata_ui::{icons, theme_in};

use super::{Demo, Wish};
use crate::builder::Builder;
use crate::builder::editors::plain_number;
use crate::run_panel::{DEMO_MINUTES, Lobule, input};

/// The time between two output times of the demo, s.
pub const OUTPUT_EVERY_S: f64 = 60.0;

/// The longest duration that is given an output each minute, min.
const MOST_MINUTES: f64 = 10_000.0;

/// The most messages under an input: each output past the end has one.
const MOST_NOTES: usize = 2;

/// The names of the lobule's tags and its zonation map, as the study of the demo names them.
pub const TAGS: [(&str, &str); 5] = [
    ("centre", "central_wall"),
    ("corner", "portal_wall"),
    ("outer", "field_cut"),
    ("area", "tissue"),
    ("zonation", "zonation"),
];

/// The name the study of the demo gives a `part` of the lobule.
fn tag(part: &str) -> &'static str {
    let tag = TAGS.iter().find(|(of, _)| *of == part);
    tag.map_or("", |(_, tag)| tag)
}

/// The scene of the demo's lobule in the plane.
pub(super) fn scene() -> Value {
    let l = Lobule::DEMO;
    json!({
        "version": "scene/1",
        "dimension": 2,
        "units": {"length": "um"},
        "mesh": {
            "format": "lobules",
            "lobule_radius_um": plain_number(l.radius_um),
            "rings": l.rings,
            "jitter": plain_number(l.jitter),
            "seed": l.seed,
            "centre": {"radius_um": plain_number(l.central_um), "tag": tag("centre")},
            "corner": {"radius_um": plain_number(l.portal_um), "tag": tag("corner")},
            "outer_tag": tag("outer"),
            "area_tag": tag("area"),
            "size": {
                "wall_um": plain_number(l.wall_um),
                "interior_um": plain_number(l.interior_um),
            },
            "zonation": {"map": tag("zonation")},
        },
    })
}

/// An input of the demo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// The radius of the lobule.
    Radius,
    /// The rings of neighbouring lobules.
    Rings,
    /// How far the veins are moved.
    Jitter,
    /// The seed of that.
    Seed,
    /// The radius of the central vein.
    Central,
    /// The radius of the portal veins.
    Portal,
    /// The size of the elements at the walls.
    Wall,
    /// The size of the elements inside.
    Interior,
    /// The time simulated, min.
    Minutes,
}

/// What a value of the scene is where it is not given: its schema's own.
const NOT_GIVEN: [Input; 3] = [Input::Rings, Input::Jitter, Input::Seed];

impl Input {
    /// Every input, in the order of the form.
    pub const ALL: [Input; 9] = [
        Input::Radius,
        Input::Rings,
        Input::Jitter,
        Input::Seed,
        Input::Central,
        Input::Portal,
        Input::Wall,
        Input::Interior,
        Input::Minutes,
    ];

    /// Its name in the form.
    fn label(self) -> &'static str {
        match self {
            Input::Radius => "Radius (µm)",
            Input::Rings => "Rings",
            Input::Jitter => "Jitter",
            Input::Seed => "Seed",
            Input::Central => "Central vein (µm)",
            Input::Portal => "Portal veins (µm)",
            Input::Wall => "Wall size (µm)",
            Input::Interior => "Interior size (µm)",
            Input::Minutes => "Duration (min)",
        }
    }

    /// Its name in a link.
    fn in_link(self) -> &'static str {
        bounds::NAMES[self as usize]
    }

    /// Where its value is.
    fn at(self) -> At {
        let pointer = match self {
            Input::Radius => "/mesh/lobule_radius_um",
            Input::Rings => "/mesh/rings",
            Input::Jitter => "/mesh/jitter",
            Input::Seed => "/mesh/seed",
            Input::Central => "/mesh/centre/radius_um",
            Input::Portal => "/mesh/corner/radius_um",
            Input::Wall => "/mesh/size/wall_um",
            Input::Interior => "/mesh/size/interior_um",
            Input::Minutes => return At::new(Part::Study, "/time/end"),
        };
        At::new(Part::Scene, pointer)
    }

    /// Where the values are that it gives.
    fn places(self) -> Vec<At> {
        match self {
            Input::Minutes => vec![self.at(), At::new(Part::Study, "/time/outputs")],
            _ => vec![self.at()],
        }
    }

    /// Its value in the demo.
    pub fn default(self) -> f64 {
        let l = Lobule::DEMO;
        match self {
            Input::Radius => l.radius_um,
            Input::Rings => l.rings.into(),
            Input::Jitter => l.jitter,
            Input::Seed => l.seed.into(),
            Input::Central => l.central_um,
            Input::Portal => l.portal_um,
            Input::Wall => l.wall_um,
            Input::Interior => l.interior_um,
            Input::Minutes => DEMO_MINUTES.into(),
        }
    }

    /// The least and the most of it that a link names, and that its steps give.
    fn bounds(self) -> (f64, f64) {
        let whole = |(least, most): (u32, u32)| (f64::from(least), f64::from(most));
        match self {
            Input::Radius => bounds::RADIUS_UM,
            Input::Rings => whole(bounds::RINGS),
            Input::Jitter => bounds::JITTER,
            Input::Seed => whole(bounds::SEEDS),
            Input::Central | Input::Portal => bounds::VEIN_UM,
            Input::Wall => bounds::WALL_UM,
            Input::Interior => bounds::INTERIOR_UM,
            Input::Minutes => whole(bounds::MINUTES),
        }
    }

    /// The decimals a link gives it.
    fn decimals(self) -> usize {
        if self == Input::Jitter { 2 } else { 0 }
    }

    /// Whether it is a whole number in the scene.
    fn is_whole(self) -> bool {
        matches!(self, Input::Rings | Input::Seed)
    }

    /// Its value in `run`, if a link names it.
    pub fn named(self, run: &LobuleRun) -> Option<f64> {
        match self {
            Input::Radius => run.radius_um,
            Input::Rings => run.rings.map(f64::from),
            Input::Jitter => run.jitter,
            Input::Seed => run.seed.map(f64::from),
            Input::Central => run.central_um,
            Input::Portal => run.portal_um,
            Input::Wall => run.wall_um,
            Input::Interior => run.interior_um,
            Input::Minutes => run.minutes.map(f64::from),
        }
    }

    /// Names it in `run` where its `value` is one that a link gives exactly, and not the demo's.
    pub(super) fn name(self, run: &mut LobuleRun, value: Option<f64>) {
        let (least, most) = self.bounds();
        let is_given = |v: &f64| {
            let decimals = self.decimals();
            let is_exact = format!("{v:.decimals$}").parse() == Ok(*v);
            (least..=most).contains(v) && is_exact && *v != self.default()
        };
        let value = value.filter(is_given);
        let whole = value.map(|v| v as u32);
        match self {
            Input::Radius => run.radius_um = value,
            Input::Rings => run.rings = whole,
            Input::Jitter => run.jitter = value,
            Input::Seed => run.seed = whole,
            Input::Central => run.central_um = value,
            Input::Portal => run.portal_um = value,
            Input::Wall => run.wall_um = value,
            Input::Interior => run.interior_um = value,
            Input::Minutes => run.minutes = whole,
        }
    }

    /// Its value in `doc`; none where that is no number.
    pub fn read(self, doc: &StudyDoc) -> Option<f64> {
        let value = match doc.get(&self.at()) {
            None | Some(Value::Null) if NOT_GIVEN.contains(&self) => 0.0,
            value => value?.as_f64()?,
        };
        Some(match self {
            Input::Minutes => value / 60.0,
            _ => value,
        })
    }

    /// What gives it `value`: of the duration the end and an output each minute.
    pub fn command(self, value: f64) -> Command {
        let set = |at: At, value: Value| Edit::Set { at, value };
        let edits = match self {
            Input::Minutes => {
                // (a number of minutes past what is held is one of the longest)
                let end = value.min(MOST_MINUTES) * 60.0;
                let mut places = self.places().into_iter();
                let values = [plain_number(end), Value::from(outputs(end))];
                let both = places.by_ref().zip(values);
                both.map(|(at, value)| set(at, value)).collect()
            }
            _ => vec![set(self.at(), plain_number(value))],
        };
        let name = self.label().split(" (").next().unwrap_or_default();
        let at = self.at();
        Command {
            label: format!("Change {}", name.to_lowercase()),
            edits,
            // (what is dragged or typed is one step)
            merge: Some(format!("demo {}{}", at.part, at.pointer)),
        }
    }
}

/// The output times up to the `end`, s: each minute, and the end.
fn outputs(end: f64) -> Vec<Value> {
    let each = (0..).map(|n| f64::from(n) * OUTPUT_EVERY_S);
    let mut times: Vec<Value> = each.take_while(|t| *t < end).map(plain_number).collect();
    times.push(plain_number(end));
    times
}

/// A row of `input`, which holds `value` (none: there is none); the value it was given, and where
/// its number is.
fn number(ui: &mut Ui, of: Input, value: Option<f64>) -> (Option<f64>, egui::Rect) {
    let mut given = value.unwrap_or(of.default());
    let (least, most) = of.bounds();
    let step = 10f64.powi(-(of.decimals() as i32));
    let mut is_given = false;
    let field = input(ui, of.label(), |ui| {
        // (a step of the keys and of a screen reader; a field that is held takes none)
        let id = ui.next_auto_id();
        let enabled = ui.is_enabled();
        let focused = enabled && ui.memory(|m| m.has_focus(id));
        let steps = ui.input_mut(|i| {
            let mut steps = 0i32;
            i.consume_accesskit_action_requests(id, |request| {
                let step = match request.action {
                    Action::Increment => 1,
                    Action::Decrement => -1,
                    _ => return false,
                };
                steps += if enabled { step } else { 0 };
                true
            });
            if focused {
                steps += i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as i32
                    - i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as i32;
            }
            steps
        });
        let rounded = |v: f64| (v / step).round() * step;
        let tidy = |v: f64| {
            let decimals = of.decimals();
            format!("{v:.decimals$}").parse().unwrap_or(v)
        };
        if steps != 0 {
            given = tidy((given + f64::from(steps) * step).clamp(least, most));
            is_given = true;
        }
        let before = given;
        let is_missing = value.is_none() && !is_given;
        let field = egui::DragValue::new(&mut given)
            .speed(if of.is_whole() { 0.1 } else { step })
            .min_decimals(of.decimals())
            .max_decimals(9)
            .custom_formatter(move |v, _| match is_missing {
                true => "missing".to_owned(),
                false => {
                    let decimals = of.decimals();
                    let short = format!("{v:.decimals$}");
                    let is_whole = short.parse() == Ok(v);
                    if is_whole {
                        short
                    } else {
                        plain_number(v).to_string()
                    }
                }
            })
            // (what is no number changes nothing)
            .custom_parser(|text| {
                let text = text.trim().replace('\u{2212}', "-");
                text.parse::<f64>().ok().filter(|v| v.is_finite())
            });
        let response = ui.add(field);
        if given != before {
            // a drag stays where the demo is one that runs; what is typed is checked
            if response.dragged() {
                given = tidy(rounded(given).clamp(least, most));
            } else if of.is_whole() {
                given = given.round();
            }
            is_given |= given != before;
        }
        if enabled && ui.memory(|m| m.has_focus(id)) {
            // the arrows up and down step the value, and never move the focus to another field
            // (see `run_panel::whole`)
            if !ui.memory(|m| m.had_focus_last_frame(id)) {
                ui.ctx().request_repaint();
            }
            let filter = egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        }
        response
    });
    (is_given.then_some(given), field.rect)
}

impl Builder {
    /// Draws the form of the demo that is open.
    pub(in crate::builder) fn demo_form(&mut self, ui: &mut Ui) {
        let Some(of) = &self.demo else {
            return;
        };
        let t = theme_in(ui);
        let p = t.palette;
        let (demo, is_held) = (of.demo, of.is_held);
        let (_, holds) = of.link(&self.doc);
        let inputs = of.inputs(&self.doc);
        let mut wish = None;
        let mut chosen = Demo::ALL.iter().position(|of| *of == demo).unwrap_or(0);
        let labels = Demo::ALL.map(Demo::label);
        let changed = ui.add_enabled_ui(!is_held, |ui| segmented(ui, &mut chosen, &labels, None));
        if changed.inner.changed() && Demo::ALL[chosen] != demo {
            wish = Some(Wish::Open {
                demo: Demo::ALL[chosen],
                inputs: Box::new(inputs),
                named: Box::new(of.named.clone()),
            });
        }
        if let Some(hint) = demo.hint() {
            ui.add_space(4.0);
            let hint = RichText::new(hint).color(p.muted).size(t.text.small);
            ui.add(egui::Label::new(hint).wrap());
        }
        if !holds {
            ui.add_space(6.0);
            let told =
                "The link does not hold every change made here. Save the study to keep them.";
            line_under(ui, (icons::WARNING, p.warning), told, p.text);
            ui.add_space(2.0);
            if ui.button("Save the study").clicked() {
                wish = Some(Wish::Save);
            }
        }
        let is_lobule = self.doc.value(Part::Scene)["mesh"]["format"] == "lobules";
        let mut given = None;
        let mut fields_at = Vec::new();
        let mut row = |ui: &mut Ui, input: Input| {
            let (value, at) = number(ui, input, input.read(&self.doc));
            fields_at.push((input.in_link(), at));
            if let Some(value) = value {
                given = Some((input, value));
            }
            self.notes_of(ui, input);
        };
        if is_lobule {
            ui.add_enabled_ui(!is_held && !demo.is_slab(), |ui| {
                section(ui, "Lobule");
                for input in &Input::ALL[..6] {
                    row(ui, *input);
                }
                section(ui, "Mesh");
                for input in &Input::ALL[6..8] {
                    row(ui, *input);
                }
            });
        } else {
            ui.add_space(6.0);
            let word = "The mesh of the scene is not one of lobules any more: see Scene.";
            line_under(ui, (icons::INFO, p.muted), word, p.muted);
        }
        ui.add_enabled_ui(!is_held, |ui| {
            section(ui, "Simulation");
            row(ui, Input::Minutes);
            let end = self.doc.get(&Input::Minutes.at()).and_then(Value::as_f64);
            let times = self.doc.get(&At::new(Part::Study, "/time/outputs"));
            let is_each = end.zip(times).is_some_and(|(end, times)| {
                end <= MOST_MINUTES * 60.0 && super::same(times, &Value::from(outputs(end)))
            });
            if !is_each {
                let word = "The outputs of the study are not each minute. Another duration makes \
                            them so.";
                line_under(ui, (icons::INFO, p.muted), word, p.muted);
            }
        });
        if let Some((input, value)) = given {
            self.set_input(input, value);
        }
        if let Some(of) = &mut self.demo {
            of.fields_at = fields_at;
            of.wish = wish.or(of.wish.take());
        }
    }

    /// What is wrong with `input`, under it.
    fn notes_of(&self, ui: &mut Ui, input: Input) {
        let p = theme_in(ui).palette;
        let places = input.places();
        let messages = self.shown.messages.iter().filter(|message| {
            let is_there = places.iter().any(|place| message.at.is_in(place));
            is_there && message.level != Level::Note
        });
        for message in messages.take(MOST_NOTES) {
            let (icon, color) = match message.level {
                Level::Error => (icons::WARNING_CIRCLE, p.error),
                _ => (icons::WARNING, p.warning),
            };
            line_under(ui, (icon, color), &message.text, color);
        }
    }

    /// Whether the form of the demo is shown, and shows what `touched` changed.
    pub(in crate::builder) fn demo_shows(&self, touched: &[At]) -> bool {
        let is_shown = self.demo.is_some()
            && self.selected.part == Part::Study
            && self.selected.pointer.is_empty();
        let places: Vec<At> = Input::ALL.into_iter().flat_map(Input::places).collect();
        let is_input = |at: &At| places.iter().any(|place| at == place);
        is_shown && touched.iter().all(is_input)
    }
}

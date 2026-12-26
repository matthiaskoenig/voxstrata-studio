//! The names a study gives of its cell model.
//!
//! What each engine takes is what the simulator refuses when it loads the model, not only what
//! the model lacks: a compartment is a parameter to it, and a species nothing changes cannot be
//! exchanged with a field. What the names of a model do not tell, as its math, is left to the run.

use std::collections::{HashMap, HashSet};

use contracts::Phase;
use serde::Deserialize;
use serde_json::Value;
use voxstrata_data::sbml::{CellModel, Compartment, Parameter, Rule, Species};

use super::cross::{Say, items, listed};
use super::{Engine, Level, cut};
use crate::command::{At, Part};

/// The compartments that follow the tissue, by their keys in `cells.volumes`. The whole voxel is
/// the last: where it shares a compartment with a phase, it is the one to change.
const VOLUMES: [&str; 4] = ["blood", "cells", "bile", "voxel"];

/// The compartment the voxel engine takes for the whole voxel where the study names none.
const WHOLE_VOXEL: &str = "Vvoxel";

/// What a study names of its cell model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    /// A species exchanged with a field (`cells.species`).
    Species,
    /// A compartment that follows the tissue (`cells.volumes`).
    Volume,
    /// A parameter whose value the study gives (`cells.parameters`).
    Parameter,
    /// A value written per cell (`cells.outputs`).
    Output,
    /// A parameter written as an image (`voxel.cell_outputs`).
    Image,
    /// A parameter that starts in space (`voxel.initial_states`).
    Start,
}

/// One of the names in a cell model that a study may give.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Offered<'a> {
    /// The id, which the study gives.
    pub id: &'a str,
    /// The name for people.
    pub name: Option<&'a str>,
    /// The compartment of a species.
    pub compartment: Option<&'a str>,
    /// The value of a parameter or the size of a compartment, as the model gives it.
    pub value: Option<f64>,
    /// The unit, as the model names it.
    pub units: Option<&'a str>,
    /// Whether an initial assignment sets the value as a run starts, whatever `value` is.
    pub assigned: bool,
}

impl AsRef<str> for Offered<'_> {
    fn as_ref(&self) -> &str {
        self.id
    }
}

impl<'a> From<&'a Species> for Offered<'a> {
    fn from(species: &'a Species) -> Offered<'a> {
        Offered {
            id: &species.id,
            name: species.name.as_deref(),
            compartment: Some(&species.compartment),
            value: None,
            units: species.units.as_deref(),
            assigned: false,
        }
    }
}

impl<'a> From<&'a Compartment> for Offered<'a> {
    fn from(compartment: &'a Compartment) -> Offered<'a> {
        Offered {
            id: &compartment.id,
            name: compartment.name.as_deref(),
            compartment: None,
            value: compartment.size,
            units: compartment.units.as_deref(),
            assigned: compartment.assigned,
        }
    }
}

impl<'a> From<&'a Parameter> for Offered<'a> {
    fn from(parameter: &'a Parameter) -> Offered<'a> {
        Offered {
            id: &parameter.id,
            name: parameter.name.as_deref(),
            compartment: None,
            value: parameter.value,
            units: parameter.units.as_deref(),
            assigned: parameter.assigned,
        }
    }
}

/// What `model` has to choose from where a study names a `named`: those a check takes there in
/// one engine at least. One that is refused for what else the study says is among them. (The finite
/// elements let `cells.parameters` give the start of a species and a stoichiometry too: these are
/// no parameters of the model, and are typed.)
pub fn offered(model: &CellModel, named: Named) -> Vec<Offered<'_>> {
    let free = model.compartments.iter().filter(|c| c.rule.is_none());
    match named {
        Named::Species => {
            // (one that a rate rule sets is exchanged as an amount alone)
            let exchanged = |s: &&Species| s.is_state() && (s.rule.is_none() || s.amount);
            let states = model.species.iter().filter(exchanged);
            states.map(Offered::from).collect()
        }
        Named::Volume => free.map(Offered::from).collect(),
        Named::Parameter => {
            let parameters = model.parameters.iter();
            let set = parameters.filter(|p| p.rule != Some(Rule::Assignment));
            // (a compartment is a parameter to the engine)
            let set = set.map(Offered::from);
            set.chain(free.map(Offered::from)).collect()
        }
        Named::Output => written(model).collect(),
        Named::Image => ruled(model, Rule::Assignment).map(Offered::from).collect(),
        Named::Start => ruled(model, Rule::Rate).map(Offered::from).collect(),
    }
}

/// The states of `model` and what its rules set.
fn written(model: &CellModel) -> impl Iterator<Item = Offered<'_>> {
    let species = model.species.iter();
    let species = species.filter(|s| s.is_state() || s.rule.is_some());
    let parameters = model.parameters.iter().filter(|p| p.rule.is_some());
    let compartments = model.compartments.iter().filter(|c| c.rule.is_some());
    let named = species.map(Offered::from);
    let named = named.chain(parameters.map(Offered::from));
    named.chain(compartments.map(Offered::from))
}

/// The dimensionless parameters of `model` that a rule of the kind `rule` sets.
fn ruled(model: &CellModel, rule: Rule) -> impl Iterator<Item = &Parameter> {
    let parameters = model.parameters.iter();
    parameters.filter(move |p| is_dimensionless(p) && p.rule == Some(rule))
}

/// The names of a study and those of its cell model.
pub(super) struct Names<'a> {
    study: &'a Value,
    /// Its section `cells`.
    cells: &'a Value,
    model: &'a CellModel,
    engine: Option<Engine>,
    /// The things of the model by their ids.
    entities: HashMap<&'a str, Entity<'a>>,
}

/// A named thing of the model.
struct Entity<'a> {
    of: Of<'a>,
    /// Whether the simulator integrates it over a run.
    state: bool,
    rule: Option<Rule>,
    constant: bool,
}

/// What a named thing of the model is.
#[derive(Clone, Copy)]
enum Of<'a> {
    Species(&'a Species),
    Compartment,
    Parameter(&'a Parameter),
    Stoichiometry,
}

impl<'a> Names<'a> {
    pub(super) fn new(study: &'a Value, model: &'a CellModel, engine: Option<Engine>) -> Names<'a> {
        let mut entities = HashMap::new();
        let mut add = |id: &'a str, of, rule, constant| {
            let state = match of {
                Of::Species(species) => species.is_state(),
                _ => rule == Some(Rule::Rate),
            };
            entities.entry(id).or_insert(Entity {
                of,
                state,
                rule,
                constant,
            });
        };
        for s in &model.species {
            add(&s.id, Of::Species(s), s.rule, s.constant);
        }
        for c in &model.compartments {
            add(&c.id, Of::Compartment, c.rule, c.constant);
        }
        for p in &model.parameters {
            add(&p.id, Of::Parameter(p), p.rule, p.constant);
        }
        for s in &model.stoichiometries {
            add(&s.id, Of::Stoichiometry, s.rule, false);
        }
        Names {
            study,
            cells: &study["cells"],
            model,
            engine,
            entities,
        }
    }

    pub(super) fn check(&self, say: Say) {
        self.species(say);
        self.volumes(say);
        self.parameters(say);
        self.outputs(say);
        self.images_and_starts(say);
        self.values(say);
        if self.engine == Some(Engine::Voxel) {
            self.whole_voxel(say);
            self.sizes(say);
            self.neighborhoods(say);
        }
    }

    fn compartment(&self, id: &str) -> Option<&Entity<'a>> {
        let entity = self.entities.get(id)?;
        matches!(entity.of, Of::Compartment).then_some(entity)
    }

    /// The species linked to fields (`check_links` and the driven species of the finite elements,
    /// `link_state` of the voxel engine).
    fn species(&self, say: Say) {
        let at = At::new(Part::Study, "/cells/species");
        let fields = items(&self.study["fields"]);
        let phases: HashMap<_, _> = fields
            .filter_map(|(_, field)| {
                let phase = Phase::deserialize(&field["phase"]).unwrap_or_default();
                Some((field["id"].as_str()?, phase))
            })
            .collect();
        // The voxel engine exchanges amounts, whatever changes them.
        let held = |species: &Species| {
            let by_rate = self.engine == Some(Engine::Fem) || !species.amount;
            match species.rule {
                Some(Rule::Assignment) => Some("an assignment rule of the model sets it"),
                Some(Rule::Rate) if by_rate => Some("a rate rule of the model sets it"),
                Some(Rule::Rate) => None,
                None if species.boundary => Some("it is a boundary species of the model"),
                None if species.constant => Some("it is constant in the model"),
                None => None,
            }
        };
        // (those that can be chosen there: not one the next message would refuse)
        let free = || self.model.species.iter().filter(|s| held(s).is_none());
        let has = match (free().count(), self.model.species.len()) {
            (0, 1..) => "It has none that can be exchanged with a field.".to_owned(),
            (some, all) if some < all => format!(
                "It has {}. Its others cannot be exchanged with a field.",
                listed(free().map(|s| &s.id))
            ),
            _ => format!("It has {}.", listed(free().map(|s| &s.id))),
        };
        let mut linked = HashMap::new();
        for (i, link) in items(&self.cells["species"]) {
            let Some(id) = link["species"].as_str() else {
                continue;
            };
            let at = at.child(i).child("species");
            let shown = cut(id);
            let mut wrong = |text| say(Level::Error, at.clone(), text);
            let Some(Of::Species(species)) = self.entities.get(id).map(|entity| entity.of) else {
                wrong(format!("The cell model has no species '{shown}'. {has}"));
                continue;
            };
            let first = *linked.entry(id).or_insert(i);
            if first != i && self.engine == Some(Engine::Fem) {
                // `contracts` says it of the voxel engine.
                wrong(format!(
                    "The species '{shown}' is linked to a field already (cells.species[{first}]): \
                     choose another, or remove one of the links."
                ));
                continue;
            }
            if let Some(why) = held(species) {
                wrong(format!(
                    "The species '{shown}' cannot be exchanged with a field: {why}. Choose one the \
                     reactions change."
                ));
                continue;
            }
            let phase = link["field"].as_str().and_then(|field| phases.get(field));
            let key = match (phase, self.engine) {
                (Some(Phase::Bile), Some(Engine::Voxel)) => "bile",
                _ => "blood",
            };
            let volume = self.cells["volumes"][key].as_str();
            if let Some(volume) = volume
                && self.compartment(volume).is_some()
                && species.compartment != volume
            {
                wrong(format!(
                    "The species '{shown}' is in the compartment '{}', and its field is in '{}' \
                     (cells.volumes.{key}): choose a species of that compartment.",
                    cut(&species.compartment),
                    cut(volume)
                ));
            }
        }
    }

    /// The compartments that follow the tissue (`check_volumes`, the point parameters of the voxel
    /// engine).
    fn volumes(&self, say: Say) {
        let at = At::new(Part::Study, "/cells/volumes");
        let all = listed(self.model.compartments.iter().map(|c| &c.id));
        let mut given: Vec<(&str, &str)> = Vec::new();
        for key in VOLUMES {
            let Some(id) = self.cells["volumes"][key].as_str() else {
                continue;
            };
            let shown = cut(id);
            let first = given.iter().find(|(_, other)| *other == id);
            let text = match self.compartment(id) {
                None => format!("The cell model has no compartment '{shown}'. It has {all}."),
                Some(compartment) if compartment.rule.is_some() => format!(
                    "A rule of the cell model sets the size of the compartment '{shown}', which \
                     is to follow the tissue: choose one no rule sets."
                ),
                Some(_) if self.engine != Some(Engine::Voxel) => continue,
                // The voxel engine sets the size of each on its own.
                Some(_) => match first {
                    Some((first, _)) => format!(
                        "The compartment '{shown}' is given for cells.volumes.{first} already: \
                         choose another."
                    ),
                    None if self.is_default_voxel(id) => format!(
                        "The voxel engine takes the compartment '{shown}' for the whole voxel: \
                         choose another, or give cells.volumes.voxel."
                    ),
                    None => {
                        given.push((key, id));
                        continue;
                    }
                },
            };
            say(Level::Error, at.child(key), text);
        }
    }

    /// The key in `cells.volumes` of the compartment `id`, if it follows the tissue.
    fn volume_key(&self, id: &str) -> Option<&'static str> {
        let volumes = &self.cells["volumes"];
        VOLUMES
            .into_iter()
            .find(|key| volumes[key].as_str() == Some(id))
    }

    /// Whether `id` is the compartment the voxel engine takes for the whole voxel because the study
    /// names none.
    fn is_default_voxel(&self, id: &str) -> bool {
        id == WHOLE_VOXEL && self.cells["volumes"]["voxel"].is_null()
    }

    /// The compartment the voxel engine takes for the whole voxel where the study names none: as
    /// one that is named, it is one no rule sets. (One that is named has its message there.)
    fn whole_voxel(&self, say: Say) {
        let ruled = |c: &Entity| c.rule.is_some();
        if self.is_default_voxel(WHOLE_VOXEL) && self.compartment(WHOLE_VOXEL).is_some_and(ruled) {
            let text = format!(
                "The voxel engine does not run this cell model: a rule sets the size of the \
                 compartment '{WHOLE_VOXEL}', which the engine takes for the whole voxel where \
                 the study names none. Give cells.volumes.voxel a compartment no rule sets."
            );
            say(Level::Error, At::new(Part::Study, "/cells/model"), text);
        }
    }

    /// The parameters the model leaves without a value. The simulator's reader refuses the model
    /// for one that neither an initial assignment nor an assignment rule sets, with either
    /// engine. Which value an algebraic rule sets takes its math, so a model with one is left to
    /// the run.
    fn values(&self, say: Say) {
        let unset = |p: &&Parameter| {
            p.unsaid && !p.assigned && p.rule != Some(Rule::Assignment) && !self.model.algebraic
        };
        if let Some(parameter) = self.model.parameters.iter().find(unset) {
            let text = format!(
                "The cell model gives its parameter '{}' no value, and neither an initial \
                 assignment nor an assignment rule of it sets one: the simulator does not load \
                 such a model. Give the parameter a value in the model.",
                cut(&parameter.id)
            );
            say(Level::Error, At::new(Part::Study, "/cells/model"), text);
        }
    }

    /// The compartments besides those of the tissue, which the voxel engine holds at the size the
    /// model gives them (`fixed_compartments`).
    fn sizes(&self, say: Say) {
        let ruled = |species: &&Species| {
            let compartment = &species.compartment;
            is_amount(species)
                && self.volume_key(compartment).is_none()
                && self
                    .compartment(compartment)
                    .is_some_and(|c| c.rule.is_some())
        };
        if let Some(species) = self.model.species.iter().find(ruled) {
            let text = format!(
                "The voxel engine does not run this cell model: a rule sets the size of the \
                 compartment '{}', which the species '{}' is in.",
                cut(&species.compartment),
                cut(&species.id)
            );
            say(Level::Error, At::new(Part::Study, "/cells/model"), text);
        }
    }

    /// The parameters the study sets (`check_parameters` and the driven species of the finite
    /// elements, `check_study_parameters`, `fixed_compartments` and the point parameters of the
    /// voxel engine).
    fn parameters(&self, say: Say) {
        let at = At::new(Part::Study, "/cells/parameters");
        let voxel = self.engine == Some(Engine::Voxel);
        let parameters = self.model.parameters.iter().map(|p| &p.id);
        let all = listed(parameters.chain(self.model.compartments.iter().map(|c| &c.id)));
        let links = items(&self.cells["species"]);
        let linked: HashSet<_> = links.filter_map(|(_, l)| l["species"].as_str()).collect();
        let amounts = self.model.species.iter().filter(is_amount);
        let holding: HashSet<_> = amounts.map(|s| s.compartment.as_str()).collect();
        for (i, parameter) in items(&self.cells["parameters"]) {
            let Some(id) = parameter["id"].as_str() else {
                continue;
            };
            let shown = cut(id);
            let text = match self.entities.get(id) {
                None => format!("The cell model has no parameter '{shown}'. It has {all}."),
                Some(entity) if entity.rule == Some(Rule::Assignment) => format!(
                    "An assignment rule of the cell model sets '{shown}', which would override \
                     the value given here: remove it, or set the parameters the rule reads."
                ),
                Some(_) if self.engine == Some(Engine::Fem) && linked.contains(id) => format!(
                    "The species '{shown}' is linked to a field, which gives its concentration: \
                     remove it here, or remove its link."
                ),
                Some(_) if !voxel => continue,
                Some(entity)
                    if entity.state || matches!(entity.of, Of::Species(_) | Of::Stoichiometry) =>
                {
                    format!(
                        "'{shown}' is no parameter of the cell model that the voxel engine can \
                         set: remove it."
                    )
                }
                Some(_) => match self.volume_key(id) {
                    Some(key) => format!(
                        "The compartment '{shown}' follows the tissue (cells.volumes.{key}), so \
                         the study cannot set its size as well: remove it here."
                    ),
                    None if self.compartment(id).is_none() => continue,
                    None if self.is_default_voxel(id) => format!(
                        "The voxel engine takes the compartment '{shown}' for the whole voxel, so \
                         the study cannot set its size: remove it here."
                    ),
                    None if holding.contains(id) => format!(
                        "The voxel engine holds the compartment '{shown}', which has species in \
                         it, at the size the cell model gives it: remove it here, or change the \
                         size in the model."
                    ),
                    None => continue,
                },
            };
            say(Level::Error, at.child(i).child("id"), text);
        }
    }

    /// The values written per cell (`check_outputs`). The voxel engine leaves them out and says so.
    fn outputs(&self, say: Say) {
        let at = At::new(Part::Study, "/cells/outputs");
        let voxel = self.engine == Some(Engine::Voxel);
        let all = listed(written(self.model));
        for (i, id) in items(&self.cells["outputs"]) {
            let Some(id) = id.as_str() else {
                continue;
            };
            let shown = cut(id);
            let wrong = match voxel {
                true => Level::Warning,
                false => Level::Error,
            };
            let (level, text) = match self.entities.get(id) {
                None => (
                    wrong,
                    format!(
                        "The cell model has nothing of the name '{shown}'. A state or the target \
                         of an assignment rule can be written: {all}."
                    ),
                ),
                Some(entity) if entity.state || entity.rule.is_some() => continue,
                Some(entity) if entity.constant => (
                    wrong,
                    format!(
                        "'{shown}' does not change over a run, so it is not written: remove it, \
                         or choose a state or the target of an assignment rule."
                    ),
                ),
                Some(_) if voxel => continue,
                Some(_) => (
                    Level::Warning,
                    format!(
                        "Neither a reaction, a rate rule nor an assignment rule of the cell model \
                         sets '{shown}'. The run refuses it as an output unless an algebraic rule \
                         does, which Studio does not read."
                    ),
                ),
            };
            say(level, at.child(i), text);
        }
    }

    /// The dimensionless parameter `id` of the model.
    fn dimensionless(&self, id: &str) -> Option<&'a Parameter> {
        match self.entities.get(id)?.of {
            Of::Parameter(parameter) if is_dimensionless(parameter) => Some(parameter),
            _ => None,
        }
    }

    /// The dimensionless parameters `takes` holds for, in a sentence.
    fn parameters_with(&self, takes: impl Fn(&Parameter) -> bool) -> String {
        let parameters = self.model.parameters.iter();
        let parameters = parameters.filter(|p| is_dimensionless(p) && takes(p));
        listed(parameters.map(|p| &p.id))
    }

    /// The parameters written as images and those started from a region (`CellOutput::new`,
    /// `CellModel::profiles`).
    fn images_and_starts(&self, say: Say) {
        let at = At::new(Part::Study, "/voxel");
        let voxel = &self.study["voxel"];
        let outputs = items(&voxel["cell_outputs"])
            .map(|(i, id)| (at.child("cell_outputs").child(i), id, Rule::Assignment));
        let starts = items(&voxel["initial_states"]).map(|(i, start)| {
            let at = at.child("initial_states").child(i).child("id");
            (at, &start["id"], Rule::Rate)
        });
        let [assigned, rated] = [Rule::Assignment, Rule::Rate]
            .map(|rule| listed(ruled(self.model, rule).map(|p| &p.id)));
        for (at, id, rule) in outputs.chain(starts) {
            let Some(id) = id.as_str() else {
                continue;
            };
            if self.dimensionless(id).is_some_and(|p| p.rule == Some(rule)) {
                continue;
            }
            let (rule, all) = match rule {
                Rule::Assignment => ("an assignment rule", &assigned),
                Rule::Rate => ("a rate rule", &rated),
            };
            let text = format!(
                "'{}' is no dimensionless parameter of the cell model with {rule}. It has {all}.",
                cut(id)
            );
            say(Level::Error, at, text);
        }
    }

    /// The signals between neighbours: the state that is read and the parameters it is written to
    /// (`load_with_outputs`). `contracts` tells an empty name.
    fn neighborhoods(&self, say: Say) {
        let at = At::new(Part::Study, "/voxel/neighborhoods");
        let is_state = |p: &Parameter| p.rule == Some(Rule::Rate);
        let is_free = |p: &Parameter| p.rule.is_none() && !p.assigned;
        let (states, free) = (
            self.parameters_with(is_state),
            self.parameters_with(is_free),
        );
        for (i, near) in items(&self.study["voxel"]["neighborhoods"]) {
            for key in ["occupancy", "target", "support_target"] {
                let Some(id) = near[key].as_str().filter(|id| !id.is_empty()) else {
                    continue;
                };
                let parameter = self.dimensionless(id);
                let shown = cut(id);
                let text = if key == "occupancy" {
                    if parameter.is_some_and(is_state) {
                        continue;
                    }
                    format!(
                        "'{shown}' is no dimensionless parameter of the cell model with a rate \
                         rule. It has {states}."
                    )
                } else {
                    if parameter.is_some_and(is_free) {
                        continue;
                    }
                    format!(
                        "'{shown}' is no dimensionless parameter of the cell model that no rule \
                         and no initial assignment sets. It has {free}."
                    )
                };
                say(Level::Error, at.child(i).child(key), text);
            }
        }
    }
}

fn is_dimensionless(parameter: &Parameter) -> bool {
    parameter.units.as_deref() == Some("dimensionless")
}

/// Whether a species is a state the simulator holds as an amount. One a rate rule sets is held as
/// the model counts it.
fn is_amount(species: &&Species) -> bool {
    species.is_state() && (species.amount || species.rule.is_none())
}

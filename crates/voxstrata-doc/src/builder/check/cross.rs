//! The third layer: the study held against its scene by `contracts`, and what Studio knows of the
//! files, the tags and the cell model.

use contracts::{Phase, Scene, Study, TimeSpec, VoxelTerminals};
use serde::Deserialize;
use serde_json::Value;
use voxstrata_data::sbml::{CellModel, Rule};

use super::{Checked, Engine, Layer, Level, Message, typed};
use crate::builder::facts::{Facts, FileFact};
use crate::builder::paths::{self, Role};
use crate::command::{At, Part};

/// The most names a message lists of those there are.
const MAX_LISTED: usize = 12;

/// The formats of a scene the voxel engine runs whatever the study says.
const VOXEL_FORMATS: [&str; 2] = ["voxels", "avascular"];

/// The formats of a scene the finite elements run unless the study has a section `voxel`.
const MESH_FORMATS: [&str; 4] = ["gmsh", "polygons", "lobules", "vessels"];

/// The six faces of a box, where its tissue is perfused.
const FACES: [&str; 6] = ["x_min", "x_max", "y_min", "y_max", "z_min", "z_max"];

/// The engine that runs the study, by the rule of [`contracts::runs_on_voxels`], which takes files
/// and not values.
pub(super) fn engine(study: &Value, scene: &Value) -> Option<Engine> {
    let format = scene["mesh"]["format"].as_str();
    let is = |formats: &[&str]| format.is_some_and(|format| formats.contains(&format));
    if !study["voxel"].is_null() || is(&VOXEL_FORMATS) {
        Some(Engine::Voxel)
    } else {
        is(&MESH_FORMATS).then_some(Engine::Fem)
    }
}

/// The checks of `contracts`, each of which stops at its first fault.
pub(super) fn contracts(study: &Value, scene: &Value, checked: &mut Checked) {
    let mut results = Vec::new();
    if let (Some(of_study), Some(of_scene)) = (&checked.study, &checked.scene) {
        results.push(contracts::check_maps(of_study, of_scene));
        results.push(contracts::check_cells(of_study, of_scene));
        let of_engine: Option<fn(&Study, &Scene) -> _> =
            checked.engine.map(|engine| match engine {
                Engine::Voxel => contracts::check_voxels as _,
                Engine::Fem => contracts::check_fem as _,
            });
        results.extend(of_engine.map(|check| check(of_study, of_scene)));
    }
    // A study that breaks another rule is not read as far as its times.
    let time = At::new(Part::Study, "/time");
    if checked.study.is_none()
        && !checked.messages.iter().any(|m| m.at.is_in(&time))
        && let Ok(time) = TimeSpec::deserialize(&study["time"])
    {
        results.push(time.validate());
    }
    for error in results.into_iter().filter_map(Result::err) {
        checked.add(typed::contract(&error, study, scene, Part::Study));
    }
}

/// What `contracts` does not know: the files, the tags of the scene and the cell model. It looks
/// at the values, so it finds these faults in a study that does not read yet.
pub(super) fn studio(study: &Value, scene: &Value, facts: &Facts, checked: &mut Checked) {
    let mut say = |level, at, text| {
        checked.add(Message {
            level,
            at,
            text,
            layer: Layer::Study,
        });
    };
    files(study, scene, facts, &mut say);
    boundary_tags(study, scene, facts, &mut say);
    if let Some(model) = facts.model.as_deref() {
        let names = Names {
            study,
            cells: &study["cells"],
            model,
            engine: engine(study, scene),
        };
        names.check(&mut say);
    }
}

/// Takes a message.
type Say<'a> = &'a mut dyn FnMut(Level, At, String);

fn files(study: &Value, scene: &Value, facts: &Facts, say: Say) {
    for file in paths::paths(study, scene) {
        let what = match file.role {
            Role::Scene => "the scene",
            Role::CellModel => "the cell model",
            Role::Mesh => "the mesh",
            Role::Polygons => "the outlines",
            Role::Vessels => "the vessels",
            Role::Map => "the map",
        };
        let path = &file.path;
        if path.is_empty() {
            let text = format!("No file is given for {what}: choose one.");
            say(Level::Error, file.at, text);
            continue;
        }
        match facts.files.get(&file.at) {
            Some(FileFact::Missing) => {
                let text = format!("{path} is not there: choose {what} again.");
                say(Level::Error, file.at, text);
            }
            Some(FileFact::Unreadable(why)) => {
                let text = format!("{path} cannot be read: {why}");
                say(Level::Error, file.at, text);
            }
            Some(FileFact::Reading) => {
                say(Level::Note, file.at, format!("{path} is being read."));
            }
            Some(FileFact::Found) | None => {}
        }
    }
}

/// The tags a boundary of a study may name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tags {
    /// Their names, in the order the scene gives them.
    pub names: Vec<String>,
    /// Whether these are all. Those of a mesh are known once it is built.
    pub known: bool,
}

/// The tags of the scene's boundary, for the boundaries of fields and of the perfusion.
pub fn tags(scene: &Value, study: &Value, facts: &Facts) -> Tags {
    scene_tags(scene, study, facts).unwrap_or_default()
}

/// The tags; none while the scene lacks what gives them, which its schema tells.
fn scene_tags(scene: &Value, study: &Value, facts: &Facts) -> Option<Tags> {
    let mesh = &scene["mesh"];
    let names = match mesh["format"].as_str()? {
        "lobules" => {
            let tags = [
                &mesh["centre"]["tag"],
                &mesh["corner"]["tag"],
                &mesh["outer_tag"],
            ];
            let tags = tags.map(|tag| tag.as_str().map(String::from));
            tags.into_iter().collect::<Option<Vec<_>>>()?
        }
        "avascular" if study["perfusion"].is_null() => vec!["bath".into()],
        "avascular" => FACES.map(String::from).into(),
        "voxels" => {
            let terminals = VoxelTerminals::deserialize(&mesh["terminals"]).ok()?;
            terminals.tags().map(String::from).into()
        }
        format if MESH_FORMATS.contains(&format) => {
            let Some(tags) = &facts.mesh_tags else {
                return Some(Tags::default());
            };
            // A boundary is one dimension below the tissue.
            let dimension = scene["dimension"].as_u64()?;
            let tags = tags
                .iter()
                .filter(|tag| u64::from(tag.dim) + 1 == dimension);
            tags.map(|tag| tag.name.clone()).collect()
        }
        _ => return None,
    };
    Some(Tags { names, known: true })
}

fn boundary_tags(study: &Value, scene: &Value, facts: &Facts, say: Say) {
    let Some(tags) = scene_tags(scene, study, facts) else {
        return;
    };
    let root = At::new(Part::Study, "");
    let fields = root.child("fields");
    let lists = items(&study["fields"])
        .map(|(i, field)| (fields.child(i), field))
        .chain([(root.child("perfusion"), &study["perfusion"])]);
    for (at, holder) in lists {
        let at = at.child("boundaries");
        for (i, boundary) in items(&holder["boundaries"]) {
            let Some(tag) = boundary["tag"].as_str() else {
                continue;
            };
            let at = at.child(i).child("tag");
            let there = || match tags.known {
                true => format!("The scene has {}.", listed(&tags.names)),
                false => "Build the mesh to see its tags.".into(),
            };
            if tag.is_empty() {
                let text = format!("The boundary names no tag. {}", there());
                say(Level::Error, at, text);
            } else if !tags.known {
                let text = format!(
                    "Whether the scene has the tag '{tag}' is known once its mesh is built."
                );
                say(Level::Warning, at, text);
            } else if !tags.names.iter().any(|name| name == tag) {
                let text = format!("The scene has no tag '{tag}'. {}", there());
                say(Level::Error, at, text);
            }
        }
    }
}

/// The names a study gives of its cell model.
///
/// What each engine takes is what the simulator refuses when it loads the model, not only what
/// the model lacks: a compartment is a parameter to it, and a species nothing changes cannot be
/// exchanged with a field. What the names of a model do not tell, as an algebraic rule, is left to
/// the run.
struct Names<'a> {
    study: &'a Value,
    /// Its section `cells`.
    cells: &'a Value,
    model: &'a CellModel,
    engine: Option<Engine>,
}

/// What a name is in the model.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Species,
    Compartment,
    Parameter,
    Stoichiometry,
}

/// A named thing of the model.
struct Entity {
    kind: Kind,
    /// Whether the simulator integrates it over a run.
    state: bool,
    rule: Option<Rule>,
    constant: bool,
}

impl Names<'_> {
    fn check(&self, say: Say) {
        self.species(say);
        self.volumes(say);
        self.parameters(say);
        self.outputs(say);
        self.voxel(say);
    }

    fn entity(&self, id: &str) -> Option<Entity> {
        let model = self.model;
        let of = |kind, rule, constant| Entity {
            kind,
            state: rule == Some(Rule::Rate),
            rule,
            constant,
        };
        if let Some(s) = model.species.iter().find(|s| s.id == id) {
            return Some(Entity {
                state: s.is_state(),
                ..of(Kind::Species, s.rule, s.constant)
            });
        }
        let compartment = model.compartments.iter().find(|c| c.id == id);
        let parameter = model.parameters.iter().find(|p| p.id == id);
        let stoichiometry = model.stoichiometries.iter().find(|s| s.id == id);
        compartment
            .map(|c| of(Kind::Compartment, c.rule, c.constant))
            .or_else(|| parameter.map(|p| of(Kind::Parameter, p.rule, p.constant)))
            .or_else(|| stoichiometry.map(|s| of(Kind::Stoichiometry, s.rule, false)))
    }

    /// The species linked to fields (`check_links` and the driven species of the finite elements,
    /// `link_state` of the voxel engine).
    fn species(&self, say: Say) {
        let at = At::new(Part::Study, "/cells/species");
        for (i, link) in items(&self.cells["species"]) {
            let Some(id) = link["species"].as_str() else {
                continue;
            };
            let at = at.child(i).child("species");
            let mut wrong = |text| say(Level::Error, at.clone(), text);
            let Some(species) = self.model.species.iter().find(|s| s.id == id) else {
                let ids = self.model.species.iter().map(|s| &s.id);
                wrong(format!(
                    "The cell model has no species '{id}'. It has {}.",
                    listed(ids)
                ));
                continue;
            };
            // The voxel engine exchanges amounts, whatever changes them.
            let by_rate = species.rule == Some(Rule::Rate)
                && (self.engine == Some(Engine::Fem) || !species.amount);
            let held = match species.rule {
                Some(Rule::Assignment) => Some("an assignment rule of the model sets it"),
                Some(Rule::Rate) if by_rate => Some("a rate rule of the model sets it"),
                Some(Rule::Rate) => None,
                None if species.boundary => Some("it is a boundary species of the model"),
                None if species.constant => Some("it is constant in the model"),
                None => None,
            };
            if let Some(why) = held {
                wrong(format!(
                    "The species '{id}' cannot be exchanged with a field: {why}. Choose one the \
                     reactions change."
                ));
                continue;
            }
            let phase = self.phase_of(link["field"].as_str());
            let key = match (phase, self.engine) {
                (Phase::Bile, Some(Engine::Voxel)) => "bile",
                _ => "blood",
            };
            let volume = self.cells["volumes"][key].as_str();
            let volume = volume.filter(|volume| self.is_compartment(volume));
            if let Some(volume) = volume
                && species.compartment != volume
            {
                wrong(format!(
                    "The species '{id}' is in the compartment '{}', and its field is in '{volume}' \
                     (cells.volumes.{key}): choose a species of that compartment.",
                    species.compartment
                ));
            }
        }
    }

    /// The phase of the field `id` of the study.
    fn phase_of(&self, id: Option<&str>) -> Phase {
        let mut fields = items(&self.study["fields"]).map(|(_, field)| field);
        let field = fields.find(|field| id.is_some() && field["id"].as_str() == id);
        let phase = field.and_then(|field| Phase::deserialize(&field["phase"]).ok());
        phase.unwrap_or_default()
    }

    fn is_compartment(&self, id: &str) -> bool {
        self.model.compartments.iter().any(|c| c.id == id)
    }

    /// The compartments that follow the tissue (`check_volumes`, the point parameters of the voxel
    /// engine).
    fn volumes(&self, say: Say) {
        let at = At::new(Part::Study, "/cells/volumes");
        for (key, id) in self.cells["volumes"].as_object().into_iter().flatten() {
            let Some(id) = id.as_str() else {
                continue;
            };
            let compartments = &self.model.compartments;
            match compartments.iter().find(|c| c.id == id) {
                None => {
                    let ids = compartments.iter().map(|c| &c.id);
                    let text = format!(
                        "The cell model has no compartment '{id}'. It has {}.",
                        listed(ids)
                    );
                    say(Level::Error, at.child(key), text);
                }
                Some(compartment) if compartment.rule.is_some() => {
                    let text = format!(
                        "A rule of the cell model sets the size of the compartment '{id}', which \
                         is to follow the tissue: choose one no rule sets."
                    );
                    say(Level::Error, at.child(key), text);
                }
                Some(_) => {}
            }
        }
        if self.engine == Some(Engine::Voxel) {
            self.sizes(say);
        }
    }

    /// The compartments besides those of the tissue, which the voxel engine holds at the size the
    /// model gives them (`fixed_compartments`).
    fn sizes(&self, say: Say) {
        for species in self.model.species.iter().filter(|s| s.is_state()) {
            let compartment = &species.compartment;
            if (species.rule.is_some() && !species.amount) || self.is_volume(compartment) {
                continue;
            }
            let compartments = &self.model.compartments;
            let found = compartments.iter().find(|c| c.id == *compartment);
            if found.is_some_and(|c| c.rule.is_some()) {
                let text = format!(
                    "The voxel engine does not run this cell model: a rule sets the size of the \
                     compartment '{compartment}', which the species '{}' is in.",
                    species.id
                );
                say(Level::Error, At::new(Part::Study, "/cells/model"), text);
                return;
            }
        }
    }

    /// Whether the compartment `id` follows the tissue.
    fn is_volume(&self, id: &str) -> bool {
        let volumes = self.cells["volumes"].as_object();
        volumes.is_some_and(|volumes| volumes.values().any(|volume| volume == id))
    }

    /// The parameters the study sets (`check_parameters`, `check_study_parameters`).
    fn parameters(&self, say: Say) {
        let at = At::new(Part::Study, "/cells/parameters");
        for (i, parameter) in items(&self.cells["parameters"]) {
            let Some(id) = parameter["id"].as_str() else {
                continue;
            };
            let at = at.child(i).child("id");
            let Some(entity) = self.entity(id) else {
                let parameters = self.model.parameters.iter().map(|p| &p.id);
                let ids = parameters.chain(self.model.compartments.iter().map(|c| &c.id));
                let text = format!(
                    "The cell model has no parameter '{id}'. It has {}.",
                    listed(ids)
                );
                say(Level::Error, at, text);
                continue;
            };
            let voxel = self.engine == Some(Engine::Voxel);
            let settable = matches!(entity.kind, Kind::Parameter | Kind::Compartment);
            let text = if entity.rule == Some(Rule::Assignment) {
                format!(
                    "An assignment rule of the cell model sets '{id}', which would override the \
                     value given here: remove it, or set the parameters the rule reads."
                )
            } else if voxel && (entity.state || !settable) {
                format!(
                    "'{id}' is no parameter of the cell model that the voxel engine can set: \
                     remove it."
                )
            } else if voxel && self.holds_species(id) {
                format!(
                    "The voxel engine holds the compartment '{id}' at the size the cell model \
                     gives it: remove it."
                )
            } else {
                continue;
            };
            say(Level::Error, at, text);
        }
    }

    /// Whether `id` is a compartment of a fixed size with a species in it. One whose size an
    /// initial assignment works out may be a share of the voxel, which has no fixed size.
    fn holds_species(&self, id: &str) -> bool {
        let fixed = |c: &voxstrata_data::sbml::Compartment| c.id == id && !c.assigned;
        self.model.compartments.iter().any(fixed)
            && !self.is_volume(id)
            && (self.model.species.iter())
                .any(|s| s.compartment == id && s.is_state() && (s.amount || s.rule.is_none()))
    }

    /// The values written per cell (`check_outputs`). The voxel engine leaves them out and says so.
    fn outputs(&self, say: Say) {
        let at = At::new(Part::Study, "/cells/outputs");
        for (i, id) in items(&self.cells["outputs"]) {
            let Some(id) = id.as_str() else {
                continue;
            };
            let text = match self.entity(id) {
                None => format!(
                    "The cell model has nothing of the name '{id}'. A state or the target of an \
                     assignment rule can be written: {}.",
                    listed(self.written())
                ),
                Some(entity) if entity.state || entity.rule.is_some() => continue,
                // An algebraic rule may set it, which the names do not tell.
                Some(entity) if !entity.constant => continue,
                Some(_) => format!(
                    "'{id}' does not change over a run, so it is not written: remove it, or choose \
                     a state or the target of an assignment rule."
                ),
            };
            let level = match self.engine {
                Some(Engine::Voxel) => Level::Warning,
                _ => Level::Error,
            };
            say(level, at.child(i), text);
        }
    }

    /// The states and the targets of assignment rules.
    fn written(&self) -> impl Iterator<Item = &String> {
        let model = self.model;
        let species = model.species.iter();
        let species = species.filter(|s| s.is_state() || s.rule.is_some());
        let parameters = model.parameters.iter().filter(|p| p.rule.is_some());
        species.map(|s| &s.id).chain(parameters.map(|p| &p.id))
    }

    /// The parameters written as images and those started from a region (`CellOutput::new`,
    /// `CellModel::profiles`).
    fn voxel(&self, say: Say) {
        let at = At::new(Part::Study, "/voxel");
        let voxel = &self.study["voxel"];
        let outputs = items(&voxel["cell_outputs"])
            .map(|(i, id)| (at.child("cell_outputs").child(i), id, Rule::Assignment));
        let starts = items(&voxel["initial_states"]).map(|(i, start)| {
            let at = at.child("initial_states").child(i).child("id");
            (at, &start["id"], Rule::Rate)
        });
        for (at, id, rule) in outputs.chain(starts) {
            let Some(id) = id.as_str() else {
                continue;
            };
            let takes = |p: &&voxstrata_data::sbml::Parameter| {
                p.rule == Some(rule) && p.units.as_deref() == Some("dimensionless")
            };
            let mut parameters = self.model.parameters.iter().filter(takes);
            if parameters.any(|p| p.id == id) {
                continue;
            }
            let rule = match rule {
                Rule::Assignment => "an assignment rule",
                Rule::Rate => "a rate rule",
            };
            let ids = self.model.parameters.iter().filter(takes).map(|p| &p.id);
            let text = format!(
                "'{id}' is no dimensionless parameter of the cell model with {rule}. It has {}.",
                listed(ids)
            );
            say(Level::Error, at, text);
        }
    }
}

/// The items of a list with their indices; none of what is no list.
fn items(value: &Value) -> impl Iterator<Item = (usize, &Value)> {
    value.as_array().into_iter().flatten().enumerate()
}

/// Names in a sentence: the first of them, where there are many.
fn listed<'a>(names: impl IntoIterator<Item = &'a String>) -> String {
    let names: Vec<_> = names.into_iter().map(String::as_str).collect();
    let more = names.len().saturating_sub(MAX_LISTED);
    let first = names[..names.len() - more].join(", ");
    match (names.is_empty(), more) {
        (true, _) => "none".into(),
        (_, 0) => first,
        (_, more) => format!("{first} and {more} more"),
    }
}

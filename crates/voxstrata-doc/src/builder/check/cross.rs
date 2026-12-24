//! The third layer: the study held against its scene by `contracts`, and what Studio knows of the
//! files and the tags. The names of the cell model are in [`super::names`].

use std::collections::HashSet;

use contracts::{Scene, Study, TimeSpec, VoxelTerminals};
use serde::Deserialize;
use serde_json::Value;

use super::names::Names;
use super::{Checked, Engine, Layer, Level, Message, Told, cut, cut_path, typed};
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
/// and not values; none while neither the study nor the scene says it.
pub fn engine(study: &Value, scene: &Value) -> Option<Engine> {
    let format = scene["mesh"]["format"].as_str();
    let is = |formats: &[&str]| format.is_some_and(|format| formats.contains(&format));
    if !study["voxel"].is_null() || is(&VOXEL_FORMATS) {
        Some(Engine::Voxel)
    } else {
        is(&MESH_FORMATS).then_some(Engine::Fem)
    }
}

/// The checks of `contracts`, each of which stops at its first fault.
pub(super) fn contracts(study: &Value, scene: &Value, checked: &Checked, told: &mut Told) {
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
        && !told.within(&time)
        && let Ok(time) = TimeSpec::deserialize(&study["time"])
    {
        results.push(time.validate());
    }
    for error in results.into_iter().filter_map(Result::err) {
        told.add(typed::contract(&error, study, scene, Part::Study));
    }
}

/// What `contracts` does not know: the files, the tags of the scene and the cell model. It looks
/// at the values, so it finds these faults in a study that does not read yet.
pub(super) fn studio(
    study: &Value,
    scene: &Value,
    facts: &Facts,
    engine: Option<Engine>,
    told: &mut Told,
) {
    let mut say = |level, at, text| {
        told.add(Message {
            level,
            at,
            text,
            layer: Layer::Study,
        });
    };
    files(study, scene, facts, &mut say);
    boundary_tags(study, scene, facts, &mut say);
    if let Some(model) = facts.model.as_deref() {
        Names::new(study, model, engine).check(&mut say);
    }
}

/// Takes a message.
pub(super) type Say<'a> = &'a mut dyn FnMut(Level, At, String);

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
        let path = cut_path(&file.path);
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
    let names: HashSet<&str> = tags.names.iter().map(String::as_str).collect();
    let all = match tags.known {
        true => format!("The scene has {}.", listed(&tags.names)),
        false => "Build the mesh to see its tags.".into(),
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
            let shown = cut(tag);
            if tag.is_empty() {
                let text = format!("The boundary names no tag. {all}");
                say(Level::Error, at, text);
            } else if !tags.known {
                let text = format!(
                    "Whether the scene has the tag '{shown}' is known once its mesh is built."
                );
                say(Level::Warning, at, text);
            } else if !names.contains(tag) {
                let text = format!("The scene has no tag '{shown}'. {all}");
                say(Level::Error, at, text);
            }
        }
    }
}

/// The items of a list with their indices; none of what is no list.
pub(super) fn items(value: &Value) -> impl Iterator<Item = (usize, &Value)> {
    value.as_array().into_iter().flatten().enumerate()
}

/// Names in a sentence: the first of them, where there are many.
pub(super) fn listed(names: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let mut names = names.into_iter();
    let first = names.by_ref().take(MAX_LISTED);
    let first: Vec<_> = first.map(|name| cut(name.as_ref())).collect();
    let first = first.join(", ");
    match (first.is_empty(), names.count()) {
        (true, _) => "none".into(),
        (_, 0) => first,
        (_, more) => format!("{first} and {more} more"),
    }
}

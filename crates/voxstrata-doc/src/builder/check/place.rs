//! The place a message of `contracts` is about.
//!
//! Those messages name the field at fault in words and give no pointer. Most begin with its path
//! (`cells.split_step must be > 0`) or with the field of the study they are about
//! (`field 'oxygen': decay must be >= 0`), which is followed into the values as far as it goes.
//! The others lead to their section.

use std::collections::HashSet;

use serde_json::Value;

use crate::command::{At, Part};

/// The sections of a study a message may begin with or name.
const STUDY: [&str; 8] = [
    "fields",
    "perfusion",
    "bile",
    "cells",
    "time",
    "solver",
    "result",
    "voxel",
];

/// Those of a scene. A study has a `mesh` as well, whose one number no rule is about.
const SCENE: [&str; 5] = ["mesh", "maps", "units", "dimension", "slide"];

/// The keys of a field of a study that a message names first.
const FIELD: [&str; 8] = [
    "id",
    "diffusion",
    "decay",
    "source",
    "porosity",
    "phase",
    "advection",
    "initial",
];

/// Words of a message about a field that does not begin with a key, and the key it is about.
const FIELD_WORDS: [(&str, &str); 5] = [
    ("the name of an array", "id"),
    ("dirichlet", "boundaries"),
    ("porosity", "porosity"),
    ("advection", "advection"),
    ("phase", "phase"),
];

/// Words of a message that begins with no path, and the section of the study it is about.
const SECTION_WORDS: [(&str, &str); 4] = [
    ("pressure or Darcy flow", "perfusion"),
    ("perfusion section", "perfusion"),
    ("avascular tissue takes", "voxel"),
    ("voxel options", "voxel"),
];

/// The place `message` is about, a refusal by `contracts` of the file `origin` or, for one of a
/// study against its scene, of the study. It is the root of the file where the message names
/// nothing of it.
pub fn place(message: &str, study: &Value, scene: &Value, origin: Part) -> At {
    let study = Spot::new(Part::Study, study);
    let scene = Spot::new(Part::Scene, scene);
    let found = version(message, origin)
        .or_else(|| field(message, &study))
        .or_else(|| map(message, &study, &scene))
        .or_else(|| boundary(message, &study))
        .or_else(|| path(message, &study, &scene, origin))
        .or_else(|| section(message, origin));
    found.unwrap_or_else(|| At::new(origin, ""))
}

/// A place and the value there, if there is one.
#[derive(Clone)]
struct Spot<'a> {
    at: At,
    value: Option<&'a Value>,
}

impl<'a> Spot<'a> {
    fn new(part: Part, value: &'a Value) -> Spot<'a> {
        Spot {
            at: At::new(part, ""),
            value: Some(value),
        }
    }

    /// The field `key` of the group of fields at this place, given or not. A place without one
    /// has no fields.
    fn key(&self, key: &str) -> Option<Spot<'a>> {
        let object = self.value?.as_object()?;
        Some(Spot {
            at: self.at.child(key),
            value: object.get(key),
        })
    }

    fn items(&self) -> &'a [Value] {
        self.value.and_then(Value::as_array).map_or(&[], |v| v)
    }

    fn item(&self, index: usize) -> Option<Spot<'a>> {
        Some(Spot {
            at: self.at.child(index),
            value: Some(self.items().get(index)?),
        })
    }

    /// The item of the list at this place whose `key` is the name in quotes that `text` begins
    /// with, and what follows the name: the last item where the message says it is there twice.
    ///
    /// The name may hold a quote itself, so it is not read out of the text: the longest one of the
    /// list that fits is taken.
    fn named<'t>(&self, key: &str, text: &'t str, last: bool) -> Option<(Spot<'a>, &'t str)> {
        let rest = |item: &Value| after_quoted(text, item[key].as_str()?);
        let fits = self.items().iter().enumerate();
        let fits = fits.filter_map(|(i, item)| Some((i, rest(item)?)));
        let (index, rest) = match last {
            true => fits.min_by_key(|(i, rest)| (rest.len(), std::cmp::Reverse(*i))),
            false => fits.min_by_key(|(_, rest)| rest.len()),
        }?;
        Some((self.item(index)?, rest))
    }

    fn has(&self, key: &str) -> bool {
        self.value.is_some_and(|value| value.get(key).is_some())
    }

    /// Follows the path `steps` as far as the values go.
    fn follow(self, steps: &[Step]) -> Spot<'a> {
        let mut spot = self;
        for step in steps {
            let next = match step {
                Step::Key(key) => spot.key(key),
                Step::Index(index) => spot.item(*index),
            };
            match next {
                Some(next) => spot = next,
                None => break,
            }
        }
        spot
    }
}

/// A step of a path as a message writes it.
#[derive(Debug, PartialEq)]
enum Step<'t> {
    Key(&'t str),
    Index(usize),
}

/// The path `text` begins with (`voxel.mri.agents[0].r1`), and what follows it.
fn steps(text: &str) -> (Vec<Step<'_>>, &str) {
    let word = |text: &str| {
        let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        end.unwrap_or(text.len())
    };
    let mut steps = Vec::new();
    let mut rest = text;
    loop {
        // A point that ends a sentence is none of the path.
        let key = match steps.is_empty() {
            true => rest,
            false => rest.strip_prefix('.').unwrap_or(""),
        };
        let index = rest.strip_prefix('[').and_then(|r| r.split_once(']'));
        if let Some((index, after)) = index
            && let Ok(index) = index.parse()
        {
            steps.push(Step::Index(index));
            rest = after;
        } else if word(key) > 0 {
            let (key, after) = key.split_at(word(key));
            steps.push(Step::Key(key));
            rest = after;
        } else {
            return (steps, rest);
        }
    }
}

/// What follows `name` in quotes, which `text` begins with.
fn after_quoted<'t>(text: &'t str, name: &str) -> Option<&'t str> {
    text.strip_prefix('\'')?
        .strip_prefix(name)?
        .strip_prefix('\'')
}

fn version(message: &str, origin: Part) -> Option<At> {
    let pointer = if message.starts_with("unsupported contract version")
        || message.starts_with("missing string field 'version'")
    {
        "/version"
    } else if message.starts_with("unsupported length unit") {
        return Some(At::new(Part::Scene, "/units/length"));
    } else {
        return None;
    };
    Some(At::new(origin, pointer))
}

/// `field '<id>': ...`, and the messages about an id.
fn field(message: &str, study: &Spot) -> Option<At> {
    let fields = study.key("fields")?;
    for (start, last) in [("field id ", false), ("duplicate field id ", true)] {
        if let Some(id) = message.strip_prefix(start) {
            return Some(fields.named("id", id, last)?.0.at.child("id"));
        }
    }
    let (field, rest) = fields.named("id", message.strip_prefix("field ")?, false)?;
    let of_boundary = boundary_of(rest, &field).or_else(|| condition_of(rest, &field, study));
    if let Some(at) = of_boundary {
        return Some(at);
    }
    if let Some(Step::Key(key)) = steps(rest.trim_start_matches([':', ' '])).0.first()
        && FIELD.contains(key)
    {
        return Some(field.at.child(key));
    }
    let word = FIELD_WORDS.iter().find(|(words, _)| rest.contains(words));
    Some(word.map_or(field.at.clone(), |(_, key)| field.at.child(key)))
}

/// `boundary '<tag>'` of any field.
fn boundary(message: &str, study: &Spot) -> Option<At> {
    if !message.starts_with("boundary ") {
        return None;
    }
    let fields = study.key("fields")?;
    (0..fields.items().len()).find_map(|i| boundary_of(message, &fields.item(i)?))
}

/// The boundary of `field` that `text` names by its tag.
fn boundary_of(text: &str, field: &Spot) -> Option<At> {
    let boundaries = field.key("boundaries")?;
    let last = text.contains("duplicate");
    let named = text.match_indices("boundary").find_map(|(at, word)| {
        let rest = &text[at + word.len()..];
        let rest = rest.strip_prefix(" tag").unwrap_or(rest);
        boundaries.named("tag", rest.trim_start_matches([':', ' ']), last)
    });
    if let Some((boundary, _)) = named {
        // Its tag is wrong, or what holds there.
        let of_tag = ["duplicate", "is no inflow tag", "where the blood enters"];
        return Some(match of_tag.iter().any(|words| text.contains(words)) {
            true => boundary.at.child("tag"),
            false => boundary.at,
        });
    }
    // The one tag there is, and not the one that is wrong.
    let (_, rest) = text.split_once("has one boundary, ")?;
    let other = |b: &Value| {
        b["tag"]
            .as_str()
            .is_some_and(|tag| after_quoted(rest, tag).is_none())
    };
    let wrong = boundaries.items().iter().position(other)?;
    Some(boundaries.at.child(wrong).child("tag"))
}

/// The boundary of `field` whose condition the voxel engine does not take, of a message that asks
/// for a concentration (`give one nonnegative dirichlet concentration on 'bath'`). None where the
/// field has no such boundary: the one asked for is missing.
fn condition_of(text: &str, field: &Spot, study: &Spot) -> Option<At> {
    let boundaries = field.key("boundaries")?;
    if let Some((_, tag)) = text.split_once("dirichlet on ") {
        return Some(boundaries.named("tag", tag, false)?.0.at);
    }
    if !text.contains("nonnegative dirichlet concentration") {
        return None;
    }
    // The faces with a pressure are the only ones, where there is a perfusion.
    let pressures = study.key("perfusion")?.key("boundaries");
    let faces: Option<HashSet<_>> = pressures.map(|faces| {
        faces
            .items()
            .iter()
            .map(|face| face["tag"].as_str())
            .collect()
    });
    let wrong = |boundary: &Value| {
        let value = boundary["dirichlet"].as_f64();
        value.is_none_or(|value| value < 0.0)
            || (faces.as_ref()).is_some_and(|faces| !faces.contains(&boundary["tag"].as_str()))
    };
    let index = boundaries.items().iter().position(wrong)?;
    Some(boundaries.at.child(index))
}

/// `map '<id>'` of the scene, and a map the scene does not have, at the first place that names it.
fn map(message: &str, study: &Spot, scene: &Spot) -> Option<At> {
    if let Some(id) = message.strip_prefix("unknown map ") {
        return naming_map(study.value?, &study.at, id);
    }
    let maps = scene.key("maps")?;
    for (start, last) in [("map id ", false), ("duplicate map id ", true)] {
        if let Some(id) = message.strip_prefix(start) {
            return Some(maps.named("id", id, last)?.0.at.child("id"));
        }
    }
    let (map, rest) = maps.named("id", message.strip_prefix("map ")?, false)?;
    Some(within(map, rest).at)
}

/// The first `map` in `value` that `text` names: `'<id>', the scene defines: ...`.
fn naming_map(value: &Value, at: &At, text: &str) -> Option<At> {
    let named = |value: &Value| {
        let rest = value.as_str().and_then(|id| after_quoted(text, id));
        rest.is_some_and(|rest| rest.starts_with(", the scene defines"))
    };
    match value {
        Value::Object(object) => object.iter().find_map(|(key, value)| {
            let at = at.child(key);
            match key == "map" && named(value) {
                true => Some(at),
                false => naming_map(value, &at, text),
            }
        }),
        Value::Array(items) => {
            let mut items = items.iter().enumerate();
            items.find_map(|(i, item)| naming_map(item, &at.child(i), text))
        }
        _ => None,
    }
}

/// A message that begins with a path of a section, or of the scene's mesh.
fn path(message: &str, study: &Spot, scene: &Spot, origin: Part) -> Option<At> {
    // "2 corner.radius_um (60) must be < ..."
    let message = message.strip_prefix("2 ").unwrap_or(message);
    let (steps, rest) = steps(message);
    let Some(Step::Key(first)) = steps.first() else {
        return None;
    };
    let root = if STUDY.contains(first) {
        study.clone()
    } else if SCENE.contains(first) {
        scene.clone()
    } else {
        let mesh = scene.key("mesh")?;
        if origin != Part::Scene || !mesh.has(first) {
            return None;
        }
        mesh
    };
    let spot = root.follow(&steps);
    Some(listed(&spot, rest).unwrap_or_else(|| within(spot, rest).at))
}

/// The item of the list `spot` that the text after its path names, or the tag of the item `spot`.
fn listed(spot: &Spot, rest: &str) -> Option<At> {
    let name = rest.trim_start_matches([':', ' ']);
    // voxel.inflow[0]: 'X' is no inflow tag
    let tag = spot.value.and_then(|value| value["tag"].as_str());
    if tag.is_some_and(|tag| after_quoted(name, tag).is_some()) {
        return Some(spot.at.child("tag"));
    }
    let last = rest.contains("duplicate");
    // cells.species 'X': unknown field 'y', ...
    if let Some((_, field)) = rest.split_once("': unknown field ") {
        let is = |item: &Value| {
            let of = |key: &str, text| after_quoted(text, item[key].as_str()?);
            of("species", name).is_some() && of("field", field).is_some()
        };
        let index = spot.items().iter().position(is)?;
        return Some(spot.at.child(index).child("field"));
    }
    // cells.parameters 'k': ...
    if let Some((item, after)) = spot.named("id", name, last) {
        return Some(within(item, after).at);
    }
    // perfusion.boundaries: ... of a tag
    let pressure = rest.split_once("pressure of ").map(|(_, tag)| tag);
    let tag = pressure
        .or_else(|| rest.split_once("tag ").map(|(_, tag)| tag))
        .filter(|text| text.starts_with('\''))
        .unwrap_or(name);
    let (boundary, _) = spot.named("tag", tag, last)?;
    Some(boundary.at.child(match pressure {
        Some(_) => "pressure",
        None => "tag",
    }))
}

/// The field of `spot` that the text after its path goes on with
/// (`voxel.inflow[0] (...): points must not be empty`), or `spot` itself.
fn within<'a>(spot: Spot<'a>, rest: &str) -> Spot<'a> {
    let Some((_, text)) = rest.split_once(": ") else {
        return spot;
    };
    let (steps, _) = steps(text);
    match steps.first() {
        Some(Step::Key(key)) if spot.has(key) => spot.follow(&steps),
        _ => spot,
    }
}

/// The section a message names somewhere.
fn section(message: &str, origin: Part) -> Option<At> {
    if origin == Part::Scene {
        // "the grid of 8 x 1 x 1 voxels (voxel_um 100) has more voxels than ..."
        let grid = message.starts_with("the grid of");
        return grid.then(|| At::new(Part::Scene, "/mesh/voxel_um"));
    }
    let named = SECTION_WORDS
        .iter()
        .find(|(words, _)| message.contains(words))
        .map(|(_, section)| *section);
    // The voxel engine is in many messages that are not about the section `voxel`.
    let word = || {
        let words = message.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        let mut words = words.filter(|word| *word != "voxel");
        words.find(|word| STUDY.contains(word))
    };
    let section = named.or_else(word)?;
    Some(At::new(Part::Study, format!("/{section}")))
}

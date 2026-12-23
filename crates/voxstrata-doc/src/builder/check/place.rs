//! The place a message of `contracts` is about.
//!
//! Those messages name the field at fault in words and give no pointer. Most begin with its path
//! (`cells.split_step must be > 0`) or with the field of the study they are about
//! (`field 'oxygen': decay must be >= 0`), which is followed into the values as far as it goes.
//! The others lead to their section.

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

    /// The item of the list at this place whose `key` is `name`: the last one where the message
    /// says it is there twice.
    fn named(&self, key: &str, name: &str, last: bool) -> Option<Spot<'a>> {
        let is = |item: &Value| item[key] == *name;
        let index = match last {
            true => self.items().iter().rposition(is),
            false => self.items().iter().position(is),
        };
        self.item(index?)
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

/// The name in quotes that `text` begins with, and what follows it.
fn quoted(text: &str) -> Option<(&str, &str)> {
    text.strip_prefix('\'')?.split_once('\'')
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
        if let Some((id, _)) = message.strip_prefix(start).and_then(quoted) {
            return Some(fields.named("id", id, last)?.at.child("id"));
        }
    }
    let (id, rest) = quoted(message.strip_prefix("field ")?)?;
    let field = fields.named("id", id, false)?;
    if let Some(at) = boundary_of(rest, &field) {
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
        let (tag, _) = quoted(rest.trim_start_matches([':', ' ']))?;
        boundaries.named("tag", tag, last)
    });
    if let Some(boundary) = named {
        // Its tag is wrong, or what holds there.
        let of_tag = ["duplicate", "is no inflow tag", "where the blood enters"];
        return Some(match of_tag.iter().any(|words| text.contains(words)) {
            true => boundary.at.child("tag"),
            false => boundary.at,
        });
    }
    // The one tag there is, and not the one that is wrong.
    let (_, rest) = text.split_once("has one boundary, ")?;
    let (only, _) = quoted(rest)?;
    let wrong = boundaries.items().iter().position(|b| b["tag"] != *only)?;
    Some(boundaries.at.child(wrong).child("tag"))
}

/// `map '<id>'` of the scene, and a map the scene does not have, at the first place that names it.
fn map(message: &str, study: &Spot, scene: &Spot) -> Option<At> {
    if let Some((id, _)) = message.strip_prefix("unknown map ").and_then(quoted) {
        return naming_map(study.value?, &study.at, id);
    }
    let maps = scene.key("maps")?;
    for (start, last) in [("map id ", false), ("duplicate map id ", true)] {
        if let Some((id, _)) = message.strip_prefix(start).and_then(quoted) {
            return Some(maps.named("id", id, last)?.at.child("id"));
        }
    }
    let (id, rest) = quoted(message.strip_prefix("map ")?)?;
    Some(within(maps.named("id", id, false)?, rest).at)
}

/// The first `map` in `value` that is `id`.
fn naming_map(value: &Value, at: &At, id: &str) -> Option<At> {
    match value {
        Value::Object(object) => object.iter().find_map(|(key, value)| {
            let at = at.child(key);
            match key == "map" && value == id {
                true => Some(at),
                false => naming_map(value, &at, id),
            }
        }),
        Value::Array(items) => {
            let mut items = items.iter().enumerate();
            items.find_map(|(i, item)| naming_map(item, &at.child(i), id))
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
    let named = quoted(rest.trim_start_matches([':', ' ']));
    // voxel.inflow[0]: 'X' is no inflow tag
    if let Some((tag, _)) = named
        && spot.value.is_some_and(|value| value["tag"] == *tag)
    {
        return Some(spot.at.child("tag"));
    }
    let last = rest.contains("duplicate");
    // cells.species 'X': ..., cells.parameters 'k': ...
    if let Some((name, after)) = quoted(rest.trim_start_matches(' ')) {
        if let Some((_, field)) = after.split_once("unknown field ") {
            let (field, _) = quoted(field)?;
            let is = |item: &Value| item["species"] == *name && item["field"] == *field;
            let index = spot.items().iter().position(is)?;
            return Some(spot.at.child(index).child("field"));
        }
        if let Some(item) = spot.named("id", name, last) {
            return Some(within(item, after).at);
        }
    }
    // perfusion.boundaries: ... of a tag
    let pressure = rest.split_once("pressure of ").map(|(_, tag)| tag);
    let tag = pressure
        .or_else(|| rest.split_once("tag ").map(|(_, tag)| tag))
        .filter(|text| text.starts_with('\''))
        .unwrap_or(rest.trim_start_matches([':', ' ']));
    let boundary = spot.named("tag", quoted(tag)?.0, last)?;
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

//! The second layer: a file read as its type by `contracts`, which stops at the first rule it
//! breaks.

use std::path::Path;

use contracts::{ContractError, Scene, Study};
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_path_to_error::Segment;

use super::place::place;
use super::{Layer, Level, Message};
use crate::command::{At, Part};

/// The file a value is said to come from. With no folder in it, relative paths stay as they are
/// written, and the current folder is not asked for.
const ORIGIN: &str = "study.json";

/// The study as its type.
pub(super) fn study(study: &Value, scene: &Value) -> Result<Study, Message> {
    Study::from_value(study.clone(), Path::new(ORIGIN)).map_err(|error| match error {
        ContractError::Parse { .. } => unread::<Study>(study, Part::Study, &error),
        error => contract(&error, study, scene, Part::Study),
    })
}

/// The scene as its type.
pub(super) fn scene(study: &Value, scene: &Value) -> Result<Scene, Message> {
    Scene::from_value(scene.clone(), Path::new(ORIGIN)).map_err(|error| match error {
        ContractError::Parse { .. } => unread::<Scene>(scene, Part::Scene, &error),
        error => contract(&error, study, scene, Part::Scene),
    })
}

/// A refusal of `contracts` in its own words, of the file `origin` or of a check of both.
pub(super) fn contract(
    error: &ContractError,
    study: &Value,
    scene: &Value,
    origin: Part,
) -> Message {
    let text = error.to_string();
    Message {
        level: Level::Error,
        at: place(&text, study, scene, origin),
        text,
        layer: Layer::Contract,
    }
}

/// A value the schema takes and the type does not, as a whole number that is too large for it or
/// is written with a decimal point. The error of the read names no place, so it is read once more
/// with its path kept.
fn unread<T: DeserializeOwned>(value: &Value, part: Part, error: &ContractError) -> Message {
    let mut at = At::new(part, "");
    let mut text = error.to_string();
    if let Err(error) = serde_path_to_error::deserialize::<_, T>(value) {
        for segment in error.path() {
            at = match segment {
                Segment::Map { key } => at.child(key),
                Segment::Seq { index } => at.child(index),
                // The variant of a mesh is no step of its value.
                _ => at,
            };
        }
        text = format!("It cannot be read: {}.", error.inner());
    }
    Message {
        level: Level::Error,
        at,
        text,
        layer: Layer::Contract,
    }
}

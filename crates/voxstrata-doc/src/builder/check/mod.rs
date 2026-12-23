//! Checking a study: what is wrong with it, each fault at its place and in plain words.
//!
//! Three layers look at the two values. The JSON schemas of the pinned contracts give every fault
//! of shape and range. The typed read of `contracts` gives the first rule a file breaks. The
//! public checks of `contracts` hold the study against its scene, and Studio adds what they do
//! not know: the files, the tags and the names of the cell model.
//!
//! A check is a function of the values and of the [`Facts`]. It reads no file, so it runs on any
//! thread and in the browser.

mod cross;
pub mod place;
mod schema;
mod typed;

use contracts::{Scene, Study};
use serde_json::Value;

use super::facts::Facts;
use crate::command::{At, Part};
pub use cross::{Tags, tags};

/// How grave a message is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// The study cannot run.
    Error,
    /// The study may not run, or not as it is written.
    Warning,
    /// Nothing is wrong; something is still going on.
    Note,
}

/// Which check a message is of, the earliest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Layer {
    /// The JSON schema of a contract.
    Schema,
    /// The rules of `contracts`, in its own words.
    Contract,
    /// What Studio knows of the files, the tags and the cell model.
    Study,
    /// What the place it is to run at refuses.
    Target,
}

/// Something to say of a study.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// How grave it is.
    pub level: Level,
    /// The place it is about. A value that is missing has none there yet: its place is where it
    /// is to be given.
    pub at: At,
    /// What is wrong and what to do.
    pub text: String,
    /// The check it is of.
    pub layer: Layer,
}

/// The program of the simulator that runs a study.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Engine {
    /// The voxel engine.
    Voxel,
    /// The finite elements.
    Fem,
}

/// What a check found.
#[derive(Clone, Debug, Default)]
pub struct Checked {
    /// The messages, the earlier layer's first.
    pub messages: Vec<Message>,
    /// The study as its type, where it reads as one. Its paths are as they are written.
    pub study: Option<Study>,
    /// The scene as its type, where it reads as one. Its paths are as they are written.
    pub scene: Option<Scene>,
    /// What runs the study; none while neither the study nor the scene says it.
    pub engine: Option<Engine>,
}

impl Checked {
    /// How many errors there are. A study with one is not run.
    pub fn errors(&self) -> usize {
        let errors = self.messages.iter().filter(|m| m.level == Level::Error);
        errors.count()
    }

    /// Adds a message of a layer after the schemas', unless one at least as grave is at its place
    /// already: that is the same fault, told by an earlier check.
    fn add(&mut self, message: Message) {
        let mut told = self.messages.iter();
        if !told.any(|m| m.at == message.at && m.level <= message.level) {
            self.messages.push(message);
        }
    }
}

/// Checks studies. Making one compiles the schemas of both contracts, so one is kept.
#[derive(Debug)]
pub struct Checker {
    study: schema::Schema,
    scene: schema::Schema,
}

impl Default for Checker {
    fn default() -> Checker {
        Checker::new()
    }
}

impl Checker {
    /// A checker of the pinned contracts.
    pub fn new() -> Checker {
        Checker {
            study: schema::Schema::new(contracts::schema_study(), contracts::STUDY_VERSION),
            scene: schema::Schema::new(contracts::schema_scene(), contracts::SCENE_VERSION),
        }
    }

    /// Checks a study and its scene, given what is known of the files they name.
    pub fn check(&self, study: &Value, scene: &Value, facts: &Facts) -> Checked {
        let of_study = self.study.messages(study, Part::Study);
        let of_scene = self.scene.messages(scene, Part::Scene);
        let (study_reads, scene_reads) = (of_study.is_empty(), of_scene.is_empty());
        let mut checked = Checked {
            messages: of_study.into_iter().chain(of_scene).collect(),
            engine: cross::engine(study, scene),
            ..Checked::default()
        };
        // A value its schema refuses is not read: the read would tell one of the same faults.
        if study_reads {
            match typed::study(study, scene) {
                Ok(typed) => checked.study = Some(typed),
                Err(message) => checked.add(message),
            }
        }
        if scene_reads {
            match typed::scene(study, scene) {
                Ok(typed) => checked.scene = Some(typed),
                Err(message) => checked.add(message),
            }
        }
        cross::contracts(study, scene, &mut checked);
        cross::studio(study, scene, facts, &mut checked);
        checked
    }
}

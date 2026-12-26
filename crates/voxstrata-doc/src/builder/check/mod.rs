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
mod names;
pub mod place;
mod schema;
mod typed;

use std::collections::HashMap;

use contracts::{Scene, Study};
use serde_json::Value;

use super::facts::Facts;
use crate::command::{At, Part};
pub use cross::{Tags, engine, tags};
pub use names::{Named, Offered, offered};

/// The most messages a check lists. Past it, one more says how many others there are.
pub const MAX_MESSAGES: usize = 200;

/// The most characters a message quotes of a value or a name.
const MAX_QUOTED: usize = 60;

/// How grave a message is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Engine {
    /// The voxel engine.
    Voxel,
    /// The finite elements.
    Fem,
}

/// What a check found.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Checked {
    /// The messages, the earlier layer's first. Of more than [`MAX_MESSAGES`] the gravest are
    /// kept, and the last one, at the root of the study, says how many others there are.
    pub messages: Vec<Message>,
    /// The study as its type, where it reads as one. Its paths are as they are written.
    pub study: Option<Study>,
    /// The scene as its type, where it reads as one. Its paths are as they are written.
    pub scene: Option<Scene>,
    /// What runs the study; none while neither the study nor the scene says it.
    pub engine: Option<Engine>,
    /// The errors that are not listed.
    unlisted_errors: usize,
    /// The errors and the warnings at each place, listed or not.
    #[cfg_attr(feature = "serde", serde(with = "crate::pairs"))]
    counts: HashMap<At, [usize; 2]>,
}

impl Checked {
    /// How many errors there are, with those that are not listed. A study with one is not run.
    pub fn errors(&self) -> usize {
        let errors = self.messages.iter().filter(|m| m.level == Level::Error);
        // The message that stands for the others is an error itself where one of them is.
        errors.count() + self.unlisted_errors.saturating_sub(1)
    }

    /// What there is to say of a study whose check did not end, because of `why`: one error, as
    /// nobody knows then whether the study can run.
    pub fn failed(why: &str) -> Checked {
        let text = format!(
            "The check failed: {why}. This is a fault of Studio. The next edit checks again."
        );
        Checked {
            messages: vec![Message {
                level: Level::Error,
                at: At::new(Part::Study, ""),
                text,
                layer: Layer::Study,
            }],
            ..Checked::default()
        }
    }

    /// How many errors and how many warnings there are at each place that has one, with those
    /// that are not listed.
    pub fn counts(&self) -> &HashMap<At, [usize; 2]> {
        &self.counts
    }
}

/// The messages of a check while it runs.
#[derive(Default)]
struct Told {
    /// The gravest level told at each place.
    places: HashMap<At, Level>,
    /// The errors and the warnings told at each place.
    at_places: HashMap<At, [usize; 2]>,
    /// The messages in their order, of each level no more than can be listed.
    messages: Vec<Message>,
    /// How many there are of each level.
    counts: [usize; 3],
}

impl Told {
    /// Adds a message.
    fn push(&mut self, message: Message) {
        let level = message.level;
        let place = self.places.entry(message.at.clone()).or_insert(level);
        *place = level.min(*place);
        self.counts[level as usize] += 1;
        if level != Level::Note {
            self.at_places.entry(message.at.clone()).or_default()[level as usize] += 1;
        }
        if self.counts[level as usize] <= MAX_MESSAGES {
            self.messages.push(message);
        }
    }

    /// Adds a message of a layer after the schemas', unless one at least as grave is at its place
    /// already: that is the same fault, told by an earlier check.
    fn add(&mut self, message: Message) {
        let told = self.places.get(&message.at);
        if told.is_none_or(|level| *level > message.level) {
            self.push(message);
        }
    }

    /// Whether something is told at `place` or inside it.
    fn within(&self, place: &At) -> bool {
        self.places.keys().any(|at| at.is_in(place))
    }

    /// The messages to list, the gravest where there are too many, and the number of errors that
    /// are not among them.
    fn listed(self) -> (Vec<Message>, usize) {
        let mut room = MAX_MESSAGES;
        let mut take = self.counts.map(|count| {
            let take = count.min(room);
            room -= take;
            take
        });
        let unlisted = [0, 1, 2].map(|level| self.counts[level] - take[level]);
        let mut messages = self.messages;
        messages.retain(|message| {
            let take = &mut take[message.level as usize];
            let listed = *take > 0;
            *take = take.saturating_sub(1);
            listed
        });
        let count: usize = unlisted.iter().sum();
        if count > 0 {
            let (level, errors) = match unlisted {
                [0, 0, _] => (Level::Note, String::new()),
                [0, ..] => (Level::Warning, String::new()),
                [1, ..] => (Level::Error, ", 1 of them an error".into()),
                [errors, ..] => (Level::Error, format!(", {errors} of them errors")),
            };
            let more = match count {
                1 => "1 more message is".into(),
                _ => format!("{count} more messages are"),
            };
            messages.push(Message {
                level,
                at: At::new(Part::Study, ""),
                text: format!("{more} not listed{errors}."),
                layer: Layer::Study,
            });
        }
        (messages, unlisted[0])
    }
}

/// A text as a message quotes it: its start, where it is long. (A name in a file may be of any
/// length.)
pub fn cut(text: &str) -> String {
    match text.char_indices().nth(MAX_QUOTED) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.into(),
    }
}

/// A path as a message quotes it: its end, where it is long, which names the file.
fn cut_path(path: &str) -> String {
    match path.char_indices().rev().nth(MAX_QUOTED) {
        Some((before, char)) => format!("...{}", &path[before + char.len_utf8()..]),
        None => path.into(),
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
        let mut told = Told::default();
        of_study
            .into_iter()
            .chain(of_scene)
            .for_each(|m| told.push(m));
        let mut checked = Checked {
            engine: cross::engine(study, scene),
            ..Checked::default()
        };
        // A value its schema refuses is not read: the read would tell one of the same faults.
        if study_reads {
            match typed::study(study, scene) {
                Ok(typed) => checked.study = Some(typed),
                Err(message) => told.add(message),
            }
        }
        if scene_reads {
            match typed::scene(study, scene) {
                Ok(typed) => checked.scene = Some(typed),
                Err(message) => told.add(message),
            }
        }
        cross::contracts(study, scene, &checked, &mut told);
        cross::studio(study, scene, facts, checked.engine, &mut told);
        checked.counts = std::mem::take(&mut told.at_places);
        (checked.messages, checked.unlisted_errors) = told.listed();
        checked
    }
}

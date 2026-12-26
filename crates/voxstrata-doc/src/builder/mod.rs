//! The builder document: a study and its scene as the two JSON values that were written.
//!
//! The values are the document, and the types of `contracts` are derived from them: reading
//! through those makes paths absolute and fills in defaults, so nothing is written from them. A
//! file that was not changed is saved as the bytes read, a changed one with its keys in their
//! order and its paths as they were written.

pub mod check;
pub mod facts;
mod paths;
pub mod shape;
pub mod units;
mod unknown;

use std::path::Path;

use serde_json::{Value, json};
use web_time::Instant;

use crate::command::{At, Command, EditError, History, Mark, Part, Patch, is_text, text};
pub use paths::{PathNotText, Role, SideFile};

/// The name of the scene beside the study in a blank study and in the copy of a run.
const SCENE_FILE: &str = "scene.json";

/// A file as it was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// Its name, for messages.
    pub name: String,
    /// What it holds.
    pub bytes: Vec<u8>,
}

/// Why a study cannot be opened.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The file is not JSON.
    #[error("{name} cannot be read as JSON: {message}")]
    Json {
        /// The file.
        name: String,
        /// What is wrong, with its line and column.
        message: String,
    },
    /// The file is of another version or of another kind.
    #[error("{name} {}, and Studio reads {expected}", version(.found))]
    Version {
        /// The file.
        name: String,
        /// The version it gives, if it gives one.
        found: Option<String>,
        /// The version read.
        expected: &'static str,
    },
    /// The study does not say which scene it is on.
    #[error("{name} names no scene")]
    NoScene {
        /// The study's file.
        name: String,
    },
    /// The scene the study names is not there (said by who reads the files).
    #[error("{name} names the scene {scene}, which is not there")]
    SceneMissing {
        /// The study's file.
        name: String,
        /// The scene, as the study writes it.
        scene: String,
    },
}

fn version(found: &Option<String>) -> String {
    match found {
        Some(version) => format!("is {version}"),
        None => "gives no version".into(),
    }
}

/// The path of the scene a study names, as it is written there: what to read beside the study
/// before [`StudyDoc::read`].
pub fn scene_path(study: &Source) -> Result<String, ReadError> {
    scene_of(&parse(study, contracts::STUDY_VERSION)?, &study.name)
}

fn scene_of(study: &Value, name: &str) -> Result<String, ReadError> {
    match study["scene"].as_str() {
        Some(scene) if !scene.is_empty() => Ok(scene.into()),
        _ => Err(ReadError::NoScene { name: name.into() }),
    }
}

/// The JSON of a file of the version `expected`.
fn parse(source: &Source, expected: &'static str) -> Result<Value, ReadError> {
    let value: Value = serde_json::from_slice(&source.bytes).map_err(|e| ReadError::Json {
        name: source.name.clone(),
        message: e.to_string(),
    })?;
    check_version(&value, expected).map_err(|found| ReadError::Version {
        name: source.name.clone(),
        found,
        expected,
    })?;
    Ok(value)
}

/// An error where a value is not of the version `expected`: the version it gives, if any.
fn check_version(value: &Value, expected: &str) -> Result<(), Option<String>> {
    match value.get("version").and_then(Value::as_str) {
        Some(version) if version == expected => Ok(()),
        found => Err(found.map(Into::into)),
    }
}

/// Refuses a file that Studio would not read again as one of a study to edit: of another version,
/// or with fields the pinned contracts do not know.
fn check(part: Part, value: &Value) -> Result<(), EditError> {
    let expected = match part {
        Part::Study => contracts::STUDY_VERSION,
        Part::Scene => contracts::SCENE_VERSION,
    };
    check_version(value, expected).map_err(|found| EditError::Version {
        part,
        found,
        expected,
    })?;
    let unknown = unknown::fields_of(part, value);
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(EditError::Unknown(unknown))
    }
}

/// A file as it was last read or saved.
#[derive(Clone, Debug)]
struct OnDisk {
    bytes: Vec<u8>,
    /// Its value as [`text`].
    text: String,
}

impl OnDisk {
    fn new(bytes: Vec<u8>, value: &Value) -> OnDisk {
        OnDisk {
            bytes,
            text: text(value),
        }
    }
}

/// One of the two files: what is on disk (none for one never saved) and whether the document
/// differs from it.
#[derive(Clone, Debug)]
struct File {
    disk: Option<OnDisk>,
    changed: bool,
}

impl File {
    fn read(bytes: Vec<u8>, value: &Value) -> File {
        File {
            disk: Some(OnDisk::new(bytes, value)),
            changed: false,
        }
    }

    fn compare(&mut self, value: &Value) {
        self.changed = match &self.disk {
            Some(disk) => !is_text(value, &disk.text),
            None => true,
        };
    }
}

/// A study and its scene, being built.
#[derive(Clone, Debug)]
pub struct StudyDoc {
    history: History,
    study: File,
    scene: File,
    unknown: Vec<At>,
    revision: u64,
}

impl StudyDoc {
    /// The document of a study's file and of the scene it names ([`scene_path`]).
    ///
    /// Values that are missing or wrong are part of the document. Fields the pinned contracts do
    /// not know make it read only ([`StudyDoc::unknown`]).
    pub fn read(study: Source, scene: Source) -> Result<StudyDoc, ReadError> {
        let study_value = parse(&study, contracts::STUDY_VERSION)?;
        scene_of(&study_value, &study.name)?;
        let scene_value = parse(&scene, contracts::SCENE_VERSION)?;
        Ok(StudyDoc {
            unknown: unknown::fields(&study_value, &scene_value),
            study: File::read(study.bytes, &study_value),
            scene: File::read(scene.bytes, &scene_value),
            history: History::new(study_value, scene_value),
            revision: 0,
        })
    }

    /// A new study, on no disk yet: a tracer that enters a box of tissue from the bath around
    /// it, for a minute.
    pub fn blank() -> StudyDoc {
        let study = json!({
            "version": contracts::STUDY_VERSION,
            "scene": SCENE_FILE,
            "fields": [{
                "id": "tracer",
                "diffusion": 1000.0,
                "initial": 0.0,
                "boundaries": [{"tag": "bath", "dirichlet": 1.0}],
            }],
            "time": {"end": 60.0, "dt": 1.0, "outputs": [0.0, 15.0, 30.0, 45.0, 60.0]},
        });
        let scene = json!({
            "version": contracts::SCENE_VERSION,
            "dimension": 3,
            "units": {"length": "um"},
            "mesh": {
                "format": "avascular",
                "bounds_um": [[0.0, 0.0, 0.0], [800.0, 100.0, 100.0]],
                "voxel_um": 100.0,
            },
        });
        let new = File {
            disk: None,
            changed: true,
        };
        StudyDoc {
            history: History::new(study, scene),
            study: new.clone(),
            scene: new,
            unknown: Vec::new(),
            revision: 0,
        }
    }

    /// The value of a file, as it is written.
    pub fn value(&self, part: Part) -> &Value {
        self.history.value(part)
    }

    /// The value at a place, if there is one.
    pub fn get(&self, at: &At) -> Option<&Value> {
        self.history.get(at)
    }

    /// A number that grows with every change, undo and redo: what was worked out for another
    /// revision is out of date.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Does a command at the time `now`. One that fails changes nothing, and a read-only
    /// document takes none. A command is refused that would leave a file of another version or
    /// with a field the pinned contracts do not know: such a file is never written.
    ///
    /// A command that leaves the values as they are is no step and no new revision; its patch
    /// has no edits and no places.
    pub fn apply(&mut self, command: Command, now: Instant) -> Result<Patch, EditError> {
        if self.read_only() {
            return Err(EditError::ReadOnly(self.unknown.clone()));
        }
        let patch = self.history.apply_checked(command, now, check)?;
        if !patch.inverse.is_empty() {
            self.edited(&patch);
        }
        Ok(patch)
    }

    /// Takes the last step back; none when there is none.
    pub fn undo(&mut self) -> Option<Patch> {
        let patch = self.history.undo()?;
        self.edited(&patch);
        Some(patch)
    }

    /// Does the step last undone again; none when there is none.
    pub fn redo(&mut self) -> Option<Patch> {
        let patch = self.history.redo()?;
        self.edited(&patch);
        Some(patch)
    }

    /// The moment now, for [`StudyDoc::join_since`]: what is done next is a step of its own.
    pub fn mark(&mut self) -> Mark {
        self.history.mark()
    }

    /// Whether a step made since `mark` can be undone.
    pub fn made_since(&self, mark: Mark) -> bool {
        self.history.made_since(mark)
    }

    /// Makes the steps since `mark` that can be undone one step, called as the first of them: no
    /// value changes, and it is no new revision.
    pub fn join_since(&mut self, mark: Mark) {
        self.history.join_since(mark);
    }

    /// The label of the step [`StudyDoc::undo`] takes back.
    pub fn can_undo(&self) -> Option<&str> {
        self.history.can_undo()
    }

    /// The label of the step [`StudyDoc::redo`] does again.
    pub fn can_redo(&self) -> Option<&str> {
        self.history.can_redo()
    }

    /// A new revision after `patch`. Only a file it touched is held against the one on disk.
    fn edited(&mut self, patch: &Patch) {
        self.revision += 1;
        let touched = |part| patch.touched.iter().any(|at| at.part == part);
        if touched(Part::Study) {
            self.study.compare(self.history.value(Part::Study));
        }
        if touched(Part::Scene) {
            self.scene.compare(self.history.value(Part::Scene));
        }
    }

    /// What to save as a file: the bytes read or last saved where it is not changed since,
    /// otherwise its value over several lines, with nothing added.
    ///
    /// A changed file keeps the order of its keys and every value that was not edited, not their
    /// text: a number may be spelled another way (`1e-09` as `1e-9`), and a list on one line is
    /// spread over several.
    pub fn bytes(&self, part: Part) -> Vec<u8> {
        match &self.file(part).disk {
            Some(disk) if !self.changed(part) => disk.bytes.clone(),
            _ => {
                let text = serde_json::to_string_pretty(self.value(part));
                let mut text = text.expect("a JSON value is written as JSON");
                text.push('\n');
                text.into_bytes()
            }
        }
    }

    /// The bytes of a file as it was read or last saved, also when it is changed since: what the
    /// file on disk still holds unless another program wrote it. None for one never saved.
    pub fn on_disk(&self, part: Part) -> Option<&[u8]> {
        let disk = self.file(part).disk.as_ref()?;
        Some(&disk.bytes)
    }

    /// Whether a file differs from the one read or last saved.
    pub fn changed(&self, part: Part) -> bool {
        self.file(part).changed
    }

    /// Says that `bytes`, which [`StudyDoc::bytes`] gave, are now on disk. The document may have
    /// been edited since they were given.
    pub fn saved(&mut self, part: Part, bytes: Vec<u8>) {
        // Bytes that are no JSON are not the document's: the file then counts as changed.
        let disk = serde_json::from_slice::<Value>(&bytes)
            .ok()
            .map(|value| OnDisk::new(bytes, &value));
        let file = match part {
            Part::Study => &mut self.study,
            Part::Scene => &mut self.scene,
        };
        file.disk = disk;
        file.compare(self.history.value(part));
    }

    /// The fields the pinned contracts do not know, as the files had them when they were read.
    pub fn unknown(&self) -> &[At] {
        &self.unknown
    }

    /// Whether the document takes no command, because it has [`StudyDoc::unknown`] fields.
    pub fn read_only(&self) -> bool {
        !self.unknown.is_empty()
    }

    /// The files the study and the scene name, with their paths as written. A path that is still
    /// empty names none.
    pub fn side_files(&self) -> Vec<SideFile> {
        paths::side_files(self.value(Part::Study), self.value(Part::Scene))
    }

    /// The study and the scene as a run gets them, copied beside each other into its folder: the
    /// study names the copied scene, `scene.json`, whatever it says itself, and every other file
    /// by its absolute path. `study_dir` and `scene_dir` are the folders the two files are in.
    pub fn absolute(
        &self,
        study_dir: &Path,
        scene_dir: &Path,
    ) -> Result<(Value, Value), PathNotText> {
        let mut study = self.value(Part::Study).clone();
        let mut scene = self.value(Part::Scene).clone();
        study["scene"] = SCENE_FILE.into();
        let files = self.side_files().into_iter();
        for file in files.filter(|file| file.role != Role::Scene) {
            let dir = match file.beside {
                Part::Study => study_dir,
                Part::Scene => scene_dir,
            };
            let path = paths::absolute(dir, &file.path)?;
            let value = match file.at.part {
                Part::Study => &mut study,
                Part::Scene => &mut scene,
            };
            if let Some(value) = value.pointer_mut(&file.at.pointer) {
                *value = path.into();
            }
        }
        Ok((study, scene))
    }

    fn file(&self, part: Part) -> &File {
        match part {
            Part::Study => &self.study,
            Part::Scene => &self.scene,
        }
    }
}

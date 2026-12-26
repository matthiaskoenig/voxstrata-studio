//! Commands: the changes of a study and its scene, each one step of undo.
//!
//! A [`Command`] is a list of [`Edit`]s at JSON pointers. Applying it gives a [`Patch`]: the
//! edits that take it back, and where the values changed. The [`History`] holds the two values
//! and the steps made on them, so a step is only ever undone on the values it was made on.

use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use serde_json::Value;
use web_time::Instant;

/// The most steps that can be undone; older ones are let go.
pub const HISTORY_LIMIT: usize = 500;

/// Commands of the same `merge` key are one step of undo when each comes within this time of the
/// one before it.
const MERGE_WITHIN: Duration = Duration::from_secs(1);

/// One of the two files of a study.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Part {
    /// The `study/1` file.
    Study,
    /// The `scene/1` file it names.
    Scene,
}

impl Part {
    /// Both files, the study first.
    pub const ALL: [Part; 2] = [Part::Study, Part::Scene];
}

impl fmt::Display for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Part::Study => "study",
            Part::Scene => "scene",
        })
    }
}

/// A place in one of the two files.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct At {
    /// The file.
    pub part: Part,
    /// The place in it, a JSON pointer (RFC 6901): `/fields/0/id`; empty for the whole value.
    pub pointer: String,
}

impl At {
    /// The place `pointer` of `part`.
    pub fn new(part: Part, pointer: impl Into<String>) -> At {
        At {
            part,
            pointer: pointer.into(),
        }
    }

    /// The place of the key or the index `token` (unescaped) in the value at this place.
    pub fn child(&self, token: impl fmt::Display) -> At {
        let token = token.to_string().replace('~', "~0").replace('/', "~1");
        At::new(self.part, format!("{}/{token}", self.pointer))
    }

    /// Whether this is the place `outer` or one inside it.
    pub fn is_in(&self, outer: &At) -> bool {
        let rest = self.pointer.strip_prefix(&outer.pointer);
        self.part == outer.part && rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    }

    /// The pointer of the value that holds this place, and the key or index (unescaped) in it;
    /// none for the whole value.
    fn split(&self) -> Option<(&str, String)> {
        let (parent, token) = self.pointer.rsplit_once('/')?;
        Some((parent, token.replace("~1", "/").replace("~0", "~")))
    }
}

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.pointer.is_empty() {
            write!(f, "the {}", self.part)
        } else {
            write!(f, "{} of the {}", self.pointer, self.part)
        }
    }
}

/// One change of a value.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Replaces the value at a place that exists. A key keeps its place among the keys.
    Set {
        /// The place.
        at: At,
        /// Its new value.
        value: Value,
    },
    /// Adds an item to a list, or a key to an object.
    Insert {
        /// The list, or the new key.
        at: At,
        /// The place of the item in the list, or of the key among the object's keys.
        index: usize,
        /// The value added.
        value: Value,
    },
    /// Removes an item of a list, or a key of an object.
    Remove {
        /// The item or the key.
        at: At,
    },
}

impl Edit {
    /// The place it names.
    pub fn at(&self) -> &At {
        match self {
            Edit::Set { at, .. } | Edit::Insert { at, .. } | Edit::Remove { at } => at,
        }
    }
}

/// A change a user makes: its edits, done in their order, all or none.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    /// What it does, as undo names it.
    pub label: String,
    /// The edits; each finds the values as the one before it left them.
    pub edits: Vec<Edit>,
    /// Commands with the same key within a second of each other are one step of undo: a value
    /// being typed or dragged.
    pub merge: Option<String>,
}

/// What a command, an undo or a redo changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    /// The label of the command.
    pub label: String,
    /// The edits that take the change back, in the order they are done.
    pub inverse: Vec<Edit>,
    /// Where the values changed, each place once. A list with an item more or less is named
    /// itself, as the items after it moved.
    pub touched: Vec<At>,
}

/// Why a command was not done. Nothing is changed then.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum EditError {
    /// The place of an edit does not exist, or for a new key the object it goes into.
    Missing(At),
    /// A new key is there already.
    Taken(At),
    /// An item or a key goes beyond the end of its list or object.
    Place {
        /// The list or the new key.
        at: At,
        /// The place asked for.
        index: usize,
        /// How many items or keys there are.
        len: usize,
    },
    /// The whole value of a file cannot be removed.
    Whole(Part),
    /// The command would leave fields the pinned contracts do not know.
    Unknown(Vec<At>),
    /// The command would leave a file of another version, or of none.
    Version {
        /// The file.
        part: Part,
        /// The version it would give, if it is text.
        found: Option<String>,
        /// The version written.
        expected: &'static str,
    },
    /// The study was read with fields this version of Studio does not know, so it is not edited.
    ReadOnly(Vec<At>),
}

impl EditError {
    /// The error in words, with places called as `names` says: at least one is given to it.
    pub fn words(&self, names: impl Fn(&[At]) -> String) -> String {
        let name = |at: &At| names(std::slice::from_ref(at));
        match self {
            EditError::Missing(at) => format!("there is no place {}", name(at)),
            EditError::Taken(at) => format!("{} is there already", name(at)),
            EditError::Place { at, index, len } => {
                format!("{} cannot be added at place {index} of {len}", name(at))
            }
            EditError::Whole(part) => format!("the whole {part} cannot be removed"),
            EditError::Unknown(places) => format!("Studio does not know {}", names(places)),
            EditError::Version {
                part,
                found,
                expected,
            } => {
                let version = version(found);
                format!("the {part} would {version}, and Studio writes {expected}")
            }
            EditError::ReadOnly(places) => format!(
                "the study is read only: Studio does not know {}",
                names(places)
            ),
        }
    }
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.words(list))
    }
}

fn list(places: &[At]) -> String {
    let places: Vec<String> = places.iter().map(At::to_string).collect();
    places.join(", ")
}

fn version(found: &Option<String>) -> String {
    match found {
        Some(version) => format!("be {version}"),
        None => "have no version".into(),
    }
}

/// A value on one line. Values are compared as text, because `==` does not see the order of the
/// keys.
pub(crate) fn text(value: &Value) -> String {
    value.to_string()
}

/// Whether [`text`] of `value` is `written`, without writing it out: it is compared as it comes
/// and given up at the first difference.
pub(crate) fn is_text(value: &Value, written: &str) -> bool {
    struct Rest<'a>(&'a [u8]);
    impl std::io::Write for Rest<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let rest = self.0.strip_prefix(bytes);
            self.0 = rest.ok_or_else(|| std::io::Error::other("it differs"))?;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut rest = Rest(written.as_bytes());
    serde_json::to_writer(&mut rest, value).is_ok() && rest.0.is_empty()
}

/// Whether two values are written alike ([`text`]): the same keys in the same order, and each
/// number of the same kind, so that `1` is not `1.0` and `0.0` is not `-0.0`.
fn identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => {
            let kind = |n: &serde_json::Number| (n.is_u64(), n.is_i64(), n.is_f64());
            kind(a) == kind(b)
                && a.as_u64() == b.as_u64()
                && a.as_i64() == b.as_i64()
                && a.as_f64().map(f64::to_bits) == b.as_f64().map(f64::to_bits)
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| identical(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && (a.iter().zip(b)).all(|((key, a), (other, b))| key == other && identical(a, b))
        }
        (Value::Number(_) | Value::Array(_) | Value::Object(_), _) => false,
        _ => a == b,
    }
}

/// A step that can be undone or done again: the edits that do so.
#[derive(Clone, Debug)]
struct Step {
    /// Its number among all steps made: undone and done again it keeps it.
    made: u64,
    label: String,
    edits: Vec<Edit>,
}

/// A moment in a history, before the steps made after it ([`History::mark`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark(u64);

/// The values of a study and its scene, with the steps made on them.
#[derive(Clone, Debug)]
pub struct History {
    values: Values,
    undo: VecDeque<Step>,
    redo: Vec<Step>,
    /// How many steps were made.
    made: u64,
    /// The `merge` key of the last step and when it was last added to, while it can be.
    merging: Option<(String, Instant)>,
}

impl History {
    /// The two values, with no step made yet.
    pub fn new(study: Value, scene: Value) -> History {
        History {
            values: Values { study, scene },
            undo: VecDeque::new(),
            redo: Vec::new(),
            made: 0,
            merging: None,
        }
    }

    /// The value of a file.
    pub fn value(&self, part: Part) -> &Value {
        match part {
            Part::Study => &self.values.study,
            Part::Scene => &self.values.scene,
        }
    }

    /// The value at a place, if there is one.
    pub fn get(&self, at: &At) -> Option<&Value> {
        self.value(at.part).pointer(&at.pointer)
    }

    /// Does a command at the time `now`; what was undone can no longer be done again. A command
    /// that fails changes nothing, also when a later edit of it fails.
    ///
    /// A command that leaves the values as they are is no step: what was undone can still be done
    /// again, and the patch has no edits and no places.
    pub fn apply(&mut self, command: Command, now: Instant) -> Result<Patch, EditError> {
        self.apply_checked(command, now, |_, _| Ok(()))
    }

    /// [`History::apply`], refused with the error of `check` for a file as the command would
    /// leave it. Only a file the command names is copied, compared and checked: the other costs
    /// an edit nothing, however large it is.
    pub(crate) fn apply_checked(
        &mut self,
        command: Command,
        now: Instant,
        check: impl Fn(Part, &Value) -> Result<(), EditError>,
    ) -> Result<Patch, EditError> {
        let named = |part| command.edits.iter().any(|edit| edit.at().part == part);
        let parts: Vec<Part> = (Part::ALL.into_iter())
            .filter(|part| named(*part))
            .collect();
        // The files as they are, to go back to: of one the command leaves alone, nothing.
        let before: Vec<(Part, Value)> = (parts.iter())
            .map(|part| (*part, self.value(*part).clone()))
            .collect();
        let edited = self.values.edit(command.edits).and_then(|done| {
            let same = |(part, old): &(Part, Value)| identical(old, self.value(*part));
            if before.iter().all(same) {
                return Ok(None);
            }
            for part in &parts {
                check(*part, self.value(*part))?;
            }
            Ok(Some(done))
        });
        let (inverse, touched) = match edited {
            Ok(Some(done)) => done,
            unchanged => {
                // (the same values, or a refusal: as they were, to the bit)
                for (part, old) in before {
                    *self.values.value_mut(part) = old;
                }
                return unchanged.map(|_| Patch {
                    label: command.label,
                    inverse: Vec::new(),
                    touched: Vec::new(),
                });
            }
        };

        let merges = matches!(
            (&self.merging, &command.merge),
            (Some((last, at)), Some(key))
                if last == key && now.saturating_duration_since(*at) <= MERGE_WITHIN
        );
        let mut edits = inverse.clone();
        match self.undo.back_mut() {
            Some(step) if merges => {
                edits.append(&mut step.edits);
                step.edits = without_overwritten(edits);
            }
            _ => {
                self.made += 1;
                self.undo.push_back(Step {
                    made: self.made,
                    label: command.label.clone(),
                    edits,
                });
            }
        }
        if self.undo.len() > HISTORY_LIMIT {
            self.undo.pop_front();
        }
        self.redo.clear();
        self.merging = command.merge.map(|key| (key, now));
        Ok(Patch {
            label: command.label,
            inverse,
            touched,
        })
    }

    /// Takes the last step back; none when there is none.
    pub fn undo(&mut self) -> Option<Patch> {
        let step = self.undo.pop_back()?;
        let (again, patch) = self.replay(step);
        self.redo.push(again);
        Some(patch)
    }

    /// Does the step last undone again; none when there is none.
    pub fn redo(&mut self) -> Option<Patch> {
        let step = self.redo.pop()?;
        let (back, patch) = self.replay(step);
        self.undo.push_back(back);
        Some(patch)
    }

    /// The moment now. What is done next is a step of its own, also where its command could be
    /// merged with the last.
    pub fn mark(&mut self) -> Mark {
        self.merging = None;
        Mark(self.made)
    }

    /// Whether a step made since `mark` can be undone.
    pub fn made_since(&self, mark: Mark) -> bool {
        self.undo.back().is_some_and(|step| step.made > mark.0)
    }

    /// Makes the steps since `mark` that can be undone one step, called as the first of them. No
    /// value changes, and what was undone can still be done again.
    pub fn join_since(&mut self, mark: Mark) {
        self.merging = None;
        // (the numbers grow along the steps)
        let first = self.undo.partition_point(|step| step.made <= mark.0);
        let mut since = self.undo.split_off(first).into_iter();
        let Some(mut joined) = since.next() else {
            return;
        };
        for later in since {
            let mut edits = later.edits;
            edits.append(&mut joined.edits);
            joined.edits = edits;
        }
        joined.edits = without_overwritten(joined.edits);
        self.undo.push_back(joined);
    }

    /// The label of the step [`History::undo`] takes back.
    pub fn can_undo(&self) -> Option<&str> {
        self.undo.back().map(|step| step.label.as_str())
    }

    /// The label of the step [`History::redo`] does again.
    pub fn can_redo(&self) -> Option<&str> {
        self.redo.last().map(|step| step.label.as_str())
    }

    /// Does the edits of a step: the step that reverses it, and what changed.
    fn replay(&mut self, step: Step) -> (Step, Patch) {
        let (inverse, touched) = self
            .values
            .edit(step.edits)
            .expect("a step is replayed on the values it was made on");
        self.merging = None;
        let reverse = Step {
            made: step.made,
            label: step.label.clone(),
            edits: inverse.clone(),
        };
        let patch = Patch {
            label: step.label,
            inverse,
            touched,
        };
        (reverse, patch)
    }
}

/// `edits` without each `Set` that a later one overwrites, by setting the same place or one it is
/// in: a value dragged for a minute is taken back by one edit. Only the edits of a run of `Set`s
/// are compared, as a pointer may name another item after an `Insert` or a `Remove`.
fn without_overwritten(edits: Vec<Edit>) -> Vec<Edit> {
    let mut kept: Vec<Edit> = Vec::new();
    for edit in edits.into_iter().rev() {
        let overwritten = match &edit {
            Edit::Set { at, .. } => kept
                .iter()
                .rev()
                .map_while(|later| match later {
                    Edit::Set { at, .. } => Some(at),
                    _ => None,
                })
                .any(|later| at.is_in(later)),
            _ => false,
        };
        if !overwritten {
            kept.push(edit);
        }
    }
    kept.reverse();
    kept
}

#[derive(Clone, Debug)]
struct Values {
    study: Value,
    scene: Value,
}

impl Values {
    fn value_mut(&mut self, part: Part) -> &mut Value {
        match part {
            Part::Study => &mut self.study,
            Part::Scene => &mut self.scene,
        }
    }

    /// Does the edits in their order: the edits that take them back, in the order to do them, and
    /// the places changed. After an error the edits before the failed one are done.
    fn edit(&mut self, edits: Vec<Edit>) -> Result<(Vec<Edit>, Vec<At>), EditError> {
        let mut inverse = Vec::with_capacity(edits.len());
        let mut touched = Vec::new();
        for edit in edits {
            let (back, at) = self.edit_one(edit)?;
            inverse.push(back);
            if !touched.contains(&at) {
                touched.push(at);
            }
        }
        inverse.reverse();
        Ok((inverse, touched))
    }

    fn edit_one(&mut self, edit: Edit) -> Result<(Edit, At), EditError> {
        match edit {
            Edit::Set { at, value } => {
                let Some(old) = self.pointer_mut(at.part, &at.pointer) else {
                    return Err(EditError::Missing(at));
                };
                let value = std::mem::replace(old, value);
                let back = Edit::Set {
                    at: at.clone(),
                    value,
                };
                Ok((back, at))
            }
            Edit::Insert { at, index, value } => self.insert(at, index, value),
            Edit::Remove { at } => self.remove(at),
        }
    }

    fn insert(&mut self, at: At, index: usize, value: Value) -> Result<(Edit, At), EditError> {
        match self.pointer_mut(at.part, &at.pointer) {
            Some(Value::Array(items)) => {
                let len = items.len();
                if index > len {
                    return Err(EditError::Place { at, index, len });
                }
                items.insert(index, value);
                let back = Edit::Remove {
                    at: at.child(index),
                };
                return Ok((back, at));
            }
            Some(_) => return Err(EditError::Taken(at)),
            None => {}
        }
        let place = at.split();
        let object = place.and_then(|(parent, key)| {
            let object = self.pointer_mut(at.part, parent)?.as_object_mut()?;
            Some((object, key))
        });
        let Some((object, key)) = object else {
            return Err(EditError::Missing(at));
        };
        let len = object.len();
        if index > len {
            return Err(EditError::Place { at, index, len });
        }
        object.shift_insert(index, key, value);
        Ok((Edit::Remove { at: at.clone() }, at))
    }

    fn remove(&mut self, at: At) -> Result<(Edit, At), EditError> {
        if at.pointer.is_empty() {
            return Err(EditError::Whole(at.part));
        }
        if self.pointer_mut(at.part, &at.pointer).is_none() {
            return Err(EditError::Missing(at));
        }
        let Some((parent, key)) = at.split() else {
            return Err(EditError::Missing(at));
        };
        let list = At::new(at.part, parent);
        match self.pointer_mut(at.part, parent) {
            Some(Value::Array(items)) => {
                let Some(index) = key.parse().ok().filter(|i| *i < items.len()) else {
                    return Err(EditError::Missing(at));
                };
                let back = Edit::Insert {
                    at: list.clone(),
                    index,
                    value: items.remove(index),
                };
                Ok((back, list))
            }
            Some(Value::Object(object)) => {
                let index = object.keys().position(|k| *k == key);
                let (Some(index), Some(value)) = (index, object.shift_remove(&key)) else {
                    return Err(EditError::Missing(at));
                };
                let back = Edit::Insert {
                    at: at.clone(),
                    index,
                    value,
                };
                Ok((back, at))
            }
            _ => Err(EditError::Missing(at)),
        }
    }

    fn pointer_mut(&mut self, part: Part, pointer: &str) -> Option<&mut Value> {
        match part {
            Part::Study => self.study.pointer_mut(pointer),
            Part::Scene => self.scene.pointer_mut(pointer),
        }
    }
}

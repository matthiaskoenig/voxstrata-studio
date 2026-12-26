//! The draft of a study: what of it is not saved yet, kept by the page over a reload.

use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use voxstrata_data::BoxFuture;
use voxstrata_doc::builder::{Source, StudyDoc, scene_path};
use voxstrata_doc::command::{At, Command, Edit, Part as Of};
use web_time::{Instant, SystemTime};

use super::demos::{Demo, Kept, OfDemo};
use super::files::file_name;
use super::memory::{Files, resolve};
use super::{Builder, Place};
use crate::Url;
use crate::reads::Reads;
use crate::zip::Part;

/// The most bytes of a draft.
pub const MAX_DRAFT: u64 = 64 << 20;

/// How long after the last edit a draft is kept, s: of a study with few bytes of files, and of one
/// with more, which take their time.
const KEPT_AFTER: f64 = 0.25;
const LARGE_KEPT_AFTER: f64 = 2.0;
const LARGE: u64 = 4 << 20;

/// The most bytes of a note, which is written while the page is left: a browser has room for about
/// 5 million characters.
pub const MAX_NOTE: u64 = 2 << 20;

/// What a draft begins with, and the version of what follows.
const MAGIC: &[u8] = b"voxstrata-studio draft\n";
const VERSION: u32 = 3;

/// A study that is not saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    /// Its number, the same while it is one study.
    pub id: u64,
    /// What it is called.
    pub name: String,
    /// When it was kept, ms since 1970-01-01 UTC.
    pub at_ms: f64,
    /// The address it was opened from, where it was.
    address: Option<String>,
    /// The path of the study among its files, and the folder on a server that they came from.
    path: String,
    root: Option<String>,
    /// The study and its scene as they were read or saved last; none of a new one.
    read: Option<[Part; 2]>,
    /// The same as they are now.
    now: [Part; 2],
    /// The files it names.
    files: BTreeMap<String, Part>,
    /// The demo it is, where it is one.
    demo: Option<Box<DemoKept>>,
    /// Whether it is only what was edited since the draft of the same number was kept, which has the
    /// rest.
    since: bool,
}

/// What a draft of a demo has beside its study.
#[derive(Clone, Debug, PartialEq)]
struct DemoKept {
    demo: Demo,
    inputs: Kept,
    /// The study and its scene without the inputs of a link.
    base: [Part; 2],
}

/// What a draft says of itself, before its bytes: these follow in this order.
#[derive(Serialize, Deserialize)]
struct Head {
    id: u64,
    name: String,
    at_ms: f64,
    address: Option<String>,
    path: String,
    root: Option<String>,
    read: Option<[u64; 2]>,
    now: [u64; 2],
    files: Vec<(String, u64)>,
    demo: Option<DemoHead>,
    since: bool,
}

/// The same of the demo it is.
#[derive(Serialize, Deserialize)]
struct DemoHead {
    id: String,
    inputs: Kept,
    base: [u64; 2],
}

/// Takes `n` bytes off the start of `bytes`.
fn take<'a>(bytes: &mut &'a [u8], n: u64) -> Option<&'a [u8]> {
    let (first, rest) = bytes.split_at_checked(usize::try_from(n).ok()?)?;
    *bytes = rest;
    Some(first)
}

impl Draft {
    /// The draft of the study `builder` has open, which is in no folder.
    fn of(builder: &Builder, id: u64) -> Option<Draft> {
        let Place::Memory {
            name,
            files,
            address,
        } = &builder.place
        else {
            return None;
        };
        let doc = &builder.doc;
        let read = |of| doc.on_disk(of).map(Part::from);
        // (a mesh the study came with may be another one by now)
        let held = files.all().iter();
        let held = held.filter(|(path, _)| !Builder::is_of_mesh(files.study(), path));
        let held = held.map(|(path, bytes)| (path.clone(), bytes.clone()));
        let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        Some(Draft {
            id,
            name: name.clone(),
            at_ms: since.map_or(0.0, |since| since.as_secs_f64() * 1e3),
            address: address.clone(),
            path: files.study().into(),
            root: files.root().map(Url::to_string),
            read: read(Of::Study).zip(read(Of::Scene)).map(Into::into),
            now: [Of::Study, Of::Scene].map(|of| doc.bytes(of).into()),
            files: held.chain(builder.mesh_files(files.study())).collect(),
            demo: builder.demo.as_ref().map(|of| {
                let (inputs, base) = of.kept();
                let base = [Of::Study, Of::Scene].map(|part| base.bytes(part).into());
                let demo = of.demo;
                Box::new(DemoKept { demo, inputs, base })
            }),
            since: false,
        })
    }

    /// What of it changes with an edit, to be joined with the draft of the same number that is kept
    /// ([`Draft::joined`]).
    fn since(self) -> Draft {
        Draft {
            read: None,
            files: BTreeMap::new(),
            demo: None,
            since: true,
            ..self
        }
    }

    /// Whether it is whole; else it says only what was edited since another was kept.
    pub fn is_whole(&self) -> bool {
        !self.since
    }

    /// The draft `kept` with what was edited since, which this one is.
    pub fn joined(self, kept: Draft) -> Draft {
        match self.since {
            true => Draft {
                at_ms: self.at_ms,
                path: self.path,
                now: self.now,
                ..kept
            },
            false => self,
        }
    }

    /// The draft without the mesh that was supplied; none where it has none.
    fn without_mesh(&self) -> Option<Draft> {
        let mut draft = self.clone();
        draft
            .files
            .retain(|path, _| !Builder::is_of_mesh(&self.path, path));
        (draft.files.len() < self.files.len()).then_some(draft)
    }

    /// How many bytes it holds.
    pub fn len(&self) -> u64 {
        self.holds().map(|bytes| bytes.len() as u64).sum()
    }

    /// The bytes it holds, in their order.
    fn holds(&self) -> impl Iterator<Item = &Part> {
        let two = self.read.iter().chain([&self.now]).flatten();
        let base = self.demo.iter().flat_map(|of| &of.base);
        two.chain(self.files.values()).chain(base)
    }

    /// Whether it holds nothing, which none does.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Its bytes to keep, in parts.
    pub fn parts(&self) -> Vec<Part> {
        let lengths = |two: &[Part; 2]| two.each_ref().map(|bytes| bytes.len() as u64);
        let files = self.files.iter();
        let head = Head {
            id: self.id,
            name: self.name.clone(),
            at_ms: self.at_ms,
            address: self.address.clone(),
            path: self.path.clone(),
            root: self.root.clone(),
            read: self.read.as_ref().map(lengths),
            now: lengths(&self.now),
            files: files
                .map(|(path, b)| (path.clone(), b.len() as u64))
                .collect(),
            demo: self.demo.as_ref().map(|of| DemoHead {
                id: of.demo.id().into(),
                inputs: of.inputs.clone(),
                base: lengths(&of.base),
            }),
            since: self.since,
        };
        let head = postcard::to_allocvec(&head).unwrap_or_default();
        let mut start = MAGIC.to_vec();
        start.extend(VERSION.to_le_bytes());
        start.extend((head.len() as u64).to_le_bytes());
        start.extend(head);
        let holds = self.holds().cloned();
        [Part::from(start)].into_iter().chain(holds).collect()
    }

    /// The draft that `bytes` are ([`Draft::parts`], joined); or why it is let go, in a sentence.
    pub fn read(bytes: &[u8]) -> Result<Draft, String> {
        let other = "The draft of a study was kept by another version of Studio, which this one \
                     does not read, so it is let go.";
        let broken = "The draft of a study is damaged, so it is let go.";
        let mut rest = bytes.strip_prefix(MAGIC).ok_or(other)?;
        let version = take(&mut rest, 4).ok_or(broken)?;
        if version != VERSION.to_le_bytes() {
            return Err(other.into());
        }
        Draft::parse(rest).ok_or_else(|| broken.into())
    }

    fn parse(mut rest: &[u8]) -> Option<Draft> {
        let length = u64::from_le_bytes(take(&mut rest, 8)?.try_into().ok()?);
        let head: Head = postcard::from_bytes(take(&mut rest, length)?).ok()?;
        let mut two = |of: [u64; 2]| -> Option<[Part; 2]> {
            Some([
                take(&mut rest, of[0])?.into(),
                take(&mut rest, of[1])?.into(),
            ])
        };
        let read = match head.read {
            Some(read) => Some(two(read)?),
            None => None,
        };
        let now = two(head.now)?;
        let mut files = BTreeMap::new();
        for (path, length) in head.files {
            // (what is held is what an archive may hold)
            if resolve("", &path, None).as_ref() != Ok(&path) {
                return None;
            }
            files.insert(path, take(&mut rest, length)?.into());
        }
        let demo = match head.demo {
            Some(DemoHead { id, inputs, base }) => Some(Box::new(DemoKept {
                demo: Demo::of(&id)?,
                inputs,
                base: [
                    take(&mut rest, base[0])?.into(),
                    take(&mut rest, base[1])?.into(),
                ],
            })),
            None => None,
        };
        let good = resolve("", &head.path, None).as_ref() == Ok(&head.path)
            && head.at_ms.is_finite()
            && rest.is_empty();
        good.then_some(Draft {
            id: head.id,
            name: head.name,
            at_ms: head.at_ms,
            address: head.address,
            path: head.path,
            root: head.root,
            read,
            now,
            files,
            demo,
            since: head.since,
        })
    }

    /// The study, as it was opened with what was edited since as one step that can be undone; where
    /// it is kept; and the demo it is, where it is one.
    pub(crate) fn open(self) -> Result<(StudyDoc, Place, Option<OfDemo>), String> {
        let sentence = |why: String| {
            let why = super::files::with_stop(&why);
            format!("The draft of {} cannot be opened: {why}", self.name)
        };
        let source = |[study, scene]: &[Part; 2]| -> Result<(StudyDoc, [Value; 2]), String> {
            let study = Source {
                name: file_name(self.path.as_ref()),
                bytes: study.to_vec(),
            };
            let path = scene_path(&study).map_err(|e| e.to_string())?;
            let scene = Source {
                name: file_name(path.as_ref()),
                bytes: scene.to_vec(),
            };
            let doc = StudyDoc::read(study, scene).map_err(|e| e.to_string())?;
            let values = [Of::Study, Of::Scene].map(|of| doc.value(of).clone());
            Ok((doc, values))
        };
        // (a scene that is not named yet is an edit like another: the values alone are read)
        let values = || -> Option<[Value; 2]> {
            let [study, scene] = self.now.each_ref();
            let value = |bytes: &Part| serde_json::from_slice(bytes).ok();
            Some([value(study)?, value(scene)?])
        };
        let mut doc = match &self.read {
            Some(read) => source(read).map_err(sentence)?.0,
            None => StudyDoc::blank(),
        };
        let [study, scene] = values().ok_or_else(|| sentence("it does not read as JSON".into()))?;
        // (a study that is read only takes no command, also none that changes nothing: its draft
        // holds what was supplied for it, and the study as it was read)
        let as_read = doc.read_only()
            && [(Of::Study, &study), (Of::Scene, &scene)]
                .iter()
                .all(|(of, value)| doc.value(*of) == *value);
        let edits = [(Of::Study, study), (Of::Scene, scene)];
        let edits = edits.map(|(of, value)| Edit::Set {
            at: At::new(of, ""),
            value,
        });
        let restore = Command {
            label: "Restore the draft".into(),
            edits: edits.into(),
            merge: None,
        };
        if !as_read {
            doc.apply(restore, Instant::now())
                .map_err(|why| sentence(why.to_string()))?;
        }
        let demo = match &self.demo {
            Some(of) => {
                let (base, _) = source(&of.base).map_err(sentence)?;
                Some(OfDemo::restored(of.demo, base, of.inputs.clone()))
            }
            None => None,
        };
        let root = self.root.as_deref().and_then(|root| Url::parse(root).ok());
        let place = Place::Memory {
            name: self.name,
            files: Files::of(&self.path, root, self.files),
            address: self.address,
        };
        Ok((doc, place, demo))
    }
}

/// A draft that is there and is not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unfit {
    /// Its number, by which it is let go; none: it is gone already.
    pub id: Option<u64>,
    /// Why it is not read, in a sentence.
    pub why: String,
}

/// Where a page keeps drafts, one for each number. What goes wrong is said in a sentence.
pub trait Drafts {
    /// Keeps `draft`, in place of an older one of its number.
    fn put(&self, draft: Draft) -> BoxFuture<'static, Result<(), String>>;
    /// The newest draft that is there, but those of the numbers `skip`.
    fn newest(&self, skip: Vec<u64>) -> BoxFuture<'static, Result<Option<Draft>, Unfit>>;
    /// Lets the draft `id` go, and its note.
    fn clear(&self, id: u64) -> BoxFuture<'static, Result<(), String>>;
    /// Writes `draft` down at once, in place of what was noted before, for as long as the tab lasts:
    /// nothing is waited for. [`Drafts::newest`] knows of it. Whether it is written.
    fn note(&self, draft: &Draft) -> bool;
}

/// What of a document is kept: the document, its revision, and the number of the mesh supplied.
type State = (u64, u64, u64);

fn state_of(builder: &Builder) -> State {
    let (document, revision) = (builder.document(), builder.doc.revision());
    (document, revision, builder.mesh_number())
}

/// What there is to do with what is kept.
enum Job {
    /// Keeps the draft of this.
    Put(Box<Draft>, State),
    Clear(u64),
}

/// What was done: the draft put, by what it is of and its number; and how it went.
type Done = (Option<(State, u64)>, Result<(), String>);

/// Keeps the draft of the study a window has open.
pub(crate) struct Keeper {
    drafts: Rc<dyn Drafts>,
    found: Reads<Result<Option<Draft>, Unfit>>,
    /// A draft that was there as the page was opened, until the user says what becomes of it. The
    /// study that is open is kept beside it.
    pub(crate) offered: Option<Draft>,
    /// The numbers of the drafts that are not offered (again).
    answered: Vec<u64>,
    /// One at a time, in their order.
    doing: Reads<Done>,
    next: VecDeque<Job>,
    /// The study that has something to keep.
    of: Option<State>,
    /// When it is kept (the window's clock, s).
    due: Option<f64>,
    /// The number of the draft of that document.
    id: Option<(u64, u64)>,
    /// What is kept, and the number of its draft.
    kept: Option<(State, u64)>,
    /// Whether it was said that a study is too large to be kept, that its mesh is, and that one is
    /// not kept.
    said_large: bool,
    said_mesh: bool,
    said_failed: bool,
}

impl Keeper {
    pub(crate) fn new(drafts: Rc<dyn Drafts>, ctx: egui::Context) -> Keeper {
        let mut keeper = Keeper {
            drafts,
            found: Reads::default(),
            offered: None,
            answered: Vec::new(),
            doing: Reads::default(),
            next: VecDeque::new(),
            of: None,
            due: None,
            id: None,
            kept: None,
            said_large: false,
            said_mesh: false,
            said_failed: false,
        };
        keeper.look(&ctx);
        keeper
    }

    /// Looks for a draft to offer.
    fn look(&mut self, ctx: &egui::Context) {
        let mut skip = self.answered.clone();
        skip.extend(self.id.map(|(_, id)| id));
        let there = self.drafts.newest(skip);
        self.found.spawn_waking(ctx, there);
    }

    pub(crate) fn settled(&self) -> bool {
        self.found.in_flight() == 0 && self.doing.in_flight() == 0 && self.next.is_empty()
    }

    /// The study `document` is that of the draft `id`, which was offered.
    pub(crate) fn restored(&mut self, ctx: &egui::Context, document: u64, id: u64) {
        // (the study that was open was given up)
        if let Some((_, given_up)) = self.id.take() {
            self.clear(given_up);
        }
        self.id = Some((document, id));
        self.answered.push(id);
        self.offered = None;
        self.look(ctx);
    }

    /// Lets go what is offered.
    pub(crate) fn discard(&mut self, ctx: &egui::Context) {
        if let Some(draft) = self.offered.take() {
            self.clear(draft.id);
            self.look(ctx);
            self.start(ctx);
        }
    }

    /// Has the draft `id` let go, which is not offered again.
    fn clear(&mut self, id: u64) {
        self.answered.push(id);
        self.next
            .retain(|job| !matches!(job, Job::Put(draft, _) if draft.id == id));
        self.next.push_back(Job::Clear(id));
        self.kept.take_if(|(_, kept)| *kept == id);
    }

    /// Looks at the study open at the time `now`, and keeps what is due, with `at_once` whatever is
    /// not kept yet; what there is to say.
    pub(crate) fn follow(
        &mut self,
        ctx: &egui::Context,
        builder: Option<&Builder>,
        now: f64,
        at_once: bool,
    ) -> Vec<String> {
        let mut said = Vec::new();
        for found in self.found.take() {
            match found {
                Ok(draft) => self.offered = draft,
                Err(Unfit { id, why }) => {
                    said.push(why);
                    if let Some(id) = id {
                        self.clear(id);
                    }
                    self.look(ctx);
                }
            }
        }
        for (put, done) in self.doing.take() {
            match done {
                Ok(()) => self.kept = put.or(self.kept),
                Err(why) if !std::mem::replace(&mut self.said_failed, true) => {
                    said.push(format!(
                        "The browser does not keep the draft of the study, so closing the page \
                         loses what is not saved: {why}"
                    ));
                }
                Err(_) => {}
            }
        }
        let open = builder.filter(|b| b.loses_work());
        let of = open.map(state_of);
        if of != self.of {
            self.of = of;
            self.due = open.map(|builder| match files_of(builder) {
                0..=LARGE => now + KEPT_AFTER,
                _ => now + LARGE_KEPT_AFTER,
            });
            // (it is saved or as it was opened, or another took its place)
            let document = of.map(|(document, ..)| document);
            if let Some((_, id)) = self.id.take_if(|(of, _)| Some(*of) != document) {
                self.clear(id);
            }
        }
        if let (Some(due), Some(builder)) = (self.due, open) {
            if at_once || now >= due {
                self.due = None;
                said.extend(self.keep(builder));
            } else {
                let wait = std::time::Duration::from_secs_f64(due - now);
                ctx.request_repaint_after(wait);
            }
        }
        self.start(ctx);
        said
    }

    /// The page is left, and nothing can be waited for: writes down what of `builder` is not kept
    /// yet. False: it could not, and leaving now loses it.
    pub(crate) fn leave(&mut self, builder: Option<&Builder>) -> bool {
        let Some(builder) = builder.filter(|b| b.loses_work()) else {
            return true;
        };
        let now = state_of(builder);
        let id = self.number(now.0);
        if self.kept == Some((now, id)) {
            return true;
        }
        let Some(draft) = Draft::of(builder, id) else {
            return true;
        };
        let has_rest = self
            .kept
            .is_some_and(|(of, kept)| (of.0, of.2, kept) == (now.0, now.2, id));
        let note = match draft.len() {
            0..=MAX_NOTE => draft,
            _ if has_rest => draft.since(),
            _ => return false,
        };
        note.len() <= MAX_NOTE && self.drafts.note(&note)
    }

    /// The number of the draft of `document`.
    fn number(&mut self, document: u64) -> u64 {
        match self.id {
            Some((of, id)) if of == document => id,
            _ => {
                let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
                let id = since.map_or(0, |since| since.as_micros() as u64);
                self.id = Some((document, id));
                id
            }
        }
    }

    /// Has the study of `builder` kept; or what there is to say, once.
    fn keep(&mut self, builder: &Builder) -> Option<String> {
        let id = self.number(builder.document());
        let mut draft = Draft::of(builder, id)?;
        let mut said = None;
        if draft.len() > MAX_DRAFT
            && let Some(less) = draft.without_mesh().filter(|less| less.len() <= MAX_DRAFT)
        {
            draft = less;
            let is_said = std::mem::replace(&mut self.said_mesh, true);
            said = (!is_said).then(|| {
                format!(
                    "The browser keeps the draft of {} without its mesh.json, with which it is \
                     larger than {} MiB: after a reload, supply it again.",
                    draft.name,
                    MAX_DRAFT >> 20
                )
            });
        }
        if draft.len() > MAX_DRAFT {
            // (an older draft of it would be offered as if it were the newest)
            self.id = None;
            self.clear(id);
            let is_said = std::mem::replace(&mut self.said_large, true);
            return (!is_said).then(|| {
                format!(
                    "{} is larger than {} MiB with its files, so the browser keeps no draft of \
                     it: a reload loses what is not saved.",
                    draft.name,
                    MAX_DRAFT >> 20
                )
            });
        }
        // (of those that wait only the newest is kept)
        self.next.retain(|job| !matches!(job, Job::Put(..)));
        self.next
            .push_back(Job::Put(Box::new(draft), state_of(builder)));
        said
    }

    fn start(&mut self, ctx: &egui::Context) {
        if self.doing.in_flight() > 0 {
            return;
        }
        let (put, doing) = match self.next.pop_front() {
            None => return,
            Some(Job::Put(draft, of)) => {
                let put = (of, draft.id);
                (Some(put), self.drafts.put(*draft))
            }
            Some(Job::Clear(id)) => (None, self.drafts.clear(id)),
        };
        self.doing.spawn_waking(ctx, async move {
            let done = doing.await;
            (put, done)
        });
    }
}

/// How many bytes the files of the study of `builder` are.
fn files_of(builder: &Builder) -> u64 {
    match &builder.place {
        Place::Memory { files, .. } => {
            let mesh = builder.mesh_files(files.study());
            let mesh = mesh.iter().map(|(_, bytes)| bytes.len() as u64);
            let held = files.all().values().map(|b| b.len() as u64);
            held.chain(mesh).sum()
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The draft of the study `study` with `now` in place of it, as a page kept it.
    fn kept(study: &Value, now: &Value) -> Draft {
        let scene = json!({"version": "scene/1", "dimension": 3, "units": {"length": "um"},
            "mesh": {"format": "avascular", "voxel_um": 100,
                "bounds_um": [[0, 0, 0], [800, 100, 100]]}});
        let part = |value: &Value| -> Part { value.to_string().into_bytes().into() };
        Draft {
            id: 1,
            name: "channel".into(),
            at_ms: 0.0,
            address: None,
            path: "study.json".into(),
            root: None,
            read: Some([part(study), part(&scene)]),
            now: [part(now), part(&scene)],
            files: BTreeMap::new(),
            demo: None,
            since: false,
        }
    }

    fn study() -> Value {
        json!({"version": "study/1", "scene": "scene.json",
            "fields": [{"id": "S", "diffusion": 1, "boundaries": []}],
            "time": {"dt": 0.25, "end": 20, "outputs": [0, 20]}})
    }

    /// A study that is read only has a draft too, as soon as a mesh is supplied for it: it is
    /// restored as it was read, with no step, and not refused for the edit it does not hold.
    #[test]
    fn the_draft_of_a_read_only_study_is_restored() {
        let mut unknown = study();
        unknown["later"] = json!(1);
        let (doc, _, _) = kept(&unknown, &unknown).open().expect("it is restored");
        assert!(doc.read_only());
        assert_eq!((doc.value(Of::Study), doc.can_undo()), (&unknown, None));
        // one that can be edited has its edit as one step
        let mut edited = study();
        edited["time"]["end"] = json!(30);
        let (doc, _, _) = kept(&study(), &edited).open().unwrap();
        assert_eq!(doc.value(Of::Study), &edited);
        assert_eq!(doc.can_undo(), Some("Restore the draft"));
    }
}

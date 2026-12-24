//! The draft of a study: what of it is not saved yet, kept by the page over a reload.

use std::collections::BTreeMap;
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use voxstrata_data::BoxFuture;
use voxstrata_doc::builder::{Source, StudyDoc, scene_path};
use voxstrata_doc::command::{At, Command, Edit, Part as Of};
use web_time::{Instant, SystemTime};

use super::files::file_name;
use super::memory::{Files, resolve};
use super::{Builder, Place};
use crate::Url;
use crate::reads::Reads;
use crate::zip::Part;

/// The most bytes of a draft.
pub const MAX_DRAFT: u64 = 64 << 20;

/// How long after the last edit a draft is kept, s.
const KEPT_AFTER: f64 = 2.0;

/// What a draft begins with, and the version of what follows.
const MAGIC: &[u8] = b"voxstrata-studio draft\n";
const VERSION: u32 = 1;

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
            files: files.all().clone(),
        })
    }

    /// How many bytes it holds.
    pub fn len(&self) -> u64 {
        let two = self.read.iter().chain([&self.now]).flatten();
        two.chain(self.files.values()).map(|b| b.len() as u64).sum()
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
        };
        let head = postcard::to_allocvec(&head).unwrap_or_default();
        let mut start = MAGIC.to_vec();
        start.extend(VERSION.to_le_bytes());
        start.extend((head.len() as u64).to_le_bytes());
        start.extend(head);
        let two = self.read.iter().chain([&self.now]).flatten();
        let holds = two.chain(self.files.values()).cloned();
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
        })
    }

    /// The study, as it was opened with what was edited since as one step that can be undone; and
    /// where it is kept.
    pub(crate) fn open(self) -> Result<(StudyDoc, Place), String> {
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
        doc.apply(restore, Instant::now())
            .map_err(|why| sentence(why.to_string()))?;
        let root = self.root.as_deref().and_then(|root| Url::parse(root).ok());
        let place = Place::Memory {
            name: self.name,
            files: Files::of(&self.path, root, self.files),
            address: self.address,
        };
        Ok((doc, place))
    }
}

/// Where a page keeps one draft. What goes wrong is said in a sentence.
pub trait Drafts {
    /// Keeps `draft` in place of the one there.
    fn put(&self, draft: Draft) -> BoxFuture<'static, Result<(), String>>;
    /// The draft that is there; an error where one is there and is not read.
    fn get(&self) -> BoxFuture<'static, Result<Option<Draft>, String>>;
    /// Lets the draft `id` go, where it is the one there; none: whatever is there.
    fn clear(&self, id: Option<u64>) -> BoxFuture<'static, Result<(), String>>;
}

/// What there is to do with what is kept.
enum Job {
    Put(Draft),
    Clear(Option<u64>),
}

/// Keeps the draft of the study a window has open.
pub(crate) struct Keeper {
    drafts: Rc<dyn Drafts>,
    found: Reads<Result<Option<Draft>, String>>,
    /// The draft that was there as the page was opened, until the user says what becomes of it.
    pub(crate) offered: Option<Draft>,
    /// One at a time; of those that wait only the newest is done.
    doing: Reads<Result<(), String>>,
    next: Option<Job>,
    /// The study that has something to keep: its document and the revision of that.
    of: Option<(u64, u64)>,
    /// When it is kept (the window's clock, s).
    due: Option<f64>,
    /// The number of the draft of that document.
    id: Option<(u64, u64)>,
    /// Whether it was said that a study is too large to be kept, and that one is not kept.
    said_large: bool,
    said_failed: bool,
}

impl Keeper {
    pub(crate) fn new(drafts: Rc<dyn Drafts>, ctx: egui::Context) -> Keeper {
        let mut found = Reads::default();
        let there = drafts.get();
        found.spawn(async move {
            let there = there.await;
            ctx.request_repaint();
            there
        });
        Keeper {
            drafts,
            found,
            offered: None,
            doing: Reads::default(),
            next: None,
            of: None,
            due: None,
            id: None,
            said_large: false,
            said_failed: false,
        }
    }

    pub(crate) fn settled(&self) -> bool {
        self.found.in_flight() == 0 && self.doing.in_flight() == 0 && self.next.is_none()
    }

    /// The study `document` is that of the draft `id`, which was offered.
    pub(crate) fn restored(&mut self, document: u64, id: u64) {
        self.id = Some((document, id));
        self.offered = None;
    }

    /// Lets go what is offered.
    pub(crate) fn discard(&mut self, ctx: &egui::Context) {
        if let Some(draft) = self.offered.take() {
            // (a study edited since has a draft of its own, which stays)
            self.next.get_or_insert(Job::Clear(Some(draft.id)));
            self.start(ctx);
        }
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
                Err(why) => {
                    said.push(why);
                    self.next.get_or_insert(Job::Clear(None));
                }
            }
        }
        for done in self.doing.take() {
            if let Err(why) = done
                && !std::mem::replace(&mut self.said_failed, true)
            {
                said.push(format!(
                    "The browser does not keep the draft of the study, so a reload loses what is \
                     not saved: {why}"
                ));
            }
        }
        let open = builder.filter(|b| b.loses_work());
        let of = open.map(|b| (b.document(), b.doc.revision()));
        if of != self.of {
            self.of = of;
            self.due = of.map(|_| now + KEPT_AFTER);
            if of.is_none()
                && let Some((_, id)) = self.id.take()
            {
                self.next = Some(Job::Clear(Some(id)));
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

    /// Has the study of `builder` kept; or what there is to say, once.
    fn keep(&mut self, builder: &Builder) -> Option<String> {
        let document = builder.document();
        let id = match self.id {
            Some((of, id)) if of == document => id,
            _ => {
                let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
                since.map_or(0, |since| since.as_micros() as u64)
            }
        };
        let draft = Draft::of(builder, id)?;
        if draft.len() > MAX_DRAFT {
            let said = std::mem::replace(&mut self.said_large, true);
            // (an older draft of it would be offered as if it were the newest)
            if let Some((_, id)) = self.id.take() {
                self.next = Some(Job::Clear(Some(id)));
            }
            return (!said).then(|| {
                format!(
                    "{} is larger than {} MiB with its files, so the browser keeps no draft of \
                     it: a reload loses what is not saved.",
                    draft.name,
                    MAX_DRAFT >> 20
                )
            });
        }
        self.id = Some((document, id));
        self.next = Some(Job::Put(draft));
        None
    }

    fn start(&mut self, ctx: &egui::Context) {
        if self.doing.in_flight() > 0 {
            return;
        }
        let doing = match self.next.take() {
            None => return,
            Some(Job::Put(draft)) => self.drafts.put(draft),
            Some(Job::Clear(id)) => self.drafts.clear(id),
        };
        let ctx = ctx.clone();
        self.doing.spawn(async move {
            let done = doing.await;
            ctx.request_repaint();
            done
        });
    }
}

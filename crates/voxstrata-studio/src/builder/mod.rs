//! The model builder: a study with its scene, opened in the window to be edited.
//!
//! [`Builder`] holds the document and what is worked out of it away from the window's thread: what
//! is known of the files it names ([`files::facts`]) and what its check found ([`checks`]). An
//! answer is kept only where it is of the document as it is now. The window's side of it (the
//! commands, the title bar, the questions) is in `app/build.rs`.

mod archive;
pub mod checks;
pub mod demos;
pub mod draft;
mod drawing;
pub mod editors;
pub mod files;
pub mod gather;
mod inspect;
mod list;
mod log;
pub(crate) mod maps;
mod memory;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod mesh;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod mesh_build;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod mesh_store;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) mod mesh_view;
mod messages;
mod order;
mod outline;
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub mod run;
pub(crate) mod run_page;
pub mod scene_view;
pub mod supplied;
pub mod take_in;
mod voxel_store;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use voxstrata_doc::builder::check::{Checked, Message, Tags, tags};
use voxstrata_doc::builder::facts::{Facts, FileFact};
use voxstrata_doc::builder::{Role, SideFile, StudyDoc};
use voxstrata_doc::command::{At, Command, Edit, Part, Patch};
use voxstrata_ui::theme_in;
use voxstrata_ui::widgets::{scroll_bar_room, scroll_fades};
use web_time::Instant;

use crate::open_form::sentence;
use crate::reads::Reads;
pub(crate) use archive::{ArchiveJob, archive_name};
use checks::{CheckId, Checks};
pub(crate) use drawing::Offer;
pub use memory::Files;
pub(crate) use memory::below;
pub(crate) use messages::named;

/// The name of a new study's file.
const STUDY_FILE: &str = "study.json";

/// How long an answer may be out of date before the window says that it checks, s: most checks
/// are done sooner, and a word that comes and goes at every key is a flicker.
const SAID_AFTER: f64 = 0.3;

/// Where a study is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Nowhere yet: it is new, and asks for its folder when it is saved first.
    New,
    /// In this file.
    Disk(PathBuf),
    /// In memory, as in a page, which has no disk: it is saved as a ZIP archive.
    Memory {
        /// What it is called.
        name: String,
        /// The files it names, as far as they came with it.
        files: Files,
        /// The address it was opened from, where it was.
        address: Option<String>,
    },
}

/// The files of a study, each with its path.
type Named = Vec<(SideFile, PathBuf)>;

/// What a narrow window shows of Build mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Outline,
    Form,
    Messages,
    Views,
}

/// A study being built.
pub struct Builder {
    /// The study and its scene.
    pub doc: StudyDoc,
    /// Where the study is kept.
    pub place: Place,
    /// The section the form shows: a field, another section of the study, the whole scene, or the
    /// study itself.
    pub selected: At,
    /// The last check's answer, and what it was of. It may be out of date: [`Builder::current`].
    pub checked: Option<(CheckId, Checked)>,
    /// What is known of the files the study names.
    pub facts: Facts,
    /// How many times other facts were read.
    pub facts_read: u64,
    /// The number of the document among those opened in the window.
    document: u64,
    /// What is shown of it.
    shown: Shown,
    /// The scene's file, as it was read or last saved.
    scene_at: Option<PathBuf>,
    /// The study this one was saved from under another name, while both use one scene.
    scene_shared: Option<PathBuf>,
    /// What a save that failed wrote.
    wrote: HashMap<PathBuf, Vec<u8>>,
    /// A place for the form to show, once it is drawn.
    reveal: Option<At>,
    /// Whether the outline is to scroll to the section selected, once it is drawn.
    follow_selected: bool,
    /// The check asked for last.
    asked: Option<CheckId>,
    /// Since when the answer is out of date (the window's clock, s).
    stale_since: Option<f64>,
    /// Whether the window says that it checks.
    checking: bool,
    /// The files named, and the revision they were read from.
    files: Named,
    files_of: Option<u64>,
    /// Whether they are to be looked at again.
    look_due: bool,
    looking: Reads<(Named, Facts)>,
    /// The revision that was saved, while the word on it waits for its check: how that begins, and
    /// what else there is to say.
    word_due: Option<(u64, String, Vec<String>)>,
    /// What of it is past what Studio reads, in words.
    too_large: Option<&'static str>,
    /// Why edits were refused, to be told.
    refused: Vec<String>,
    /// A first value of a table that was typed, while its table waits to be sorted.
    typed: Option<order::Typed>,
    /// The same, once it is undone, all or some of it, while it can be done again.
    undone: Option<order::Typed>,
    /// The place in a table that had the focus as the form was drawn last.
    focused: Option<At>,
    /// Whether nothing in a table had it for a pass: it may be on its way.
    focus_lost: bool,
    /// The tags of the scene, and what they were worked out of: the revision and the facts.
    tags: Option<([u64; 2], Arc<Tags>)>,
    /// The unit the times are read in beside s, and whether the user chose it.
    time_unit: editors::TimeUnit,
    time_unit_chosen: bool,
    /// Whether something in the form of the time had the focus as it was drawn last.
    time_edited: bool,
    /// The boundary, or the shape in the scene, that the form was used at last.
    picked: Option<At>,
    /// The scene as it is drawn.
    drawing: drawing::Drawing,
    /// What the study and its scene were as they were opened ([`hash_of`]).
    came: u64,
    /// The maps of that scene.
    maps: maps::Maps,
    /// Its mesh.
    mesh: mesh::SceneMesh,
    /// The mesh that was given for it, in a page.
    supplied: supplied::Supplied,
    /// A file that is to be asked for.
    wanted: Option<WantedFile>,
    /// What it is known by as the study of a demo, where it is one.
    demo: Option<demos::OfDemo>,
    pub(crate) outline_shown: bool,
    pub(crate) form_shown: bool,
    /// Whether the list of messages is open under the views.
    pub(crate) messages_shown: bool,
    pub(crate) tab: Tab,
}

/// A file or a folder to ask the user for, for a place of the study or of its scene.
#[derive(Clone, Debug)]
pub(crate) struct WantedFile {
    /// The document it is for.
    document: u64,
    at: At,
    role: Role,
    /// The path there as it is asked for.
    was: Option<Value>,
    /// The folder of the file that names it, from which a relative path goes.
    pub(crate) from: Option<PathBuf>,
}

impl WantedFile {
    /// What the dialog says.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn title(&self) -> String {
        editors::asks_for(self.role, &self.at)
    }

    /// What a file of its kind is called and ends with; none where it is a folder.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn kind(&self) -> Option<(&'static str, &'static [&'static str])> {
        match self.role {
            Role::Scene => Some(("Scene", &["json"])),
            Role::CellModel => Some(("SBML model", &["xml", "sbml"])),
            Role::Mesh => Some(("gmsh mesh", &["msh"])),
            Role::Polygons => Some(("Outlines", &["geojson", "json"])),
            Role::Vessels | Role::Map => None,
        }
    }
}

/// What to save, and where.
#[derive(Clone, Debug)]
pub(crate) struct SaveJob {
    /// The document it is of.
    pub(crate) document: u64,
    revision: u64,
    study: PathBuf,
    scene: PathBuf,
    /// The scene's file so far, and what was read of it.
    scene_known: Option<(PathBuf, Vec<u8>)>,
    /// Whether the scene is saved as it was, or over what a save that failed wrote.
    scene_kept: bool,
    /// Whether the scene goes into the file it was read from, by whichever path.
    pub(crate) same_scene: bool,
    /// The study that uses the scene's file as well, where it is the one it was read from.
    pub(crate) sharer: Option<PathBuf>,
    /// Whether [`SaveJob::meet`] is done.
    met: bool,
    /// Whether the user was asked about the scene another study uses, and lets it change for both.
    pub(crate) share_agreed: bool,
    /// The two files' bytes and what each was read as, for [`files::save`].
    pub(crate) files: Vec<(PathBuf, Vec<u8>)>,
    pub(crate) read: Vec<Vec<u8>>,
}

impl SaveJob {
    /// The study it saves: its document and the revision of that.
    pub(crate) fn of(&self) -> (u64, u64) {
        (self.document, self.revision)
    }

    /// Finds out whether the scene is saved into the file it was read from, by whichever path:
    /// that is no other file, but one that another study may use as well. It asks the disk.
    pub(crate) fn meet(&mut self) {
        if std::mem::replace(&mut self.met, true) {
            return;
        }
        let Some((known, read)) = &self.scene_known else {
            return;
        };
        self.same_scene = files::same_file(known, &self.scene);
        if self.same_scene {
            // a change for the other study is one to ask about
            let asks = self.sharer.is_some() && !self.scene_kept;
            self.read[0] = if asks { Vec::new() } else { read.clone() };
        }
    }
}

/// What the window shows of the last answer.
#[derive(Default)]
struct Shown {
    messages: Vec<Message>,
    /// The errors and the warnings at each place, listed or not.
    places: HashMap<At, [usize; 2]>,
    /// The same of each section of the outline.
    sections: HashMap<At, [usize; 2]>,
    /// All errors and warnings.
    counts: [usize; 2],
    /// Whether an edit moved places since, so that some are not shown any more.
    moved: bool,
    /// Where each message starts in their list, in one of the width.
    starts: (f32, Vec<f32>),
}

impl Shown {
    fn new(checked: &Checked) -> Shown {
        let mut shown = Shown {
            messages: checked.messages.clone(),
            places: checked.counts().clone(),
            ..Shown::default()
        };
        shown.count();
        // (a check that failed has an error and no place)
        shown.counts[0] = shown.counts[0].max(checked.errors());
        shown
    }

    fn count(&mut self) {
        self.sections.clear();
        self.counts = [0; 2];
        for (at, counts) in &self.places {
            let section = self.sections.entry(outline::section_of(at)).or_default();
            for (level, count) in counts.iter().enumerate() {
                section[level] += count;
                self.counts[level] += count;
            }
        }
    }

    /// Lets go what was said of places that `touched` moved or took away: what stands at such a
    /// place now is another value, until the next answer.
    fn moved(&mut self, doc: &StudyDoc, touched: &[At]) {
        let gone = |at: &At| {
            let mut outer = touched.iter().filter(|outer| at.is_in(outer));
            outer.any(|outer| at != outer || doc.get(outer).is_none())
        };
        let before = (self.places.len(), self.messages.len());
        self.places.retain(|at, _| !gone(at));
        self.messages.retain(|message| !gone(&message.at));
        if (self.places.len(), self.messages.len()) != before {
            self.starts.1.clear();
            self.moved = true;
            self.count();
        }
    }
}

impl Builder {
    /// The study `doc` of `place`, the document of number `document`.
    pub(crate) fn new(doc: StudyDoc, place: Place, document: u64) -> Builder {
        let came = hash_of(&[Part::Study, Part::Scene].map(|part| doc.on_disk(part)));
        let mut builder = Builder {
            doc,
            place,
            selected: At::new(Part::Scene, ""),
            checked: None,
            facts: Facts::default(),
            facts_read: 0,
            document,
            shown: Shown::default(),
            scene_at: None,
            scene_shared: None,
            wrote: HashMap::new(),
            reveal: None,
            follow_selected: false,
            asked: None,
            stale_since: None,
            checking: false,
            files: Vec::new(),
            files_of: None,
            look_due: false,
            looking: Reads::default(),
            word_due: None,
            too_large: None,
            refused: Vec::new(),
            typed: None,
            undone: None,
            focused: None,
            focus_lost: false,
            tags: None,
            time_unit: editors::TimeUnit::default(),
            time_unit_chosen: false,
            time_edited: false,
            picked: None,
            drawing: drawing::Drawing::default(),
            came,
            maps: maps::Maps::default(),
            mesh: mesh::SceneMesh::default(),
            supplied: supplied::Supplied::default(),
            wanted: None,
            demo: None,
            outline_shown: true,
            form_shown: true,
            messages_shown: false,
            tab: Tab::default(),
        };
        match &builder.place {
            Place::Disk(path) => builder.scene_at = builder.scene_beside(path),
            Place::Memory { files, .. } if builder.needs_mesh_json() => {
                builder.supplied = supplied::Supplied::of(files);
            }
            Place::Memory { .. } => {}
            Place::New => {}
        }
        builder
    }

    /// The study of a demo, which `of` tells: its form is what is shown first.
    pub(crate) fn with_demo(mut self, of: demos::OfDemo) -> Builder {
        self.demo = Some(of);
        self.selected = At::new(Part::Study, "");
        self.tab = Tab::Form;
        self
    }

    /// What the study is called.
    pub fn name(&self) -> String {
        match &self.place {
            Place::New => "New study".into(),
            Place::Memory { name, .. } => name.clone(),
            Place::Disk(path) => study_name(path),
        }
    }

    /// Whether the study or its scene differs from what is on disk, or what was supplied for it is
    /// nowhere but here.
    pub fn unsaved(&self) -> bool {
        let is_changed = |part| self.doc.changed(part);
        is_changed(Part::Study) || is_changed(Part::Scene) || self.mesh_unsaved()
    }

    /// Whether the study or its scene is another than as it was opened, saved since or not.
    pub(crate) fn differs(&self) -> bool {
        let now = [Part::Study, Part::Scene].map(|part| Some(self.doc.bytes(part)));
        self.came != hash_of(&now.each_ref().map(|bytes| bytes.as_deref()))
    }

    /// Whether something the user did is lost where the study is left: not so for a new one that
    /// was not touched, nor for a demo whose link holds what was changed.
    pub(crate) fn loses_work(&self) -> bool {
        let new = self.doc.on_disk(Part::Study).is_none();
        let is_linked = || self.demo_link().is_some_and(|(.., holds)| holds);
        self.unsaved() && !(new && self.doc.revision() == 0) && !is_linked()
    }

    pub(crate) fn document(&self) -> u64 {
        self.document
    }

    /// What a check of the study as it is now is of.
    pub(crate) fn check_id(&self) -> CheckId {
        CheckId {
            document: self.document,
            revision: self.doc.revision(),
            facts: self.facts_read,
        }
    }

    /// What the check of the study as it is now found; none until it is done.
    pub fn current(&self) -> Option<&Checked> {
        let (id, checked) = self.checked.as_ref()?;
        (*id == self.check_id()).then_some(checked)
    }

    /// How many errors the study has as it is now, with those that are not listed; none until its
    /// check is done.
    pub fn errors(&self) -> Option<usize> {
        self.current().map(Checked::errors)
    }

    /// Whether the window says that it checks: not in the moment a check usually takes.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn checking(&self) -> bool {
        self.checking
    }

    /// Whether nothing of the study is being worked out.
    pub(crate) fn settled(&self) -> bool {
        self.current().is_some()
            && self.looked()
            && self.stale_since.is_none()
            && self.word_due.is_none()
            && self.reveal.is_none()
            && self.wanted.is_none()
            && self.drawing.settled()
            && self.maps.settled()
            && self.mesh.settled()
            && self.supplied.settled()
    }

    /// Whether the facts are those of the files as they are named now.
    fn looked(&self) -> bool {
        self.files_of == Some(self.doc.revision())
            && !self.look_due
            && self.looking.in_flight() == 0
    }

    // --- edits ----------------------------------------------------------------------------------

    /// Does `command` and nothing else, or keeps why it is refused to be told; whether it is done.
    fn apply(&mut self, command: Command) -> bool {
        match self.doc.apply(command, Instant::now()) {
            Ok(patch) => {
                // (nothing can be done again now)
                self.undone = None;
                self.shown.moved(&self.doc, &patch.touched);
                self.keep_selection();
                true
            }
            Err(why) => {
                let why = why.words(|places| named(&self.doc, places));
                let why = sentence(&why);
                self.refused.push(format!("The edit was not made. {why}"));
                false
            }
        }
    }

    /// Takes the last step back, and shows where.
    pub(crate) fn undo(&mut self) {
        self.step(false);
    }

    /// Does the step last undone again, and shows where.
    pub(crate) fn redo(&mut self) {
        self.step(true);
    }

    fn show_change(&mut self, patch: Option<Patch>) {
        let Some(patch) = patch else {
            return;
        };
        self.shown.moved(&self.doc, &patch.touched);
        if self.demo_shows(&patch.touched) {
            return;
        }
        // the first place; of a table and a place in it, the one that was changed last: the other
        // may be another point's now
        let place = patch.touched.into_iter().reduce(|place, at| {
            let related = at.is_in(&place) || place.is_in(&at);
            if related { at } else { place }
        });
        if let Some(at) = place {
            self.go_to(at);
        }
    }

    /// Selects the section of `at` and shows it in the outline, and the field there in the form,
    /// also where it has no value yet.
    pub(crate) fn go_to(&mut self, at: At) {
        let at = self.sorted_place(at);
        self.select(outline::section_of(&at));
        self.keep_selection();
        self.note_picked(&at);
        self.reveal = Some(at);
        self.follow_selected = true;
    }

    /// Shows the form of `section`.
    pub(crate) fn select(&mut self, section: At) {
        self.sort_points_left();
        if self.selected != section {
            self.picked = None;
        }
        self.selected = section;
        self.form_shown = true;
        self.tab = Tab::Form;
        self.reveal = None;
    }

    /// A field that is gone is not selected any more.
    fn keep_selection(&mut self) {
        let field = self.selected.pointer.starts_with("/fields/");
        if field && self.doc.get(&self.selected).is_none() {
            self.selected = At::new(Part::Study, "/fields");
        }
    }

    /// Why edits were refused since the last call.
    pub(crate) fn take_refused(&mut self) -> Vec<String> {
        std::mem::take(&mut self.refused)
    }

    /// The tags a boundary may name.
    fn tags(&mut self) -> Arc<Tags> {
        let of = [self.doc.revision(), self.facts_read];
        match &self.tags {
            Some((known, tags)) if *known == of => tags.clone(),
            _ => {
                let [study, scene] = [Part::Study, Part::Scene].map(|p| self.doc.value(p));
                let tags = Arc::new(tags(scene, study, &self.facts));
                self.tags = Some((of, tags.clone()));
                tags
            }
        }
    }

    // --- facts and checks -----------------------------------------------------------------------

    /// Takes the answers that are there and asks for what is out of date.
    pub(crate) fn follow(
        &mut self,
        ctx: &egui::Context,
        checks: &mut dyn Checks,
        disk: &Arc<dyn files::Files>,
    ) {
        self.sort_points_once_left(ctx);
        let held: Option<Arc<dyn files::Files>> = match &self.place {
            Place::Memory { files, .. } => Some(Arc::new(files.clone())),
            _ => None,
        };
        let disk = held.as_ref().unwrap_or(disk);
        // (it is noted anew where the form is drawn)
        self.focused = None;
        self.follow_files(ctx, disk);
        while let Some((id, checked)) = checks.take() {
            // (of the study as it was, or of another one)
            if id == self.check_id() {
                self.shown = Shown::new(&checked);
                self.checked = Some((id, checked));
            }
        }
        let id = self.check_id();
        if self.asked != Some(id) {
            let [study, scene] = [Part::Study, Part::Scene].map(|p| self.doc.value(p).clone());
            checks.ask(id, study, scene, self.facts.clone());
            self.asked = Some(id);
        }
        let now = ctx.input(|i| i.time);
        self.stale_since = match self.current() {
            Some(_) => None,
            None => Some(self.stale_since.unwrap_or(now)),
        };
        self.checking = self.stale_since.is_some_and(|since| {
            // (nothing is known at all before the first answer)
            self.checked.is_none() || now - since > SAID_AFTER
        });
        self.follow_drawing(ctx);
        self.follow_maps(ctx, disk);
        self.follow_mesh(ctx);
    }

    fn follow_files(&mut self, ctx: &egui::Context, disk: &Arc<dyn files::Files>) {
        for (files, facts) in self.looking.take() {
            // (others are named since: they are looked at next)
            if files == self.files {
                self.know(facts);
            }
        }
        if let Some(why) = self.looking.panics().pop() {
            // nothing is known of them, and it is said at each
            let why = format!("Studio failed while it read the file: {why}.");
            let mut facts = self.facts.clone();
            for fact in facts.files.values_mut() {
                *fact = FileFact::Unreadable(why.clone());
            }
            facts.model = None;
            self.know(facts);
        }
        if self.files_of != Some(self.doc.revision()) {
            let files = self.named_files();
            if files != self.files {
                self.know(self.facts_kept(&files));
                self.files = files;
                self.look_due = true;
            }
            self.files_of = Some(self.doc.revision());
        }
        // another program may have changed them
        let returned = |e: &egui::Event| matches!(e, egui::Event::WindowFocused(true));
        if ctx.input(|i| i.events.iter().any(returned)) {
            self.look_due = true;
            self.maps.read_the_broken();
        }
        if self.look_due && self.looking.in_flight() == 0 {
            self.look_due = false;
            let files = self.files.clone();
            let disk = disk.clone();
            self.looking.spawn_waking(ctx, async move {
                let facts = disk.facts(files.clone()).await;
                (files, facts)
            });
        }
    }

    /// Takes `facts` in: where they are others, what was checked is out of date.
    fn know(&mut self, mut facts: Facts) {
        // (what the maps hold, and the mesh, is read apart from the files)
        facts.mesh_tags.clone_from(&self.facts.mesh_tags);
        facts.maps.clone_from(&self.facts.maps);
        facts.map_faults.clone_from(&self.facts.map_faults);
        self.know_supplied(&mut facts.files);
        if facts != self.facts {
            self.facts = facts;
            self.facts_read += 1;
        }
    }

    /// What is still known once `files` are named: a file named anew is being read.
    fn facts_kept(&self, files: &Named) -> Facts {
        let mut facts = Facts::default();
        for file in files {
            let known = self.files.contains(file);
            let fact = self.facts.files.get(&file.0.at).filter(|_| known);
            if known && file.0.role == Role::CellModel {
                facts.model = self.facts.model.clone();
            }
            let fact = fact.cloned().unwrap_or(FileFact::Reading);
            facts.files.insert(file.0.at.clone(), fact);
        }
        facts
    }

    /// The files the study and its scene name, but the scene: the document holds that one, and
    /// saving writes it. Those of a study without a folder have no place yet, but for an absolute
    /// path.
    fn named_files(&self) -> Named {
        if let Place::Memory { files, .. } = &self.place {
            return files.named(&self.doc);
        }
        let [study, scene] = [Part::Study, Part::Scene].map(|part| self.folder_of(part));
        let files = self.doc.side_files().into_iter();
        files
            .filter(|file| file.role != Role::Scene)
            .filter_map(|file| {
                let folder = match file.beside {
                    Part::Study => &study,
                    Part::Scene => &scene,
                };
                let path = match folder {
                    Some(folder) => folder.join(&file.path),
                    None => PathBuf::from(&file.path),
                };
                path.is_absolute().then_some((file, path))
            })
            .collect()
    }

    /// The folder of the file of `part`, from which its relative paths go; none for a study without
    /// one.
    fn folder_of(&self, part: Part) -> Option<PathBuf> {
        let Place::Disk(study) = &self.place else {
            return None;
        };
        let file = match part {
            Part::Study => study.clone(),
            Part::Scene => self.scene_beside(study)?,
        };
        file.parent().map(Path::to_owned)
    }

    // --- files that are asked for ---------------------------------------------------------------

    /// The file at `at`, a `role`, as one to ask for.
    fn wants(&self, role: Role, at: At) -> WantedFile {
        WantedFile {
            document: self.document,
            was: self.doc.get(&at).cloned(),
            from: self.folder_of(at.part),
            role,
            at,
        }
    }

    /// The file to ask the user for, once.
    pub(crate) fn take_wanted(&mut self) -> Option<WantedFile> {
        self.wanted.take()
    }

    /// Writes `path`, chosen for `wanted`, at its place, or tells why it is not: the study went on
    /// while the dialog was open.
    pub(crate) fn file_chosen(&mut self, wanted: WantedFile, path: Result<String, String>) {
        if wanted.document != self.document {
            return;
        }
        let path = match path {
            Ok(path) => path,
            Err(why) => {
                self.refused.push(why);
                return;
            }
        };
        let WantedFile { at, role, was, .. } = wanted;
        let scene = self.doc.value(Part::Scene);
        let there = self.doc.get(&at);
        let same = there == was.as_ref()
            && editors::role_of(at.part, &at.pointer, scene) == Some(role)
            && self.folder_of(at.part) == wanted.from;
        if !same {
            let why = "The study changed while the file was chosen, so the path is left as it is. \
                       Choose the file again.";
            self.refused.push(why.into());
            return;
        }
        let value = Value::from(path);
        if there == Some(&value) {
            // (what is there may be another file now)
            self.look_due = true;
            return;
        }
        let edit = match there {
            Some(_) => Edit::Set {
                at: at.clone(),
                value,
            },
            None => {
                let outer = at.pointer.rsplit_once('/').unwrap_or_default().0;
                let holder = self.doc.get(&At::new(at.part, outer));
                let index = holder.and_then(Value::as_object).map_or(0, |o| o.len());
                Edit::Insert {
                    at: at.clone(),
                    index,
                    value,
                }
            }
        };
        if let Some(mut command) = inspect::command(&self.doc, vec![edit]) {
            // (it is no part of what was typed)
            command.merge = None;
            self.edit(command);
        }
    }

    /// The scene's file for a study in the file `study`; none where the study names none.
    pub(crate) fn scene_beside(&self, study: &Path) -> Option<PathBuf> {
        let scene = self.doc.value(Part::Study).get("scene")?.as_str()?;
        (!scene.is_empty()).then(|| study.with_file_name(scene))
    }

    // --- saving ---------------------------------------------------------------------------------

    /// The study's file in `folder`: called as it is, or as every new one.
    pub(crate) fn file_in(&self, folder: &Path) -> PathBuf {
        match &self.place {
            Place::Disk(path) => folder.join(path.file_name().unwrap_or(STUDY_FILE.as_ref())),
            _ => folder.join(STUDY_FILE),
        }
    }

    /// What saves the study in the file `study`, and its scene where it then names it; or why it
    /// cannot be saved. What is saved has its points in order.
    pub(crate) fn save_job(&mut self, study: PathBuf) -> Result<SaveJob, String> {
        self.sort_points();
        let Some(scene) = self.scene_beside(&study) else {
            return Err(
                "The study names no scene, so there is no file to save its scene in. Give the \
                 scene a name first."
                    .into(),
            );
        };
        // a file that is not the one read is another's, whatever was read of the first
        let here = match &self.place {
            Place::Disk(path) => Some(path),
            _ => None,
        };
        let read = |part, path: &Path, same: bool| {
            let disk = self.doc.on_disk(part).filter(|_| same);
            let read = self.wrote.get(path).map(Vec::as_slice).or(disk);
            read.unwrap_or_default().to_vec()
        };
        let sharer = match here {
            Some(here) if *here != study => Some(here.clone()),
            _ => self.scene_shared.clone(),
        };
        let known = self.scene_at.as_ref();
        Ok(SaveJob {
            document: self.document,
            revision: self.doc.revision(),
            read: vec![
                read(Part::Scene, &scene, known == Some(&scene)),
                read(Part::Study, &study, here == Some(&study)),
            ],
            scene_known: known.map(|path| (path.clone(), read(Part::Scene, path, true))),
            scene_kept: !self.doc.changed(Part::Scene) || self.wrote.contains_key(&scene),
            same_scene: false,
            sharer,
            met: false,
            share_agreed: false,
            // (the scene first: a study never names one that is not there)
            files: vec![
                (scene.clone(), self.doc.bytes(Part::Scene)),
                (study.clone(), self.doc.bytes(Part::Study)),
            ],
            study,
            scene,
        })
    }

    /// Takes in that `job` is done.
    pub(crate) fn saved(&mut self, job: SaveJob) {
        // (one that is changed for both studies with the user's word is not asked about again)
        self.scene_shared = job.sharer.filter(|_| job.same_scene && !job.share_agreed);
        self.too_large = files::too_large(&job.files[1].1, &job.files[0].1);
        let parts = [Part::Scene, Part::Study].into_iter();
        for (part, (_, bytes)) in parts.zip(job.files) {
            self.doc.saved(part, bytes);
        }
        self.wrote.clear();
        self.scene_at = Some(job.scene);
        self.place = Place::Disk(job.study);
        // what a relative path names may be another file now
        self.files_of = None;
        self.word_due = Some((job.revision, "Saved".into(), Vec::new()));
    }

    /// Takes in that of `job`, which failed, the files `written` are on disk: they are Studio's
    /// own when it is saved again.
    pub(crate) fn wrote(&mut self, job: &SaveJob, written: &[PathBuf]) {
        let files = job.files.iter().filter(|(path, _)| written.contains(path));
        self.wrote.extend(files.cloned());
    }

    /// The word on what was saved, once: how many errors it has, as soon as that is known.
    /// Whether there is nothing to do about it goes with it.
    pub(crate) fn take_saved_word(&mut self) -> Option<(bool, String)> {
        let (revision, saved, _) = self.word_due.as_ref()?;
        let (mut good, mut word) = if self.doc.revision() != *revision {
            // it goes on: what was saved is not checked any more
            (true, format!("{saved}."))
        } else if !self.looked() {
            return None;
        } else {
            match self.errors()? {
                0 => (true, format!("{saved}.")),
                1 => {
                    let word = format!("{saved} with 1 error: it cannot run until it is gone.");
                    (false, word)
                }
                n => {
                    let word =
                        format!("{saved} with {n} errors: it cannot run until they are gone.");
                    (false, word)
                }
            }
        };
        let mut more = self.word_due.take().map(|due| due.2).unwrap_or_default();
        more.extend(self.take_too_large());
        for more in more {
            good = false;
            word.push(' ');
            word.push_str(&more);
        }
        Some((good, word))
    }

    /// The word on a study saved past what Studio reads, once. It waits for no check: it is told
    /// before the study is left.
    pub(crate) fn take_too_large(&mut self) -> Option<String> {
        let what = self.too_large.take()?;
        let most = files::MAX_STUDY >> 20;
        Some(format!(
            "{what} larger than {most} MiB, and Studio will not open it again."
        ))
    }
}

/// What the study in the file `path` is called: as its file, or as the folder of a file that is
/// called as all are.
pub(crate) fn study_name(path: &Path) -> String {
    let file = files::file_name(path);
    let folder = path.parent().and_then(Path::file_name);
    match folder {
        Some(folder) if file == STUDY_FILE => folder.to_string_lossy().into_owned(),
        _ => {
            let name = file.strip_suffix(".json").unwrap_or(&file);
            name.strip_suffix(".study").unwrap_or(name).to_owned()
        }
    }
}

/// A number that tells the bytes of a study and its scene from others.
fn hash_of(bytes: &[Option<&[u8]>; 2]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// Draws `content` clear of the scroll bar at its right.
fn clear_of_bar<R>(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let right = scroll_bar_room(ui);
    let mut room = ui.available_rect_before_wrap();
    room.max.x -= right;
    let builder = egui::UiBuilder::new().max_rect(room);
    ui.scope_builder(builder, content).inner
}

/// Draws `content` in the room there is, scrolled where it is taller, and fades it at an edge that
/// cuts it.
fn scrolled(ui: &mut egui::Ui, id: impl egui::AsIdSalt, content: impl FnOnce(&mut egui::Ui)) {
    let shown = egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(ui, |ui| clear_of_bar(ui, content));
    scroll_fades(ui, &shown, theme_in(ui).palette.panel);
}

/// Whether there is no value at `at`: a null in a file counts as none.
fn absent(doc: &StudyDoc, at: &At) -> bool {
    doc.get(at).is_none_or(Value::is_null)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_tags_are_worked_out_once_for_a_study() {
        let mut builder = Builder::new(StudyDoc::blank(), Place::New, 1);
        let first = builder.tags();
        assert_eq!(first.names, ["bath"]);
        assert!(Arc::ptr_eq(&first, &builder.tags()));
        builder.edit(Command {
            label: "Change".into(),
            edits: vec![Edit::Set {
                at: At::new(Part::Study, "/time/end"),
                value: json!(7),
            }],
            merge: None,
        });
        assert!(!Arc::ptr_eq(&first, &builder.tags()));
    }
}

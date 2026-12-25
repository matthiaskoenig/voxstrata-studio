//! The demos of Studio's page: studies of voxstrata's live inputs, which the page holds beside its
//! engine. Each opens as any other study does, with a form of its own first ([`lobule`]). Its inputs
//! are values of the study and of its scene, and a link names them (`docs/url.md`).

pub mod lobule;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use voxstrata_data::BoxFuture;
use voxstrata_doc::BrowserRun;
use voxstrata_doc::builder::{Source, StudyDoc};
use voxstrata_doc::command::{At, Command, Edit, Part};
use voxstrata_doc::lobule::LobuleRun;
use web_time::Instant;

use super::gather::{Entry, Room, Shelf, Unread, gather};
use super::memory::Files;
use crate::zip::Part as Bytes;

/// The study of the lobule demos among the live inputs. It has no end and no outputs.
const STUDY: &str = "demo.study.json";

/// What the study and the scene of a demo are called once it is open.
const NAMES: [&str; 2] = ["study.json", "scene.json"];

/// A demo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Demo {
    /// One lobule in the plane, in triangles.
    Lobule2d,
    /// A slab of one lobule 75 um high, in tetrahedra.
    Slab3d,
    /// A slab of one lobule 150 um high, in tetrahedra.
    Slab3d150,
}

impl Demo {
    /// Every demo, in the order they are listed.
    pub const ALL: [Demo; 3] = [Demo::Lobule2d, Demo::Slab3d, Demo::Slab3d150];

    /// Its name in a link (`scene=`).
    pub fn id(self) -> &'static str {
        match self {
            Demo::Lobule2d => "lobule2d",
            Demo::Slab3d => "slab3d",
            Demo::Slab3d150 => "slab3d150",
        }
    }

    /// The demo named `id` in a link.
    pub fn of(id: &str) -> Option<Demo> {
        Demo::ALL.into_iter().find(|demo| demo.id() == id.trim())
    }

    /// Its label in the choice of its form.
    pub fn label(self) -> &'static str {
        match self {
            Demo::Lobule2d => "2D",
            Demo::Slab3d => "3D 75 µm",
            Demo::Slab3d150 => "3D 150 µm",
        }
    }

    /// What its study is called.
    pub fn title(self) -> &'static str {
        match self {
            Demo::Lobule2d => "2D lobule",
            Demo::Slab3d => "3D slab 75 µm",
            Demo::Slab3d150 => "3D slab 150 µm",
        }
    }

    /// Whether its lobule is fixed, a slab of voxstrata's.
    pub fn is_slab(self) -> bool {
        self.scene_file().is_some()
    }

    /// Its scene among the live inputs; none: Studio writes it ([`scene`]).
    fn scene_file(self) -> Option<&'static str> {
        match self {
            Demo::Lobule2d => None,
            Demo::Slab3d => Some("slab_h75.scene.json"),
            Demo::Slab3d150 => Some("slab.scene.json"),
        }
    }

    /// What its form says of a slab: its size, and the memory its run takes.
    fn hint(self) -> Option<&'static str> {
        match self {
            Demo::Lobule2d => None,
            Demo::Slab3d => Some(
                "One lobule 75 µm high: 32,035 tetrahedra. Its run takes about 1.8 GiB of \
                 memory and a minute or two.",
            ),
            Demo::Slab3d150 => Some(
                "One lobule 150 µm high: 63,974 tetrahedra. Its run takes about 3.6 GiB of \
                 memory, which some phones and tablets refuse.",
            ),
        }
    }
}

impl Demo {
    /// What its form can change for a run that keeps less, in a sentence.
    pub(crate) fn less(self) -> &'static str {
        match self {
            Demo::Lobule2d => "Give a shorter duration, fewer rings or a coarser mesh.",
            Demo::Slab3d => "Give a shorter duration.",
            Demo::Slab3d150 => "Take the 75 µm slab, or give a shorter duration.",
        }
    }
}

/// The scene of `demo`: that of a `slab` as it was read, or the lobule in the plane.
pub fn scene(demo: Demo, slab: Option<Vec<u8>>) -> Vec<u8> {
    match slab {
        Some(slab) if demo.is_slab() => slab,
        _ => lobule::scene().to_string().into_bytes(),
    }
}

/// What the inputs `run` of a link change in the study of `demo` as it is read, and the end and the
/// output times of the run: a value for each, whether it is there yet or not. The lobule of a slab is
/// fixed.
pub fn commands(demo: Demo, run: &BrowserRun) -> Vec<Command> {
    let named = lobule::Input::ALL.into_iter().filter_map(|input| {
        let value = input.named(&run.lobule);
        match input {
            // (the study has no end of its own)
            lobule::Input::Minutes => Some(input.command(value.unwrap_or(input.default()))),
            _ if demo.is_slab() => None,
            _ => value.map(|value| input.command(value)),
        }
    });
    named.collect()
}

/// `edit` for the document `doc`: a value that is not there yet is added, with the objects it is in.
fn fitted_edit(doc: &StudyDoc, edit: Edit) -> Edit {
    let Edit::Set { mut at, mut value } = edit else {
        return edit;
    };
    while doc.get(&at).is_none() {
        let Some((outer, key)) = at.pointer.rsplit_once('/') else {
            break;
        };
        let outer = At::new(at.part, outer);
        if let Some(Value::Object(object)) = doc.get(&outer) {
            let index = object.len();
            return Edit::Insert { at, index, value };
        }
        // (what is there and holds no values is replaced by what does)
        value = serde_json::json!({ key: value });
        at = outer;
    }
    Edit::Set { at, value }
}

/// `command` for the document `doc` ([`fitted_edit`]).
fn fitted(doc: &StudyDoc, mut command: Command) -> Command {
    let is_there = |edit: &Edit| match edit {
        Edit::Set { at, .. } => doc.get(at).is_some(),
        _ => true,
    };
    if command.edits.iter().all(is_there) {
        return command;
    }
    // each edit finds the values as the one before it left them
    let mut after = doc.clone();
    for edit in &mut command.edits {
        *edit = fitted_edit(&after, edit.clone());
        let one = Command {
            label: String::new(),
            edits: vec![edit.clone()],
            merge: None,
        };
        // (one that is refused is refused as the command is done too, and told then)
        let _ = after.apply(one, Instant::now());
    }
    command
}

/// The document `doc` with the inputs `run` of a link, or why it takes them not.
fn with(mut doc: StudyDoc, demo: Demo, run: &BrowserRun) -> Result<StudyDoc, String> {
    for command in commands(demo, run) {
        let command = fitted(&doc, command);
        let done = doc.apply(command, Instant::now());
        done.map_err(|why| crate::open_form::sentence(&why.words(|at| super::named(&doc, at))))?;
    }
    Ok(doc)
}

/// The document as it is written, read again: nothing in it is changed or can be undone.
fn anew(doc: &StudyDoc) -> Result<StudyDoc, String> {
    let [study, scene] = [(Part::Study, 0), (Part::Scene, 1)].map(|(part, i)| Source {
        name: NAMES[i].to_owned(),
        bytes: doc.bytes(part),
    });
    StudyDoc::read(study, scene).map_err(|why| super::files::with_stop(&why.to_string()))
}

/// The live inputs as the folder of the study of a demo.
struct Folder {
    demo: Demo,
    live: Arc<dyn Shelf>,
}

impl Shelf for Folder {
    fn read<'a>(&'a self, path: &'a str, room: Room<'a>) -> BoxFuture<'a, Result<Bytes, Unread>> {
        let path = match path {
            "study.json" => STUDY,
            "scene.json" => match self.demo.scene_file() {
                Some(file) => file,
                None => return Box::pin(std::future::ready(Ok(scene(self.demo, None).into()))),
            },
            path => path,
        };
        Box::pin(async move {
            let read = self.live.read(path, room).await;
            read.map_err(|why| match why {
                Unread::Missing => {
                    let root = self.live.root().map_or("", |root| root.as_str());
                    Unread::Failed(format!("There is no file {root}{path}."))
                }
                why => why,
            })
        })
    }

    fn list<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>> {
        Box::pin(std::future::ready(Ok(None)))
    }
}

/// What a demo is opened with.
#[derive(Clone)]
pub(crate) struct Asked {
    pub(crate) demo: Demo,
    /// The inputs of its link.
    pub(crate) run: BrowserRun,
    /// The inputs an element's attributes named last.
    pub(crate) named: LobuleRun,
    /// The live inputs.
    pub(crate) live: Arc<dyn Shelf>,
}

/// A demo that was read.
#[derive(Clone, Debug)]
pub(crate) struct Read {
    /// Its study with the inputs of its link.
    pub(crate) doc: StudyDoc,
    pub(crate) files: Files,
    /// Its study without them.
    pub(crate) base: StudyDoc,
}

/// Reads the demo `asked`; or says why not, in a sentence.
pub(crate) async fn read(asked: &Asked) -> Result<Read, String> {
    let folder = Folder {
        demo: asked.demo,
        live: asked.live.clone(),
    };
    let (base, files) = gather(&folder, NAMES[0]).await?;
    let doc = anew(&with(base.clone(), asked.demo, &asked.run)?)?;
    Ok(Read { doc, files, base })
}

/// What the form of a demo asks of the window.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Wish {
    /// Another demo, with these inputs, where an element's attributes named those last.
    Open {
        demo: Demo,
        inputs: Box<LobuleRun>,
        named: Box<LobuleRun>,
    },
    /// The study is saved.
    Save,
}

/// What a study is known by as one of a demo.
pub(crate) struct OfDemo {
    pub(crate) demo: Demo,
    /// The study without the inputs of a link.
    base: StudyDoc,
    /// The inputs of the lobule in the plane, while a slab is open.
    kept: LobuleRun,
    /// The inputs an element's attributes named last.
    named: LobuleRun,
    /// Those they named while a run went: taken once it ends.
    waiting: Option<LobuleRun>,
    /// Whether a run goes: the inputs are held.
    pub(crate) is_held: bool,
    pub(crate) wish: Option<Wish>,
    /// Where the numbers of its form are, by the names of a link; for its tests.
    pub(crate) fields_at: Vec<(&'static str, egui::Rect)>,
    /// What a link holds of the study of a revision ([`OfDemo::link`]).
    link: RefCell<Option<(u64, LobuleRun, bool)>>,
}

/// Whether two values are the same, whole numbers written with a point or without.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a == b || a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            let is_in_b = |(key, a): (&String, &Value)| b.get(key).is_some_and(|b| same(a, b));
            a.len() == b.len() && a.iter().all(is_in_b)
        }
        _ => a == b,
    }
}

/// The inputs of a demo that are not in its study.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Kept {
    /// Those of the lobule in the plane, while a slab is open.
    kept: LobuleRun,
    /// Those an element's attributes named last.
    named: LobuleRun,
}

impl OfDemo {
    /// The study of `asked`, which was `read`.
    pub(crate) fn new(asked: &Asked, base: StudyDoc) -> OfDemo {
        OfDemo {
            demo: asked.demo,
            base,
            kept: asked.run.lobule.clone(),
            named: asked.named.clone(),
            waiting: None,
            is_held: false,
            wish: None,
            fields_at: Vec::new(),
            link: RefCell::default(),
        }
    }

    /// The same of a draft, which kept `base` and `inputs` ([`OfDemo::kept`]).
    pub(crate) fn restored(demo: Demo, base: StudyDoc, inputs: Kept) -> OfDemo {
        OfDemo {
            demo,
            base,
            kept: inputs.kept,
            named: inputs.named,
            waiting: None,
            is_held: false,
            wish: None,
            fields_at: Vec::new(),
            link: RefCell::default(),
        }
    }

    /// What a draft of it keeps beside the study: its inputs that are not in it, and the study
    /// without those of a link.
    pub(crate) fn kept(&self) -> (Kept, &StudyDoc) {
        let inputs = Kept {
            kept: self.kept.clone(),
            named: self.named.clone(),
        };
        (inputs, &self.base)
    }

    /// The inputs of `doc` that a link names, and whether they are all that `doc` differs in from the
    /// demo.
    pub(crate) fn link(&self, doc: &StudyDoc) -> (LobuleRun, bool) {
        let mut known = self.link.borrow_mut();
        if let Some((of, run, holds)) = &*known
            && *of == doc.revision()
        {
            return (run.clone(), *holds);
        }
        let mut lobule = LobuleRun::default();
        for input in lobule::Input::ALL {
            if input == lobule::Input::Minutes || !self.demo.is_slab() {
                input.name(&mut lobule, input.read(doc));
            }
        }
        let run = BrowserRun {
            lobule: lobule.clone(),
            ..BrowserRun::default()
        };
        let linked = with(self.base.clone(), self.demo, &run);
        let holds = linked.is_ok_and(|linked| {
            let mut parts = [Part::Study, Part::Scene].into_iter();
            parts.all(|part| same(linked.value(part), doc.value(part)))
        });
        *known = Some((doc.revision(), lobule.clone(), holds));
        (lobule, holds)
    }

    /// The inputs that go on to another demo: those of the lobule in the plane, and the duration.
    fn inputs(&self, doc: &StudyDoc) -> LobuleRun {
        let (now, _) = self.link(doc);
        match self.demo.is_slab() {
            true => LobuleRun {
                minutes: now.minutes,
                ..self.kept.clone()
            },
            false => now,
        }
    }
}

impl super::Builder {
    /// Where the numbers of the demo's form are, by the names of a link, for a page's tests.
    pub(crate) fn demo_fields_at(
        &self,
        css: &dyn Fn(egui::Rect) -> [f32; 4],
    ) -> BTreeMap<&'static str, [f32; 4]> {
        let fields = self.demo.iter().flat_map(|of| &of.fields_at);
        fields.map(|(name, at)| (*name, css(*at))).collect()
    }

    /// The demo it is, and what a link holds of it: the inputs, and whether they are all.
    pub(crate) fn demo_link(&self) -> Option<(Demo, LobuleRun, bool)> {
        let of = self.demo.as_ref()?;
        let (run, holds) = of.link(&self.doc);
        Some((of.demo, run, holds))
    }

    /// Takes the inputs `named` by the attributes of an element: those changed since it named them
    /// last, at once, or once the run that goes ended.
    pub(crate) fn take_inputs(&mut self, named: LobuleRun) {
        if let Some(of) = &mut self.demo {
            of.waiting = Some(named);
        }
        self.follow_inputs();
    }

    /// Notes whether a run goes, which holds the inputs; what waited for its end is taken.
    pub(crate) fn hold_inputs(&mut self, goes: bool) {
        if let Some(of) = &mut self.demo {
            of.is_held = goes;
        }
        self.follow_inputs();
    }

    fn follow_inputs(&mut self) {
        let Some(of) = self.demo.as_mut().filter(|of| !of.is_held) else {
            return;
        };
        let Some(named) = of.waiting.take() else {
            return;
        };
        let was = std::mem::replace(&mut of.named, named.clone());
        let is_slab = of.demo.is_slab();
        for input in lobule::Input::ALL {
            let is_shown = !is_slab || input == lobule::Input::Minutes;
            if is_shown && input.named(&was) != input.named(&named) {
                self.set_input(input, input.named(&named).unwrap_or(input.default()));
            }
        }
    }

    /// Gives `input` of the lobule the value `value`, as one step.
    fn set_input(&mut self, input: lobule::Input, value: f64) {
        self.edit(fitted(&self.doc, input.command(value)));
    }

    /// Where a narrow window shows the form of the demo, it shows the views from now on: there is a
    /// result.
    pub(crate) fn show_views(&mut self) {
        if self.tab == super::Tab::Form && self.demo_shows(&[]) {
            self.tab = super::Tab::Views;
        }
    }

    /// What its form asked of the window, once.
    pub(crate) fn take_wish(&mut self) -> Option<Wish> {
        self.demo.as_mut()?.wish.take()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn base() -> StudyDoc {
        let study = json!({
            "version": "study/1",
            "scene": "scene.json",
            "fields": [{"id": "S", "diffusion": 700}],
            "time": {"dt": 15},
        });
        let source = |name: &str, bytes| Source {
            name: name.into(),
            bytes,
        };
        let study = source("study.json", study.to_string().into_bytes());
        let scene = source("scene.json", scene(Demo::Lobule2d, None));
        StudyDoc::read(study, scene).unwrap()
    }

    #[test]
    fn a_value_that_is_gone_is_added_where_it_belongs() {
        let mut doc = base();
        for (gone, input) in [
            ("/mesh/lobule_radius_um", lobule::Input::Radius),
            ("/mesh/centre", lobule::Input::Central),
            ("/mesh", lobule::Input::Wall),
        ] {
            let command = Command {
                label: "Remove".into(),
                edits: vec![Edit::Remove {
                    at: At::new(Part::Scene, gone),
                }],
                merge: None,
            };
            doc.apply(command, Instant::now()).unwrap();
            assert_eq!(input.read(&doc), None, "{gone}");
            let command = fitted(&doc, input.command(12.0));
            doc.apply(command, Instant::now()).unwrap();
            assert_eq!(input.read(&doc), Some(12.0), "{gone}");
        }
    }

    /// Inputs that no link gives, as they are of a caller: never a list past what is filled in.
    #[test]
    fn inputs_out_of_bounds_make_a_study_that_is_bounded() {
        for minutes in [0, 1, u32::MAX] {
            let run = BrowserRun {
                lobule: LobuleRun {
                    radius_um: Some(f64::NAN),
                    wall_um: Some(f64::INFINITY),
                    minutes: Some(minutes),
                    ..LobuleRun::default()
                },
                ..BrowserRun::default()
            };
            let doc = with(base(), Demo::Lobule2d, &run).unwrap();
            let outputs = &doc.value(Part::Study)["time"]["outputs"];
            assert!(outputs.as_array().unwrap().len() <= 10_001);
        }
    }
}

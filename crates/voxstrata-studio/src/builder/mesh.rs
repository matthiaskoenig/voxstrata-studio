//! The mesh of the study's scene: which of the meshes kept it is, whether it is there, and what is
//! known of it. What makes a mesh is in `mesh_build.rs` and `app/running/meshing.rs`, how one is
//! drawn in `mesh_view.rs`.
//!
//! A mesh has a [`key`], of all it is made of and by: the scene, the content of the files that names,
//! and the [`Mesher`]. There is none before the simulator said its version. It is worked out away
//! from the window's thread, where the scene, or the size or the time of such a file, is another
//! one. A mesh stays in the view until another takes its place, and is out of date while its key is
//! not that of the scene; its tags are no facts then.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use egui::Context;
use serde_json::Value;
use sha2::{Digest, Sha256};
use voxstrata_doc::builder::{PathNotText, Role};
use voxstrata_doc::command::Part;

use super::mesh_view::MeshView;
use super::{Builder, Place};
use crate::reads::Reads;

/// What is said over the mesh of another scene than the one there is now.
pub(crate) const CHANGED: &str = "The scene changed: build the mesh again";

/// What is said over a mesh that another simulator made than there is now.
pub(crate) const OTHER_MESHER: &str = "The simulator is another one: build the mesh again";

/// What is said over a mesh while no simulator is found.
pub(crate) const NO_MESHER: &str = "No simulator is found: this mesh may be out of date";

/// The variable of the environment that names what meshes a volume, over what the scene names.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) const MESHER: &str = "VOXSTRATA_MESHER";

/// What makes a mesh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mesher {
    /// The version the simulator says.
    pub version: String,
    /// What `VOXSTRATA_MESHER` names in it, where that is set.
    pub named: Option<String>,
}

/// The key of the mesh of `scene`: 64 hexadecimal digits, a SHA-256 of all that the mesh depends
/// on. `files` are the places in the scene that name a file, each with the SHA-256 of its content.
///
/// The mesher `by` is a part of it, on purpose more than the plan of this store asked for (the scene
/// and its files): another version, or another mesher, makes another mesh of the same scene, and
/// that must not be found in place of the one asked for without a word.
///
/// The key depends neither on the order of the scene's entries nor on how a number is written, nor
/// on where the files are. The scene's maps are no part of a mesh, and so none of its key.
pub fn key(scene: &Value, files: &[(String, [u8; 32])], by: &Mesher) -> String {
    let mut scene = without_maps(scene);
    let mut hash = Sha256::new();
    hash.update(b"voxstrata mesh 2");
    text(&mut hash, b'v', &by.version);
    match &by.named {
        Some(named) => text(&mut hash, b'm', named),
        None => hash.update(b"-"),
    }
    for (pointer, content) in files {
        // (the content stands for the path)
        if let Some(path) = scene.pointer_mut(pointer) {
            *path = Value::Null;
        }
        text(&mut hash, b'f', pointer);
        hash.update(content);
    }
    canonical(&mut hash, &scene);
    hex(&hash.finalize())
}

/// `bytes` in hexadecimal digits.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `scene` without its maps.
pub(super) fn without_maps(scene: &Value) -> Value {
    let mut scene = scene.clone();
    if let Some(entries) = scene.as_object_mut() {
        entries.remove("maps");
    }
    scene
}

/// Adds a text of the kind `kind`, with its length: two in a row are never one.
fn text(hash: &mut Sha256, kind: u8, text: &str) {
    hash.update([kind]);
    hash.update((text.len() as u64).to_le_bytes());
    hash.update(text);
}

/// Adds `value` in the one form it has here.
fn canonical(hash: &mut Sha256, value: &Value) {
    match value {
        Value::Null => hash.update(b"0"),
        Value::Bool(value) => hash.update(if *value { b"t" } else { b"n" }),
        Value::String(value) => text(hash, b's', value),
        Value::Number(number) => {
            // (every whole number below that is one as f64 too)
            let whole = |x: &f64| x.fract() == 0.0 && x.abs() < 9_007_199_254_740_992.0;
            let written = match number.as_f64().filter(|_| number.is_f64()) {
                Some(x) if whole(&x) => (x as i64).to_string(),
                Some(x) => format!("{:016x}", x.to_bits()),
                None => number.to_string(),
            };
            let kind = if number.is_f64() && !number.as_f64().as_ref().is_some_and(whole) {
                b'x'
            } else {
                b'i'
            };
            text(hash, kind, &written);
        }
        Value::Array(items) => {
            hash.update(b"a");
            hash.update((items.len() as u64).to_le_bytes());
            items.iter().for_each(|item| canonical(hash, item));
        }
        Value::Object(entries) => {
            hash.update(b"o");
            hash.update((entries.len() as u64).to_le_bytes());
            let mut entries: Vec<_> = entries.iter().collect();
            entries.sort_unstable_by_key(|(name, _)| *name);
            for (name, value) in entries {
                text(hash, b'k', name);
                canonical(hash, value);
            }
        }
    }
}

/// A file, or the folder of a vessel set, that the scene makes its mesh of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    /// Where the scene names it.
    pub(crate) pointer: String,
    pub(crate) role: Role,
    pub(crate) path: PathBuf,
}

/// What a key is worked out of.
#[derive(Clone, Debug)]
#[cfg_attr(
    target_arch = "wasm32",
    expect(dead_code, reason = "a page builds no mesh")
)]
pub(crate) struct KeyOf {
    pub(crate) scene: Arc<Value>,
    pub(crate) files: Vec<Source>,
    pub(crate) by: Mesher,
}

/// The files as they were read for a key: the size and the time of each, and its content's hash.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Known {
    pub(crate) files: Vec<Source>,
    pub(crate) stamps: Vec<Stamp>,
    pub(crate) hashes: Vec<(String, [u8; 32])>,
}

/// The size of a file and when it was written.
pub(crate) type Stamp = (u64, Option<std::time::SystemTime>);

/// What was found of a scene.
#[cfg_attr(
    target_arch = "wasm32",
    expect(dead_code, reason = "a page builds no mesh")
)]
pub(crate) enum Looked {
    /// A file is another one than was read for the last key: that takes a while to read.
    Another,
    /// Its key, the files as they were read for it, and whether its mesh is kept.
    Key(String, Known, bool),
    /// Why it has none, as a sentence.
    Not(String),
}

/// The mesh in the view.
struct Shown {
    key: String,
    /// What made it.
    by: Mesher,
    mesh: Arc<MeshView>,
}

/// How the mesh of the scene is, for who builds it and who says so.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    target_arch = "wasm32",
    expect(dead_code, reason = "a page builds no mesh")
)]
pub(crate) enum MeshState {
    /// It is being found out.
    Looking,
    /// Its mesh is being read.
    Reading,
    /// It has no mesh yet, or none any more.
    None,
    /// Its mesh is there: what it consists of, and whether it is still in the folder of runs.
    Built { what: String, kept: bool },
    /// The mesh in the view is of the scene as it was.
    Old,
    /// It cannot have one: why.
    Not(String),
}

/// What is known of the mesh of the scene.
#[derive(Default)]
#[cfg_attr(
    target_arch = "wasm32",
    expect(dead_code, reason = "a page builds no mesh")
)]
pub(super) struct SceneMesh {
    /// The folder of runs, beside which meshes are kept.
    runs: Option<PathBuf>,
    /// What makes meshes now, or why nothing does; none: that is not known yet.
    by: Option<Result<Mesher, String>>,
    /// The revision that was looked at last, and what of it matters here.
    revision: Option<u64>,
    of: Option<KeyOf>,
    /// Why the scene has no key, where its paths lead nowhere.
    nowhere: Option<String>,
    /// Whether it is to be looked at again.
    due: bool,
    /// Whether that may read files that are others than before.
    thorough: bool,
    /// The number of what was asked for last. The jobs look at it.
    asked: Arc<AtomicU64>,
    looking: Reads<(u64, Looked)>,
    known: Option<Known>,
    /// The key of the scene, or why it has none; none while a file of it is read.
    key: Option<Result<String, String>>,
    /// Whether its mesh is in the store.
    kept: bool,
    reading: Reads<(String, Result<Option<MeshView>, String>)>,
    /// The key of the mesh being read, or that was read last.
    read: Option<String>,
    /// Why the mesh with this key was not read.
    refused: Option<(String, String)>,
    shown: Option<Shown>,
    /// Whether a mesh is being built for this scene, for what the view says.
    pub(super) building: bool,
}

impl Drop for SceneMesh {
    fn drop(&mut self) {
        // (what is still read is for nobody)
        self.asked.fetch_add(1, Ordering::Relaxed);
    }
}

impl SceneMesh {
    pub(super) fn settled(&self) -> bool {
        !self.due && self.looking.in_flight() == 0 && self.reading.in_flight() == 0
    }

    /// Whether the mesh in the view is that of the scene.
    fn current(&self) -> Option<&Shown> {
        let key = self.key.as_ref()?.as_ref().ok()?;
        self.shown.as_ref().filter(|shown| shown.key == *key)
    }
}

impl Builder {
    /// Whether the scene is one that is meshed.
    pub(crate) fn has_mesh(&self) -> bool {
        let format = self.doc.value(Part::Scene)["mesh"]["format"].as_str();
        let meshed = matches!(format, Some("gmsh" | "polygons" | "lobules" | "vessels"));
        meshed && !matches!(self.place, Place::Memory { .. })
    }

    /// Takes the folder of runs in which the meshes are kept.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn keep_meshes_in(&mut self, runs: Option<&PathBuf>) {
        if self.mesh.runs.as_ref() != runs {
            self.mesh.runs = runs.cloned();
            self.mesh.due = true;
        }
    }

    /// Takes what makes meshes now, or why nothing does; none while that is looked for. Without it
    /// no mesh has a key.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn mesh_with(&mut self, by: Option<Result<Mesher, String>>) {
        if self.mesh.by != by {
            self.mesh.by = by;
            self.mesh.due = true;
        }
    }

    /// Looks again whether the mesh is kept: something was done to the store.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn look_for_mesh(&mut self) {
        self.mesh.due = true;
        self.mesh.read = None;
    }

    /// Notes whether a mesh is being built for this study.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn mesh_is_built(&mut self, building: bool) {
        self.mesh.building = building;
    }

    /// How the mesh of the scene is.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn mesh_state(&self) -> MeshState {
        let part = &self.mesh;
        if let Some(shown) = part.current() {
            return MeshState::Built {
                what: shown.mesh.says(),
                kept: part.kept,
            };
        }
        match &part.key {
            None => MeshState::Looking,
            _ if part.reading.in_flight() > 0 => MeshState::Reading,
            Some(Err(why)) => MeshState::Not(why.clone()),
            Some(Ok(_)) if part.shown.is_some() => MeshState::Old,
            Some(Ok(_)) => MeshState::None,
        }
    }

    /// Whether what is known of the mesh is of the scene as it is now.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn mesh_is_looked_at(&self) -> bool {
        self.mesh.revision == Some(self.doc.revision())
            && !self.mesh.due
            && self.mesh.looking.in_flight() == 0
    }

    /// Why the mesh that is kept for the scene was not read.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn mesh_refused(&self) -> Option<&str> {
        let (key, why) = self.mesh.refused.as_ref()?;
        (self.mesh.key.as_ref() == Some(&Ok(key.clone()))).then_some(why)
    }

    /// The key of the scene, with what it is of; none while it has none.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn mesh_key(&self) -> Option<(String, KeyOf)> {
        let key = self.mesh.key.as_ref()?.as_ref().ok()?;
        Some((key.clone(), self.mesh.of.clone()?))
    }

    /// Whether the scene has the key `key` now.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn mesh_has_key(&self, key: &str) -> bool {
        matches!(&self.mesh.key, Some(Ok(now)) if now == key)
    }

    /// The scene as the mesher gets it: with absolute paths, and without its maps, which are no
    /// part of a mesh.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn scene_to_mesh(&self) -> Result<Value, PathNotText> {
        let folder = |part| self.folder_of(part).unwrap_or_default();
        let absolute = self
            .doc
            .absolute(&folder(Part::Study), &folder(Part::Scene));
        Ok(without_maps(&absolute?.1))
    }

    /// Takes in the mesh `made` with the key `key`, which was built for this study `by` that mesher.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    pub(crate) fn mesh_made(&mut self, key: String, by: Mesher, made: MeshView) {
        let part = &mut self.mesh;
        let is_current = part.key.as_ref() == Some(&Ok(key.clone()));
        // (the scene went on: what there is to see of it is of an earlier one too)
        if is_current || part.shown.is_none() {
            part.kept |= is_current;
            part.refused = None;
            part.read = Some(key.clone());
            part.shown = Some(Shown {
                key,
                by,
                mesh: Arc::new(made),
            });
        }
        part.due = true;
    }

    /// What is said over the view of its mesh.
    pub(crate) fn mesh_says(&self) -> Option<&'static str> {
        if let Some(said) = self.supplied_says() {
            return Some(said);
        }
        let part = &self.mesh;
        let shown = part.shown.as_ref()?;
        let old = part.key.is_some() && part.current().is_none();
        (old && part.reading.in_flight() == 0).then_some(match &part.by {
            Some(Err(_)) => NO_MESHER,
            Some(Ok(by)) if *by != shown.by => OTHER_MESHER,
            _ => CHANGED,
        })
    }

    /// Whether the mesh in the view is not that of the scene as it is now.
    pub(crate) fn mesh_is_old(&self) -> bool {
        match self.supplied_view() {
            Some((_, old)) => old,
            None => self.mesh.shown.is_some() && self.mesh.current().is_none(),
        }
    }

    /// Why there is no mesh to see yet, where one is on its way.
    pub(crate) fn mesh_comes(&self) -> Option<&'static str> {
        if !self.has_mesh() || self.mesh.shown.is_some() {
            None
        } else if self.mesh.building {
            Some("The mesh is being built.")
        } else if self.mesh.reading.in_flight() > 0 {
            Some("The mesh is being read.")
        } else {
            None
        }
    }

    /// The files the scene makes its mesh of; or why one of them is nowhere.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a page builds no mesh")
    )]
    fn mesh_sources(&self) -> Result<Vec<Source>, String> {
        let files = self.doc.side_files().into_iter();
        let files = files.filter(|file| {
            let role = matches!(file.role, Role::Mesh | Role::Polygons | Role::Vessels);
            role && file.at.part == Part::Scene
        });
        let files = files.map(|file| {
            let named = self.files.iter().find(|(of, _)| *of == file);
            let path = named.map(|(_, path)| path.clone());
            let path = path.ok_or(
                "Save the study first: the path of what its mesh is made of goes from its folder.",
            )?;
            Ok(Source {
                pointer: file.at.pointer,
                role: file.role,
                path,
            })
        });
        files.collect()
    }

    /// Takes what was found of the mesh and asks for what is out of date.
    pub(super) fn follow_mesh(&mut self, ctx: &Context) {
        self.look_at_mesh(ctx);
        self.follow_supplied(ctx);
        let supplied = self.supplied_view();
        let tags = match &supplied {
            Some((mesh, old)) => (!old).then(|| mesh.tags.clone()),
            None => self.mesh.current().map(|shown| shown.mesh.tags.clone()),
        };
        if tags != self.facts.mesh_tags {
            self.facts.mesh_tags = tags;
            self.facts_read += 1;
        }
        let shown = self.mesh.shown.as_ref().map(|shown| shown.mesh.clone());
        let old = self.mesh_is_old();
        self.drawing
            .set_mesh(supplied.or(shown.map(|mesh| (mesh, old))));
    }

    /// A page builds no meshes, and has no files to look at.
    #[cfg(target_arch = "wasm32")]
    fn look_at_mesh(&mut self, _ctx: &Context) {}

    #[cfg(not(target_arch = "wasm32"))]
    fn look_at_mesh(&mut self, ctx: &Context) {
        if !self.has_mesh() {
            if self.mesh.of.is_some() || self.mesh.shown.is_some() || self.mesh.nowhere.is_some() {
                let (runs, by) = (self.mesh.runs.take(), self.mesh.by.take());
                self.mesh = SceneMesh::default();
                (self.mesh.runs, self.mesh.by) = (runs, by);
            }
            self.mesh.due = false;
            self.mesh.revision = Some(self.doc.revision());
            return;
        }
        let by = match self.mesh.by.clone() {
            Some(Ok(by)) => by,
            unknown => {
                // (what was read of the files stays known)
                let part = &mut self.mesh;
                if part.of.take().is_some() {
                    part.asked.fetch_add(1, Ordering::Relaxed);
                }
                part.key = unknown.map(|by| Err(by.err().unwrap_or_default()));
                (part.nowhere, part.kept, part.due) = (None, false, false);
                part.revision = Some(self.doc.revision());
                return self.mesh.follow(ctx);
            }
        };
        // (the files named are those of this revision by now; a study that is saved elsewhere names
        // others with no edit)
        let files = self.mesh_sources();
        let revision = Some(self.doc.revision());
        let same_files = match (&self.mesh.of, &files) {
            (Some(of), Ok(files)) => of.files == *files,
            (None, Err(why)) => self.mesh.nowhere.as_ref() == Some(why),
            _ => false,
        };
        let same_mesher = self.mesh.of.as_ref().is_none_or(|of| of.by == by);
        if self.mesh.revision != revision || !same_files || !same_mesher {
            let scene = self.doc.value(Part::Scene);
            let part = &mut self.mesh;
            part.revision = revision;
            let same_scene = part.of.as_ref().is_some_and(|of| *of.scene == *scene);
            if !(same_files && same_mesher && (same_scene || files.is_err())) {
                part.asked.fetch_add(1, Ordering::Relaxed);
                match files {
                    Ok(files) => {
                        let scene = Arc::new(scene.clone());
                        part.of = Some(KeyOf { scene, files, by });
                        part.nowhere = None;
                        part.due = true;
                    }
                    Err(why) => {
                        part.of = None;
                        part.key = Some(Err(why.clone()));
                        part.nowhere = Some(why);
                    }
                }
            }
        }
        // (another program may have changed a file, and another window built the mesh)
        let returned = |e: &egui::Event| matches!(e, egui::Event::WindowFocused(true));
        let returned = ctx.input(|i| i.events.iter().any(returned));
        self.mesh.due |= returned;
        self.mesh.follow(ctx);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl SceneMesh {
    fn follow(&mut self, ctx: &Context) {
        use super::mesh_store::{look, open};
        let now = self.asked.load(Ordering::Relaxed);
        for (asked, looked) in self.looking.take() {
            if asked != now {
                continue;
            }
            match looked {
                Looked::Another => {
                    self.key = None;
                    self.known = None;
                    (self.due, self.thorough) = (true, true);
                }
                Looked::Key(key, known, kept) => {
                    self.key = Some(Ok(key));
                    self.known = Some(known);
                    self.kept = kept;
                }
                Looked::Not(why) => {
                    self.key = Some(Err(why));
                    self.kept = false;
                }
            }
        }
        if let Some(why) = self.looking.panics().pop() {
            let why = format!("Studio failed while it looked at the files of the mesh: {why}.");
            self.key = Some(Err(why));
        }
        if self.due && self.looking.in_flight() == 0 {
            self.due = false;
            if let Some(of) = self.of.clone() {
                let known = self.known.clone().filter(|known| known.files == of.files);
                let thorough = std::mem::take(&mut self.thorough) || known.is_none();
                // (files that are others now have no key until they are read)
                if known.is_none() && self.known.take().is_some() {
                    self.key = None;
                }
                let (runs, asked) = (self.runs.clone(), self.asked.clone());
                self.looking.spawn_waking(ctx, async move {
                    let go_on = || asked.load(Ordering::Relaxed) == now;
                    let looked = look(&of, known.as_ref(), runs.as_deref(), thorough, &go_on);
                    (now, looked)
                });
            }
        }
        // the mesh itself
        for (key, read) in self.reading.take() {
            let is_current = self.key.as_ref() == Some(&Ok(key.clone()));
            if !is_current || matches!(read, Ok(None)) {
                // (it is read when it is asked for again)
                self.read = None;
            }
            match read {
                Ok(Some(mesh)) if is_current => {
                    let mesh = Arc::new(mesh);
                    self.refused = None;
                    if let Some(by) = self.of.as_ref().map(|of| of.by.clone()) {
                        self.shown = Some(Shown { key, by, mesh });
                    }
                }
                // (it went meanwhile)
                Ok(None) if is_current => self.kept = false,
                Ok(_) => {}
                Err(why) => {
                    self.kept &= !is_current;
                    self.refused = Some((key, why));
                }
            }
        }
        if let Some(why) = self.reading.panics().pop()
            && let Some(key) = self.read.clone()
        {
            let why = format!("Studio failed while it read the mesh: {why}.");
            self.refused = Some((key, why));
        }
        if self.kept
            && self.current().is_none()
            && self.reading.in_flight() == 0
            && let (Some(Ok(key)), Some(runs)) = (&self.key, &self.runs)
            && self.read.as_ref() != Some(key)
        {
            self.read = Some(key.clone());
            let key = key.clone();
            let dir = super::mesh_store::folder(runs, &key);
            self.reading.spawn_waking(ctx, async move {
                let read = open(&dir).await;
                (key, read)
            });
        }
    }
}

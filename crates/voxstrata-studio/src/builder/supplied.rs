//! The `mesh.json` of a scene in a page, which meshes nothing itself: the user has the simulator make
//! it elsewhere and gives it to the page. It is of the scene as that was then: once another one is
//! edited out of it, it is asked for again.
//!
//! It is read in the page's worker, as it takes a good part of a second where it is large. The draft
//! of the study and the archive it is saved in have it beside the study with the scene it was given
//! for ([`MESH`], [`SCENE`]), so what opens again knows whether it is of the scene there is. Both
//! came with a study that anyone may have written: each has a limit of its own, and both are read
//! in the worker.

use std::sync::Arc;

use egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use voxstrata_doc::builder::facts::FileFact;
use voxstrata_doc::builder::{Role, StudyDoc};
use voxstrata_doc::command::Part;
use voxstrata_io::mesh_json;

use super::files::{MAX_SCENE, larger};
use super::memory::{Files, folder_of, join};
use super::mesh_view::MeshView;
use super::{Builder, Place};
use crate::bridge::{decode, encode};
use crate::mesh_worker::{AskFn, FromMesh, ToMesh};
use crate::reads::Reads;
use crate::zip::Part as Bytes;

/// The most bytes of a mesh a page takes: the page and the engine each hold all of it, in the 4 GB
/// they have at most.
pub const MAX_MESH_HELD: u64 = 64 << 20;

/// Where the mesh is among the files of its study, from the folder of that, and the scene that it
/// was given for.
pub(crate) const MESH: &str = "supplied-mesh/mesh.json";
pub(crate) const SCENE: &str = "supplied-mesh/scene.json";

/// What is said over the mesh of another scene than the one there is now.
const CHANGED: &str = "The scene changed: supply its mesh.json again";

/// A mesh that was given.
struct Mesh {
    file: File,
    mesh: Arc<MeshView>,
    /// Another one for each that was given.
    number: u64,
}

/// A file that is given as a mesh.
#[derive(Clone)]
struct File {
    /// The scene it is given for ([`plain`]). One that came with the study is as it came until it is
    /// read.
    of: Bytes,
    name: String,
    bytes: Bytes,
    /// Whether an archive has it.
    is_saved: bool,
}

/// What a file that was read held: the mesh and the scene it is of ([`plain`]).
#[derive(Serialize, Deserialize)]
struct Made {
    mesh: MeshView,
    #[serde(with = "crate::bridge::whole")]
    of: Bytes,
}

/// Why a file is not used: what is wrong with it, or that the scene it was given for does not read.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
enum Unfit {
    Mesh(String),
    Scene,
}

type Read = (File, Result<Made, Unfit>);

/// Whether a page does not mesh the scene of `doc` itself.
pub(super) fn is_meshed_elsewhere(doc: &StudyDoc) -> bool {
    let format = doc.value(Part::Scene)["mesh"]["format"].as_str();
    matches!(format, Some("gmsh" | "polygons" | "vessels"))
}

/// Why the file `name` is not taken: it is too large.
pub fn too_large(name: &str) -> String {
    format!("{name} is {}.", larger(MAX_MESH_HELD, "a mesh in a page"))
}

/// Why a mesh is not used whose scene is not: `why` follows a colon.
fn without_scene(why: &str) -> String {
    format!("mesh.json is not used, as its {SCENE} is not: {why}.")
}

/// `scene` without its maps, as bytes that are the same for the same scene, however it is written.
fn plain(mut scene: Value) -> Bytes {
    if let Some(entries) = scene.as_object_mut() {
        entries.remove("maps");
    }
    scene.sort_all_objects();
    serde_json::to_vec(&scene).unwrap_or_default().into()
}

/// The mesh in `bytes`, for the scene `of`.
async fn read(bytes: &[u8], of: &[u8]) -> Result<Made, Unfit> {
    let scene: Value = serde_json::from_slice(of).map_err(|_| Unfit::Scene)?;
    if !scene.is_object() {
        return Err(Unfit::Scene);
    }
    let dimension = scene["dimension"].as_u64().unwrap_or_default();
    let of = plain(scene);
    let mesh = mesh_json::read_to_run(bytes, dimension);
    let mesh = mesh.map_err(|why| Unfit::Mesh(why.to_string()))?;
    let mesh = MeshView::new(&mesh).await.map_err(Unfit::Mesh)?;
    Ok(Made { mesh, of })
}

/// What the page's worker answers: the mesh in `bytes`, for the scene `of`, as [`asked`] reads it.
pub async fn answer(bytes: &[u8], of: &[u8]) -> Arc<[u8]> {
    encode(&Answer(read(bytes, of).await)).into()
}

#[derive(Serialize, Deserialize)]
struct Answer(Result<Made, Unfit>);

/// The mesh in `bytes`, for the scene `of`, as `worker` reads it; here, where it is gone: the page
/// is held up then, and has said that its worker is gone where it checks the study.
async fn asked(worker: Option<AskFn>, bytes: &Bytes, of: &Bytes) -> Result<Made, Unfit> {
    if let Some(worker) = worker {
        let ask = ToMesh::Supplied {
            bytes: bytes.clone(),
            of: of.clone(),
        };
        let answered = worker(encode(&ask)).await;
        if let Ok(FromMesh::Supplied(answer)) = answered.and_then(|bytes| decode(&bytes))
            && let Ok(Answer(made)) = decode(&answer)
        {
            return made;
        }
    }
    read(bytes, of).await
}

/// The worker that reads a mesh; none where a thread does.
fn worker() -> Option<AskFn> {
    #[cfg(target_arch = "wasm32")]
    return crate::mesh_worker::mesh_link();
    #[cfg(not(target_arch = "wasm32"))]
    None
}

/// The mesh that was given for the scene.
#[derive(Default)]
pub(super) struct Supplied {
    held: Option<Mesh>,
    /// One that came with the study, until it is read; and whether that goes on.
    came: Option<File>,
    came_reads: bool,
    reading: Reads<Read>,
    /// Why the last file that was chosen is not used.
    refused: Option<String>,
    /// The revision that was looked at last, and whether the mesh is of its scene.
    of: Option<u64>,
    is_current: bool,
}

/// How the `mesh.json` of the scene is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SupplyState {
    /// None was given.
    None,
    Reading,
    /// It is there: the name of the file, and what the mesh consists of.
    Here(String, String),
    /// The one there is was given for the scene as it was.
    Old,
}

impl Supplied {
    /// The mesh among `files` of a study, where it was saved or kept with one; or why it is not
    /// used. Nothing is read of it yet.
    pub(super) fn of(files: &Files) -> Supplied {
        let at = |path| join(folder_of(files.study()), path);
        let held = |path, most| match (files.refused(&at(path)), files.get(&at(path))) {
            (Some(why), _) => Err(Some(why.to_owned())),
            (None, None) => Err(None),
            // (a draft is held whole, and the study may name the file as another of its own)
            (None, Some(bytes)) if bytes.len() as u64 > most => {
                let what = if path == MESH {
                    "a mesh in a page"
                } else {
                    "a scene"
                };
                Err(Some(format!("it is {}", larger(most, what))))
            }
            (None, Some(bytes)) => Ok(bytes.clone()),
        };
        let (came, refused) = match (held(MESH, MAX_MESH_HELD), held(SCENE, MAX_SCENE)) {
            (Err(why), _) => (
                None,
                why.map(|why| format!("mesh.json is not used: {why}.")),
            ),
            (Ok(_), Err(why)) => {
                let why = why.unwrap_or_else(|| "it is not there".into());
                (None, Some(without_scene(&why)))
            }
            (Ok(bytes), Ok(of)) => {
                let file = File {
                    of,
                    name: "mesh.json".into(),
                    bytes,
                    is_saved: true,
                };
                (Some(file), None)
            }
        };
        Supplied {
            came,
            refused,
            ..Supplied::default()
        }
    }

    pub(super) fn settled(&self) -> bool {
        self.reading.in_flight() == 0 && self.came.is_none()
    }

    /// Reads `file`.
    fn read(&mut self, ctx: &Context, file: File) {
        let ctx = ctx.clone();
        self.reading.spawn(async move {
            let made = asked(worker(), &file.bytes, &file.of).await;
            ctx.request_repaint();
            (file, made)
        });
    }

    fn current(&self) -> Option<&Mesh> {
        self.held.as_ref().filter(|_| self.is_current)
    }
}

impl Builder {
    /// Whether the scene is meshed elsewhere, and the study is in a page.
    pub(crate) fn needs_mesh_json(&self) -> bool {
        matches!(self.place, Place::Memory { .. }) && is_meshed_elsewhere(&self.doc)
    }

    /// `text` of a scene without its mesh as it holds here: a page builds none.
    pub(crate) fn without_mesh(&self, text: &str) -> String {
        const BUILD: &str = "Build the mesh to see";
        if !matches!(self.place, Place::Memory { .. }) {
            text.to_owned()
        } else if self.needs_mesh_json() {
            text.replace(BUILD, "Supply its mesh.json to see")
        } else {
            // (lobules in 3D, which the engine meshes as it runs)
            text.replace(
                &format!("{BUILD} them"),
                "They are seen once the study runs",
            )
        }
    }

    /// The `mesh.json` of the scene as it is now, where it was given.
    pub(crate) fn mesh_json(&self) -> Option<&Bytes> {
        self.supplied.current().map(|mesh| &mesh.file.bytes)
    }

    /// The file of the mesh there is for a scene of this kind, whether or not that is the scene as
    /// it is now. One that came with the study is there before it is read.
    fn mesh_file(&self) -> Option<&File> {
        let part = &self.supplied;
        let held = part.held.as_ref().map(|mesh| &mesh.file);
        let file = part.came.as_ref().or(held);
        file.filter(|_| self.needs_mesh_json())
    }

    /// The number of the mesh there is, 0 where there is none, or it is not read yet.
    pub(crate) fn mesh_number(&self) -> u64 {
        let held = self.supplied.held.as_ref();
        let held = held.filter(|_| self.needs_mesh_json());
        held.map_or(0, |mesh| mesh.number)
    }

    /// Whether the mesh is in no archive.
    pub(super) fn mesh_unsaved(&self) -> bool {
        self.mesh_file().is_some_and(|file| !file.is_saved)
    }

    /// Notes that the mesh of the number `number` is in an archive.
    pub(super) fn mesh_saved(&mut self, number: u64) {
        let held = self.supplied.held.as_mut();
        if let Some(mesh) = held.filter(|mesh| mesh.number == number) {
            mesh.file.is_saved = true;
        }
    }

    /// Notes that what came with the study came of a draft: no archive has it.
    pub(crate) fn mesh_from_draft(&mut self) {
        if let Some(came) = &mut self.supplied.came {
            came.is_saved = false;
        }
    }

    /// Whether `path` is where a study at `study` has the mesh that was supplied, or its scene.
    pub(super) fn is_of_mesh(study: &str, path: &str) -> bool {
        [MESH, SCENE]
            .iter()
            .any(|name| join(folder_of(study), name) == path)
    }

    /// The mesh there is and the scene it was given for, by their paths beside a study at `study`.
    pub(super) fn mesh_files(&self, study: &str) -> Vec<(String, Bytes)> {
        let Some(file) = self.mesh_file() else {
            return Vec::new();
        };
        let at = |path| join(folder_of(study), path);
        vec![(at(MESH), file.bytes.clone()), (at(SCENE), file.of.clone())]
    }

    /// How that is.
    pub(crate) fn supply_state(&self) -> SupplyState {
        let part = &self.supplied;
        match (&part.held, part.current()) {
            _ if !part.settled() => SupplyState::Reading,
            (_, Some(mesh)) => SupplyState::Here(mesh.file.name.clone(), mesh.mesh.says()),
            (Some(_), None) => SupplyState::Old,
            (None, None) => SupplyState::None,
        }
    }

    /// Why the file chosen last is not used.
    pub(crate) fn supply_refused(&self) -> Option<&str> {
        self.supplied.refused.as_deref()
    }

    /// Notes why no file came.
    pub(crate) fn supply_failed(&mut self, why: String) {
        self.supplied.refused = Some(why);
    }

    /// Takes the file `name` of `bytes` as the mesh of the scene, once it is read.
    pub(crate) fn supply_mesh(&mut self, ctx: &Context, name: String, bytes: Vec<u8>) {
        let part = &mut self.supplied;
        part.refused = None;
        part.came = None;
        if bytes.len() as u64 > MAX_MESH_HELD {
            part.refused = Some(too_large(&name));
            return;
        }
        let file = File {
            of: plain(self.doc.value(Part::Scene).clone()),
            name,
            bytes: bytes.into(),
            is_saved: false,
        };
        part.read(ctx, file);
    }

    /// Takes in what was read, and sees whether what there is is of the scene as it is now; the mesh
    /// in the view and whether it is old.
    pub(super) fn follow_supplied(&mut self, ctx: &Context) {
        let is_wanted = self.needs_mesh_json();
        let part = &mut self.supplied;
        let was = part.is_current;
        if let Some(came) = part.came.clone().filter(|_| !part.came_reads) {
            part.came_reads = true;
            part.read(ctx, came);
        }
        for (mut file, made) in part.reading.take() {
            part.came = None;
            match made {
                Ok(Made { mesh, of }) => {
                    file.of = of;
                    part.held = Some(Mesh {
                        file,
                        number: mesh.number,
                        mesh: Arc::new(mesh),
                    });
                    part.of = None;
                }
                Err(Unfit::Mesh(why)) => {
                    part.refused = Some(format!("{} is not used. {why}", file.name));
                }
                Err(Unfit::Scene) => {
                    part.refused = Some(without_scene("it is not the JSON of a scene"));
                }
            }
        }
        if let Some(why) = part.reading.panics().pop() {
            part.came = None;
            part.refused = Some(format!("Studio failed while it read the mesh: {why}."));
        }
        if part.of != Some(self.doc.revision()) {
            part.of = Some(self.doc.revision());
            let scene = self.doc.value(Part::Scene);
            let held = part.held.as_ref().filter(|_| is_wanted);
            part.is_current = held.is_some_and(|mesh| mesh.file.of == plain(scene.clone()));
        }
        if part.is_current != was {
            // (what it is made of is not needed any more, or is again)
            self.look_due = true;
        }
    }

    /// The mesh that was given, where there is one for a scene of this kind, and whether that is not
    /// the scene there is now.
    pub(super) fn supplied_view(&self) -> Option<(Arc<MeshView>, bool)> {
        let held = self.supplied.held.as_ref()?;
        let is_wanted = self.needs_mesh_json();
        is_wanted.then(|| (held.mesh.clone(), !self.supplied.is_current))
    }

    /// What is said over a mesh that was given for the scene as it was.
    pub(super) fn supplied_says(&self) -> Option<&'static str> {
        self.supplied_view()
            .filter(|(_, old)| *old)
            .map(|_| CHANGED)
    }

    /// Puts what the mesh is made of among the files that are there, where the mesh is: the engine
    /// gets that alone.
    pub(super) fn know_supplied(
        &self,
        files: &mut std::collections::BTreeMap<voxstrata_doc::command::At, FileFact>,
    ) {
        if self.supplied.current().is_none() {
            return;
        }
        for (file, _) in &self.files {
            let of_mesh = matches!(file.role, Role::Mesh | Role::Polygons | Role::Vessels);
            if of_mesh && file.at.part == Part::Scene {
                files.insert(file.at.clone(), FileFact::Found);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::mesh_worker::Answered;

    /// Two triangles between the walls `portal` and `vein`.
    const SQUARE: &[u8] = br#"{"tags": [{"name": "portal", "value": 1, "dim": 1},
        {"name": "vein", "value": 2, "dim": 1}, {"name": "tissue", "value": 1, "dim": 2}],
        "vertices": [[0, 0], [100, 0], [0, 100], [100, 100]],
        "triangles": [[0, 1, 3], [0, 3, 2]], "triangle_tags": [2, 2],
        "edges": [[0, 2], [1, 3]], "edge_tags": [0, 1]}"#;

    static ASKED: AtomicU32 = AtomicU32::new(0);

    fn worker(request: Vec<u8>) -> Answered {
        ASKED.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            let Ok(ToMesh::Supplied { bytes, of }) = decode(&request) else {
                return Err("another message".into());
            };
            Ok(encode(&FromMesh::Supplied(answer(&bytes, &of).await)))
        })
    }

    fn gone(_: Vec<u8>) -> Answered {
        Box::pin(std::future::ready(Err("it is gone".into())))
    }

    fn garbled(_: Vec<u8>) -> Answered {
        Box::pin(std::future::ready(Ok(vec![255; 9])))
    }

    #[test]
    fn a_mesh_crosses_from_the_worker_as_it_is_drawn() {
        let bytes = Bytes::from(SQUARE);
        let reads = |worker, scene: &str| {
            let made = pollster::block_on(asked(worker, &bytes, &scene.as_bytes().into()));
            made.map(|made| (made.mesh, made.of))
        };
        let flat = r#"{"maps": [], "mesh": {"b": 1.0, "a": 2}, "dimension": 2}"#;
        let (here, of) = reads(None, flat).unwrap();
        // (the order of what is written does not make another scene, nor do its maps)
        assert_eq!(&*of, br#"{"dimension":2,"mesh":{"a":2,"b":1.0}}"#);
        assert_eq!(plain(serde_json::from_slice(&of).unwrap()), of);
        // (one that is gone, or answers what does not read, leaves it to the page)
        for of in [worker as AskFn, gone, garbled] {
            let there = reads(Some(of), flat).unwrap().0;
            assert_ne!(there.number, here.number, "each mesh has a number");
            assert_eq!(there.geometry, here.geometry);
            assert_eq!((&there.tags, &there.lines), (&here.tags, &here.lines));
            assert_eq!(there.says(), here.says());
        }
        assert_eq!(ASKED.load(Ordering::SeqCst), 1);
        let refused = |worker, scene: &str| reads(worker, scene).err().unwrap();
        let space = r#"{"dimension": 3}"#;
        let why = refused(Some(worker), space);
        assert!(
            matches!(&why, Unfit::Mesh(why) if why.contains("a mesh in 2D")),
            "{why:?}"
        );
        assert_eq!(why, refused(None, space));
        assert_eq!(refused(Some(worker), "[]"), Unfit::Scene);
        assert_eq!(refused(None, ""), Unfit::Scene);
    }
}

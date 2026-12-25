//! The `mesh.json` of a scene in a page, which meshes nothing itself: the user has the simulator make
//! it elsewhere and gives it to the page. It is of the scene as that was then: once another one is
//! edited out of it, it is asked for again.
//!
//! It is read in the page's worker, as it takes a good part of a second where it is large. The draft
//! of the study and the archive it is saved in have it beside the study with the scene it was given
//! for ([`MESH`], [`SCENE`]), so what opens again knows whether it is of the scene there is.

use std::sync::Arc;

use egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use voxstrata_doc::builder::Role;
use voxstrata_doc::builder::facts::FileFact;
use voxstrata_doc::command::Part;
use voxstrata_io::mesh_json;

use super::files::larger;
use super::memory::{Files, folder_of, join};
use super::mesh::without_maps;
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
    /// The scene it is given for, without its maps.
    of: Value,
    name: String,
    bytes: Bytes,
    /// Whether an archive has it.
    is_saved: bool,
}

/// What a file that was read held: the mesh, or why it is none.
type Read = (File, Result<MeshView, String>);

/// Why the file `name` is not taken: it is too large.
pub fn too_large(name: &str) -> String {
    format!("{name} is {}.", larger(MAX_MESH_HELD, "a mesh in a page"))
}

/// The mesh in `bytes`, for a scene of `dimension`.
async fn read(bytes: &[u8], dimension: u64) -> Result<MeshView, String> {
    let mesh = mesh_json::read_to_run(bytes, dimension).map_err(|why| why.to_string())?;
    MeshView::new(&mesh).await
}

/// What the page's worker answers: the mesh, as [`asked`] reads it.
pub async fn answer(bytes: &[u8], dimension: u64) -> Arc<[u8]> {
    encode(&Answer(read(bytes, dimension).await)).into()
}

#[derive(Serialize, Deserialize)]
struct Answer(Result<MeshView, String>);

/// The mesh in `bytes` as `worker` reads it; here, where it is gone: the page is held up then, and
/// has said that its worker is gone where it checks the study.
async fn asked(worker: Option<AskFn>, bytes: &Bytes, dimension: u64) -> Result<MeshView, String> {
    if let Some(worker) = worker {
        let ask = ToMesh::Supplied {
            bytes: bytes.clone(),
            dimension,
        };
        let answered = worker(encode(&ask)).await;
        if let Ok(FromMesh::Supplied(answer)) = answered.and_then(|bytes| decode(&bytes))
            && let Ok(Answer(made)) = decode(&answer)
        {
            return made;
        }
    }
    read(bytes, dimension).await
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
    /// The mesh among `files` of a study, where it was saved or kept with one.
    pub(super) fn of(files: &Files) -> Supplied {
        let at = |path| join(folder_of(files.study()), path);
        let scene = files.get(&at(SCENE));
        let scene = scene.and_then(|bytes| serde_json::from_slice(bytes).ok());
        let refused = files.refused(&at(MESH));
        let refused = refused.map(|why| format!("mesh.json is not used: {why}."));
        let bytes = files.get(&at(MESH));
        let is_large = bytes.is_some_and(|bytes| bytes.len() as u64 > MAX_MESH_HELD);
        let file = bytes
            .filter(|_| !is_large)
            .zip(scene)
            .map(|(bytes, of)| File {
                of,
                name: "mesh.json".into(),
                bytes: bytes.clone(),
                is_saved: true,
            });
        Supplied {
            came: file,
            refused: refused.or_else(|| is_large.then(|| too_large("mesh.json"))),
            ..Supplied::default()
        }
    }

    pub(super) fn settled(&self) -> bool {
        self.reading.in_flight() == 0 && self.came.is_none()
    }

    /// Reads `file`.
    fn read(&mut self, ctx: &Context, file: File) {
        let ctx = ctx.clone();
        let dimension = file.of["dimension"].as_u64().unwrap_or_default();
        self.reading.spawn(async move {
            let made = asked(worker(), &file.bytes, dimension).await;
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
        let format = self.doc.value(Part::Scene)["mesh"]["format"].as_str();
        matches!(self.place, Place::Memory { .. })
            && matches!(format, Some("gmsh" | "polygons" | "vessels"))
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
        let scene = serde_json::to_vec(&file.of).unwrap_or_default();
        let at = |path| join(folder_of(study), path);
        vec![(at(MESH), file.bytes.clone()), (at(SCENE), scene.into())]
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
            of: without_maps(self.doc.value(Part::Scene)),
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
        for (file, made) in part.reading.take() {
            part.came = None;
            match made {
                Ok(mesh) => {
                    part.held = Some(Mesh {
                        file,
                        number: mesh.number,
                        mesh: Arc::new(mesh),
                    });
                    part.of = None;
                }
                Err(why) => part.refused = Some(format!("{} is not used. {why}", file.name)),
            }
        }
        if let Some(why) = part.reading.panics().pop() {
            part.came = None;
            part.refused = Some(format!("Studio failed while it read the mesh: {why}."));
        }
        if part.of != Some(self.doc.revision()) {
            part.of = Some(self.doc.revision());
            let scene = self.doc.value(Part::Scene);
            let is_of = |mesh: &Mesh| is_wanted && mesh.file.of == without_maps(scene);
            part.is_current = part.held.as_ref().is_some_and(is_of);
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
            let Ok(ToMesh::Supplied { bytes, dimension }) = decode(&request) else {
                return Err("another message".into());
            };
            Ok(encode(&FromMesh::Supplied(answer(&bytes, dimension).await)))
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
        let reads = |worker, dimension| pollster::block_on(asked(worker, &bytes, dimension));
        let here = reads(None, 2).unwrap();
        // (one that is gone, or answers what does not read, leaves it to the page)
        for of in [worker as AskFn, gone, garbled] {
            let there = reads(Some(of), 2).unwrap();
            assert_ne!(there.number, here.number, "each mesh has a number");
            assert_eq!(there.geometry, here.geometry);
            assert_eq!((&there.tags, &there.lines), (&here.tags, &here.lines));
            assert_eq!(there.says(), here.says());
        }
        assert_eq!(ASKED.load(Ordering::SeqCst), 1);
        let why = reads(Some(worker), 3).err().unwrap();
        assert!(why.contains("a mesh in 2D"), "{why}");
        assert_eq!(why, reads(None, 3).err().unwrap());
    }
}

//! The `mesh.json` of a scene in a page, which meshes nothing itself: the user has the simulator make
//! it elsewhere and gives it to the page. It is of the scene as that was then: once another one is
//! edited out of it, it is asked for again.

use std::sync::Arc;

use egui::Context;
use serde_json::Value;
use voxstrata_doc::builder::Role;
use voxstrata_doc::builder::facts::FileFact;
use voxstrata_doc::command::Part;
use voxstrata_io::mesh_json;

use super::files::larger;
use super::mesh::without_maps;
use super::mesh_view::MeshView;
use super::{Builder, Place};
use crate::reads::Reads;
use crate::zip::Part as Bytes;

/// The most bytes of a mesh a page takes: it is read between two of its pictures, and the engine
/// holds all of it in the 4 GB it has at most.
pub(crate) const MAX_MESH_HELD: u64 = 64 << 20;

/// What is said over the mesh of another scene than the one there is now.
const CHANGED: &str = "The scene changed: supply its mesh.json again";

/// A mesh that was given.
struct Mesh {
    /// The scene it was given for, without its maps.
    of: Value,
    name: String,
    bytes: Bytes,
    mesh: Arc<MeshView>,
}

/// What a file that was read held: the scene it was given for, its name and its bytes, and the mesh
/// or why it is none.
type Read = (Value, String, Bytes, Result<MeshView, String>);

/// The mesh that was given for the scene.
#[derive(Default)]
pub(super) struct Supplied {
    held: Option<Mesh>,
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
    pub(super) fn settled(&self) -> bool {
        self.reading.in_flight() == 0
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
        self.supplied.current().map(|mesh| &mesh.bytes)
    }

    /// How that is.
    pub(crate) fn supply_state(&self) -> SupplyState {
        let part = &self.supplied;
        match (&part.held, part.current()) {
            _ if part.reading.in_flight() > 0 => SupplyState::Reading,
            (_, Some(mesh)) => SupplyState::Here(mesh.name.clone(), mesh.mesh.says()),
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
        if bytes.len() as u64 > MAX_MESH_HELD {
            let what = "a mesh in a page";
            part.refused = Some(format!("{name} is {}.", larger(MAX_MESH_HELD, what)));
            return;
        }
        let of = without_maps(self.doc.value(Part::Scene));
        let (bytes, ctx) = (Bytes::from(bytes), ctx.clone());
        part.reading.spawn(async move {
            let made = match mesh_json::read(&bytes) {
                Ok(mesh) => MeshView::new(&mesh).await,
                Err(why) => Err(why.to_string()),
            };
            ctx.request_repaint();
            (of, name, bytes, made)
        });
    }

    /// Takes in what was read, and sees whether what there is is of the scene as it is now; the mesh
    /// in the view and whether it is old.
    pub(super) fn follow_supplied(&mut self) {
        let is_wanted = self.needs_mesh_json();
        let part = &mut self.supplied;
        let was = part.is_current;
        for (of, name, bytes, made) in part.reading.take() {
            match made {
                Ok(mesh) => {
                    let mesh = Arc::new(mesh);
                    part.held = Some(Mesh {
                        of,
                        name,
                        bytes,
                        mesh,
                    });
                    part.of = None;
                }
                Err(why) => part.refused = Some(format!("{name} is not used. {why}")),
            }
        }
        if let Some(why) = part.reading.panics().pop() {
            part.refused = Some(format!("Studio failed while it read the mesh: {why}."));
        }
        if part.of != Some(self.doc.revision()) {
            part.of = Some(self.doc.revision());
            let scene = self.doc.value(Part::Scene);
            let is_of = |mesh: &Mesh| is_wanted && mesh.of == without_maps(scene);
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

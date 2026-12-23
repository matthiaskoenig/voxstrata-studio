//! What is known of the files a study names, gathered by who reads them: this crate reads no
//! files.

use std::collections::BTreeMap;
use std::sync::Arc;

use voxstrata_data::sbml::CellModel;

use crate::command::At;

/// What is known of the side files of a study and its scene. What is not known yet is absent,
/// which is not an error of the study.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// Each file, by the place that names it ([`super::SideFile::at`]).
    pub files: BTreeMap<At, FileFact>,
    /// The names in the SBML model of the cells, once it is read.
    pub model: Option<Arc<CellModel>>,
    /// The tags of the scene's mesh, once it is built.
    pub mesh_tags: Option<Vec<MeshTag>>,
    /// The least and the greatest value of each map that is read, by the map's id.
    pub maps: BTreeMap<String, [f64; 2]>,
}

/// What is known of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileFact {
    /// It is being read.
    Reading,
    /// It is there, and what Studio reads of it could be read.
    Found,
    /// Nothing is at its path.
    Missing,
    /// It is there but cannot be read: why.
    Unreadable(String),
}

/// A tag of a mesh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshTag {
    /// Its name, as a boundary of the study gives it.
    pub name: String,
    /// The dimension of what it marks: 3 for volumes, 2 for the faces of a mesh in 3D and for the
    /// areas of one in 2D, 1 for the edges of one in 2D.
    pub dim: u8,
}

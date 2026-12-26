//! What is known of the files a study names, gathered by who reads them: this crate reads no
//! files.

use std::collections::BTreeMap;
use std::sync::Arc;

use voxstrata_data::sbml::CellModel;

use crate::command::At;

/// What is known of the side files of a study and its scene. What is not known yet is absent,
/// which is not an error of the study.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Facts {
    /// Each file, by the place that names it ([`super::SideFile::at`]).
    #[cfg_attr(feature = "serde", serde(with = "crate::pairs"))]
    pub files: BTreeMap<At, FileFact>,
    /// The names in the SBML model of the cells, once it is read.
    pub model: Option<Arc<CellModel>>,
    /// The tags of the scene's mesh, once it is built.
    pub mesh_tags: Option<Vec<MeshTag>>,
    /// What is known of the values of each map of the scene, by the map's id.
    pub maps: BTreeMap<String, MapFact>,
    /// What reading the values of a map found against it, by the map's id.
    pub map_faults: BTreeMap<String, MapFault>,
}

/// What reading the values of a map finds against it, its metadata being in order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MapFault {
    /// They cannot be read: why.
    Broken(String),
    /// Studio does not draw them, though the simulator reads them: why.
    NotDrawn(String),
    /// No pixel has a value, so the simulator fails at the first point it samples there.
    Empty,
}

/// What is known of the values of a map.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MapFact {
    /// They are being read.
    Reading,
    /// The least and the greatest of them all, which may be infinite.
    Range(#[cfg_attr(feature = "serde", serde(with = "voxstrata_data::exact"))] [f64; 2]),
    /// No pixel has one.
    Empty,
    /// They cannot be read: the map itself says why.
    Failed,
}

impl MapFact {
    /// The least and the greatest value, where they are known.
    pub fn values(&self) -> Option<[f64; 2]> {
        match self {
            MapFact::Range(values) => Some(*values),
            _ => None,
        }
    }
}

/// What is known of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum FileFact {
    /// It is being read.
    Reading,
    /// It is there, and what Studio reads of it could be read.
    Found,
    /// Nothing is at its path.
    Missing,
    /// It is there but cannot be read, by Studio or, of a map, by the simulator: why.
    Unreadable(String),
    /// A map that the simulator reads and Studio does not draw: why.
    NotDrawn(String),
}

/// A tag of a mesh.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MeshTag {
    /// Its name, as a boundary of the study gives it.
    pub name: String,
    /// The dimension of what it marks: 3 for volumes, 2 for the faces of a mesh in 3D and for the
    /// areas of one in 2D, 1 for the edges of one in 2D.
    pub dim: u8,
}

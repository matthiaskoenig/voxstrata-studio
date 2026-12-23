//! The files a study and its scene name, and where they are.

use std::path::Path;

use serde_json::Value;

use crate::command::{At, Part};

/// What a file is to the study.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// The scene.
    Scene,
    /// The SBML model of the cells.
    CellModel,
    /// A gmsh mesh.
    Mesh,
    /// The outlines a mesh is made of (`polygons/1`).
    Polygons,
    /// The folder of a vessel set.
    Vessels,
    /// A raster map.
    Map,
}

/// A file or a folder the study or the scene names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SideFile {
    /// What it is.
    pub role: Role,
    /// Where it is named.
    pub at: At,
    /// Its path, as it is written there.
    pub path: String,
    /// The file whose folder a relative path starts from.
    pub beside: Part,
}

/// The files named by the two values, the study's first.
pub(super) fn side_files(study: &Value, scene: &Value) -> Vec<SideFile> {
    let mut files = Vec::new();
    let mut add = |role, part, pointer: String| {
        let value = match part {
            Part::Study => study,
            Part::Scene => scene,
        };
        let path = value.pointer(&pointer).and_then(Value::as_str);
        if let Some(path) = path.filter(|path| !path.is_empty()) {
            files.push(SideFile {
                role,
                at: At::new(part, pointer),
                path: path.into(),
                beside: part,
            });
        }
    };
    add(Role::Scene, Part::Study, "/scene".into());
    add(Role::CellModel, Part::Study, "/cells/model".into());
    let mesh = match scene["mesh"]["format"].as_str() {
        Some("gmsh") => Some(Role::Mesh),
        Some("polygons") => Some(Role::Polygons),
        Some("vessels" | "voxels") => Some(Role::Vessels),
        _ => None,
    };
    if let Some(role) = mesh {
        add(role, Part::Scene, "/mesh/path".into());
    }
    for i in 0..scene["maps"].as_array().map_or(0, Vec::len) {
        add(Role::Map, Part::Scene, format!("/maps/{i}/path"));
    }
    files
}

/// `path` from the folder `dir`, as `contracts` resolves it: `dir` is made absolute, an absolute
/// `path` stays.
pub(super) fn absolute(dir: &Path, path: &str) -> String {
    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    dir.join(path).to_string_lossy().into_owned()
}

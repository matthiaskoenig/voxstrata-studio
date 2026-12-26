//! The study the builder's tests open: the editor's channel, with a cell model written for the
//! tests.

use std::path::{Path, PathBuf};

const STUDY: &str = include_str!("../../../voxstrata-doc/tests/studies/channel/study.json");
const SCENE: &str = include_str!("../../../voxstrata-doc/tests/studies/channel/scene.json");
const CELL: &str = include_str!("../../../voxstrata-io/tests/sbml/channel.xml");

/// The channel's study.json, which names the species and the compartments of its cell model.
pub fn study() -> String {
    [
        ("S_ext", "D_blood"),
        ("P_ext", "M_blood"),
        ("Vext", "V_blood"),
        ("Vli", "V_cells"),
        ("Vvoxel", "V_voxel"),
    ]
    .iter()
    .fold(STUDY.to_owned(), |text, (from, to)| text.replace(from, to))
}

/// Writes the channel with its files into the new folder `channel` of `root`; its study.json.
pub fn channel(root: &Path) -> PathBuf {
    let dir = root.join("channel");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("scene.json"), SCENE).unwrap();
    std::fs::write(dir.join("cell.xml"), CELL).unwrap();
    let path = dir.join("study.json");
    std::fs::write(&path, study()).unwrap();
    path
}

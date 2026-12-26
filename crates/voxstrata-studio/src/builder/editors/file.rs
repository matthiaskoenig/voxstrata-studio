//! A file or a folder that a study or its scene names: its path as text, and a button that asks for
//! it.
//!
//! What is chosen is written from the folder of the file that names it where it lies in there, else
//! whole ([`written`]): the contract takes the paths of a study from the folder of the study, and
//! those of a scene from the folder of the scene.

use std::path::{Component, Path, PathBuf};

use egui::Ui;
use serde_json::Value;
use voxstrata_doc::builder::units::matches;
use voxstrata_doc::builder::{PathNotText, Role};
use voxstrata_doc::command::{At, Part};
use voxstrata_ui::icons;
use voxstrata_ui::widgets::form::{Field, FormEdit};
use voxstrata_ui::widgets::icon_button;

use super::{BuilderEditors, row_of};

/// Whether a file is asked for: a page has no dialog that gives a path.
const PICKS: bool = cfg!(not(target_arch = "wasm32"));

/// The width of the button beside a path, points.
const BUTTON: f32 = 28.0;

/// The places of files that are asked for. (A study's scene is none: its name is where the scene is
/// saved, and does not load another.)
pub(super) const FILES: [(Part, &str); 3] = [
    (Part::Study, "/cells/model"),
    (Part::Scene, "/mesh/path"),
    (Part::Scene, "/maps/*/path"),
];

/// Whether `pointer` of `part` is the place of a file that is asked for.
pub(super) fn is_file(part: Part, pointer: &str) -> bool {
    let mut files = FILES.iter();
    files.any(|(of, place)| *of == part && matches(place, pointer))
}

/// What the button and the dialog for the file at `at` say.
pub(crate) fn asks_for(role: Role, at: &At) -> String {
    match role {
        Role::Scene => "Choose the scene".into(),
        Role::CellModel => "Choose the cell model".into(),
        Role::Mesh => "Choose the mesh".into(),
        Role::Polygons => "Choose the outlines".into(),
        Role::Vessels => "Choose the folder of the vessels".into(),
        Role::Map => {
            let index = at.pointer.split('/').nth(2);
            let index = index.and_then(|i| i.parse::<usize>().ok());
            format!("Choose the folder of map {}", index.unwrap_or(0) + 1)
        }
    }
}

impl BuilderEditors<'_> {
    /// The row of a path. `None` where nothing is edited or none can be asked for.
    pub(super) fn file(&mut self, ui: &mut Ui, field: &Field<'_>) -> Option<Vec<FormEdit>> {
        let text = field.value.is_none_or(|v| v.is_string() || v.is_null());
        if field.read_only || !PICKS || !text {
            return None;
        }
        let at = At::new(self.part, &*field.pointer);
        let role = role_of(self.part, &field.pointer, self.doc.value(Part::Scene))?;
        let mut asked = false;
        let edits = row_of(ui, field, |ui| {
            let room = ui.available_width() - BUTTON - ui.spacing().item_spacing.x;
            let height = ui.available_height();
            let text = ui
                .allocate_ui(egui::vec2(room, height), |ui| {
                    ui.set_width(room);
                    field.text(ui)
                })
                .inner;
            asked = icon_button(ui, icons::FOLDER_OPEN, &asks_for(role, &at), None).clicked();
            text
        });
        if asked {
            self.wanted = Some((role, at));
            ui.ctx().request_repaint();
        }
        Some(edits)
    }
}

/// What the file at `pointer` of `part` is, also where its path is not given yet.
pub(crate) fn role_of(part: Part, pointer: &str, scene: &Value) -> Option<Role> {
    match (part, pointer) {
        (Part::Study, "/cells/model") => Some(Role::CellModel),
        (Part::Scene, "/mesh/path") => match scene["mesh"]["format"].as_str()? {
            "gmsh" => Some(Role::Mesh),
            "polygons" => Some(Role::Polygons),
            "vessels" | "voxels" => Some(Role::Vessels),
            _ => None,
        },
        (Part::Scene, pointer) if is_file(part, pointer) => Some(Role::Map),
        _ => None,
    }
}

/// How `file` is written in a file of the folder `from`: from there where it is in that folder or
/// below it, else whole, as also where there is no folder yet. It asks the disk where links lead.
pub(crate) fn written(from: Option<&Path>, file: &Path) -> Result<String, PathNotText> {
    let file = std::path::absolute(file).unwrap_or_else(|_| file.to_owned());
    let below = |from: &Path, file: &Path| {
        let inner = file.strip_prefix(from).ok()?.to_owned();
        let named = |part: Component<'_>| matches!(part, Component::Normal(_));
        inner.components().all(named).then_some(inner)
    };
    let inner = from.and_then(|from| {
        let from = std::path::absolute(from).unwrap_or_else(|_| from.to_owned());
        below(&from, &file).or_else(|| {
            let [from, file] = [&from, &file].map(|path| path.canonicalize().ok());
            below(&from?, &file?)
        })
    });
    let text = |path: &Path| match path.to_str() {
        Some(text) => Ok(text.to_owned()),
        None => Err(PathNotText { path: path.into() }),
    };
    match inner {
        // (`/` on every system: a study goes from one to another)
        Some(inner) => {
            let parts: Result<Vec<String>, _> =
                inner.iter().map(|part| text(Path::new(part))).collect();
            let parts = parts.map_err(|_| PathNotText { path: file })?;
            Ok(match parts.is_empty() {
                true => ".".into(),
                false => parts.join("/"),
            })
        }
        None => {
            let whole = text(&without_parents(&file))?;
            Ok(match std::path::MAIN_SEPARATOR {
                '\\' => whole.replace('\\', "/"),
                _ => whole,
            })
        }
    }
}

/// `file`, an absolute path, without `..`: where links lead, or by its words where it is not there.
fn without_parents(file: &Path) -> PathBuf {
    let parent = |part: Component<'_>| part == Component::ParentDir;
    if !file.components().any(parent) {
        return file.to_owned();
    }
    // (as it is written by hand, not in the form `\\?\` that Windows has for it)
    dunce::canonicalize(file).unwrap_or_else(|_| {
        let mut plain = PathBuf::new();
        for part in file.components() {
            if part == Component::ParentDir {
                plain.pop();
            } else {
                plain.push(part);
            }
        }
        plain
    })
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::ffi::OsStrExt;

    use super::*;

    #[test]
    fn a_path_is_written_from_the_folder_it_lies_in_and_else_whole() {
        let said = |from: &str, file: &str| written(Some(Path::new(from)), Path::new(file));
        let said = |from, file| said(from, file).unwrap();
        assert_eq!(said("/no/study", "/no/study/cell.xml"), "cell.xml");
        assert_eq!(said("/no/study", "/no/study/a/b.xml"), "a/b.xml");
        assert_eq!(said("/no/study", "/no/study"), ".");
        // beside the folder and not in it, also where the names begin alike
        assert_eq!(said("/no/study", "/no/study2/b.xml"), "/no/study2/b.xml");
        assert_eq!(said("/no/study", "/no/b.xml"), "/no/b.xml");
        assert_eq!(said("/no/study", "/no/study/../b.xml"), "/no/b.xml");
        let whole = written(None, Path::new("/no/study/cell.xml"));
        assert_eq!(whole.unwrap(), "/no/study/cell.xml");
    }

    #[test]
    fn a_folder_reached_by_a_link_is_the_one_it_leads_to() {
        let root = tempfile::tempdir().unwrap();
        let [study, link] = ["study", "link"].map(|name| root.path().join(name));
        std::fs::create_dir(&study).unwrap();
        std::fs::write(study.join("cell.xml"), "x").unwrap();
        std::os::unix::fs::symlink(&study, &link).unwrap();
        assert_eq!(
            written(Some(&link), &study.join("cell.xml")).unwrap(),
            "cell.xml"
        );
        // a file that a link in the folder leads out to is the one in the folder
        std::fs::write(root.path().join("out.xml"), "x").unwrap();
        std::os::unix::fs::symlink(root.path().join("out.xml"), study.join("in.xml")).unwrap();
        assert_eq!(
            written(Some(&study), &study.join("in.xml")).unwrap(),
            "in.xml"
        );
    }

    #[test]
    fn a_name_that_is_no_text_is_refused_with_its_path() {
        let name = std::ffi::OsStr::from_bytes(b"/no/study/\xff.xml");
        for from in [Some(Path::new("/no/study")), None] {
            let why = written(from, Path::new(name)).unwrap_err().to_string();
            assert!(
                why.contains("/no/study/") && why.contains("not UTF-8"),
                "{why}"
            );
        }
    }
}

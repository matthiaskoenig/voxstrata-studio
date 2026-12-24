//! A study saved where there is no disk: a ZIP archive to download, of the study, its scene and the
//! files it names, that opens again as the same.

use std::collections::BTreeMap;

use serde_json::Value;
use voxstrata_doc::command::{Command, Edit, Part as Of};

use super::gather::is_called_study;
use super::memory::{Files, folder_of, is_absolute, join, last_name, relative, resolve};
use super::{Builder, Place, STUDY_FILE};
use crate::unzip::is_name;
use crate::zip::{Part, steady_archive};

/// A study to download.
#[derive(Clone, Debug)]
pub(crate) struct ArchiveJob {
    /// The document it is of, and the revision of that.
    pub(crate) of: (u64, u64),
    /// What the archive is called.
    pub(crate) name: String,
    study: Vec<u8>,
    scene: Vec<u8>,
    files: Vec<(String, Part)>,
    /// What is to be said of it, in sentences.
    said: Vec<String>,
}

impl ArchiveJob {
    /// The parts of the archive: the same for the same study.
    pub(crate) async fn pack(&self) -> Result<Vec<Part>, String> {
        steady_archive(self.files.clone()).await
    }
}

/// What names a file, in a few words: `why` it has to be another one.
fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The name of the archive of the study `name`, one that every system takes.
pub(crate) fn archive_name(name: &str) -> String {
    let kept = |c: char| match c {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
        c if c.is_control() => '-',
        c => c,
    };
    let name: String = name.chars().map(kept).take(100).collect();
    let name = name.trim_matches([' ', '.']);
    match is_name(name) {
        true => format!("{name}.zip"),
        false => "study.zip".into(),
    }
}

impl Builder {
    /// What downloads the study: with every path in it one inside of the archive, which is an edit
    /// of its own where one was not; or why it cannot be, in a sentence.
    pub(crate) fn archive_job(&mut self) -> Result<ArchiveJob, String> {
        self.sort_points();
        let Place::Memory { name, files, .. } = self.place.clone() else {
            return Err("It is in a folder of this machine.".into());
        };
        let mut said = self.write_inside(&files)?;

        let scene_path = files.scene_of(&self.doc);
        let scene_path = scene_path.map_err(|why| {
            let scene = self.doc.value(Of::Study)["scene"].as_str();
            match scene.unwrap_or_default() {
                "" => "The study names no scene, so there is no file to save its scene in. Give \
                       the scene a name first."
                    .to_owned(),
                scene => format!("Its scene is called {scene}: {why}. Give it another name."),
            }
        })?;
        // (it is found again by what it is called)
        let mut study_path = files.study().to_owned();
        let file = last_name(&study_path);
        if !is_called_study(file) {
            let stem = file.strip_suffix(".json").unwrap_or(file);
            study_path = join(folder_of(&study_path), &format!("{stem}.study.json"));
        }
        let (study, scene) = (self.doc.bytes(Of::Study), self.doc.bytes(Of::Scene));
        let mut inside: BTreeMap<String, Part> = BTreeMap::new();
        inside.insert(study_path.clone(), study.clone().into());
        let twice = |path: &str| {
            format!("Two of its files would be {path} in the archive. Give one another name.")
        };
        if inside
            .insert(scene_path.clone(), scene.clone().into())
            .is_some()
        {
            return Err(twice(&scene_path));
        }
        let mut missing = Vec::new();
        for (file, path) in files.named(&self.doc) {
            let path = path.to_string_lossy();
            let mut there = files.at(&path).peekable();
            if there.peek().is_none() {
                missing.push(file.path.clone());
            }
            for (path, bytes) in there {
                if *path == study_path || *path == scene_path {
                    return Err(twice(path));
                }
                inside.insert(path.clone(), bytes.clone());
            }
        }
        // (a file is no folder as well: such an archive does not open)
        let folders = |path: &str| {
            let ends: Vec<usize> = path.match_indices('/').map(|(at, _)| at).collect();
            ends.into_iter()
                .map(|end| path[..end].to_owned())
                .collect::<Vec<_>>()
        };
        let both = inside.keys().flat_map(|path| folders(path));
        if let Some(both) = { both }.find(|folder| inside.contains_key(folder)) {
            return Err(twice(&both));
        }
        missing.sort();
        missing.dedup();
        if !missing.is_empty() {
            let is = if missing.len() == 1 { "is" } else { "are" };
            said.push(format!(
                "{} {is} not in it: Studio does not have the file.",
                list(&missing)
            ));
        }
        Ok(ArchiveJob {
            of: (self.document, self.doc.revision()),
            name: archive_name(&name),
            study,
            scene,
            files: inside.into_iter().collect(),
            said,
        })
    }

    /// Writes the paths that only hold elsewhere as they hold in the archive: an absolute one as
    /// the name of its file, an address on the study's server as the path from the file that names
    /// it. What is to be said of that; or why it cannot be.
    fn write_inside(&mut self, files: &Files) -> Result<Vec<String>, String> {
        if self.doc.read_only() {
            return Ok(Vec::new());
        }
        let study = folder_of(files.study()).to_owned();
        let inside = |folder: &str, written: &str| -> Option<String> {
            if is_absolute(written) {
                return Some(last_name(written).to_owned());
            }
            let there = resolve(folder, written, files.root()).ok()?;
            written.contains("://").then(|| relative(folder, &there))
        };
        let scene = self.doc.value(Of::Study)["scene"]
            .as_str()
            .unwrap_or_default();
        let scene_there = inside(&study, scene).unwrap_or_else(|| scene.to_owned());
        let scene_there = resolve(&study, &scene_there, files.root());
        let scene_folder = scene_there.map_or(study.clone(), |path| folder_of(&path).to_owned());

        let mut edits = Vec::new();
        let mut absolute: Vec<(String, String)> = Vec::new();
        // where each path leads, by what leads there
        let mut leads: BTreeMap<String, String> = BTreeMap::new();
        for file in self.doc.side_files() {
            let folder = match file.beside {
                Of::Study => &study,
                Of::Scene => &scene_folder,
            };
            let new = inside(folder, &file.path);
            let path = new.as_deref().unwrap_or(&file.path);
            if let Ok(there) = resolve(folder, path, files.root()) {
                // (two that are absolute are two files, whatever they are called)
                let of = match is_absolute(&file.path) {
                    true => file.path.clone(),
                    false => there.clone(),
                };
                if let Some(other) = leads.insert(there.clone(), of.clone())
                    && other != of
                {
                    return Err(format!(
                        "{other} and {of} would both be {there} in the archive. Give one of them \
                         another name."
                    ));
                }
            }
            let Some(new) = new else {
                continue;
            };
            if is_absolute(&file.path) {
                absolute.push((file.path.clone(), new.clone()));
            }
            edits.push(Edit::Set {
                at: file.at,
                value: Value::from(new),
            });
        }
        if edits.is_empty() {
            return Ok(Vec::new());
        }
        let refused = self.refused.len();
        let done = self.apply(Command {
            label: "Write the paths for the archive".into(),
            edits,
            merge: None,
        });
        if !done {
            self.refused.truncate(refused);
            return Err("Its paths cannot be written for an archive.".into());
        }
        absolute.dedup();
        let said = absolute.iter().map(|(from, to)| {
            format!("The path {from} holds on one machine alone, so it is written {to} now.")
        });
        Ok(said.collect())
    }

    /// Takes in that `job` is downloaded.
    pub(crate) fn archived(&mut self, job: ArchiveJob) {
        self.doc.saved(Of::Scene, job.scene);
        self.doc.saved(Of::Study, job.study);
        let saved = format!("Saved as {}", job.name);
        self.word_due = Some((job.of.1, saved, job.said));
    }
}

impl Place {
    /// A new study in a page.
    pub(crate) fn new_in_memory() -> Place {
        Place::Memory {
            name: "New study".into(),
            files: Files::of(STUDY_FILE, None, BTreeMap::new()),
            address: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::archive_name;

    #[test]
    fn an_archive_has_a_name_that_every_system_takes() {
        for (name, archive) in [
            ("liver", "liver.zip"),
            ("a/b\\c:d", "a-b-c-d.zip"),
            ("4 nM.", "4 nM.zip"),
            ("..", "study.zip"),
            ("", "study.zip"),
            ("con", "study.zip"),
            ("a\u{0}\n", "a--.zip"),
        ] {
            assert_eq!(archive_name(name), archive);
        }
        assert_eq!(archive_name(&"x".repeat(300)).len(), 104);
    }
}

//! The files of a study: read, looked at and written. Every function here waits for the disk, so
//! its future runs away from the window's thread ([`crate::reads::Reads`]).

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use voxstrata_data::BoxFuture;
use voxstrata_doc::builder::facts::{Facts, FileFact};
use voxstrata_doc::builder::{ReadError, Role, SideFile, Source, StudyDoc, scene_path};

/// Why files were not saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    /// These files are there and hold something else than was read of them: what they hold. No
    /// file is written then. To replace them, save again with this as what was read.
    Changed(Vec<(PathBuf, Vec<u8>)>),
    /// A file cannot be written. It is as it was.
    Failed {
        /// The file.
        path: PathBuf,
        /// Why not: words that follow a colon.
        why: String,
    },
}

/// Opens the study at `path` with the scene it names; or says why not, in a sentence.
pub fn open(path: PathBuf) -> BoxFuture<'static, Result<StudyDoc, String>> {
    Box::pin(async move { read_study(&path).map_err(|why| with_stop(&why)) })
}

fn read_study(path: &Path) -> Result<StudyDoc, String> {
    let study = Source {
        name: file_name(path),
        bytes: fs::read(path).map_err(|e| match e.kind() {
            ErrorKind::NotFound => format!("There is no file {}", path.display()),
            _ => format!("{} cannot be read: {e}", path.display()),
        })?,
    };
    let scene = scene_path(&study).map_err(|e| e.to_string())?;
    let beside = path.with_file_name(&scene);
    let scene = Source {
        name: file_name(&beside),
        bytes: fs::read(&beside).map_err(|e| match e.kind() {
            ErrorKind::NotFound => {
                let name = study.name.clone();
                ReadError::SceneMissing { name, scene }.to_string()
            }
            _ => format!("{} cannot be read: {e}", beside.display()),
        })?,
    };
    StudyDoc::read(study, scene).map_err(|e| e.to_string())
}

/// The name of the file at `path`, for messages.
pub(crate) fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

/// Saves `files`. `read` is what each held when it was read or last saved, nothing for one that
/// was not read: another program's or another study's file, where there is one.
///
/// A file is written beside its place and takes that place whole. One that holds what is to be
/// saved is left as it is, and so is one that another program changed while it was not changed
/// here.
pub fn save(
    files: Vec<(PathBuf, Vec<u8>)>,
    read: Vec<Vec<u8>>,
) -> BoxFuture<'static, Result<(), SaveError>> {
    Box::pin(async move { save_all(files, &read) })
}

fn failed(path: &Path, why: impl ToString) -> SaveError {
    SaveError::Failed {
        path: path.to_owned(),
        why: why.to_string(),
    }
}

fn save_all(files: Vec<(PathBuf, Vec<u8>)>, read: &[Vec<u8>]) -> Result<(), SaveError> {
    let mut targets = Vec::new();
    for (path, _) in &files {
        let target = target(path)?;
        if targets.contains(&target) {
            let why = "the study and its scene would be the same file";
            return Err(failed(path, why));
        }
        targets.push(target);
    }
    // every file is looked at before the first is written
    let mut changed = Vec::new();
    let mut due = Vec::new();
    for (((path, bytes), target), read) in files.iter().zip(&targets).zip(read) {
        let there = match fs::read(target) {
            Ok(there) => Some(there),
            Err(e) if e.kind() == ErrorKind::NotFound => None,
            Err(e) => return Err(failed(path, e)),
        };
        match there {
            Some(there) if there == *bytes || bytes == read => {}
            Some(there) if there != *read => changed.push((path.clone(), there)),
            _ => due.push((path, target, bytes)),
        }
    }
    if !changed.is_empty() {
        return Err(SaveError::Changed(changed));
    }
    let mut written = Vec::new();
    for (path, target, bytes) in due {
        let temporary = Temporary::write(target, bytes).map_err(|why| failed(path, why))?;
        written.push((path, target, temporary));
    }
    for (path, target, temporary) in written {
        fs::rename(&temporary.0, target).map_err(|e| failed(path, e))?;
    }
    Ok(())
}

/// The file that `path` names: where it is a link, the file it leads to.
fn target(path: &Path) -> Result<PathBuf, SaveError> {
    match path.canonicalize() {
        Ok(target) => return Ok(target),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(failed(path, e)),
    }
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(failed(path, "it is no name of a file"));
    };
    match folder.canonicalize() {
        Ok(folder) => Ok(folder.join(name)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let why = format!("there is no folder {}", folder.display());
            Err(failed(path, why))
        }
        Err(e) => Err(failed(path, e)),
    }
}

/// A file written beside its place, which goes again unless it took that place.
struct Temporary(PathBuf);

impl Temporary {
    fn write(target: &Path, bytes: &[u8]) -> Result<Temporary, String> {
        let rights = fs::metadata(target).ok().map(|there| there.permissions());
        if rights.as_ref().is_some_and(fs::Permissions::readonly) {
            return Err("it is read only".into());
        }
        let name = format!(".{}.{}.tmp", file_name(target), std::process::id());
        let path = target.with_file_name(name);
        let new = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path);
        let mut file = new.map_err(|e| e.to_string())?;
        let temporary = Temporary(path);
        let done = file.write_all(bytes).and_then(|()| {
            if let Some(rights) = rights {
                file.set_permissions(rights)?;
            }
            file.sync_all()
        });
        done.map_err(|e| e.to_string())?;
        Ok(temporary)
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // (one that was renamed is not there any more)
        let _ = fs::remove_file(&self.0);
    }
}

/// Looks at the files a study names, each at its path. The names in the cell model are read; of
/// the others it is told whether they are there.
pub fn facts(files: Vec<(SideFile, PathBuf)>) -> BoxFuture<'static, Facts> {
    Box::pin(async move {
        let mut facts = Facts::default();
        for (file, path) in files {
            let fact = match look(file.role, &path, &mut facts) {
                Ok(()) => FileFact::Found,
                Err(e) if e.kind() == ErrorKind::NotFound => FileFact::Missing,
                Err(e) => FileFact::Unreadable(with_stop(&e.to_string())),
            };
            facts.files.insert(file.at, fact);
        }
        facts
    })
}

fn look(role: Role, path: &Path, facts: &mut Facts) -> std::io::Result<()> {
    let folder = fs::metadata(path)?.is_dir();
    match role {
        // (a map is an array in a Zarr store, which is a folder)
        Role::Map => Ok(()),
        Role::Vessels if folder => Ok(()),
        Role::Vessels => Err(std::io::Error::other("it is a file, not a folder")),
        _ if folder => Err(std::io::Error::other("it is a folder, not a file")),
        Role::CellModel => {
            let model = voxstrata_io::sbml::read(&fs::read(path)?);
            facts.model = Some(Arc::new(model.map_err(std::io::Error::other)?));
            Ok(())
        }
        Role::Scene | Role::Mesh | Role::Polygons => fs::File::open(path).map(drop),
    }
}

/// `why` with the full stop of a sentence. (What starts it may be the name of a file, which keeps
/// its spelling.)
fn with_stop(why: &str) -> String {
    format!("{}.", why.trim_end_matches('.'))
}

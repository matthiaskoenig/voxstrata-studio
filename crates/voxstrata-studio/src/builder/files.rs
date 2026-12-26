//! The files of a study: read, looked at and written. Every function here waits for the disk, so
//! its future runs away from the window's thread ([`crate::reads::Reads`]).

use std::fs;
use std::io::{Error, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use voxstrata_data::BoxFuture;
use voxstrata_data::sbml::CellModel;
use voxstrata_doc::builder::facts::{Facts, FileFact};
use voxstrata_doc::builder::{ReadError, Role, SideFile, Source, StudyDoc, scene_path};
use voxstrata_io::map::{self, Fault};
use voxstrata_io::zarr3::Store;

use super::take_in::{Origin, TakeInError, take_in};
use crate::ending::Writing;

/// The most bytes read of a study. One of 100000 fields, written over several lines, is about 20 MiB:
/// what is larger was not written as a study, and its values would take ten times its size in memory.
pub const MAX_STUDY: u64 = 32 << 20;

/// The most bytes read of a scene, which holds less than a study: its mesh and its maps are files
/// of their own.
pub const MAX_SCENE: u64 = 32 << 20;

/// The most bytes read of a cell model: what the reader of SBML takes. The network of a whole
/// genome is about half of it.
pub const MAX_MODEL: u64 = voxstrata_io::sbml::MAX_BYTES as u64;

/// Where the files of studies are read and written, away from the window's thread.
pub trait Files: Send + Sync {
    /// Opens the study at `path` with the scene it names; or says why not, in a sentence.
    fn open(&self, path: PathBuf) -> BoxFuture<'static, Result<StudyDoc, String>>;
    /// Saves `files`, each of which held `read` ([`save`]).
    fn save(
        &self,
        files: Vec<(PathBuf, Vec<u8>)>,
        read: Vec<Vec<u8>>,
    ) -> BoxFuture<'static, Result<(), SaveError>>;
    /// What is known of the files a study names ([`facts`]).
    fn facts(&self, files: Vec<(SideFile, PathBuf)>) -> BoxFuture<'static, Facts>;
    /// The store at `path` that is a map of a scene; none where there are no files to read.
    fn map(&self, path: PathBuf) -> Option<Arc<dyn Store>> {
        store_in(path)
    }
    /// Takes a study archive into a folder ([`take_in`]).
    fn take_in(
        &self,
        archive: Arc<[u8]>,
        folder: PathBuf,
        overwrite: bool,
        origin: Option<Origin>,
    ) -> BoxFuture<'static, Result<PathBuf, TakeInError>> {
        take_in(archive, folder, overwrite, origin)
    }
}

/// The store in the folder `path`.
#[cfg(not(target_arch = "wasm32"))]
fn store_in(path: PathBuf) -> Option<Arc<dyn Store>> {
    Some(Arc::new(voxstrata_io::zarr3::FsStore::new(path)))
}

/// The same: a page has no files.
#[cfg(target_arch = "wasm32")]
fn store_in(_: PathBuf) -> Option<Arc<dyn Store>> {
    None
}

/// The files of this machine.
pub struct Disk;

impl Files for Disk {
    fn open(&self, path: PathBuf) -> BoxFuture<'static, Result<StudyDoc, String>> {
        open(path)
    }

    fn save(
        &self,
        files: Vec<(PathBuf, Vec<u8>)>,
        read: Vec<Vec<u8>>,
    ) -> BoxFuture<'static, Result<(), SaveError>> {
        save(files, read)
    }

    fn facts(&self, files: Vec<(SideFile, PathBuf)>) -> BoxFuture<'static, Facts> {
        facts(files)
    }
}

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
        /// The files that were written before it.
        written: Vec<PathBuf>,
    },
}

/// Opens the study at `path` with the scene it names; or says why not, in a sentence.
pub fn open(path: PathBuf) -> BoxFuture<'static, Result<StudyDoc, String>> {
    Box::pin(async move { read_study(&path).map_err(|why| with_stop(&why)) })
}

/// That `path` leads to a file: a folder has no bytes, a pipe may never end or never begin, and a
/// device may do either.
fn is_file(path: &Path) -> std::io::Result<()> {
    let there = fs::metadata(path)?;
    if there.is_dir() {
        return Err(Error::other("it is a folder, not a file"));
    }
    if !there.is_file() {
        return Err(Error::other("it is a pipe or a device, not a file"));
    }
    Ok(())
}

/// The bytes of the file at `path`, at most `limit`, which is the most Studio reads of `what`.
pub(crate) fn read(path: &Path, limit: u64, what: &str) -> std::io::Result<Vec<u8>> {
    is_file(path)?;
    let mut bytes = Vec::new();
    // (its size is not asked: it may grow while it is read)
    let read = fs::File::open(path)?.take(limit + 1);
    let mut read = std::io::BufReader::with_capacity(1 << 16, read);
    read.read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(Error::other(format!("it is {}", larger(limit, what))));
    }
    Ok(bytes)
}

/// Says of a file that it is past `limit`, the most Studio reads of `what`.
pub(super) fn larger(limit: u64, what: &str) -> String {
    let most = limit >> 20;
    format!("larger than {most} MiB, the most Studio reads of {what}")
}

fn read_study(path: &Path) -> Result<StudyDoc, String> {
    let study = Source {
        name: file_name(path),
        bytes: read(path, MAX_STUDY, "a study").map_err(|e| match e.kind() {
            ErrorKind::NotFound => format!("There is no file {}", path.display()),
            _ => format!("{} cannot be read: {e}", path.display()),
        })?,
    };
    let scene = scene_path(&study).map_err(|e| e.to_string())?;
    let beside = path.with_file_name(&scene);
    let scene = Source {
        name: file_name(&beside),
        bytes: read(&beside, MAX_SCENE, "a scene").map_err(|e| match e.kind() {
            ErrorKind::NotFound => {
                let name = study.name.clone();
                ReadError::SceneMissing { name, scene }.to_string()
            }
            _ => format!("{} cannot be read: {e}", beside.display()),
        })?,
    };
    StudyDoc::read(study, scene).map_err(|e| e.to_string())
}

/// What of a `study` and its `scene` is past what [`Disk`] opens, as the start of a sentence.
pub(crate) fn too_large(study: &[u8], scene: &[u8]) -> Option<&'static str> {
    let [study, scene] =
        [(study, MAX_STUDY), (scene, MAX_SCENE)].map(|(bytes, most)| bytes.len() as u64 > most);
    match (study, scene) {
        (true, true) => Some("The study and its scene are each"),
        (true, false) => Some("The study is"),
        (false, true) => Some("The scene is"),
        (false, false) => None,
    }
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
        written: Vec::new(),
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
        // (what is there may be a study or a scene, and one past the limit that was saved here)
        let known = bytes.len().max(read.len()) as u64;
        let most = MAX_STUDY.max(MAX_SCENE).max(known);
        let there = match self::read(target, most, "a study or a scene") {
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
    let Some((first, ..)) = due.first() else {
        return Ok(());
    };
    // (the study and its scene belong together: Studio does not end between them)
    let _writing = Writing::begin().map_err(|why| failed(first, why))?;
    let mut written = Vec::new();
    for (path, target, bytes) in due {
        let temporary = Temporary::write(target, bytes).map_err(|why| failed(path, why))?;
        written.push((path, target, temporary));
    }
    place(written, |from, to| fs::rename(from, to))
}

/// Moves each file written to its place with `rename`. One that fails says which are there
/// already.
fn place(
    files: Vec<(&PathBuf, &PathBuf, Temporary)>,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), SaveError> {
    let mut written = Vec::new();
    for (path, target, temporary) in files {
        if let Err(e) = rename(&temporary.0, target) {
            return Err(SaveError::Failed {
                path: path.clone(),
                why: e.to_string(),
                written,
            });
        }
        written.push(path.clone());
    }
    Ok(())
}

/// Whether two paths lead to the same file.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Where `path` leads once its links are followed, written as a path is by hand: Windows has
/// the form `\\?\` for it, which nobody types and not every program reads.
pub(crate) fn followed(path: &Path) -> std::io::Result<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    return dunce::canonicalize(path);
    // (a page has no disk)
    #[cfg(target_arch = "wasm32")]
    path.canonicalize()
}

/// The file that `path` names: where it is a link, the file it leads to.
fn target(path: &Path) -> Result<PathBuf, SaveError> {
    match followed(path) {
        Ok(target) => return Ok(target),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(failed(path, e)),
    }
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(failed(path, "it is no name of a file"));
    };
    match followed(folder) {
        Ok(folder) => Ok(folder.join(name)),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let why = format!("there is no folder {}", folder.display());
            Err(failed(path, why))
        }
        Err(e) => Err(failed(path, e)),
    }
}

/// A file written beside its place, which goes again unless it took that place.
pub(crate) struct Temporary(PathBuf);

impl Temporary {
    /// Writes `bytes` beside `target`, with the rights of the file there.
    pub(crate) fn write(target: &Path, bytes: &[u8]) -> Result<Temporary, String> {
        let rights = fs::metadata(target).ok().map(|there| there.permissions());
        if rights.as_ref().is_some_and(fs::Permissions::readonly) {
            return Err("it is read only".into());
        }
        Temporary::with_rights(target, bytes, rights)
    }

    /// Writes `bytes` beside `target`, with the rights of a new file whatever is there: it is to
    /// be moved away.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn new(target: &Path, bytes: &[u8]) -> Result<Temporary, String> {
        Temporary::with_rights(target, bytes, None)
    }

    fn with_rights(
        target: &Path,
        bytes: &[u8],
        rights: Option<fs::Permissions>,
    ) -> Result<Temporary, String> {
        // (one that a Studio left which was killed may be there, whose number this one has now:
        // it is not this one's to write over, so the next free name is taken)
        let named = |n: u32| {
            let (of, id) = (file_name(target), std::process::id());
            target.with_file_name(match n {
                0 => format!(".{of}.{id}.tmp"),
                n => format!(".{of}.{id}.{n}.tmp"),
            })
        };
        let mut tried = 0..;
        let (path, mut file) = loop {
            let path = named(tried.next().unwrap_or_default());
            let new = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path);
            match new {
                Ok(file) => break (path, file),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.to_string()),
            }
        };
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

    /// Puts it in the place of `target`, whole.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn take_place(self, target: &Path) -> std::io::Result<()> {
        fs::rename(&self.0, target)?;
        sync_folder_of(target);
        Ok(())
    }
}

/// Has the system write down the folder of `path`: the new name of a file that was moved there is
/// kept in the folder, and after a loss of power the old file would be back without it. As far as
/// the system does it: what fails here has no remedy, and the file is in its place.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn sync_folder_of(path: &Path) {
    #[cfg(unix)]
    if let Some(folder) = path.parent() {
        let folder = match folder.as_os_str().is_empty() {
            true => Path::new("."),
            false => folder,
        };
        let _ = fs::File::open(folder).and_then(|folder| folder.sync_all());
    }
    #[cfg(not(unix))]
    let _ = path;
}

impl Drop for Temporary {
    fn drop(&mut self) {
        // (one that was renamed is not there any more)
        let _ = fs::remove_file(&self.0);
    }
}

/// Looks at the files a study names, each at its path. The names in the cell model are read, and of
/// a map what it says of itself; of the others it is told whether they are there.
pub fn facts(files: Vec<(SideFile, PathBuf)>) -> BoxFuture<'static, Facts> {
    Box::pin(async move {
        let mut facts = Facts::default();
        for (file, path) in files {
            let looked = match file.role {
                Role::Map => look_at_map(&path).await,
                Role::CellModel => look_at_model(&path).map(|model| {
                    facts.model = Some(Arc::new(model));
                    FileFact::Found
                }),
                Role::Vessels => look_at_folder(&path),
                Role::Scene | Role::Mesh | Role::Polygons => look_at_file(&path),
            };
            let fact = match looked {
                Ok(fact) => fact,
                Err(e) if e.kind() == ErrorKind::NotFound => FileFact::Missing,
                Err(e) => FileFact::Unreadable(with_stop(&e.to_string())),
            };
            facts.files.insert(file.at, fact);
        }
        facts
    })
}

/// What a map says of itself: whether a run reads it, and whether Studio draws it.
async fn look_at_map(path: &Path) -> std::io::Result<FileFact> {
    if !fs::metadata(path)?.is_dir() {
        let why = "it is a file, and a map is the folder of a Zarr array";
        return Err(Error::other(why));
    }
    let store = store_in(path.to_owned()).ok_or(ErrorKind::Unsupported)?;
    match map::check(&*store).await {
        None => Ok(FileFact::Found),
        Some(Fault::Run(why)) => Err(Error::other(why)),
        Some(Fault::Drawing(why)) => Ok(FileFact::NotDrawn(with_stop(&why))),
    }
}

/// The names in the cell model at `path`.
fn look_at_model(path: &Path) -> std::io::Result<CellModel> {
    let model = voxstrata_io::sbml::read(&read(path, MAX_MODEL, "a cell model")?);
    model.map_err(Error::other)
}

fn look_at_folder(path: &Path) -> std::io::Result<FileFact> {
    match fs::metadata(path)?.is_dir() {
        true => Ok(FileFact::Found),
        false => Err(Error::other("it is a file, not a folder")),
    }
}

fn look_at_file(path: &Path) -> std::io::Result<FileFact> {
    is_file(path)?;
    fs::File::open(path).map(|_| FileFact::Found)
}

/// `why` with the full stop of a sentence. (What starts it may be the name of a file, which keeps
/// its spelling.)
pub(crate) fn with_stop(why: &str) -> String {
    format!("{}.", why.trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cannot_take_its_place_says_which_did() {
        let root = tempfile::tempdir().unwrap();
        let [a, b] = ["a.json", "b.json"].map(|name| root.path().join(name));
        let write = |path: &PathBuf| Temporary::write(path, b"new").unwrap();
        let files = vec![(&a, &a, write(&a)), (&b, &b, write(&b))];
        let done = place(files, |from, to| match to == b {
            true => Err(Error::other("the disk is gone")),
            false => fs::rename(from, to),
        });
        let failed = SaveError::Failed {
            path: b.clone(),
            why: "the disk is gone".into(),
            written: vec![a.clone()],
        };
        assert_eq!(done, Err(failed));
        // nothing else is left
        let left: Vec<_> = fs::read_dir(root.path()).unwrap().collect();
        assert_eq!((left.len(), fs::read(&a).unwrap()), (1, b"new".to_vec()));
    }

    #[test]
    fn a_file_on_its_way_that_a_killed_studio_left_does_not_hold_up_a_save() {
        // (a later Studio may have the number of the one that was killed)
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("study.json");
        let left = root
            .path()
            .join(format!(".study.json.{}.tmp", std::process::id()));
        fs::write(&left, "half").unwrap();
        for text in ["one", "two"] {
            let written = Temporary::write(&target, text.as_bytes()).expect("it is written");
            written.take_place(&target).unwrap();
            assert_eq!(fs::read_to_string(&target).unwrap(), text);
        }
        // what was left is not Studio's to remove, and nothing more is there
        assert_eq!(fs::read_to_string(&left).unwrap(), "half");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }
}

//! Taking in a study archive of the model editor: its files go into a folder, all of them or none.
//!
//! The archive is read and checked whole before anything is written. Its files are then written into
//! a folder of their own inside of the one chosen, and moved to their places once the last is there.
//! Where one cannot be moved, those before it go back, and what they replaced as well.

use std::collections::HashMap;
use std::fs;
use std::io::{Error, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use voxstrata_data::BoxFuture;

use super::STUDY_FILE;
use super::files::{self, MAX_MODEL, MAX_SCENE, MAX_STUDY, larger};
use crate::ending::{self, Writing};
use crate::unzip::{Limits, unzip};

/// The name of the scene's file in an archive of the model editor.
const SCENE_FILE: &str = "scene.json";

/// The file beside a study that says where it was taken in from.
pub const ORIGIN_FILE: &str = "voxstrata-studio.json";

/// The version of [`ORIGIN_FILE`].
const ORIGIN_VERSION: &str = "studio-origin/1";

/// Where a study taken in came from: the composition of the model editor it was made of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// The path of the composition below the compositions' root; none where it was never saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composition: Option<String>,
    /// The service that has it.
    pub service: OriginService,
}

/// The service of the model editor that a composition is asked of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OriginService {
    /// One that Studio starts: its port is another each time.
    Started {
        /// The folder of its compositions; none for the service's own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<PathBuf>,
        /// Without a root: what tells whose folder it is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        own: Option<OwnFolder>,
    },
    /// One the user named.
    Named {
        /// Its address.
        address: String,
    },
}

impl OriginService {
    /// Whether this is the service `other`, as far as both are known.
    pub fn is(&self, other: &OriginService) -> bool {
        match (self, other) {
            (
                OriginService::Started { root: None, own },
                OriginService::Started {
                    root: None,
                    own: other,
                },
            ) => {
                let [own, other] = [own, other].map(|own| own.clone().unwrap_or_default());
                own.dir == other.dir && !own.is_of_another_program(&other)
            }
            _ => self == other,
        }
    }
}

/// What the own folder of a service that Studio starts goes by: it is where its program finds itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnFolder {
    /// Its program, as the settings name it; none where it is not known. (Not its arguments: they may
    /// hold what is not to lie beside a study.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The folder it runs in; none where the settings name none. (It is not the folder of Studio
    /// then: that is another one with each way to start it, and the service is the same.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
}

impl OwnFolder {
    /// That of the service that `command` starts in `dir`.
    pub fn of(command: &[String], dir: Option<PathBuf>) -> OwnFolder {
        OwnFolder {
            program: command.first().cloned(),
            dir,
        }
    }

    /// Whether the programs of this one and `other` are known to be two.
    pub fn is_of_another_program(&self, other: &OwnFolder) -> bool {
        let both = self.program.as_ref().zip(other.program.as_ref());
        both.is_some_and(|(program, other)| program != other)
    }
}

/// The most bytes read of [`ORIGIN_FILE`]. What Studio writes is far below that.
const MAX_ORIGIN: u64 = 1 << 20;

/// What the [`ORIGIN_FILE`] in `folder` says; none where there is none. Or why it cannot be read, in
/// a sentence. This waits for the disk.
pub fn origin_in(folder: &Path) -> Option<Result<Origin, String>> {
    let bytes = match files::read(&folder.join(ORIGIN_FILE), MAX_ORIGIN, "it") {
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        bytes => bytes.map_err(|e| e.to_string()),
    };
    let origin = bytes.and_then(|bytes| {
        let file: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if file["version"] != ORIGIN_VERSION {
            return Err(format!("it is not of the version {ORIGIN_VERSION}"));
        }
        serde_json::from_value(file).map_err(|e| e.to_string())
    });
    Some(origin.map_err(|why| {
        format!("{ORIGIN_FILE}, which says where the study came from, cannot be read: {why}.")
    }))
}

/// The origin as its file has it.
#[derive(Serialize)]
struct OriginFile<'a> {
    version: &'a str,
    #[serde(flatten)]
    origin: &'a Origin,
}

/// Why an archive was not taken in. The folder is as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakeInError {
    /// The folder holds these files already, by their paths in it: files of the archive, and
    /// [`ORIGIN_FILE`] where one is there. That one is never of the archive: the one in the folder
    /// says where the study there came from, and is written anew or removed.
    Exists(Vec<String>),
    /// The archive is no study of the model editor, or no archive that Studio reads: why, in a
    /// sentence.
    Refused(String),
    /// A file cannot be written.
    Io {
        /// The file.
        path: PathBuf,
        /// Why not: words that follow a colon.
        why: String,
    },
}

/// Takes the study `archive` into `folder`, its files as they are, and gives its study.json. Files
/// that are there are replaced only with `overwrite`. The `origin` is written beside them where
/// there is one; an [`ORIGIN_FILE`] in the archive says nothing of where this one came from, and is
/// left out, and one in the folder that is of another study goes. A folder that is not there is made.
pub fn take_in(
    archive: Arc<[u8]>,
    folder: PathBuf,
    overwrite: bool,
    origin: Option<Origin>,
) -> BoxFuture<'static, Result<PathBuf, TakeInError>> {
    Box::pin(async move {
        let files = files(&archive, origin.as_ref())?;
        // (Studio does not end before this is done, or taken back)
        let _writing = Writing::begin().map_err(|why| io(&folder, why))?;
        write(&files, &folder, overwrite, |from, to| fs::rename(from, to))?;
        Ok(folder.join(STUDY_FILE))
    })
}

/// What the names of the folders begin with in which files are on their way.
const ON_THE_WAY: &str = ".take-in.";

/// Whether the names of files are the same in small and capital letters here, as the systems of
/// these computers have it unless they were set up otherwise.
const NO_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// Files by their paths in the folder, and what each is to hold; none: it is to go.
type Files = Vec<(String, Option<Vec<u8>>)>;

/// The files to write: those of the archive, checked, and the origin's.
fn files(archive: &[u8], origin: Option<&Origin>) -> Result<Files, TakeInError> {
    let mut files = unzip(archive, Limits::default()).map_err(TakeInError::Refused)?;
    files.retain(|(name, _)| !same_name(name, ORIGIN_FILE, NO_CASE));
    // (in any letters: on some systems they are one name)
    let own = |name: &str| {
        let first = name.split('/').next().unwrap_or_default();
        let start = first.get(..ON_THE_WAY.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(ON_THE_WAY))
    };
    if let Some((name, _)) = files.iter().find(|(name, _)| own(name)) {
        return Err(TakeInError::Refused(format!(
            "The archive cannot be taken in: {} is a name Studio keeps for the files on their \
             way. Give that file or folder another name in the archive.",
            name.split('/').next().unwrap_or_default()
        )));
    }
    let refused = |why: String| {
        let why = format!("The archive is no study of the model editor: {why}");
        TakeInError::Refused(why)
    };
    let within = |name: &str, limit: u64, what: &str| {
        let file = files.iter().find(|(of, _)| of == name);
        match file.is_some_and(|(_, bytes)| bytes.len() as u64 > limit) {
            true => Err(refused(format!("{name} is {}.", larger(limit, what)))),
            false => Ok(()),
        }
    };
    // (first of all: what is past these would not open, and takes many times its size to parse)
    within(STUDY_FILE, MAX_STUDY, "a study")?;
    within(SCENE_FILE, MAX_SCENE, "a scene")?;
    for name in [STUDY_FILE, SCENE_FILE] {
        let file = files.iter().find(|(of, _)| of == name);
        let (_, bytes) = file.ok_or_else(|| {
            TakeInError::Refused(format!(
                "The archive holds no {name}. Choose one that was saved with \"Download study\" in \
                 the model editor."
            ))
        })?;
        is_object(bytes).map_err(|why| refused(format!("{name} is no JSON{why}.")))?;
        if name == STUDY_FILE {
            if let Some(scene) =
                named::<NamesScene>(bytes).and_then(|study| in_archive(study.scene))
            {
                within(&scene, MAX_SCENE, "a scene")?;
            }
            if let Some(study) = named::<NamesModel>(bytes)
                && let Some(model) = in_archive(study.cells.model)
            {
                within(&model, MAX_MODEL, "a cell model")?;
            }
        }
    }
    one_each(&files, NO_CASE)?;
    let mut files: Files = files
        .into_iter()
        .map(|(name, bytes)| (name, Some(bytes)))
        .collect();
    let origin = origin.map(|origin| {
        let version = ORIGIN_VERSION;
        let file = serde_json::to_vec_pretty(&OriginFile { version, origin });
        file.map_err(|e| io(Path::new(ORIGIN_FILE), e))
    });
    // (one of another study that is there says nothing of this one: it goes)
    files.push((ORIGIN_FILE.into(), origin.transpose()?));
    // the study comes last: a folder that holds it holds the rest
    files.sort_by_key(|(name, _)| name == STUDY_FILE);
    Ok(files)
}

/// That `bytes` are a JSON object; or why not, in words that follow "no JSON". Its values are not
/// kept: they take many times their size.
fn is_object(bytes: &[u8]) -> Result<(), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!(": {e}"))?;
    serde_json::from_str::<IgnoredAny>(text).map_err(|e| format!(": {e}"))?;
    match text.trim_start().starts_with('{') {
        true => Ok(()),
        false => Err(" object".to_owned()),
    }
}

/// What a study says of its scene.
#[derive(Deserialize)]
struct NamesScene {
    scene: String,
}

/// What a study says of its cell model.
#[derive(Deserialize)]
struct NamesModel {
    cells: NamesFile,
}

#[derive(Deserialize)]
struct NamesFile {
    model: String,
}

/// What the study `bytes` names, where it does as it should. Nothing else of it is kept.
fn named<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Option<T> {
    serde_json::from_slice(bytes).ok()
}

/// The name in the archive of the file that its study calls `path`; none for one that is not in it.
fn in_archive(path: String) -> Option<String> {
    let mut name: Vec<String> = Vec::new();
    for part in Path::new(&path).components() {
        match part {
            Component::Normal(part) => name.push(part.to_str()?.to_owned()),
            Component::CurDir => {}
            Component::ParentDir => {
                name.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(name.join("/"))
}

fn folded(name: &str, no_case: bool) -> String {
    match no_case {
        true => name.to_lowercase(),
        false => name.to_owned(),
    }
}

fn same_name(a: &str, b: &str, no_case: bool) -> bool {
    folded(a, no_case) == folded(b, no_case)
}

/// That no two of the `files` have one place here, nor one the place of another's folder. (What a
/// disk holds for the same beyond its case is met as the files are written beside each other.)
fn one_each(files: &[(String, Vec<u8>)], no_case: bool) -> Result<(), TakeInError> {
    let mut there: HashMap<String, &str> = HashMap::new();
    let refuse = |a: &str, b: &str| {
        let why = format!(
            "The archive cannot be taken in here: {a} and {b} are one file on this computer."
        );
        Err(TakeInError::Refused(why))
    };
    for (name, _) in files {
        if let Some(other) = there.insert(folded(name, no_case), name) {
            return refuse(other, name);
        }
    }
    for (name, _) in files {
        for (at, _) in name.match_indices('/') {
            if let Some(other) = there.get(&folded(&name[..at], no_case)) {
                return refuse(other, name);
            }
        }
    }
    Ok(())
}

fn io(path: &Path, why: impl ToString) -> TakeInError {
    TakeInError::Io {
        path: path.to_owned(),
        why: why.to_string(),
    }
}

/// What is at `path` itself, not where it leads.
fn there(path: &Path) -> Result<Option<fs::Metadata>, TakeInError> {
    match fs::symlink_metadata(path) {
        Ok(there) => Ok(Some(there)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(path, e)),
    }
}

/// The folders of the file `name`, from the outermost.
fn folders_of(name: &str) -> impl Iterator<Item = &str> {
    name.match_indices('/').map(|(at, _)| &name[..at])
}

/// Whether the folder at `path` is there. What is no folder is not gone through: a link may lead
/// out of the one chosen.
fn is_folder(path: &Path) -> Result<bool, TakeInError> {
    match there(path)? {
        None => Ok(false),
        Some(there) if there.is_dir() => Ok(true),
        Some(there) if there.is_symlink() => {
            Err(io(path, "a link is there, where a folder is to go"))
        }
        Some(_) => Err(io(path, "a file is there, where a folder is to go")),
    }
}

/// The names of `files` whose places in `folder` are taken, each by something that can be replaced.
fn taken(files: &Files, folder: &Path) -> Result<Vec<String>, TakeInError> {
    let mut taken = Vec::new();
    'files: for (name, _) in files {
        for outer in folders_of(name) {
            if !is_folder(&folder.join(outer))? {
                continue 'files;
            }
        }
        let path = folder.join(name);
        match there(&path)? {
            None => {}
            Some(there) if there.is_dir() => {
                return Err(io(
                    &path,
                    "a folder is there, which Studio does not replace",
                ));
            }
            Some(_) => taken.push(name.clone()),
        }
    }
    taken.sort();
    Ok(taken)
}

/// Writes `files` into `folder`, all or none of them. They are moved to their places by `rename`.
fn write(
    files: &Files,
    folder: &Path,
    overwrite: bool,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), TakeInError> {
    // (a link to a folder may be chosen)
    let new = match fs::metadata(folder) {
        Ok(there) if there.is_dir() => false,
        Ok(_) => return Err(io(folder, "it is no folder")),
        Err(e) if e.kind() == ErrorKind::NotFound => true,
        Err(e) => return Err(io(folder, e)),
    };
    if !new {
        let taken = taken(files, folder)?;
        if !taken.is_empty() && !overwrite {
            return Err(TakeInError::Exists(taken));
        }
    }
    let mut moves = Moves {
        rename,
        done: Vec::new(),
        folder: None,
        beside: None,
        kept: false,
    };
    if new {
        fs::create_dir(folder).map_err(|e| io(folder, e))?;
        moves.folder = Some(folder.to_owned());
    }
    let beside = beside(folder)?;
    moves.beside = Some(beside.clone());
    let [ours, theirs] = ["new", "old"].map(|name| beside.join(name));
    for (name, bytes) in files {
        // (the moves that follow take no time: they are not left in the middle)
        if ending::begun() {
            return Err(io(folder, "Studio is closing"));
        }
        if let Some(bytes) = bytes {
            write_new(&ours, name, bytes)?;
        }
    }
    for (name, bytes) in files {
        for outer in folders_of(name) {
            let path = folder.join(outer);
            if !is_folder(&path)? {
                moves.make(&path)?;
            }
        }
        let path = folder.join(name);
        if let Some(there) = there(&path)? {
            // (it came since the folder was looked at)
            if there.is_dir() {
                return Err(io(
                    &path,
                    "a folder is there, which Studio does not replace",
                ));
            }
            if !overwrite {
                return Err(TakeInError::Exists(vec![name.clone()]));
            }
            let old = theirs.join(name);
            folder_for(&old)?;
            moves.go(&path, &old, &path)?;
        }
        if bytes.is_some() {
            moves.go(&ours.join(name), &path, &path)?;
        }
    }
    // (their names are kept in their folders: see `sync_folder_of`)
    let mut folders: Vec<&Path> = Vec::new();
    for done in &moves.done {
        let (Done::Made(place) | Done::Moved { to: place, .. }) = done;
        if let Some(folder) = place.parent()
            && !folders.contains(&folder)
        {
            files::sync_folder_of(place);
            folders.push(folder);
        }
    }
    moves.done.clear();
    moves.folder = None;
    Ok(())
}

/// A new folder inside of `folder`, for the files on their way.
fn beside(folder: &Path) -> Result<PathBuf, TakeInError> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // (one of a Studio that was killed may be there, whose number this one has now)
    loop {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let id = std::process::id();
        let path = folder.join(format!("{ON_THE_WAY}{id}.{number}.tmp"));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io(folder, e)),
        }
    }
}

/// What a Studio that was killed as it took in an archive left in a folder: nothing can take it back
/// then, and it is no file of the user's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    /// The folder of the files that were on their way.
    pub path: PathBuf,
    /// The folder in it with the files of the user's that they were to replace, where there are any.
    pub replaced: Option<PathBuf>,
}

/// What is [`Left`] in `folder`. Nothing is taken into it meanwhile.
pub fn left_in(folder: &Path) -> Vec<Left> {
    let there = fs::read_dir(folder).into_iter().flatten().flatten();
    let left = there.filter(|there| {
        let name = there.file_name();
        let name = name.to_string_lossy();
        let is_folder = there.file_type().is_ok_and(|kind| kind.is_dir());
        is_folder && name.starts_with(ON_THE_WAY) && name.ends_with(".tmp")
    });
    let mut left: Vec<Left> = left
        .map(|there| {
            let path = there.path();
            let old = path.join("old");
            let some = fs::read_dir(&old).is_ok_and(|mut held| held.next().is_some());
            Left {
                replaced: some.then_some(old),
                path,
            }
        })
        .collect();
    left.sort_by(|a, b| a.path.cmp(&b.path));
    left
}

fn folder_for(path: &Path) -> Result<(), TakeInError> {
    match path.parent() {
        Some(folder) => fs::create_dir_all(folder).map_err(|e| io(folder, e)),
        None => Ok(()),
    }
}

/// Writes a file of the archive into the folder of those on their way.
fn write_new(ours: &Path, name: &str, bytes: &[u8]) -> Result<(), TakeInError> {
    let path = ours.join(name);
    folder_for(&path)?;
    let new = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path);
    let written = new.and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    written.map_err(|e| match e.kind() {
        // (nothing else is written there)
        ErrorKind::AlreadyExists => TakeInError::Refused(format!(
            "The archive cannot be taken in here: {name} and another of its files are one file on \
             this computer."
        )),
        _ => io(Path::new(name), e),
    })
}

/// What was done to the folder. It is undone as this goes, unless it was cleared.
struct Moves<R: Fn(&Path, &Path) -> std::io::Result<()>> {
    rename: R,
    done: Vec<Done>,
    /// The folder chosen, where it was made for this.
    folder: Option<PathBuf>,
    /// The folder of the files on their way, which goes at the end.
    beside: Option<PathBuf>,
    /// Whether it stays: it holds a file of the user's that could not be put back.
    kept: bool,
}

enum Done {
    Made(PathBuf),
    Moved { from: PathBuf, to: PathBuf },
}

impl<R: Fn(&Path, &Path) -> std::io::Result<()>> Moves<R> {
    fn make(&mut self, folder: &Path) -> Result<(), TakeInError> {
        fs::create_dir(folder).map_err(|e| io(folder, e))?;
        self.done.push(Done::Made(folder.to_owned()));
        Ok(())
    }

    /// Moves a file; where it cannot, it is said of the file at `of`.
    fn go(&mut self, from: &Path, to: &Path, of: &Path) -> Result<(), TakeInError> {
        if let Err(e) = (self.rename)(from, to) {
            let back = self.undo();
            let why = match back {
                Ok(()) => e.to_string(),
                Err(stuck) => format!("{e}. {stuck}"),
            };
            return Err(io(of, why));
        }
        let (from, to) = (from.to_owned(), to.to_owned());
        self.done.push(Done::Moved { from, to });
        Ok(())
    }

    /// Takes back what was done, the last first; or says which files of the user's are where.
    fn undo(&mut self) -> Result<(), Error> {
        let mut stuck = Vec::new();
        while let Some(done) = self.done.pop() {
            match done {
                Done::Made(folder) => {
                    // (one that holds something else by now stays)
                    let _ = fs::remove_dir(folder);
                }
                Done::Moved { from, to } => {
                    if (self.rename)(&to, &from).is_err() {
                        stuck.push(to.display().to_string());
                    }
                }
            }
        }
        if stuck.is_empty() {
            return Ok(());
        }
        self.kept = true;
        let stuck = stuck.join(", ");
        Err(Error::other(format!(
            "These could not be put back: {stuck}"
        )))
    }
}

impl<R: Fn(&Path, &Path) -> std::io::Result<()>> Drop for Moves<R> {
    fn drop(&mut self) {
        let _ = self.undo();
        if let Some(beside) = self.beside.take()
            && !self.kept
        {
            let _ = fs::remove_dir_all(beside);
        }
        if let Some(folder) = self.folder.take() {
            let _ = fs::remove_dir(folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn all(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
        let mut out = Vec::new();
        let mut due = vec![dir.to_owned()];
        while let Some(dir) = due.pop() {
            for there in fs::read_dir(dir).unwrap() {
                let path = there.unwrap().path();
                out.push((path.clone(), fs::read(&path).ok()));
                if path.is_dir() {
                    due.push(path);
                }
            }
        }
        out.sort();
        out
    }

    fn some() -> Files {
        ["a.json", "maps/deep/b.bin", "study.json"]
            .map(|name| (name.to_owned(), Some(b"new".to_vec())))
            .into()
    }

    #[test]
    fn a_file_that_cannot_take_its_place_takes_back_those_before_it() {
        // (two of the three are there: five moves, any of which may fail)
        for fails in 0..5 {
            let root = tempfile::tempdir().unwrap();
            for name in ["a.json", "study.json"] {
                fs::write(root.path().join(name), "old").unwrap();
            }
            let before = all(root.path());
            let count = Cell::new(0);
            let done = write(&some(), root.path(), true, |from, to| {
                let n = count.replace(count.get() + 1);
                match n == fails {
                    true => Err(Error::other("the disk is gone")),
                    false => fs::rename(from, to),
                }
            });
            match done {
                Err(TakeInError::Io { why, .. }) => assert_eq!(why, "the disk is gone"),
                other => panic!("{other:?}"),
            }
            assert_eq!(all(root.path()), before, "after move {fails}");
        }
        // a new folder goes again with what is in it
        let root = tempfile::tempdir().unwrap();
        let new = root.path().join("new");
        let done = write(&some(), &new, false, |_, _| Err(Error::other("gone")));
        assert!(done.is_err());
        assert_eq!(all(root.path()), []);
    }

    #[test]
    fn a_file_of_the_user_that_cannot_be_put_back_is_kept_and_named() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("a.json"), "old").unwrap();
        let count = Cell::new(0);
        let done = write(&some(), root.path(), true, |from, to| {
            match count.replace(count.get() + 1) {
                0 => fs::rename(from, to),
                _ => Err(Error::other("the disk is gone")),
            }
        });
        let Err(TakeInError::Io { why, .. }) = done else {
            panic!("it is not said");
        };
        let old = all(root.path())
            .into_iter()
            .find(|(_, holds)| holds.as_deref() == Some(b"old"))
            .expect("the file of the user is gone");
        assert!(why.contains(&old.0.display().to_string()), "{why}");
    }

    #[test]
    fn names_are_one_where_the_disk_knows_no_case() {
        let files = |names: [&str; 2]| names.map(|name| (name.to_owned(), Vec::new()));
        for names in [["a.json", "A.JSON"], ["\u{c4}", "\u{e4}"], ["a", "A/b"]] {
            assert_eq!(one_each(&files(names), false), Ok(()));
            let refused = one_each(&files(names), true);
            assert!(matches!(refused, Err(TakeInError::Refused(_))), "{names:?}");
        }
        assert_eq!(one_each(&files(["a.json", "b.json"]), true), Ok(()));
    }
}

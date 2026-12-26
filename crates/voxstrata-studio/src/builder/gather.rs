//! A study and the files it names, gathered from where a page finds them: an address, a ZIP
//! archive, or a folder that the user chose. Whatever is there is not trusted: each file is counted
//! as it is read, and nothing is read of another server or from outside of the folder.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::StreamExt;
use voxstrata_data::BoxFuture;
use voxstrata_doc::builder::{Role, Source, StudyDoc, scene_path};
pub use voxstrata_io::plain::{Room, Unread};

use super::files::{MAX_SCENE, MAX_STUDY, file_name, larger};
use super::memory::{
    Files, Inner, MAX_MODEL_HELD, below, folder_of, is_absolute, join, last_name, resolve,
};
use super::supplied::{self, MAX_MESH_HELD};
use crate::Url;
use crate::reads::pause;
use crate::unzip::{Limits, is_name, unzip_in_pieces};
use crate::zip::Part;
use voxstrata_io::map::MAX_METADATA;

/// The most bytes held of the files a study names, all together.
pub const MAX_SIDE_FILES: u64 = 512 << 20;

/// The most files held of a study, with itself and its scene.
pub const MAX_FILES: usize = 1000;

/// The most that is held of a study.
#[derive(Clone, Copy, Debug)]
pub struct Most {
    /// Of the bytes of a cell model.
    pub model: u64,
    /// Of the bytes of a mesh that was supplied.
    pub mesh: u64,
    /// Of the bytes of the scene it was supplied for.
    pub scene: u64,
    /// Of the bytes of the files it names, all together.
    pub together: u64,
    /// Of files, with itself and its scene.
    pub files: usize,
}

/// What a page holds of one.
const MOST: Most = Most {
    model: MAX_MODEL_HELD,
    mesh: MAX_MESH_HELD,
    scene: MAX_SCENE,
    together: MAX_SIDE_FILES,
    files: MAX_FILES,
};

/// What an archive of a study may hold: as much as is held of one.
pub const ARCHIVE: Limits = Limits {
    files: MAX_FILES,
    bytes: (MAX_SIDE_FILES + MAX_STUDY + MAX_SCENE) as usize,
};

/// How many files of a map are read at once.
const AT_ONCE: usize = 8;

/// The most folders looked into for a study, and how deep.
const MAX_FOLDERS: usize = 200;
const MAX_DEPTH: usize = 3;

/// The most files that are read to find out which is a study.
const MAX_TRIED: usize = 32;

/// What needs a sign-in.
const LOCKED: &str = "The study needs a sign-in: download it and open it as a ZIP.";

/// What a server does whose answer is a redirect.
const SENT_ON: &str = "sends the reader on to another address, and Studio follows none";

/// A file or a folder in a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its name.
    pub name: String,
    /// Whether it is a folder.
    pub folder: bool,
}

/// Where the files of a study are. Paths are written with `/` and begin at its folder.
pub trait Shelf: Send + Sync {
    /// The bytes of the file at `path`, each taken from `room` before it is held.
    fn read<'a>(&'a self, path: &'a str, room: Room<'a>) -> BoxFuture<'a, Result<Part, Unread>>;

    /// What is in the folder at `path` (empty: the first one); none where that is not told.
    fn list<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>>;

    /// The address of the folder, where it is on a server.
    fn root(&self) -> Option<&Url> {
        None
    }
}

/// The files of a ZIP archive.
pub struct Zipped(BTreeMap<String, Part>);

impl Zipped {
    /// The files of the archive `bytes`; or why it is refused, in a sentence.
    pub async fn open(bytes: Part) -> Result<Zipped, String> {
        let files = unzip_in_pieces(&bytes, ARCHIVE, pause).await?;
        Ok(Zipped(
            files
                .into_iter()
                .map(|(name, b)| (name, b.into()))
                .collect(),
        ))
    }
}

impl Shelf for Zipped {
    fn read<'a>(&'a self, path: &'a str, room: Room<'a>) -> BoxFuture<'a, Result<Part, Unread>> {
        let read = match self.0.get(path) {
            None => Err(Unread::Missing),
            Some(bytes) if !room(bytes.len() as u64) => Err(Unread::NoRoom),
            Some(bytes) => Ok(bytes.clone()),
        };
        Box::pin(std::future::ready(read))
    }

    fn list<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>> {
        let start = join(path, "");
        let start = if path.is_empty() { "" } else { &*start };
        let mut entries: Vec<Entry> = Vec::new();
        for file in self.0.keys().filter_map(|file| file.strip_prefix(start)) {
            let (name, folder) = match file.split_once('/') {
                Some((name, _)) => (name, true),
                None => (file, false),
            };
            // (the files of a folder follow each other)
            if entries.last().is_none_or(|last| last.name != name) {
                let name = name.to_owned();
                entries.push(Entry { name, folder });
            }
        }
        Box::pin(std::future::ready(Ok(Some(entries))))
    }
}

/// The folder of a study on a server, read without a token and without cookies.
pub struct Web {
    /// The address of the study.
    study: Url,
    /// Its path in its folder.
    name: String,
    /// The address of that folder, with a `/` at its end.
    root: Url,
}

impl Web {
    /// The folder of the study at `address`, and the path of the study in it; or why that is no
    /// address of a study, in a sentence.
    pub fn new(address: &str) -> Result<(Web, String), String> {
        let no = |why: &str| Err(format!("{address} is no address of a study{why}."));
        let mut study = match Url::parse(address) {
            Ok(url) if matches!(url.scheme(), "http" | "https") => url,
            _ => return no(": one starts with http:// or https://"),
        };
        if !study.username().is_empty() || study.password().is_some() {
            return Err("An address with a user or a password in it is not opened.".into());
        }
        study.set_fragment(None);
        let mut root = study.clone();
        root.set_query(None);
        if let Ok(mut parts) = root.path_segments_mut() {
            parts.pop().push("");
        }
        let mut whole = study.clone();
        whole.set_query(None);
        let name = match below(&root, &whole) {
            Some(name) if is_name(&name) => name,
            _ => return no(": it names no file"),
        };
        let web = Web {
            study,
            name: name.clone(),
            root,
        };
        Ok((web, name))
    }

    /// The address of the file at `path`.
    fn url(&self, path: &str) -> Url {
        if path == self.name {
            return self.study.clone();
        }
        let mut url = self.root.clone();
        if let Ok(mut parts) = url.path_segments_mut() {
            parts.pop_if_empty().extend(path.split('/'));
        }
        url
    }
}

impl Shelf for Web {
    fn read<'a>(&'a self, path: &'a str, room: Room<'a>) -> BoxFuture<'a, Result<Part, Unread>> {
        Box::pin(async move {
            let url = self.url(path);
            voxstrata_io::plain::read(url.as_str(), room)
                .await
                .map(Part::from)
        })
    }

    fn list<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Option<Vec<Entry>>, Unread>> {
        Box::pin(std::future::ready(Ok(None)))
    }

    fn root(&self) -> Option<&Url> {
        Some(&self.root)
    }
}

/// Room for a number of bytes, each taken once.
struct Left(AtomicU64);

impl Left {
    fn new(bytes: u64) -> Left {
        Left(AtomicU64::new(bytes))
    }

    fn take(&self, bytes: u64) -> bool {
        let less = |left: u64| left.checked_sub(bytes);
        let taken = self
            .0
            .try_update(Ordering::Relaxed, Ordering::Relaxed, less);
        taken.is_ok()
    }
}

/// Reads one of the two files of a study, which hold at most `limit` bytes; or says why not, in a
/// sentence. `what` is what it is.
async fn read_json(
    shelf: &dyn Shelf,
    path: &str,
    limit: u64,
    what: &str,
) -> Result<Vec<u8>, Option<String>> {
    let left = Left::new(limit);
    let read = shelf.read(path, &|bytes| left.take(bytes)).await;
    let named = || {
        shelf
            .root()
            .map_or_else(|| path.into(), |root| below_words(root, path))
    };
    read.map(|bytes| bytes.to_vec()).map_err(|why| match why {
        Unread::Missing => None,
        Unread::Locked => Some(LOCKED.into()),
        Unread::NoRoom => Some(format!("{path} is {}.", larger(limit, what))),
        Unread::Elsewhere => Some(format!(
            "{} is not opened: its server {SENT_ON}. Give the address it is at.",
            named()
        )),
        Unread::Failed(why) => Some(why),
    })
}

/// The file at `path` of the folder `root`, as a message names it.
fn below_words(root: &Url, path: &str) -> String {
    format!("{root}{path}")
}

/// The studies on `shelf`: the `study.json` at its root, or every one there is, in the order of
/// their paths. An error, in a sentence, where there is none.
pub async fn candidates(shelf: &dyn Shelf) -> Result<Vec<String>, String> {
    let unread = |why: Unread| match why {
        Unread::Failed(why) => why,
        _ => "The folder cannot be read.".to_owned(),
    };
    let mut studies = Vec::new();
    let mut others = Vec::new();
    let mut folders = vec![(String::new(), 0)];
    let mut looked = 0;
    while let Some((folder, depth)) = folders.pop() {
        looked += 1;
        let entries = shelf.list(&folder).await.map_err(unread)?;
        for entry in entries.unwrap_or_default() {
            let path = join(&folder, &entry.name);
            // (a Mac packs what it knows of a file beside it: __MACOSX/._study.json)
            if entry.name.starts_with('.') || entry.name == "__MACOSX" {
                continue;
            }
            if entry.folder {
                // (a store is a folder of thousands of files)
                let store = entry.name.ends_with(".zarr");
                if !store && depth < MAX_DEPTH && looked + folders.len() < MAX_FOLDERS {
                    folders.push((path, depth + 1));
                }
            } else if path == "study.json" {
                return Ok(vec![path]);
            } else if is_called_study(&entry.name) {
                studies.push(path);
            } else if entry.name.ends_with(".json") && others.len() < MAX_TRIED {
                others.push(path);
            }
        }
    }
    if studies.is_empty() {
        // one that is called as no study is known by what it says it is
        for path in others {
            let read = read_json(shelf, &path, MAX_STUDY, "a study").await;
            let bytes = read.unwrap_or_default();
            if scene_path(&Source {
                name: path.clone(),
                bytes,
            })
            .is_ok()
            {
                studies.push(path);
            }
            pause().await;
        }
    }
    studies.sort();
    match studies.is_empty() {
        true => Err("There is no study in it: Studio looks for a study.json.".into()),
        false => Ok(studies),
    }
}

/// Whether a file of this name is one of a study.
pub(crate) fn is_called_study(name: &str) -> bool {
    name == "study.json" || name.ends_with(".study.json")
}

/// The study at `study` on `shelf`, with the files it names; or why it does not open, in a
/// sentence. A side file that is not read is said in its check: the study opens without it.
pub async fn gather(shelf: &dyn Shelf, study: &str) -> Result<(StudyDoc, Files), String> {
    gather_within(shelf, study, &MOST).await
}

/// The same, holding at most `most`.
pub async fn gather_within(
    shelf: &dyn Shelf,
    study: &str,
    most: &Most,
) -> Result<(StudyDoc, Files), String> {
    let name = |path: &str| file_name(path.as_ref());
    let bytes = read_json(shelf, study, MAX_STUDY, "a study").await;
    let source = Source {
        name: name(study),
        bytes: bytes.map_err(|why| {
            why.unwrap_or_else(|| match shelf.root() {
                Some(root) => format!("There is no file {}.", below_words(root, study)),
                None => format!("There is no file {study}."),
            })
        })?,
    };
    let sentence = |e: voxstrata_doc::builder::ReadError| super::files::with_stop(&e.to_string());
    let written = scene_path(&source).map_err(sentence)?;
    let mut files = Inner::new(study, shelf.root().cloned());
    let scene = resolve(folder_of(study), &written, shelf.root());
    let scene = scene.map_err(|why| {
        format!(
            "{} names the scene {written}, which is not opened: {why}.",
            source.name
        )
    })?;
    let bytes = read_json(shelf, &scene, MAX_SCENE, "a scene").await;
    let scene = Source {
        name: name(&scene),
        bytes: bytes.map_err(|why| {
            why.unwrap_or_else(|| {
                let study = &source.name;
                format!("{study} names the scene {written}, which is not there.")
            })
        })?,
    };
    let doc = StudyDoc::read(source, scene).map_err(sentence)?;
    pause().await;

    let mut held = Held {
        most,
        left: Left::new(most.together),
        count: 2,
    };
    for (file, path) in files.named(&doc) {
        let path = path.to_string_lossy().into_owned();
        if is_absolute(&path) {
            // (Save writes such a path as the name of its file: it goes along if it is here)
            let beside = join(folder_of(study), last_name(&path));
            let there = match resolve("", &beside, None) {
                Ok(there) if shelf.root().is_none() => there,
                _ => continue,
            };
            let own = held.own(file.role);
            let _ = hold(shelf, &mut files, file.role, own, &there, &mut held).await;
            continue;
        }
        if resolve("", &path, shelf.root()).is_err() || files.holds(&path) {
            continue;
        }
        let own = held.own(file.role);
        let done = hold(shelf, &mut files, file.role, own, &path, &mut held).await;
        if let Err(why) = done {
            files.refuse(path, why);
        }
    }
    // (a server is asked for what the study names, and lists nothing else)
    if shelf.root().is_none() && supplied::is_meshed_elsewhere(&doc) {
        for (name, own) in [
            (supplied::MESH, (most.mesh, "a mesh in a page")),
            (supplied::SCENE, (most.scene, "a scene")),
        ] {
            let path = join(folder_of(study), name);
            let done = hold(shelf, &mut files, Role::Mesh, Some(own), &path, &mut held).await;
            let is_held = done.is_ok() && files.holds(&path);
            if let Err(why) = done {
                files.refuse(path, why);
            }
            // (the scene is of no use without the mesh)
            if !is_held {
                break;
            }
        }
    }
    Ok((doc, files.into()))
}

/// What is held of a study so far.
struct Held<'a> {
    most: &'a Most,
    /// The room there is for more bytes.
    left: Left,
    count: usize,
}

/// The most bytes of one file, and what it is called where it has more.
type Own = (u64, &'static str);

impl Held<'_> {
    /// The limit that a `role` has of its own.
    fn own(&self, role: Role) -> Option<Own> {
        (role == Role::CellModel).then_some((self.most.model, "a cell model in a page"))
    }
}

/// Why a file is not held, as words that follow a colon; nothing where there is none.
fn unheld(why: Unread, limit: Option<Own>, most: &Most) -> Option<String> {
    Some(match why {
        Unread::Missing => return None,
        Unread::Locked => "it needs a sign-in. Download the study and open it as a ZIP".into(),
        Unread::NoRoom => match limit {
            Some((limit, what)) => format!("it is {}", larger(limit, what)),
            None => format!(
                "with it the files of the study are more than {} MiB, the most Studio holds",
                most.together >> 20
            ),
        },
        Unread::Elsewhere => format!("its server {SENT_ON}"),
        Unread::Failed(why) => why.trim_end_matches('.').to_owned(),
    })
}

/// Holds the file or the folder at `path`, a `role`, as far as there is room `left` and within its
/// `limit`; or says why not. One that is not there is none, which is no error here.
async fn hold(
    shelf: &dyn Shelf,
    files: &mut Inner,
    role: Role,
    limit: Option<Own>,
    path: &str,
    so_far: &mut Held<'_>,
) -> Result<(), String> {
    let Held { most, left, count } = so_far;
    let most = *most;
    let named = match role {
        Role::Map | Role::Vessels => {
            let room = most.files.saturating_sub(*count);
            files_in(shelf, role, path, room, most).await?
        }
        _ => vec![path.to_owned()],
    };
    if *count + named.len() > most.files {
        return Err(too_many(most));
    }
    let own = Left::new(limit.map_or(u64::MAX, |(limit, _)| limit));
    let over_own = std::sync::atomic::AtomicBool::new(false);
    let taken = AtomicU64::new(0);
    let room = |bytes: u64| {
        let fits = own.take(bytes);
        over_own.fetch_or(!fits, Ordering::Relaxed);
        let fits = fits && left.take(bytes);
        taken.fetch_add(if fits { bytes } else { 0 }, Ordering::Relaxed);
        fits
    };
    let room: Room<'_> = &room;
    // (boxed one by one: what the compiler knows of a mapped iterator is not enough for a thread)
    let mut reads: Vec<BoxFuture<'_, (&String, Result<Part, Unread>)>> = Vec::new();
    for path in &named {
        let read = shelf.read(path, room);
        reads.push(Box::pin(async move { (path, read.await) }));
    }
    let mut reads = futures_util::stream::iter(reads).buffered(AT_ONCE);
    let mut held = Vec::new();
    while let Some((path, read)) = reads.next().await {
        match read {
            Ok(bytes) => held.push((path.clone(), bytes)),
            Err(why) => {
                let limit = limit.filter(|_| over_own.load(Ordering::Relaxed));
                if let Some(why) = unheld(why, limit, most) {
                    // (all that was read of it is let go, the part of this file too)
                    drop(reads);
                    left.0
                        .fetch_add(taken.load(Ordering::Relaxed), Ordering::Relaxed);
                    return Err(why);
                }
            }
        }
    }
    *count += held.len();
    for (path, bytes) in held {
        files.hold(path, bytes);
    }
    Ok(())
}

fn too_many(most: &Most) -> String {
    format!(
        "with it the study is of more than {} files, the most Studio holds",
        most.files
    )
}

/// The paths of the files in the folder `path`, a `role`, at most `room`; or why they are not
/// told. Of a map on a server, which lists none, those its metadata tell of.
async fn files_in(
    shelf: &dyn Shelf,
    role: Role,
    path: &str,
    room: usize,
    most: &Most,
) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    let mut folders = vec![path.to_owned()];
    while let Some(folder) = folders.pop() {
        let listed = match shelf.list(&folder).await {
            Ok(listed) => listed,
            Err(why) => return unheld(why, None, most).map_or(Ok(Vec::new()), Err),
        };
        let Some(entries) = listed else {
            return match role {
                Role::Map => map_files(shelf, path, room, most).await,
                _ => Err(
                    "a server does not tell the files of a folder. Download the study and \
                          open it as a ZIP"
                        .into(),
                ),
            };
        };
        for entry in entries {
            let path = join(&folder, &entry.name);
            match entry.folder {
                true => folders.push(path),
                false => files.push(path),
            }
            if files.len() + folders.len() > room {
                return Err(too_many(most));
            }
        }
    }
    files.sort();
    Ok(files)
}

/// The files of the map in the folder `path` on a server, by what its metadata say.
async fn map_files(
    shelf: &dyn Shelf,
    path: &str,
    room: usize,
    most: &Most,
) -> Result<Vec<String>, String> {
    for name in ["zarr.json", ".zarray"] {
        let at = join(path, name);
        // (read here to know its chunks alone: it is held with them)
        let own = Left::new(MAX_METADATA);
        let meta = match shelf.read(&at, &|bytes| own.take(bytes)).await {
            Ok(meta) => meta,
            Err(Unread::NoRoom) => {
                let what = "the metadata of a map";
                return Err(format!("its {name} is {}", larger(MAX_METADATA, what)));
            }
            Err(why) => match unheld(why, None, most) {
                Some(why) => return Err(why),
                None => continue,
            },
        };
        let chunks = voxstrata_io::map::files_of(name, &meta, room.saturating_sub(3))?;
        let more = [".zattrs", ".zgroup"]
            .into_iter()
            .filter(|_| name == ".zarray");
        let mut files = vec![at];
        files.extend(more.map(|name| join(path, name)));
        files.extend(chunks.iter().map(|chunk| join(path, chunk)));
        return Ok(files);
    }
    Ok(Vec::new())
}

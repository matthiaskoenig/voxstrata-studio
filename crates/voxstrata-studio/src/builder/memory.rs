//! The files of a study where there is no disk: those it names, held by their paths in the folder
//! or the archive they came from.
//!
//! A path is written with `/`, begins at that folder and never leads out of it. What cannot be
//! such a path (one that is absolute, or on another server) is held by no file, and the check of
//! the study says why.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use voxstrata_data::sbml::CellModel;
use voxstrata_data::{BoxFuture, DataError};
use voxstrata_doc::builder::facts::{Facts, FileFact};
use voxstrata_doc::builder::{Role, SideFile, StudyDoc};
use voxstrata_doc::command::Part as Of;
use voxstrata_io::map::{self, Fault};
use voxstrata_io::zarr3::{ByteRange, Store};

use super::files::{self, SaveError, larger, with_stop};
use crate::Url;
use crate::unzip::is_name;
use crate::zip::Part;

/// The most bytes read of a cell model that is held in memory. A page parses it between two of its
/// pictures, in the 4 GB it has at most. 16 MiB of nothing but the smallest elements stop Chrome's
/// window once for 0.9 s and take 430 MB, and 16 MiB of 330 000 parameters 0.4 s and 310 MB; the
/// 64 MiB read from a disk would take four times that.
pub const MAX_MODEL_HELD: u64 = 16 << 20;

/// The files of a study, held in memory. A clone is the same files.
#[derive(Clone, Debug, Default)]
pub struct Files(Arc<Inner>);

/// What [`Files`] holds.
#[derive(Debug, Default)]
pub(crate) struct Inner {
    /// The path of the study.
    study: String,
    held: BTreeMap<String, Part>,
    /// Why these are not held, though they were looked for.
    refused: BTreeMap<String, String>,
    /// The folder on a server that the paths begin at.
    root: Option<Url>,
    /// The cell models that were read.
    models: Mutex<BTreeMap<String, Result<Arc<CellModel>, String>>>,
}

/// (Their bytes are not compared: the files of one study are held once.)
impl PartialEq for Files {
    fn eq(&self, other: &Files) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Files {}

/// The folder of the file `path`: empty for the first one.
pub(crate) fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// `name` in the folder `folder`.
pub(crate) fn join(folder: &str, name: &str) -> String {
    match folder {
        "" => name.into(),
        _ => format!("{folder}/{name}"),
    }
}

/// Whether `path` begins at the root of a disk, of any system.
pub(crate) fn is_absolute(path: &str) -> bool {
    let mut chars = path.chars();
    let drive = chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.next() == Some(':');
    path.starts_with(['/', '\\']) || drive && matches!(chars.next(), None | Some('/' | '\\'))
}

/// The name of the file at the absolute path `path`, of any system.
pub(crate) fn last_name(path: &str) -> &str {
    let path = path.trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\', ':']).next().unwrap_or(path)
}

/// The path from the folder `folder` to `path`, both from the same root.
pub(crate) fn relative(folder: &str, path: &str) -> String {
    let split = |path: &str| -> Vec<String> {
        let parts = path.split('/').filter(|part| !part.is_empty());
        parts.map(str::to_owned).collect()
    };
    let (from, to) = (split(folder), split(path));
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..".to_owned(), from.len() - same);
    up.chain(to[same..].iter().cloned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The text of a segment of an address without its escapes; none where that is no text.
fn unescaped(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = bytes[at] == b'%';
        let hex = segment.get(at + 1..at + 3).filter(|_| escaped);
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// The path below the folder `root` that `url` leads to; none where it leads elsewhere.
pub(crate) fn below(root: &Url, url: &Url) -> Option<String> {
    if root.origin() != url.origin() {
        return None;
    }
    let path = url.path().strip_prefix(root.path())?;
    let parts: Option<Vec<String>> = path.split('/').map(unescaped).collect();
    Some(parts?.join("/"))
}

/// Where the path `written` leads, seen from the folder `folder`; or why it leads to no file that
/// is held, as words that follow a colon.
pub(crate) fn resolve(folder: &str, written: &str, root: Option<&Url>) -> Result<String, String> {
    let (mut parts, written) = match Url::parse(written) {
        Ok(url) if written.contains("://") => {
            let Some(root) = root else {
                let why = "it is an address, and only files beside the study are read. Download \
                           it into the study's folder";
                return Err(why.into());
            };
            match below(root, &url) {
                Some(path) => (Vec::new(), path),
                None if matches!(url.scheme(), "http" | "https")
                    && url.origin() != root.origin() =>
                {
                    return Err(format!(
                        "it is on {}, another server than the study's, which is on {}",
                        url.origin().ascii_serialization(),
                        root.origin().ascii_serialization()
                    ));
                }
                None if url.origin() == root.origin() => return Err(LEADS_OUT.into()),
                None => return Err(format!("no file is read from a {}: address", url.scheme())),
            }
        }
        _ if is_absolute(written) => {
            let why = "it is an absolute path, and a page reads only what is beside the study";
            return Err(why.into());
        }
        _ => {
            let folders = folder.split('/').filter(|part| !part.is_empty());
            (folders.map(str::to_owned).collect(), written.to_owned())
        }
    };
    if written.contains('\\') {
        return Err("it is written with a backslash. Write / between its folders".into());
    }
    for part in written.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop().ok_or(LEADS_OUT)?;
            }
            name if is_name(name) => parts.push(name.to_owned()),
            _ => return Err("it is no name of a file on every computer".into()),
        }
    }
    match parts.is_empty() {
        true => Err("it is a folder".into()),
        false => Ok(parts.join("/")),
    }
}

const LEADS_OUT: &str = "it leads out of the folder of the study";

impl Inner {
    /// No files yet but the study at `study`, of the folder `root` on a server where it is of one.
    pub(crate) fn new(study: &str, root: Option<Url>) -> Inner {
        Inner {
            study: study.into(),
            root,
            ..Inner::default()
        }
    }

    pub(crate) fn hold(&mut self, path: String, bytes: Part) {
        self.held.insert(path, bytes);
    }

    /// Whether something is held at `path`.
    pub(crate) fn holds(&self, path: &str) -> bool {
        self.at(path).next().is_some()
    }

    pub(crate) fn refuse(&mut self, path: String, why: String) {
        self.refused.insert(path, why);
    }

    /// The files at `path`, or in the folder there.
    fn at(&self, path: &str) -> impl Iterator<Item = (&String, &Part)> {
        let folder = format!("{path}/");
        let one = self.held.get_key_value(path).into_iter();
        let start = std::ops::Bound::Included(folder.clone());
        let many = self.held.range((start, std::ops::Bound::Unbounded));
        one.chain(many.take_while(move |(path, _)| path.starts_with(&folder)))
    }

    /// Where the scene of `study` is, or why nowhere.
    pub(crate) fn scene_of(&self, study: &serde_json::Value) -> Result<String, String> {
        let scene = study["scene"].as_str().unwrap_or_default();
        resolve(folder_of(&self.study), scene, self.root.as_ref())
    }

    /// The path of each file `doc` names but its scene. One that leads nowhere is as it is written.
    pub(crate) fn named(&self, doc: &StudyDoc) -> Vec<(SideFile, PathBuf)> {
        let scene = self.scene_of(doc.value(Of::Study));
        let scene = scene.unwrap_or_else(|_| self.study.clone());
        let files = doc.side_files().into_iter();
        let files = files.filter(|file| file.role != Role::Scene);
        files
            .map(|file| {
                let folder = folder_of(match file.beside {
                    Of::Study => &self.study,
                    Of::Scene => &scene,
                });
                let path = resolve(folder, &file.path, self.root.as_ref());
                let path = path.unwrap_or_else(|_| file.path.clone());
                (file, PathBuf::from(path))
            })
            .collect()
    }
}

impl From<Inner> for Files {
    fn from(inner: Inner) -> Files {
        Files(Arc::new(inner))
    }
}

impl Files {
    /// The files `held`, of the study at `study`, which came from the folder `root` on a server
    /// where they did.
    pub(crate) fn of(study: &str, root: Option<Url>, held: BTreeMap<String, Part>) -> Files {
        Files::from(Inner {
            held,
            ..Inner::new(study, root)
        })
    }

    /// The path of the study.
    pub fn study(&self) -> &str {
        &self.0.study
    }

    /// The folder on a server that they came from.
    pub(crate) fn root(&self) -> Option<&Url> {
        self.0.root.as_ref()
    }

    /// The bytes of the file at `path`.
    pub fn get(&self, path: &str) -> Option<&Part> {
        self.0.held.get(path)
    }

    /// Why the file at `path` is not held, though it was looked for.
    pub(crate) fn refused(&self, path: &str) -> Option<&str> {
        self.0.refused.get(path).map(String::as_str)
    }

    /// The paths of the files; the study and its scene are not among them.
    pub fn paths(&self) -> Vec<&str> {
        self.0.held.keys().map(String::as_str).collect()
    }

    /// The files.
    pub(crate) fn all(&self) -> &BTreeMap<String, Part> {
        &self.0.held
    }

    /// The files at `path`, or in the folder there.
    pub(crate) fn at(&self, path: &str) -> impl Iterator<Item = (&String, &Part)> {
        self.0.at(path)
    }

    /// Where the scene of `doc` is, or why nowhere.
    pub(crate) fn scene_of(&self, doc: &StudyDoc) -> Result<String, String> {
        self.0.scene_of(doc.value(Of::Study))
    }

    /// The path of each file `doc` names but its scene. One that leads nowhere is as it is written.
    pub fn named(&self, doc: &StudyDoc) -> Vec<(SideFile, PathBuf)> {
        self.0.named(doc)
    }
}

impl Inner {
    /// What is known of `file`, which leads to `path`, and the cell model where it is one.
    async fn look(
        &self,
        file: &SideFile,
        path: &str,
    ) -> Result<(FileFact, Option<Arc<CellModel>>), String> {
        // (one that leads nowhere is there as it is written: it is said why)
        resolve("", path, self.root.as_ref())?;
        if let Some(why) = self.refused.get(path) {
            return Err(why.clone());
        }
        let folder = matches!(file.role, Role::Map | Role::Vessels);
        if self.at(path).next().is_none() {
            return Ok((FileFact::Missing, None));
        }
        match (folder, self.held.contains_key(path)) {
            (true, true) => return Err("it is a file, not a folder".into()),
            (false, false) => return Err("it is a folder, not a file".into()),
            _ => {}
        }
        match file.role {
            Role::CellModel => Ok((FileFact::Found, Some(self.model(path)?))),
            Role::Map => match map::check(&self.store(path)).await {
                None => Ok((FileFact::Found, None)),
                Some(Fault::Run(why)) => Err(why),
                Some(Fault::Drawing(why)) => Ok((FileFact::NotDrawn(with_stop(&why)), None)),
            },
            _ => Ok((FileFact::Found, None)),
        }
    }

    /// The names in the cell model at `path`, which is read once.
    fn model(&self, path: &str) -> Result<Arc<CellModel>, String> {
        let mut models = self.models.lock().unwrap_or_else(|e| e.into_inner());
        let read = || {
            let bytes = &self.held[path];
            if bytes.len() as u64 > MAX_MODEL_HELD {
                let what = "a cell model in a page";
                return Err(format!("it is {}", larger(MAX_MODEL_HELD, what)));
            }
            let model = voxstrata_io::sbml::read(bytes).map_err(|e| e.to_string())?;
            Ok(Arc::new(model))
        };
        models.entry(path.into()).or_insert_with(read).clone()
    }

    /// The files in the folder `folder`, as a store.
    fn store(&self, folder: &str) -> Held {
        let files = self.at(folder).filter_map(|(path, bytes)| {
            let key = path.strip_prefix(folder)?.strip_prefix('/')?;
            Some((key.to_owned(), bytes.clone()))
        });
        Held(files.collect())
    }
}

fn text_of(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Files held in memory, as a store reads them.
struct Held(BTreeMap<String, Part>);

impl Store for Held {
    fn get<'a>(
        &'a self,
        key: &'a str,
        range: ByteRange,
    ) -> BoxFuture<'a, Result<Option<Vec<u8>>, DataError>> {
        let bytes = self.0.get(key).map(|bytes| {
            let all = bytes.len();
            let at = |v: u64| usize::try_from(v).unwrap_or(all).min(all);
            let (start, end) = match range {
                ByteRange::All => (0, all),
                ByteRange::At { start, len } => (at(start), at(start.saturating_add(len))),
                ByteRange::Suffix(n) => (all - at(n), all),
            };
            bytes[start..end].to_vec()
        });
        Box::pin(std::future::ready(Ok(bytes)))
    }
}

/// The files as [`super::Builder`] looks at them. They are opened and saved another way
/// ([`super::gather`], [`super::archive`]).
impl files::Files for Files {
    fn open(&self, path: PathBuf) -> BoxFuture<'static, Result<StudyDoc, String>> {
        let why = format!("{} is on no disk.", path.display());
        Box::pin(std::future::ready(Err(why)))
    }

    fn save(
        &self,
        files: Vec<(PathBuf, Vec<u8>)>,
        _: Vec<Vec<u8>>,
    ) -> BoxFuture<'static, Result<(), SaveError>> {
        let path = files.into_iter().next().unwrap_or_default().0;
        Box::pin(std::future::ready(Err(SaveError::Failed {
            path,
            why: "it is on no disk".into(),
            written: Vec::new(),
        })))
    }

    fn facts(&self, files: Vec<(SideFile, PathBuf)>) -> BoxFuture<'static, Facts> {
        let held = self.0.clone();
        Box::pin(async move {
            let mut facts = Facts::default();
            for (file, path) in files {
                let fact = match held.look(&file, &text_of(&path)).await {
                    Ok((fact, model)) => {
                        facts.model = model.or(facts.model.take());
                        fact
                    }
                    Err(why) => FileFact::Unreadable(with_stop(&why)),
                };
                facts.files.insert(file.at, fact);
            }
            facts
        })
    }

    fn map(&self, path: PathBuf) -> Option<Arc<dyn Store>> {
        Some(Arc::new(self.0.store(&text_of(&path))))
    }
}

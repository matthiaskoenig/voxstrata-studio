//! The mesh of a scene made on this machine: `voxstrata mesh` as a supervised process
//! ([`crate::process`]), and the store of the meshes made.
//!
//! # The store
//!
//! It is the folder [`MESHES`] in the folder of runs, with a folder for each mesh. The name of
//! that is its key: 64 hexadecimal digits, which whoever starts a build makes of all that the mesh
//! depends on. In it are `mesh.json` and what else the simulator wrote, `scene.json`, and
//! `mesh.log`, what it said.
//!
//! A mesh is made in a folder beside those, whose name begins with `.studio-mesh-`, and gets its
//! own name once the simulator ended well and the [`Check`] of who started the build found it to be
//! the mesh of that key: a folder of a key holds a whole mesh of it, whenever Studio ends. A file
//! beside the first, with the same name and `.lock` after it, is locked as long as the build goes.
//! The system takes the lock from a Studio that was killed, so the next build knows what was left
//! behind and removes it, and leaves alone what another window builds. Two windows that build the
//! same mesh each do so in a folder of their own: the first to end gives the mesh its place, and
//! the second takes that one.
//!
//! # The thread
//!
//! [`MeshRun::start`], [`MeshRun::take`] and [`MeshRun::stop`] wait for nothing. A build has a
//! thread, which does its files, starts the process and tells the end. As Studio ends,
//! [`crate::process::finish`] stops the process and [`finish_within`] waits for the files.

use std::collections::{BTreeSet, VecDeque};
use std::fs::{File, TryLockError};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::find::Stop;
use crate::process::{
    Ended, KEPT_LINES, Launch, Process, ProcessEvent, StartError, Stream, Wake, plain,
};
use crate::run::local::write;
use crate::said::{Said, how};

/// The name of the store of meshes in the folder of runs.
pub const MESHES: &str = "meshes";

/// The file of a mesh in its folder.
pub const MESH: &str = "mesh.json";

/// How long a mesher has to end once it is stopped. What it made is thrown away then, so it has
/// nothing to do that is worth the wait for a run ([`crate::process::KILL_AFTER`]); and as Studio
/// ends, there is time left to clear its folder.
pub const KILL_AFTER: Duration = Duration::from_secs(3);

/// How often a store that another window takes away is made again.
const TRIES: usize = 100;

/// What the name of a folder begins with in which a mesh is made.
const MAKING: &str = ".studio-mesh-";

/// What follows the name of such a folder in that of its lock.
const LOCK: &str = ".lock";

/// What a build tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshEvent {
    /// A line of the simulator, as text alone.
    Log(String),
    /// The mesh is made, or was there already: its `mesh.json`. The last it tells.
    Made(PathBuf),
    /// It was stopped, and nothing is left of it. The last it tells.
    Stopped,
    /// There is no mesh: why, in a sentence. The last it tells.
    Failed(String),
}

/// Looks whether what a simulator made is the mesh of its key: it gets the folder in which that was
/// made, and is asked on the thread of the build once the simulator ended well. A sentence says why
/// it is not. What takes long asks the second argument, and gives up once that says no: the build is
/// stopped then, whatever it returns. A program it waits for is asked with the third, which a stop
/// of the build ends.
pub type Check = Box<dyn FnOnce(&Path, &dyn Fn() -> bool, &Stop) -> Result<(), String> + Send>;

/// The build of one mesh. Dropping it stops it and returns at once.
pub struct MeshRun(Arc<Shared>);

struct Shared {
    state: Mutex<State>,
    /// Told when the thread of the build is to look again.
    changed: Condvar,
    wake: Wake,
    /// Ends the program the look at the mesh waits for.
    looking: Stop,
}

#[derive(Default)]
struct State {
    events: VecDeque<MeshEvent>,
    /// How many of them are lines of the log.
    logs: usize,
    /// Whether the process said something since the thread of the build looked.
    said: bool,
    stopping: bool,
    /// Its simulator, once it is started.
    process: Option<Arc<Process>>,
    /// Whether its end was told.
    ended: bool,
}

impl MeshRun {
    /// Make the mesh of `scene`, whose paths are absolute, with `simulator`, in the folder `dir`:
    /// that of its key in the store. It gets there only when `check` finds it to be the mesh of that
    /// key. Nothing is started where `dir` holds a mesh. `wake` is called, from any thread, when
    /// there is something to take; it must return soon.
    pub fn start(
        simulator: PathBuf,
        scene: Value,
        dir: PathBuf,
        check: Check,
        wake: Wake,
    ) -> MeshRun {
        MeshRun::start_killing(simulator, scene, dir, check, wake, KILL_AFTER)
    }

    /// [`MeshRun::start`] with a simulator that is killed `kill_after` a stop it does not obey,
    /// for tests.
    pub fn start_killing(
        simulator: PathBuf,
        scene: Value,
        dir: PathBuf,
        check: Check,
        wake: Wake,
        kill_after: Duration,
    ) -> MeshRun {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            changed: Condvar::new(),
            wake,
            looking: Stop::default(),
        });
        let build = shared.clone();
        let going = Going::begin();
        let thread = std::thread::Builder::new().name("mesh".to_owned());
        let started = thread.spawn(move || {
            // whatever happens, the build ends
            let made =
                AssertUnwindSafe(|| make(&build, simulator, &scene, &dir, check, kill_after));
            let end = catch_unwind(made).unwrap_or_else(|_| {
                MeshEvent::Failed("The mesh was given up, by a fault of Studio.".to_owned())
            });
            drop(going);
            build.end(end);
        });
        if let Err(e) = started {
            shared.end(MeshEvent::Failed(format!(
                "The mesher does not start: {e}."
            )));
        }
        MeshRun(shared)
    }

    /// What it told since the last call. At most [`KEPT_LINES`] lines are kept between two calls.
    pub fn take(&self) -> Vec<MeshEvent> {
        let mut state = self.0.lock();
        state.logs = 0;
        std::mem::take(&mut state.events).into()
    }

    /// Stop it and return at once; its end comes as [`MeshEvent::Stopped`].
    pub fn stop(&self) {
        self.0.stop();
    }

    /// Whether its end is still to come.
    pub fn goes(&self) -> bool {
        !self.0.lock().ended
    }
}

impl Drop for MeshRun {
    fn drop(&mut self) {
        self.0.stop();
    }
}

impl Shared {
    /// (Also after a panic of a thread that held it: a build must be stopped all the same.)
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn stop(&self) {
        let process = {
            let mut state = self.lock();
            state.stopping = true;
            state.process.clone()
        };
        if let Some(process) = process {
            process.stop();
        }
        self.looking.stop();
    }

    fn stopping(&self) -> bool {
        self.lock().stopping || ENDING.load(Ordering::Relaxed)
    }

    /// The simulator is there: it runs, or it is stopped where a stop came meanwhile.
    fn runs(&self, process: &Arc<Process>) {
        let stopping = {
            let mut state = self.lock();
            state.process = Some(process.clone());
            state.stopping
        };
        if stopping {
            process.stop();
        }
    }

    fn log(&self, lines: Vec<String>) {
        let mut state = self.lock();
        for line in lines {
            state.logs += 1;
            state.events.push_back(MeshEvent::Log(line));
            if state.logs > KEPT_LINES {
                // (until the end there is nothing but lines)
                state.events.pop_front();
                state.logs -= 1;
            }
        }
        drop(state);
        (self.wake)();
    }

    /// The process said something.
    fn said(&self) {
        self.lock().said = true;
        self.changed.notify_all();
    }

    /// Wait until the process said something.
    fn wait(&self) {
        let waited = self.changed.wait_while(self.lock(), |state| !state.said);
        waited.unwrap_or_else(PoisonError::into_inner).said = false;
    }

    fn end(&self, end: MeshEvent) {
        let process = {
            let mut state = self.lock();
            state.events.push_back(end);
            state.ended = true;
            state.process.take()
        };
        // (after a panic this stops it)
        drop(process);
        (self.wake)();
    }
}

/// How many builds have files under way.
static GOING: Mutex<usize> = Mutex::new(0);

/// Whether Studio ends: no build goes on then.
static ENDING: AtomicBool = AtomicBool::new(false);

/// Told of each that has none any more.
static GONE: Condvar = Condvar::new();

fn going() -> MutexGuard<'static, usize> {
    GOING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A build with files under way, until it is dropped.
struct Going(());

impl Going {
    fn begin() -> Going {
        *going() += 1;
        Going(())
    }
}

impl Drop for Going {
    fn drop(&mut self) {
        *going() -= 1;
        GONE.notify_all();
    }
}

/// Wait until every build has cleared away its files, for the time `within` at most. It is for the
/// end of Studio, after [`crate::process::finish`] stopped what makes them; no build goes on from
/// then on.
pub fn finish_within(within: Duration) {
    ENDING.store(true, Ordering::Relaxed);
    let waited = GONE.wait_timeout_while(going(), within, |going| *going > 0);
    drop(waited);
}

/// Make the mesh of `scene` in `dir`: how it ended.
fn make(
    shared: &Arc<Shared>,
    simulator: PathBuf,
    scene: &Value,
    dir: &Path,
    check: Check,
    kill_after: Duration,
) -> MeshEvent {
    let said = |path: &Path, e| {
        MeshEvent::Failed(format!(
            "The folder {} cannot be made: {e}.",
            path.display()
        ))
    };
    // (the simulator runs in another folder than Studio)
    let dir = match std::path::absolute(dir) {
        Ok(dir) => dir,
        Err(e) => return said(dir, e),
    };
    let made = dir.join(MESH);
    if made.is_file() {
        return MeshEvent::Made(made);
    }
    let store = dir.parent().unwrap_or(&dir);
    clear_left(store);
    if shared.stopping() {
        return MeshEvent::Stopped;
    }
    let making = match Making::begin(store) {
        Ok(making) => making,
        Err(e) => return said(store, e),
    };
    let ended = run(shared, simulator, scene, &making.folder, kill_after);
    let goes_on = || !shared.stopping();
    let ended =
        ended.map(|ended| ended.and_then(|()| check(&making.folder, &goes_on, &shared.looking)));
    let ended = match ended {
        _ if shared.stopping() => MeshEvent::Stopped,
        Some(Err(why)) => {
            // (the folder is gone when this is read)
            let folder = format!("{}{}", making.folder.display(), std::path::MAIN_SEPARATOR);
            MeshEvent::Failed(why.replace(&folder, ""))
        }
        Some(Ok(())) => match put(&making.folder, &dir) {
            Ok(()) => MeshEvent::Made(made),
            Err(e) => said(&dir, e),
        },
        None => MeshEvent::Stopped,
    };
    drop(making);
    ended
}

/// Run the simulator with the folder `out`, passing on what it says: whether it made a mesh there,
/// else why not; none: it was stopped.
fn run(
    shared: &Arc<Shared>,
    simulator: PathBuf,
    scene: &Value,
    out: &Path,
    kill_after: Duration,
) -> Option<Result<(), String>> {
    let file = out.join("scene.json");
    if let Err(e) = write(&file, scene) {
        return Some(Err(format!("{} cannot be written: {e}.", file.display())));
    }
    let launch = Launch {
        program: simulator,
        args: [
            "mesh".as_ref(),
            file.as_os_str(),
            "--out".as_ref(),
            out.as_os_str(),
        ]
        .map(Into::into)
        .to_vec(),
        dir: Some(out.to_owned()),
        log: Some(out.join("mesh.log")),
        kill_after,
    };
    let wake = {
        let shared = shared.clone();
        Arc::new(move || shared.said())
    };
    let process = match Process::start(launch, wake) {
        Ok(process) => Arc::new(process),
        Err(StartError::Closing) => return None,
        Err(e) => return Some(Err(format!("{e}."))),
    };
    shared.runs(&process);
    let mut said = Said::default();
    let ended = loop {
        let mut ended = None;
        let mut lines = Vec::new();
        for event in process.take() {
            match event {
                ProcessEvent::Line { stream, text } => {
                    let text = plain(&text);
                    if stream == Stream::Stderr {
                        said.hear(&text);
                    }
                    lines.push(text);
                }
                ProcessEvent::Ended(how) => ended = Some(how),
            }
        }
        if !lines.is_empty() {
            shared.log(lines);
        }
        if let Some(ended) = ended {
            break ended;
        }
        shared.wait();
    };
    match ended {
        Ended::Stopped => None,
        Ended::Code(0) if !out.join(MESH).is_file() => Some(Err(
            "The simulator ended without an error, but it wrote no mesh.".to_owned(),
        )),
        Ended::Code(0) => Some(Ok(())),
        ended => Some(Err(said.why(&how(&ended)))),
    }
}

/// Give the folder `from` the name `to`. A whole mesh that is there meanwhile is of the same key
/// and stays.
fn put(from: &Path, to: &Path) -> std::io::Result<()> {
    // (down to the disk: what has its name is whole. Open to be written, which changes nothing of
    // it: Windows writes down only such a file, and refuses one that is open to be read)
    let mesh = std::fs::OpenOptions::new()
        .write(true)
        .open(from.join(MESH));
    mesh.and_then(|file| file.sync_all())?;
    let Err(why) = rename(from, to) else {
        return Ok(());
    };
    if to.join(MESH).is_file() {
        return Ok(());
    }
    if !is_folder(to) {
        return Err(why);
    }
    // what is left of one that was being removed
    std::fs::remove_dir_all(to)?;
    rename(from, to)
}

/// Give the folder `from` the name `to`, which nothing has.
#[cfg(not(windows))]
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

/// Give the folder `from` the name `to`, which nothing has. Windows refuses it for as long as
/// another program has a file of the folder open, as one that looks through new files does for a
/// moment: it is asked again for [`RENAME_WITHIN`].
#[cfg(windows)]
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let until = std::time::Instant::now() + RENAME_WITHIN;
    loop {
        match std::fs::rename(from, to) {
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    && !to.exists()
                    && std::time::Instant::now() < until =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

/// For how long Windows is asked again to rename a folder that it refuses to.
#[cfg(windows)]
const RENAME_WITHIN: Duration = Duration::from_secs(2);

/// A folder in which a mesh is made, with its lock. Dropping it removes both.
struct Making {
    folder: PathBuf,
    lock: PathBuf,
    /// Holds the lock.
    _file: File,
}

impl Making {
    /// Makes both in the `store`, and that where it is not there. Another window that removes the
    /// meshes takes an empty store away, up to the moment a lock is in it: it is made again then.
    fn begin(store: &Path) -> std::io::Result<Making> {
        let mut tries = TRIES;
        loop {
            match Making::once(store) {
                Ok(Some(making)) => return Ok(making),
                // (the lock was another's: with the next name)
                Ok(None) => {}
                Err(e) if taken_away(&e) && tries > 0 => {
                    tries -= 1;
                    // (Windows keeps a folder that is being removed for a moment, and refuses
                    // what is made in it)
                    if cfg!(windows) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// Makes both in the `store`; none where another build took the lock for one left behind,
    /// before it was locked.
    fn once(store: &Path) -> std::io::Result<Option<Making>> {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        std::fs::create_dir_all(store)?;
        // (a name nobody had before: a process may have the number of one that is gone)
        let time = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
        let name = format!(
            "{MAKING}{}-{}-{}",
            std::process::id(),
            time.as_nanos(),
            NUMBER.fetch_add(1, Ordering::Relaxed)
        );
        let (folder, lock) = (store.join(&name), store.join(name + LOCK));
        let file = File::create_new(&lock)?;
        match file.try_lock() {
            Err(TryLockError::WouldBlock) => return Ok(None),
            Ok(()) if !lock.exists() => return Ok(None),
            // (a disk that knows no locks has none that says it is left behind either)
            Ok(()) | Err(TryLockError::Error(_)) => {}
        }
        // (from here on it is removed with the lock where the folder cannot be made)
        let making = Making {
            folder,
            lock,
            _file: file,
        };
        std::fs::create_dir(&making.folder)?;
        Ok(Some(making))
    }
}

/// Whether `error` is what a system says of a folder that was taken away while something was made
/// in it: that it is not there, that it is there (made by this, and gone before this looked), on
/// macOS that the argument is not valid, and on Windows that it is not allowed.
fn taken_away(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{AlreadyExists, InvalidInput, NotFound, PermissionDenied};
    let kind = error.kind();
    matches!(kind, NotFound | AlreadyExists | InvalidInput)
        || (cfg!(windows) && kind == PermissionDenied)
}

impl Drop for Making {
    fn drop(&mut self) {
        // (one that has its place now is not there: nothing to say of what stays, as the next
        // build removes it)
        let _ = std::fs::remove_dir_all(&self.folder);
        let _ = std::fs::remove_file(&self.lock);
    }
}

/// Whether `path` is a folder itself and not a link to one.
fn is_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|about| about.is_dir())
}

/// What a build that was killed left.
struct Left {
    /// The folder in which it made its mesh.
    folder: PathBuf,
    lock: PathBuf,
    /// Holds the lock where there is one, until both are removed: a build that begins with this
    /// name meanwhile sees that, and takes another.
    _file: Option<File>,
}

impl Left {
    /// What is left of the build `name` in `store`; none where it goes, or nobody can tell.
    fn of(store: &Path, name: &str) -> Option<Left> {
        let lock = store.join(format!("{name}{LOCK}"));
        let file = match File::open(&lock) {
            Ok(file) => {
                file.try_lock().ok()?;
                Some(file)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return None,
        };
        Some(Left {
            folder: store.join(name),
            lock,
            _file: file,
        })
    }

    fn remove(&self) -> std::io::Result<()> {
        // (the folder first: one without a lock is known as left too)
        remove(&self.folder)?;
        remove(&self.lock)
    }
}

/// What is Studio's in the store.
#[derive(Default)]
struct Entries {
    /// The folders of the meshes.
    meshes: Vec<PathBuf>,
    left: Vec<Left>,
}

/// Look through the `store`. One that is not there has nothing.
fn entries(store: &Path) -> std::io::Result<Entries> {
    let mut found = Entries::default();
    let entries = match std::fs::read_dir(store) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(found),
        Err(e) => return Err(e),
    };
    let mut making = BTreeSet::new();
    for entry in entries {
        let entry = entry?;
        let (name, path) = (entry.file_name(), entry.path());
        let Some(name) = name.to_str() else {
            continue;
        };
        let digit = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        if name.len() == 64 && name.bytes().all(digit) {
            if is_folder(&path) {
                found.meshes.push(path);
            }
        } else if name.starts_with(MAKING) {
            let lock = name.strip_suffix(LOCK);
            if lock.is_some() || is_folder(&path) {
                making.insert(lock.unwrap_or(name).to_owned());
            }
        }
    }
    let left = making.iter().filter_map(|name| Left::of(store, name));
    found.left = left.collect();
    Ok(found)
}

fn remove(path: &Path) -> std::io::Result<()> {
    let removed = match is_folder(path) {
        true => std::fs::remove_dir_all(path),
        false => std::fs::remove_file(path),
    };
    match removed {
        // (another window was first)
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// Remove what builds that were killed left in the `store`. What cannot be removed is left to the
/// next.
fn clear_left(store: &Path) {
    for left in entries(store).unwrap_or_default().left {
        let _ = left.remove();
    }
}

/// How many meshes are kept in the folder `runs`, and the bytes of all that [`remove_kept`]
/// removes. This looks at every file of them, so it is not for the UI thread.
pub fn kept(runs: &Path) -> std::io::Result<(usize, u64)> {
    let found = entries(&runs.join(MESHES))?;
    let paths = found
        .meshes
        .iter()
        .chain(found.left.iter().map(|left| &left.folder));
    Ok((found.meshes.len(), paths.map(|path| size(path)).sum()))
}

/// The bytes of the files in `path`; a link counts itself alone, and what is gone nothing.
fn size(path: &Path) -> u64 {
    let Ok(about) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !about.is_dir() {
        return about.len();
    }
    let entries = std::fs::read_dir(path).into_iter().flatten().flatten();
    entries.map(|entry| size(&entry.path())).sum()
}

/// Remove the meshes kept in the folder `runs`, and what killed builds left: how many meshes that
/// were, or a sentence that says what is still there. Nothing else in the store is touched, no
/// link is followed, and a mesh that is being made in another window is left to it. This is not
/// for the UI thread.
pub fn remove_kept(runs: &Path) -> Result<usize, String> {
    let store = runs.join(MESHES);
    if std::fs::symlink_metadata(&store).is_ok_and(|about| about.is_symlink()) {
        return Err(format!(
            "{} is a link, and Studio removes nothing behind one. Remove the meshes there \
             yourself.",
            store.display()
        ));
    }
    let found = entries(&store).map_err(|e| format!("{} cannot be read: {e}.", store.display()))?;
    let mut failed = None;
    let mut removed = 0;
    for path in &found.meshes {
        match remove(path) {
            Ok(()) => removed += 1,
            Err(e) => {
                failed.get_or_insert(format!("{} cannot be removed: {e}.", path.display()));
            }
        }
    }
    for left in &found.left {
        if let Err(e) = left.remove() {
            let folder = left.folder.display();
            failed.get_or_insert(format!("{folder} cannot be removed: {e}."));
        }
    }
    // (it stays where something else is in it)
    let _ = std::fs::remove_dir(&store);
    failed.map_or(Ok(removed), Err)
}

/// Remove the mesh in the folder `dir` of the store, which turned out not to be one: the next
/// build makes it anew. This is not for the UI thread.
pub fn discard(dir: &Path) {
    if is_folder(dir) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Another window that removes the meshes takes an empty store away, at any moment before the
    /// lock is in it.
    #[test]
    fn a_store_that_goes_is_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("runs").join(MESHES);
        std::fs::create_dir_all(&store).unwrap();
        assert_eq!(remove_kept(store.parent().unwrap()), Ok(0));
        assert!(!store.exists());
        let making = Making::begin(&store).unwrap();
        assert!(making.folder.is_dir() && making.lock.is_file());
        drop(making);
        assert!(entries(&store).unwrap().left.is_empty());
    }
}

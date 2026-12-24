//! What the user sets once for every window: where the simulator is, where runs are kept, how the
//! model editor's service is started. They are one JSON file, `settings.json`, in Studio's folder
//! of the user's machine.
//!
//! A setting is kept as it was written: no path is made another. The file may be shared by several
//! windows, of a newer Studio too: only what was changed in this window is changed in it, and what
//! this Studio does not know stays. A file that cannot be read is left as it is until something is
//! changed, and is then kept beside the new one. The file is not locked: of two windows that write
//! in the same few milliseconds, one may lose its change.
//!
//! Reading, writing and every check of a value happen away from the window's thread. A check
//! starts a program only once the text that names it is meant, never while it is typed.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use voxstrata_compute::find::{self, Env, FindError, FoundBy, Stop, VERSION_WITHIN};

use crate::builder::files::{self, Temporary};
use crate::ending::Writing;
use crate::reads::Reads;

/// The name of the file.
pub const FILE: &str = "settings.json";

/// The most bytes read of it. What Studio writes is far below that.
pub const MAX_BYTES: u64 = 1 << 20;

/// How long after the last change it is written (s): a path typed is one change.
const WRITE_AFTER: f64 = 0.6;

/// How long after the last key a value is checked (s).
const CHECK_AFTER: f64 = 0.3;

/// How long a check may take before the window says that it is under way (s).
const SAY_CHECKING_AFTER: f64 = 1.0;

/// How long a window that closes waits for the last change to be written.
const LAST_WRITE: Duration = Duration::from_secs(5);

/// What the user set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The simulator; none: `VOXSTRATA_BIN` or `PATH` names it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub simulator: Option<PathBuf>,
    /// The folder each run gets a folder of its own in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runs: Option<PathBuf>,
    /// The model editor.
    #[serde(skip_serializing_if = "is_default")]
    pub compose: ComposeSettings,
    /// The studies opened last, the newest first, by their absolute paths.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub recent: Vec<PathBuf>,
}

/// The most studies kept in [`Settings::recent`].
pub const MOST_RECENT: usize = 5;

/// How the model editor's service is started, or where it runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ComposeSettings {
    /// The program and its arguments, to which Studio adds its own.
    #[serde(skip_serializing_if = "is_default_command")]
    pub command: Vec<String>,
    /// The folder it runs in; none: Studio's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<PathBuf>,
    /// The folder of the compositions; none: the service's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<PathBuf>,
    /// The folder of its results; none: the service's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub results: Option<PathBuf>,
    /// The folder of the vessels of tree studies (`Rectangle_quad_10`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vessels: Option<PathBuf>,
    /// The address of a service that runs already: Studio then starts none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

/// The command where none is set.
const COMMAND: [&str; 4] = ["python", "-m", "voxstrata_models.compose", "serve"];

impl Default for ComposeSettings {
    fn default() -> ComposeSettings {
        ComposeSettings {
            command: COMMAND.map(str::to_owned).into(),
            dir: None,
            root: None,
            results: None,
            vessels: None,
            address: None,
        }
    }
}

fn is_default(compose: &ComposeSettings) -> bool {
    *compose == ComposeSettings::default()
}

fn is_default_command(command: &[String]) -> bool {
    command == COMMAND
}

/// The folder of the settings of the user of this machine; none where the system names none. It is
/// the one eframe keeps the window's place in.
pub fn folder() -> Option<PathBuf> {
    eframe::storage_dir("Voxstrata Studio")
}

// --- the values, each by its text ---------------------------------------------------------------

/// A setting, as the dialog shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    /// [`Settings::simulator`].
    Simulator,
    /// [`Settings::runs`].
    Runs,
    /// [`ComposeSettings::command`], an argument on each line.
    Command,
    /// [`ComposeSettings::dir`].
    Dir,
    /// [`ComposeSettings::root`].
    Root,
    /// [`ComposeSettings::results`].
    Results,
    /// [`ComposeSettings::vessels`].
    Vessels,
    /// [`ComposeSettings::address`].
    Address,
}

impl Item {
    /// All of them, as the dialog lists them.
    pub const ALL: [Item; 8] = [
        Item::Simulator,
        Item::Runs,
        Item::Command,
        Item::Dir,
        Item::Root,
        Item::Results,
        Item::Vessels,
        Item::Address,
    ];

    /// Its text in `settings`; empty where it is not set.
    pub fn text(self, settings: &Settings) -> String {
        let compose = &settings.compose;
        let path = match self {
            Item::Command => return compose.command.join("\n"),
            Item::Address => return compose.address.clone().unwrap_or_default(),
            Item::Simulator => &settings.simulator,
            Item::Runs => &settings.runs,
            Item::Dir => &compose.dir,
            Item::Root => &compose.root,
            Item::Results => &compose.results,
            Item::Vessels => &compose.vessels,
        };
        // (it was read from a text, or typed)
        let path = path.as_ref().map(|path| path.display().to_string());
        path.unwrap_or_default()
    }

    /// Sets it in `settings` to `text`, as it is written; a blank one unsets it.
    pub fn set(self, settings: &mut Settings, text: &str) {
        let text = (!text.trim().is_empty()).then_some(text);
        let compose = &mut settings.compose;
        let path = match self {
            Item::Command => {
                compose.command = match text {
                    Some(text) => arguments(text),
                    None => ComposeSettings::default().command,
                };
                return;
            }
            Item::Address => {
                compose.address = text.map(str::to_owned);
                return;
            }
            Item::Simulator => &mut settings.simulator,
            Item::Runs => &mut settings.runs,
            Item::Dir => &mut compose.dir,
            Item::Root => &mut compose.root,
            Item::Results => &mut compose.results,
            Item::Vessels => &mut compose.vessels,
        };
        *path = text.map(PathBuf::from);
    }
}

/// The arguments in `text`, one on each line that is not blank.
fn arguments(text: &str) -> Vec<String> {
    let lines = text.lines().filter(|line| !line.trim().is_empty());
    lines.map(str::to_owned).collect()
}

// --- the file -----------------------------------------------------------------------------------

/// What is in the file in `folder`; none where there is no file. Or why it cannot be read: words
/// that follow a colon.
fn read(folder: &Path) -> Result<Option<(Value, Settings)>, String> {
    let bytes = match files::read(&folder.join(FILE), MAX_BYTES, "its settings") {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    // (a list would be taken for the fields in their order)
    if !value.is_object() {
        return Err("invalid type: it does not hold an object".into());
    }
    let settings = typed(&value)?;
    Ok(Some((value, settings)))
}

/// `value` as settings, a blank one as not set.
fn typed(value: &Value) -> Result<Settings, String> {
    let mut settings = Settings::deserialize(value).map_err(|e| e.to_string())?;
    for item in Item::ALL {
        let text = item.text(&settings);
        if text.trim().is_empty() {
            item.set(&mut settings, "");
        }
    }
    settings.recent.retain(|path| path.is_absolute());
    settings.recent.truncate(MOST_RECENT);
    Ok(settings)
}

/// Writes `settings` to the file in `folder`, which held `known` when this window saw it last: what
/// is not changed since stays as the file has it now. A file that cannot be read is moved out of
/// the way once the new one is written; its new place is given back. Or why nothing was saved:
/// words that follow a colon.
fn write(folder: &Path, settings: &Settings, known: &Settings) -> Result<Option<PathBuf>, String> {
    let said = |path: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let _writing = Writing::begin().map_err(|why| said(folder, &why))?;
    fs::create_dir_all(folder).map_err(|e| said(folder, &e))?;
    let path = folder.join(FILE);
    let mut settings = settings.clone();
    let (mut value, known, readable) = match read(folder) {
        Ok(Some((value, there))) => {
            // (what another window opened since stays in the list)
            let new =
                |path: &PathBuf| !settings.recent.contains(path) && !known.recent.contains(path);
            let theirs: Vec<_> = there.recent.into_iter().filter(new).collect();
            if settings.recent != known.recent {
                settings.recent.extend(theirs);
                settings.recent.truncate(MOST_RECENT);
            }
            (value, known.clone(), true)
        }
        Ok(None) => (Value::Object(Map::new()), Settings::default(), true),
        Err(_) => (Value::Object(Map::new()), Settings::default(), false),
    };
    let json = |settings: &Settings| serde_json::to_value(settings).map_err(|e| e.to_string());
    change(&mut value, &json(&known)?, &json(&settings)?);
    let mut text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
    text.push('\n');
    if readable {
        // (where the file is a link, what it leads to is written)
        let target = path.canonicalize().unwrap_or(path);
        let temporary =
            Temporary::write(&target, text.as_bytes()).map_err(|why| said(&target, &why))?;
        temporary
            .take_place(&target)
            .map_err(|e| said(&target, &e))?;
        return Ok(None);
    }
    let still = |why: String, old: &Path| {
        let why = why.trim_end_matches('.');
        let old = old.display();
        format!("{why}. The file that could not be read is still {old}")
    };
    let temporary =
        Temporary::new(&path, text.as_bytes()).map_err(|why| still(said(&path, &why), &path))?;
    let aside = put_aside(folder).map_err(|e| still(said(&path, &e), &path))?;
    match temporary.take_place(&path) {
        Ok(()) => Ok(Some(aside)),
        Err(e) => Err(still(said(&path, &e), &aside)),
    }
}

/// Moves the file in `folder` to a name beside it that is free: its new place.
fn put_aside(folder: &Path) -> std::io::Result<PathBuf> {
    let names = std::iter::once("settings.unreadable.json".to_owned())
        .chain((2..).map(|i| format!("settings.unreadable-{i}.json")));
    for name in names {
        let aside = folder.join(name);
        // (a link that leads nowhere is there too)
        match fs::symlink_metadata(&aside) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                fs::rename(folder.join(FILE), &aside)?;
                return Ok(aside);
            }
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    unreachable!("the numbers do not end")
}

/// Changes in `value` what is another in `new` than in `old`, and nothing else.
fn change(value: &mut Value, old: &Value, new: &Value) {
    let of = |value: &Value| value.as_object().cloned().unwrap_or_default();
    let (old, new) = (of(old), of(new));
    if !value.is_object() {
        *value = Value::Object(Map::new());
    }
    let Some(value) = value.as_object_mut() else {
        return;
    };
    let gone = old.keys().filter(|key| !new.contains_key(*key));
    let keys: Vec<&String> = new.keys().chain(gone).collect();
    for key in keys {
        let (was, is) = (old.get(key), new.get(key));
        if was == is {
            continue;
        }
        // (`compose` is left out where it is as by default)
        let group = [was, is].into_iter().flatten().any(Value::is_object);
        if group {
            let none = Value::Null;
            let inner = value.entry(key.clone()).or_insert(Value::Null);
            change(inner, was.unwrap_or(&none), is.unwrap_or(&none));
            if inner.as_object().is_some_and(Map::is_empty) {
                value.shift_remove(key);
            }
        } else if let Some(is) = is {
            value.insert(key.clone(), is.clone());
        } else {
            value.shift_remove(key);
        }
    }
}

/// What to say of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Word {
    /// Something went wrong.
    Error(String),
    /// Something to know.
    Note(String),
}

/// The settings of a window, and their file.
#[derive(Default)]
pub(crate) struct Keeper {
    /// Where they are kept; none: not at all.
    folder: Option<PathBuf>,
    settings: Settings,
    /// The settings as the file has them, as far as this window knows.
    known: Settings,
    /// Whether the file was asked for.
    asked: bool,
    reading: Reads<Result<Option<Settings>, String>>,
    writing: Reads<(Settings, Result<Option<PathBuf>, String>)>,
    /// When a change is written (the window's clock, s).
    due: Option<f64>,
    /// Why the file could not be read, until another is written.
    unreadable: Option<String>,
    /// Why the last change was not written.
    failed: Option<String>,
    words: Vec<Word>,
}

impl Keeper {
    /// Settings kept in `folder`. It is read once the window follows them.
    pub(crate) fn of(folder: PathBuf) -> Keeper {
        Keeper {
            folder: Some(folder),
            ..Keeper::default()
        }
    }

    /// Neither reads nor writes them from now on.
    pub(crate) fn detach(&mut self) {
        self.folder = None;
    }

    pub(crate) fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The file, where there is one or is to be one.
    pub(crate) fn file(&self) -> Option<PathBuf> {
        Some(self.folder.as_ref()?.join(FILE))
    }

    /// Whether what the file holds is known.
    pub(crate) fn is_read(&self) -> bool {
        self.folder.is_none() || (self.asked && self.reading.in_flight() == 0)
    }

    pub(crate) fn unreadable(&self) -> Option<&str> {
        self.unreadable.as_deref()
    }

    pub(crate) fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Uses `settings` from now on, `now` on the window's clock; they are written a moment later.
    pub(crate) fn set(&mut self, settings: Settings, now: f64) {
        if self.settings != settings {
            self.settings = settings;
            self.due = Some(now + WRITE_AFTER);
        }
    }

    /// Whether nothing is under way and nothing waits to be written.
    pub(crate) fn settled(&self) -> bool {
        self.folder.is_none()
            || (self.is_read() && self.writing.in_flight() == 0 && self.due.is_none())
    }

    /// What there is to say, once.
    pub(crate) fn words(&mut self) -> Vec<Word> {
        std::mem::take(&mut self.words)
    }

    /// Takes what was read and written, and starts what is due at `now`.
    pub(crate) fn follow(&mut self, ctx: &egui::Context, now: f64) {
        let Some(folder) = &self.folder else {
            return;
        };
        if !self.asked {
            self.asked = true;
            let (folder, ctx) = (folder.clone(), ctx.clone());
            self.reading.spawn(async move {
                let settings = read(&folder).map(|read| read.map(|(_, settings)| settings));
                ctx.request_repaint();
                settings
            });
        }
        self.take_read();
        self.take_written();
        if self.due.is_some_and(|due| due <= now) {
            self.write(Some(ctx));
        }
        if self.reading.in_flight() + self.writing.in_flight() > 0 {
            // (an answer may come just after its thread woke the window)
            ctx.request_repaint_after(Duration::from_millis(50));
        } else if let Some(due) = self.due {
            ctx.request_repaint_after(Duration::from_secs_f64((due - now).max(0.0)));
        }
    }

    fn take_read(&mut self) {
        let mut read = self.reading.take();
        let stopped = self.reading.panics().into_iter().map(Err);
        read.extend(stopped);
        for read in read {
            match read {
                Ok(None) => {}
                Ok(Some(settings)) => {
                    // (what was changed before it was read stays changed)
                    let ours = std::mem::replace(&mut self.settings, settings.clone());
                    let json = |settings: &Settings| serde_json::to_value(settings).ok();
                    let values = (json(&settings), json(&self.known), json(&ours));
                    if let (Some(mut theirs), Some(before), Some(ours)) = values {
                        change(&mut theirs, &before, &ours);
                        self.settings = typed(&theirs).unwrap_or_else(|_| settings.clone());
                    }
                    self.known = settings;
                }
                Err(why) => {
                    let why = why.trim_end_matches('.');
                    self.words.push(Word::Error(format!(
                        "The settings could not be read, so Studio uses the defaults: {why}."
                    )));
                    self.unreadable = Some(why.to_owned());
                }
            }
        }
    }

    fn take_written(&mut self) {
        for (settings, written) in self.writing.take() {
            match written {
                Ok(aside) => {
                    self.known = settings;
                    self.failed = None;
                    self.unreadable = None;
                    if let Some(aside) = aside {
                        self.words.push(Word::Note(format!(
                            "The settings are saved. The file that could not be read is kept as {}.",
                            aside.display()
                        )));
                    }
                }
                Err(why) => self.not_written(&why),
            }
        }
        for why in self.writing.panics() {
            self.not_written(&why);
        }
    }

    fn not_written(&mut self, why: &str) {
        let why = why.trim_end_matches('.').to_owned();
        if self.failed.as_ref() != Some(&why) {
            self.words.push(Word::Error(format!(
                "The settings are not saved, and last until this window closes: {why}."
            )));
            self.failed = Some(why);
        }
    }

    /// Starts to write what is not in the file yet, unless that is under way or the file is not
    /// read yet. A window that still draws gives its `ctx` to be woken.
    pub(crate) fn write(&mut self, ctx: Option<&egui::Context>) {
        let Some(folder) = &self.folder else {
            return;
        };
        if self.writing.in_flight() > 0 || !self.is_read() {
            return;
        }
        self.due = None;
        if self.settings == self.known {
            // (a change that was not saved is taken back)
            self.failed = None;
            return;
        }
        let (folder, ctx) = (folder.clone(), ctx.cloned());
        let (settings, known) = (self.settings.clone(), self.known.clone());
        self.writing.spawn(async move {
            let written = write(&folder, &settings, &known);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
            (settings, written)
        });
    }

    /// Writes what is left as the window closes, and waits for that, not longer than
    /// [`LAST_WRITE`].
    pub(crate) fn finish(&mut self) {
        let end = Instant::now() + LAST_WRITE;
        // (what was under way may be of an earlier change: then another follows)
        for _ in 0..2 {
            self.take_read();
            self.take_written();
            self.write(None);
            while self.writing.in_flight() > 0 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(2));
                self.take_written();
            }
        }
    }
}

// --- the checks ---------------------------------------------------------------------------------

/// How grave a [`Finding`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    /// It can be used.
    Good,
    /// Something to know.
    Note,
    /// It can be used, or is not needed, and something may be missing.
    Warning,
    /// It cannot be used.
    Error,
}

/// What a check says of a setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// How grave it is.
    pub grade: Grade,
    /// What it is, and what to do.
    pub text: String,
}

impl Finding {
    fn new(grade: Grade, text: impl Into<String>) -> Finding {
        Finding {
            grade,
            text: text.into(),
        }
    }
}

/// The variables of the environment.
pub type Environment = Arc<dyn Fn(&str) -> Option<OsString> + Send + Sync>;

/// What is asked of a check.
pub struct Asked<'a> {
    /// The text of the setting.
    pub text: &'a str,
    /// Whether the text is meant: it was there as the dialog opened, or was left, or Enter was
    /// pressed. No program is started for one that is still typed.
    pub meant: bool,
    /// The environment.
    pub env: Env<'a>,
    /// Ends the check, once its answer is not wanted any more.
    pub stop: &'a Stop,
}

/// What checks a setting: [`check`], or a test's in its place. It may take its time.
pub type Check = Arc<dyn Fn(Item, &Asked) -> Vec<Finding> + Send + Sync>;

/// Checks the text of `item`. This waits for the disk, and where the text is meant for the
/// simulator to say its version.
pub fn check(item: Item, asked: &Asked) -> Vec<Finding> {
    let &Asked { text, env, .. } = asked;
    let blank = text.trim().is_empty();
    let mut findings = match item {
        Item::Simulator => check_simulator((!blank).then(|| Path::new(text)), asked),
        Item::Command => check_command(text, env),
        _ if blank => Vec::new(),
        Item::Address => vec![check_address(text)],
        Item::Runs | Item::Dir | Item::Root | Item::Vessels => check_folder(Path::new(text), None),
        Item::Results => {
            let made = "It is made with the first result.";
            check_folder(Path::new(text), Some(made))
        }
    };
    // a space there is not seen in the message
    let wrong = findings.iter().any(|f| f.grade == Grade::Error);
    if wrong && item != Item::Command {
        let more = match (text.starts_with(' '), text.ends_with(' ')) {
            (true, _) => "It starts with a space.",
            (_, true) => "It ends with a space.",
            _ => return findings,
        };
        findings.push(Finding::new(Grade::Note, more));
    }
    findings
}

fn check_simulator(setting: Option<&Path>, asked: &Asked) -> Vec<Finding> {
    let found = if asked.meant {
        find::simulator_within(setting, asked.env, VERSION_WITHIN, asked.stop).map(|found| {
            let version = format!("voxstrata {}", found.version);
            let good = Finding::new(Grade::Good, named_by(&version, found.from, &found.path));
            let warning = found.warning();
            let warning = warning.map(|text| Finding::new(Grade::Warning, text));
            [good].into_iter().chain(warning).collect()
        })
    } else {
        find::simulator_file(setting, asked.env).map(|(path, from)| {
            let program = named_by("A program", from, &path);
            let text = format!("{program}. Press Enter to ask for its version.");
            vec![Finding::new(Grade::Note, text)]
        })
    };
    found.unwrap_or_else(|why| match why {
        FindError::NotFound(why) => vec![Finding::new(
            Grade::Warning,
            format!("{why} To run a study on this machine, write where it is."),
        )],
        FindError::Unusable(why) => vec![Finding::new(Grade::Error, why)],
        FindError::Stopped => Vec::new(),
    })
}

/// `what` is at `path`, and what named it where that is not the setting.
fn named_by(what: &str, from: FoundBy, path: &Path) -> String {
    let path = path.display();
    match from {
        FoundBy::Setting => what.to_owned(),
        FoundBy::Variable => format!("{what}, named by VOXSTRATA_BIN: {path}"),
        FoundBy::Path => format!("{what}, found on PATH: {path}"),
    }
}

/// Says which program the command names. It is never started here.
fn check_command(text: &str, env: Env) -> Vec<Finding> {
    let mut command = arguments(text);
    if command.is_empty() {
        command = ComposeSettings::default().command;
    }
    let program = Path::new(&command[0]);
    vec![match find::program(program, env) {
        Ok(path) if path == program => return Vec::new(),
        Ok(path) => Finding::new(Grade::Good, format!("Starts {}", path.display())),
        // (nobody chose it, and it is needed for the model editor alone)
        Err(why) if is_default_command(&command) => Finding::new(
            Grade::Warning,
            format!("{why} For the model editor, name the Python that has voxstrata_models."),
        ),
        Err(why) => Finding::new(Grade::Error, why),
    }]
}

/// Checks that `path` is a folder. `made`: what to say of one that is not there and will be made.
fn check_folder(path: &Path, made: Option<&str>) -> Vec<Finding> {
    let shown = path.display();
    let error = |why| vec![Finding::new(Grade::Error, why)];
    if let Err(why) = find::full(path) {
        return error(why);
    }
    match (fs::metadata(path), made) {
        (Ok(there), _) if there.is_dir() => Vec::new(),
        (Ok(_), _) => error(format!("{shown} is a file, not a folder.")),
        (Err(e), made) if e.kind() == std::io::ErrorKind::NotFound => match made {
            Some(made) => vec![Finding::new(
                Grade::Note,
                format!("There is no folder {shown} yet. {made}"),
            )],
            None => error(format!("There is no folder {shown}.")),
        },
        (Err(e), _) => error(format!("{shown} cannot be used: {e}.")),
    }
}

fn check_address(text: &str) -> Finding {
    match crate::Url::parse(text) {
        Ok(url) if matches!(url.scheme(), "http" | "https") && url.has_host() => Finding::new(
            Grade::Note,
            "The service at this address is used, and Studio starts no service of its own.",
        ),
        _ => Finding::new(
            Grade::Error,
            format!("{text} is not an address. An address starts with http:// or https://."),
        ),
    }
}

/// A text to check, and whether it is meant ([`Asked::meant`]).
#[derive(Clone, Default, PartialEq)]
struct Question {
    text: String,
    meant: bool,
}

/// The check of one setting.
#[derive(Default)]
struct Lane {
    /// What is there to check, and since when (the window's clock, s).
    question: Question,
    since: f64,
    /// When it is to be checked; none: it is, or is being checked.
    due: Option<f64>,
    /// The check that runs, one at a time, of the question it hands back.
    running: Reads<(Question, Vec<Finding>)>,
    /// The question of the check that runs, and what ends it.
    of: Question,
    stop: Stop,
    found: Option<(Question, Vec<Finding>)>,
}

impl Lane {
    /// Asks `question` at `due`. What is asked now is stopped: its answer is of no use any more.
    fn ask(&mut self, question: Question, now: f64, due: f64) {
        self.stop.stop();
        self.question = question;
        self.since = now;
        self.due = Some(due);
    }

    /// Whether the question is not answered yet, and will be.
    fn is_asked(&self) -> bool {
        let runs = self.running.in_flight() > 0 && self.of == self.question;
        self.due.is_some() || (runs && !self.stop.stopped())
    }
}

/// What is known of a setting.
pub(crate) enum Known<'a> {
    /// A check is under way.
    Checking,
    /// This was found.
    Found(&'a [Finding]),
}

/// The checks of the settings, away from the window's thread. One runs at a time of each; of the
/// texts typed meanwhile only the newest is checked.
pub(crate) struct Checking {
    pub(crate) check: Check,
    pub(crate) env: Environment,
    lanes: [Lane; Item::ALL.len()],
}

impl Default for Checking {
    fn default() -> Checking {
        Checking {
            check: Arc::new(check),
            env: Arc::new(|name| std::env::var_os(name)),
            lanes: Default::default(),
        }
    }
}

impl Checking {
    /// Asks for a check of `text`, just typed at `now`, which starts no program.
    pub(crate) fn typed(&mut self, item: Item, text: &str, now: f64) {
        let text = text.to_owned();
        let question = Question { text, meant: false };
        self.lanes[item as usize].ask(question, now, now + CHECK_AFTER);
    }

    /// Asks for a check at once of `text`, which is there as the dialog opens: what it says of the
    /// disk may have changed.
    pub(crate) fn shown(&mut self, item: Item, text: &str, now: f64) {
        let text = text.to_owned();
        let question = Question { text, meant: true };
        self.lanes[item as usize].ask(question, now, now);
    }

    /// Asks for the check at once of the text there: its field was left.
    pub(crate) fn left(&mut self, item: Item, now: f64) {
        let lane = &mut self.lanes[item as usize];
        // (the others are checked in full as they are typed)
        if item == Item::Simulator && !lane.question.meant {
            let meant = true;
            let text = lane.question.text.clone();
            lane.ask(Question { text, meant }, now, now);
        }
    }

    /// Asks for the check at once of the text there: Enter was pressed. One that is answered is
    /// asked again.
    pub(crate) fn entered(&mut self, item: Item, now: f64) {
        self.left(item, now);
        let lane = &mut self.lanes[item as usize];
        if item == Item::Simulator && !lane.is_asked() {
            lane.found = None;
            lane.ask(lane.question.clone(), now, now);
        }
    }

    /// Checks nothing more: nobody looks.
    pub(crate) fn rest(&mut self) {
        for lane in &mut self.lanes {
            lane.stop.stop();
            lane.due = None;
        }
    }

    pub(crate) fn settled(&self) -> bool {
        let rests = |lane: &Lane| lane.due.is_none() && lane.running.in_flight() == 0;
        self.lanes.iter().all(rests)
    }

    /// Takes the answers, and starts the checks due at `now`.
    pub(crate) fn follow(&mut self, ctx: &egui::Context, now: f64) {
        for (item, lane) in Item::ALL.into_iter().zip(&mut self.lanes) {
            let mut answers = lane.running.take();
            for why in lane.running.panics() {
                let why = format!("Studio failed while it checked this: {why}.");
                let of = std::mem::take(&mut lane.of);
                answers.push((of, vec![Finding::new(Grade::Error, why)]));
            }
            // (one that was stopped is let go: it is of an earlier question, or of no use)
            if let Some(answer) = answers.pop().filter(|_| !lane.stop.stopped()) {
                lane.found = Some(answer);
            }
            if lane.running.in_flight() > 0 {
                ctx.request_repaint_after(Duration::from_millis(50));
                continue;
            }
            let Some(due) = lane.due else {
                continue;
            };
            if due > now {
                ctx.request_repaint_after(Duration::from_secs_f64(due - now));
                continue;
            }
            lane.due = None;
            lane.stop = Stop::default();
            lane.of.clone_from(&lane.question);
            let (question, stop) = (lane.question.clone(), lane.stop.clone());
            let (check, env, wake) = (self.check.clone(), self.env.clone(), ctx.clone());
            lane.running.spawn(async move {
                let asked = Asked {
                    text: &question.text,
                    meant: question.meant,
                    env: &|name| env(name),
                    stop: &stop,
                };
                let found = check(item, &asked);
                wake.request_repaint();
                (question, found)
            });
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// What is known of `item` at `now`. What was found of the text before stays for a moment, so
    /// that the dialog does not jump at each key; not that of the simulator, which has a line for
    /// it always.
    pub(crate) fn known(&self, item: Item, now: f64) -> Known<'_> {
        let lane = &self.lanes[item as usize];
        match &lane.found {
            Some((of, found)) if *of == lane.question => Known::Found(found),
            _ if item == Item::Simulator || now - lane.since > SAY_CHECKING_AFTER => {
                Known::Checking
            }
            Some((_, found)) => Known::Found(found),
            None => Known::Found(&[]),
        }
    }
}

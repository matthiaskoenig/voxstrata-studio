//! Where the programs of a run on this machine are: the simulator, and the compiler it needs for a
//! study with cells.
//!
//! A lookup sees the environment through an [`Env`] alone, `PATH` too. What is named and cannot be
//! used is an error: nothing else is taken in its place without a word. The functions here wait
//! for the disk, and [`simulator`] for a program too, so none is for the UI thread.
//!
//! [`simulator`] starts the program it finds. It is for one the user or the system named, never for
//! a text that is still typed: what that names so far may be any program. [`simulator_file`] looks
//! without starting anything.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use voxstrata_doc::builder::check::Engine;

use crate::process::{Ended, Launch, Process, ProcessEvent, Stream};

/// Gives the value of a variable of the environment. Studio gives `std::env::var_os`.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// The version of voxstrata whose contracts Studio is built with (a test holds it to the lock file).
pub const CONTRACTS_VERSION: &str = "0.3.0-rc.1";

/// How long the simulator has to say its version.
pub const VERSION_WITHIN: Duration = Duration::from_secs(10);

/// The variable that names the simulator.
const VARIABLE: &str = "VOXSTRATA_BIN";

/// How long a program that was to say its version has to end once it is stopped. It has done
/// nothing that is worth a longer wait as Studio closes.
const KILL_AFTER: Duration = Duration::from_secs(1);

/// The most characters repeated of a line a program said.
const MOST_SAID: usize = 300;

/// The simulator of this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Simulator {
    /// The program.
    pub path: PathBuf,
    /// The version it says.
    pub version: String,
    /// What named it.
    pub from: FoundBy,
}

impl Simulator {
    /// What to say where it is not of the version whose contracts Studio is built with. It is used
    /// all the same.
    pub fn warning(&self) -> Option<String> {
        (self.version != CONTRACTS_VERSION).then(|| {
            format!(
                "This is version {}, and Studio is built for {CONTRACTS_VERSION}. It may refuse a \
                 study made here, or write a result Studio does not read.",
                self.version
            )
        })
    }
}

/// What named a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundBy {
    /// The setting.
    Setting,
    /// A variable of the environment.
    Variable,
    /// It is on `PATH`.
    Path,
}

/// Why there is no program to use: a sentence that says it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FindError {
    /// None is named, and none is on `PATH`.
    #[error("{0}")]
    NotFound(String),
    /// What names one names nothing that can be used.
    #[error("{0}")]
    Unusable(String),
    /// The answer was not wanted any more ([`Stop`]).
    #[error("It was not looked for to the end.")]
    Stopped,
}

/// Ends a lookup from another thread, once its answer is not wanted any more. Its clones are one,
/// for one lookup.
#[derive(Clone, Default)]
pub struct Stop(Arc<Stopping>);

#[derive(Default)]
struct Stopping {
    asked: AtomicBool,
    /// Wakes the lookup while it waits for a program.
    wake: Mutex<Option<Sender<()>>>,
}

impl Stop {
    /// Stops the program that is asked, with its group; one not started yet never is.
    pub fn stop(&self) {
        self.0.asked.store(true, Ordering::SeqCst);
        let wake = self.0.wake.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(wake) = &*wake {
            // (the lookup may be done)
            let _ = wake.send(());
        }
    }

    /// Whether it was stopped.
    pub fn stopped(&self) -> bool {
        self.0.asked.load(Ordering::SeqCst)
    }

    /// Wakes with `wake` from now on. What was stopped before is seen by [`Stop::stopped`] after
    /// this.
    fn wakes(&self, wake: Sender<()>) {
        *self.0.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
    }
}

/// The simulator: that of the `setting`, else of `VOXSTRATA_BIN`, else the first on `PATH`. The
/// one found is asked for its version, and has [`VERSION_WITHIN`] to say it.
pub fn simulator(setting: Option<&Path>, env: Env) -> Result<Simulator, FindError> {
    simulator_within(setting, env, VERSION_WITHIN, &Stop::default())
}

/// [`simulator`], which has the time `within` to say its version, and is ended by `stop`.
pub fn simulator_within(
    setting: Option<&Path>,
    env: Env,
    within: Duration,
    stop: &Stop,
) -> Result<Simulator, FindError> {
    let (path, from) = simulator_file(setting, env)?;
    match version(&path, within, stop) {
        Ok(Some(version)) => Ok(Simulator {
            path,
            version,
            from,
        }),
        Ok(None) => Err(FindError::Stopped),
        Err(why) => Err(unusable(from, why)),
    }
}

/// The file [`simulator`] would start, and what named it. It is there and may be run; nothing is
/// started.
pub fn simulator_file(setting: Option<&Path>, env: Env) -> Result<(PathBuf, FoundBy), FindError> {
    let (named, from) = match (setting, named(VARIABLE, env)) {
        (Some(setting), _) => (setting.to_owned(), FoundBy::Setting),
        (None, Some(variable)) => (PathBuf::from(variable), FoundBy::Variable),
        (None, None) => {
            let found = on_path(OsStr::new("voxstrata"), env).ok_or_else(|| {
                FindError::NotFound(format!(
                    "No voxstrata was found: {VARIABLE} is not set, and it is not on PATH."
                ))
            });
            return Ok((found?, FoundBy::Path));
        }
    };
    let path = usable(&named, env).map_err(|why| unusable(from, why))?;
    Ok((path, from))
}

/// The simulator named by `from` cannot be used, and `why`.
fn unusable(from: FoundBy, why: String) -> FindError {
    FindError::Unusable(match from {
        FoundBy::Variable => format!("{VARIABLE}: {why}"),
        FoundBy::Setting | FoundBy::Path => why,
    })
}

/// The compiler the simulator calls for the cells of a study that `engine` runs: `$CXX` or `c++`
/// for the voxels, `$CC` or `cc` for the finite elements. As the simulator reads them, the variables
/// may hold arguments after the program (`ccache gcc`); the program is what is looked for.
pub fn compiler(engine: Engine, env: Env) -> Result<PathBuf, FindError> {
    let (language, variable, usual) = match engine {
        Engine::Voxel => ("C++", "CXX", "c++"),
        Engine::Fem => ("C", "CC", "cc"),
    };
    let Some(value) = named(variable, env) else {
        return on_path(OsStr::new(usual), env).ok_or_else(|| {
            FindError::NotFound(format!(
                "No {language} compiler was found: {variable} is not set, and {usual} is not on \
                 PATH."
            ))
        });
    };
    let value = value.to_string_lossy();
    let first = value.split_whitespace().next().unwrap_or_default();
    program(Path::new(first), env).map_err(|why| FindError::Unusable(format!("{variable}: {why}")))
}

/// The program that a command names first: a name is looked for on `PATH`, a path is from the root.
/// Or why there is none, in a sentence.
pub fn program(named: &Path, env: Env) -> Result<PathBuf, String> {
    let mut parts = named.components();
    let bare = matches!(
        (parts.next(), parts.next()),
        (Some(std::path::Component::Normal(name)), None) if name == named.as_os_str()
    );
    if bare {
        on_path(named.as_os_str(), env)
            .ok_or_else(|| format!("{} is not on PATH.", named.display()))
    } else {
        usable(named, env)
    }
}

/// That `path` is from the root of the disk; or a sentence that says it is not. A relative one
/// would mean another file wherever Studio is started from.
pub fn full(path: &Path) -> Result<(), String> {
    if path.is_absolute() {
        return Ok(());
    }
    Err(format!(
        "{} is not a full path. Write it from the root of the disk.",
        path.display()
    ))
}

/// The value of `variable`; none where it is blank.
fn named(variable: &str, env: Env) -> Option<OsString> {
    env(variable).filter(|value| !value.to_string_lossy().trim().is_empty())
}

/// The program at `path`, which is from the root; or why it cannot be started, in a sentence.
fn usable(path: &Path, env: Env) -> Result<PathBuf, String> {
    full(path)?;
    if let Some(program) = spelled(path, env).into_iter().find(|path| runs(path)) {
        return Ok(program);
    }
    let shown = path.display();
    Err(match std::fs::metadata(path) {
        Ok(there) if there.is_dir() => {
            format!("{shown} is a folder. Name the program in it.")
        }
        Ok(_) => format!("{shown} is not a program, or you may not run it."),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            format!("There is no file {shown}.")
        }
        Err(e) => format!("{shown} cannot be used: {e}."),
    })
}

/// The first program `name` in the folders of `PATH`. A folder that is not from the root is passed
/// over: it is another one wherever Studio is started from.
fn on_path(name: &OsStr, env: Env) -> Option<PathBuf> {
    let path = env("PATH")?;
    std::env::split_paths(&path)
        .filter(|folder| folder.is_absolute())
        .flat_map(|folder| spelled(&folder.join(name), env))
        .find(|path| runs(path))
}

/// Whether the file at `path` may be run.
#[cfg(unix)]
fn runs(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|there| there.is_file() && there.permissions().mode() & 0o111 != 0)
}

/// Whether the file at `path` may be run: its name says it on Windows ([`spelled`]).
#[cfg(not(unix))]
fn runs(path: &Path) -> bool {
    path.is_file()
}

/// The files that `path` may mean as a program.
#[cfg(not(windows))]
fn spelled(path: &Path, _env: Env) -> Vec<PathBuf> {
    vec![path.to_owned()]
}

/// The files that `path` may mean as a program.
#[cfg(windows)]
fn spelled(path: &Path, env: Env) -> Vec<PathBuf> {
    with_endings(path, env("PATHEXT"))
}

/// What Windows takes for programs where `PATHEXT` does not say it.
#[cfg(any(windows, test))]
const ENDINGS: &str = ".COM;.EXE;.BAT;.CMD";

/// The files that `path` may mean as a program on Windows: itself where it has one of the
/// `endings` (the value of `PATHEXT`), else with each of them.
#[cfg(any(windows, test))]
fn with_endings(path: &Path, endings: Option<OsString>) -> Vec<PathBuf> {
    let endings = endings.map(|value| value.to_string_lossy().into_owned());
    let endings = endings.filter(|value| !value.trim().is_empty());
    let endings = endings.unwrap_or_else(|| ENDINGS.to_owned());
    let endings = || {
        let endings = endings.split(';').map(str::trim);
        endings.filter(|ending| ending.len() > 1 && ending.starts_with('.'))
    };
    let own = path.extension().map(|own| own.to_string_lossy());
    if own.is_some_and(|own| endings().any(|e| e[1..].eq_ignore_ascii_case(&own))) {
        return vec![path.to_owned()];
    }
    let with = |ending: &str| {
        let mut path = path.as_os_str().to_owned();
        path.push(ending);
        PathBuf::from(path)
    };
    endings().map(with).collect()
}

/// The version the simulator `program` says; or why it says none, in a sentence. One that does not
/// answer in time is stopped. None where `stop` ended it.
fn version(program: &Path, within: Duration, stop: &Stop) -> Result<Option<String>, String> {
    let shown = program.display();
    let until = Instant::now() + within;
    let (wake, woken) = channel();
    stop.wakes(wake.clone());
    if stop.stopped() {
        return Ok(None);
    }
    let launch = Launch {
        program: program.to_owned(),
        args: vec!["--version".into()],
        dir: None,
        log: None,
        kill_after: KILL_AFTER,
    };
    // (nobody listens any more once this gave up)
    let wake = Arc::new(move || {
        let _ = wake.send(());
    });
    let process = Process::start(launch, wake).map_err(|e| format!("{e}."))?;
    // the first line of each output that says something
    let [mut stdout, mut stderr] = [None, None];
    let ended = 'ended: loop {
        for event in process.take() {
            match event {
                ProcessEvent::Ended(ended) => break 'ended ended,
                ProcessEvent::Line { stream, text } => {
                    let text = plain(&text);
                    if text.trim().is_empty() {
                        continue;
                    }
                    let first = match stream {
                        Stream::Stdout => &mut stdout,
                        Stream::Stderr => &mut stderr,
                    };
                    first.get_or_insert(text);
                }
            }
        }
        if stop.stopped() {
            return Ok(None);
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || woken.recv_timeout(left).is_err() {
            let seconds = within.as_secs_f64();
            return Err(format!(
                "{shown} did not say its version within {seconds} s."
            ));
        }
    };
    if ended != Ended::Code(0) {
        let how = match ended {
            Ended::Code(code) => format!("it ended with code {code}"),
            Ended::Signal(signal) => format!("signal {signal} ended it"),
            Ended::Stopped => "it was stopped".to_owned(),
        };
        // (the loader starts its line with the program, which is named already)
        let own = format!("{shown}: ");
        let why = stderr.map_or(how, |line| {
            let line = line.trim();
            cut(line.strip_prefix(&own).unwrap_or(line))
        });
        return Err(format!("{shown} does not start: {why}"));
    }
    let said = stdout.unwrap_or_default();
    match said.trim().split_once(' ') {
        Some(("voxstrata", version)) if !version.trim().is_empty() => Ok(Some(cut(version))),
        _ if said.is_empty() => Err(format!("{shown} is not voxstrata: it says no version.")),
        _ => Err(format!(
            "{shown} is not voxstrata: its version is \"{}\".",
            cut(&said)
        )),
    }
}

/// `line` as text alone: without what a terminal takes for a command (colours, titles, links), and
/// without control characters. A tab is a space.
pub(crate) fn plain(line: &str) -> String {
    const ESCAPE: char = '\u{1b}';
    let mut plain = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        let command = match c {
            ESCAPE => chars.next(),
            // (the same as one character)
            '\u{9b}' => Some('['),
            '\u{9d}' => Some(']'),
            '\t' => {
                plain.push(' ');
                continue;
            }
            c => {
                if !c.is_control() {
                    plain.push(c);
                }
                continue;
            }
        };
        match command {
            // its numbers, then a letter
            Some('[') => {
                chars.find(|c| ('@'..='~').contains(c));
            }
            // a text up to a bell or `ESC \`
            Some(']' | 'P' | 'X' | '^' | '_') => {
                while let Some(c) = chars.next() {
                    if matches!(c, '\u{7}' | '\u{9c}') {
                        break;
                    }
                    if c == ESCAPE {
                        chars.next_if_eq(&'\\');
                        break;
                    }
                }
            }
            // more of it, then its last
            Some(' '..='/') => {
                chars.find(|c| !(' '..='/').contains(c));
            }
            _ => {}
        }
    }
    plain
}

/// `line` without the space around it, cut where it is longer than anyone reads.
fn cut(line: &str) -> String {
    cut_at(line, MOST_SAID)
}

/// `line` without the space around it, cut after `most` characters.
pub(crate) fn cut_at(line: &str, most: usize) -> String {
    let line = line.trim();
    match line.char_indices().nth(most) {
        Some((end, _)) => format!("{}\u{2026}", &line[..end]),
        None => line.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_of_windows_has_an_ending_of_pathext() {
        let named = |path: &str, endings: Option<&str>| -> Vec<String> {
            with_endings(Path::new(path), endings.map(OsString::from))
                .iter()
                .map(|path| path.display().to_string())
                .collect()
        };
        assert_eq!(
            named("voxstrata", None),
            [
                "voxstrata.COM",
                "voxstrata.EXE",
                "voxstrata.BAT",
                "voxstrata.CMD"
            ]
        );
        assert_eq!(named("voxstrata.exe", None), ["voxstrata.exe"]);
        // a dot in its name is no ending
        assert_eq!(
            named("gcc-14.2", Some(".EXE;; .py")),
            ["gcc-14.2.EXE", "gcc-14.2.py"]
        );
        assert_eq!(named("a.PY", Some(".EXE;.py")), ["a.PY"]);
        assert_eq!(named("a", Some(" ")).len(), 4);
    }

    #[test]
    fn a_long_line_is_cut() {
        assert_eq!(cut(" short \t"), "short");
        assert_eq!(cut(&"\u{e4}".repeat(400)).chars().count(), MOST_SAID + 1);
    }
}

//! Where the simulator and its compiler are looked for. Each lookup sees an environment of the
//! test's own, never that of the machine, and each program asked for its version is a fake.
#![cfg(not(target_arch = "wasm32"))]

mod supervised;

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
#[cfg(unix)]
use supervised::nothing_is_left_of;
use tempfile::TempDir;
use voxstrata_compute::find::{self, CONTRACTS_VERSION, FindError, FoundBy, Stop, VERSION_WITHIN};
use voxstrata_devhost::fakes;
use voxstrata_doc::builder::check::Engine;

/// An environment of these variables alone.
fn env<const N: usize>(vars: [(&str, OsString); N]) -> impl Fn(&str) -> Option<OsString> {
    let mut vars: HashMap<String, OsString> = vars.map(|(k, v)| (k.to_owned(), v)).into();
    // (Windows spells the file found as this does)
    vars.insert("PATHEXT".into(), ".exe".into());
    move |name| vars.get(name).cloned()
}

/// A folder of one program, a simulator as `voxstrata` is on `PATH`.
struct Simulator {
    dir: TempDir,
    program: PathBuf,
}

impl Simulator {
    fn new(script: Value) -> Simulator {
        let dir = tempfile::tempdir().unwrap();
        let mut script = script;
        script["pids"] = "pids.txt".into();
        let made = fakes::simulator(&script, dir.path());
        let name = format!("voxstrata{}", std::env::consts::EXE_SUFFIX);
        let program = dir.path().join(name);
        std::fs::rename(made, &program).unwrap();
        Simulator { dir, program }
    }

    fn version(version: &str) -> Simulator {
        Simulator::new(json!({ "version": version }))
    }

    /// `PATH` with its folder alone.
    fn path(&self) -> OsString {
        std::env::join_paths([self.dir.path()]).unwrap()
    }

    /// How often it was started; nothing of it is left.
    fn starts(&self) -> usize {
        let pids = std::fs::read_to_string(self.dir.path().join("pids.txt")).unwrap_or_default();
        #[cfg(unix)]
        pids.lines()
            .for_each(|pid| nothing_is_left_of(pid.parse().unwrap()));
        pids.lines().count()
    }
}

/// A file that may be run, or not.
fn file(dir: &Path, name: &str, runs: bool) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if runs { 0o755 } else { 0o644 };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let _ = runs;
    path
}

/// The name of a program as the platform spells its file.
fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

#[test]
fn the_setting_wins_over_the_environment_and_the_path() {
    let [setting, variable, path] = ["1.0.0", "2.0.0", "3.0.0"].map(Simulator::version);
    let all = env([
        ("VOXSTRATA_BIN", variable.program.clone().into()),
        ("PATH", path.path()),
    ]);
    let found = find::simulator(Some(&setting.program), &all).unwrap();
    assert_eq!(
        (found.path, found.version.as_str(), found.from),
        (setting.program.clone(), "1.0.0", FoundBy::Setting)
    );
    assert_eq!((variable.starts(), path.starts()), (0, 0));
    let found = find::simulator(None, &all).unwrap();
    assert_eq!(
        (found.path, found.version.as_str(), found.from),
        (variable.program.clone(), "2.0.0", FoundBy::Variable)
    );
    assert_eq!(path.starts(), 0);
    // a variable of nothing is none
    for blank in ["", "  "] {
        let alone = env([("VOXSTRATA_BIN", blank.into()), ("PATH", path.path())]);
        let found = find::simulator(None, &alone).unwrap();
        assert_eq!(
            (found.path, found.version.as_str(), found.from),
            (path.program.clone(), "3.0.0", FoundBy::Path)
        );
    }
    assert_eq!((setting.starts(), variable.starts()), (1, 1));
    assert_eq!(path.starts(), 2);
}

#[test]
fn nothing_found_is_told_apart_from_what_is_wrong() {
    let empty = tempfile::tempdir().unwrap();
    let error = find::simulator(None, &env([("PATH", empty.path().into())])).unwrap_err();
    assert!(matches!(error, FindError::NotFound(_)), "{error:?}");
    assert_eq!(
        error.to_string(),
        "No voxstrata was found: VOXSTRATA_BIN is not set, and it is not on PATH."
    );
    assert_eq!(find::simulator(None, &env([])).unwrap_err(), error);
}

#[test]
fn a_setting_that_does_not_start_says_why() {
    let good = Simulator::version("3.0.0");
    let library = "voxstrata: error while loading shared libraries: libpetsc.so.3.22: cannot open \
                   shared object file: No such file or directory";
    let lacks = Simulator::new(json!({"version_error": format!("\n{library}\nmore of it")}));
    let elsewhere = env([
        ("VOXSTRATA_BIN", good.program.clone().into()),
        ("PATH", good.path()),
    ]);
    let refused = |setting: &Path| {
        let error = find::simulator(Some(setting), &elsewhere).unwrap_err();
        assert!(matches!(error, FindError::Unusable(_)), "{error:?}");
        error.to_string()
    };
    assert_eq!(
        refused(&lacks.program),
        format!("{} does not start: {library}", lacks.program.display())
    );
    assert_eq!(lacks.starts(), 1);
    let gone = good.dir.path().join("gone");
    assert_eq!(
        refused(&gone),
        format!("There is no file {}.", gone.display())
    );
    assert_eq!(
        refused(good.dir.path()),
        format!(
            "{} is a folder. Name the program in it.",
            good.dir.path().display()
        )
    );
    #[cfg(unix)]
    {
        let text = file(good.dir.path(), "notes.txt", false);
        assert_eq!(
            refused(&text),
            format!(
                "{} is not a program, or you may not run it.",
                text.display()
            )
        );
        // (it may be run, and is no program all the same)
        let empty = file(good.dir.path(), "broken", true);
        std::fs::write(&empty, [0x7f, b'E', b'L', b'F', 0, 0]).unwrap();
        assert!(refused(&empty).starts_with(&format!("{} does not start: ", empty.display())));
    }
    // another program
    let other = Simulator::new(json!({"name": "slidesim", "version": "1.2.3"}));
    assert_eq!(
        refused(&other.program),
        format!(
            "{} is not voxstrata: its version is \"slidesim 1.2.3\".",
            other.program.display()
        )
    );
    // nothing else was tried in its place
    assert_eq!((good.starts(), other.starts()), (0, 1));
}

#[test]
fn what_a_program_says_is_repeated_once_and_plain() {
    let dir = tempfile::tempdir().unwrap();
    let why = "error while loading shared libraries: libceed.so: cannot open shared object file";
    let said = |error: &str| {
        let program = fakes::simulator(&json!({"version_error": error}), dir.path());
        let shown = program.display().to_string();
        let error = find::simulator(Some(&program), &env([])).unwrap_err();
        let error = error.to_string();
        let said = error.strip_prefix(&format!("{shown} does not start: "));
        said.unwrap_or_else(|| panic!("{error}")).to_owned()
    };
    // the loader starts its line with the program
    let program = dir.path().join(exe("fake-voxstrata"));
    assert_eq!(said(&format!("{}: {why}", program.display())), why);
    // colours, a title of the terminal, a link, and what else is no text
    for coloured in [
        format!("\u{1b}[1;31m{}: \u{1b}[0m{why}\u{1b}[K", program.display()),
        format!("\u{1b}[0m\n\u{1b}]0;a title\u{7}\u{1b}(B{why}\u{8}\u{0}"),
        format!("\u{1b}]8;;https://a.b\u{1b}\\{why}\u{1b}]8;;\u{1b}\\"),
        format!("\u{9b}31m{why}\u{1b}[0"),
    ] {
        assert_eq!(said(&coloured), why, "{coloured:?}");
    }
    assert_eq!(said("no\tlibrary"), "no library");
}

#[test]
fn a_path_that_is_not_from_the_root_is_refused() {
    let good = Simulator::version("3.0.0");
    for relative in ["voxstrata", "bin/voxstrata", "./voxstrata", "~/voxstrata"] {
        let error = find::simulator(Some(Path::new(relative)), &env([("PATH", good.path())]));
        assert_eq!(
            error.unwrap_err().to_string(),
            format!("{relative} is not a full path. Write it from the root of the disk.")
        );
        let named = env([("VOXSTRATA_BIN", relative.into()), ("PATH", good.path())]);
        assert_eq!(
            find::simulator(None, &named).unwrap_err().to_string(),
            format!(
                "VOXSTRATA_BIN: {relative} is not a full path. Write it from the root of the disk."
            )
        );
    }
    assert_eq!(good.starts(), 0);
}

#[test]
fn a_program_that_does_not_answer_is_given_up_and_ended() {
    assert_eq!(VERSION_WITHIN, Duration::from_secs(10));
    let slow = Simulator::new(json!({"version_ms": 90_000, "ignore_sigterm": cfg!(unix)}));
    let within = Duration::from_millis(400);
    let started = Instant::now();
    let error = find::simulator_within(Some(&slow.program), &env([]), within, &Stop::default())
        .unwrap_err();
    assert!(started.elapsed() >= within);
    assert!(started.elapsed() < Duration::from_secs(60));
    assert_eq!(
        error.to_string(),
        format!(
            "{} did not say its version within 0.4 s.",
            slow.program.display()
        )
    );
    // (it does not obey, so it is gone only once it was killed)
    assert!(slow.starts() <= 1);
}

#[test]
fn a_program_whose_answer_is_not_wanted_any_more_is_ended() {
    let slow = Simulator::new(json!({"version_ms": 90_000}));
    let stop = Stop::default();
    let within = Duration::from_secs(80);
    let ask = |stop: &Stop| {
        let started = Instant::now();
        let answer = find::simulator_within(Some(&slow.program), &env([]), within, stop);
        assert_eq!(answer, Err(FindError::Stopped));
        assert!(started.elapsed() < within, "it was waited for");
    };
    std::thread::scope(|scope| {
        let asking = scope.spawn(|| ask(&stop));
        supervised::holds_a_line(&slow.dir.path().join("pids.txt"));
        stop.stop();
        asking.join().unwrap();
    });
    assert_eq!(slow.starts(), 1);
    // one that is stopped before it starts never does
    assert!(stop.stopped());
    ask(&stop);
    assert_eq!(slow.starts(), 1);
}

#[test]
fn the_file_of_the_simulator_is_looked_at_and_not_started() {
    let [variable, path] = ["2.0.0", "3.0.0"].map(Simulator::version);
    let all = env([
        ("VOXSTRATA_BIN", variable.program.clone().into()),
        ("PATH", path.path()),
    ]);
    assert_eq!(
        find::simulator_file(Some(&path.program), &all),
        Ok((path.program.clone(), FoundBy::Setting))
    );
    assert_eq!(
        find::simulator_file(None, &all),
        Ok((variable.program.clone(), FoundBy::Variable))
    );
    assert_eq!(
        find::simulator_file(None, &env([("PATH", path.path())])),
        Ok((path.program.clone(), FoundBy::Path))
    );
    // what is wrong is said as the lookup that starts it says it
    let gone = path.dir.path().join("gone");
    assert_eq!(
        find::simulator_file(Some(&gone), &all),
        Err(FindError::Unusable(format!(
            "There is no file {}.",
            gone.display()
        )))
    );
    let wrong = env([("VOXSTRATA_BIN", gone.into())]);
    assert_eq!(
        find::simulator_file(None, &wrong).unwrap_err(),
        find::simulator(None, &wrong).unwrap_err()
    );
    assert_eq!((variable.starts(), path.starts()), (0, 0));
}

#[test]
fn a_program_on_the_path_is_the_first_that_may_be_run() {
    let good = Simulator::version("3.0.0");
    let [folder, text] = [(); 2].map(|()| tempfile::tempdir().unwrap());
    std::fs::create_dir(folder.path().join(exe("voxstrata"))).unwrap();
    let mut before = vec![PathBuf::new(), PathBuf::from("."), folder.path().to_owned()];
    if cfg!(unix) {
        file(text.path(), "voxstrata", false);
        before.push(text.path().to_owned());
    }
    before.push(good.dir.path().to_owned());
    let path = std::env::join_paths(before).unwrap();
    let found = find::simulator(None, &env([("PATH", path)])).unwrap();
    assert_eq!(found.path, good.program);
    assert_eq!(good.starts(), 1);
}

#[test]
fn the_compiler_asked_for_is_the_engines() {
    let dir = tempfile::tempdir().unwrap();
    let [cpp, c, clang, gcc] =
        ["c++", "cc", "clang++", "gcc-14"].map(|name| file(dir.path(), &exe(name), true));
    let path = ("PATH", OsString::from(dir.path()));
    let alone = env([path.clone()]);
    assert_eq!(find::compiler(Engine::Voxel, &alone), Ok(cpp.clone()));
    assert_eq!(find::compiler(Engine::Fem, &alone), Ok(c.clone()));
    // the variables: a name on PATH, a path, and arguments after either
    let named = env([
        path.clone(),
        ("CXX", clang.clone().into()),
        ("CC", " gcc-14 -m64 ".into()),
    ]);
    assert_eq!(find::compiler(Engine::Voxel, &named), Ok(clang));
    assert_eq!(find::compiler(Engine::Fem, &named), Ok(gcc));
    let blank = env([path.clone(), ("CXX", " ".into()), ("CC", "".into())]);
    assert_eq!(find::compiler(Engine::Voxel, &blank), Ok(cpp));
    assert_eq!(find::compiler(Engine::Fem, &blank), Ok(c));
    // one that is named and not there is not replaced by the usual one
    let wrong = env([path, ("CXX", "no-such-compiler".into())]);
    let error = find::compiler(Engine::Voxel, &wrong).unwrap_err();
    assert!(matches!(error, FindError::Unusable(_)));
    assert_eq!(error.to_string(), "CXX: no-such-compiler is not on PATH.");
    let nothing = env([]);
    for (engine, said) in [
        (
            Engine::Voxel,
            "No C++ compiler was found: CXX is not set, and c++ is not on PATH.",
        ),
        (
            Engine::Fem,
            "No C compiler was found: CC is not set, and cc is not on PATH.",
        ),
    ] {
        let error = find::compiler(engine, &nothing).unwrap_err();
        assert!(matches!(error, FindError::NotFound(_)));
        assert_eq!(error.to_string(), said);
    }
}

#[test]
fn a_version_other_than_that_of_the_contracts_is_a_warning() {
    let found = |version: &str| {
        let simulator = Simulator::version(version);
        let found = find::simulator(Some(&simulator.program), &env([])).unwrap();
        assert_eq!(simulator.starts(), 1);
        found
    };
    assert_eq!(found(CONTRACTS_VERSION).warning(), None);
    let warning = found("0.2.9").warning().unwrap();
    assert!(warning.contains("0.2.9") && warning.contains(CONTRACTS_VERSION));
}

#[test]
fn the_version_of_the_contracts_is_that_of_the_lock_file() {
    let lock = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");
    let lock = std::fs::read_to_string(lock).unwrap();
    let package = format!("name = \"contracts\"\nversion = \"{CONTRACTS_VERSION}\"\n");
    assert!(
        lock.replace("\r\n", "\n").contains(&package),
        "CONTRACTS_VERSION is {CONTRACTS_VERSION}, and Cargo.lock has another"
    );
}

/// The real simulator, where `VOXSTRATA_BIN` names one.
#[test]
fn the_real_simulator_says_its_version() {
    let Some(real) = std::env::var_os("VOXSTRATA_BIN") else {
        eprintln!("skipped: VOXSTRATA_BIN names no voxstrata");
        return;
    };
    let found = find::simulator(None, &env([("VOXSTRATA_BIN", real)])).unwrap();
    eprintln!("{} says {}", found.path.display(), found.version);
    assert!(!found.version.is_empty());
}

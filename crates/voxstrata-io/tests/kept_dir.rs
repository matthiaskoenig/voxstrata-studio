//! The directory tests keep files in until their process ends: one a process, held by a lock
//! while the process lives, and those of processes which ended removed.

use std::fs::{File, OpenOptions};
use std::path::Path;
use std::time::{Duration, SystemTime};

use voxstrata_io::testing::{kept_dir, kept_dir_in};

/// A directory `name` under `base` as a process left it, with a store in it, last changed two
/// hours ago; its lock file, not held.
fn left(base: &Path, name: &str) -> File {
    let dir = base.join(name);
    std::fs::create_dir_all(dir.join("cubes.zarr")).unwrap();
    // (where a directory's time can be set)
    if let Ok(d) = File::open(&dir) {
        let _ = d.set_modified(SystemTime::now() - Duration::from_secs(7200));
    }
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(base.join(format!("{name}.lock")))
        .unwrap()
}

#[test]
fn a_kept_directory_is_the_process_s_own_and_empty() {
    let base = tempfile::tempdir().unwrap();
    let dir = kept_dir_in(base.path(), "stores");
    assert!(dir.is_dir() && dir.starts_with(base.path()));
    let named = format!("stores-{}", std::process::id());
    assert_eq!(dir.file_name().unwrap().to_string_lossy(), named);
    // held by its lock while the process lives
    let lock = File::open(base.path().join(format!("{named}.lock"))).expect("its lock");
    assert!(lock.try_lock().is_err(), "the process holds the lock");
    // asked for again (a test run again in the process): empty again, and still held
    std::fs::write(dir.join("left"), b"x").unwrap();
    let again = kept_dir_in(base.path(), "stores");
    assert_eq!(again, dir);
    assert_eq!(std::fs::read_dir(&again).unwrap().count(), 0);
    assert!(lock.try_lock().is_err(), "the process holds the lock");
}

#[test]
fn the_directory_of_a_process_which_lives_is_left_alone_however_old() {
    let base = tempfile::tempdir().unwrap();
    // another run of the same tests, still going after two hours: it holds its lock
    let lock = left(base.path(), "stores-1");
    lock.lock().unwrap();
    kept_dir_in(base.path(), "stores");
    assert!(
        base.path().join("stores-1/cubes.zarr").is_dir(),
        "the store of a run still going is kept"
    );
    // the run ended (a process which ends lets its lock go): its directory and lock are removed
    drop(lock);
    let dir = kept_dir_in(base.path(), "stores");
    assert!(!base.path().join("stores-1").exists());
    assert!(!base.path().join("stores-1.lock").exists());
    assert!(dir.is_dir());
}

#[test]
fn what_is_not_a_run_s_directory_of_the_name_is_left_alone() {
    let base = tempfile::tempdir().unwrap();
    // another test's directory, whose run ended; and a directory with no lock (not known to
    // be of a process which ended)
    drop(left(base.path(), "volumes-1"));
    std::fs::create_dir_all(base.path().join("stores-2")).unwrap();
    kept_dir_in(base.path(), "stores");
    assert!(base.path().join("volumes-1").is_dir());
    assert!(base.path().join("stores-2").is_dir());
}

#[test]
fn the_kept_directory_lies_in_the_system_s_temporary_directory() {
    let dir = kept_dir("voxstrata-io-kept-dir-test");
    assert!(dir.starts_with(std::env::temp_dir().join("voxstrata-tests")));
}

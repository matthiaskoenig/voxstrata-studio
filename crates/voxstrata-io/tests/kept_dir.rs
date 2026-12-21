//! The directory tests keep files in until their process ends: one a process, and those left
//! by earlier processes removed.

use std::time::Duration;

use voxstrata_io::testing::{kept_dir, kept_dir_in};

#[test]
fn a_kept_directory_is_the_process_s_own_and_empty() {
    let base = tempfile::tempdir().unwrap();
    let hour = Duration::from_secs(3600);
    let dir = kept_dir_in(base.path(), "stores", hour);
    assert!(dir.is_dir() && dir.starts_with(base.path()));
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with(&format!("-{}", std::process::id()))
    );
    // asked for again (a test run again in the process): empty again
    std::fs::write(dir.join("left"), b"x").unwrap();
    let again = kept_dir_in(base.path(), "stores", hour);
    assert_eq!(again, dir);
    assert_eq!(std::fs::read_dir(&again).unwrap().count(), 0);
}

#[test]
fn the_directories_earlier_processes_left_are_removed_once_they_are_old() {
    let base = tempfile::tempdir().unwrap();
    // what a process which ended left, and another test's directory
    let left = base.path().join("stores-1");
    std::fs::create_dir_all(left.join("cubes.zarr")).unwrap();
    let other = base.path().join("volumes-1");
    std::fs::create_dir_all(&other).unwrap();
    // young: it may be of a process still running
    let dir = kept_dir_in(base.path(), "stores", Duration::from_secs(3600));
    assert!(left.is_dir() && dir.is_dir());
    // old: removed; the other test's is not this one's to remove
    std::thread::sleep(Duration::from_millis(20));
    let dir = kept_dir_in(base.path(), "stores", Duration::from_millis(10));
    assert!(!left.exists(), "the directory left is removed");
    assert!(other.is_dir() && dir.is_dir());
}

#[test]
fn the_kept_directory_lies_in_the_system_s_temporary_directory() {
    let dir = kept_dir("voxstrata-io-kept-dir-test");
    assert!(dir.starts_with(std::env::temp_dir().join("voxstrata-tests")));
    std::fs::remove_dir_all(dir).unwrap();
}

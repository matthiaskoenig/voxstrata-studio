//! An archive of the model editor taken into a folder: whole, or not at all.
#![cfg(not(target_arch = "wasm32"))]

#[path = "common/archive.rs"]
mod archive;
#[path = "common/study.rs"]
mod study;

use std::path::{Path, PathBuf};

use archive::{Entry, entry, stored, zip};
use pollster::block_on;
use serde_json::{Value, json};
use voxstrata_studio::builder::files::{MAX_MODEL, MAX_SCENE, MAX_STUDY};
use voxstrata_studio::builder::take_in::{
    Origin, OriginService, OwnFolder, TakeInError, origin_in, take_in,
};
use voxstrata_studio::unzip::{Limits, unzip};

/// The files of the channel, as the editor's archive holds them.
fn editor() -> Vec<Entry> {
    let (_root, files) = files();
    let of = |name: &str| std::fs::read(files.join(name)).unwrap();
    vec![
        entry("cell.xml", &of("cell.xml")),
        entry("scene.json", &of("scene.json")),
        entry("study.json", &of("study.json")),
        entry("domains.json", b"{\"domains\": []}"),
        entry("tissue.composition.json", b"{\"name\": \"channel\"}"),
    ]
}

fn files() -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let dir = study::channel(root.path()).parent().unwrap().to_owned();
    (root, dir)
}

fn take(archive: &[u8], folder: &Path, overwrite: bool) -> Result<PathBuf, TakeInError> {
    block_on(take_in(archive.into(), folder.into(), overwrite, None))
}

/// Everything in a folder, by its path, and what each file holds.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for there in std::fs::read_dir(dir).unwrap() {
            let path = there.unwrap().path();
            // (with `/` between its parts on every system)
            let name = path.strip_prefix(root).unwrap().display().to_string();
            let name = name.replace(std::path::MAIN_SEPARATOR, "/");
            if path.is_dir() {
                out.push((name, Vec::new()));
                walk(root, &path, out);
            } else {
                out.push((name, std::fs::read(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn names(dir: &Path) -> Vec<String> {
    tree(dir).into_iter().map(|(name, _)| name).collect()
}

/// That the archive of `entries` is refused for `why`, and leaves nothing.
#[track_caller]
fn refused(entries: &[Entry], why: &str) {
    refused_bytes(&zip(entries), why);
}

#[track_caller]
fn refused_bytes(archive: &[u8], why: &str) {
    let folder = tempfile::tempdir().unwrap();
    match take(archive, folder.path(), false) {
        Err(TakeInError::Refused(said)) => {
            assert!(said.contains(why), "{why:?} is not in {said:?}")
        }
        other => panic!("not refused for {why:?}: {other:?}"),
    }
    assert_eq!(names(folder.path()), [""; 0], "something is left");
}

/// The editor's archive with `more` in it.
fn with(more: Entry) -> Vec<Entry> {
    let mut entries = editor();
    entries.push(more);
    entries
}

fn without(name: &str) -> Vec<Entry> {
    let mut entries = editor();
    entries.retain(|e| e.name != name.as_bytes());
    entries
}

#[test]
fn an_archive_of_the_editor_is_taken_in() {
    let folder = tempfile::tempdir().unwrap();
    let study = take(&zip(&editor()), folder.path(), false).unwrap();
    assert_eq!(study, folder.path().join("study.json"));
    let (_root, files) = files();
    for name in ["cell.xml", "scene.json", "study.json"] {
        let [ours, theirs] =
            [folder.path(), &files].map(|dir| std::fs::read(dir.join(name)).unwrap());
        assert!(ours == theirs, "{name} is another");
    }
    // (and nothing of its own: no origin was given)
    let all = [
        "cell.xml",
        "domains.json",
        "scene.json",
        "study.json",
        "tissue.composition.json",
    ];
    assert_eq!(names(folder.path()), all);
}

#[test]
fn files_in_folders_and_files_kept_as_they_are_are_taken_in() {
    let folder = tempfile::tempdir().unwrap();
    let mut entries = with(stored("maps/deep/map.bin", &[7; 4000]));
    entries.push(entry("maps/\u{e4}.txt", b"a"));
    entries.push(entry("empty", b""));
    take(&zip(&entries), folder.path(), false).unwrap();
    let map = std::fs::read(folder.path().join("maps/deep/map.bin")).unwrap();
    assert_eq!(map, [7; 4000]);
    assert_eq!(
        std::fs::read(folder.path().join("maps/\u{e4}.txt")).unwrap(),
        b"a"
    );
    assert_eq!(std::fs::read(folder.path().join("empty")).unwrap(), b"");
}

#[test]
fn a_folder_that_is_not_there_is_made_and_goes_again_where_nothing_is_taken_in() {
    let root = tempfile::tempdir().unwrap();
    let new = root.path().join("new");
    take(&zip(&without("scene.json")), &new, false).unwrap_err();
    assert!(!new.exists());
    take(&zip(&editor()), &new, false).unwrap();
    assert!(new.join("study.json").exists());
}

#[test]
fn an_archive_that_leaves_its_folder_is_refused() {
    let elsewhere = tempfile::tempdir().unwrap();
    let whole = elsewhere.path().join("x").display().to_string();
    let out = "leads out of the folder";
    for name in [
        &*whole,
        "/x",
        "../x",
        "a/../../x",
        "a/..",
        "..",
        "C:/x",
        "C:x",
        "\\x",
        "..\\x",
    ] {
        refused(&with(entry(name, b"x")), out);
    }
    assert_eq!(names(elsewhere.path()), [""; 0]);
    for name in [
        "",
        "a//b",
        "./x",
        "a/./b",
        "a\0b",
        "a\nb",
        "ab:c",
        "nul",
        "a/CON.txt",
        "a ",
        "b.",
    ] {
        refused(&with(entry(name, b"x")), "is no name of a file");
    }
}

#[test]
fn an_archive_with_a_file_in_studios_own_folder_of_the_way_is_refused() {
    // (the folder the files are written into before they take their places: a file the archive
    // names there would be moved into it and go with it, without a word)
    let own = "is a name Studio keeps for the files on their way";
    let id = std::process::id();
    for name in [
        format!(".take-in.{id}.0.tmp/new/x"),
        format!(".take-in.{id}.0.tmp"),
        ".take-in.x".to_owned(),
        ".TAKE-IN.1.2.tmp/x".to_owned(),
    ] {
        refused(&with(entry(&name, b"x")), own);
    }
    // below another folder such a name is a name like any other
    let folder = tempfile::tempdir().unwrap();
    let inner = with(entry("maps/.take-in.1.0.tmp", b"x"));
    take(&zip(&inner), folder.path(), false).unwrap();
    assert!(names(folder.path()).contains(&"maps/.take-in.1.0.tmp".to_owned()));
}

#[test]
fn an_archive_without_its_study_or_its_scene_is_refused() {
    refused(&without("study.json"), "holds no study.json");
    refused(&without("scene.json"), "holds no scene.json");
    refused(&[], "holds no study.json");
    for name in ["study.json", "scene.json"] {
        let mut entries = without(name);
        entries.push(entry(name, b"{\"version\": "));
        refused(&entries, &format!("{name} is no JSON"));
        let mut entries = without(name);
        entries.push(entry(name, b"[1]"));
        refused(&entries, &format!("{name} is no JSON object"));
    }
}

#[test]
fn a_file_that_studio_would_not_open_is_refused_before_it_is_parsed() {
    // (none of them is JSON or SBML: that is not looked at any more)
    let blank = |size: u64| vec![b' '; size as usize + 1];
    for (name, most) in [("study.json", MAX_STUDY), ("scene.json", MAX_SCENE)] {
        let mut entries = without(name);
        entries.push(stored(name, &blank(most)));
        let why = format!("{name} is larger than {} MiB", most >> 20);
        refused(&entries, &why);
    }
    // the cell model that the study names, and no other file
    let model = stored("cell.xml", &blank(MAX_MODEL));
    let mut entries = without("cell.xml");
    entries.push(model.clone());
    refused(&entries, "cell.xml is larger than 64 MiB");
    entries.retain(|e| e.name != b"study.json");
    let mut study: Value = serde_json::from_str(&study::study()).unwrap();
    study["cells"]["model"] = json!("other.xml");
    entries.push(entry("study.json", study.to_string().as_bytes()));
    let folder = tempfile::tempdir().unwrap();
    take(&zip(&entries), folder.path(), false).unwrap();
    // another scene than the usual one
    study["scene"] = json!("./other.json");
    let mut entries = without("study.json");
    entries.push(entry("study.json", study.to_string().as_bytes()));
    entries.push(stored("other.json", &blank(MAX_SCENE)));
    refused(&entries, "other.json is larger than 32 MiB");
}

#[test]
fn an_older_origin_goes_with_the_study_it_was_of() {
    let folder = tempfile::tempdir().unwrap();
    let older = folder.path().join("voxstrata-studio.json");
    std::fs::write(&older, "older").unwrap();
    // it is asked about as any other file, though the archive holds none
    let exists = Err(TakeInError::Exists(vec!["voxstrata-studio.json".into()]));
    assert_eq!(take(&zip(&editor()), folder.path(), false), exists);
    assert_eq!(std::fs::read(&older).unwrap(), b"older");
    take(&zip(&editor()), folder.path(), true).unwrap();
    assert!(!older.exists(), "it says where another study came from");
    assert_eq!(names(folder.path()).len(), editor().len());
}

#[test]
fn an_archive_that_grows_past_its_limit_is_refused() {
    let limits = |files, bytes| Limits { files, bytes };
    let zeros = vec![0; 1 << 20];
    let one = zip(&[entry("a", &zeros), stored("b", b"four")]);
    assert_eq!(unzip(&one, limits(2, (1 << 20) + 4)).unwrap().len(), 2);
    let why = unzip(&one, limits(2, (1 << 20) + 3)).unwrap_err();
    assert!(why.contains("more than"), "{why}");
    let why = unzip(&one, limits(1, usize::MAX)).unwrap_err();
    assert!(why.contains("2 files"), "{why}");
    // what the headers say is not what counts
    let mut lies = entry("a", &zeros);
    lies.size = 3;
    let why = unzip(&zip(&[lies.clone()]), limits(2, 1 << 10)).unwrap_err();
    assert!(why.contains("more than"), "{why}");
    refused(&with(lies), "is damaged");
    let mut lies = stored("a", b"four");
    lies.size = 3;
    refused(&with(lies), "is damaged");
    let standard = limits(1000, 512 << 20);
    assert_eq!(Limits::default(), standard);
}

#[test]
fn entries_that_are_no_files_are_refused() {
    let of = |name: &str, mode: u32| Entry {
        mode,
        ..stored(name, b"/etc/passwd")
    };
    refused(&with(of("link", 0o120777)), "is a link");
    refused(&with(of("pipe", 0o010644)), "is no file");
    refused(&with(of("device", 0o020644)), "is no file");
    refused(&with(of("folder", 0o040755)), "is a folder");
    refused(&with(entry("folder/", b"")), "is a folder");
    let folder = tempfile::tempdir().unwrap();
    take(&zip(&with(of("file", 0o100644))), folder.path(), false).unwrap();
}

#[test]
fn a_file_that_is_there_twice_is_refused() {
    refused(&with(entry("study.json", b"{}")), "holds study.json twice");
    // a file is no folder as well
    let mut entries = with(entry("a", b""));
    entries.push(entry("a/b", b""));
    refused(&entries, "a is a file and a folder");
    // where the names of files know no case
    let entries = with(entry("Study.JSON", b"{}"));
    if cfg!(any(windows, target_os = "macos")) {
        refused(&entries, "are one file on this computer");
    } else {
        let folder = tempfile::tempdir().unwrap();
        take(&zip(&entries), folder.path(), false).unwrap();
        assert_eq!(names(folder.path()).len(), 6);
    }
}

#[test]
fn an_archive_of_a_kind_that_is_not_read_says_which() {
    for flag in [0, 6, 13] {
        let mut locked = entry("secret", b"x");
        locked.flags |= 1 << flag;
        refused(&with(locked), "encrypted");
    }
    let mut bzip = entry("a", b"x");
    bzip.method = 12;
    refused(&with(bzip), "packed in a way");
    // ZIP64: by a field of an entry, by a size that is elsewhere, by the end of the archive
    let mut large = entry("a", b"x");
    large.extra = vec![1, 0, 8, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    refused(&with(large), "ZIP64");
    let mut large = entry("a", b"x");
    large.size = u32::MAX;
    refused(&with(large), "ZIP64");
    let mut archive = zip(&editor());
    let end = archive.len() - 22;
    let locator = [&0x0706_4b50u32.to_le_bytes()[..], &[0; 16]].concat();
    archive.splice(end..end, locator);
    refused_bytes(&archive, "ZIP64");
    let mut archive = zip(&editor());
    let end = archive.len() - 22;
    archive[end + 8..end + 12].fill(0xff);
    refused_bytes(&archive, "ZIP64");
}

#[test]
fn an_archive_that_is_damaged_is_refused() {
    refused_bytes(b"", "is no ZIP archive");
    refused_bytes(b"PK\x03\x04 and no more", "is no ZIP archive");
    refused_bytes(study::study().as_bytes(), "is no ZIP archive");
    let mut wrong = entry("a", b"some bytes");
    wrong.crc ^= 1;
    refused(&with(wrong), "is damaged");
    let mut cut = entry("a", &(0..200).collect::<Vec<u8>>());
    cut.packed.truncate(20);
    refused(&with(cut), "is damaged");
    // the two places that name a file agree
    let mut two = entry("a", b"some bytes");
    two.local_name = b"b".to_vec();
    refused(&with(two), "is damaged");
    let mut name = entry("a", b"");
    name.name = vec![0xff, 0xfe];
    name.local_name = name.name.clone();
    refused(&with(name), "cannot be read");
    // cut anywhere, or a byte changed anywhere, it never panics and never writes outside
    let whole = zip(&editor());
    for cut in (0..whole.len()).step_by(7) {
        assert!(unzip(&whole[..cut], Limits::default()).is_err());
    }
    for at in (0..whole.len()).step_by(3) {
        let mut changed = whole.clone();
        changed[at] ^= 0xff;
        let _ = unzip(
            &changed,
            Limits {
                files: 10,
                bytes: 1 << 20,
            },
        );
    }
}

#[test]
fn files_that_share_their_bytes_are_refused() {
    // (a small archive whose every entry inflates the same bytes: here b is inside of a)
    let b = entry("b", b"x");
    let inner = zip(std::slice::from_ref(&b));
    let inner = &inner[..30 + 1 + b.packed.len()];
    let mut archive = zip(&[stored("a", inner), b]);
    let second = archive.len() - 22 - 47;
    assert_eq!(archive[second..second + 4], *b"PK\x01\x02");
    archive[second + 42..second + 46].copy_from_slice(&31u32.to_le_bytes());
    let why = unzip(&archive, Limits::default()).unwrap_err();
    assert!(why.contains("share their bytes"), "{why}");
}

#[test]
fn what_is_there_is_named_and_not_written_over_unasked() {
    let folder = tempfile::tempdir().unwrap();
    for (name, holds) in [
        ("study.json", "mine"),
        ("notes.txt", "keep"),
        ("cell.xml", "old"),
    ] {
        std::fs::write(folder.path().join(name), holds).unwrap();
    }
    let before = tree(folder.path());
    let archive = zip(&editor());
    let there = vec!["cell.xml".to_owned(), "study.json".to_owned()];
    assert_eq!(
        take(&archive, folder.path(), false),
        Err(TakeInError::Exists(there))
    );
    assert_eq!(tree(folder.path()), before);
    // asked: those are replaced, and no other
    take(&archive, folder.path(), true).unwrap();
    assert_eq!(
        std::fs::read(folder.path().join("notes.txt")).unwrap(),
        b"keep"
    );
    assert_eq!(
        std::fs::read(folder.path().join("study.json")).unwrap(),
        study::study().into_bytes()
    );
    assert_eq!(names(folder.path()).len(), 6);
}

#[test]
fn what_cannot_be_taken_in_whole_leaves_the_folder_as_it_was() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("cell.xml"), "old").unwrap();
    // a folder stands where a file is to go: it is not replaced, whatever was asked
    std::fs::create_dir_all(folder.path().join("study.json/mine")).unwrap();
    let before = tree(folder.path());
    for overwrite in [false, true] {
        match take(&zip(&editor()), folder.path(), overwrite) {
            Err(TakeInError::Io { path, why }) => {
                assert_eq!(path, folder.path().join("study.json"));
                assert!(why.contains("a folder"), "{why}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(tree(folder.path()), before);
    }
    // and a file where a folder is to go
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("maps"), "mine").unwrap();
    let before = tree(other.path());
    let archive = zip(&with(entry("maps/a.bin", b"a")));
    assert!(matches!(
        take(&archive, other.path(), true),
        Err(TakeInError::Io { .. })
    ));
    assert_eq!(tree(other.path()), before);
}

#[cfg(unix)]
#[test]
fn a_link_in_the_folder_is_not_followed_out_of_it() {
    let (folder, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::os::unix::fs::symlink(outside.path(), folder.path().join("maps")).unwrap();
    let archive = zip(&with(entry("maps/a.bin", b"a")));
    for overwrite in [false, true] {
        let done = take(&archive, folder.path(), overwrite);
        assert!(matches!(done, Err(TakeInError::Io { .. })), "{done:?}");
    }
    assert_eq!(names(outside.path()), [""; 0]);
    // a file that is a link is there, also where it leads nowhere, and is replaced itself
    let (folder, mine) = (tempfile::tempdir().unwrap(), outside.path().join("mine"));
    std::os::unix::fs::symlink(&mine, folder.path().join("cell.xml")).unwrap();
    let archive = zip(&editor());
    let there = TakeInError::Exists(vec!["cell.xml".into()]);
    assert_eq!(take(&archive, folder.path(), false), Err(there));
    take(&archive, folder.path(), true).unwrap();
    assert!(!mine.exists());
    let kind = std::fs::symlink_metadata(folder.path().join("cell.xml")).unwrap();
    assert!(kind.is_file());
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_written_says_so() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let rights = |mode| std::fs::set_permissions(folder.path(), PermissionsExt::from_mode(mode));
    rights(0o500).unwrap();
    // (whoever may write anywhere is not stopped by it)
    if std::fs::write(folder.path().join("probe"), "").is_ok() {
        println!("skipped: this user writes where nobody may");
        return;
    }
    let done = take(&zip(&editor()), folder.path(), false);
    rights(0o700).unwrap();
    assert!(matches!(done, Err(TakeInError::Io { .. })), "{done:?}");
    assert_eq!(names(folder.path()), [""; 0]);
}

#[test]
fn where_a_study_came_from_is_written_beside_it_where_it_is_known() {
    let origin = |composition: Option<&str>, service| Origin {
        composition: composition.map(Into::into),
        service,
    };
    let root = PathBuf::from("compositions");
    let cases = [
        (
            origin(
                Some("liver/channel"),
                OriginService::Started {
                    root: Some(root),
                    own: None,
                },
            ),
            json!({
                "version": "studio-origin/1",
                "composition": "liver/channel",
                "service": {"kind": "started", "root": "compositions"},
            }),
        ),
        (
            origin(
                None,
                OriginService::Started {
                    root: None,
                    own: None,
                },
            ),
            json!({"version": "studio-origin/1", "service": {"kind": "started"}}),
        ),
        (
            origin(
                None,
                OriginService::Named {
                    address: "http://127.0.0.1:9".into(),
                },
            ),
            json!({
                "version": "studio-origin/1",
                "service": {"kind": "named", "address": "http://127.0.0.1:9"},
            }),
        ),
    ];
    // one that an archive holds says nothing of where this one came from
    let archive: std::sync::Arc<[u8]> =
        zip(&with(entry("voxstrata-studio.json", b"{\"theirs\": 1}"))).into();
    for (origin, expected) in cases {
        let folder = tempfile::tempdir().unwrap();
        let done = take_in(
            archive.clone(),
            folder.path().into(),
            false,
            Some(origin.clone()),
        );
        block_on(done).unwrap();
        let path = folder.path().join("voxstrata-studio.json");
        let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(written, expected);
        let read: Origin = serde_json::from_value(written).unwrap();
        assert_eq!(read, origin);
        // it is one of the files that may be there
        let again = take_in(archive.clone(), folder.path().into(), false, Some(origin));
        let Err(TakeInError::Exists(there)) = block_on(again) else {
            panic!("it is there");
        };
        assert!(there.contains(&"voxstrata-studio.json".to_owned()));
    }
    let folder = tempfile::tempdir().unwrap();
    take(&archive, folder.path(), false).unwrap();
    assert!(!folder.path().join("voxstrata-studio.json").exists());
}

/// A program counts only where both are known: the files of the first builds of Studio name none, but
/// a digest of the command.
#[test]
fn a_service_is_another_where_that_is_known() {
    let of = |command: &[&str], dir: Option<&str>| {
        let command: Vec<String> = command.iter().map(|&word| word.into()).collect();
        OriginService::Started {
            root: None,
            own: Some(OwnFolder::of(&command, dir.map(Into::into))),
        }
    };
    let python = of(&["python", "serve"], None);
    assert!(python.is(&of(&["python", "serve", "--port", "1"], None)));
    assert!(!python.is(&of(&["python3", "serve"], None)));
    assert!(!python.is(&of(&["python", "serve"], Some("there"))));
    let folder = tempfile::tempdir().unwrap();
    let old = json!({
        "version": "studio-origin/1",
        "composition": "liver/channel",
        "service": {"kind": "started", "own": {"command": "ab".repeat(32), "dir": "here"}},
    });
    std::fs::write(folder.path().join("voxstrata-studio.json"), old.to_string()).unwrap();
    let old = origin_in(folder.path()).unwrap().unwrap().service;
    for program in ["python", "python3"] {
        let now = of(&[program, "serve"], Some("here"));
        assert!(now.is(&old) && old.is(&now), "{program}");
        assert!(!of(&[program, "serve"], Some("there")).is(&old));
        assert!(!of(&[program, "serve"], None).is(&old));
    }
}

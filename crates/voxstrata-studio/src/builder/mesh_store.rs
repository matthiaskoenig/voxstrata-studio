//! What of a mesh waits for the disk: the files a scene makes its mesh of are looked at and read,
//! and a mesh of the store is opened. Nothing here is for the window's thread.

use std::fs::{File, metadata};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use voxstrata_compute::find::{FindError, VERSION_WITHIN, simulator_within};
use voxstrata_compute::mesh::{Check, MESH, MESHES, discard};
use voxstrata_doc::builder::Role;
use voxstrata_io::mesh_json;

use super::files::{file_name, read, with_stop};
use super::mesh::{KeyOf, Known, Looked, Source, Stamp, key};
use super::mesh_view::MeshView;
use crate::settings::Environment;

/// The most bytes read of the files a scene makes its mesh of, together.
const MAX_SOURCES: u64 = 4 << 30;

/// The files of a vessel set that a mesh is made of, and whether each has to be there.
const TREES: [(&str, bool); 5] = [
    ("A.arrow", true),
    ("P.arrow", true),
    ("V.arrow", true),
    ("B.arrow", false),
    ("T.arrow", true),
];

/// The folder of the mesh with the key `key` in the folder `runs`.
pub(crate) fn folder(runs: &Path, key: &str) -> PathBuf {
    runs.join(MESHES).join(key)
}

/// The files `source` consists of, each with its size and its time; or a sentence.
fn parts(source: &Source) -> Result<Vec<(PathBuf, Stamp)>, String> {
    let mut files = Vec::new();
    if source.role == Role::Vessels {
        let graphs = source.path.join("graphs");
        files.extend(TREES.map(|(name, needed)| (graphs.join(name), needed)));
    } else {
        files.push((source.path.clone(), true));
    }
    let mut parts = Vec::new();
    for (path, needed) in files {
        let failed = |why: &str| Err(format!("{}: {why}", path.display()));
        match metadata(&path) {
            Ok(about) if about.is_file() => {
                parts.push((path, (about.len(), about.modified().ok())))
            }
            Ok(_) => return failed("it is not a file."),
            Err(e) if e.kind() == ErrorKind::NotFound && !needed => {}
            Err(e) if e.kind() == ErrorKind::NotFound => return failed("there is no such file."),
            Err(e) => return failed(&with_stop(&e.to_string())),
        }
    }
    Ok(parts)
}

/// Looks at the files of `of` and works out its key, and whether that mesh is kept in the folder
/// `runs`. Files that are as they are `known` are not read again; others are where it is
/// `thorough`. It ends early once it is not to `go_on`: what it says is for nobody then.
pub(crate) fn look(
    of: &KeyOf,
    known: Option<&Known>,
    runs: Option<&Path>,
    thorough: bool,
    go_on: &dyn Fn() -> bool,
) -> Looked {
    let mut found = Known {
        files: of.files.clone(),
        ..Known::default()
    };
    let mut paths = Vec::new();
    for source in &of.files {
        let parts = match parts(source) {
            Ok(parts) => parts,
            Err(why) => return Looked::Not(why),
        };
        found.stamps.extend(parts.iter().map(|(_, stamp)| *stamp));
        paths.push(parts);
    }
    let known = known.filter(|k| k.files == found.files && k.stamps == found.stamps);
    match known {
        Some(known) => found.hashes.clone_from(&known.hashes),
        None if !thorough => return Looked::Another,
        None => {
            let size: u64 = found.stamps.iter().map(|(size, _)| *size).sum();
            if size > MAX_SOURCES {
                return Looked::Not(too_large());
            }
            let mut left = MAX_SOURCES;
            for (source, parts) in of.files.iter().zip(&paths) {
                match hash(source, parts, &mut left, go_on) {
                    Ok(hash) => found.hashes.push((source.pointer.clone(), hash)),
                    Err(why) => return Looked::Not(why),
                }
            }
        }
    }
    let key = key(&of.scene, &found.hashes, &of.by);
    let kept = runs.is_some_and(|runs| folder(runs, &key).join(MESH).is_file());
    Looked::Key(key, found, kept)
}

fn too_large() -> String {
    let most = MAX_SOURCES >> 30;
    format!("What the scene makes its mesh of is larger than {most} GiB, the most Studio reads.")
}

/// The hash of the content of `source`: of its one file, or of the hashes of those of a vessel set
/// by their names. At most `left` bytes are read, and what was is taken off.
fn hash(
    source: &Source,
    parts: &[(PathBuf, Stamp)],
    left: &mut u64,
    go_on: &dyn Fn() -> bool,
) -> Result<[u8; 32], String> {
    let mut all = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    for (path, _) in parts {
        let failed = |e: std::io::Error| {
            let why = with_stop(&e.to_string());
            format!("{} cannot be read: {why}", path.display())
        };
        let mut file = File::open(path).map_err(failed)?;
        let mut one = Sha256::new();
        loop {
            if !go_on() {
                return Err(String::new());
            }
            let read = match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(failed(e)),
            };
            // (it may grow while it is read)
            *left = left.checked_sub(read as u64).ok_or_else(too_large)?;
            one.update(&buffer[..read]);
        }
        let one: [u8; 32] = one.finalize().into();
        if source.role != Role::Vessels {
            return Ok(one);
        }
        all.update(file_name(path));
        all.update(one);
    }
    Ok(all.finalize().into())
}

/// The mesh in the folder `dir` of the store, ready to be drawn; none where there is none. One that
/// cannot be read is taken out of the store, so that it is built anew.
pub(crate) async fn open(dir: &Path) -> Result<Option<MeshView>, String> {
    let path = dir.join(MESH);
    let bytes = match read(&path, mesh_json::MAX_BYTES as u64, "a mesh") {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            let why = with_stop(&e.to_string());
            return Err(format!("{} cannot be read: {why}", path.display()));
        }
    };
    let mesh = match mesh_json::read(&bytes) {
        Ok(mesh) => mesh,
        Err(why) => {
            discard(dir);
            return Err(why.to_string());
        }
    };
    drop(bytes);
    MeshView::new(&mesh).await.map(Some)
}

/// Finds out whether what `simulator` made is the mesh with the key `key` of `of`, before it gets
/// its place in the store: that the files of the scene and the simulator are still those the key is
/// of, and that it is a mesh. All is read again, whatever its size and its time say.
pub(crate) fn check(key: String, of: KeyOf, simulator: PathBuf, env: Environment) -> Check {
    Box::new(move |made, go_on, stop| {
        let is_same = match look(&of, None, None, true, go_on) {
            Looked::Key(now, ..) => now == key,
            Looked::Another | Looked::Not(_) => false,
        };
        if !is_same {
            return Err(
                "A file of the scene changed while the mesh was built, so the mesh is not kept. \
                 Build it again."
                    .to_owned(),
            );
        }
        let path = made.join(MESH);
        let bytes = read(&path, mesh_json::MAX_BYTES as u64, "a mesh").map_err(|e| {
            let why = with_stop(&e.to_string());
            format!("{} cannot be read: {why}", path.display())
        })?;
        mesh_json::read(&bytes).map_err(|why| why.to_string())?;
        drop(bytes);
        let now = simulator_within(Some(&simulator), &*env, VERSION_WITHIN, stop);
        match now {
            Ok(now) if now.version == of.by.version => Ok(()),
            // (the build says that it was stopped)
            Err(FindError::Stopped) => Ok(()),
            Ok(_) => Err(
                "The simulator changed while the mesh was built, so the mesh is not kept. Build it \
                 again."
                    .to_owned(),
            ),
            Err(why) => Err(format!(
                "The simulator does not say its version again, so the mesh is not kept. {why}"
            )),
        }
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::Arc;

    use serde_json::json;

    use super::super::mesh::Mesher;
    use super::*;

    fn a_scene(path: &Path, role: Role) -> KeyOf {
        KeyOf {
            scene: Arc::new(json!({"mesh": {"path": path.display().to_string()}})),
            by: Mesher {
                version: "1.0.0".into(),
                named: None,
            },
            files: vec![Source {
                pointer: "/mesh/path".into(),
                role,
                path: path.to_owned(),
            }],
        }
    }

    fn found(looked: Looked) -> (String, Known) {
        match looked {
            Looked::Key(key, known, _) => (key, known),
            Looked::Another => panic!("another"),
            Looked::Not(why) => panic!("{why}"),
        }
    }

    #[test]
    fn a_file_is_read_again_only_where_it_is_another() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.msh");
        std::fs::write(&path, vec![7; 3 << 20]).unwrap();
        let of = a_scene(&path, Role::Mesh);
        let asked = Cell::new(0);
        let go_on = || {
            asked.set(asked.get() + 1);
            true
        };
        let (key, known) = found(look(&of, None, None, true, &go_on));
        assert!(asked.get() >= 3, "in pieces");
        asked.set(0);
        let again = found(look(&of, Some(&known), None, false, &go_on));
        assert_eq!((again, asked.get()), ((key.clone(), known.clone()), 0));
        std::fs::write(&path, "another").unwrap();
        let looked = look(&of, Some(&known), None, false, &go_on);
        assert!(matches!(looked, Looked::Another));
        assert_ne!(found(look(&of, Some(&known), None, true, &go_on)).0, key);
    }

    #[test]
    fn a_vessel_set_is_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let graphs = dir.path().join("graphs");
        std::fs::create_dir(&graphs).unwrap();
        for tree in ["A", "P", "V", "T"] {
            std::fs::write(graphs.join(format!("{tree}.arrow")), tree).unwrap();
        }
        let of = a_scene(dir.path(), Role::Vessels);
        let key = || found(look(&of, None, None, true, &|| true)).0;
        let first = key();
        std::fs::write(graphs.join("notes.txt"), "no part of it").unwrap();
        assert_eq!(key(), first);
        std::fs::write(graphs.join("B.arrow"), "B").unwrap();
        assert_ne!(key(), first);
        std::fs::remove_file(graphs.join("T.arrow")).unwrap();
        let Looked::Not(why) = look(&of, None, None, true, &|| true) else {
            panic!("there is no T");
        };
        assert!(why.ends_with("T.arrow: there is no such file."), "{why}");
    }
}

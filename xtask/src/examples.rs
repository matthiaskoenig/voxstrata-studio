//! `cargo xtask examples [<site>]`: the example stores of Studio's site, put beside the built web
//! app as `<site>/examples/<name>/result.zarr` (a geometry store: `geometry.zarr`; `<site>`: `web`
//! in the target directory), so that `?store=examples/<name>/result.zarr` opens one from the
//! page's own host.
//!
//! The stores are release assets of voxstrata, pinned in `xtask/examples.lock.json`: each by the
//! address of its tar, the tar's sha256, the format the store must have, and `member` where the
//! tar is an archive of stores (the showcase archive of a release, which holds each store as
//! `<name>.result.zarr.tar`) and not the store's own tar (which holds `result.zarr` or
//! `geometry.zarr`). Each address
//! is downloaded once into a cache (`VOXSTRATA_EXAMPLES_CACHE`, else `<target>/voxstrata-examples`,
//! never the repository) and a download whose sha256 is not the pinned one is refused. A tar is
//! unpacked by its members: regular files and directories of the store only, a link or a
//! path which leaves the store is refused, and the owners and modes it names are not taken over.
//! The site with its stores must fit GitHub Pages, which publishes at most 1 GB.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use sha2::Digest;

/// What `cargo xtask examples` takes.
pub(crate) const USAGE: &str = "examples [<site>]";

/// The file of the pins.
const LOCK: &str = "examples.lock.json";

/// The largest site GitHub Pages publishes, in bytes.
const SITE_LIMIT: u64 = 1_000_000_000;

/// The largest tar downloaded, in bytes.
const DOWNLOAD_LIMIT: u64 = 1 << 30;

/// How often a download is tried.
const ATTEMPTS: u32 = 3;

/// The folder of a store in its tar and on the site: a result's, a geometry's.
const STORES: [&str; 2] = ["result.zarr", "geometry.zarr"];

/// A store as the lock pins it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pin {
    /// Its name: the folder of the site it is served in.
    name: String,
    /// The address of its tar.
    url: String,
    /// The sha256 of that tar, in hex.
    sha256: String,
    /// The tar of the store inside an archive of stores; none: the tar is the store's own.
    member: Option<String>,
    /// The format of the store (`result/4`).
    format: String,
}

/// The pins of the lock `text`. A name is one folder of the site, a sha256 is 64 hex digits, an
/// address is https, and no name stands twice.
pub(crate) fn pins(text: &str) -> Result<Vec<Pin>, String> {
    let json: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let stores = json["stores"].as_array().ok_or("no stores")?;
    let mut pins: Vec<Pin> = Vec::new();
    for store in stores {
        let field = |key: &str| {
            store[key]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("a store without {key}: {store}"))
        };
        let pin = Pin {
            name: field("name")?,
            url: field("url")?,
            sha256: field("sha256")?,
            member: store["member"].as_str().map(str::to_owned),
            format: field("format")?,
        };
        let named = !pin.name.is_empty()
            && pin
                .name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !named {
            return Err(format!(
                "{}: a name is of lower case letters, digits and -",
                pin.name
            ));
        }
        if pin.sha256.len() != 64 || !pin.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("{}: its sha256 is not 64 hex digits", pin.name));
        }
        if !pin.url.starts_with("https://") {
            return Err(format!("{}: its address is not https", pin.name));
        }
        if pins.iter().any(|p| p.name == pin.name) {
            return Err(format!("{}: pinned twice", pin.name));
        }
        pins.push(pin);
    }
    Ok(pins)
}

/// The hex sha256 of all that `from` holds.
fn sum(mut from: impl Read) -> std::io::Result<String> {
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = from.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The hex sha256 of the file `path`; none where it cannot be read.
fn sum_of(path: &Path) -> Option<String> {
    std::fs::File::open(path).ok().and_then(|f| sum(f).ok())
}

/// The body of `url`, written to the file `to`.
fn download(url: &str, to: &Path) -> Result<(), String> {
    let mut response = ureq::get(url).call().map_err(|e| e.to_string())?;
    let mut body = response
        .body_mut()
        .with_config()
        .limit(DOWNLOAD_LIMIT)
        .reader();
    let mut file = std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    std::io::copy(&mut body, &mut file).map_err(|e| e.to_string())?;
    file.flush().map_err(|e| e.to_string())
}

/// The tar of `url` whose sha256 is `sha256`, in the cache `dir`: the one kept there, else
/// fetched by `fetch` (into a file beside it) and kept where its sha256 is the pinned one. A
/// download of another sha256 is refused and not kept.
fn pinned(
    dir: &Path,
    url: &str,
    sha256: &str,
    fetch: impl Fn(&str, &Path) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let path = dir.join(format!("{sha256}.tar"));
    if sum_of(&path).as_deref() == Some(sha256) {
        println!("{url}: as cached");
        return Ok(path);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let part = dir.join(format!("{sha256}.tar.part"));
    println!("fetching {url}");
    fetch(url, &part).map_err(|e| format!("{url}: {e}"))?;
    let got = sum_of(&part).ok_or_else(|| format!("{}: not written", part.display()))?;
    if got != sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "{url}: its sha256 is {got}, not the {sha256} of xtask/{LOCK}"
        ));
    }
    std::fs::rename(&part, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// `fetch`, tried [`ATTEMPTS`] times with a longer wait before each next.
fn patient(fetch: impl Fn() -> Result<(), String>) -> Result<(), String> {
    let mut attempt = 1;
    loop {
        match fetch() {
            Ok(()) => return Ok(()),
            Err(why) if attempt < ATTEMPTS => {
                let wait = std::time::Duration::from_secs(5 * u64::from(attempt));
                eprintln!("{why}; again in {} s", wait.as_secs());
                std::thread::sleep(wait);
                attempt += 1;
            }
            Err(why) => return Err(why),
        }
    }
}

/// The path of a tar's member below the folder it unpacks in: `path` without its leading `./`.
/// A path which leaves the folder (absolute, or with `..`) is refused.
fn inside(path: &Path) -> Result<PathBuf, String> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => out.push(name),
            _ => {
                return Err(format!(
                    "the tar holds {}, a path outside the folder it unpacks in",
                    path.display()
                ));
            }
        }
    }
    Ok(out)
}

/// Unpack the store of the tar `from` (its `result.zarr`, or its `geometry.zarr`) into `into`,
/// as the folder it is in the tar: that folder. Members outside the store are passed by. A
/// member of it which is no regular file or directory (a link, a device) is refused, and so is
/// one whose path leaves the folder, and a tar of two stores. Files are written anew: the
/// owners, modes and times of the tar are not taken over.
fn unpack_store(from: impl Read, into: &Path) -> Result<&'static str, String> {
    let mut archive = tar::Archive::new(from);
    let mut store: Option<&'static str> = None;
    let mut files = 0;
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let listed = entry.path().map_err(|e| e.to_string())?.into_owned();
        let path = inside(&listed)?;
        let Some(folder) = STORES.into_iter().find(|folder| path.starts_with(folder)) else {
            continue;
        };
        if *store.get_or_insert(folder) != folder {
            return Err(format!("the tar holds two stores, {} too", path.display()));
        }
        let kind = entry.header().entry_type();
        let to = into.join(&path);
        if kind.is_dir() {
            std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        } else if kind.is_file() {
            if let Some(parent) = to.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            let mut file =
                std::fs::File::create(&to).map_err(|e| format!("{}: {e}", to.display()))?;
            std::io::copy(&mut entry, &mut file).map_err(|e| format!("{}: {e}", to.display()))?;
            files += 1;
        } else {
            return Err(format!(
                "the tar holds {}, which is no regular file or directory",
                listed.display()
            ));
        }
    }
    match store {
        Some(store) if files > 0 => Ok(store),
        _ => Err(format!("the tar holds no {}", STORES.join(" or "))),
    }
}

/// Unpack the stores of the tar `from` into `into`: each of `wanted` (the store's name by the
/// tar's member which holds its own tar) as `into/<name>/result.zarr` (a geometry:
/// `geometry.zarr`). Without a member, the tar
/// is the store's own. A member the tar does not hold is said.
fn unpack(from: impl Read, wanted: &[(Option<&str>, &str)], into: &Path) -> Result<(), String> {
    if let [(None, name)] = wanted {
        return unpack_store(from, &into.join(name)).map(|_| ());
    }
    let mut members: BTreeMap<&str, &str> = BTreeMap::new();
    for (member, name) in wanted {
        let member = member.ok_or_else(|| format!("{name}: one tar, a store and an archive"))?;
        members.insert(member, name);
    }
    let mut archive = tar::Archive::new(from);
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = inside(&entry.path().map_err(|e| e.to_string())?)?;
        let found = path.to_str().and_then(|p| members.remove_entry(p));
        if let Some((member, name)) = found {
            if !entry.header().entry_type().is_file() {
                return Err(format!("{member}: no regular file"));
            }
            unpack_store(entry, &into.join(name)).map_err(|e| format!("{member}: {e}"))?;
        }
    }
    match members.keys().next() {
        None => Ok(()),
        Some(member) => Err(format!("the tar holds no {member}")),
    }
}

/// The store unpacked in `dir`: its `result.zarr` or `geometry.zarr`.
fn store_in(dir: &Path) -> Result<PathBuf, String> {
    STORES
        .into_iter()
        .map(|folder| dir.join(folder))
        .find(|store| store.is_dir())
        .ok_or_else(|| format!("{}: no store", dir.display()))
}

/// The format of the store `store`, as its root's attributes name it: `voxstrata.contract` of
/// result/5, `voxstrata.format` of geometry/1, `version` of result/4.
fn format_of(store: &Path) -> Result<String, String> {
    let path = store.join("zarr.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let root: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let attributes = &root["attributes"];
    attributes["voxstrata"]["contract"]
        .as_str()
        .or_else(|| attributes["voxstrata"]["format"].as_str())
        .or_else(|| attributes["version"].as_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("{}: names no format", path.display()))
}

/// The files below `dir`: their bytes together, and those a site of GitHub Pages leaves out
/// (a name which starts with a dot, in a folder or of a file).
fn measure(dir: &Path) -> Result<(u64, Vec<PathBuf>), String> {
    let mut bytes = 0;
    let mut hidden = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            hidden.push(path.clone());
        }
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            let (below, more) = measure(&path)?;
            bytes += below;
            hidden.extend(more);
        } else {
            bytes += entry.metadata().map_err(|e| e.to_string())?.len();
        }
    }
    Ok((bytes, hidden))
}

/// Put the stores `pins` into `site/examples`, their tars from the cache `cache` or fetched by
/// `fetch`: each tar once, each store checked for its format, and a store there before replaced.
fn put(
    pins: &[Pin],
    site: &Path,
    cache: &Path,
    fetch: impl Fn(&str, &Path) -> Result<(), String>,
) -> Result<(), String> {
    let examples = site.join("examples");
    // the stores are unpacked beside their place and moved there whole
    let staged = site.join("examples.part");
    if staged.exists() {
        std::fs::remove_dir_all(&staged).map_err(|e| format!("{}: {e}", staged.display()))?;
    }
    let mut tars: Vec<(&str, &str)> = Vec::new();
    for pin in pins {
        match tars.iter().find(|(url, _)| *url == pin.url) {
            Some((_, sha256)) if *sha256 != pin.sha256 => {
                return Err(format!("{}: one address, two sha256", pin.url));
            }
            Some(_) => {}
            None => tars.push((&pin.url, &pin.sha256)),
        }
    }
    for (url, sha256) in tars {
        let tar = pinned(cache, url, sha256, &fetch)?;
        let wanted: Vec<(Option<&str>, &str)> = pins
            .iter()
            .filter(|p| p.url == url)
            .map(|p| (p.member.as_deref(), p.name.as_str()))
            .collect();
        let file = std::fs::File::open(&tar).map_err(|e| format!("{}: {e}", tar.display()))?;
        unpack(std::io::BufReader::new(file), &wanted, &staged)
            .map_err(|e| format!("{url}: {e}"))?;
    }
    for pin in pins {
        let format = format_of(&store_in(&staged.join(&pin.name))?)?;
        if format != pin.format {
            return Err(format!(
                "{}: its format is {format}, not the {} of xtask/{LOCK}",
                pin.name, pin.format
            ));
        }
    }
    if examples.exists() {
        std::fs::remove_dir_all(&examples).map_err(|e| format!("{}: {e}", examples.display()))?;
    }
    std::fs::rename(&staged, &examples).map_err(|e| format!("{}: {e}", examples.display()))
}

/// Where the tars are cached.
fn cache(target: &Path) -> PathBuf {
    std::env::var_os("VOXSTRATA_EXAMPLES_CACHE")
        .map_or_else(|| target.join("voxstrata-examples"), PathBuf::from)
}

fn examples_into(site: &Path, target: &Path) -> Result<String, String> {
    let lock = Path::new(env!("CARGO_MANIFEST_DIR")).join(LOCK);
    let text = std::fs::read_to_string(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
    let pins = pins(&text).map_err(|e| format!("xtask/{LOCK}: {e}"))?;
    if !site.join("index.html").exists() {
        return Err(format!(
            "{} holds no built web app: cargo xtask web builds it",
            site.display()
        ));
    }
    put(&pins, site, &cache(target), |url, to| {
        patient(|| download(url, to))
    })?;
    // (what else the folder holds is the builder's: only the stores are looked at for names)
    let (_, hidden) = measure(&site.join("examples"))?;
    let (bytes, _) = measure(site)?;
    if let Some(path) = hidden.first() {
        return Err(format!(
            "{}: GitHub Pages publishes no file whose name starts with a dot",
            path.display()
        ));
    }
    let size = format!("{:.1} MB", bytes as f64 / 1e6);
    if bytes > SITE_LIMIT {
        return Err(format!(
            "the site is {size} ({bytes} bytes), over the 1 GB GitHub Pages publishes"
        ));
    }
    Ok(format!(
        "{} stores in {}; the site: {size} (at most 1 GB)",
        pins.len(),
        site.join("examples").display()
    ))
}

pub(crate) fn examples(args: &[String]) -> ExitCode {
    let target = crate::web::target_dir();
    let site = match args {
        [] => target.join("web"),
        [site] => PathBuf::from(site),
        _ => {
            eprintln!("usage: cargo xtask {USAGE}");
            return ExitCode::from(2);
        }
    };
    match examples_into(&site, &target) {
        Ok(done) => {
            println!("{done}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("examples: {why}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for the test `name`, empty.
    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("xtask-examples-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A member of a tar: its path as the tar names it, its kind and its bytes.
    type Member<'a> = (&'a str, tar::EntryType, &'a [u8]);

    /// A tar of `members`, their paths written as they are given (also one that leaves the tar).
    fn tar_of(members: &[Member]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, kind, bytes) in members {
            let mut header = tar::Header::new_gnu();
            header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
            header.set_entry_type(*kind);
            header.set_size(bytes.len() as u64);
            header.set_mode(0o777);
            header.set_cksum();
            builder.append(&header, *bytes).unwrap();
        }
        builder.into_inner().unwrap()
    }

    const FILE: tar::EntryType = tar::EntryType::Regular;
    const DIR: tar::EntryType = tar::EntryType::Directory;

    /// The tar of a store of `format`, with one chunk.
    fn store_tar(format: &str) -> Vec<u8> {
        let root = format!(r#"{{"attributes":{{"version":"{format}"}}}}"#);
        tar_of(&[
            ("result.zarr/", DIR, b""),
            ("result.zarr/zarr.json", FILE, root.as_bytes()),
            ("result.zarr/cells/c/0", FILE, b"chunk"),
        ])
    }

    fn pin(name: &str, url: &str, sha256: &str, member: Option<&str>, format: &str) -> Pin {
        Pin {
            name: name.to_owned(),
            url: url.to_owned(),
            sha256: sha256.to_owned(),
            member: member.map(str::to_owned),
            format: format.to_owned(),
        }
    }

    #[test]
    fn the_lock_pins_the_stores_of_the_site() {
        let text = include_str!("../examples.lock.json");
        let pins = pins(text).unwrap();
        let names: Vec<&str> = pins.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "lobule-2d",
                "lobule-3d",
                "vessels-ged",
                "voxel-bile-1000um",
                "cube-quad-10",
                "cube-quad-100",
                "cube-quad-1000",
                "cube-quad-10000",
                "cube-quad-100000",
            ]
        );
        assert!(pins[4..].iter().all(|p| p.format == "geometry/1"));
        // the store's own tar has no member; the stores of an archive name theirs
        assert_eq!(pins[2].member, None);
        assert_eq!(pins[0].member.as_deref(), Some("lobule-2d.result.zarr.tar"));
        assert_eq!(pins[3].format, "result/5");
    }

    #[test]
    fn a_lock_is_refused_for_a_name_that_is_a_path_a_short_sum_and_a_name_twice() {
        let lock = |name: &str, sha256: &str, url: &str| {
            format!(
                r#"{{"stores":[{{"name":"{name}","url":"{url}","sha256":"{sha256}","format":"result/4"}},
                {{"name":"a","url":"https://h/a.tar","sha256":"{}","format":"result/4"}}]}}"#,
                "0".repeat(64)
            )
        };
        let full = "f".repeat(64);
        assert_eq!(pins(&lock("b", &full, "https://h/b.tar")).unwrap().len(), 2);
        let refused = |text: String| pins(&text).unwrap_err();
        assert!(refused(lock("../b", &full, "https://h/b.tar")).contains("a name is of"));
        assert!(refused(lock("b", "abc", "https://h/b.tar")).contains("64 hex digits"));
        assert!(refused(lock("b", &full, "http://h/b.tar")).contains("not https"));
        assert!(refused(lock("a", &full, "https://h/b.tar")).contains("pinned twice"));
    }

    #[test]
    fn a_download_is_kept_by_its_sha256_and_fetched_once() {
        let dir = scratch("kept");
        let sha256 = sum(&b"abc"[..]).unwrap();
        assert_eq!(
            sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let fetched = std::cell::Cell::new(0);
        let fetch = |_: &str, to: &Path| {
            fetched.set(fetched.get() + 1);
            std::fs::write(to, b"abc").map_err(|e| e.to_string())
        };
        let path = pinned(&dir, "https://h/a.tar", &sha256, fetch).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        // the cache holds it now: nothing is fetched
        let again = pinned(&dir, "https://h/a.tar", &sha256, fetch).unwrap();
        assert_eq!((again, fetched.get()), (path.clone(), 1));
        // a cached file that is not the pinned one is fetched anew
        std::fs::write(&path, b"other").unwrap();
        pinned(&dir, "https://h/a.tar", &sha256, fetch).unwrap();
        assert_eq!(
            (std::fs::read(&path).unwrap(), fetched.get()),
            (b"abc".to_vec(), 2)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_download_of_another_sha256_is_refused_and_not_kept() {
        let dir = scratch("refused");
        let sha256 = "0".repeat(64);
        let fetch = |_: &str, to: &Path| std::fs::write(to, b"abc").map_err(|e| e.to_string());
        let why = pinned(&dir, "https://h/a.tar", &sha256, fetch).unwrap_err();
        assert!(why.contains("its sha256 is ba7816bf"), "{why}");
        assert!(why.contains(&sha256), "{why}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing kept");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_store_is_unpacked_from_its_own_tar_and_from_an_archive_of_stores() {
        let dir = scratch("unpacked");
        // its own tar, its paths with a leading ./ as some tars write them
        let own = tar_of(&[
            ("./result.zarr/zarr.json", FILE, b"{}"),
            ("./result.zarr/cells/c/0", FILE, b"chunk"),
            ("./LICENSE", FILE, b"beside the store"),
        ]);
        unpack(&own[..], &[(None, "own")], &dir).unwrap();
        let chunk = dir.join("own/result.zarr/cells/c/0");
        assert_eq!(std::fs::read(chunk).unwrap(), b"chunk");
        assert!(!dir.join("own/LICENSE").exists(), "only the store");
        // an archive of stores: each from its member
        let (a, b) = (store_tar("result/4"), store_tar("result/5"));
        let archive = tar_of(&[
            ("manifest.json", FILE, b"{}"),
            ("a.result.zarr.tar", FILE, &a),
            ("b.result.zarr.tar", FILE, &b),
            ("c.result.zarr.tar", FILE, &a),
        ]);
        let wanted = [
            (Some("b.result.zarr.tar"), "second"),
            (Some("a.result.zarr.tar"), "first"),
        ];
        unpack(&archive[..], &wanted, &dir).unwrap();
        assert_eq!(
            format_of(&dir.join("first/result.zarr")).unwrap(),
            "result/4"
        );
        assert_eq!(
            format_of(&dir.join("second/result.zarr")).unwrap(),
            "result/5"
        );
        assert!(
            !dir.join("c").exists(),
            "a store nobody pinned is not unpacked"
        );
        // a member the archive does not hold is said
        let why = unpack(&archive[..], &[(Some("d.result.zarr.tar"), "d")], &dir).unwrap_err();
        assert_eq!(why, "the tar holds no d.result.zarr.tar");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_geometry_is_unpacked_as_geometry_zarr_and_names_its_format() {
        let dir = scratch("geometry");
        let root = br#"{"attributes":{"voxstrata":{"format":"geometry/1"}}}"#;
        let tar = tar_of(&[
            ("geometry.zarr/", DIR, b""),
            ("geometry.zarr/zarr.json", FILE, root),
        ]);
        assert_eq!(unpack_store(&tar[..], &dir).unwrap(), "geometry.zarr");
        let store = store_in(&dir).unwrap();
        assert_eq!(store, dir.join("geometry.zarr"));
        assert_eq!(format_of(&store).unwrap(), "geometry/1");
        // a result/5 names its contract
        let five = dir.join("five");
        std::fs::create_dir_all(&five).unwrap();
        let root = br#"{"attributes":{"voxstrata":{"contract":"result/5"}}}"#;
        std::fs::write(five.join("zarr.json"), root).unwrap();
        assert_eq!(format_of(&five).unwrap(), "result/5");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tar_whose_member_leaves_the_store_is_refused() {
        let dir = scratch("leaves");
        let into = dir.join("site");
        for path in [
            "result.zarr/../../out",
            "/result.zarr/out",
            "../result.zarr/out",
        ] {
            let tar = tar_of(&[("result.zarr/zarr.json", FILE, b"{}"), (path, FILE, b"x")]);
            let why = unpack_store(&tar[..], &into).unwrap_err();
            assert!(why.contains("a path outside the folder"), "{path}: {why}");
        }
        // a link, also one that stays inside
        for kind in [tar::EntryType::Symlink, tar::EntryType::Link] {
            let tar = tar_of(&[("result.zarr/link", kind, b"")]);
            let why = unpack_store(&tar[..], &into).unwrap_err();
            assert!(why.contains("no regular file or directory"), "{why}");
        }
        assert!(!dir.join("out").exists(), "nothing was written outside");
        // a tar without a store
        let none = tar_of(&[("other/zarr.json", FILE, b"{}")]);
        assert_eq!(
            unpack_store(&none[..], &into).unwrap_err(),
            "the tar holds no result.zarr or geometry.zarr"
        );
        // a tar of two stores
        let two = tar_of(&[
            ("result.zarr/zarr.json", FILE, b"{}"),
            ("geometry.zarr/zarr.json", FILE, b"{}"),
        ]);
        let why = unpack_store(&two[..], &into).unwrap_err();
        assert!(why.contains("two stores"), "{why}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_file_takes_no_mode_of_its_tar() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("modes");
        unpack_store(&store_tar("result/4")[..], &dir).unwrap();
        let mode = std::fs::metadata(dir.join("result.zarr/zarr.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0, "the tar's 777 is not taken over: {mode:o}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_stores_are_put_beside_the_page_each_tar_fetched_once() {
        let dir = scratch("put");
        let (site, cache) = (dir.join("site"), dir.join("cache"));
        std::fs::create_dir_all(site.join("examples/old")).unwrap();
        let own = store_tar("result/4");
        let inner = store_tar("result/5");
        let archive = tar_of(&[
            ("a.result.zarr.tar", FILE, &inner),
            ("b.result.zarr.tar", FILE, &inner),
        ]);
        let (own_sum, archive_sum) = (sum(&own[..]).unwrap(), sum(&archive[..]).unwrap());
        let pins = [
            pin(
                "a",
                "https://h/archive.tar",
                &archive_sum,
                Some("a.result.zarr.tar"),
                "result/5",
            ),
            pin("own", "https://h/own.tar", &own_sum, None, "result/4"),
            pin(
                "b",
                "https://h/archive.tar",
                &archive_sum,
                Some("b.result.zarr.tar"),
                "result/5",
            ),
        ];
        let fetched = std::cell::RefCell::new(Vec::new());
        let fetch = |url: &str, to: &Path| {
            fetched.borrow_mut().push(url.to_owned());
            let bytes = if url.ends_with("own.tar") {
                &own
            } else {
                &archive
            };
            std::fs::write(to, bytes).map_err(|e| e.to_string())
        };
        put(&pins, &site, &cache, fetch).unwrap();
        assert_eq!(
            *fetched.borrow(),
            ["https://h/archive.tar", "https://h/own.tar"]
        );
        for name in ["a", "b", "own"] {
            let chunk = site
                .join("examples")
                .join(name)
                .join("result.zarr/cells/c/0");
            assert_eq!(std::fs::read(chunk).unwrap(), b"chunk", "{name}");
        }
        assert!(
            !site.join("examples/old").exists(),
            "the stores of before are replaced"
        );
        assert!(!site.join("examples.part").exists());
        let (bytes, hidden) = measure(&site).unwrap();
        assert_eq!((bytes, hidden), (3 * (5 + 37), vec![]));
        // a store of another format than pinned is refused, and the site left as it was
        let wrong = [pin("own", "https://h/own.tar", &own_sum, None, "result/5")];
        let why = put(&wrong, &site, &cache, fetch).unwrap_err();
        assert_eq!(
            why,
            "own: its format is result/4, not the result/5 of xtask/examples.lock.json"
        );
        assert!(site.join("examples/a").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_name_with_a_dot_first_is_found_for_pages_leaves_it_out() {
        let dir = scratch("hidden");
        std::fs::create_dir_all(dir.join("examples/.zattrs")).unwrap();
        std::fs::write(dir.join("examples/zarr.json"), b"{}").unwrap();
        let (bytes, hidden) = measure(&dir).unwrap();
        assert_eq!((bytes, hidden), (2, vec![dir.join("examples/.zattrs")]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

//! voxstrata's live API for the web build: the `@voxstrata/wasm` bundle of the voxstrata tag the
//! workspace's `contracts` is pinned to (its one pin, in the workspace's `Cargo.toml`), which the
//! page's run worker loads from `voxstrata/` beside the page.
//!
//! The bundle is the release's (the npm package every voxstrata release publishes), fetched once
//! into a cache (`VOXSTRATA_WASM_CACHE`, else `<target>/voxstrata-wasm`) and checked against its
//! sha256 in `xtask/wasm-bundle.sha256`. Where the tag has no release (npm has no package of its
//! version), the bundle is built from the tag as voxstrata's CI builds it: the tag checked out
//! into the cache (`src/voxstrata-<tag>`, never a checkout of the reader's), its dependencies,
//! the release voxstrata, the browser build (`scripts/wasm/build.sh`) and the packages
//! (`scripts/contract/build.sh`), whose `voxstrata-wasm-<version>.tgz` is checked against the
//! same sha256 and cached as the release's would be. `VOXSTRATA_WASM_DIR`, the directory of a
//! package built by hand, overrides both; its version must be the tag's.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::Digest;

/// The file of the bundles' sha256 sums (`<sha256>  wasm-<version>.tgz` a line).
const SUMS: &str = "wasm-bundle.sha256";

/// The workspace's line of its `contracts` dependency (voxstrata's).
fn contracts_line() -> Result<String, String> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml");
    let text =
        std::fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    text.lines()
        .find(|l| l.trim_start().starts_with("contracts =") && l.contains("voxstrata"))
        .map(str::to_owned)
        .ok_or_else(|| "the workspace's Cargo.toml has no contracts of voxstrata".to_owned())
}

/// The value of `key = "..."` in the dependency line `line`.
fn value_of(line: &str, key: &str) -> Option<String> {
    line.split(&format!("{key} = \""))
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .map(str::to_owned)
}

/// The voxstrata tag of the workspace: that of its `contracts` dependency.
pub fn tag() -> Result<String, String> {
    value_of(&contracts_line()?, "tag")
        .ok_or_else(|| "the contracts of the workspace's Cargo.toml name no tag".to_owned())
}

/// voxstrata's repository: that of the workspace's `contracts` dependency.
fn repository() -> Result<String, String> {
    value_of(&contracts_line()?, "git")
        .ok_or_else(|| "the contracts of the workspace's Cargo.toml name no git".to_owned())
}

/// The version of the npm package of `tag` (`v0.3.0-rc.1`: `0.3.0-rc.1`).
fn version(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// The sha256 of the release's bundle of `version`, as `xtask/wasm-bundle.sha256` holds it.
fn expected_sum(version: &str) -> Result<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(SUMS);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = format!("wasm-{version}.tgz");
    text.lines()
        .filter_map(|l| l.split_once("  "))
        .find(|(_, file)| file.trim() == name)
        .map(|(sum, _)| sum.trim().to_owned())
        .ok_or_else(|| {
            format!(
                "xtask/{SUMS} has no sha256 of {name}: add the line `<sha256>  {name}` of the \
                 release's tarball"
            )
        })
}

/// The hex sha256 of `bytes`.
fn sum(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Where the bundles are cached.
fn cache(target: &Path) -> PathBuf {
    std::env::var_os("VOXSTRATA_WASM_CACHE")
        .map_or_else(|| target.join("voxstrata-wasm"), PathBuf::from)
}

/// What npm answered for the release's tarball of a version.
#[derive(Debug)]
enum Release {
    /// Its bytes.
    Found(Vec<u8>),
    /// npm has no package of the version: the tag has no release.
    Missing,
}

/// Where the bundle of the tag comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// The cache's tarball (the release's, or one built before), its sha256 the one pinned.
    Cached,
    /// The release's, fetched.
    Release,
    /// Built from the tag.
    Built,
}

/// Where the bundle comes from: the cache where it holds the tarball pinned, else the release
/// where npm has it, else a build from the tag.
fn choose(
    cached: bool,
    release: impl FnOnce() -> Result<Release, String>,
) -> Result<(Source, Option<Vec<u8>>), String> {
    if cached {
        return Ok((Source::Cached, None));
    }
    Ok(match release()? {
        Release::Found(bytes) => (Source::Release, Some(bytes)),
        Release::Missing => (Source::Built, None),
    })
}

/// The release's tarball of `version` from npm, or that npm has none.
fn fetch_release(version: &str) -> Result<Release, String> {
    let url = format!("https://registry.npmjs.org/@voxstrata/wasm/-/wasm-{version}.tgz");
    println!("fetching {url}");
    let mut response = match ureq::get(&url).call() {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(404)) => return Ok(Release::Missing),
        Err(e) => return Err(format!("{url}: {e}")),
    };
    let mut bytes = Vec::new();
    response
        .body_mut()
        .with_config()
        .limit(256 << 20)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{url}: {e}"))?;
    Ok(Release::Found(bytes))
}

/// Run `program` with `args` in `dir`, its environment voxstrata's own (none of this
/// workspace's Cargo target), temporary files in `tmp`. A program with a directory is named by
/// its absolute path (the meaning of a relative one beside `current_dir` is the platform's).
fn step(dir: &Path, tmp: &Path, program: &OsStr, args: &[String]) -> Result<(), String> {
    let shown = Path::new(program).display();
    println!("{}: {shown} {}", dir.display(), args.join(" "));
    let status = std::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .env("TMPDIR", tmp)
        .status()
        .map_err(|e| format!("{shown}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "{shown} {} in {}: {status}",
            args.join(" "),
            dir.display()
        ))
    }
}

/// The steps which build the packages in voxstrata's checkout `src`, as its CI does: each a
/// program and its arguments, the checkout's scripts named by their absolute paths.
fn steps(src: &Path) -> Vec<(OsString, Vec<String>)> {
    let env = ". deps/install/native-check/env.sh";
    let script = |path: &str| src.join(path).into_os_string();
    let shell = |line: String| (OsString::from("bash"), vec!["-c".to_owned(), line]);
    vec![
        (
            script("scripts/deps/build-native.sh"),
            vec!["check".to_owned()],
        ),
        (script("scripts/deps/build-wasi.sh"), vec![]),
        shell(format!(
            "{env} && cargo build --release --locked -p voxstrata"
        )),
        (script("scripts/wasm/build.sh"), vec![]),
        shell(format!(
            "{env} && scripts/contract/build.sh target/release/voxstrata target/contract"
        )),
    ]
}

/// The tarball of `version` built from voxstrata's `tag` of `repository`, checked out into
/// `dir/src` (a checkout of its own), as voxstrata's CI builds its packages.
fn build(dir: &Path, repository: &str, tag: &str, version: &str) -> Result<Vec<u8>, String> {
    let dir = std::path::absolute(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let src = dir.join("src").join(format!("voxstrata-{tag}"));
    let tmp = dir.join("tmp");
    std::fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    if !src.join(".git").exists() {
        let parent = src.parent().unwrap_or(&dir);
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        let args = ["clone", "--depth", "1", "--branch", tag, repository]
            .map(str::to_owned)
            .into_iter()
            .chain([src.to_string_lossy().into_owned()])
            .collect::<Vec<_>>();
        step(parent, &tmp, OsStr::new("git"), &args)?;
    }
    for (program, args) in steps(&src) {
        step(&src, &tmp, &program, &args)?;
    }
    let built = src
        .join("target/contract/packages")
        .join(format!("voxstrata-wasm-{version}.tgz"));
    std::fs::read(&built).map_err(|e| format!("{}: {e}", built.display()))
}

/// The tarball of the tag's `version`: from the cache, else the release's, else built from the
/// tag; checked against its sha256 and cached. How it came.
fn tarball(target: &Path, tag: &str, version: &str) -> Result<(Vec<u8>, Source), String> {
    let expected = expected_sum(version)?;
    let dir = cache(target);
    let path = dir.join(format!("wasm-{version}.tgz"));
    let kept = std::fs::read(&path).ok().filter(|b| sum(b) == expected);
    let (source, fetched) = choose(kept.is_some(), || fetch_release(version))?;
    let bytes = match (source, fetched, kept) {
        (Source::Cached, _, Some(bytes)) => return Ok((bytes, Source::Cached)),
        (Source::Release, Some(bytes), _) => bytes,
        _ => {
            println!("@voxstrata/wasm {version} has no release: building it from {tag}");
            build(&dir, &repository()?, tag, version)?
        }
    };
    let got = sum(&bytes);
    if got != expected {
        return Err(format!(
            "@voxstrata/wasm {version} ({source:?}): its sha256 is {got}, not the {expected} of \
             xtask/{SUMS}"
        ));
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((bytes, source))
}

/// Unpack the npm tarball `bytes` (its files under `package/`) into `into`.
fn unpack(bytes: &[u8], into: &Path) -> Result<(), String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let Ok(inner) = path.strip_prefix("package") else {
            continue;
        };
        // none of the package's files leaves it
        if inner
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(format!("the bundle holds the path {}", path.display()));
        }
        let to = into.join(inner);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        entry
            .unpack(&to)
            .map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(())
}

/// Copy the directory `from` into `to`, whole.
fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let dest = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &dest)?;
        } else {
            std::fs::copy(&path, &dest).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// The version of the package in `dir` (its `package.json`).
fn package_version(dir: &Path) -> Result<String, String> {
    let path = dir.join("package.json");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let json: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    json["version"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{}: no version", path.display()))
}

/// Put the bundle of the workspace's voxstrata tag into `out/voxstrata`: how it came (the
/// release's, or the one built and given).
pub fn put(target: &Path, out: &Path) -> Result<String, String> {
    let tag = tag()?;
    let version = version(&tag);
    let to = out.join("voxstrata");
    if to.exists() {
        std::fs::remove_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    if let Some(dir) = std::env::var_os("VOXSTRATA_WASM_DIR").map(PathBuf::from) {
        let built = package_version(&dir)?;
        if built != version {
            return Err(format!(
                "VOXSTRATA_WASM_DIR={} holds @voxstrata/wasm {built}, not the {version} of {tag}",
                dir.display()
            ));
        }
        copy_dir(&dir, &to)?;
        return Ok(format!(
            "@voxstrata/wasm {version} built from {tag} ({})",
            dir.display()
        ));
    }
    let (bytes, source) = tarball(target, &tag, version)?;
    unpack(&bytes, &to)?;
    Ok(match source {
        Source::Built => format!("@voxstrata/wasm {version}, built from {tag}"),
        Source::Release => format!("@voxstrata/wasm {version}, the release of {tag}"),
        Source::Cached => format!("@voxstrata/wasm {version} of {tag}, as cached"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tag_is_the_one_of_the_contracts() {
        let tag = tag().unwrap();
        assert!(tag.starts_with('v'), "{tag}");
        assert!(expected_sum(version(&tag)).is_ok(), "a sum for {tag}");
    }

    #[test]
    fn the_repository_is_the_one_of_the_contracts() {
        assert_eq!(
            repository().unwrap(),
            "https://github.com/matthiaskoenig/voxstrata"
        );
    }

    #[test]
    fn a_bundle_comes_from_the_cache_else_the_release_else_a_build_of_the_tag() {
        let asked = std::cell::Cell::new(0);
        let ask = |answer: Release| {
            let asked = &asked;
            move || {
                asked.set(asked.get() + 1);
                Ok(answer)
            }
        };
        // the cache holds the tarball pinned: npm is not asked
        let (source, _) = choose(true, ask(Release::Missing)).unwrap();
        assert_eq!((source, asked.get()), (Source::Cached, 0));
        // the release found: its bytes
        let (source, bytes) = choose(false, ask(Release::Found(vec![1, 2]))).unwrap();
        assert_eq!((source, bytes), (Source::Release, Some(vec![1, 2])));
        // no release of the version: built from the tag
        let (source, bytes) = choose(false, ask(Release::Missing)).unwrap();
        assert_eq!((source, bytes), (Source::Built, None));
        // npm out of reach: said, nothing built
        let failed = choose(false, || Err("registry.npmjs.org: no network".to_owned()));
        assert_eq!(failed.unwrap_err(), "registry.npmjs.org: no network");
    }

    #[test]
    fn a_build_runs_the_scripts_of_its_checkout_by_their_absolute_paths() {
        // absolute as `build` makes it: on Windows a path is only with its drive
        let src = &std::path::absolute("/cache/src/voxstrata-v1").unwrap();
        let steps = steps(src);
        let scripts: Vec<&Path> = steps
            .iter()
            .map(|(program, _)| Path::new(program))
            .filter(|p| p.components().count() > 1)
            .collect();
        assert_eq!(
            scripts,
            [
                src.join("scripts/deps/build-native.sh"),
                src.join("scripts/deps/build-wasi.sh"),
                src.join("scripts/wasm/build.sh"),
            ]
        );
        // a program without a directory is looked up on the PATH, as `bash`
        for (program, _) in &steps {
            let p = Path::new(program);
            assert!(p.is_absolute() || p.components().count() == 1, "{p:?}");
        }
    }

    #[test]
    fn a_sum_is_the_sha256_of_the_bytes() {
        assert_eq!(
            sum(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}

//! voxstrata's live API for the web build: the `@voxstrata/wasm` bundle of the voxstrata tag the
//! workspace's `contracts` is pinned to (its one pin, in the workspace's `Cargo.toml`), which the
//! page's run worker loads from `voxstrata/` beside the page.
//!
//! The bundle is the release's (the npm package every voxstrata release publishes), fetched once
//! into a cache (`VOXSTRATA_WASM_CACHE`, else `<target>/voxstrata-wasm`) and checked against its
//! sha256 in `xtask/wasm-bundle.sha256`. Where the tag has no release, the bundle is built from
//! the tag with voxstrata's `scripts/wasm/build.sh` (outside this repository) and given as
//! `VOXSTRATA_WASM_DIR`, the directory of its package, whose version must be the tag's.

use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::Digest;

/// The file of the bundles' sha256 sums (`<sha256>  wasm-<version>.tgz` a line).
const SUMS: &str = "wasm-bundle.sha256";

/// The voxstrata tag of the workspace: that of its `contracts` dependency.
pub fn tag() -> Result<String, String> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml");
    let text =
        std::fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let line = text
        .lines()
        .find(|l| l.trim_start().starts_with("contracts =") && l.contains("voxstrata"))
        .ok_or("the workspace's Cargo.toml has no contracts of voxstrata")?;
    let tag = line
        .split("tag = \"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .ok_or("the contracts of the workspace's Cargo.toml name no tag")?;
    Ok(tag.to_owned())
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

/// The release's tarball of `version`: from the cache, else fetched into it; checked.
fn tarball(target: &Path, version: &str) -> Result<Vec<u8>, String> {
    let expected = expected_sum(version)?;
    let dir = cache(target);
    let path = dir.join(format!("wasm-{version}.tgz"));
    if let Ok(bytes) = std::fs::read(&path)
        && sum(&bytes) == expected
    {
        return Ok(bytes);
    }
    let url = format!("https://registry.npmjs.org/@voxstrata/wasm/-/wasm-{version}.tgz");
    println!("fetching {url}");
    let mut response = ureq::get(&url).call().map_err(|e| {
        format!(
            "{url}: {e}. Where voxstrata has no release of this version, build its bundle from \
             the tag with voxstrata's scripts/wasm/build.sh and give its package directory as \
             VOXSTRATA_WASM_DIR"
        )
    })?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .with_config()
        .limit(256 << 20)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{url}: {e}"))?;
    let got = sum(&bytes);
    if got != expected {
        return Err(format!(
            "{url}: its sha256 is {got}, not the {expected} of xtask/{SUMS}"
        ));
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(bytes)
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
    let bytes = tarball(target, version)?;
    unpack(&bytes, &to)?;
    Ok(format!("@voxstrata/wasm {version}, the release of {tag}"))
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
    fn a_sum_is_the_sha256_of_the_bytes() {
        assert_eq!(
            sum(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}

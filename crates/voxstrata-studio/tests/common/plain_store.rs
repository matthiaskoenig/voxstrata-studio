//! The keys of a store as the run worker of a page sends them: nothing in them is packed.

use std::path::Path;

use serde_json::Value;

/// The keys of the store in the folder `dir` and their bytes, each chunk unpacked. The metadata come
/// first.
pub fn unpacked(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let key = path.strip_prefix(dir).unwrap().to_str().unwrap();
            out.push((key.replace('\\', "/"), std::fs::read(&path).unwrap()));
        }
    }
    for (key, bytes) in &mut out {
        if key.contains("/c/") {
            let mut from = ruzstd::decoding::StreamingDecoder::new(&bytes[..]).unwrap();
            let mut plain = Vec::new();
            std::io::Read::read_to_end(&mut from, &mut plain).unwrap();
            *bytes = plain;
        } else {
            let mut meta: Value = serde_json::from_slice(bytes).unwrap();
            if let Some(codecs) = meta["codecs"].as_array_mut() {
                codecs.truncate(1);
            }
            *bytes = meta.to_string().into_bytes();
        }
    }
    out.sort_by(|(a, _), (b, _)| (a.contains("/c/"), a).cmp(&(b.contains("/c/"), b)));
    out
}

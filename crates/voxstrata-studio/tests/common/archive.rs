//! ZIP archives written for the tests, as Python's `zipfile` writes those of the model editor, and
//! broken where a test asks for it.
#![allow(dead_code, reason = "not every test asks for all of it")]

/// A file of an archive, and what its headers say of it.
#[derive(Clone)]
pub struct Entry {
    pub name: Vec<u8>,
    /// The name in its local header.
    pub local_name: Vec<u8>,
    /// What it holds, as it is packed.
    pub packed: Vec<u8>,
    pub method: u16,
    pub flags: u16,
    /// Its size as the headers say it.
    pub size: u32,
    pub crc: u32,
    /// The rights and the kind of file, as Unix has them.
    pub mode: u32,
    pub extra: Vec<u8>,
}

/// A deflated file.
pub fn entry(name: &str, bytes: &[u8]) -> Entry {
    Entry {
        name: name.into(),
        local_name: name.into(),
        packed: miniz_oxide::deflate::compress_to_vec(bytes, 6),
        method: 8,
        flags: if name.is_ascii() { 0 } else { 1 << 11 },
        size: bytes.len() as u32,
        crc: crc32fast::hash(bytes),
        // (`writestr` gives the rights without the kind)
        mode: 0o600,
        extra: Vec::new(),
    }
}

/// A file kept as it is.
pub fn stored(name: &str, bytes: &[u8]) -> Entry {
    Entry {
        packed: bytes.to_vec(),
        method: 0,
        ..entry(name, bytes)
    }
}

/// The archive of `entries`.
pub fn zip(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let at = out.len() as u32;
        let common = |name: &[u8], extra: &[u8]| {
            let mut head = Vec::new();
            head.extend(20u16.to_le_bytes());
            head.extend(e.flags.to_le_bytes());
            head.extend(e.method.to_le_bytes());
            head.extend([0, 0, 0x21, 0x5b]);
            head.extend(e.crc.to_le_bytes());
            head.extend((e.packed.len() as u32).to_le_bytes());
            head.extend(e.size.to_le_bytes());
            head.extend((name.len() as u16).to_le_bytes());
            head.extend((extra.len() as u16).to_le_bytes());
            head
        };
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend(common(&e.local_name, &[]));
        out.extend(&e.local_name);
        out.extend(&e.packed);
        central.extend(0x0201_4b50u32.to_le_bytes());
        // made on Unix
        central.extend([20, 3]);
        central.extend(common(&e.name, &e.extra));
        // no comment, the first disk, no kind within
        central.extend([0; 6]);
        central.extend((e.mode << 16).to_le_bytes());
        central.extend(at.to_le_bytes());
        central.extend(&e.name);
        central.extend(&e.extra);
    }
    let (at, size) = (out.len() as u32, central.len() as u32);
    out.extend(central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0; 4]);
    let count = (entries.len() as u16).to_le_bytes();
    out.extend(count);
    out.extend(count);
    out.extend(size.to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0; 2]);
    out
}

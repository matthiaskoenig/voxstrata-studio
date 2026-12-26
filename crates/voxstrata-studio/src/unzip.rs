//! ZIP archives read whole, from anywhere: an archive is refused rather than guessed at.
//!
//! What an archive holds is read from its central directory, the list at its end: which files
//! there are, how each is packed, and where its bytes are. The header in front of each file's bytes
//! is only compared with it (its name, its packing), and what the two disagree in is damage. The
//! sizes said there are not relied on: the limit counts the bytes as they inflate, and the
//! size and the checksum are compared afterwards.

use std::collections::HashSet;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZFlush, MZStatus};

use crate::reads::PIECE;

/// How much an archive may hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The most files.
    pub files: usize,
    /// The most bytes of all its files together, as they inflate.
    pub bytes: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            files: 1000,
            bytes: 512 << 20,
        }
    }
}

const LOCAL: &[u8] = b"PK\x03\x04";
const CENTRAL: &[u8] = b"PK\x01\x02";
const END: &[u8] = b"PK\x05\x06";
const END_64: &[u8] = b"PK\x06\x07";

/// The length of the end of an archive without its comment, and the most that comment takes.
const END_LENGTH: usize = 22;
const MAX_COMMENT: usize = 0xffff;

/// The flags of an entry that is encrypted: its bytes, by a strong cipher, its header.
const ENCRYPTED: u16 = 1 | 1 << 6 | 1 << 13;

/// The number of the ZIP64 field among the extra fields of an entry.
const ZIP64_FIELD: u16 = 1;

/// [`unzip_in_pieces`] in one go.
pub fn unzip(bytes: &[u8], limits: Limits) -> Result<Vec<(String, Vec<u8>)>, String> {
    let all = pin!(unzip_in_pieces(bytes, limits, async || {}));
    match all.poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(files) => files,
        // (it waits for nothing but its pauses, which are none)
        Poll::Pending => Err("The archive was not read to its end.".into()),
    }
}

/// The files of the archive `bytes`: each one's path in it, with `/` between its folders, and what
/// it holds; or why it is refused, in a sentence.
///
/// Every name is one that is written inside of a folder, on any system, and none is there twice.
/// Entries that are no regular files (links, folders, devices), encrypted ones and ZIP64 are
/// refused. It waits for `pause` after each [`PIECE`] of what they hold.
pub async fn unzip_in_pieces(
    bytes: &[u8],
    limits: Limits,
    pause: impl AsyncFn(),
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let (entries, directory) = entries(bytes, limits.files)?;
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut packed = Vec::new();
    for entry in &entries {
        let (from, start, end) = place(bytes, directory, entry)
            .ok_or_else(|| format!("{} is damaged in the archive.", entry.name))?;
        taken.push((from, end));
        packed.push(&bytes[start..end]);
    }
    // (files that share their bytes would inflate a small archive over and over)
    taken.sort_unstable();
    if taken.windows(2).any(|two| two[0].1 > two[1].0) {
        return Err("The archive is damaged: two of its files share their bytes.".into());
    }
    let mut left = limits.bytes;
    let mut files = Vec::with_capacity(entries.len());
    for (entry, packed) in entries.into_iter().zip(packed) {
        let holds = unpack(&entry, packed, left, &pause).await;
        let holds = holds.map_err(|refused| match refused {
            Refused::TooMuch => {
                let most = limits.bytes >> 20;
                format!("The archive holds more than {most} MiB, the most Studio takes in.")
            }
            Refused::Damaged => format!("{} is damaged in the archive.", entry.name),
        })?;
        left -= holds.len();
        files.push((entry.name, holds));
    }
    Ok(files)
}

/// A file as the central directory has it.
struct Entry {
    name: String,
    deflated: bool,
    crc: u32,
    packed: usize,
    size: usize,
    /// Where its own header is.
    at: usize,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let two = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(two.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let four = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(four.try_into().ok()?))
}

/// Where the end of the archive begins: what is after it is its comment, to the last byte.
fn end_of(bytes: &[u8]) -> Option<usize> {
    let last = bytes.len().checked_sub(END_LENGTH)?;
    let first = last.saturating_sub(MAX_COMMENT);
    (first..=last).rev().find(|at| {
        bytes[*at..].starts_with(END)
            && u16_at(bytes, at + 20).is_some_and(|n| at + END_LENGTH + n as usize == bytes.len())
    })
}

/// The files the central directory of `bytes` lists, at most `most`, and where it begins.
fn entries(bytes: &[u8], most: usize) -> Result<(Vec<Entry>, usize), String> {
    let end = end_of(bytes).ok_or("This is no ZIP archive, or it is cut short.")?;
    let damaged = || "The archive is damaged: its list of files cannot be read.".to_owned();
    let zip64 = || {
        "The archive is a large one (ZIP64), which Studio does not take in. Pack fewer files."
            .to_owned()
    };
    let short = |at: usize| u16_at(bytes, end + at).ok_or_else(damaged);
    let long = |at: usize| u32_at(bytes, end + at).ok_or_else(damaged);
    let (disk, first_disk, here, count) = (short(4)?, short(6)?, short(8)?, short(10)?);
    let (size, start) = (long(12)?, long(16)?);
    let before = end.checked_sub(20).map(|at| &bytes[at..end]);
    if before.is_some_and(|locator| locator.starts_with(END_64))
        || [disk, first_disk, here, count].contains(&u16::MAX)
        || [size, start].contains(&u32::MAX)
    {
        return Err(zip64());
    }
    if disk != 0 || first_disk != 0 || here != count {
        return Err("The archive is one part of several, which Studio does not take in.".into());
    }
    let (size, start, count) = (size as usize, start as usize, count as usize);
    if count > most {
        return Err(format!(
            "The archive holds {count} files, more than the {most} Studio takes in."
        ));
    }
    if start.checked_add(size) != Some(end) {
        return Err(damaged());
    }
    let list = &bytes[start..end];
    let mut entries = Vec::with_capacity(count);
    let mut at = 0;
    for _ in 0..count {
        let head = list.get(at..).filter(|rest| rest.starts_with(CENTRAL));
        let head = head.ok_or_else(damaged)?;
        let short = |at: usize| u16_at(head, at).ok_or_else(damaged);
        let long = |at: usize| u32_at(head, at).ok_or_else(damaged);
        let name_end = 46 + short(28)? as usize;
        let extra_end = name_end + short(30)? as usize;
        let length = extra_end + short(32)? as usize;
        if head.len() < length {
            return Err(damaged());
        }
        let flags = short(8)?;
        let name = name_of(&head[46..name_end])?;
        if flags & ENCRYPTED != 0 {
            return Err(format!(
                "{name} is encrypted in the archive. Pack the study without a password."
            ));
        }
        let (packed, size, at_local) = (long(20)?, long(24)?, long(42)?);
        if [packed, size, at_local].contains(&u32::MAX)
            || short(34)? == u16::MAX
            || has_field(&head[name_end..extra_end], ZIP64_FIELD)
        {
            return Err(zip64());
        }
        is_file(&name, long(38)?)?;
        let deflated = match short(10)? {
            0 => false,
            8 => true,
            _ => {
                return Err(format!(
                    "{name} is packed in a way that Studio does not read. Pack the study as a \
                     common ZIP archive."
                ));
            }
        };
        entries.push(Entry {
            name,
            deflated,
            crc: long(16)?,
            packed: packed as usize,
            size: size as usize,
            at: at_local as usize,
        });
        at += length;
    }
    if at != list.len() {
        return Err(damaged());
    }
    check_names(&entries)?;
    Ok((entries, start))
}

/// Whether a field of the number `wanted` is among the `extra` fields.
fn has_field(extra: &[u8], wanted: u16) -> bool {
    let mut at = 0;
    while let (Some(field), Some(length)) = (u16_at(extra, at), u16_at(extra, at + 2)) {
        if field == wanted {
            return true;
        }
        at += 4 + length as usize;
    }
    false
}

/// The name of an entry, which stays inside of the folder it is written in on every system.
fn name_of(bytes: &[u8]) -> Result<String, String> {
    // (one that is not said to be UTF-8 is of an old code page, but for those of macOS)
    let name = std::str::from_utf8(bytes).map_err(|_| {
        let name = String::from_utf8_lossy(bytes);
        format!("The name {name:?} in the archive cannot be read: it is not written in UTF-8.")
    })?;
    let drive = |name: &str| {
        let mut chars = name.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.next() == Some(':')
    };
    let parts = || name.split(['/', '\\']);
    if name.starts_with(['/', '\\']) || drive(name) || parts().any(|part| part == "..") {
        return Err(format!(
            "The archive is refused: its file {name:?} leads out of the folder it is taken into."
        ));
    }
    // (a folder ends in a stroke, which is_file refuses)
    let path = name.strip_suffix('/').unwrap_or(name);
    if name.contains('\\') || !path.split('/').all(is_name) {
        return Err(format!(
            "The archive is refused: {name:?} is no name of a file on every computer."
        ));
    }
    Ok(name.to_owned())
}

/// Whether `part` is a name that every system takes for a file or a folder, and as it is written.
pub(crate) fn is_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end();
    // (what Windows takes for a device, with any ending: CON, NUL, COM1 and so on)
    let stem = stem.to_ascii_lowercase();
    let device = match stem.strip_prefix("com").or(stem.strip_prefix("lpt")) {
        Some(number) => matches!(number.as_bytes(), [b'1'..=b'9']),
        None => matches!(&*stem, "con" | "prn" | "aux" | "nul"),
    };
    !part.is_empty()
        && part != "."
        && !part.ends_with(['.', ' '])
        && !part.contains(|c: char| {
            c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        && !device
}

/// That an entry is a regular file, by its name and by what the system that packed it says of it.
fn is_file(name: &str, attributes: u32) -> Result<(), String> {
    /// The bit of a folder in the attributes of DOS.
    const FOLDER: u32 = 0x10;
    // the kind of file as Unix has it; none where only the rights are said, or where it was packed
    // on another system
    let kind = attributes >> 28;
    let what = match kind {
        _ if name.ends_with('/') => "a folder",
        0 if attributes & FOLDER != 0 => "a folder",
        0 | 0o10 => return Ok(()),
        0o4 => "a folder",
        0o12 => "a link",
        _ => "no file",
    };
    Err(format!(
        "The archive is refused: {name:?} is {what}. Pack the files of the study alone."
    ))
}

/// That no name is there twice, and none is a file and a folder of others.
fn check_names(entries: &[Entry]) -> Result<(), String> {
    let mut files = HashSet::new();
    for entry in entries {
        if !files.insert(&*entry.name) {
            return Err(format!("The archive holds {} twice.", entry.name));
        }
    }
    for entry in entries {
        let mut folders = entry
            .name
            .match_indices('/')
            .map(|(at, _)| &entry.name[..at]);
        if let Some(both) = folders.find(|folder| files.contains(folder)) {
            return Err(format!(
                "The archive is damaged: {both} is a file and a folder in it."
            ));
        }
    }
    Ok(())
}

/// Where the header of `entry` begins, and where its bytes begin and end: before the `directory`.
/// None where its header is of another file.
fn place(bytes: &[u8], directory: usize, entry: &Entry) -> Option<(usize, usize, usize)> {
    let head = bytes[..directory].get(entry.at..)?;
    if !head.starts_with(LOCAL) {
        return None;
    }
    let name_end = 30 + u16_at(head, 26)? as usize;
    let method = if entry.deflated { 8 } else { 0 };
    let same = head.get(30..name_end)? == entry.name.as_bytes()
        && u16_at(head, 8)? == method
        && u16_at(head, 6)? & ENCRYPTED == 0;
    let start = entry.at + name_end + u16_at(head, 28)? as usize;
    let end = start.checked_add(entry.packed)?;
    (same && end <= directory).then_some((entry.at, start, end))
}

enum Refused {
    /// It inflates to more than is left.
    TooMuch,
    Damaged,
}

/// The bytes inflated at a time.
const WINDOW: usize = 1 << 16;

/// What the `packed` bytes of `entry` hold, at most `left` bytes.
async fn unpack(
    entry: &Entry,
    mut packed: &[u8],
    left: usize,
    pause: &impl AsyncFn(),
) -> Result<Vec<u8>, Refused> {
    let mut holds = Vec::new();
    let mut crc = crc32fast::Hasher::new();
    let mut since = 0;
    let mut state = InflateState::new_boxed(DataFormat::Raw);
    let mut window = vec![0; WINDOW];
    loop {
        let (more, ended) = if entry.deflated {
            let step = inflate(&mut state, packed, &mut window, MZFlush::None);
            packed = &packed[step.bytes_consumed..];
            let ended = match step.status {
                Ok(MZStatus::StreamEnd) => true,
                // (cut short: it wants more than there is)
                Ok(_) if step.bytes_written > 0 || step.bytes_consumed > 0 => false,
                _ => return Err(Refused::Damaged),
            };
            (&window[..step.bytes_written], ended)
        } else {
            let (more, rest) = packed.split_at(packed.len().min(WINDOW));
            packed = rest;
            (more, rest.is_empty())
        };
        if holds.len() + more.len() > left {
            return Err(Refused::TooMuch);
        }
        crc.update(more);
        holds.extend_from_slice(more);
        since += more.len();
        if ended {
            break;
        }
        if since >= PIECE {
            since = 0;
            pause().await;
        }
    }
    if holds.len() != entry.size || crc.finalize() != entry.crc {
        return Err(Refused::Damaged);
    }
    Ok(holds)
}

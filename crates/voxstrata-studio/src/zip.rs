//! ZIP archives of files held in memory (a run's store, to download): each file stored as it
//! is (no compression: the page builds the archive on its own thread, at the speed of a copy),
//! its CRC-32 and sizes in its local header, then the central directory. The archive is a
//! list of parts, the files' bytes shared, not copied: the page joins them in a `Blob`.

use std::sync::Arc;

use crate::reads::{PIECE, pause};

/// A part of an archive: a header, or a file's bytes.
pub type Part = Arc<[u8]>;

/// The most files of an archive without ZIP64.
const MAX_FILES: usize = 0xFFFF;

/// The DOS date and time of `seconds` since the Unix epoch (UTC), as a ZIP's header holds
/// them: (time, date).
fn dos_time(seconds: f64) -> (u16, u16) {
    let s = seconds.max(0.0) as u64;
    let (days, rest) = (s / 86_400, s % 86_400);
    // Howard Hinnant's civil_from_days
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u16;
    let year = (yoe + era * 400 + i64::from(month <= 2)).clamp(1980, 2107) as u16;
    let time = ((rest / 3600) as u16) << 11
        | (((rest % 3600) / 60) as u16) << 5
        | ((rest % 60) / 2) as u16;
    let date = (year - 1980) << 9 | month << 5 | day;
    (time, date)
}

/// The archive of `files` (each its path in the archive and its bytes), dated `seconds` since
/// the Unix epoch: its parts, in order. Fails where it would need ZIP64 (more than 65,535
/// files, or 4 GiB).
pub fn archive(files: &[(String, Part)], seconds: f64) -> Result<Vec<Part>, String> {
    let checksums = files.iter().map(|(_, bytes)| crc32fast::hash(bytes));
    packed(files, &checksums.collect::<Vec<u32>>(), seconds)
}

/// The date of an archive that is the same whenever it is made: 1980-01-01, the first a ZIP
/// holds, s since the Unix epoch.
const NO_DATE: f64 = 315_532_800.0;

/// The archive of `files` that is the same bytes for the same files: in the order of their paths
/// and without a date. The page goes on while its checksums are worked out.
pub async fn steady_archive(mut files: Vec<(String, Part)>) -> Result<Vec<Part>, String> {
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut checksums = Vec::with_capacity(files.len());
    let mut since = 0;
    for (_, bytes) in &files {
        let mut checksum = crc32fast::Hasher::new();
        for piece in bytes.chunks(PIECE) {
            checksum.update(piece);
            since += piece.len();
            if since >= PIECE {
                since = 0;
                pause().await;
            }
        }
        checksums.push(checksum.finalize());
    }
    packed(&files, &checksums, NO_DATE)
}

/// [`archive`] of `files` whose CRC-32 are `checksums`.
fn packed(files: &[(String, Part)], checksums: &[u32], seconds: f64) -> Result<Vec<Part>, String> {
    if files.len() > MAX_FILES {
        return Err(format!(
            "{} files are more than a ZIP of this page holds ({MAX_FILES})",
            files.len()
        ));
    }
    let (time, date) = dos_time(seconds);
    let mut parts: Vec<Part> = Vec::with_capacity(2 * files.len() + 2);
    let mut central = Vec::new();
    let mut offset: u64 = 0;
    let too_big =
        || "the archive would be larger than 4 GiB, more than a ZIP of this page holds".to_owned();
    for ((name, bytes), &crc) in files.iter().zip(checksums) {
        let size = u32::try_from(bytes.len()).map_err(|_| too_big())?;
        let at = u32::try_from(offset).map_err(|_| too_big())?;
        let name = name.as_bytes();
        let mut local = Vec::with_capacity(30 + name.len());
        local.extend(0x0403_4b50u32.to_le_bytes());
        // version 2.0, UTF-8 names, stored
        local.extend(20u16.to_le_bytes());
        local.extend(0x0800u16.to_le_bytes());
        local.extend(0u16.to_le_bytes());
        local.extend(time.to_le_bytes());
        local.extend(date.to_le_bytes());
        local.extend(crc.to_le_bytes());
        local.extend(size.to_le_bytes());
        local.extend(size.to_le_bytes());
        local.extend((name.len() as u16).to_le_bytes());
        local.extend(0u16.to_le_bytes());
        local.extend(name);
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        central.extend(0x0800u16.to_le_bytes());
        central.extend(0u16.to_le_bytes());
        central.extend(time.to_le_bytes());
        central.extend(date.to_le_bytes());
        central.extend(crc.to_le_bytes());
        central.extend(size.to_le_bytes());
        central.extend(size.to_le_bytes());
        central.extend((name.len() as u16).to_le_bytes());
        // no extra field, no comment, disk 0, no attributes
        central.extend([0u8; 8]);
        central.extend(0u32.to_le_bytes());
        central.extend(at.to_le_bytes());
        central.extend(name);
        offset += local.len() as u64 + bytes.len() as u64;
        parts.push(local.into());
        parts.push(bytes.clone());
    }
    let start = u32::try_from(offset).map_err(|_| too_big())?;
    let mut end = Vec::with_capacity(22);
    end.extend(0x0605_4b50u32.to_le_bytes());
    end.extend([0u8; 4]);
    end.extend((files.len() as u16).to_le_bytes());
    end.extend((files.len() as u16).to_le_bytes());
    end.extend((central.len() as u32).to_le_bytes());
    end.extend(start.to_le_bytes());
    end.extend(0u16.to_le_bytes());
    parts.push(central.into());
    parts.push(end.into());
    Ok(parts)
}

/// The bytes of an archive of `parts`, joined.
pub fn joined(parts: &[Part]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts.iter().map(|p| p.len()).sum());
    for p in parts {
        out.extend_from_slice(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_the_dos_date_of_its_day() {
        // 2026-12-22 13:45:10 UTC
        let (time, date) = dos_time(1_797_947_110.0);
        assert_eq!(date >> 9, 2026 - 1980);
        assert_eq!((date >> 5) & 0xF, 12);
        assert_eq!(date & 0x1F, 22);
        assert_eq!(time >> 11, 13);
        assert_eq!((time >> 5) & 0x3F, 45);
        assert_eq!(time & 0x1F, 5);
    }

    #[test]
    fn an_archive_ends_with_its_directory() {
        let files: Vec<(String, Part)> = vec![
            ("a.txt".to_owned(), Arc::from(&b"hello"[..])),
            ("b/c.bin".to_owned(), Arc::from(&[0u8, 1, 2][..])),
        ];
        let zip = joined(&archive(&files, 0.0).unwrap());
        let end = &zip[zip.len() - 22..];
        assert_eq!(&end[..4], &0x0605_4b50u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([end[10], end[11]]), 2);
        // the first file's bytes follow its header
        assert_eq!(&zip[30 + 5..30 + 10], b"hello");
    }
}

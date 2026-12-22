//! The pictures of the window tests compared with their snapshots (`tests/snapshots/<name>.png`),
//! for this crate and voxstrata-studio.
//!
//! egui_kittest's own comparison leaves out every pixel which looks antialiased by its
//! neighbours, whatever its difference, and so all of a thin icon, of small text and of an
//! outline: a button could go missing unseen. Here each pixel counts.

use std::path::{Path, PathBuf};

use egui_kittest::{SnapshotError, SnapshotResult};
use image::{Rgba, RgbaImage};

/// How far a channel of a pixel may be off before the pixel counts as another one: software
/// rasterizers of other versions round by a level or two.
const LEVELS: u8 = 8;

/// How many pixels of a picture may be off: an edge which falls just at a sample is covered in
/// one rasterizer and not in another. The smallest icon has several times as many.
const PIXELS: usize = 12;

/// How many pixels of `new` are not those of `old` (of the same size), by more than [`LEVELS`].
pub fn pixels_off(old: &RgbaImage, new: &RgbaImage) -> usize {
    old.pixels()
        .zip(new.pixels())
        .filter(|(a, b)| off(a, b))
        .count()
}

/// Whether two pixels differ by more than [`LEVELS`] in a channel.
fn off(a: &Rgba<u8>, b: &Rgba<u8>) -> bool {
    a.0.iter().zip(b.0).any(|(a, b)| a.abs_diff(b) > LEVELS)
}

/// Compare `new` with the snapshot `name` of the crate under test. Where they differ, `new` and
/// the pixels off (red) are written beside it (`<name>.new.png`, `<name>.diff.png`); with
/// `UPDATE_SNAPSHOTS` set, `new` takes the snapshot's place: with `force` for any difference.
///
/// Not compared where `VOXSTRATA_GOLDEN` is `skip` (rasterizers other than the snapshots').
pub fn compare(new: &RgbaImage, name: &str) -> SnapshotResult {
    if std::env::var("VOXSTRATA_GOLDEN").as_deref() == Ok("skip") {
        return Ok(());
    }
    let update = std::env::var("UPDATE_SNAPSHOTS").unwrap_or_default();
    compare_in(Path::new("tests/snapshots"), new, name, &update)
}

/// [`compare`] with the snapshots of `folder`, updated as `update` (`UPDATE_SNAPSHOTS`) says.
pub fn compare_in(folder: &Path, new: &RgbaImage, name: &str, update: &str) -> SnapshotResult {
    let at = |ending: &str| -> PathBuf { folder.join(format!("{name}{ending}.png")) };
    let write = |picture: &RgbaImage, path: PathBuf| {
        std::fs::create_dir_all(folder)
            .map_err(image::ImageError::IoError)
            .and_then(|()| picture.save(&path))
            .map_err(|err| SnapshotError::WriteSnapshot { path, err })
    };
    for ending in [".new", ".diff"] {
        let _ = std::fs::remove_file(at(ending));
    }
    let failed = match image::open(at("")).map(|i| i.to_rgba8()) {
        Err(err) => Some(SnapshotError::OpenSnapshot { path: at(""), err }),
        Ok(old) if old.dimensions() != new.dimensions() => Some(SnapshotError::SizeMismatch {
            name: name.to_owned(),
            expected: old.dimensions(),
            actual: new.dimensions(),
        }),
        Ok(old) if update == "force" && old != *new => return write(new, at("")),
        Ok(old) => match pixels_off(&old, new) {
            n if n <= PIXELS => None,
            n => {
                if update.is_empty() || update == "0" {
                    let mut diff = new.clone();
                    for (x, y, p) in diff.enumerate_pixels_mut() {
                        *p = if off(old.get_pixel(x, y), p) {
                            Rgba([255, 0, 0, 255])
                        } else {
                            Rgba([p[0] / 4, p[1] / 4, p[2] / 4, 255])
                        };
                    }
                    write(&diff, at(".diff"))?;
                }
                Some(SnapshotError::Diff {
                    name: name.to_owned(),
                    diff: i32::try_from(n).unwrap_or(i32::MAX),
                    diff_path: at(".diff"),
                    failing_pixels_by_threshold: Vec::new(),
                })
            }
        },
    };
    match failed {
        None => Ok(()),
        Some(_) if !(update.is_empty() || update == "0") => write(new, at("")),
        Some(error) => {
            write(new, at(".new"))?;
            Err(error)
        }
    }
}

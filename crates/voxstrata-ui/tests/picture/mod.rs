//! The pictures of the window tests compared with their snapshots (`tests/snapshots/<name>.png`),
//! for this crate and voxstrata-studio.
//!
//! egui_kittest's own comparison leaves out every pixel which looks antialiased by its
//! neighbours, whatever its difference, and so all of a thin icon, of small text and of an
//! outline: a button could go missing unseen. Here each pixel counts, and where it is: pixels
//! off here and there are another rasterizer's rounding, pixels off together are a change.
//!
//! The snapshots are made and compared on one pinned rasterizer (`ci/pictures`, `cargo xtask
//! pictures`), where they are the same to the pixel and the comparison is strict
//! ([`Limit::PINNED`]: that image sets `VOXSTRATA_PICTURES=pinned`). On the Mesa of one's own
//! machine the comparison is loose ([`Limit::OWN_MESA`]) and says so: it passes what another
//! rasterizer rounds otherwise, and with it speckles a change of Studio could leave. The gate
//! is the pinned one.

use std::path::{Path, PathBuf};

use egui_kittest::{SnapshotError, SnapshotResult};
use image::{Rgba, RgbaImage};

/// How far a channel of a pixel may be off before the pixel counts as another one: software
/// rasterizers of other versions round by a level or two.
const LEVELS: u8 = 8;

/// The variable which says where the pictures are compared: `pinned` in the image of
/// `ci/pictures` (its Dockerfile sets it), anything else on a machine's own Mesa.
pub const WHERE: &str = "VOXSTRATA_PICTURES";

/// How far a picture may be off its snapshot and still be the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    /// How many pixels of a picture may be off (by more than [`LEVELS`]), wherever they are.
    pub scattered: usize,
    /// How many pixels off may touch one another (by a side or a corner).
    pub together: usize,
    /// What the limit is called where a comparison says it.
    pub name: &'static str,
}

impl Limit {
    /// On the pinned rasterizer: 12 pixels, as before the image was pinned, of which no more
    /// than 4 touch. The image draws the same pixels in each run here; the allowance is for
    /// another CPU under it (llvmpipe makes its code for the machine's vector width), which no
    /// run on a CI runner has shown yet. Twenty speckles on a vessel's cap fail it.
    pub const PINNED: Limit = Limit {
        scattered: 12,
        together: 4,
        name: "strict, of the pinned rasterizer",
    };

    /// On a machine's own Mesa: 100 pixels wherever they are (an edge which falls just at a
    /// sample is covered in one rasterizer and not in another, and a picture has many edges),
    /// of which no more than 6 touch (a dot of 3 by 3 pixels is a mark; the smallest icon has
    /// several times as many). It passes speckles too: it is no gate.
    pub const OWN_MESA: Limit = Limit {
        scattered: 100,
        together: 6,
        name: "LOOSE, of a machine's own Mesa (`cargo xtask pictures` compares strictly)",
    };

    /// The limit of where this runs: [`Limit::PINNED`] where [`WHERE`] says `pinned`, else
    /// [`Limit::OWN_MESA`].
    pub fn here() -> Limit {
        Limit::of(std::env::var(WHERE).ok().as_deref())
    }

    /// The limit where [`WHERE`] is `place`.
    pub fn of(place: Option<&str>) -> Limit {
        if place == Some("pinned") {
            Limit::PINNED
        } else {
            Limit::OWN_MESA
        }
    }
}

/// How `new` is off `old` (of the same size).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Off {
    /// The pixels off by more than [`LEVELS`] in a channel.
    pub pixels: usize,
    /// The most of them which touch one another.
    pub together: usize,
}

impl Off {
    /// Whether the two are one picture within `limit`.
    pub fn same(self, limit: Limit) -> bool {
        self.pixels <= limit.scattered && self.together <= limit.together
    }
}

/// How `new` is off `old` (of the same size): its pixels off, and the largest group of them.
pub fn how_off(old: &RgbaImage, new: &RgbaImage) -> Off {
    let (w, h) = (old.width() as usize, old.height() as usize);
    let mut left: Vec<bool> = old
        .pixels()
        .zip(new.pixels())
        .map(|(a, b)| off(a, b))
        .collect();
    let pixels = left.iter().filter(|&&o| o).count();
    let mut together = 0;
    let mut stack = Vec::new();
    for start in 0..left.len() {
        if !left[start] {
            continue;
        }
        left[start] = false;
        stack.push(start);
        let mut group = 0;
        while let Some(at) = stack.pop() {
            group += 1;
            let (x, y) = (at % w, at / w);
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let next = ny * w + nx;
                    if std::mem::take(&mut left[next]) {
                        stack.push(next);
                    }
                }
            }
        }
        together = together.max(group);
    }
    Off { pixels, together }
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
    let limit = Limit::here();
    // (said once a test binary, where the limit is the loose one: such a run is no gate; written
    // to the standard error itself, which the test harness does not keep back as it does what
    // a passing test prints)
    static SAID: std::sync::Once = std::sync::Once::new();
    if limit != Limit::PINNED {
        SAID.call_once(|| {
            use std::io::Write;
            let said = format!("snapshots: compared with the limit {}\n", limit.name);
            let _ = std::io::stderr().write_all(said.as_bytes());
        });
    }
    compare_in(Path::new("tests/snapshots"), new, name, &update, limit)
}

/// [`compare`] with the snapshots of `folder`, updated as `update` (`UPDATE_SNAPSHOTS`) says,
/// within `limit`.
pub fn compare_in(
    folder: &Path,
    new: &RgbaImage,
    name: &str,
    update: &str,
    limit: Limit,
) -> SnapshotResult {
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
        Ok(old) => match how_off(&old, new) {
            how if how.same(limit) => None,
            Off {
                pixels: n,
                together,
            } => {
                eprintln!(
                    "snapshot {name}: {n} pixels differ (allowed {}), {together} of them \
                     together (allowed {}); the limit is {}",
                    limit.scattered, limit.together, limit.name
                );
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

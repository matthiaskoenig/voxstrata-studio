//! The inputs of the run a store keeps copies of, saved for the reader: into the folder they
//! choose, or as the page's download.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use voxstrata_ui::widgets::ToastKind;

use super::Studio;

/// An input of the run read to be saved.
pub(super) struct InputRead {
    /// Its file name.
    name: String,
    /// The folder it goes to (none: the page's download).
    dir: Option<PathBuf>,
    /// Its bytes, or why they could not be read.
    bytes: Result<Vec<u8>, String>,
}

/// Write `bytes` into `dir` as `name`, or where a file of that name is there already under the
/// next free one (`study-1.json`): what a folder holds is the reader's. Where it went.
fn write_new(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let (path, mut file) = create_new(dir, name, |_| false)?;
    file.write_all(bytes).map(|()| path)
}

/// Make the file `dir/name`, or where a file of that name is there already (or the name is
/// `taken` for another reason) the next free one (`run-1.png`): made empty, it is this
/// caller's from then on, whoever asks next.
fn create_new(
    dir: &Path,
    name: &str,
    taken: impl Fn(&Path) -> bool,
) -> std::io::Result<(PathBuf, std::fs::File)> {
    loop {
        let path = free_path(dir, name, |p| is_there(p) || taken(p));
        match std::fs::File::create_new(&path) {
            Ok(file) => return Ok((path, file)),
            // made since it was looked for: the next one
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

/// Reserve a name for a file to be written into `dir` as `name` later (an export, drawn
/// first): the first free one (`name`, else `stem-1.ending`, ...; never one `taken`), made as
/// an empty file at once, so that another export asked for meanwhile takes the next.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn reserve(
    dir: &Path,
    name: &str,
    taken: impl Fn(&Path) -> bool,
) -> std::io::Result<PathBuf> {
    create_new(dir, name, taken).map(|(path, _)| path)
}

/// Whether something is at `path` (a link to nothing too).
pub(super) fn is_there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// `dir/name`, or where that is `taken` the first of `stem-1.ending`, `stem-2.ending`, ... which
/// is not.
fn free_path(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let (stem, ending) = match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => (stem, format!(".{ending}")),
        _ => (name, String::new()),
    };
    let mut path = dir.join(name);
    let mut n = 0;
    while taken(&path) {
        n += 1;
        path = dir.join(format!("{stem}-{n}{ending}"));
    }
    path
}

/// What is said of what was saved at `path` and was to be `name`.
pub(super) fn saved_at(path: &Path, name: &str) -> String {
    let stem = |n: &str| n.rsplit_once('.').map_or(n, |(s, _)| s).to_owned();
    let went = path.file_name().map(|n| n.to_string_lossy().into_owned());
    // (a movie written as a folder of frames is `<stem>_frames`)
    let as_asked = went.is_some_and(|w| w == name || w == format!("{}_frames", stem(name)));
    if as_asked {
        format!("Saved {}.", path.display())
    } else {
        format!("Saved {}: {name} was there already.", path.display())
    }
}

impl Studio {
    /// Read the input the store keeps at `stored` (`inputs/<copy>`), to save it into `dir`
    /// (none: as the page's download) under the name of its copy.
    pub(super) fn read_input(&mut self, ctx: &egui::Context, stored: String, dir: Option<PathBuf>) {
        let Some(info) = self.dataset.info() else {
            return;
        };
        let name = stored.rsplit('/').next().unwrap_or(&stored).to_owned();
        let read = info.input(stored);
        let ctx = ctx.clone();
        self.input_reads.spawn(async move {
            let bytes = read.await;
            ctx.request_repaint();
            InputRead { name, dir, bytes }
        });
    }

    /// Save the inputs read since the last frame, and say where or why not.
    pub(super) fn save_inputs(
        &mut self,
        ctx: &egui::Context,
        page: Option<&super::start::FileSaver>,
    ) {
        for InputRead { name, dir, bytes } in self.input_reads.take() {
            let saved = bytes.and_then(|bytes| match (dir, page) {
                (Some(dir), _) => write_new(&dir, &name, &bytes)
                    .map(|path| saved_at(&path, &name))
                    .map_err(|e| e.to_string()),
                (None, Some(save)) => save(&name, &bytes).map(|()| format!("Saved {name}.")),
                (None, None) => Err("this window cannot save files".to_owned()),
            });
            match saved {
                Ok(said) => self.toasts.add(ctx, ToastKind::Success, said, 6.0),
                Err(why) => self.toasts.add(
                    ctx,
                    ToastKind::Error,
                    format!("Studio could not save {name}: {why}."),
                    8.0,
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_reserved_is_no_longer_free() {
        let dir = tempfile::tempdir().unwrap();
        let none = |_: &Path| false;
        let first = reserve(dir.path(), "run-t0.png", none).unwrap();
        let next = reserve(dir.path(), "run-t0.png", none).unwrap();
        assert_eq!(first, dir.path().join("run-t0.png"));
        assert_eq!(next, dir.path().join("run-t0-1.png"));
        // each is there from the moment it is given, before anything is written into it
        assert!(is_there(&first) && is_there(&next));
        // a movie's name is taken too where its frames are there (written without ffmpeg)
        let frames = |p: &Path| is_there(&voxstrata_batch::frames_dir(p));
        std::fs::create_dir(voxstrata_batch::frames_dir(&dir.path().join("run.mp4"))).unwrap();
        let movie = reserve(dir.path(), "run.mp4", frames).unwrap();
        assert_eq!(movie, dir.path().join("run-1.mp4"));
        let again = reserve(dir.path(), "run.mp4", frames).unwrap();
        assert_eq!(again, dir.path().join("run-2.mp4"));
        // a folder which is not there: why, in place of a name
        assert!(reserve(&dir.path().join("none"), "a.png", none).is_err());
    }
}

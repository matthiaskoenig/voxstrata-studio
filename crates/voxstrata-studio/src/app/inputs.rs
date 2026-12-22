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
    loop {
        let path = free_path(dir, name, is_there);
        match std::fs::File::create_new(&path) {
            Ok(mut file) => return file.write_all(bytes).map(|()| path),
            // made since it was looked for: the next one
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

/// Whether something is at `path` (a link to nothing too).
pub(super) fn is_there(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// `dir/name`, or where that is `taken` the first of `stem-1.ending`, `stem-2.ending`, ... which
/// is not.
pub(super) fn free_path(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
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

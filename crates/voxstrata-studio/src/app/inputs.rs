//! The inputs of the run a store keeps copies of, saved for the reader: into the folder they
//! choose, or as the page's download.

use voxstrata_ui::widgets::ToastKind;

use super::Studio;

/// An input of the run read to be saved.
pub(super) struct InputRead {
    /// Its file name.
    name: String,
    /// The folder it goes to (none: the page's download).
    dir: Option<std::path::PathBuf>,
    /// Its bytes, or why they could not be read.
    bytes: Result<Vec<u8>, String>,
}

impl Studio {
    /// Read the input the store keeps at `stored` (`inputs/<copy>`), to save it into `dir`
    /// (none: as the page's download) under the name of its copy.
    pub(super) fn read_input(
        &mut self,
        ctx: &egui::Context,
        stored: String,
        dir: Option<std::path::PathBuf>,
    ) {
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
                (Some(dir), _) => {
                    let path = dir.join(&name);
                    std::fs::write(&path, bytes)
                        .map(|()| path.display().to_string())
                        .map_err(|e| e.to_string())
                }
                (None, Some(save)) => save(&name, &bytes).map(|()| name.clone()),
                (None, None) => Err("this window cannot save files".to_owned()),
            });
            match saved {
                Ok(at) => self
                    .toasts
                    .add(ctx, ToastKind::Success, format!("Saved {at}."), 6.0),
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

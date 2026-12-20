//! The window's exports: the document as shown, drawn by voxstrata-batch on the window's GPU
//! on a thread of its own (a picture of the time shown, or a movie of every time), into the
//! export directory ([`crate::StudioApp::with_export_dir`]), else the working directory.

use std::sync::Arc;

use voxstrata_data::volume::BrickSource;
use voxstrata_ui::widgets::ToastKind;

use super::Studio;

/// What makes an export's batch, on the export's thread.
pub(super) type ExportBatch =
    Box<dyn FnOnce() -> Result<voxstrata_batch::Batch, voxstrata_batch::BatchError> + Send>;

impl Studio {
    /// Export the document as shown (`movie`: over every time) into the export directory, in
    /// the background: voxstrata-batch draws it on the window's GPU with every brick read, at
    /// the size of the panels on screen.
    pub(super) fn export(&mut self, ctx: &egui::Context, movie: bool) {
        let ppp = ctx.pixels_per_point();
        let area = self
            .views
            .iter()
            .take(self.doc.panels.len())
            .map(|v| v.rect)
            .filter(|r| r.is_positive())
            .reduce(|a, b| a.union(b));
        let size = area.map_or([1280, 720], |r| {
            [r.width(), r.height()].map(|v| ((v * ppp).round() as u32).max(16))
        });
        let made = match self.export_batch() {
            Ok(made) => made,
            Err(e) => {
                self.toasts.add(
                    ctx,
                    ToastKind::Error,
                    format!("The export failed: {e}."),
                    8.0,
                );
                return;
            }
        };
        let name: String = self
            .dataset
            .name
            .trim_end_matches(".zarr")
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let dir = self
            .export_dir
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let (time, last) = (self.time, self.times.len().saturating_sub(1) as u32);
        let (sender, ctx) = (self.exports.0.clone(), ctx.clone());
        self.toasts.add(
            &ctx,
            ToastKind::Info,
            if movie {
                "Exporting the movie\u{2026}"
            } else {
                "Exporting the picture\u{2026}"
            },
            3.0,
        );
        std::thread::spawn(move || {
            // a mesh's batch is made here: its presenter starts from the window's pieces
            let mut batch = match made() {
                Ok(batch) => batch,
                Err(e) => {
                    let _ = sender.send(Err(e.to_string()));
                    ctx.request_repaint();
                    return;
                }
            };
            let result = if movie {
                let path = dir.join(format!("{name}.mp4"));
                pollster::block_on(voxstrata_batch::movie_of(
                    &mut batch,
                    size,
                    0..=last,
                    10,
                    &path,
                    &mut |_, _| {},
                ))
                .map(|made| match made {
                    voxstrata_batch::MovieOutput::Mp4(p)
                    | voxstrata_batch::MovieOutput::Frames(p) => p.display().to_string(),
                })
                .map_err(|e| e.to_string())
            } else {
                let path = dir.join(format!("{name}-t{time}.png"));
                pollster::block_on(batch.frame(size, None))
                    .map_err(|e| e.to_string())
                    .and_then(|picture| picture.save(&path).map_err(|e| e.to_string()))
                    .map(|()| path.display().to_string())
            };
            let _ = sender.send(result);
            ctx.request_repaint();
        });
    }

    /// The document as shown, on its sources, for voxstrata-batch (Studio's exports): what
    /// makes it off the window's thread. A mesh's batch makes its pieces with the window's
    /// maker, from the pieces the window made.
    pub(super) fn export_batch(&self) -> Result<ExportBatch, voxstrata_batch::BatchError> {
        let mut doc = self.doc.clone();
        doc.shared.time = self.times.get(self.time).copied();
        let look = self.presenter.look;
        let clears = self.clears.clone();
        if let Some(mesh) = self.dataset.mesh() {
            let gpu = self.gpu.clone();
            let maker = self
                .mesh_jobs
                .as_ref()
                .and_then(crate::mesh::MeshJobs::maker);
            let pieces = self.presenter.mesh_pieces();
            return Ok(Box::new(move || {
                let mut batch = voxstrata_batch::Batch::with_mesh(&gpu, &doc, mesh, maker)?;
                batch.seed_mesh(pieces);
                batch.set_look(look);
                batch.set_clears(clears);
                Ok(batch)
            }));
        }
        let mut sources: Vec<(String, Arc<dyn BrickSource>)> = Vec::new();
        for panel in &doc.panels {
            if sources.iter().any(|(n, _)| *n == panel.variable) {
                continue;
            }
            if let Some(source) = self.presenter.source(&panel.variable) {
                sources.push((panel.variable.clone(), source.clone()));
            }
        }
        let mut batch = voxstrata_batch::Batch::with_sources(
            &self.gpu,
            &doc,
            self.dataset.store.clone(),
            sources,
        )?;
        batch.set_look(look);
        batch.set_clears(clears);
        Ok(Box::new(move || Ok(batch)))
    }
}

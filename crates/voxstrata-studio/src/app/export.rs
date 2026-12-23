//! The window's exports: the document as shown, drawn by voxstrata-batch on the window's GPU
//! on a thread of its own (a picture of the time shown, or a movie of every time), into the
//! export directory ([`crate::StudioApp::with_export_dir`]), else a folder the reader chooses.

use std::sync::Arc;

use voxstrata_data::volume::BrickSource;
use voxstrata_ui::widgets::ToastKind;

use super::Studio;
use super::inputs::{is_there, reserve};

/// What makes an export's batch, on the export's thread.
pub(super) type ExportBatch =
    Box<dyn FnOnce() -> Result<voxstrata_batch::Batch, voxstrata_batch::BatchError> + Send>;

impl Studio {
    /// Export the document as shown (`movie`: over every time) into the directory `dir`, in
    /// the background: voxstrata-batch draws it on the window's GPU with every brick read, at
    /// the size of the panels on screen.
    pub(super) fn export(&mut self, ctx: &egui::Context, movie: bool, dir: std::path::PathBuf) {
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
        let (time, last) = (self.time, self.times.len().saturating_sub(1) as u32);
        // its name is reserved now, before it is drawn: an export asked for meanwhile takes
        // the next one, and neither writes over the other
        let file = if movie {
            format!("{name}.mp4")
        } else {
            format!("{name}-t{time}.png")
        };
        // (without ffmpeg a movie is a folder of frames: that is not there yet either)
        let frames = |p: &std::path::Path| movie && is_there(&voxstrata_batch::frames_dir(p));
        let path = match reserve(&dir, &file, frames) {
            Ok(path) => path,
            Err(e) => {
                self.toasts.add(
                    ctx,
                    ToastKind::Error,
                    format!(
                        "The export failed: {file} could not be made in {}: {e}.",
                        dir.display()
                    ),
                    8.0,
                );
                return;
            }
        };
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
            let result = made().map_err(|e| e.to_string()).and_then(|mut batch| {
                if movie {
                    pollster::block_on(voxstrata_batch::movie_of(
                        &mut batch,
                        size,
                        0..=last,
                        10,
                        &path,
                        &mut |_, _| {},
                    ))
                    .map(|made| match made {
                        voxstrata_batch::MovieOutput::Mp4(p) => p,
                        // (the frames are in a folder beside the name reserved, which goes)
                        voxstrata_batch::MovieOutput::Frames(p) => {
                            let _ = std::fs::remove_file(&path);
                            p
                        }
                    })
                    .map_err(|e| e.to_string())
                } else {
                    pollster::block_on(batch.frame(size, None))
                        .map_err(|e| e.to_string())
                        .and_then(|picture| picture.save(&path).map_err(|e| e.to_string()))
                        .map(|()| path.clone())
                }
            });
            if result.is_err() {
                // nothing was exported: the name reserved is free again
                let _ = std::fs::remove_file(&path);
            }
            let _ = sender.send(result.map(|path| (path, file)));
            ctx.request_repaint();
        });
    }

    /// The document as shown, on its sources, for voxstrata-batch (Studio's exports): what
    /// makes it off the window's thread. A mesh's batch makes its pieces with the window's
    /// maker, from the pieces the window made.
    pub(super) fn export_batch(&self) -> Result<ExportBatch, voxstrata_batch::BatchError> {
        let mut doc = self.doc.clone();
        doc.shared.time = self.times.get(self.time).copied();
        // the 3D camera as the window has it now, moved or fitted to its view: an export fits
        // none of its own
        let three_d = self.store_3d();
        if let Some(view) = doc
            .panels
            .iter()
            .position(|p| three_d && p.settings.view == voxstrata_doc::ViewKind::ThreeD)
            .and_then(|i| self.views.get(i))
        {
            doc.shared.camera = Some(view.state());
        }
        let look = self.presenter.look;
        let clears = self.clears.clone();
        // what the window draws beside the data: the geometry, the slide under it (as the
        // document keeps it) and a mesh store's vessel trees
        let geometry = self.geometry.as_ref().map(|g| g.pieces());
        let slide = self.slide.as_ref().map(|s| (s.slide.clone(), s.layer()));
        if let Some(slide) = &self.slide {
            doc.shared.slide_shown = slide.visible;
            doc.shared.slide_opacity = slide.opacity;
            doc.shared.data_over_slide = slide.data_opacity.clamp(0.0, 1.0);
        }
        let beside = move |batch: &mut voxstrata_batch::Batch| {
            if let Some(pieces) = &geometry {
                batch.set_geometry(pieces)?;
            }
            if let Some((slide, layer)) = slide {
                batch.set_slide(slide, layer);
            }
            Ok::<(), voxstrata_batch::BatchError>(())
        };
        if let Some(mesh) = self.dataset.mesh() {
            let trees = self
                .dataset
                .vessels()
                .map(|v| (v.tubes(), v.trees.to_vec()));
            let gpu = self.gpu.clone();
            let maker = self
                .mesh_jobs
                .as_ref()
                .and_then(crate::mesh::MeshJobs::maker);
            let pieces = self.presenter.mesh_pieces();
            return Ok(Box::new(move || {
                let mut batch = voxstrata_batch::Batch::with_mesh(&gpu, &doc, mesh, maker)?;
                batch.seed_mesh(pieces);
                if let Some((tubes, trees)) = trees {
                    batch.set_mesh_tubes(&tubes, trees);
                }
                beside(&mut batch)?;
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
        beside(&mut batch)?;
        batch.set_look(look);
        batch.set_clears(clears);
        Ok(Box::new(move || Ok(batch)))
    }
}

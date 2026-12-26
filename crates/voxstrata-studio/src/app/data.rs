//! What the views draw asked for and taken in: the bricks they need, those that arrived, and
//! those that failed read again.

use std::sync::Arc;

use voxstrata_data::schedule::{Priority, Request};
use voxstrata_render::VolumeId;
use voxstrata_render::volume::BrickKey;
use voxstrata_ui::widgets::ToastKind;

use super::{Studio, held_in, inputs};

impl Studio {
    /// Upload the bricks that arrived; report the ones that failed once each.
    pub(super) fn receive(&mut self, ctx: &egui::Context) {
        self.open_vars();
        let now = ctx.input(|i| i.time);
        for (id, name, sample) in self.samples.receive(now) {
            if self.vars.get(&name) == Some(&id) {
                self.presenter.set_sample(&name, sample);
            }
        }
        if let Some(due) = self.samples.next_due() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((due - now).max(0.0)));
        }
        let mut exported = self.exports.take();
        let panics = self.exports.panics().into_iter();
        exported.extend(panics.map(|why| Err(format!("Studio failed while it made it: {why}"))));
        for exported in exported {
            match exported {
                Ok((path, name)) => {
                    let said = inputs::saved_at(&path, &name);
                    self.toasts.add(ctx, ToastKind::Success, said, 6.0);
                }
                Err(why) => self.toasts.add(
                    ctx,
                    ToastKind::Error,
                    format!("The export failed: {why}."),
                    8.0,
                ),
            }
        }
        while let Ok(opened) = self.opened.1.try_recv() {
            match opened {
                Ok(dataset) => {
                    self.opening.retain(|n| *n != dataset.field);
                    if let Some(source) = dataset.bricks() {
                        self.add_var(&dataset.field.clone(), source, dataset.spec);
                    }
                }
                Err(e) => {
                    // the variables asked for are not asked for again
                    self.unopened.append(&mut self.opening);
                    self.toasts.add(ctx, ToastKind::Error, e, 6.0);
                }
            }
        }
        while let Ok((asked, address, added)) = self.geometry_added.1.try_recv() {
            self.geometry_adding = self.geometry_adding.saturating_sub(1);
            // (one asked for since takes its place, whichever is made first)
            if asked != self.geometry_asked {
                continue;
            }
            match added {
                Ok(made) => {
                    self.show_geometry(Arc::new(made));
                    self.doc.geometry = Some(address);
                }
                Err(why) => self.toasts.add(ctx, ToastKind::Error, why, 8.0),
            }
        }
        // a slide opened while a geometry is being added waits for its frame
        if self.geometry_adding == 0 {
            while let Ok((asked, address, added)) = self.slide_added.1.try_recv() {
                self.slide_adding = self.slide_adding.saturating_sub(1);
                if asked != self.slide_asked {
                    continue;
                }
                match added {
                    Ok(opened) => self.show_opened_slide(ctx, address, opened),
                    Err(why) => self.toasts.add(ctx, ToastKind::Error, why, 8.0),
                }
            }
        }
        if !self.opening.is_empty() {
            // the browser opens a field over the network: look again soon
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
        self.uploads = self.stage.receive();
        // the atlas shrinks as FEM surfaces take its bytes (a geometry's areas, a mesh's): the
        // presenter shares among the panels what it holds now
        self.presenter.set_atlas_slots(self.stage.atlas_slots());
        self.uploads_total += u64::from(self.uploads);
        if let Some(why) = self.stage.worker_failed()
            && !self.worker_failure_told
        {
            self.worker_failure_told = true;
            let text = format!("The panels can no longer be drawn: {why}");
            self.toasts.add(ctx, ToastKind::Error, text, 8.0);
        }
        let tiles_failed = self.stage.tiles_failed();
        if tiles_failed.is_empty() {
            self.tiles_failure_told = false;
        } else if !self.tiles_failure_told
            && let Some(slide) = &self.slide
        {
            self.tiles_failure_told = true;
            let (_, _, why) = &tiles_failed[0];
            let subject = format!("Tiles of the slide {}", slide.slide.name);
            let said = voxstrata_doc::said::unread(&subject, why);
            let text = format!(
                "{} Hide the slide and show it again to read them again.",
                said.trim_end()
            );
            self.toasts.add(ctx, ToastKind::Error, text, 8.0);
        }
        let failed = self.stage.failed();
        if failed.is_empty() {
            self.failure_told = false;
        } else if !self.failure_told {
            self.failure_told = true;
            let (_, _, why) = &failed[0];
            if matches!(why, voxstrata_data::DataError::MadeAgain) {
                // its server says the store was made again: its metadata is read, and it is
                // opened again
                self.refresh.ask();
                return;
            }
            self.toasts.add(
                ctx,
                ToastKind::Error,
                voxstrata_doc::said::unread("Some bricks", why),
                8.0,
            );
        }
    }

    /// Read again what could not be read: the bricks, the mesh's pieces and values, the
    /// probe's values and the points' courses.
    pub(super) fn retry_failed(&mut self) {
        self.stage.retry_failed();
        self.samples.retry_failed();
        self.presenter.retry_mesh();
        self.points.probe.retry();
        self.points.courses.retry();
        self.unopened.clear();
    }

    /// Read variable `name`, which could not be opened, again.
    pub(super) fn open_unopened(&mut self, name: &str) {
        self.unopened.retain(|n| n != name);
        self.ctx.request_repaint();
    }

    /// Ask for the bricks the views need, coarse first, the newest list replacing the last;
    /// while playing, the same bricks of the times ahead as far as the atlas holds them.
    pub(super) fn request(&mut self, ctx: &egui::Context) {
        if let Some(due) = self.stage.next_due() {
            ctx.request_repaint_after(due);
        }
        // the bricks that failed for good are not wished for (until asked to read them again)
        let failed: std::collections::HashSet<(VolumeId, BrickKey)> = self
            .stage
            .failed()
            .into_iter()
            .map(|(v, k, _)| (v, k))
            .collect();
        // the times written so far, by volume: a later time is not asked for (the store is
        // being written; its bricks come once they are)
        let written: std::collections::HashMap<VolumeId, u32> = self
            .vars
            .iter()
            .filter_map(|(name, &id)| Some((id, self.presenter.source(name)?.written())))
            .collect();
        let is_written =
            |volume: VolumeId, key: BrickKey| written.get(&volume).is_none_or(|&w| key.time < w);
        // a brick of a level its time does not hold (the store writes its finest levels at some
        // times only) is the brick of the finest level holding it
        let sources = self.volume_sources();
        let held = |volume: VolumeId, key: BrickKey| held_in(&sources, volume, key);
        // the panels' wishes of this frame, coarse first, without what the atlas holds
        let mut keys: Vec<(VolumeId, BrickKey)> = Vec::new();
        for (volume, key) in std::mem::take(&mut self.wanted) {
            let key = held(volume, key);
            if !keys.contains(&(volume, key))
                && is_written(volume, key)
                && !failed.contains(&(volume, key))
                && !self.stage.is_resident(volume, key)
            {
                keys.push((volume, key));
            }
        }
        keys.sort_by_key(|(_, k)| std::cmp::Reverse(k.level));
        self.requests = keys.len();
        let mut requests: Vec<Request> = keys
            .into_iter()
            .map(|(volume, key)| Request {
                key,
                source: volume,
                priority: Priority::Visible,
            })
            .collect();
        if self.playback.playing {
            // the bricks shown now, of the times ahead, of every variable shown
            let volumes = self.shown_volumes();
            let shown: Vec<(VolumeId, BrickKey)> = volumes
                .iter()
                .flat_map(|&v| {
                    self.stage
                        .resident_keys(v, self.time as u32)
                        .into_iter()
                        .map(move |k| (v, k))
                })
                .collect();
            let slots = u64::from(self.stage.atlas_slots());
            let free = slots.saturating_sub(shown.len() as u64);
            let per_time = shown.len().max(1) as u64;
            for (n, t) in self.playback.ahead(free, per_time).into_iter().enumerate() {
                for &(volume, key) in &shown {
                    let key = held(volume, BrickKey { time: t, ..key });
                    if is_written(volume, key)
                        && !self.stage.is_resident(volume, key)
                        && !requests.iter().any(|r| r.source == volume && r.key == key)
                    {
                        requests.push(Request {
                            key,
                            source: volume,
                            priority: Priority::Prefetch(n as u8),
                        });
                    }
                }
            }
        }
        let written = written.into_iter().collect();
        self.stage.request(requests, written);
    }

    /// The times the atlas holds of the first variable shown, as the timeline marks them: all
    /// of it (from the finest level the store holds at that time), and coarser only.
    pub(super) fn loaded_times(&self) -> (Vec<usize>, Vec<usize>) {
        let (mut resident, mut coarse) = (Vec::new(), Vec::new());
        let first = self.shown_volumes().first().copied().unwrap_or_default();
        let source = self.volume_sources().remove(&first);
        for (time, finest) in self.stage.resident_times(first) {
            let held = source.as_ref().map_or(0, |s| s.finest_level(time));
            if finest <= held {
                resident.push(time as usize);
            } else {
                coarse.push(time as usize);
            }
        }
        (resident, coarse)
    }
}

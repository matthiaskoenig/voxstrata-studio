//! The store of a run on this machine or on a server in the views: opened once it holds a time, read
//! again as it grows, and what is known of how much of it is written.

use std::time::Duration;

use voxstrata_compute::run::{RunEnd, StoreAt};
use voxstrata_ui::widgets::ToastKind;

use super::StudioApp;
use crate::builder::run::{BuilderRun, Phase, Progress};
use crate::dataset::Dataset;
use crate::reads::Reads;

/// How soon the window looks again at what no thread wakes it for.
pub(super) const LOOK_AGAIN: Duration = Duration::from_millis(50);

/// How often the store of a run is opened until it holds a time, s.
const OPEN_EVERY: f64 = 0.25;

/// How often it is tried once the run ended.
const TRIES_AFTER: u32 = 4;

/// The store of a run on its way into the views.
#[derive(Default)]
pub(super) struct Opens {
    /// The number of the run it is of.
    pub(super) number: u64,
    /// Its folder or its address, once it was shown.
    pub(super) shown: Option<String>,
    pub(super) reads: Reads<(u64, Result<Dataset, String>)>,
    /// When it is tried again, by the window's clock, s.
    pub(super) next: Option<f64>,
    /// How often it was tried since the run ended.
    pub(super) tried: u32,
    /// Why it did not open the last time.
    pub(super) failed: Option<String>,
    /// Whether nothing more is to be done.
    pub(super) done: bool,
}

impl Opens {
    /// The store of `run`, which starts.
    pub(super) fn of(run: &BuilderRun) -> Opens {
        Opens {
            number: run.number,
            ..Opens::default()
        }
    }
}

impl StudioApp {
    /// Shows the store of the run in sight once it holds a time, and says how much of it is written. From
    /// then on it is read again as any other that grows.
    pub(super) fn follow_run_store(&mut self, ctx: &egui::Context, ended: bool) {
        let Some(run) = self.running.watched() else {
            return;
        };
        let (goes, name) = (run.goes(), run.folder_name());
        let path = match &run.store {
            Some(StoreAt::Path(path)) => path.display().to_string(),
            Some(StoreAt::Url(url)) => url.clone(),
            _ => return,
        };
        let is_shown = |app: &StudioApp| {
            let shown = app.studio.as_ref().and_then(|s| s.dataset.address.clone());
            let store = &app.running.opens().shown;
            store.is_some() && *store == shown
        };
        for (number, opened) in self.running.opens_mut().reads.take() {
            if number != self.running.opens().number {
                continue;
            }
            // (one that was shown is opened once more as the run ended, tried again where it fails)
            let opens = self.running.opens_mut();
            opens.done |= opens.shown.is_some() && (opened.is_ok() || opens.tried >= TRIES_AFTER);
            // (what was read before the end is not where it stopped)
            let has_ended = opens.tried > 0;
            if has_ended && let (Ok(dataset), Some(run)) = (&opened, self.running.watched_mut()) {
                run.progress = Some(Progress::of(dataset));
            }
            let opened = opened.and_then(|dataset| {
                let written = dataset.info().map_or(1, |info| info.written());
                match written {
                    0 => Err("It holds no time.".to_owned()),
                    _ => Ok(dataset),
                }
            });
            match opened {
                Ok(mut dataset) => {
                    let again = self.running.opens().shown.is_some();
                    // (the reader went on to another one meanwhile, or it has no more to show)
                    if again && !(is_shown(self) && tells_more(&dataset, self)) {
                        continue;
                    }
                    if let Some(name) = &name {
                        dataset.name.clone_from(name);
                    }
                    let link = again.then(|| self.link_again());
                    let shown = dataset.address.clone();
                    let time = self.studio.as_ref().map(|s| s.time);
                    self.open_dataset(dataset, None, link);
                    self.running.opens_mut().shown = shown;
                    // (a narrow page has the views behind a tab)
                    if !again
                        && self.in_page()
                        && let Some(builder) = &mut self.builder
                    {
                        builder.show_views();
                    }
                    // (a whole store opens at the time that shows the most: here it goes on)
                    if let (true, Some(s), Some(time)) = (again, &mut self.studio, time) {
                        s.show_time(time, ctx.input(|i| i.time));
                    }
                }
                Err(why) => self.running.opens_mut().failed = Some(why),
            }
        }
        if let Some(why) = self.running.opens_mut().reads.panics().pop() {
            self.running.opens_mut().failed =
                Some(format!("Studio failed while it read it: {why}."));
        }
        let shown = is_shown(self);
        if let Some(s) = self.studio.as_mut().filter(|_| shown) {
            if ended {
                // its last times, now and not at the next look
                s.refresh.ask();
            }
            let progress = Progress {
                written: s.times_written(),
                ..Progress::of(&s.dataset)
            };
            let quiet = !s.refresh.busy() && !ended;
            if let Some(run) = self.running.watched_mut() {
                run.progress = Some(progress);
            }
            // what a simulator writes last (the totals) is known to a store that is opened then
            if !goes && quiet && !self.running.opens().done {
                self.open_run_store(ctx, path);
            }
            return;
        }
        if self.running.opens().shown.is_some() {
            // another one is looked at: how far this one is, nobody reads until it ended
            if goes {
                let run = self.running.watched_mut();
                if let Some(progress) = run.and_then(|run| run.progress.as_mut()) {
                    progress.last_shown = true;
                }
            } else if !self.running.opens().done {
                self.open_run_store(ctx, path);
                ctx.request_repaint_after(LOOK_AGAIN);
            }
            return;
        }
        if self.running.opens().done {
            return;
        }
        let waits = self.running.opens().reads.in_flight() > 0;
        if !goes && !waits && self.running.opens().tried >= TRIES_AFTER {
            self.running.opens_mut().done = true;
            let done = matches!(
                self.running.watched().map(|run| &run.state),
                Some(Phase::Ended(RunEnd::Done { .. }))
            );
            // (one that was stopped or failed before its first time has nothing to show)
            if done && let Some(why) = self.running.opens_mut().failed.take() {
                let why = format!("The result could not be opened. {why}");
                self.note(ctx, ToastKind::Error, why);
            }
            return;
        }
        // (one store opens at a time: this one once the other did)
        if self.opening.is_none() {
            self.open_run_store(ctx, path);
        }
        ctx.request_repaint_after(LOOK_AGAIN);
    }

    /// Opens the store of the run at `path`, off the window's thread, when it is time for that.
    fn open_run_store(&mut self, ctx: &egui::Context, path: String) {
        // (the token of its server, where the store is on one)
        let token = self.credential_for(&path);
        let part = &mut self.running;
        let goes = part.goes();
        let opens = part.opens_mut();
        let now = ctx.input(|i| i.time);
        if opens.reads.in_flight() > 0 || opens.next.is_some_and(|next| now < next) {
            return;
        }
        opens.next = Some(now + OPEN_EVERY);
        opens.tried += u32::from(!goes);
        let number = opens.number;
        opens.reads.spawn_waking(ctx, async move {
            let opened = Dataset::open_at(&path, token).await;
            (number, opened.map_err(|e| e.to_string()))
        });
    }
}

/// Whether `dataset`, the store shown opened anew, has something the one shown does not know of.
fn tells_more(dataset: &Dataset, app: &StudioApp) -> bool {
    let shown = app.studio.as_ref().and_then(|s| s.dataset.info());
    let (Some(new), Some(shown)) = (dataset.info(), shown) else {
        return false;
    };
    (new.has_totals() && !shown.has_totals()) || (new.has_record() && !shown.has_record())
}

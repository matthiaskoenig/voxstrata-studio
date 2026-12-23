//! The check of a study, away from the window's thread.

use serde_json::Value;
use voxstrata_doc::builder::check::{Checked, Checker};
use voxstrata_doc::builder::facts::Facts;

use crate::reads::Reads;

/// What a check is of: an answer for another one than the present is let go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CheckId {
    /// The document, counted as they are opened: the revisions of each start at 0.
    pub document: u64,
    /// The document's revision.
    pub revision: u64,
    /// The count of the facts read.
    pub facts: u64,
}

/// Checks studies, and never holds up the window's thread.
pub trait Checks {
    /// Asks for a check. One runs at a time, and of those that wait only the newest is kept.
    fn ask(&mut self, id: CheckId, study: Value, scene: Value, facts: Facts);
    /// The answer of a check that is done, once.
    fn take(&mut self) -> Option<(CheckId, Checked)>;
}

/// A check asked for.
type Job = (CheckId, Value, Value, Facts);

/// Checks on a thread (in the browser as a task of its event loop). [`Checks::take`] starts the
/// check that waits.
pub struct ThreadChecks {
    ctx: egui::Context,
    /// The check that runs. It hands the checker back, which compiled the schemas once.
    running: Reads<(CheckId, Checked, Checker)>,
    checker: Option<Checker>,
    waiting: Option<Job>,
}

impl ThreadChecks {
    /// Checks that wake the window `ctx` when an answer is there.
    pub fn new(ctx: egui::Context) -> ThreadChecks {
        ThreadChecks {
            ctx,
            running: Reads::default(),
            checker: None,
            waiting: None,
        }
    }

    fn start(&mut self) {
        if self.running.in_flight() > 0 {
            return;
        }
        let Some((id, study, scene, facts)) = self.waiting.take() else {
            return;
        };
        let checker = self.checker.take();
        let ctx = self.ctx.clone();
        self.running.spawn(async move {
            let checker = checker.unwrap_or_default();
            let checked = checker.check(&study, &scene, &facts);
            ctx.request_repaint();
            (id, checked, checker)
        });
    }
}

impl Checks for ThreadChecks {
    fn ask(&mut self, id: CheckId, study: Value, scene: Value, facts: Facts) {
        self.waiting = Some((id, study, scene, facts));
        self.start();
    }

    fn take(&mut self) -> Option<(CheckId, Checked)> {
        let (id, checked, checker) = self.running.take().pop()?;
        self.checker = Some(checker);
        self.start();
        Some((id, checked))
    }
}

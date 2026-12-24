//! The check of a study, away from the window's thread: on a thread ([`ThreadChecks`]), and in
//! the browser in the page's worker ([`WorkerChecks`]).

use std::cell::OnceCell;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use voxstrata_doc::builder::check::{Checked, Checker};
use voxstrata_doc::builder::facts::Facts;

use crate::bridge::{decode, encode};
use crate::mesh_worker::{AskFn, FromMesh, ToMesh};
use crate::reads::Reads;

/// What a check is of: an answer for another one than the present is let go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    /// What the window is to say of how it checks, once.
    fn word(&mut self) -> Option<String> {
        None
    }
    /// How many checks a worker did, where one is asked (for a page's tests).
    fn by_worker(&self) -> Option<u64> {
        None
    }
}

/// A check asked for.
type Job = (CheckId, Value, Value, Facts);

/// What checks a study: [`Checker::check`], or a test's in its place.
type Check = Arc<dyn Fn(&Checker, &Value, &Value, &Facts) -> Checked + Send + Sync>;

/// Checks on a thread (in the browser as a task of its event loop). [`Checks::take`] starts the
/// check that waits.
pub struct ThreadChecks {
    ctx: egui::Context,
    check: Check,
    /// The check that runs, once it is asked for.
    of: Option<CheckId>,
    /// The check that runs. It hands the checker back, which compiled the schemas once.
    running: Reads<(CheckId, Checked, Checker)>,
    checker: Option<Checker>,
    waiting: Option<Job>,
}

impl ThreadChecks {
    /// Checks that wake the window `ctx` when an answer is there.
    pub fn new(ctx: egui::Context) -> ThreadChecks {
        ThreadChecks::with(ctx, Arc::new(Checker::check))
    }

    /// [`ThreadChecks::new`] with `check` in place of the checker's own.
    pub fn with(ctx: egui::Context, check: Check) -> ThreadChecks {
        ThreadChecks {
            ctx,
            check,
            of: None,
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
        self.of = Some(id);
        let checker = self.checker.take();
        let (ctx, check) = (self.ctx.clone(), self.check.clone());
        self.running.spawn(async move {
            let checker = checker.unwrap_or_default();
            let checked = check(&checker, &study, &scene, &facts);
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
        let done = match self.running.take().pop() {
            Some((id, checked, checker)) => {
                self.checker = Some(checker);
                (id, checked)
            }
            // (the checker is gone with it: the next check makes another)
            None => (self.of?, Checked::failed(&self.running.panics().pop()?)),
        };
        self.start();
        Some(done)
    }
}

/// A study to check, as it crosses to the page's worker.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CheckAsk {
    /// What the check is of.
    pub id: CheckId,
    /// The study.
    pub study: Value,
    /// Its scene.
    pub scene: Value,
    /// What is known of the files they name.
    pub facts: Facts,
}

/// What a check found, as it crosses back.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CheckSaid {
    /// What the check was of.
    pub id: CheckId,
    /// What it found.
    pub checked: Checked,
}

thread_local! {
    /// The worker's checker: it compiles the schemas once.
    static CHECKER: OnceCell<Checker> = const { OnceCell::new() };
}

/// The worker's answer ([`CheckSaid`] as JSON) to `ask` ([`CheckAsk`] as JSON); empty where that
/// does not read.
pub fn answer(ask: &[u8]) -> Vec<u8> {
    let Ok(ask) = serde_json::from_slice::<CheckAsk>(ask) else {
        return Vec::new();
    };
    let checked = CHECKER.with(|checker| {
        let checker = checker.get_or_init(Checker::new);
        checker.check(&ask.study, &ask.scene, &ask.facts)
    });
    serde_json::to_vec(&CheckSaid {
        id: ask.id,
        checked,
    })
    .unwrap_or_default()
}

/// Why a check is not the worker's.
enum Unchecked {
    /// The worker is gone: why.
    Gone(String),
    /// The question or the answer did not cross.
    Garbled,
}

/// What came of a check asked of the worker, with the study again where it is to be checked here.
type Asked = Result<Checked, (Unchecked, Box<Job>)>;

/// Checks in the page's worker, one at a time. Of a check overtaken by a newer one the answer is
/// let go. Where the worker is gone the page checks itself from then on, and says so.
pub struct WorkerChecks {
    ctx: egui::Context,
    worker: AskFn,
    running: Reads<(CheckId, Asked)>,
    waiting: Option<Job>,
    /// The checks of the page itself.
    here: ThreadChecks,
    gone: bool,
    word: Option<String>,
    /// How many the worker did.
    done: u64,
}

impl WorkerChecks {
    /// Checks in the worker that `worker` asks, which wake the window `ctx` when an answer is
    /// there.
    pub fn new(ctx: egui::Context, worker: AskFn) -> WorkerChecks {
        WorkerChecks {
            here: ThreadChecks::new(ctx.clone()),
            ctx,
            worker,
            running: Reads::default(),
            waiting: None,
            gone: false,
            word: None,
            done: 0,
        }
    }

    fn start(&mut self) {
        if self.running.in_flight() > 0 {
            return;
        }
        let Some(job) = self.waiting.take() else {
            return;
        };
        let (ctx, worker) = (self.ctx.clone(), self.worker);
        self.running.spawn(async move {
            let id = job.0;
            let asked = check_in(worker, job).await;
            ctx.request_repaint();
            (id, asked)
        });
    }

    /// Has the page itself check `job`.
    fn check_here(&mut self, (id, study, scene, facts): Job) {
        self.here.ask(id, study, scene, facts);
    }
}

async fn check_in(worker: AskFn, (id, study, scene, facts): Job) -> Asked {
    let ask = CheckAsk {
        id,
        study,
        scene,
        facts,
    };
    let answered = match serde_json::to_vec(&ask) {
        Ok(text) => worker(encode(&ToMesh::Check(text))).await,
        Err(_) => Ok(Vec::new()),
    };
    let why = match answered {
        Err(why) => Unchecked::Gone(why),
        Ok(bytes) => match said(&bytes) {
            Some(said) if said.id == id => return Ok(said.checked),
            _ => Unchecked::Garbled,
        },
    };
    Err((why, Box::new((ask.id, ask.study, ask.scene, ask.facts))))
}

fn said(bytes: &[u8]) -> Option<CheckSaid> {
    match decode(bytes) {
        Ok(FromMesh::Checked(text)) => serde_json::from_slice(&text).ok(),
        _ => None,
    }
}

impl Checks for WorkerChecks {
    fn ask(&mut self, id: CheckId, study: Value, scene: Value, facts: Facts) {
        let job = (id, study, scene, facts);
        if self.gone {
            return self.check_here(job);
        }
        self.waiting = Some(job);
        self.start();
    }

    fn take(&mut self) -> Option<(CheckId, Checked)> {
        for (id, asked) in self.running.take() {
            let overtaken = self.waiting.is_some();
            self.done += u64::from(asked.is_ok());
            match asked {
                Ok(checked) if !overtaken => return Some((id, checked)),
                Ok(_) => {}
                Err((why, job)) => {
                    if let Unchecked::Gone(why) = why {
                        self.gone = true;
                        self.word = Some(format!(
                            "The page checks the study itself, which may hold up typing: {why}."
                        ));
                    }
                    if !overtaken {
                        self.check_here(*job);
                    }
                }
            }
        }
        match self.waiting.take() {
            Some(job) if self.gone => self.check_here(job),
            job => {
                self.waiting = job;
                self.start();
            }
        }
        self.here.take()
    }

    fn word(&mut self) -> Option<String> {
        self.word.take()
    }

    fn by_worker(&self) -> Option<u64> {
        (!self.gone).then_some(self.done)
    }
}

//! What stands in a page for `running`: a page runs studies in its own engine alone, and none where
//! it was given nothing to run them with. It takes no run in, and meshes nothing.

use egui::{Context, Ui};

use super::StudioApp;
use super::build::Ask;
use super::page_runs::PagePart;
use crate::builder::Builder;
use crate::builder::run::BuilderRun;

/// The runs of the page.
#[derive(Default)]
pub(super) struct RunPart {
    pub(super) page: Option<PagePart>,
}

impl RunPart {
    pub(super) fn runs(&self) -> bool {
        self.page.is_some()
    }

    pub(super) fn state(&self) -> Result<(), String> {
        let none = || Err("Studies are not run here: run it with Studio on this machine.".into());
        self.page.as_ref().map_or_else(none, PagePart::state)
    }

    pub(super) fn panel(&mut self, ui: &mut Ui, builder: &mut Builder) -> Option<Ask> {
        self.page.as_mut()?.panel(ui, builder)
    }

    pub(super) fn idle(&self) -> bool {
        self.page.as_ref().is_none_or(PagePart::idle)
    }

    pub(super) fn height(&self) -> Option<f32> {
        self.page.as_ref().map(PagePart::height)
    }

    pub(super) fn goes(&self) -> bool {
        let run = self.page.as_ref().map(PagePart::run);
        run.is_some_and(BuilderRun::goes)
    }

    pub(super) fn meshes(&self) -> bool {
        false
    }

    pub(super) fn settled(&self) -> bool {
        self.page.as_ref().is_none_or(PagePart::settled)
    }

    pub(super) fn asks(&self) -> bool {
        false
    }
}

impl StudioApp {
    /// The run of the window, once the page can run studies: the one that goes, or the last.
    pub fn study_run(&self) -> Option<&BuilderRun> {
        self.running.page.as_ref().map(PagePart::run)
    }

    pub(super) fn follow_runs(&mut self, ctx: &Context) {
        self.follow_page_runs(ctx);
    }

    pub(super) fn ask_run(&mut self) {
        self.ask_page_run();
    }

    pub(super) fn stop_run(&mut self) {
        if let Some(page) = &mut self.running.page {
            page.stop();
        }
    }

    pub(super) fn saved_for_run(&mut self, _of: (u64, u64)) {}

    pub(super) fn drop_wish(&mut self) -> bool {
        let page = self.running.page.as_mut();
        page.is_some_and(PagePart::drop_wish)
    }

    pub(super) fn run_holds(&mut self) -> bool {
        false
    }

    pub(super) fn writes_hold(&mut self) -> bool {
        false
    }

    pub(super) fn awaits_writes(&self) -> bool {
        false
    }

    pub(super) fn closes_soon(&self) -> bool {
        false
    }
}

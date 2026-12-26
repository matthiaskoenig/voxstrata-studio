//! What stands in a page for `running`: a page runs studies in its own engine or on a server, and
//! none where it was given nothing to run them with. It takes no run in, meshes nothing and has no
//! service of the model editor.

use egui::{Context, Ui};

use super::StudioApp;
use super::build::Ask;
use super::page_runs::PagePart;
use super::run_store::Opens;
use super::server_runs::ServerPart;
use crate::builder::Builder;
use crate::builder::run::{BuilderRun, Target};

/// The runs of the page.
#[derive(Default)]
pub(super) struct RunPart {
    pub(super) page: Option<PagePart>,
    pub(super) server: ServerPart,
}

impl RunPart {
    pub(super) fn runs(&self) -> bool {
        self.page.is_some()
    }

    pub(super) fn state(&self) -> Result<(), String> {
        if self.server.chosen {
            return self.server.state();
        }
        let none = || Err("Studies are not run here: run it with Studio on this machine.".into());
        self.page.as_ref().map_or_else(none, PagePart::state)
    }

    pub(super) fn panel(&mut self, ui: &mut Ui, builder: &mut Builder) -> Option<Ask> {
        if self.server.chosen {
            let own = Target::Browser;
            return self.server.panel(ui, builder, own, |_, _| {});
        }
        self.page.as_mut()?.panel(ui, builder, &mut self.server)
    }

    pub(super) fn idle(&self) -> bool {
        match self.server.chosen {
            true => self.server.idle(),
            false => self.page.as_ref().is_none_or(PagePart::idle),
        }
    }

    pub(super) fn height(&self) -> Option<f32> {
        match self.server.chosen {
            true => Some(self.server.height()),
            false => self.page.as_ref().map(PagePart::height),
        }
    }

    pub(super) fn scrolls(&self) -> bool {
        self.page.is_some()
    }

    /// The run whose store is opened by its address: one on a server.
    pub(super) fn watched(&self) -> Option<&BuilderRun> {
        self.server.run()
    }

    pub(super) fn watched_mut(&mut self) -> Option<&mut BuilderRun> {
        self.server.run_mut()
    }

    pub(super) fn opens(&self) -> &Opens {
        &self.server.opens
    }

    pub(super) fn opens_mut(&mut self) -> &mut Opens {
        &mut self.server.opens
    }

    pub(super) fn goes(&self) -> bool {
        if self.server.chosen {
            return self.server.goes();
        }
        let run = self.page.as_ref().map(PagePart::run);
        run.is_some_and(BuilderRun::goes)
    }

    pub(super) fn meshes(&self) -> bool {
        false
    }

    pub(super) fn settled(&self) -> bool {
        self.server.settled() && self.page.as_ref().is_none_or(PagePart::settled)
    }

    pub(super) fn asks(&self) -> bool {
        self.server.asks()
    }
}

impl StudioApp {
    /// The run of the window, once the page can run studies: the one that goes, or the last.
    pub fn study_run(&self) -> Option<&BuilderRun> {
        match self.running.server.chosen {
            true => self.running.server.run(),
            false => self.running.page.as_ref().map(PagePart::run),
        }
    }

    pub(super) fn follow_runs(&mut self, ctx: &Context) {
        self.follow_server_runs(ctx);
        self.follow_page_runs(ctx);
    }

    pub(super) fn ask_run(&mut self) {
        match self.running.server.chosen {
            true => self.ask_server_run(),
            false => self.ask_page_run(),
        }
    }

    pub(super) fn stop_run(&mut self) {
        if self.running.server.chosen {
            self.running.server.stop();
        } else if let Some(page) = &mut self.running.page {
            page.stop();
        }
    }

    pub(super) fn saved_for_run(&mut self, _of: (u64, u64)) {}

    pub(super) fn drop_wish(&mut self) -> bool {
        let on_server = self.running.server.drop_wish();
        let page = self.running.page.as_mut();
        on_server || page.is_some_and(PagePart::drop_wish)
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

    pub(super) fn model_editor_bar(&mut self, _ui: &mut Ui) {}

    pub(super) fn service_holds(&mut self) -> bool {
        false
    }

    pub(super) fn service_stops(&self) -> bool {
        false
    }
}

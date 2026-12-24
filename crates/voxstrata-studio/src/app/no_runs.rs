//! What stands in a page for `running`: a page opens no study yet, and so runs none and takes
//! none in.

use egui::{Context, Ui};

use super::StudioApp;
use super::build::Ask;
use crate::builder::Builder;

/// Nothing.
#[derive(Default)]
pub(super) struct RunPart;

impl RunPart {
    pub(super) fn state(&self) -> Result<(), String> {
        Err("A page does not run studies yet: run it with Studio on this machine.".to_owned())
    }

    pub(super) fn panel(&mut self, _ui: &mut Ui, _builder: &mut Builder) -> Option<Ask> {
        None
    }

    pub(super) fn idle(&self) -> bool {
        true
    }

    pub(super) fn height(&self) -> f32 {
        0.0
    }

    pub(super) fn goes(&self) -> bool {
        false
    }

    pub(super) fn meshes(&self) -> bool {
        false
    }

    pub(super) fn settled(&self) -> bool {
        true
    }

    pub(super) fn asks(&self) -> bool {
        false
    }
}

impl StudioApp {
    pub(super) fn follow_runs(&mut self, _ctx: &Context) {}

    pub(super) fn saved_for_run(&mut self, _of: (u64, u64)) {}

    pub(super) fn drop_wish(&mut self) -> bool {
        false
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

//! What the window waits for and works on: the one place which knows it.

use super::{Studio, StudioApp, ViewState};
use crate::mesh::MeshJobs;

/// Something the store's window works on ([`Studio::work`]).
pub(super) struct Work {
    what: &'static str,
    /// Whether the window does not rest until it is done.
    waits: bool,
    /// Whether the window is drawn again for it at once.
    pub(super) frames: bool,
}

impl Work {
    /// Work the window is drawn again for until it is done.
    fn drawn(what: &'static str, on: bool) -> Work {
        Work {
            what,
            waits: on,
            frames: on,
        }
    }

    /// Work off the frame which wakes the window when it is done.
    fn waking(what: &'static str, on: bool) -> Work {
        Work {
            what,
            waits: on,
            frames: false,
        }
    }
}

impl StudioApp {
    /// What the window waits for now, whatever answers it: a thread, a worker, a server, the
    /// reader's choice of a folder. Each part of the window answers for what it has under way
    /// (its `settled`), and has its line here.
    fn waits(&self) -> Vec<&'static str> {
        let own = [
            ("a store opening", self.opening.is_some()),
            ("a run's store opening", self.run_opening()),
            ("a folder asked for", self.folders.in_flight() > 0),
            ("the server", self.server.as_ref().is_some_and(|v| v.busy())),
            // a study: opened, saved, its file asked for, its scene drawn
            ("a study's files or its picture", !self.build.settled()),
            // checked, its files looked at, its shapes, maps and mesh read
            (
                "the study worked out",
                self.builder.as_ref().is_some_and(|b| !b.settled()),
            ),
            // (a run or a mesh that goes is none of it: each may take hours)
            ("a run or a mesh asked for", !self.running.settled()),
            // a page's
            (
                "the draft",
                self.page.as_ref().is_some_and(|page| !page.settled()),
            ),
        ];
        let mut waits: Vec<_> = own.iter().filter(|(_, on)| *on).map(|(w, _)| *w).collect();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let machine = [
                ("the settings", !self.settings.settled()),
                ("the recent studies", !self.recent.settled()),
                ("an archive taken in", !self.taking_in.settled()),
                ("the model editor's service", !self.model_editor.settled()),
            ];
            waits.extend(machine.iter().filter(|(_, on)| *on).map(|(w, _)| *w));
        }
        if let Some(s) = &self.studio {
            waits.extend(s.work().iter().filter(|w| w.waits).map(|w| w.what));
        }
        waits
    }

    /// Whether the window waits for nothing: all it asked for arrived and was drawn, and nothing
    /// moves (for tests and screenshots).
    pub fn settled(&self) -> bool {
        self.waits().is_empty()
    }

    /// What keeps the window from settling, for a test that waited too long.
    pub fn unsettled(&self) -> String {
        let waits = self.waits().join(", ");
        let Some(s) = &self.studio else {
            let checked = self.builder.as_ref().is_none_or(|b| b.errors().is_some());
            return format!("no store open; waits for [{waits}]; a study checked {checked}");
        };
        format!(
            "waits for [{waits}]; requests {}, opening {:?}, {}, atlas {}/{}, points ({}), \
             lumen reads {}, samples {}, adapter {}",
            s.requests,
            s.opening,
            s.stage.report(),
            s.stage.atlas_used(),
            s.stage.atlas_slots(),
            s.points.report(),
            s.lumen_reads.in_flight(),
            s.samples.pending(),
            s.adapter,
        )
    }
}

impl Studio {
    /// All that can keep the store's window from resting: the one place which knows it, for the
    /// tests and screenshots which wait for it and for the frames drawn meanwhile. Whatever is
    /// asked for off the frame has its line here.
    pub(super) fn work(&self) -> [Work; 20] {
        let mesh = self.mesh_jobs.as_ref();
        [
            // drawn again until it is done
            Work::drawn("bricks", self.requests > 0),
            Work::drawn("the panels", !self.stage.settled()),
            Work::drawn("the time playing", self.playback.playing),
            Work::drawn(
                "a view spinning",
                self.views.iter().any(ViewState::spinning),
            ),
            Work::drawn("surfaces", self.iso_jobs.busy()),
            Work::drawn("points", self.points.busy()),
            Work::drawn("the lumen", self.lumen_reads.in_flight() > 0),
            Work::drawn("samples", self.samples.pending() > 0),
            Work::drawn("the flow", self.flow.busy()),
            Work::drawn("totals", self.totals.busy()),
            Work::drawn("the record", self.record.busy()),
            Work::drawn("the store read again", self.refresh.busy()),
            // these wake the window when they are done
            Work::waking("a variable opening", !self.opening.is_empty()),
            Work::waking("an input read", self.input_reads.in_flight() > 0),
            Work::waking("an export", self.exports.in_flight() > 0),
            Work::waking("a geometry opening", self.geometry_adding > 0),
            Work::waking("a slide opening", self.slide_adding > 0),
            Work {
                what: "the mesh",
                waits: mesh.is_some_and(MeshJobs::busy),
                frames: mesh.is_some_and(MeshJobs::needs_frame),
            },
            Work {
                what: "the mesh's pieces drawn",
                waits: !self.presenter.mesh_settled(),
                frames: self.presenter.mesh_needs_frame(),
            },
            // (a view held still by the pointer rests, and is drawn as it is held)
            Work {
                what: "a view moved",
                waits: false,
                frames: self.views.iter().any(|v| v.moving),
            },
        ]
    }
}

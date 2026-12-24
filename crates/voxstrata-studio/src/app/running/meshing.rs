//! The mesh of the scene built on this machine: when "Build the mesh" is on, what happens from the
//! click to the mesh in the view, and the meshes kept in the folder of runs.
//!
//! What is meshed is what has the key: the scene, its files as they were hashed, and the simulator
//! that is found. A click waits until the scene is checked and hashed. Before what is made gets the
//! name of the key, the thread of the build looks at all that again (`mesh_store::check`).

use std::path::PathBuf;
use std::sync::Arc;

use egui::{RichText, Ui};
use voxstrata_compute::mesh::{self, MESHES, MeshRun};
use voxstrata_compute::process::Wake;
use voxstrata_ui::widgets::form::line_under;
use voxstrata_ui::widgets::{ToastKind, off_because};
use voxstrata_ui::{icons, theme_in};

use super::{Off, RunPart};
use crate::about::format_bytes;
use crate::app::StudioApp;
use crate::app::build::Question;
use crate::builder::mesh::{MESHER, MeshState, Mesher};
use crate::builder::mesh_build::{BuiltOf, MeshBuild};
use crate::builder::mesh_store::{check, folder, open};
use crate::builder::mesh_view::MeshView;
use crate::builder::{Builder, named};
use crate::reads::Reads;

/// What is said where a second mesh is asked for.
const ONE_AT_A_TIME: &str = "A mesh is being built already. Stop it, or wait for its end.";

/// How far a click on "Build the mesh" is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MeshWish {
    /// The scene is being checked and hashed.
    Asked,
    /// The user is asked for the folder of runs, by a question and then by the system's dialog.
    Runs { picking: bool },
}

/// The meshes of the window.
#[derive(Default)]
pub(super) struct Meshing {
    pub(super) build: MeshBuild,
    /// The document a mesh was asked for, and how far that is.
    pub(super) wish: Option<(u64, MeshWish)>,
    /// Why the button is off as the window shows it. It stays through the moment a check takes.
    off: Option<Off>,
    /// The mesh that was built, being read.
    reading: Reads<Result<MeshView, String>>,
    pub(super) kept: Kept,
}

impl Meshing {
    /// Whether nothing is asked for or read. A build that goes does not count.
    pub(super) fn settled(&self) -> bool {
        self.wish.is_none() && self.reading.in_flight() == 0 && self.kept.settled()
    }

    /// Whether a question waits for its answer.
    pub(super) fn asks(&self) -> bool {
        self.kept.asks || matches!(self.wish, Some((_, MeshWish::Runs { picking: false })))
    }

    /// Whether the button is on; else why not.
    pub(super) fn state(&self) -> Result<(), String> {
        if self.wish.is_some() {
            return Err("The mesh is built in a moment: the scene is checked first.".into());
        }
        self.off.as_ref().map_or(Ok(()), |off| Err(off.why.clone()))
    }
}

impl RunPart {
    /// Why no mesh of the scene is built now; none: it is, with the simulator that is found.
    fn mesh_off_now(&self, builder: &Builder) -> Option<Off> {
        let off = |why: String| Some(Off { why, waits: false });
        let waits = |why: &str| {
            let why = why.to_owned();
            Some(Off { why, waits: true })
        };
        if !builder.has_mesh() {
            return off("A scene of this kind has no mesh to build.".into());
        }
        if self.mesh.build.goes() {
            return off(ONE_AT_A_TIME.into());
        }
        if builder.doc.read_only() {
            return off(format!(
                "This version of Studio does not know {}, and does not mesh what it cannot check. \
                 Open the study with a newer version.",
                named(&builder.doc, builder.doc.unknown())
            ));
        }
        if builder.current().is_none() {
            return waits("The scene is being checked.");
        }
        if let Some(error) = builder.first_scene_error() {
            return off(error);
        }
        if self.mesh.kept.removing.in_flight() > 0 {
            return waits("The meshes kept are being removed.");
        }
        // (without its version the scene has no key)
        match &self.simulator.found {
            None => return waits("Studio looks for the simulator."),
            Some(Err(why)) => {
                return off(format!("{why} Name the simulator in the Settings."));
            }
            Some(Ok(_)) => {}
        }
        if !builder.mesh_is_looked_at() {
            return waits("Studio looks at the files of the scene.");
        }
        match builder.mesh_state() {
            MeshState::Looking => waits("Studio looks at the files of the scene."),
            MeshState::Reading => waits("The mesh of the scene is being read."),
            MeshState::Not(why) => off(why),
            MeshState::Built { kept: true, .. } => off("The mesh of this scene is built.".into()),
            MeshState::Built { .. } | MeshState::None | MeshState::Old => None,
        }
    }

    /// Draws the mesh of the scene in the panel; what its button asks.
    pub(super) fn mesh_panel(
        &mut self,
        ui: &mut Ui,
        builder: &Builder,
    ) -> Option<crate::builder::mesh_build::MeshAsk> {
        if !self.mesh.build.is_shown(builder) {
            return None;
        }
        let on = self.mesh.state();
        self.mesh.build.show(ui, builder, &on)
    }
}

impl StudioApp {
    /// Builds the mesh of the scene as it is now, once that is checked.
    pub fn build_mesh(&mut self) {
        let ctx = self.base.ctx.clone();
        let closes = self.closes_soon();
        let Some(builder) = &mut self.builder else {
            return;
        };
        if self.running.mesh.build.goes() {
            return self.note(&ctx, ToastKind::Error, ONE_AT_A_TIME.to_owned());
        }
        if self.running.mesh.wish.is_some() || closes {
            return;
        }
        // (a file may have changed with the window in front)
        builder.look_for_mesh();
        self.running.mesh.wish = Some((builder.document(), MeshWish::Asked));
        ctx.request_repaint();
    }

    /// Stops the build of a mesh.
    pub(in crate::app) fn stop_mesh(&mut self) {
        self.running.mesh.build.stop();
        self.base.ctx.request_repaint();
    }

    pub(super) fn no_mesh(&mut self, ctx: &egui::Context, why: &str) {
        self.running.mesh.wish = None;
        self.note(
            ctx,
            ToastKind::Error,
            format!("The mesh is not built. {why}"),
        );
    }

    /// Follows the build and a click for one, whether the window is drawn or not.
    pub(super) fn follow_meshing(&mut self, ctx: &egui::Context) {
        let env = self.settings.environment();
        let by = self.running.simulator.found.as_ref().map(|found| {
            let named = env(MESHER).map(|named| named.to_string_lossy().into_owned());
            found.as_ref().map_err(Clone::clone).map(|found| Mesher {
                version: found.version.clone(),
                named,
            })
        });
        if let Some(builder) = &mut self.builder {
            builder.mesh_with(by);
            if !builder.mesh_is_looked_at() {
                ctx.request_repaint();
            }
        }
        match self.running.mesh.build.follow() {
            Some(true) => self.read_built(ctx),
            // (the simulator may be another one by now, which made it fail)
            Some(false) => self.running.simulator.anew = true,
            None => {}
        }
        let part = &mut self.running.mesh;
        let mut read = part.reading.take();
        let panics = part.reading.panics().into_iter();
        read.extend(panics.map(|why| Err(format!("Studio failed while it read the mesh: {why}."))));
        for read in read {
            let of = part.build.of.clone();
            let open = self.builder.as_mut();
            let is_of = open.as_ref().is_some_and(|b| part.build.is_of(b));
            part.build.read(match (read, of, open) {
                (Ok(mesh), Some(of), Some(builder)) if is_of => {
                    builder.mesh_made(of.key, of.of.by, mesh);
                    Ok(())
                }
                (read, _, builder) => {
                    // (whatever study is open may have use for it: it may not have its key yet)
                    if let Some(builder) = builder {
                        builder.look_for_mesh();
                    }
                    read.map(|_| ())
                }
            });
            part.kept.due = true;
        }
        self.follow_meshes_kept(ctx);
        let part = &mut self.running.mesh;
        if let Some(builder) = &mut self.builder {
            builder.mesh_is_built(part.build.goes() && part.build.is_of(builder));
        }
        self.follow_mesh_wish(ctx);
        if let Some(builder) = &self.builder {
            let off = self.running.mesh_off_now(builder);
            // (as with Run, the button does not blink with every key)
            if !off.as_ref().is_some_and(|off| off.waits)
                || builder.checking()
                || !builder.mesh_is_looked_at()
                || self.running.simulator.found.is_none()
            {
                self.running.mesh.off = off;
            }
        }
    }

    /// Follows what the settings say of the meshes kept, which they do without a study too.
    pub(super) fn follow_meshes_kept(&mut self, ctx: &egui::Context) {
        let of = (self.settings().runs.clone(), self.settings.shown());
        let kept = &mut self.running.mesh.kept;
        kept.follow(ctx, of, self.builder.as_mut());
    }

    /// Reads the mesh that was made just now.
    fn read_built(&mut self, ctx: &egui::Context) {
        let part = &mut self.running.mesh;
        let Some(dir) = part.build.dir.clone() else {
            return;
        };
        let ctx = ctx.clone();
        part.reading.spawn(async move {
            let gone =
                || "The mesh was removed as soon as it was built. Build it again.".to_owned();
            let read = open(&dir).await.and_then(|mesh| mesh.ok_or_else(gone));
            ctx.request_repaint();
            read
        });
    }

    /// Goes on with a click for a mesh as far as it goes now.
    fn follow_mesh_wish(&mut self, ctx: &egui::Context) {
        let Some((document, wish)) = self.running.mesh.wish else {
            return;
        };
        let Some(builder) = self.builder.as_ref().filter(|b| b.document() == document) else {
            self.running.mesh.wish = None;
            return;
        };
        if wish != MeshWish::Asked || self.settings.shown() {
            return;
        }
        // (it may be another one than it was, with another version)
        let simulator = &self.running.simulator;
        if simulator.anew || simulator.reads.in_flight() > 0 {
            return;
        }
        match self.running.mesh_off_now(builder) {
            Some(off) if off.waits => return,
            Some(off) => return self.no_mesh(ctx, &off.why),
            None => {}
        }
        let Some(runs) = self.settings().runs.clone() else {
            self.running.mesh.wish = Some((document, MeshWish::Runs { picking: false }));
            return;
        };
        let (key, scene) = (builder.mesh_key(), builder.scene_to_mesh());
        let (Some((key, of)), Some(Ok(simulator))) = (key, &self.running.simulator.found) else {
            return;
        };
        let scene = match scene {
            Ok(scene) => scene,
            Err(why) => return self.no_mesh(ctx, &why.to_string()),
        };
        let wake: Wake = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        let of = BuiltOf {
            document,
            name: builder.name(),
            key,
            of,
        };
        let dir = folder(&runs, &of.key);
        let check = check(
            of.key.clone(),
            of.of.clone(),
            simulator.path.clone(),
            self.settings.environment(),
        );
        let run = MeshRun::start(simulator.path.clone(), scene, dir.clone(), check, wake);
        let part = &mut self.running.mesh;
        part.wish = None;
        part.build.start(run, of, dir);
        // (its panel is where it is stopped)
        if let Some(builder) = &mut self.builder {
            builder.outline_shown = true;
        }
        ctx.request_repaint();
    }

    // --- the meshes kept ------------------------------------------------------------------------

    /// Asks whether the meshes kept are removed, over the settings.
    pub(in crate::app) fn ask_remove_meshes(&mut self, ctx: &egui::Context) {
        let goes = self.running.mesh.build.goes();
        let kept = &mut self.running.mesh.kept;
        if !kept.asks {
            return;
        }
        let (Some(runs), false) = (kept.of.clone(), goes) else {
            kept.asks = false;
            return;
        };
        let question = Question {
            id: "remove-meshes",
            title: "Remove the meshes kept?".into(),
            body: vec![format!(
                "{} in {}. Runs and their results stay. A scene is meshed again when you ask for it.",
                kept.says().unwrap_or_default(),
                runs.join(MESHES).display()
            )],
            buttons: &["Remove", "Cancel"],
            focus: 1,
        };
        match question.ask(ctx) {
            None => {}
            Some(0) => {
                kept.asks = false;
                kept.failed = None;
                let ctx = ctx.clone();
                kept.removing.spawn(async move {
                    let removed = mesh::remove_kept(&runs);
                    ctx.request_repaint();
                    removed
                });
            }
            Some(_) => kept.asks = false,
        }
    }
}

/// How many meshes are kept and their bytes, or why nobody knows.
type Count = Result<(usize, u64), String>;

/// The meshes kept in the folder of runs, as the settings show them.
#[derive(Default)]
pub(in crate::app) struct Kept {
    /// The folder of runs that was looked at.
    of: Option<PathBuf>,
    /// Whether it is to be looked at again.
    due: bool,
    /// How many there are, and their bytes.
    known: Option<Count>,
    counting: Reads<(PathBuf, Count)>,
    removing: Reads<Result<usize, String>>,
    /// Whether the user is asked.
    asks: bool,
    /// Why they were not removed.
    failed: Option<String>,
}

impl Kept {
    fn settled(&self) -> bool {
        self.counting.in_flight() == 0 && self.removing.in_flight() == 0
    }

    /// Looks again as the settings open.
    pub(in crate::app) fn look(&mut self) {
        self.due = true;
        self.failed = None;
    }

    /// Takes the answers that are there, and looks at the folder `runs` where that is due and the
    /// settings are `shown`.
    fn follow(
        &mut self,
        ctx: &egui::Context,
        (runs, shown): (Option<PathBuf>, bool),
        builder: Option<&mut Builder>,
    ) {
        let mut removed = self.removing.take();
        let panics = self.removing.panics().into_iter();
        removed
            .extend(panics.map(|why| Err(format!("Studio failed while it removed them: {why}."))));
        if let Some(removed) = removed.pop() {
            self.failed = removed.err();
            self.due = true;
            if let Some(builder) = builder {
                builder.look_for_mesh();
            }
        }
        for (of, known) in self.counting.take() {
            if self.of.as_ref() == Some(&of) {
                self.known = Some(known);
            }
        }
        if let Some(why) = self.counting.panics().pop() {
            self.known = Some(Err(format!("Studio failed while it looked: {why}.")));
        }
        if self.of != runs {
            self.of = runs;
            self.known = None;
            self.failed = None;
            self.due = true;
        }
        if shown
            && self.due
            && self.counting.in_flight() == 0
            && self.removing.in_flight() == 0
            && let Some(of) = self.of.clone()
        {
            self.due = false;
            let ctx = ctx.clone();
            self.counting.spawn(async move {
                let known = mesh::kept(&of);
                let store = of.join(MESHES);
                let known = known.map_err(|e| format!("{} cannot be read: {e}.", store.display()));
                ctx.request_repaint();
                (of, known)
            });
        }
    }

    /// What is kept, in words; none before it is known.
    fn says(&self) -> Option<String> {
        Some(match self.known.as_ref()? {
            Err(why) => why.clone(),
            Ok((0, 0)) => "No mesh is kept".to_owned(),
            Ok((0, bytes)) => format!("Remains of builds, {}", format_bytes(*bytes)),
            Ok((1, bytes)) => format!("1 mesh, {}", format_bytes(*bytes)),
            Ok((n, bytes)) => format!("{n} meshes, {}", format_bytes(*bytes)),
        })
    }

    /// Whether there is a folder of runs to say this of.
    pub(in crate::app) fn is_shown(&self) -> bool {
        self.of.is_some()
    }

    /// Draws what is kept and the button that removes it, which is off while one is `building`.
    pub(in crate::app) fn show(&mut self, ui: &mut Ui, building: bool) {
        let p = theme_in(ui).palette;
        let removing = self.removing.in_flight() > 0;
        let says = match (removing, self.says()) {
            (true, _) => "Removing the meshes\u{2026}".to_owned(),
            (_, Some(says)) => says,
            (_, None) => "Looking for meshes\u{2026}".to_owned(),
        };
        let off = match &self.known {
            _ if building => Some("A mesh is being built. Stop it, or wait for its end."),
            _ if removing => Some("They are being removed."),
            None => Some("Studio looks for them."),
            Some(Ok((0, 0))) => Some("There are none."),
            Some(Err(_)) => Some("The folder cannot be read."),
            Some(Ok(_)) => None,
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let button = egui::Button::new("Remove the meshes kept");
            let button = ui.add_enabled(off.is_none(), button);
            let button = match off {
                Some(why) => off_because(button, why),
                None => button,
            };
            self.asks |= button.clicked();
            ui.add(egui::Label::new(RichText::new(says).color(p.muted)).truncate());
        });
        if let Some(why) = &self.failed {
            line_under(ui, (icons::WARNING_CIRCLE, p.error), why, p.error);
        }
    }
}

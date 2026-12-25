//! The build of a mesh in the window: what is known of it, and its part of the panel under the
//! outline. What starts and stops it is in `app/running/meshing.rs`.

use std::collections::VecDeque;
use std::path::PathBuf;

use egui::{Color32, RichText, Role, Ui, WidgetInfo};
use voxstrata_compute::mesh::{MeshEvent, MeshRun};
use voxstrata_ui::widgets::form::line_under;
use voxstrata_ui::widgets::{off_because, section};
use voxstrata_ui::{icons, theme_in};

use super::Builder;
use super::log::{LOG_SHOWN, LogHeight, keep_line, log_ui};
use super::mesh::{KeyOf, MeshState};
use super::run::took;

/// How far a build is.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum Built {
    /// None was started.
    #[default]
    Idle,
    /// The mesher works.
    Building,
    /// It is being stopped.
    Stopping,
    /// The mesh is made, and is being read.
    Reading,
    /// The mesh is there, after so many seconds.
    Made(f64),
    Stopped,
    /// There is none: why, in sentences.
    Failed(String),
}

/// What a mesh is built of.
#[derive(Clone)]
pub(crate) struct BuiltOf {
    /// The number of the document.
    pub(crate) document: u64,
    /// What the study is called.
    pub(crate) name: String,
    /// The key of the mesh, and what that was worked out of.
    pub(crate) key: String,
    pub(crate) of: KeyOf,
}

/// The build of a mesh, one at a time. The last one stays to be read until the next is started.
#[derive(Default)]
pub(crate) struct MeshBuild {
    pub(crate) state: Built,
    pub(crate) of: Option<BuiltOf>,
    /// The folder the mesh is kept in.
    pub(crate) dir: Option<PathBuf>,
    run: Option<MeshRun>,
    since: Option<web_time::Instant>,
    log: VecDeque<String>,
    /// The number of the build among those of the window.
    number: u64,
    /// How long the longest line of the log drawn so far is, points.
    widest: f32,
}

/// What is asked in the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MeshAsk {
    Build,
    Stop,
}

impl MeshBuild {
    /// Whether one goes: the next one waits for its end, and so does the window to close.
    pub(crate) fn goes(&self) -> bool {
        matches!(
            self.state,
            Built::Building | Built::Stopping | Built::Reading
        )
    }

    /// Takes `run`, which builds the mesh of `of` in the folder `dir`. None goes.
    pub(crate) fn start(&mut self, run: MeshRun, of: BuiltOf, dir: PathBuf) {
        *self = MeshBuild {
            state: Built::Building,
            of: Some(of),
            dir: Some(dir),
            run: Some(run),
            since: Some(web_time::Instant::now()),
            number: self.number + 1,
            ..MeshBuild::default()
        };
    }

    /// Stops it, where it is not made yet.
    pub(crate) fn stop(&mut self) {
        if self.state == Built::Building
            && let Some(run) = &self.run
        {
            run.stop();
            self.state = Built::Stopping;
        }
    }

    /// Whether it is of the study in `builder`: of that document, or of the scene it has, as where
    /// the study was opened again meanwhile.
    pub(crate) fn is_of(&self, builder: &Builder) -> bool {
        self.of
            .as_ref()
            .is_some_and(|of| of.document == builder.document() || builder.mesh_has_key(&of.key))
    }

    /// Takes what it told; its end, where that came just now: whether there is a mesh to be read.
    pub(crate) fn follow(&mut self) -> Option<bool> {
        let events = self.run.as_ref().map(MeshRun::take).unwrap_or_default();
        let mut ended = None;
        for event in events {
            match event {
                MeshEvent::Log(line) => keep_line(&mut self.log, line),
                MeshEvent::Made(_) => {
                    self.state = Built::Reading;
                    ended = Some(true);
                }
                MeshEvent::Stopped => {
                    self.state = Built::Stopped;
                    ended = Some(false);
                }
                MeshEvent::Failed(why) => {
                    self.state = Built::Failed(why);
                    ended = Some(false);
                }
            }
        }
        ended
    }

    /// Notes that the mesh is read, or why it is not.
    pub(crate) fn read(&mut self, read: Result<(), String>) {
        let took = self
            .since
            .map_or(0.0, |since| since.elapsed().as_secs_f64());
        self.state = match read {
            Ok(()) => Built::Made(took),
            Err(why) => Built::Failed(why),
        };
    }

    /// Whether the panel says something of it while `builder` is open: always while it goes, and
    /// then of the study it was for.
    fn is_told(&self, builder: &Builder) -> bool {
        let of = self.of.as_ref().map(|of| of.document);
        self.goes() || of == Some(builder.document())
    }

    /// Whether there is anything to draw with `builder` open.
    pub(crate) fn is_shown(&self, builder: &Builder) -> bool {
        builder.has_mesh() || self.goes()
    }

    /// The state of the mesh of `builder` in words, with the icon and the colour of it.
    fn word(&self, ui: &Ui, builder: &Builder) -> (&'static str, Color32, String) {
        let p = theme_in(ui).palette;
        let going = |word: &str| (icons::CIRCLE_NOTCH, p.accent, word.to_owned());
        let quiet = |word: &str| (icons::CIRCLE_DASHED, p.muted, word.to_owned());
        match &self.state {
            Built::Building => return going("Building the mesh\u{2026}"),
            Built::Stopping => return going("Stopping\u{2026}"),
            Built::Reading => return going("Reading the mesh\u{2026}"),
            _ => {}
        }
        let state = builder.mesh_state();
        // (one that is drawn still, and no longer kept, does not hide that a new one failed)
        let ended = matches!(self.state, Built::Failed(_) | Built::Stopped);
        let hides = matches!(state, MeshState::Built { kept: true, .. });
        if matches!(state, MeshState::Built { .. }) && (hides || !(ended && self.is_told(builder)))
        {
            return (icons::CHECK_CIRCLE, p.success, "Built".to_owned());
        }
        if self.is_told(builder) {
            match &self.state {
                Built::Failed(_) => {
                    return (icons::WARNING_CIRCLE, p.error, "Failed".to_owned());
                }
                Built::Stopped => return (icons::STOP_CIRCLE, p.muted, "Stopped".to_owned()),
                _ => {}
            }
        }
        match state {
            MeshState::Looking => quiet("Looking for the mesh\u{2026}"),
            MeshState::Reading => going("Reading the mesh\u{2026}"),
            MeshState::Old => (icons::WARNING, p.warning, "Out of date".to_owned()),
            _ => quiet("Not built yet"),
        }
    }

    /// Draws what is known of the mesh of `builder`; what its button asks. `on`: whether a mesh can
    /// be built, else why not; `scrolls`: whether what is around it does, so that it takes the height
    /// it needs.
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        builder: &Builder,
        on: &Result<(), String>,
        scrolls: bool,
    ) -> Option<MeshAsk> {
        let t = theme_in(ui);
        let p = t.palette;
        section(ui, "Mesh");
        ui.add_space(2.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        let (icon, color, word) = self.word(ui, builder);
        let goes = self.goes();
        let mut ask = None;
        ui.horizontal(|ui| {
            ui.set_min_height(t.sizes.control);
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(icon).color(color).size(14.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.state == Built::Reading {
                    // (there is nothing to stop any more)
                } else if goes {
                    let on = self.state == Built::Building;
                    let label = format!("{}  Stop", icons::STOP);
                    let button = ui.add_enabled(on, egui::Button::new(label));
                    button.widget_info(|| WidgetInfo::labeled(Role::Button, on, "Stop"));
                    ask = button.clicked().then_some(MeshAsk::Stop);
                } else {
                    let button = ui.add_enabled(on.is_ok(), egui::Button::new("Build the mesh"));
                    let button = match on {
                        Ok(()) => button.on_hover_text("Build it with the simulator, and keep it"),
                        Err(why) => off_because(button, why),
                    };
                    ask = button.clicked().then_some(MeshAsk::Build);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(word).truncate());
                });
            });
        });
        let state = builder.mesh_state();
        let note = |ui: &mut Ui, word: &str| line_under(ui, (icons::INFO, p.muted), word, p.muted);
        let built = matches!(state, MeshState::Built { .. });
        let kept = matches!(state, MeshState::Built { kept: true, .. });
        let of = self.of.as_ref().filter(|_| self.is_told(builder));
        let is_of_now = of.is_some_and(|of| builder.mesh_has_key(&of.key));
        if let (MeshState::Built { what, .. }, false) = (&state, goes) {
            match &self.state {
                // (what is done at once needs no word on that)
                Built::Made(seconds) if is_of_now && *seconds >= 1.0 => {
                    note(ui, &format!("{what}, built in {}", took(*seconds)));
                }
                _ => note(ui, what),
            }
        }
        if let (MeshState::Built { kept: false, .. }, false) = (&state, goes) {
            note(ui, "It is not kept any more: build it again to keep it.");
        }
        let told = self.is_told(builder);
        match &self.state {
            Built::Failed(why) if told && !kept => {
                line_under(ui, (icons::WARNING_CIRCLE, p.error), why, p.text);
            }
            _ if !goes && !built => {
                if let Some(why) = builder.mesh_refused() {
                    let why = format!("{why} Build it again.");
                    line_under(ui, (icons::WARNING, p.warning), &why, p.text);
                }
            }
            _ => {}
        }
        if let (Some(of), true) = (of, goes) {
            if !self.is_of(builder) {
                note(
                    ui,
                    &format!("The mesh is of {}, which is not open now.", of.name),
                );
            } else if !is_of_now {
                note(
                    ui,
                    "The mesh is of the scene as it was when the build began.",
                );
            }
        }
        // (that of a mesh of an earlier scene says nothing of this one)
        let logged = goes || (told && (is_of_now || !matches!(self.state, Built::Made(_))));
        if logged && !self.log.is_empty() {
            ui.add_space(4.0);
            let id = ("mesh-log", self.number);
            let name = "Log of the mesh";
            let most = match scrolls {
                true => LogHeight::Scrolled(LOG_SHOWN),
                false => LogHeight::AtMost(LOG_SHOWN),
            };
            ui.scope(|ui| log_ui(ui, &self.log, &mut self.widest, id, name, most));
        }
        ui.add_space(8.0);
        ask
    }
}

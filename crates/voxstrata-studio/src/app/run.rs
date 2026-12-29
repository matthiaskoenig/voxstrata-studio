//! The page of a run in the browser (`?scene=`): the run panel ([`RunPanel`]) where the store's
//! data panel is, beside the view; before the run's store opens, the window's frame around an
//! empty view. The run's store opens at its mesh, in the view of the page's link (the first
//! run), of the view shown (a later run of the same scene) or of its scene alone; Studio then
//! follows it as the output times come ([`crate::refresh`]).

use std::sync::mpsc;

use egui::{Frame, Panel, RichText, Ui};
use voxstrata_doc::{BrowserRun, Document};
use voxstrata_ui::widgets::{ToastKind, icon_button, section};
use voxstrata_ui::{icons, text, theme, theme_in, weight};

use super::link::PageLink;
use super::{Base, NARROW, Studio, StudioApp, editor_pane, empty_state};
use crate::dataset::Dataset;
use crate::run_panel::{Phase, RunAction, RunPanel, Scene, clause};

/// The width of the run panel beside the view.
const PANEL_WIDTH: f32 = 272.0;

/// The height of the narrow window's bar of Run, Stop and the progress.
const BAR_HEIGHT: f32 = 44.0;

/// A run's store on its way: the run, its scene, and the dataset.
type Opening = (u32, Scene, mpsc::Receiver<Result<Dataset, String>>);

/// The page's run: its panel, and the store of its run shown.
pub(super) struct RunPage {
    pub(super) panel: RunPanel,
    /// The link the page was opened with, for the view of the first run's store.
    link: Option<PageLink>,
    /// The run's store on its way.
    opening: Option<Opening>,
    /// The run whose store is shown, and its scene.
    shown: Option<(u32, Scene)>,
    /// Whether the inputs are open in a narrow window.
    narrow_open: bool,
    /// Where the time bar is held for the run's store before it opens.
    pub(super) timeline: egui::Rect,
}

/// The page owns the stores of its runs it opened ([`crate::live_voxels::set`]): it lets
/// each go as another run's takes its place, and every one it holds as it is let go itself
/// (the window closed, the element taken out). Runs of other pages (elements) are theirs.
impl Drop for RunPage {
    fn drop(&mut self) {
        if let Some((run, _)) = self.shown {
            crate::live_voxels::release(run);
        }
        if let Some((run, ..)) = &self.opening {
            crate::live_voxels::release(*run);
        }
    }
}

impl RunPage {
    /// What the page's run asks for, as a link names it.
    fn browser_run(&self) -> BrowserRun {
        self.panel.browser_run()
    }

    /// The document of the page's link while no store is open: the link's view, its run the
    /// panel's.
    pub(super) fn document(&self) -> Document {
        let mut d = self
            .link
            .as_ref()
            .map_or_else(|| Document::new(None), |l| l.view.clone());
        d.run = self.browser_run();
        d
    }

    /// Keep `link`, whose view the first run's store opens in.
    pub(super) fn keep_link(&mut self, link: PageLink) {
        self.link = Some(link);
    }

    /// The panel and, in a narrow window, its bar: beside the view (or over it, narrow and
    /// open); under the panel the variables of the run's store, where it is open.
    fn side(&mut self, ui: &mut Ui, narrow: bool, open: bool, studio: Option<&mut Studio>) {
        let p = theme(ui.ctx()).palette;
        if narrow {
            Panel::top("run-bar")
                .exact_size(BAR_HEIGHT)
                .frame(
                    Frame::new()
                        .fill(p.panel)
                        .inner_margin(egui::Margin::symmetric(12, 0)),
                )
                .show(ui, |ui| self.panel.bar_ui(ui));
        }
        if !open {
            return;
        }
        let width = if narrow {
            (ui.ctx().content_rect().width() - 24.0).min(PANEL_WIDTH)
        } else {
            PANEL_WIDTH
        };
        Panel::left("run-panel")
            .resizable(false)
            .exact_size(width)
            .frame(Frame::new().fill(p.panel).inner_margin(12))
            .show(ui, |ui| {
                let pinned = self.panel.pins_actions();
                if pinned {
                    // the actions in view under the inputs, which scroll
                    let whole = ui.max_rect();
                    Panel::bottom("run-actions")
                        .frame(Frame::new().fill(p.panel).inner_margin(egui::Margin {
                            top: 10,
                            ..Default::default()
                        }))
                        .show_separator_line(true)
                        .show(ui, |ui| {
                            // as wide as the inputs, which leave their scroll bar's room
                            Frame::new()
                                .inner_margin(egui::Margin {
                                    right: 10,
                                    ..Default::default()
                                })
                                .show(ui, |ui| self.panel.actions_ui(ui));
                        });
                    self.panel.hold_place(whole);
                }
                // a heading the edge would leave without what follows it: the inputs end above
                // it (where the headings lay in the content in the last frame)
                let kept = ui.scope_id().with("run-inputs-headings");
                let (tops, offset): (Vec<[f32; 2]>, f32) =
                    ui.ctx().data(|d| d.get_temp(kept)).unwrap_or_default();
                let bottom = offset + ui.available_height();
                // the variables' list, last in the inputs, ends on a whole row with how many
                // follow said under it
                let kept_rows = ui.scope_id().with("run-variables-rows");
                let rows: Vec<[f32; 2]> =
                    ui.ctx().data(|d| d.get_temp(kept_rows)).unwrap_or_default();
                let list_end = voxstrata_ui::widgets::list_end(&rows, bottom);
                let cut = tops
                    .iter()
                    .filter(|[top, under]| {
                        *top > offset + KEEP_ABOVE && *top < bottom && *under + KEEP_UNDER > bottom
                    })
                    .map(|[top, _]| *top)
                    .fold(f32::INFINITY, f32::min)
                    .min(list_end.map_or(f32::INFINITY, |(end, _)| end + 2.0));
                // (the scroll bar in view without the pointer over the inputs: where they end
                // between two rows, it alone says that there are more)
                ui.spacing_mut().scroll.dormant_handle_opacity = 0.6;
                let before = voxstrata_ui::widgets::headings(ui.ctx()).len();
                let mut listed = Vec::new();
                let output = egui::ScrollArea::vertical()
                    .id_salt("run-inputs")
                    .auto_shrink([false, false])
                    .max_height(cut - offset - 2.0)
                    .show(ui, |ui| {
                        // clear of the scroll bar, which floats over the panel's right edge
                        Frame::new()
                            .inner_margin(egui::Margin {
                                right: 10,
                                ..Default::default()
                            })
                            .show(ui, |ui| {
                                if pinned {
                                    self.panel.inputs_ui(ui);
                                } else {
                                    self.panel.ui(ui);
                                }
                                if let Some(s) = studio {
                                    section(ui, "Variables");
                                    let fields = s.dataset.fields.clone();
                                    listed = s.field_rows(ui, &fields);
                                }
                            });
                    });
                let inner = output.inner_rect;
                let now = output.state.clamped_offset().y;
                let tops: Vec<[f32; 2]> = voxstrata_ui::widgets::headings(ui.ctx())
                    .get(before..)
                    .unwrap_or_default()
                    .iter()
                    .filter(|r| inner.x_range().contains(r.center().x))
                    .map(|r| [r.top() - inner.top() + now, r.bottom() - inner.top() + now])
                    .collect();
                let rows: Vec<[f32; 2]> = listed
                    .iter()
                    .map(|r| [r.top() - inner.top() + now, r.bottom() - inner.top() + now])
                    .collect();
                ui.ctx().data_mut(|d| {
                    d.insert_temp(kept, (tops, now));
                    d.insert_temp(kept_rows, rows);
                });
                if let Some((_, hidden)) = list_end {
                    voxstrata_ui::widgets::more_below(ui, inner, hidden);
                }
                // a row cut by the edge fades into the panel, where more of the inputs follow
                // (an edge above a heading cuts none)
                voxstrata_ui::widgets::scroll_fades_at(
                    ui,
                    &output,
                    p.panel,
                    [true, !cut.is_finite()],
                );
                self.panel.inputs_rect = Some(output.inner_rect);
            });
    }

    /// The panel beside the run's store's views: its bar where the window is narrow, the
    /// panel where `open` (narrow: the title bar opened it; else the data panel's place shown).
    pub(super) fn beside(&mut self, ui: &mut Ui, s: &mut Studio, open: bool) {
        let narrow = s.narrow;
        self.side(ui, narrow, open, Some(s));
    }
}

impl StudioApp {
    /// The window of a run in the browser: `panel`, the run's store shown as it opens.
    pub fn run(cc: &eframe::CreationContext<'_>, panel: RunPanel) -> Result<StudioApp, String> {
        StudioApp::run_on(Base::new(cc)?, panel)
    }

    /// [`StudioApp::run`], the panels of the run's store drawn in the render worker at the
    /// other end of `link` (the web build).
    pub fn run_with_link(
        cc: &eframe::CreationContext<'_>,
        panel: RunPanel,
        link: std::rc::Rc<dyn crate::stage::Link>,
    ) -> Result<StudioApp, String> {
        let mut base = Base::new(cc)?;
        base.link = Some(link);
        StudioApp::run_on(base, panel)
    }

    fn run_on(base: Base, panel: RunPanel) -> Result<StudioApp, String> {
        let mut app = StudioApp::of(base, None, None);
        app.showing_server = false;
        app.run = Some(RunPage {
            panel,
            link: None,
            opening: None,
            shown: None,
            narrow_open: false,
            timeline: egui::Rect::NOTHING,
        });
        Ok(app)
    }

    /// The run panel (none: the window runs nothing).
    pub fn run_panel(&self) -> Option<&RunPanel> {
        self.run.as_ref().map(|r| &r.panel)
    }

    /// The run panel, to change (none: the window runs nothing).
    pub fn run_panel_mut(&mut self) -> Option<&mut RunPanel> {
        self.run.as_mut().map(|r| &mut r.panel)
    }

    /// The output times the store open holds (none: no store open).
    pub fn times_written(&self) -> Option<u32> {
        let s = self.studio.as_ref()?;
        Some(match (&s.dataset.store, s.dataset.mesh()) {
            (Some(store), _) => store.written(),
            (None, Some(mesh)) => mesh.written(),
            (None, None) => s.times.len() as u32,
        })
    }

    /// Take what the run did: its store opened, read again as it grows, what its link held
    /// that the panel does not know said.
    pub(super) fn follow_run(&mut self, ctx: &egui::Context) {
        let Some(run) = &mut self.run else {
            return;
        };
        run.panel.update();
        let notes = run.panel.take_notes();
        let actions = run.panel.take_actions();
        let running = run.panel.phase().running();
        for note in notes {
            self.note(ctx, ToastKind::Warning, note);
        }
        for action in actions {
            match action {
                RunAction::Open { store, scene, run } => self.open_run(ctx, store, scene, run),
                RunAction::Refresh => {
                    if let Some(s) = &mut self.studio {
                        s.refresh.ask();
                    }
                }
            }
        }
        self.take_run_store();
        let Some(run) = &self.run else {
            return;
        };
        let asked = run.browser_run();
        if let Some(s) = &mut self.studio {
            s.doc.run = asked;
        }
        if running || run.opening.is_some() {
            // the worker's messages come between frames
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    /// Open the store of run `run` of `scene` off the frame.
    fn open_run(
        &mut self,
        ctx: &egui::Context,
        store: voxstrata_io::zarr3::MemoryStore,
        scene: Scene,
        run: u32,
    ) {
        let (sender, opened) = mpsc::channel();
        let wake = ctx.clone();
        // wanted from here: an open replaced (stopped and run again as it opened) is let go
        crate::live_voxels::hold(run);
        if let Some(page) = &mut self.run
            && let Some((before, _, _)) = page.opening.take()
            && before != run
        {
            crate::live_voxels::release(before);
        }
        let opening = Dataset::open_live(store, run, scene.title().to_owned(), scene.in_3d());
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            let _ = sender.send(pollster::block_on(opening));
            wake.request_repaint();
        });
        #[cfg(target_arch = "wasm32")]
        wasm_bindgen_futures::spawn_local(async move {
            let _ = sender.send(opening.await);
            wake.request_repaint();
        });
        if let Some(page) = &mut self.run {
            page.opening = Some((run, scene, opened));
        }
    }

    /// Whether the store of the page's run is being opened.
    pub(super) fn run_opening(&self) -> bool {
        self.run.as_ref().is_some_and(|page| page.opening.is_some())
    }

    /// Show the run's store once it opened, in the view of the page's link (its first), of the
    /// view shown (a run of the same scene) or of its scene alone.
    fn take_run_store(&mut self) {
        let Some(page) = &mut self.run else {
            return;
        };
        let Some((run, scene, opened)) = &page.opening else {
            return;
        };
        let (run, scene) = (*run, *scene);
        let dataset = match opened.try_recv() {
            Ok(Ok(dataset)) => dataset,
            Ok(Err(why)) => {
                page.opening = None;
                crate::live_voxels::release(run);
                let ctx = self.base.ctx.clone();
                self.note(
                    &ctx,
                    ToastKind::Error,
                    format!(
                        "The run's store could not be opened: {}. Run it again.",
                        clause(&why)
                    ),
                );
                return;
            }
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                page.opening = None;
                return;
            }
        };
        page.opening = None;
        // a later run's store replaces this one
        if !page.panel.is_current(run) {
            crate::live_voxels::release(run);
            return;
        }
        let same = page.shown.is_some_and(|(_, shown)| shown == scene);
        let kept = page.link.take();
        // the run shown before is let go as this one takes its place
        if let Some((before, _)) = page.shown.replace((run, scene))
            && before != run
        {
            crate::live_voxels::release(before);
        }
        let link = match kept {
            Some(link) => link,
            None if same && self.studio.is_some() => PageLink::read(&self.link_query()),
            None => PageLink::read(&format!("scene={}", scene.id())),
        };
        self.open_dataset(dataset, None, Some(link));
        // what was written while it opened is read
        if let Some(s) = &mut self.studio {
            s.refresh.ask();
        }
    }

    /// The window before the run's store opens: its bars, the run panel, an empty view.
    pub(super) fn run_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let t = theme(&ctx);
        let p = t.palette;
        let narrow = ctx.content_rect().width() < NARROW;
        let Some(run) = &mut self.run else {
            return;
        };
        let scene = run.panel.scene();
        let mut toggle = false;
        Panel::top("title-bar")
            .exact_size(40.0)
            .frame(
                Frame::new()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if narrow {
                        toggle = icon_button(ui, icons::SIDEBAR, "Run", None).clicked();
                        ui.label(text(scene.title(), weight::MEDIUM));
                        return;
                    }
                    ui.label(text("voxstrata", weight::SEMIBOLD).size(t.text.title));
                    ui.label(RichText::new("studio").color(p.muted).size(t.text.title));
                    ui.add_space(8.0);
                    ui.label(RichText::new("/").color(p.line));
                    ui.label(text(scene.title(), weight::MEDIUM));
                });
            });
        Panel::bottom("status-bar")
            .exact_size(24.0)
            .frame(
                Frame::new()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let t = theme_in(ui);
                    let phase = run.panel.phase();
                    let dot = match phase {
                        Phase::Failed => t.palette.error,
                        Phase::Settling
                        | Phase::Loading
                        | Phase::Meshing
                        | Phase::SettingUp
                        | Phase::Running => t.palette.warning,
                        Phase::Ready | Phase::Done | Phase::Stopped => t.palette.success,
                    };
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (r, _) = ui.allocate_exact_size(egui::vec2(6.0, 6.0), egui::Sense::hover());
                    ui.painter().circle_filled(r.center(), 3.0, dot);
                    ui.label(
                        RichText::new(phase.name())
                            .monospace()
                            .color(t.palette.muted)
                            .size(t.text.small),
                    );
                });
            });
        // the time bar of the run's store, held where it shows once the store opens, so that
        // nothing moves as it does
        let times = run.panel.waiting_times();
        let held = Panel::bottom("timeline")
            .frame(
                Frame::new()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| waiting_timeline(ui, scene, &times));
        run.timeline = held.response.rect;
        if toggle {
            run.narrow_open = !run.narrow_open;
        }
        let open = !narrow || run.narrow_open;
        run.side(ui, narrow, open, None);
        // (its words kept off the window's edges on a phone)
        let editor = self.editor_pane.as_deref_mut();
        let margin = egui::Margin::symmetric(20, 6);
        let (_, ask) = editor_pane::central(ui, editor, margin, |ui| {
            let what = if scene.is_hcc() {
                "Run sets up its voxels and simulates them in this browser: each output time \
                     shows here as it is computed."
            } else {
                "Run meshes it and simulates it in this browser: each output time shows here \
                     as it is computed."
            };
            empty_state(ui, icons::PLAY, &format!("The {}", scene.title()), what);
        });
        if let Some(ask) = ask {
            self.do_build(ask);
        }
        self.toasts.show(&ctx);
    }
}

/// The time bar of a run's store before it opens, disabled: the slice bar of a slab (shown in
/// 3D), then the output times `times` (s) the run asks for, as the store's own shows them.
fn waiting_timeline(ui: &mut Ui, scene: Scene, times: &[f64]) {
    ui.add_enabled_ui(false, |ui| {
        if scene.in_3d() {
            let mut slice = voxstrata_doc::SliceState::default();
            let mut mode = voxstrata_doc::Mode3d::default();
            let (mut clip, mut side) = (false, voxstrata_doc::Side::default());
            let mut tabs = egui::Rect::NOTHING;
            let mut chosen = false;
            let three_d = crate::slice_bar::ThreeD {
                mode: &mut mode,
                clip: &mut clip,
                side: &mut side,
                off: [None; 3],
                tabs: &mut tabs,
                mixed: None,
                chosen: &mut chosen,
            };
            // (the HCC demo's box is known before its store opens)
            let bounds = if scene.is_hcc() {
                [[0.0, crate::hcc_plan::BOX_UM]; 3]
            } else {
                [[0.0, 1.0]; 3]
            };
            crate::slice_bar::show(ui, &mut slice, bounds, true, Some(three_d));
            ui.add_space(6.0);
        }
        let (per, unit) = voxstrata_ui::widgets::readable_unit(times, "s");
        let times: Vec<f64> = times.iter().map(|t| t / per).collect();
        let (mut current, mut playing, mut held) = (0, false, false);
        let mut speed = 2.0;
        voxstrata_ui::widgets::Timeline {
            times: &times,
            current: &mut current,
            playing: &mut playing,
            held: &mut held,
            speed: &mut speed,
            resident: &[],
            coarse: &[],
            unit: &unit,
            pace: None,
        }
        .show(ui);
    });
}

/// The least of the inputs kept in view above a heading the edge would cut from what follows
/// it, points: where less would be, the edge cuts as it falls.
const KEEP_ABOVE: f32 = 60.0;

/// The room a heading needs under it in view (a row of what it heads), points.
const KEEP_UNDER: f32 = 48.0;
